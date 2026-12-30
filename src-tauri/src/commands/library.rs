use super::*;

static NEXT_BOOKMARK_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBookmarkInput {
    pub label: String,
    pub scroll_top: f64,
    pub scroll_ratio: f64,
    #[serde(default)]
    pub section_index: Option<usize>,
    #[serde(default)]
    pub heading_id: Option<String>,
    #[serde(default)]
    pub page_number: Option<usize>,
    #[serde(default)]
    pub page_offset_ratio: Option<f64>,
}

fn unix_timestamp_now() -> (u64, u128) {
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (dur.as_secs(), dur.as_millis())
}

#[tauri::command]
pub async fn list_bookmarks(path: String, app: AppHandle) -> Result<Vec<BookmarkEntry>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        list_bookmarks_impl(&path, &state)
    })
    .await
}

pub(crate) fn list_bookmarks_impl(
    path: &str,
    state: &AppState,
) -> Result<Vec<BookmarkEntry>, String> {
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let canonical_str = normalize_display_path(&canonical);
    let session = state.session.lock().map_err(|e| e.to_string())?;
    Ok(session.store.get_bookmarks(&canonical_str))
}

#[tauri::command]
pub async fn add_bookmark(
    path: String,
    bookmark: NewBookmarkInput,
    app: AppHandle,
) -> Result<Vec<BookmarkEntry>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        add_bookmark_impl(&path, bookmark, &state)
    })
    .await
}

pub(crate) fn add_bookmark_impl(
    path: &str,
    bookmark: NewBookmarkInput,
    state: &AppState,
) -> Result<Vec<BookmarkEntry>, String> {
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let canonical_str = normalize_display_path(&canonical);
    let (now_secs, now_millis) = unix_timestamp_now();
    let seq = NEXT_BOOKMARK_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let entry = BookmarkEntry {
        id: format!("bm-{now_millis}-{seq}"),
        label: bookmark.label,
        scroll_top: bookmark.scroll_top,
        scroll_ratio: bookmark.scroll_ratio,
        section_index: bookmark.section_index,
        heading_id: bookmark.heading_id,
        page_number: bookmark.page_number,
        page_offset_ratio: bookmark.page_offset_ratio,
        created_at: now_secs,
    };
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if session.store.get_bookmarks(&canonical_str).len() >= reader_core::MAX_BOOKMARKS_PER_DOC {
        return Err(format!(
            "每本书最多可保存 {} 个书签。请先删除不需要的书签。",
            reader_core::MAX_BOOKMARKS_PER_DOC
        ));
    }
    let mut out = Vec::new();
    session
        .store
        .update_and_save(|persisted| {
            out = persisted.add_bookmark(&canonical_str, entry);
        })
        .map_err(|err| err.to_string())?;
    Ok(out)
}

#[tauri::command]
pub async fn delete_bookmark(
    path: String,
    id: String,
    app: AppHandle,
) -> Result<Vec<BookmarkEntry>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        delete_bookmark_impl(&path, &id, &state)
    })
    .await
}

pub(crate) fn delete_bookmark_impl(
    path: &str,
    id: &str,
    state: &AppState,
) -> Result<Vec<BookmarkEntry>, String> {
    let key_str = match resolve_scoped_local_path_status(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )? {
        ScopedPathStatus::Present(p) => normalize_display_path(&p),
        ScopedPathStatus::MissingInScope => normalize_display_path(Path::new(path)),
    };
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    session
        .store
        .update_and_save(|persisted| {
            out = persisted.delete_bookmark(&key_str, id);
        })
        .map_err(|err| err.to_string())?;
    Ok(out)
}

#[tauri::command]
pub async fn set_book_tags(
    path: String,
    tags: Vec<String>,
    app: AppHandle,
) -> Result<HashMap<String, Vec<String>>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_book_tags_impl(&path, tags, &state)
    })
    .await
}

pub(crate) fn set_book_tags_impl(
    path: &str,
    tags: Vec<String>,
    state: &AppState,
) -> Result<HashMap<String, Vec<String>>, String> {
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let canonical_str = normalize_display_path(&canonical);
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| {
            persisted.set_book_tags(&canonical_str, &tags);
        })
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().book_tags.clone())
}

#[tauri::command]
pub async fn set_book_metadata(
    path: String,
    title: Option<String>,
    author: Option<String>,
    description: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<HashMap<String, BookCustomMeta>, String> {
    let _ = &state;
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_book_metadata_impl(&path, title, author, description, &state)
    })
    .await
}

pub(crate) fn set_book_metadata_impl(
    path: &str,
    title: Option<String>,
    author: Option<String>,
    description: Option<String>,
    state: &AppState,
) -> Result<HashMap<String, BookCustomMeta>, String> {
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let canonical_str = normalize_display_path(&canonical);
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| {
            persisted.set_book_metadata(
                &canonical_str,
                BookCustomMeta {
                    title,
                    author,
                    description,
                },
            );
        })
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().book_metadata.clone())
}

#[tauri::command]
pub async fn batch_update_book_tags(
    paths: Vec<String>,
    add_tags: Vec<String>,
    remove_tags: Vec<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<HashMap<String, Vec<String>>, String> {
    let _ = &state;
    run_blocking(move || {
        let state = app.state::<AppState>();
        batch_update_book_tags_impl(&paths, &add_tags, &remove_tags, &state)
    })
    .await
}

pub(crate) fn batch_update_book_tags_impl(
    paths: &[String],
    add_tags: &[String],
    remove_tags: &[String],
    state: &AppState,
) -> Result<HashMap<String, Vec<String>>, String> {
    // Validate every path first; reject the whole batch if any path is out of scope.
    let mut canonical_paths = Vec::with_capacity(paths.len());
    for path in paths {
        let canonical = resolve_scoped_local_path(
            Path::new(path),
            state,
            ScopeCheckPolicy {
                allow_dirs: false,
                allow_recent: true,
                allow_favorite: true,
                require_supported_doc: true,
                opaque_error: OPAQUE_SCOPE_ERR,
            },
        )?;
        canonical_paths.push(normalize_display_path(&canonical));
    }
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| {
            persisted.batch_update_book_tags(&canonical_paths, add_tags, remove_tags);
        })
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().book_tags.clone())
}

#[tauri::command]
pub async fn record_reading_time(
    path: String,
    date_key: String,
    delta_seconds: u64,
    app: AppHandle,
) -> Result<ReadingStats, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        record_reading_time_impl(&path, &date_key, delta_seconds, &state)
    })
    .await
}

pub(crate) fn record_reading_time_impl(
    path: &str,
    date_key: &str,
    delta_seconds: u64,
    state: &AppState,
) -> Result<ReadingStats, String> {
    let canonical = match resolve_scoped_local_path_status(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )? {
        ScopedPathStatus::Present(p) => p,
        ScopedPathStatus::MissingInScope => {
            let session = state.session.lock().map_err(|e| e.to_string())?;
            return Ok(session.store.state().reading_stats.clone());
        }
    };
    let canonical_str = normalize_display_path(&canonical);
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save_relaxed(|persisted| {
            persisted.record_reading_time(&canonical_str, date_key, delta_seconds);
        })
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().reading_stats.clone())
}

pub(super) fn is_windows_reserved_stem(stem: &str) -> bool {
    let cleaned = stem.trim_end_matches([' ', '.']);
    let upper = cleaned.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return true;
    }
    if let Some(rest) = upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"))
    {
        let mut chars = rest.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            return ch.is_ascii_digit() || matches!(ch, '¹' | '²' | '³');
        }
    }
    false
}

pub(crate) fn validate_new_file_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("文件名不能为空。".to_string());
    }
    if trimmed.len() > 200 {
        return Err("文件名过长（最多 200 字符）。".to_string());
    }
    if trimmed == "." || trimmed == ".." {
        return Err("无效的文件名。".to_string());
    }
    if trimmed.ends_with('.') || trimmed.ends_with(' ') {
        return Err("文件名不能以点号或空格结尾。".to_string());
    }
    if trimmed.chars().any(|ch| {
        ch == '\0'
            || ch.is_control()
            || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return Err("文件名包含不支持的字符。".to_string());
    }
    let stem = trimmed.split_once('.').map(|(s, _)| s).unwrap_or(trimmed);
    if stem.is_empty() || is_windows_reserved_stem(stem) {
        return Err("文件名是系统保留名称，请换一个名称。".to_string());
    }
    if !is_supported_document_file(Path::new(trimmed)) {
        return Err("请保留受支持的扩展名（.md / .mdx / .txt / .log / .csv / .tsv / .html / .htm / .docx / .epub / .mobi / .azw3 / .pdf）。".to_string());
    }
    Ok(trimmed.to_string())
}

