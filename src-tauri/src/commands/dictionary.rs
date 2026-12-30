use super::*;

/// Validates the local dictionary leaf and derives the authoritative core fingerprint
/// (canonical entry path plus every companion source file's path/size/mtime).
fn dictionary_key_for_local(
    path: &Path,
) -> Result<reader_core::dictionary::DictionaryCacheKey, String> {
    if is_unc_path(path) {
        return Err("不支持网络 (UNC) 词典路径。".to_string());
    }
    let sym = fs::symlink_metadata(path).map_err(|_| "词典文件不存在或无法访问。".to_string())?;
    if sym.file_type().is_symlink() || !sym.is_file() {
        return Err("不支持符号链接或非文件词典路径。".to_string());
    }
    let key = reader_core::dictionary::dictionary_cache_key(path).map_err(|e| e.to_string())?;
    if is_unc_path(&key.canonical_ifo) {
        return Err("不支持网络 (UNC) 词典路径。".to_string());
    }
    Ok(key)
}

fn load_dictionary_uncached(
    path: &Path,
) -> Result<
    (
        reader_core::dictionary::DictionaryCacheKey,
        std::sync::Arc<reader_core::LoadedDictionary>,
    ),
    String,
> {
    let key = dictionary_key_for_local(path)?;
    let loaded =
        std::sync::Arc::new(load_local_dictionary(&key.canonical_ifo).map_err(|e| e.to_string())?);
    // The cache-key capture and dictionary loader open the source files separately. Re-capture
    // after loading and validate the loader's own stamps so a source swap during that interval
    // cannot associate one dictionary's contents with another version's cache key.
    let post_load_key = dictionary_key_for_local(&key.canonical_ifo)?;
    loaded
        .revalidate_sources()
        .map_err(|err| format!("词典源文件在加载期间发生变化：{err}"))?;
    if post_load_key != key {
        return Err("词典源文件在加载期间发生变化，请重试。".to_string());
    }
    Ok((key, loaded))
}

fn load_or_get_dictionary(
    state: &AppState,
    path: &Path,
) -> Result<std::sync::Arc<reader_core::LoadedDictionary>, String> {
    let key = match dictionary_key_for_local(path) {
        Ok(key) => key,
        Err(err) => {
            // A configured path that can no longer be fingerprinted must not leave a stale
            // loaded handle behind in the cache.
            state.clear_dictionary_cache();
            return Err(err);
        }
    };
    if let Some(cached) = state.get_cached_dictionary(&key) {
        if cached.revalidate_sources().is_ok() {
            return Ok(cached);
        }
        state.clear_dictionary_cache();
    }
    let (loaded_key, loaded) = match load_dictionary_uncached(&key.canonical_ifo) {
        Ok(loaded) => loaded,
        Err(err) => {
            state.clear_dictionary_cache();
            return Err(err);
        }
    };
    if loaded_key != key {
        state.clear_dictionary_cache();
        return Err("词典源文件在加载期间发生变化，请重试。".to_string());
    }
    state.set_cached_dictionary(crate::state::CachedDictionary {
        key: loaded_key,
        loaded: std::sync::Arc::clone(&loaded),
    });
    Ok(loaded)
}

pub(super) fn resolve_bootstrap_dictionary_info(state: &AppState) -> Option<DictionaryInfo> {
    let dict_path = {
        let session = state.session.lock().ok()?;
        session.store.state().dictionary_path.clone()?
    };
    load_or_get_dictionary(state, Path::new(&dict_path))
        .ok()
        .map(|d| d.info().clone())
}

#[tauri::command]
pub async fn get_dictionary_info(app: AppHandle) -> Result<Option<DictionaryInfo>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        Ok(resolve_bootstrap_dictionary_info(&state))
    })
    .await
}