pub(super) fn validate_mutable_document_target(
    raw_path: &Path,
    state: &AppState,
    allow_recent: bool,
) -> Result<PathBuf, String> {
    resolve_scoped_local_path(
        raw_path,
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: "目标文件不在当前已打开工作区内或不可操作。",
        },
    )
}

fn active_path_matches_target(active_path: Option<&str>, target_canonical: &Path) -> bool {
    let Some(ap) = active_path.filter(|s| !s.is_empty()) else {
        return false;
    };
    let ap_path = Path::new(ap);
    if is_unc_path(ap_path) {
        return false;
    }
    canonicalize_local_path(ap_path)
        .map(|canon| paths_equal(&canon, target_canonical))
        .unwrap_or_else(|_| paths_equal(ap_path, target_canonical))
}

fn rescan_workspaces_after_mutation(
    workspaces: &[ActiveWorkspace],
    renamed_single_file: Option<(&Path, &Path)>,
    removed_single_file: Option<&Path>,
) -> Vec<ActiveWorkspace> {
    let mut updated = Vec::with_capacity(workspaces.len());
    for ws in workspaces {
        let mut root_path = PathBuf::from(&ws.snapshot.root_path);
        if ws.snapshot.kind == WorkspaceKind::SingleFile {
            if let Some(removed) = removed_single_file {
                if paths_equal(&root_path, removed) {
                    continue;
                }
            }
            if let Some((old_p, new_p)) = renamed_single_file {
                if paths_equal(&root_path, old_p) {
                    root_path = new_p.to_path_buf();
                }
            }
        }
        if !root_path.exists() {
            continue;
        }
        if let Ok(refreshed) = open_target(&root_path) {
            if let Ok(scope) = WorkspaceScope::from_snapshot(&refreshed) {
                updated.push(ActiveWorkspace {
                    scope,
                    snapshot: refreshed,
                });
            }
        }
    }
    updated
}

#[tauri::command]
pub async fn remove_recent_file(path: String, app: AppHandle) -> Result<Vec<RecentEntry>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        remove_recent_file_impl(&path, &state)
    })
    .await
}

pub(crate) fn remove_recent_file_impl(
    path: &str,
    state: &AppState,
) -> Result<Vec<RecentEntry>, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| {
            persisted.remove_recent_file(path);
        })
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().recent_files.clone())
}

#[tauri::command]
pub async fn prune_missing_recent_files(app: AppHandle) -> Result<PruneRecentResponse, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        prune_missing_recent_files_impl(&state)
    })
    .await
}

pub(crate) fn prune_missing_recent_files_impl(
    state: &AppState,
) -> Result<PruneRecentResponse, String> {
    let snapshot: Vec<RecentEntry> = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.state().recent_files.clone()
    };

    let removed_keys: HashSet<String> = snapshot
        .iter()
        .filter(|r| !is_valid_recent_local_file(&r.path))
        .map(|r| path_compare_key_local(&r.path))
        .collect();

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let mut removed_count = 0usize;
    if !removed_keys.is_empty() {
        session
            .store
            .update_and_save(|persisted| {
                let before = persisted.recent_files.len();
                persisted
                    .recent_files
                    .retain(|r| !removed_keys.contains(&path_compare_key_local(&r.path)));
                removed_count = before.saturating_sub(persisted.recent_files.len());
            })
            .map_err(|err| err.to_string())?;
    }

    Ok(PruneRecentResponse {
        recent_files: session.store.state().recent_files.clone(),
        removed_count,
    })
}

#[tauri::command]
pub async fn remove_library_item(
    path: String,
    active_path: Option<String>,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FileMutationResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = remove_library_item_with_stamp(&path, active_path.as_deref(), stamp, &state)?;
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn batch_remove_library_items(
    paths: Vec<String>,
    active_path: Option<String>,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FileMutationResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res =
            batch_remove_library_items_with_stamp(&paths, active_path.as_deref(), stamp, &state)?;
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn add_to_shelf(
    path: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FileMutationResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = add_to_shelf_with_stamp(&path, stamp, &state)?;
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
        Ok(res)
    })
    .await
}

pub(crate) fn add_to_shelf_with_stamp(
    path: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<FileMutationResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let canonical_path = Path::new(&canonical);
    let display_path = canonical_display_path(canonical_path)
        .to_string_lossy()
        .into_owned();

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let already_present = session.workspaces.iter().any(|ws| {
        (ws.snapshot.kind == WorkspaceKind::SingleFile
            && paths_equal(Path::new(&ws.snapshot.root_path), canonical_path))
            || folder_lists(ws, canonical_path)
    });
    if already_present {
        session.last_committed = stamp;
        return Ok(FileMutationResponse {
            document: None,
            active_changed: false,
            workspace: session.active.as_ref().map(|w| w.snapshot.clone()),
            position: None,
            renamed_path: None,
            warning: None,
            workspaces: session
                .workspaces
                .iter()
                .map(|ws| ws.snapshot.clone())
                .collect(),
            recent_files: session.store.state().recent_files.clone(),
            favorite_files: session.store.state().favorite_files.clone(),
        });
    }

    let mut usage = session.store.state().shelf_usage();
    if !session.store.state().opened_targets.iter().any(|entry| {
        entry.kind == WorkspaceKind::SingleFile
            && paths_equal(Path::new(&entry.path), canonical_path)
    }) {
        usage.files += 1;
    }
    usage.validate()?;
    let snapshot = open_target(&canonical).map_err(|e| e.to_string())?;
    let active_ws = ActiveWorkspace {
        scope: WorkspaceScope::from_snapshot(&snapshot).map_err(|e| e.to_string())?,
        snapshot,
    };
    let merged = merge_workspace_list(&session.workspaces, active_ws);
    let catalog = merged_catalog(&session, &merged);
    session
        .store
        .update_and_save(|persisted| {
            persisted.opened_targets = catalog;
            persisted.last_target = Some(WorkspaceTarget {
                kind: WorkspaceKind::SingleFile,
                path: display_path,
            });
        })
        .map_err(|err| err.to_string())?;

    let ephemeral_matches = session.ephemeral_workspace.as_ref().is_some_and(|ws| {
        (ws.snapshot.kind == WorkspaceKind::SingleFile
            && paths_equal(Path::new(&ws.snapshot.root_path), canonical_path))
            || (ws.snapshot.kind == WorkspaceKind::Folder
                && ws.scope.allows_document(canonical_path))
    });
    session.workspaces = merged;
    if ephemeral_matches {
        session.ephemeral_workspace = None;
    }
    session.last_committed = stamp;

    Ok(FileMutationResponse {
        document: None,
        active_changed: false,
        workspace: session.active.as_ref().map(|w| w.snapshot.clone()),
        position: None,
        renamed_path: None,
        warning: None,
        workspaces: session
            .workspaces
            .iter()
            .map(|ws| ws.snapshot.clone())
            .collect(),
        recent_files: session.store.state().recent_files.clone(),
        favorite_files: session.store.state().favorite_files.clone(),
    })
}

pub(crate) fn remove_library_item_with_stamp(
    path: &str,
    active_path: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<FileMutationResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    let raw_path = Path::new(path);
    if is_unc_path(raw_path) {
        return Err("不支持操作网络路径或设备路径。".to_string());
    }
    let target_canon = canonical_display_path(raw_path);
    let active_canon = active_path
        .filter(|s| !s.is_empty())
        .map(Path::new)
        .filter(|p| !is_unc_path(p))
        .map(canonical_display_path);

    let (remaining, removed_active, recent_files, favorite_files) = {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        ensure_pdf_export_navigation_allowed(state)?;

        let removed_ws = session
            .workspaces
            .iter()
            .find(|ws| {
                ws.snapshot.kind == WorkspaceKind::SingleFile
                    && paths_equal(Path::new(&ws.snapshot.root_path), &target_canon)
            })
            .cloned();

        let remaining: Vec<ActiveWorkspace> = session
            .workspaces
            .iter()
            .filter(|ws| {
                !(ws.snapshot.kind == WorkspaceKind::SingleFile
                    && paths_equal(Path::new(&ws.snapshot.root_path), &target_canon))
            })
            .cloned()
            .collect();

        let removed_active = removed_ws.is_some()
            && (session.active.as_ref().is_some_and(|a| {
                a.snapshot.kind == WorkspaceKind::SingleFile
                    && paths_equal(Path::new(&a.snapshot.root_path), &target_canon)
            }) || active_canon.as_ref().is_some_and(|ap_canon| {
                paths_equal(ap_canon, &target_canon)
                    && !remaining
                        .iter()
                        .any(|ws| ws.scope.allows_document(ap_canon))
            }));

        // Persist BEFORE mutating in-memory `session.workspaces` so save failures roll back cleanly.
        session
            .store
            .update_and_save(|persisted| {
                persisted.remove_single_file_library_item(path);
                if removed_active {
                    persisted.last_active_file = None;
                }
            })
            .map_err(|err| err.to_string())?;

        session.workspaces = remaining.clone();
        state.prune_secondary_scope(&remaining);
        if removed_active {
            session.active = None;
            session.active_format = None;
            session.active_document_path = None;
            session.pending_relative_link = None;
            state.sync_active_scope(None);
        }
        session.last_committed = stamp;
        (
            remaining,
            removed_active,
            session.store.state().recent_files.clone(),
            session.store.state().favorite_files.clone(),
        )
    };

    if !removed_active {
        let current_active = state.get_active_workspace().map(|a| a.snapshot);
        return Ok(FileMutationResponse {
            workspace: current_active,
            workspaces: snapshots_of(&remaining),
            recent_files,
            favorite_files,
            active_changed: false,
            document: None,
            position: None,
            renamed_path: None,
            warning: None,
        });
    }

    let fallback_ws = remaining
        .iter()
        .find(|w| w.snapshot.initial_file.is_some())
        .or_else(|| remaining.first())
        .cloned();

    let (next_doc, next_pos) = if let Some(ref ws) = fallback_ws {
        if let Some(ref fp) = ws.snapshot.initial_file {
            let target_file = Path::new(fp);
            if !is_unc_path(target_file) && target_file.exists() {
                let saved_position = saved_position_for_path(state, target_file);
                let dialect = state.current_dialect();
                let doc = read_document_in_scope_at_position(
                    target_file,
                    saved_position.as_ref(),
                    &ws.scope,
                    &dialect,
                )
                .ok();
                let pos = doc.as_ref().and_then(|d| {
                    d.path.as_deref().and_then(|p| {
                        state
                            .session
                            .lock()
                            .ok()
                            .and_then(|g| g.store.get_position(p))
                    })
                });
                (doc, pos)
            } else {
                (None, None)
            }
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Ok(FileMutationResponse {
            workspace: session.active.as_ref().map(|a| a.snapshot.clone()),
            workspaces: snapshots_of(&session.workspaces),
            recent_files: session.store.state().recent_files.clone(),
            favorite_files: session.store.state().favorite_files.clone(),
            active_changed: false,
            document: None,
            position: None,
            renamed_path: None,
            warning: None,
        });
    }

    let verified_fallback = fallback_ws.filter(|fb| {
        session.workspaces.iter().any(|ws| {
            ws.snapshot.kind == fb.snapshot.kind
                && paths_equal(
                    Path::new(&ws.snapshot.root_path),
                    Path::new(&fb.snapshot.root_path),
                )
        })
    });
    let commit_doc = if verified_fallback.is_some() {
        next_doc
    } else {
        None
    };

    let _ = session.store.update_and_save(|persisted| {
        persisted.last_target = verified_fallback.as_ref().map(|ws| WorkspaceTarget {
            kind: ws.snapshot.kind,
            path: ws.snapshot.root_path.clone(),
        });
        persisted.last_active_file = commit_doc.as_ref().and_then(|d| d.path.clone());
    });

    session.active = verified_fallback.clone();
    session.active_format = commit_doc.as_ref().map(|d| d.format);
    session.active_document_path = commit_doc
        .as_ref()
        .and_then(|d| d.path.as_deref())
        .map(PathBuf::from);
    session.pending_relative_link = None;
    state.sync_active_scope(verified_fallback.as_ref().map(|ws| ActiveScopeSnapshot {
        scope: ws.scope.clone(),
        active_format: session.active_format,
    }));

    let pos_out = if commit_doc.is_some() { next_pos } else { None };
    Ok(FileMutationResponse {
        workspace: verified_fallback.map(|w| w.snapshot),
        workspaces: snapshots_of(&session.workspaces),
        recent_files: session.store.state().recent_files.clone(),
        favorite_files: session.store.state().favorite_files.clone(),
        active_changed: true,
        document: commit_doc,
        position: pos_out,
        renamed_path: None,
        warning: None,
    })
}

pub(crate) fn batch_remove_library_items_with_stamp(
    paths: &[String],
    active_path: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<FileMutationResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let mut targets = HashSet::new();
    for path in paths {
        if path.trim().is_empty() {
            continue;
        }
        let raw_path = Path::new(path);
        if is_unc_path(raw_path) {
            return Err("不支持操作网络路径或设备路径。".to_string());
        }
        let target_canon = canonical_display_path(raw_path);
        targets.insert(normalize_display_path(&target_canon));
    }
    let active_canon = active_path
        .filter(|s| !s.is_empty())
        .map(Path::new)
        .filter(|p| !is_unc_path(p))
        .map(canonical_display_path);
    let keys: HashSet<_> = targets
        .iter()
        .map(|path| path_compare_key_local(path))
        .collect();
    let matches_target = |candidate: &Path| {
        keys.contains(&path_compare_key_local(&normalize_display_path(candidate)))
    };

    let (remaining, removed_active, recent_files, favorite_files) = {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        ensure_pdf_export_navigation_allowed(state)?;

        let removed_ws = session.workspaces.iter().any(|ws| {
            ws.snapshot.kind == WorkspaceKind::SingleFile
                && matches_target(Path::new(&ws.snapshot.root_path))
        });

        let remaining: Vec<ActiveWorkspace> = session
            .workspaces
            .iter()
            .filter(|ws| {
                !(ws.snapshot.kind == WorkspaceKind::SingleFile
                    && matches_target(Path::new(&ws.snapshot.root_path)))
            })
            .cloned()
            .collect();

        let removed_active = removed_ws
            && (session.active.as_ref().is_some_and(|a| {
                a.snapshot.kind == WorkspaceKind::SingleFile
                    && matches_target(Path::new(&a.snapshot.root_path))
            }) || active_canon.as_ref().is_some_and(|ap_canon| {
                matches_target(ap_canon)
                    && !remaining
                        .iter()
                        .any(|ws| ws.scope.allows_document(ap_canon))
            }));

        // Persist BEFORE mutating in-memory `session.workspaces` so save failures roll back cleanly.
        session
            .store
            .update_and_save(|persisted| {
                persisted.remove_single_file_library_items(targets.iter().map(String::as_str));
                if removed_active {
                    persisted.last_active_file = None;
                }
            })
            .map_err(|err| err.to_string())?;

        session.workspaces = remaining.clone();
        state.prune_secondary_scope(&remaining);
        if removed_active {
            session.active = None;
            session.active_format = None;
            session.active_document_path = None;
            session.pending_relative_link = None;
            state.sync_active_scope(None);
        }
        session.last_committed = stamp;
        (
            remaining,
            removed_active,
            session.store.state().recent_files.clone(),
            session.store.state().favorite_files.clone(),
        )
    };

    if !removed_active {
        let current_active = state.get_active_workspace().map(|a| a.snapshot);
        return Ok(FileMutationResponse {
            workspace: current_active,
            workspaces: snapshots_of(&remaining),
            recent_files,
            favorite_files,
            active_changed: false,
            document: None,
            position: None,
            renamed_path: None,
            warning: None,
        });
    }

    let fallback_ws = remaining
        .iter()
        .find(|w| w.snapshot.initial_file.is_some())
        .or_else(|| remaining.first())
        .cloned();

    let (next_doc, next_pos) = if let Some(ref ws) = fallback_ws {
        if let Some(ref fp) = ws.snapshot.initial_file {
            let target_file = Path::new(fp);
            if !is_unc_path(target_file) && target_file.exists() {
                let saved_position = saved_position_for_path(state, target_file);
                let dialect = state.current_dialect();
                let doc = read_document_in_scope_at_position(
                    target_file,
                    saved_position.as_ref(),
                    &ws.scope,
                    &dialect,
                )
                .ok();
                let pos = doc.as_ref().and_then(|d| {
                    d.path.as_deref().and_then(|p| {
                        state
                            .session
                            .lock()
                            .ok()
                            .and_then(|g| g.store.get_position(p))
                    })
                });
                (doc, pos)
            } else {
                (None, None)
            }
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Ok(FileMutationResponse {
            workspace: session.active.as_ref().map(|a| a.snapshot.clone()),
            workspaces: snapshots_of(&session.workspaces),
            recent_files: session.store.state().recent_files.clone(),
            favorite_files: session.store.state().favorite_files.clone(),
            active_changed: false,
            document: None,
            position: None,
            renamed_path: None,
            warning: None,
        });
    }

    let verified_fallback = fallback_ws.filter(|fb| {
        session.workspaces.iter().any(|ws| {
            ws.snapshot.kind == fb.snapshot.kind
                && paths_equal(
                    Path::new(&ws.snapshot.root_path),
                    Path::new(&fb.snapshot.root_path),
                )
        })
    });
    let commit_doc = if verified_fallback.is_some() {
        next_doc
    } else {
        None
    };

    let _ = session.store.update_and_save(|persisted| {
        persisted.last_target = verified_fallback.as_ref().map(|ws| WorkspaceTarget {
            kind: ws.snapshot.kind,
            path: ws.snapshot.root_path.clone(),
        });
        persisted.last_active_file = commit_doc.as_ref().and_then(|d| d.path.clone());
    });

    session.active = verified_fallback.clone();
    session.active_format = commit_doc.as_ref().map(|d| d.format);
    session.active_document_path = commit_doc
        .as_ref()
        .and_then(|d| d.path.as_deref())
        .map(PathBuf::from);
    session.pending_relative_link = None;
    state.sync_active_scope(verified_fallback.as_ref().map(|ws| ActiveScopeSnapshot {
        scope: ws.scope.clone(),
        active_format: session.active_format,
    }));

    let pos_out = if commit_doc.is_some() { next_pos } else { None };
    Ok(FileMutationResponse {
        workspace: verified_fallback.map(|w| w.snapshot),
        workspaces: snapshots_of(&session.workspaces),
        recent_files: session.store.state().recent_files.clone(),
        favorite_files: session.store.state().favorite_files.clone(),
        active_changed: true,
        document: commit_doc,
        position: pos_out,
        renamed_path: None,
        warning: None,
    })
}

#[tauri::command]
pub async fn clear_recent_files(app: AppHandle) -> Result<PruneRecentResponse, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        clear_recent_files_impl(&state)
    })
    .await
}