pub(super) fn set_dictionary_file_impl(
    path: &Path,
    state: &AppState,
) -> Result<DictionaryInfo, String> {
    // Load and validate the new dictionary without touching the currently cached one.
    // Only after the new path is durably persisted do we swap the cache, so a failed
    // load or failed save leaves both the persisted state and the old cache intact.
    let (key, loaded) = load_dictionary_uncached(path)?;
    let info = loaded.info().clone();
    let canonical_str = info.path.clone();
    {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        session
            .store
            .update_and_save(|s| {
                s.set_dictionary_path(Some(canonical_str));
            })
            .map_err(|e| e.to_string())?;
    }
    state.set_cached_dictionary(crate::state::CachedDictionary { key, loaded });
    Ok(info)
}

#[tauri::command]
pub async fn pick_dictionary_file(
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<DictionaryInfo>, String> {
    #[cfg(mobile)]
    {
        use tauri_plugin_dialog::DialogExt;

        let _ = window;
        let dialog = app
            .dialog()
            .file()
            .set_title("选择离线词典（TSV / TXT / JSON / StarDict ZIP）")
            .add_filter("离线词典", &["tsv", "txt", "json", "zip"]);
        let picked = run_blocking(move || Ok(dialog.blocking_pick_file())).await?;
        let Some(file_path) = picked else {
            return Ok(None);
        };
        let app_clone = app.clone();
        run_blocking(move || {
            let staged = crate::mobile_io::import_picked_dictionary_file(&app_clone, file_path)?;
            let state = app_clone.state::<AppState>();
            let info = set_dictionary_file_impl(staged.path(), &state)?;
            staged.commit();
            Ok(Some(info))
        })
        .await
    }

    #[cfg(desktop)]
    {
        use tauri_plugin_dialog::{DialogExt, FilePath};

        #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
        let mut dialog = app
            .dialog()
            .file()
            .set_title("选择本地离线词典（StarDict / TSV / JSON）")
            .add_filter(
                "离线词典 (ifo, tsv, txt, json)",
                &["ifo", "tsv", "txt", "json"],
            );
        #[cfg(any(windows, target_os = "macos"))]
        {
            dialog = dialog.set_parent(&window);
        }

        let picked = run_blocking(move || Ok(dialog.blocking_pick_file())).await?;
        let Some(FilePath::Path(path)) = picked else {
            return Ok(None);
        };
        run_blocking(move || {
            let state = app.state::<AppState>();
            let info = set_dictionary_file_impl(&path, &state)?;
            Ok(Some(info))
        })
        .await
    }
}

pub(super) fn clear_dictionary_impl(state: &AppState) -> Result<(), String> {
    {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        session
            .store
            .update_and_save(|s| {
                s.set_dictionary_path(None);
            })
            .map_err(|e| e.to_string())?;
    }
    // Clear the cache only after the persisted state no longer references the dictionary.
    state.clear_dictionary_cache();
    Ok(())
}

#[tauri::command]
pub async fn clear_dictionary(app: AppHandle) -> Result<(), String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        clear_dictionary_impl(&state)
    })
    .await
}

pub(super) fn lookup_dictionary_impl(
    term: &str,
    state: &AppState,
) -> Result<DictionaryLookupResponse, String> {
    let configured_path = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.state().dictionary_path.clone()
    };
    let Some(dict_path) = configured_path else {
        return Ok(DictionaryLookupResponse {
            configured: false,
            dictionary_name: None,
            query: term.trim().to_string(),
            entries: Vec::new(),
            suggestions: Vec::new(),
        });
    };
    let loaded = load_or_get_dictionary(state, Path::new(&dict_path))?;
    if let Err(err) = loaded.revalidate_sources() {
        state.clear_dictionary_cache();
        return Err(err.to_string());
    }
    Ok(loaded.lookup(term))
}

#[tauri::command]
pub async fn lookup_dictionary(
    term: String,
    app: AppHandle,
) -> Result<DictionaryLookupResponse, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        lookup_dictionary_impl(&term, &state)
    })
    .await
}