pub(crate) fn clear_recent_files_impl(state: &AppState) -> Result<PruneRecentResponse, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let mut removed_count = 0usize;
    session
        .store
        .update_and_save(|persisted| {
            removed_count = persisted.clear_recent_files();
        })
        .map_err(|err| err.to_string())?;
    Ok(PruneRecentResponse {
        recent_files: Vec::new(),
        removed_count,
    })
}

#[tauri::command]
pub async fn clear_library_records(
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<FileMutationResponse>, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    let stamp = state.register_request(session_epoch, request_seq);
    ensure_pdf_export_navigation_allowed(&state)?;

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .message("确定要清空当前书架吗？\n\n将移出所有已打开的文件与文件夹、最近阅读及收藏记录，不会删除本地原文件。")
        .title("确认清空书架")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "清空书架".to_string(),
            "取消".to_string(),
        ));
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.parent(&window);
    }

    let confirmed = run_blocking(move || Ok(dialog.blocking_show())).await?;
    if !confirmed {
        return Ok(None);
    }

    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = clear_library_records_with_stamp(stamp, &state)?;
        sync_watcher_from_state(&app, &state, None);
        Ok(Some(res))
    })
    .await
}

pub(crate) fn clear_library_records_with_stamp(
    stamp: RequestStamp,
    state: &AppState,
) -> Result<FileMutationResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let session = &mut *session;
    let roots = &session.workspaces;
    session
        .store
        .update_and_save(|persisted| {
            if !persisted.book_identities.is_empty() {
                let visible: HashSet<_> = roots
                    .iter()
                    .flat_map(|ws| ws.snapshot.visible_file_keys())
                    .collect();
                persisted.prune_unused_book_identities(|key| {
                    let doc = Path::new(key);
                    if !visible.contains(key) || !doc.is_file() {
                        return false;
                    }
                    let folders = roots
                        .iter()
                        .filter(|ws| ws.snapshot.kind == WorkspaceKind::Folder)
                        .map(|ws| Path::new(&ws.snapshot.root_path))
                        .filter(|root| path_is_within(doc, root));
                    matches!(state.annotations.has_sidecar(doc, folders), Ok(false))
                });
            }
            persisted.clear_library_records();
        })
        .map_err(|err| err.to_string())?;

    session.workspaces.clear();
    session.ephemeral_workspace = None;
    session.active = None;
    session.active_format = None;
    session.active_document_path = None;
    session.pending_relative_link = None;
    session.last_committed = stamp;
    state.prune_secondary_scope(&[]);
    state.sync_active_scope(None);

    Ok(FileMutationResponse {
        workspace: None,
        workspaces: Vec::new(),
        recent_files: session.store.state().recent_files.clone(),
        favorite_files: session.store.state().favorite_files.clone(),
        active_changed: true,
        document: None,
        position: None,
        renamed_path: None,
        warning: None,
    })
}

#[tauri::command]
pub async fn reset_reading_position(path: String, app: AppHandle) -> Result<bool, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        reset_reading_position_impl(&path, &state)
    })
    .await
}

pub(crate) fn reset_reading_position_impl(path: &str, state: &AppState) -> Result<bool, String> {
    if is_unc_path(Path::new(path)) {
        return Err("不支持操作网络路径或设备路径。".to_string());
    }
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let mut removed = false;
    session
        .store
        .update_and_save(|persisted| {
            removed = persisted.clear_position(path);
        })
        .map_err(|err| err.to_string())?;
    let reset_seq = state.next_position_save_seq();
    session.record_position_seq(position_seq_key(path), reset_seq);
    Ok(removed)
}

#[tauri::command]
pub async fn reveal_in_explorer(
    path: String,
    open_dir: Option<bool>,
    app: AppHandle,
) -> Result<(), String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let canonical = resolve_scoped_local_path(
            Path::new(&path),
            &state,
            ScopeCheckPolicy {
                allow_dirs: true,
                allow_recent: true,
                allow_favorite: true,
                require_supported_doc: false,
                opaque_error: "目标路径不在当前已打开工作区或最近阅读记录中，或不可用。",
            },
        )?;

        let display_path = normalize_display_path(&canonical);
        if display_path.chars().any(|ch| ch.is_control() || ch == '"') {
            return Err("路径包含非法字符，无法在资源管理器中显示。".to_string());
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let explorer_exe = std::env::var_os("SystemRoot")
                .map(|root| PathBuf::from(root).join("explorer.exe"))
                .filter(|p| p.is_file())
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows\explorer.exe"));
            let mut cmd = std::process::Command::new(explorer_exe);
            let is_drive_root = display_path.len() == 3
                && display_path.as_bytes()[0].is_ascii_alphabetic()
                && display_path.ends_with(":\\");
            if (open_dir == Some(true) && canonical.is_dir()) || is_drive_root {
                let cleaned = if is_drive_root {
                    display_path.as_str()
                } else {
                    display_path.trim_end_matches('\\')
                };
                if is_drive_root {
                    cmd.raw_arg(cleaned);
                } else {
                    cmd.raw_arg(format!("\"{cleaned}\""));
                }
            } else {
                let cleaned = display_path.trim_end_matches('\\');
                cmd.raw_arg(format!("/select,\"{cleaned}\""));
            }
            cmd.spawn()
                .map_err(|err| format!("无法打开资源管理器：{err}"))?;
            Ok(())
        }

        #[cfg(target_os = "macos")]
        {
            let mut cmd = std::process::Command::new("open");
            if open_dir == Some(true) && canonical.is_dir() {
                cmd.arg(&display_path);
            } else {
                cmd.arg("-R").arg(&display_path);
            }
            let mut child = cmd.spawn().map_err(|err| format!("无法打开访达：{err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }

        #[cfg(all(desktop, unix, not(target_os = "macos")))]
        {
            let target_dir = if canonical.is_dir() {
                canonical.as_path()
            } else {
                canonical.parent().unwrap_or(canonical.as_path())
            };
            let mut child = std::process::Command::new("xdg-open")
                .arg(target_dir)
                .spawn()
                .map_err(|err| format!("无法打开文件管理器：{err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }

        #[cfg(mobile)]
        {
            let _ = (canonical, display_path, open_dir);
            Err("移动端暂不支持打开系统文件管理器。".to_string())
        }
    })
    .await
}

#[tauri::command]
pub async fn rename_scoped_file(
    path: String,
    new_name: String,
    active_path: Option<String>,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FileMutationResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res =
            rename_scoped_file_with_stamp(&path, &new_name, active_path.as_deref(), stamp, &state)?;
        let next_active_doc = if res.active_changed {
            res.document.as_ref().and_then(|d| d.path.as_deref())
        } else {
            active_path.as_deref()
        };
        sync_watcher_from_state(&app, &state, next_active_doc);
        Ok(res)
    })
    .await
}

pub(super) fn rename_no_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};
        use windows_core::PCWSTR;

        let src_w: Vec<u16> = src
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_w: Vec<u16> = dst
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `src_w` and `dst_w` are null-terminated UTF-16 buffers valid for the call.
        unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                MOVE_FILE_FLAGS(0),
            )
        }
        .map_err(|err| std::io::Error::from_raw_os_error(err.code().0 & 0xFFFF))
    }

    #[cfg(unix)]
    {
        match fs::hard_link(src, dst) {
            Ok(()) => {
                if let Err(err) = fs::remove_file(src) {
                    let _ = fs::remove_file(dst);
                    return Err(err);
                }
                Ok(())
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::Unsupported
                        | std::io::ErrorKind::CrossesDevices
                        | std::io::ErrorKind::PermissionDenied
                ) =>
            {
                match fs::symlink_metadata(dst) {
                    Ok(_) => Err(std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        "destination already exists",
                    )),
                    Err(meta_err) if meta_err.kind() == std::io::ErrorKind::NotFound => {
                        fs::rename(src, dst)
                    }
                    Err(meta_err) => Err(meta_err),
                }
            }
            Err(err) => Err(err),
        }
    }
}

pub(crate) fn rename_scoped_file_with_stamp(
    path: &str,
    new_name: &str,
    active_path: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<FileMutationResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    state.ensure_library_writable()?;
    let valid_name = validate_new_file_name(new_name)?;
    let canonical = validate_mutable_document_target(Path::new(path), state, false)?;

    let parent = canonical
        .parent()
        .ok_or_else(|| "无法确定文件所在目录。".to_string())?;
    let dest = parent.join(&valid_name);
    let old_display = normalize_display_path(&canonical);
    let old_name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    // Block unconfirmed cross-format escalation from non-asset formats (.txt/.pdf/etc.) to
    // local-asset-bearing formats (.md/.html) in SingleFile mode (would unlock parent-dir mdasset://).
    let old_fmt = DocumentFormat::from_path(&canonical);
    let new_fmt = DocumentFormat::from_path(&dest);
    if !old_fmt.is_some_and(|f| f.supports_relative_local_assets())
        && new_fmt.is_some_and(|f| f.supports_relative_local_assets())
    {
        let covered_by_folder = state.get_workspaces().iter().any(|ws| {
            ws.snapshot.kind == WorkspaceKind::Folder && ws.scope.allows_document(&canonical)
        });
        if !covered_by_folder {
            return Err(
                "出于安全考虑，单文件模式下不支持将当前文档直接重命名为 Markdown 或 HTML 格式，请先打开所在文件夹后再操作。"
                    .to_string(),
            );
        }
    }

    // Distinguish true self/case-only rename from colliding distinct file (including symlinks).
    let dest_meta = match fs::symlink_metadata(&dest) {
        Ok(m) => Some(m),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(format!("检查目标文件名失败：{err}")),
    };
    let same_file_case = if dest_meta
        .as_ref()
        .is_some_and(|meta| meta.file_type().is_symlink())
    {
        false
    } else if paths_equal(&canonical, &dest) {
        true
    } else if dest_meta.is_some() {
        canonicalize_local_path(&dest)
            .map(|dest_canon| paths_equal(&canonical, &dest_canon))
            .unwrap_or(false)
    } else {
        false
    };
    if !same_file_case && dest_meta.is_some() {
        return Err("目标文件名已存在，请换一个名称。".to_string());
    }

    // Compute `active_changed` against BOTH caller path AND authoritative backend active path.
    let active_changed = active_path_matches_target(active_path, &canonical)
        || state
            .get_active_document_path()
            .is_some_and(|p| paths_equal(&p, &canonical));

    let portable_root = resolve_portable_root_for_doc(&canonical, state, true);
    let mut has_annotations = false;
    if old_name != valid_name {
        // Check both stores before touching the original file. A repaired
        // sidecar can then be retried with the exact same rename operation.
        has_annotations = state
            .annotations
            .validate_rename_source(&canonical, portable_root.as_deref())
            .map_err(|e| format!("无法读取原文批注，已取消重命名。请检查批注文件后重试：{e}"))?;
        let rename_res = if same_file_case {
            fs::rename(&canonical, &dest)
        } else {
            rename_no_replace(&canonical, &dest)
        };
        rename_res.map_err(|err| {
            if err.kind() == std::io::ErrorKind::AlreadyExists {
                "目标文件名已存在，请换一个名称。".to_string()
            } else {
                format!("重命名失败：{err}")
            }
        })?;
    }
    let new_canonical = canonicalize_local_path(&dest).unwrap_or_else(|_| dest.clone());
    let new_display = normalize_display_path(&new_canonical);

    let current_workspaces = state.get_workspaces();
    let refreshed_workspaces = rescan_workspaces_after_mutation(
        &current_workspaces,
        Some((&canonical, &new_canonical)),
        None,
    );

    let new_owning = refreshed_workspaces
        .iter()
        .find(|ws| ws.scope.allows_document(&new_canonical))
        .cloned();

    let (next_doc, next_pos) = if active_changed {
        if let Some(ref owning) = new_owning {
            let saved_position = saved_position_for_path(state, &canonical);
            let dialect = state.current_dialect();
            match read_document_in_scope_at_position(
                &new_canonical,
                saved_position.as_ref(),
                &owning.scope,
                &dialect,
            ) {
                Ok(doc) => (Some(doc), None),
                Err(err) => {
                    // Roll back rename when changing extensions makes the active document unreadable.
                    if old_name != valid_name {
                        if let Err(rollback_err) = rename_no_replace(&dest, &canonical) {
                            return Err(format!(
                                "重命名后无法读取该文档，且自动恢复原文件名失败（目标路径已存在或被占用；原错误：{err}；回滚错误：{rollback_err}）"
                            ));
                        }
                    }
                    return Err(format!(
                        "重命名后无法读取该文档（已自动恢复原文件名）：{err}"
                    ));
                }
            }
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let new_title_opt = next_doc.as_ref().map(|d| d.title.as_str());
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let save = ensure_pdf_export_navigation_allowed(state).and_then(|()| {
        session
            .store
            .update_and_save(|persisted| {
                persisted.rename_file_history_with_annotations(
                    &old_display,
                    &new_display,
                    &valid_name,
                    new_title_opt,
                    has_annotations,
                );
            })
            .map_err(|e| e.to_string())
    });
    if let Err(err) = save {
        // No annotation file has moved yet. Do not replace a new file at the old path.
        if old_name != valid_name {
            let rollback = if same_file_case {
                fs::rename(&dest, &canonical)
            } else {
                rename_no_replace(&dest, &canonical)
            };
            if let Err(revert) = rollback {
                return Err(format!("文件已改名为 {new_display}，阅读记录仍在 {old_display}。保存失败：{err}。恢复原名失败：{revert}"));
            }
        }
        return Err(format!("无法保存阅读记录，已保留原文件名：{err}"));
    }
    // A worker may have resolved either path just before the rename.
    let barrier = state.next_position_save_seq();
    session.record_position_seq(position_seq_key(&old_display), barrier);
    session.record_position_seq(position_seq_key(&new_display), barrier);
    let mut warning = None;
    if !paths_equal(&canonical, &new_canonical) || old_name != valid_name {
        if let Err(err) = state.annotations.rename_document_with_root(
            &canonical,
            &new_canonical,
            portable_root.as_deref(),
        ) {
            warning = Some(format!("已重命名为 {valid_name}，但批注未完整迁移。请保留原路径 {old_display} 的批注文件：{err}"));
        }
    }

    // Patch matching workspaces inside the *current* `session.workspaces` so concurrent opens/closes aren't lost.
    let mut merged: Vec<ActiveWorkspace> = Vec::with_capacity(session.workspaces.len());
    for cur in &session.workspaces {
        let cur_root = Path::new(&cur.snapshot.root_path);
        let match_root = if cur.snapshot.kind == WorkspaceKind::SingleFile
            && paths_equal(cur_root, &canonical)
        {
            new_canonical.as_path()
        } else {
            cur_root
        };
        if let Some(refreshed) = refreshed_workspaces.iter().find(|ws| {
            ws.snapshot.kind == cur.snapshot.kind
                && paths_equal(Path::new(&ws.snapshot.root_path), match_root)
        }) {
            merged.push(refreshed.clone());
        } else {
            merged.push(cur.clone());
        }
    }
    session.workspaces = merged;

    let is_current = !state.is_request_stale(stamp) && stamp >= session.last_committed;
    let effective_active_changed = active_changed && is_current;

    if is_current {
        if active_changed {
            session.active = new_owning.clone();
            session.active_format = next_doc.as_ref().map(|d| d.format);
            session.active_document_path = next_doc
                .as_ref()
                .and_then(|d| d.path.as_deref())
                .map(PathBuf::from);
            session.pending_relative_link = None;
        } else if let Some(cur_active) = session.active.as_ref() {
            let cur_root = PathBuf::from(&cur_active.snapshot.root_path);
            let target_root = if cur_active.snapshot.kind == WorkspaceKind::SingleFile
                && paths_equal(&cur_root, &canonical)
            {
                new_canonical.clone()
            } else {
                cur_root
            };
            let matched = session
                .workspaces
                .iter()
                .find(|ws| {
                    ws.snapshot.kind == cur_active.snapshot.kind
                        && paths_equal(Path::new(&ws.snapshot.root_path), &target_root)
                })
                .cloned();
            if let Some(ws) = matched {
                let was_renamed_single = cur_active.snapshot.kind == WorkspaceKind::SingleFile
                    && paths_equal(Path::new(&cur_active.snapshot.root_path), &canonical);
                session.active = Some(ws);
                if was_renamed_single {
                    session.active_document_path = Some(new_canonical.clone());
                    session.active_format = DocumentFormat::from_path(&new_canonical);
                }
            } else {
                // Never carry a stale `active_format` onto a different fallback workspace!
                session.active = session.workspaces.first().cloned();
                session.active_format = None;
                session.active_document_path = None;
            }
        }
        session.last_committed = stamp;
        state.sync_active_scope(session.active.as_ref().and_then(|a| {
            if session.active_format.is_some() || a.snapshot.kind == WorkspaceKind::Folder {
                Some(ActiveScopeSnapshot {
                    scope: a.scope.clone(),
                    active_format: session.active_format,
                })
            } else {
                None
            }
        }));
    } else if let Some(cur_active) = session.active.as_ref().cloned() {
        // Keep `session.active` and `active_scope` referentially consistent with `session.workspaces`
        // even when a concurrent request bumped `latest_request_seq` after the disk rename.
        if cur_active.snapshot.kind == WorkspaceKind::SingleFile
            && paths_equal(Path::new(&cur_active.snapshot.root_path), &canonical)
        {
            let replacement = session
                .workspaces
                .iter()
                .find(|ws| {
                    ws.snapshot.kind == WorkspaceKind::SingleFile
                        && paths_equal(Path::new(&ws.snapshot.root_path), &new_canonical)
                })
                .cloned();
            session.active = replacement;
            session.active_document_path = session.active.as_ref().map(|_| new_canonical.clone());
            session.active_format = session
                .active
                .as_ref()
                .and_then(|_| DocumentFormat::from_path(&new_canonical));
            state.sync_active_scope(session.active.as_ref().map(|a| ActiveScopeSnapshot {
                scope: a.scope.clone(),
                active_format: session.active_format,
            }));
        } else if session
            .active_document_path
            .as_deref()
            .is_some_and(|p| paths_equal(p, &canonical))
        {
            session.active_document_path = Some(new_canonical.clone());
            session.active_format = DocumentFormat::from_path(&new_canonical);
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope: cur_active.scope.clone(),
                active_format: session.active_format,
            }));
        }
    }

    let replacement = {
        let new_fmt = DocumentFormat::from_path(&new_canonical);
        new_fmt.and_then(|fmt| {
            WorkspaceScope::from_single_file(&new_canonical)
                .ok()
                .map(|next_scope| ActiveScopeSnapshot {
                    scope: next_scope,
                    active_format: Some(fmt),
                })
        })
    };
    state.update_secondary_single_file_if_matches(&canonical, replacement);
    state.prune_secondary_scope(&session.workspaces);

    let active_snapshot = session.active.as_ref().map(|a| a.snapshot.clone());
    let pos = if effective_active_changed {
        session.store.get_position(&new_display).or(next_pos)
    } else {
        None
    };

    Ok(FileMutationResponse {
        workspace: active_snapshot,
        workspaces: snapshots_of(&session.workspaces),
        recent_files: session.store.state().recent_files.clone(),
        favorite_files: session.store.state().favorite_files.clone(),
        active_changed: effective_active_changed,
        document: if effective_active_changed {
            next_doc
        } else {
            None
        },
        position: pos,
        renamed_path: Some(new_display),
        warning,
    })
}

#[cfg(desktop)]
fn move_file_to_recycle_bin(canonical: &Path) -> Result<(), String> {
    let display = normalize_display_path(canonical);
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        use windows::Win32::Storage::FileSystem::GetVolumePathNameW;
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
            COINIT_DISABLE_OLE1DDE,
        };
        use windows::Win32::UI::Shell::{
            FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName,
            FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE, FOF_NOCONFIRMATION, FOF_NOERRORUI,
            FOF_NORECURSION, FOF_SILENT,
        };
        use windows_core::PCWSTR;
        use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};

        let mut wide_path: Vec<u16> = display.encode_utf16().collect();
        wide_path.push(0);

        let perform = move || -> Result<(), String> {
            // Resolve true volume mount root (handles directory mount points) before querying Recycle Bin.
            let mut vol_buf = vec![0u16; 32768];
            // SAFETY: `wide_path` is null-terminated UTF-16 and `vol_buf` is valid writable memory.
            let vol_ok = unsafe { GetVolumePathNameW(PCWSTR(wide_path.as_ptr()), &mut vol_buf) };
            if vol_ok.is_err() {
                return Err(
                    "无法确认目标磁盘是否支持系统回收站，已取消删除以防止文件被永久移除。"
                        .to_string(),
                );
            }
            let mut info = SHQUERYRBINFO {
                cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
                i64Size: 0,
                i64NumItems: 0,
            };
            // SAFETY: `vol_buf` contains a null-terminated volume root path from `GetVolumePathNameW`.
            let query_hr = unsafe { SHQueryRecycleBinW(vol_buf.as_ptr(), &mut info) };
            if query_hr < 0 {
                return Err(
                    "目标磁盘不支持系统回收站，已取消删除以防止文件被永久移除。".to_string()
                );
            }

            // Inner scope ensures all COM interface pointers drop BEFORE `CoUninitialize`.
            let op_result: Result<(), String> = (|| {
                // SAFETY: Executed on an initialized STA thread.
                let op: IFileOperation =
                    unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL) }
                        .map_err(|err| format!("无法创建系统回收站操作对象：{err}"))?;
                let flags = FOFX_RECYCLEONDELETE
                    | FOFX_ADDUNDORECORD
                    | FOF_NOCONFIRMATION
                    | FOF_SILENT
                    | FOF_NOERRORUI
                    | FOF_NORECURSION;
                unsafe { op.SetOperationFlags(flags) }
                    .map_err(|err| format!("设置回收站操作标志失败：{err}"))?;
                let item: IShellItem =
                    unsafe { SHCreateItemFromParsingName(PCWSTR(wide_path.as_ptr()), None) }
                        .map_err(|err| format!("无法定位待删除文件：{err}"))?;
                unsafe { op.DeleteItem(&item, None) }
                    .map_err(|err| format!("登记回收站删除操作失败：{err}"))?;
                unsafe { op.PerformOperations() }.map_err(|err| {
                    format!(
                        "移入回收站失败（可能因未启用回收站、超过配额或文件被占用），已取消操作以防永久删除：{err}"
                    )
                })?;
                let aborted = unsafe { op.GetAnyOperationsAborted() }
                    .map_err(|err| format!("检查回收站操作结果失败：{err}"))?;
                if aborted.as_bool() {
                    return Err(
                        "移入回收站操作被系统中止（可能无法安全放入回收站或文件被占用），文件未被永久删除。"
                            .to_string(),
                    );
                }
                Ok(())
            })();
            op_result
        };

        // SAFETY: Initializes COM STA for `IFileOperation`.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr == RPC_E_CHANGED_MODE {
            let handle = std::thread::spawn(move || {
                // SAFETY: Fresh thread has no COM apartment initialized yet.
                let thread_hr = unsafe {
                    CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
                };
                if thread_hr.is_err() {
                    return Err("无法初始化系统回收站组件。".to_string());
                }
                let res = perform();
                // SAFETY: Matches successful `CoInitializeEx` on this thread; COM objects already dropped inside `perform`.
                unsafe { CoUninitialize() };
                res
            });
            return handle
                .join()
                .map_err(|_| "移入回收站任务异常终止。".to_string())?;
        }
        if hr.is_err() {
            return Err("无法初始化系统回收站组件。".to_string());
        }
        let res = perform();
        // SAFETY: Matches successful `CoInitializeEx` above; COM objects already dropped inside `perform`.
        unsafe { CoUninitialize() };
        res
    }

    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "tell application \"Finder\" to delete POSIX file (item 1 of argv)",
                "-e",
                "end run",
                "--",
                &display,
            ])
            .status()
            .map_err(|err| format!("移入废纸篓失败：{err}"))?;
        if !status.success() {
            return Err("移入废纸篓失败。".to_string());
        }
        Ok(())
    }

    #[cfg(all(desktop, unix, not(target_os = "macos")))]
    {
        let status = std::process::Command::new("gio")
            .args(["trash", "--", &display])
            .status()
            .map_err(|err| format!("移入回收站失败：{err}"))?;
        if !status.success() {
            return Err("移入回收站失败。".to_string());
        }
        Ok(())
    }

    #[cfg(mobile)]
    {
        let _ = display;
        fs::remove_file(canonical).map_err(|err| format!("移除已导入文档失败：{err}"))
    }
}

fn validate_trash_target(path: &str, state: &AppState) -> Result<PathBuf, String> {
    validate_mutable_document_target(Path::new(path), state, true)
}

#[tauri::command]
pub async fn trash_scoped_file(
    path: String,
    active_path: Option<String>,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<FileMutationResponse>, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    let stamp = state.register_request(session_epoch, request_seq);
    let canonical = {
        let state = app.state::<AppState>();
        validate_trash_target(&path, &state)?
    };
    let display = normalize_display_path(&canonical);
    let file_name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| display.clone());

    #[cfg(mobile)]
    let (dialog_title, dialog_msg, confirm_label) = (
        "确认永久移除副本",
        format!(
            "确定要永久删除书架中的本地副本吗？\n\n{}\n{}\n\n不会影响原位置的文件，删除后无法恢复。",
            file_name, display
        ),
        "永久删除".to_string(),
    );
    #[cfg(desktop)]
    let (dialog_title, dialog_msg, confirm_label) = (
        "确认移入回收站",
        format!(
            "确定要将以下文件移入回收站吗？\n\n{}\n{}\n\n批注会单独归档。将原文件从回收站还原到原路径后，重新打开可恢复匹配的批注。",
            file_name, display
        ),
        "移入回收站".to_string(),
    );

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .message(dialog_msg)
        .title(dialog_title)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            confirm_label,
            "取消".to_string(),
        ));
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.parent(&window);
    }

    let confirmed = run_blocking(move || Ok(dialog.blocking_show())).await?;
    if !confirmed {
        return Ok(None);
    }

    #[cfg(mobile)]
    let mobile_lib_canon = {
        let lib_dir = crate::mobile_io::mobile_library_dir(&app)?;
        canonicalize_local_path(&lib_dir)
            .map_err(|_| "书架目录不存在或不可访问，已取消删除。".to_string())?
    };

    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = trash_scoped_file_with_deleter_confirmed(
            &path,
            Some(&canonical),
            active_path.as_deref(),
            stamp,
            &state,
            |target| {
                #[cfg(mobile)]
                {
                    if !path_is_within(target, &mobile_lib_canon) {
                        return Err("仅允许删除已导入到应用书架目录中的副本。".to_string());
                    }
                    fs::remove_file(target).map_err(|err| format!("移除已导入文档失败：{err}"))
                }
                #[cfg(desktop)]
                {
                    move_file_to_recycle_bin(target)
                }
            },
        )?;
        let next_active_doc = if res.active_changed {
            res.document.as_ref().and_then(|d| d.path.as_deref())
        } else {
            active_path.as_deref()
        };
        sync_watcher_from_state(&app, &state, next_active_doc);
        Ok(Some(res))
    })
    .await
}

#[cfg(test)]
pub(crate) fn trash_scoped_file_with_deleter<F>(
    path: &str,
    active_path: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
    deleter: F,
) -> Result<FileMutationResponse, String>
where
    F: FnOnce(&Path) -> Result<(), String>,
{
    trash_scoped_file_with_deleter_confirmed(path, None, active_path, stamp, state, deleter)
}

pub(crate) fn trash_scoped_file_with_deleter_confirmed<F>(
    path: &str,
    expected_canonical: Option<&Path>,
    active_path: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
    deleter: F,
) -> Result<FileMutationResponse, String>
where
    F: FnOnce(&Path) -> Result<(), String>,
{
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    state.ensure_library_writable()?;
    // Re-validate right before deletion to prevent TOCTOU scope drift or dialog target swap.
    let canonical = validate_trash_target(path, state)?;
    if let Some(expected) = expected_canonical {
        if !paths_equal(&canonical, expected) {
            return Err("目标文件在确认期间已发生变化，已取消删除。".to_string());
        }
    }
    let display = normalize_display_path(&canonical);

    // Compute `active_changed` against BOTH caller path AND authoritative backend active path.
    let active_changed = active_path_matches_target(active_path, &canonical)
        || state
            .get_active_document_path()
            .is_some_and(|p| paths_equal(&p, &canonical));

    let portable_root = resolve_portable_root_for_doc(&canonical, state, true);
    #[cfg(not(mobile))]
    state
        .annotations
        .trash_with_archive(&canonical, portable_root.as_deref(), deleter)?;
    #[cfg(mobile)]
    {
        deleter(&canonical)?;
        if let Err(err) = state
            .annotations
            .remove_document_with_root(&canonical, portable_root.as_deref())
        {
            eprintln!("Failed to remove trashed file annotations: {err}");
        }
    }

    let current_workspaces = state.get_workspaces();
    let refreshed_workspaces =
        rescan_workspaces_after_mutation(&current_workspaces, None, Some(&canonical));

    let mut fallback_ws: Option<ActiveWorkspace> = None;
    let mut next_doc: Option<RenderedDocument> = None;
    if active_changed {
        let cur_active_root = state
            .get_active_workspace()
            .map(|a| PathBuf::from(a.snapshot.root_path));
        fallback_ws = cur_active_root
            .as_deref()
            .and_then(|root| {
                refreshed_workspaces
                    .iter()
                    .find(|ws| paths_equal(Path::new(&ws.snapshot.root_path), root))
                    .cloned()
            })
            .or_else(|| {
                refreshed_workspaces
                    .iter()
                    .find(|ws| ws.snapshot.initial_file.is_some())
                    .cloned()
            })
            .or_else(|| refreshed_workspaces.first().cloned());

        if let Some(ref ws) = fallback_ws {
            let next_file = ws
                .snapshot
                .initial_file
                .as_deref()
                .or_else(|| first_file_in_nodes(&ws.snapshot.tree));
            if let Some(fp) = next_file {
                let target_file = Path::new(fp);
                if !is_unc_path(target_file) && target_file.exists() {
                    let saved_position = saved_position_for_path(state, target_file);
                    let dialect = state.current_dialect();
                    next_doc = read_document_in_scope_at_position(
                        target_file,
                        saved_position.as_ref(),
                        &ws.scope,
                        &dialect,
                    )
                    .ok();
                }
            }
        }
    }

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    ensure_pdf_export_navigation_allowed(state)?;
    let is_current = !state.is_request_stale(stamp) && stamp >= session.last_committed;
    let effective_active_changed = active_changed && is_current;

    let _ = session.store.update_and_save(|persisted| {
        persisted.remove_file_history(&display);
        if effective_active_changed {
            persisted.last_target = fallback_ws.as_ref().map(|ws| WorkspaceTarget {
                kind: ws.snapshot.kind,
                path: ws.snapshot.root_path.clone(),
            });
            persisted.last_active_file = next_doc.as_ref().and_then(|d| d.path.clone());
        }
    });

    session.record_position_seq(position_seq_key(&display), state.next_position_save_seq());

    // Patch matching workspaces inside current `session.workspaces` (removing deleted SingleFile root).
    let mut merged: Vec<ActiveWorkspace> = Vec::with_capacity(session.workspaces.len());
    for cur in &session.workspaces {
        let cur_root = Path::new(&cur.snapshot.root_path);
        if cur.snapshot.kind == WorkspaceKind::SingleFile && paths_equal(cur_root, &canonical) {
            continue;
        }
        if let Some(refreshed) = refreshed_workspaces.iter().find(|ws| {
            ws.snapshot.kind == cur.snapshot.kind
                && paths_equal(Path::new(&ws.snapshot.root_path), cur_root)
        }) {
            merged.push(refreshed.clone());
        } else {
            merged.push(cur.clone());
        }
    }
    session.workspaces = merged;
    state.prune_secondary_scope(&session.workspaces);

    if is_current {
        if active_changed {
            session.active = fallback_ws;
            session.active_format = next_doc.as_ref().map(|d| d.format);
            session.active_document_path = next_doc
                .as_ref()
                .and_then(|d| d.path.as_deref())
                .map(PathBuf::from);
            session.pending_relative_link = None;
        } else if let Some(cur_active) = session.active.as_ref() {
            let cur_root = PathBuf::from(&cur_active.snapshot.root_path);
            let matched = session
                .workspaces
                .iter()
                .find(|ws| {
                    ws.snapshot.kind == cur_active.snapshot.kind
                        && paths_equal(Path::new(&ws.snapshot.root_path), &cur_root)
                })
                .cloned();
            if let Some(ws) = matched {
                session.active = Some(ws);
            } else {
                session.active = session.workspaces.first().cloned();
                session.active_format = None;
                session.active_document_path = None;
            }
        }
        session.last_committed = stamp;
        state.sync_active_scope(session.active.as_ref().and_then(|a| {
            if session.active_format.is_some() || a.snapshot.kind == WorkspaceKind::Folder {
                Some(ActiveScopeSnapshot {
                    scope: a.scope.clone(),
                    active_format: session.active_format,
                })
            } else {
                None
            }
        }));
    } else if let Some(cur_active) = session.active.as_ref().cloned() {
        // Keep `session.active` and `active_scope` referentially consistent after disk deletion.
        if cur_active.snapshot.kind == WorkspaceKind::SingleFile
            && paths_equal(Path::new(&cur_active.snapshot.root_path), &canonical)
        {
            session.active = None;
            session.active_format = None;
            session.active_document_path = None;
            state.sync_active_scope(None);
        } else if session
            .active_document_path
            .as_deref()
            .is_some_and(|p| paths_equal(p, &canonical))
        {
            session.active_document_path = None;
            session.active_format = None;
            state.sync_active_scope(if cur_active.snapshot.kind == WorkspaceKind::Folder {
                Some(ActiveScopeSnapshot {
                    scope: cur_active.scope.clone(),
                    active_format: None,
                })
            } else {
                None
            });
        }
    }

    state.prune_secondary_scope(&session.workspaces);
    let active_snapshot = session.active.as_ref().map(|a| a.snapshot.clone());
    let pos = if effective_active_changed {
        next_doc
            .as_ref()
            .and_then(|d| d.path.as_deref())
            .and_then(|p| session.store.get_position(p))
    } else {
        None
    };

    Ok(FileMutationResponse {
        workspace: active_snapshot,
        workspaces: snapshots_of(&session.workspaces),
        recent_files: session.store.state().recent_files.clone(),
        favorite_files: session.store.state().favorite_files.clone(),
        active_changed: effective_active_changed,
        document: if effective_active_changed {
            next_doc
        } else {
            None
        },
        position: pos,
        renamed_path: None,
        warning: None,
    })
}

#[tauri::command]
pub async fn toggle_favorite_file(
    path: String,
    title: Option<String>,
    app: AppHandle,
) -> Result<ToggleFavoriteResponse, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        toggle_favorite_file_impl(&path, title.as_deref(), &state)
    })
    .await
}

pub(crate) fn toggle_favorite_file_impl(
    path: &str,
    title: Option<&str>,
    state: &AppState,
) -> Result<ToggleFavoriteResponse, String> {
    // Allow unpinning an already-favorited document even if it was deleted on disk.
    {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if session.store.is_favorite(path) {
            session
                .store
                .update_and_save(|persisted| {
                    persisted.remove_favorite(path);
                })
                .map_err(|err| err.to_string())?;
            return Ok(ToggleFavoriteResponse {
                is_favorite: false,
                favorite_files: session.store.state().favorite_files.clone(),
            });
        }
    }

    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: "目标文档不在当前已打开工作区或最近阅读记录中，或不可收藏。",
        },
    )?;

    let owning = state.find_workspace_for_document(&canonical);

    let display = normalize_display_path(&canonical);
    let file_name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| display.clone());
    let fallback_stem = canonical
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_name.clone());

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let recent_match = session.store.find_recent(&display);
    let resolved_title = title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .or_else(|| {
            recent_match
                .as_ref()
                .map(|r| r.title.trim())
                .filter(|t| !t.is_empty())
                .map(str::to_string)
        })
        .unwrap_or(fallback_stem);

    let ws_target = owning
        .map(|ws| WorkspaceTarget {
            kind: ws.snapshot.kind,
            path: ws.snapshot.root_path,
        })
        .or_else(|| {
            recent_match.as_ref().and_then(|r| {
                Some(WorkspaceTarget {
                    kind: r.workspace_kind?,
                    path: r.workspace_root.clone()?,
                })
            })
        })
        .or_else(|| {
            Some(WorkspaceTarget {
                kind: WorkspaceKind::SingleFile,
                path: display.clone(),
            })
        });

    let mut added = false;
    session
        .store
        .update_and_save(|persisted| {
            added =
                persisted.toggle_favorite(display, resolved_title, file_name, ws_target.as_ref());
        })
        .map_err(|err| err.to_string())?;

    Ok(ToggleFavoriteResponse {
        is_favorite: added,
        favorite_files: session.store.state().favorite_files.clone(),
    })
}

#[tauri::command]
pub async fn open_favorite_file(
    path: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = open_favorite_file_with_stamp(&path, stamp, &state)?;
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
        Ok(res)
    })
    .await
}

pub(crate) fn open_favorite_file_with_stamp(
    path: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    let favorite_entry = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.find_favorite(path)
    };
    let favorite_entry =
        favorite_entry.ok_or_else(|| format!("File is not in favorites: {path}"))?;

    let target_file = Path::new(&favorite_entry.path);
    if is_unc_path(target_file) {
        return Err(format!(
            "Network (UNC) or device paths are not supported: {}",
            favorite_entry.path
        ));
    }
    let meta = fs::symlink_metadata(target_file).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!("Favorite file no longer exists: {}", favorite_entry.path)
        } else {
            format!("Unable to inspect favorite file: {err}")
        }
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("Favorite target must be a regular local file (not a symlink).".to_string());
    }

    let canonical_target = canonicalize_local_path(target_file).map_err(|err| err.to_string())?;
    if path_has_reparse_point_component(target_file)
        || !paths_equal(&canonical_target, Path::new(&favorite_entry.path))
    {
        return Err("收藏路径已变化或经过重解析点，已拒绝打开。".to_string());
    }
    let canonical_target_str = normalize_display_path(&canonical_target);

    if let Some(owning) = state.find_workspace_for_document(&canonical_target) {
        if Path::new(&owning.snapshot.root_path).exists() {
            let saved_position = saved_position_for_path(state, &canonical_target);
            let dialect = state.current_dialect();
            let document = read_document_in_scope_at_position(
                &canonical_target,
                saved_position.as_ref(),
                &owning.scope,
                &dialect,
            )
            .map_err(|err| err.to_string())?;
            let (position, recent_files) = record_document_open(state, &document, &owning, stamp)?;
            let workspaces = snapshots_of(&state.get_workspaces());
            return Ok(OpenTargetResponse {
                workspace: owning.snapshot,
                workspaces,
                document: Some(document),
                position,
                recent_files,
                opened_file_explicitly: true,
                shelf_import: None,
            });
        }
    }

    if favorite_entry.workspace_kind == Some(WorkspaceKind::Folder) {
        if let Some(root_str) = favorite_entry.workspace_root.as_deref() {
            let root_path = Path::new(root_str);
            if !is_unc_path(root_path)
                && fs::symlink_metadata(root_path)
                    .is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir())
            {
                if let Ok(candidate_ws) = open_target(root_path) {
                    if contains_file(&candidate_ws, &canonical_target_str) {
                        match open_workspace_internal_with_options(
                            root_path,
                            Some(&canonical_target_str),
                            false,
                            stamp,
                            state,
                        ) {
                            Ok(opened) => {
                                if opened
                                    .document
                                    .as_ref()
                                    .and_then(|d| d.path.as_deref())
                                    .is_some_and(|p| paths_equal(Path::new(p), &canonical_target))
                                {
                                    return Ok(opened);
                                }
                            }
                            Err(err) if err == STALE_REQUEST_ERR => return Err(err),
                            Err(_) => {}
                        }
                    }
                }
            }
        }
    }

    open_workspace_internal_with_options(
        target_file,
        Some(&canonical_target_str),
        false,
        stamp,
        state,
    )
}
