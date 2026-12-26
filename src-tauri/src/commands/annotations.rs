use super::*;

pub(super) fn validate_scoped_annotation_doc(
    path: &str,
    state: &AppState,
) -> Result<PathBuf, String> {
    resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: false,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: "目标文档不在当前已打开工作区内或不可用。",
        },
    )
}

pub(super) fn resolve_portable_root_for_doc(
    canonical: &Path,
    state: &AppState,
    always_if_folder_has_portable_dir: bool,
) -> Option<PathBuf> {
    let storage_mode = state
        .session
        .lock()
        .ok()
        .map(|s| s.store.state().annotation_storage)
        .unwrap_or(AnnotationStorageMode::AppData);
    if !always_if_folder_has_portable_dir
        && storage_mode != AnnotationStorageMode::WorkspacePortable
    {
        return None;
    }

    let matching_folders: Vec<(usize, PathBuf)> = state
        .get_workspaces()
        .into_iter()
        .filter(|ws| ws.snapshot.kind == WorkspaceKind::Folder)
        .filter_map(|ws| {
            let root = PathBuf::from(&ws.snapshot.root_path);
            if path_is_within(canonical, &root)
                && !path_has_ignored_dir_relative_to(canonical, &root)
            {
                if always_if_folder_has_portable_dir {
                    let ann_dir = root
                        .join(PORTABLE_REED_DIR)
                        .join(PORTABLE_ANNOTATIONS_SUBDIR);
                    if !ann_dir.exists() {
                        return None;
                    }
                }
                Some((root.components().count(), root))
            } else {
                None
            }
        })
        .collect();

    matching_folders
        .into_iter()
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, root)| root)
}

#[tauri::command]
pub async fn list_annotations(path: String, app: AppHandle) -> Result<Vec<Annotation>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        list_annotations_impl(&path, &state)
    })
    .await
}

pub(crate) fn list_annotations_impl(
    path: &str,
    state: &AppState,
) -> Result<Vec<Annotation>, String> {
    let canonical = validate_scoped_annotation_doc(path, state)?;
    let portable_root = resolve_portable_root_for_doc(&canonical, state, false);
    state
        .annotations
        .list_with_root(&canonical, portable_root.as_deref())
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn create_annotation(
    path: String,
    anchor: AnnotationAnchor,
    color: HighlightColor,
    note: String,
    app: AppHandle,
) -> Result<Annotation, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        create_annotation_impl(&path, anchor, color, note, &state)
    })
    .await
}

pub(crate) fn create_annotation_impl(
    path: &str,
    anchor: AnnotationAnchor,
    color: HighlightColor,
    note: String,
    state: &AppState,
) -> Result<Annotation, String> {
    let canonical = validate_scoped_annotation_doc(path, state)?;
    let portable_root = resolve_portable_root_for_doc(&canonical, state, false);
    state
        .annotations
        .create_with_root(&canonical, portable_root.as_deref(), anchor, color, note)
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn update_annotation(
    path: String,
    id: String,
    color: Option<HighlightColor>,
    note: Option<String>,
    app: AppHandle,
) -> Result<Annotation, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        update_annotation_impl(&path, &id, color, note, &state)
    })
    .await
}

pub(crate) fn update_annotation_impl(
    path: &str,
    id: &str,
    color: Option<HighlightColor>,
    note: Option<String>,
    state: &AppState,
) -> Result<Annotation, String> {
    let canonical = validate_scoped_annotation_doc(path, state)?;
    let portable_root = resolve_portable_root_for_doc(&canonical, state, false);
    state
        .annotations
        .update_with_root(&canonical, portable_root.as_deref(), id, color, note)
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn delete_annotation(path: String, id: String, app: AppHandle) -> Result<bool, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        delete_annotation_impl(&path, &id, &state)
    })
    .await
}

pub(crate) fn delete_annotation_impl(
    path: &str,
    id: &str,
    state: &AppState,
) -> Result<bool, String> {
    let canonical = validate_scoped_annotation_doc(path, state)?;
    let portable_root = resolve_portable_root_for_doc(&canonical, state, false);
    state
        .annotations
        .delete_with_root(&canonical, portable_root.as_deref(), id)
        .map_err(|err| err.to_string())
}

fn build_annotations_markdown_export(
    path: &str,
    doc_title: Option<&str>,
    state: &AppState,
) -> Result<(String, String), String> {
    let canonical = validate_scoped_annotation_doc(path, state)?;
    let portable_root = resolve_portable_root_for_doc(&canonical, state, false);
    let items = state
        .annotations
        .list_with_root(&canonical, portable_root.as_deref())
        .map_err(|err| err.to_string())?;
    if items.is_empty() {
        return Err("当前文档还没有批注可导出。".to_string());
    }
    let fallback_stem = canonical
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty());
    let title = doc_title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(fallback_stem.as_deref())
        .unwrap_or("未命名文档");
    let display_path = normalize_display_path(&canonical);
    let md = render_annotations_markdown(title, &display_path, &items);
    let file_stem = fallback_stem.as_deref().unwrap_or("annotations");
    let default_file_name = format!("{}-批注.md", sanitize_export_file_stem(file_stem));
    Ok((md, default_file_name))
}

#[tauri::command]
pub async fn export_annotations_markdown(
    path: String,
    doc_title: Option<String>,
    app: AppHandle,
) -> Result<String, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        export_annotations_markdown_impl(&path, doc_title.as_deref(), &state)
    })
    .await
}

pub(crate) fn export_annotations_markdown_impl(
    path: &str,
    doc_title: Option<&str>,
    state: &AppState,
) -> Result<String, String> {
    build_annotations_markdown_export(path, doc_title, state).map(|(md, _)| md)
}

pub(super) fn sanitize_export_file_stem(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']);
    let head = trimmed.split_once('.').map(|(s, _)| s).unwrap_or(trimmed);
    if trimmed.is_empty() || head.is_empty() || is_windows_reserved_stem(head) {
        "annotations".to_string()
    } else {
        trimmed.chars().take(120).collect()
    }
}

#[tauri::command]
pub async fn list_all_annotations(
    color_filter: Option<HighlightColor>,
    query: Option<String>,
    app: AppHandle,
) -> Result<GlobalAnnotationsResponse, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        list_all_annotations_impl(color_filter, query.as_deref(), &state)
    })
    .await
}

pub(crate) fn list_all_annotations_impl(
    color_filter: Option<HighlightColor>,
    query: Option<&str>,
    state: &AppState,
) -> Result<GlobalAnnotationsResponse, String> {
    let (workspaces, recent_titles, meta_titles) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let mut rec_titles: HashMap<String, String> = HashMap::new();
        for r in &session.store.state().recent_files {
            if !r.title.trim().is_empty() {
                rec_titles.insert(path_compare_key_local(&r.path), r.title.clone());
            }
        }
        let mut m_titles: HashMap<String, String> = HashMap::new();
        for (k, m) in &session.store.state().book_metadata {
            if let Some(t) = m.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                m_titles.insert(path_compare_key_local(k), t.to_string());
            }
        }
        let mut ws_list = session.workspaces.clone();
        if let Some(eph) = &session.ephemeral_workspace {
            ws_list.push(eph.clone());
        }
        (ws_list, rec_titles, m_titles)
    };

    let q_lower = query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase());

    let mut group_map: HashMap<String, GlobalAnnotationDocumentGroup> = HashMap::new();

    let mut push_doc = |doc_path_raw: &str,
                        workspace_root: Option<String>,
                        workspace_name: Option<String>,
                        storage_source: &str,
                        annotations: Vec<Annotation>|
     -> Result<(), String> {
        if annotations.is_empty() {
            return Ok(());
        }
        let norm_path = normalize_display_path(Path::new(doc_path_raw));
        let key = path_compare_key_local(&norm_path);
        let file_name = Path::new(&norm_path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| norm_path.clone());
        let fallback_stem = Path::new(&norm_path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| file_name.clone());
        let doc_title = meta_titles
            .get(&key)
            .or_else(|| recent_titles.get(&key))
            .cloned()
            .unwrap_or(fallback_stem);

        let entry = group_map
            .entry(key)
            .or_insert_with(|| GlobalAnnotationDocumentGroup {
                doc_path: norm_path.clone(),
                doc_title,
                file_name,
                workspace_root: workspace_root.clone(),
                workspace_name: workspace_name.clone(),
                storage_source: storage_source.to_string(),
                annotations: Vec::new(),
            });
        if entry.workspace_root.is_none() && workspace_root.is_some() {
            entry.workspace_root = workspace_root;
            entry.workspace_name = workspace_name;
        }
        FileAnnotationStore::merge_distinct(&mut entry.annotations, annotations)
            .map_err(|e| e.to_string())
    };

    // Merge both stores before filtering so a differing revision remains searchable.
    for ws in &workspaces {
        if ws.snapshot.kind != WorkspaceKind::Folder {
            continue;
        }
        let root_path = Path::new(&ws.snapshot.root_path);
        {
            let portable_docs = FileAnnotationStore::list_all_portable_sidecars(root_path)
                .map_err(|e| e.to_string())?;
            for (root_str, doc_anns) in portable_docs {
                let rel_posix = doc_anns.doc_path.replace('\\', "/");
                if rel_posix.is_empty()
                    || rel_posix.starts_with('/')
                    || rel_posix.contains('\0')
                    || rel_posix.contains(':')
                    || rel_posix.chars().any(char::is_control)
                {
                    continue;
                }
                let rel_path = Path::new(&rel_posix);
                if rel_path.is_absolute()
                    || rel_path.components().any(|c| {
                        matches!(
                            c,
                            std::path::Component::ParentDir
                                | std::path::Component::CurDir
                                | std::path::Component::Prefix(_)
                                | std::path::Component::RootDir
                        )
                    })
                {
                    continue;
                }
                let base_root = Path::new(&root_str);
                let full_path =
                    base_root.join(rel_posix.replace('/', std::path::MAIN_SEPARATOR_STR));
                if !full_path.starts_with(base_root) {
                    continue;
                }
                push_doc(
                    &full_path.to_string_lossy(),
                    Some(ws.snapshot.root_path.clone()),
                    Some(ws.snapshot.display_name.clone()),
                    "portable",
                    doc_anns.annotations,
                )?;
            }
        }
    }

    {
        let app_docs = state
            .annotations
            .list_all_app_data_sidecars()
            .map_err(|e| e.to_string())?;
        for doc_anns in app_docs {
            let p = PathBuf::from(&doc_anns.doc_path);
            let matched_ws = workspaces.iter().find(|ws| {
                ws.snapshot.kind == WorkspaceKind::Folder && ws.scope.allows_document(&p)
            });
            push_doc(
                &doc_anns.doc_path,
                matched_ws.map(|ws| ws.snapshot.root_path.clone()),
                matched_ws.map(|ws| ws.snapshot.display_name.clone()),
                "app-data",
                doc_anns.annotations,
            )?;
        }
    }

    let mut groups: Vec<GlobalAnnotationDocumentGroup> = group_map
        .into_values()
        .map(|mut g| {
            let title_matches = q_lower.as_ref().is_none_or(|needle| {
                g.doc_title.to_lowercase().contains(needle)
                    || g.file_name.to_lowercase().contains(needle)
            });
            g.annotations.retain(|ann| {
                color_filter.is_none_or(|color| ann.color == color)
                    && (title_matches
                        || q_lower.as_ref().is_some_and(|needle| {
                            ann.anchor.exact.to_lowercase().contains(needle)
                                || ann.note.to_lowercase().contains(needle)
                                || ann
                                    .anchor
                                    .heading_title
                                    .as_ref()
                                    .is_some_and(|title| title.to_lowercase().contains(needle))
                        }))
            });
            g.annotations.sort_by(|a, b| {
                b.updated_at
                    .cmp(&a.updated_at)
                    .then_with(|| a.anchor.source_line.cmp(&b.anchor.source_line))
            });
            g
        })
        .filter(|g| !g.annotations.is_empty())
        .collect();

    groups.sort_by(|a, b| {
        let a_latest = a.annotations.first().map(|n| n.updated_at).unwrap_or(0);
        let b_latest = b.annotations.first().map(|n| n.updated_at).unwrap_or(0);
        b_latest
            .cmp(&a_latest)
            .then_with(|| a.doc_title.cmp(&b.doc_title))
    });

    let total_annotations: usize = groups.iter().map(|g| g.annotations.len()).sum();
    let total_documents = groups.len();
    Ok(GlobalAnnotationsResponse {
        groups,
        total_annotations,
        total_documents,
    })
}

#[tauri::command]
pub async fn export_all_annotations_markdown(
    color_filter: Option<HighlightColor>,
    query: Option<String>,
    app: AppHandle,
) -> Result<String, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        export_all_annotations_markdown_impl(color_filter, query.as_deref(), &state)
    })
    .await
}

pub(crate) fn export_all_annotations_markdown_impl(
    color_filter: Option<HighlightColor>,
    query: Option<&str>,
    state: &AppState,
) -> Result<String, String> {
    let response = list_all_annotations_impl(color_filter, query, state)?;
    if response.total_annotations == 0 {
        return Err("当前筛选条件下没有可导出的批注。".to_string());
    }
    Ok(render_all_annotations_markdown(&response.groups))
}

#[tauri::command]
pub async fn save_all_annotations_markdown(
    color_filter: Option<HighlightColor>,
    query: Option<String>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    let markdown = {
        let app_clone = app.clone();
        run_blocking(move || {
            let state = app_clone.state::<AppState>();
            export_all_annotations_markdown_impl(color_filter, query.as_deref(), &state)
        })
        .await?
    };

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .file()
        .set_title("导出全部批注为 Markdown")
        .set_file_name("reed-all-annotations.md")
        .add_filter("Markdown", &["md"]);
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(dialog.blocking_save_file())).await?;
    let Some(picked_path) = picked else {
        return Ok(None);
    };

    let dest = match picked_path {
        FilePath::Path(p) => p,
        #[cfg(mobile)]
        other @ FilePath::Url(_) => {
            let app_clone = app.clone();
            return run_blocking(move || {
                crate::mobile_io::write_mobile_picked_file(&app_clone, other, markdown.as_bytes())
                    .map(Some)
            })
            .await;
        }
        #[cfg(desktop)]
        FilePath::Url(_) => return Err("不支持导出到该目标位置。".to_string()),
    };

    let saved = dest.clone();
    run_blocking(move || {
        FileAnnotationStore::write_markdown_export(&dest, &markdown).map_err(|e| e.to_string())
    })
    .await?;
    Ok(Some(normalize_display_path(&saved)))
}

#[tauri::command]
pub async fn save_annotations_markdown(
    path: String,
    doc_title: Option<String>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    let (markdown, default_name) = {
        let app_clone = app.clone();
        run_blocking(move || {
            let state = app_clone.state::<AppState>();
            build_annotations_markdown_export(&path, doc_title.as_deref(), &state)
        })
        .await?
    };

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .file()
        .set_title("导出批注为 Markdown")
        .set_file_name(&default_name)
        .add_filter("Markdown", &["md"]);
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(dialog.blocking_save_file())).await?;
    let Some(picked_path) = picked else {
        return Ok(None);
    };

    let dest = match picked_path {
        FilePath::Path(p) => p,
        #[cfg(mobile)]
        other @ FilePath::Url(_) => {
            let app_clone = app.clone();
            return run_blocking(move || {
                crate::mobile_io::write_mobile_picked_file(&app_clone, other, markdown.as_bytes())
                    .map(Some)
            })
            .await;
        }
        #[cfg(desktop)]
        FilePath::Url(_) => return Err("不支持导出到该目标位置。".to_string()),
    };

    run_blocking(move || {
        reader_core::FileAnnotationStore::write_markdown_export(&dest, &markdown).map_err(
            |err| match err {
                reader_core::CoreError::OutOfScope(_) => {
                    "不支持导出到网络路径、设备路径或包含符号链接的目录。".to_string()
                }
                reader_core::CoreError::InvalidPath(_) => {
                    "导出文件名不合法，请使用 .md / .markdown 扩展名且避免保留名称或覆盖符号链接。"
                        .to_string()
                }
                other => format!("保存导出文件失败：{other}"),
            },
        )?;
        Ok(Some(normalize_display_path(&dest)))
    })
    .await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupExportSummary {
    pub path: String,
    pub document_count: usize,
    pub annotation_count: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupImportSummary {
    pub theme: ThemeMode,
    pub preferences: ReaderPreferences,
    pub restored_documents: usize,
    pub merged_annotations: usize,
    pub unmatched_documents: usize,
}

#[tauri::command]
pub async fn set_annotation_storage(
    mode: AnnotationStorageMode,
    app: AppHandle,
) -> Result<AnnotationStorageMode, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_annotation_storage_impl(mode, &state)
    })
    .await
}

pub(crate) fn set_annotation_storage_impl(
    mode: AnnotationStorageMode,
    state: &AppState,
) -> Result<AnnotationStorageMode, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_annotation_storage(mode))
        .map_err(|err| err.to_string())?;
    Ok(mode)
}

pub(super) fn collect_workspace_file_index(
    state: &AppState,
) -> Vec<(PathBuf, String, String, String)> {
    fn walk_nodes(
        nodes: &[WorkspaceNode],
        root: &Path,
        out: &mut Vec<(PathBuf, String, String, String)>,
    ) {
        for node in nodes {
            if node.is_dir {
                walk_nodes(&node.children, root, out);
            } else {
                let pb = PathBuf::from(&node.path);
                let canon_str = normalize_display_path(&canonical_display_path(&pb));
                let rel_hint = strip_prefix_components(Path::new(&canon_str), root)
                    .map(|rel| {
                        rel.components()
                            .filter_map(|c| match c {
                                std::path::Component::Normal(s) => {
                                    Some(s.to_string_lossy().into_owned())
                                }
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join("/")
                    })
                    .unwrap_or_else(|| node.name.clone());
                out.push((
                    PathBuf::from(&canon_str),
                    path_compare_key_local(&canon_str),
                    path_compare_key_local(&rel_hint),
                    path_compare_key_local(&node.name),
                ));
            }
        }
    }

    let mut out = Vec::new();
    let mut seen_canon = std::collections::HashSet::new();
    for ws in state.get_workspaces() {
        let root = PathBuf::from(&ws.snapshot.root_path);
        walk_nodes(&ws.snapshot.tree, &root, &mut out);
    }
    out.retain(|(_, c_key, _, _)| seen_canon.insert(c_key.clone()));
    out
}

pub(crate) fn build_sync_backup_bundle(state: &AppState) -> Result<PortableBackupBundle, String> {
    let (theme, preferences, annotation_storage) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let s = session.store.state();
        (s.theme, s.preferences.clone(), s.annotation_storage)
    };

    let workspaces = state.get_workspaces();
    let mut merged: std::collections::BTreeMap<String, PortableDocumentBackup> =
        std::collections::BTreeMap::new();

    let mut remaining_bytes = MAX_BACKUP_BYTES;
    let mut insert_sidecar =
        |doc_path_str: String, rel_hint: String, anns: Vec<Annotation>| -> Result<(), String> {
            let bytes = serde_json::to_vec(&anns).map_err(|e| e.to_string())?.len();
            remaining_bytes = remaining_bytes
                .checked_sub(bytes)
                .ok_or_else(|| "批注总量超过 20 MiB，无法生成完整备份。".to_owned())?;
            let file_name = Path::new(&doc_path_str)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| doc_path_str.clone());
            let key = path_compare_key_local(&normalize_display_path(Path::new(&doc_path_str)));
            if !merged.contains_key(&key) && merged.len() >= MAX_BACKUP_DOCUMENTS {
                return Err(format!(
                    "批注文档超过 {MAX_BACKUP_DOCUMENTS} 篇，无法生成完整备份。"
                ));
            }
            let entry = merged.entry(key).or_insert_with(|| PortableDocumentBackup {
                file_name,
                relative_hint: rel_hint,
                doc_path: doc_path_str,
                annotations: Vec::new(),
            });
            FileAnnotationStore::merge_distinct(&mut entry.annotations, anns)
                .map_err(|e| e.to_string())
        };

    for sidecar in state
        .annotations
        .list_all_app_data_sidecars()
        .map_err(|err| err.to_string())?
    {
        let doc_pb = PathBuf::from(&sidecar.doc_path);
        let rel_hint = workspaces
            .iter()
            .filter(|ws| ws.snapshot.kind == WorkspaceKind::Folder)
            .find_map(|ws| {
                let root = Path::new(&ws.snapshot.root_path);
                strip_prefix_components(&doc_pb, root).map(|rel| {
                    rel.components()
                        .filter_map(|c| match c {
                            std::path::Component::Normal(s) => {
                                Some(s.to_string_lossy().into_owned())
                            }
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join("/")
                })
            })
            .unwrap_or_default();
        insert_sidecar(sidecar.doc_path, rel_hint, sidecar.annotations)?;
    }

    for ws in &workspaces {
        if ws.snapshot.kind != WorkspaceKind::Folder {
            continue;
        }
        let portable_list =
            FileAnnotationStore::list_all_portable_sidecars(Path::new(&ws.snapshot.root_path))
                .map_err(|e| format!("无法完整读取工作区批注：{e}"))?;
        for (root_str, sidecar) in portable_list {
            let rel_posix = sidecar.doc_path.replace('\\', "/");
            let rel_path = Path::new(&rel_posix);
            if is_unc_path(rel_path)
                || rel_posix.is_empty()
                || rel_posix.contains(':')
                || rel_posix.chars().any(char::is_control)
                || rel_path.is_absolute()
                || rel_path
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err("便携批注的文档路径无效，无法生成完整备份。".into());
            }
            let root_path = Path::new(&root_str);
            let joined = root_path.join(rel_path);
            if !path_is_within(&joined, root_path) {
                return Err("便携批注超出工作区，无法生成完整备份。".into());
            }
            let full_path = normalize_display_path(&joined);
            insert_sidecar(full_path, rel_posix, sidecar.annotations)?;
        }
    }

    let exported_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    Ok(PortableBackupBundle {
        version: BACKUP_SCHEMA_VERSION,
        exported_at,
        theme,
        preferences,
        annotation_storage,
        documents: merged.into_values().collect(),
    })
}

pub(crate) fn apply_sync_backup_bundle(
    bundle: PortableBackupBundle,
    state: &AppState,
) -> Result<BackupImportSummary, String> {
    if bundle.version != BACKUP_SCHEMA_VERSION {
        return Err(format!("不支持的备份文件版本：{}", bundle.version));
    }
    if bundle.documents.len() > MAX_BACKUP_DOCUMENTS {
        return Err(format!(
            "备份文件中的文档数量超过上限（最多 {} 篇）。",
            MAX_BACKUP_DOCUMENTS
        ));
    }
    let clean_prefs = bundle.preferences.sanitized();
    let file_index = collect_workspace_file_index(state);
    let mut restored_documents = 0usize;
    let mut merged_annotations = 0usize;
    let mut unmatched_documents = 0usize;

    for doc_backup in &bundle.documents {
        if doc_backup.annotations.is_empty() {
            continue;
        }
        let abs_key =
            path_compare_key_local(&normalize_display_path(Path::new(&doc_backup.doc_path)));
        let relative = doc_backup.relative_hint.trim().replace('\\', "/");
        let rel_key =
            path_compare_key_local(relative.trim_start_matches("./").trim_start_matches('/'));
        let name_key = path_compare_key_local(doc_backup.file_name.trim());

        let target_path = file_index
            .iter()
            .find(|(_, c_key, _, _)| !abs_key.is_empty() && *c_key == abs_key)
            .or_else(|| {
                if rel_key.is_empty() {
                    return None;
                }
                let matches: Vec<_> = file_index
                    .iter()
                    .filter(|(_, _, r_key, _)| {
                        *r_key == rel_key || r_key.ends_with(&format!("/{rel_key}"))
                    })
                    .collect();
                if matches.len() == 1 {
                    Some(matches[0])
                } else {
                    None
                }
            })
            .or_else(|| {
                // Only fall back to bare file name when no relative path hint was supplied.
                if !rel_key.is_empty() || name_key.is_empty() {
                    return None;
                }
                let matches: Vec<_> = file_index
                    .iter()
                    .filter(|(_, _, _, n_key)| *n_key == name_key)
                    .collect();
                if matches.len() == 1 {
                    Some(matches[0])
                } else {
                    None
                }
            })
            .map(|(path, _, _, _)| path.clone());

        let Some(matched_path) = target_path else {
            unmatched_documents += 1;
            continue;
        };

        let Ok(canonical) = validate_scoped_annotation_doc(&matched_path.to_string_lossy(), state)
        else {
            unmatched_documents += 1;
            continue;
        };
        let portable_root = resolve_portable_root_for_doc(&canonical, state, false);
        let merged = state
            .annotations
            .merge_annotations_with_root(
                &canonical,
                portable_root.as_deref(),
                &doc_backup.annotations,
            )
            .map_err(|err| err.to_string())?;
        if merged > 0 {
            restored_documents += 1;
            merged_annotations += merged;
        }
    }

    {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        session
            .store
            .update_and_save(|persisted| {
                // Intentionally keep local `raw_html_policy` & `close_behavior` untouched.
                persisted.set_theme(bundle.theme);
                persisted.set_preferences(clean_prefs.clone());
            })
            .map_err(|err| err.to_string())?;
    }

    Ok(BackupImportSummary {
        theme: bundle.theme,
        preferences: clean_prefs,
        restored_documents,
        merged_annotations,
        unmatched_documents,
    })
}

#[tauri::command]
pub async fn export_sync_backup(
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<BackupExportSummary>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    let bundle = {
        let app_clone = app.clone();
        run_blocking(move || {
            let state = app_clone.state::<AppState>();
            build_sync_backup_bundle(&state)
        })
        .await?
    };

    let document_count = bundle.documents.len();
    let annotation_count: usize = bundle.documents.iter().map(|d| d.annotations.len()).sum();
    let payload =
        serde_json::to_vec_pretty(&bundle).map_err(|err| format!("序列化备份文件失败：{err}"))?;
    if payload.len() > MAX_BACKUP_BYTES {
        return Err("备份数据超过 20 MiB 上限。".to_string());
    }

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .file()
        .set_title("导出配置与批注备份")
        .set_file_name("reed-backup.json")
        .add_filter("JSON 备份", &["json"]);
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(dialog.blocking_save_file())).await?;
    let Some(picked_path) = picked else {
        return Ok(None);
    };
    let dest = match picked_path {
        FilePath::Path(p) => p,
        #[cfg(mobile)]
        other @ FilePath::Url(_) => {
            let app_clone = app.clone();
            return run_blocking(move || {
                let saved_label =
                    crate::mobile_io::write_mobile_picked_file(&app_clone, other, &payload)?;
                Ok(Some(BackupExportSummary {
                    path: saved_label,
                    document_count,
                    annotation_count,
                }))
            })
            .await;
        }
        #[cfg(desktop)]
        FilePath::Url(_) => return Err("不支持保存到该位置。".to_string()),
    };

    run_blocking(move || {
        write_safe_export_file(&dest, &["json"], &payload).map_err(|err| match err {
            reader_core::CoreError::OutOfScope(_) => {
                "不支持保存到网络路径、设备路径或符号链接目录。".to_string()
            }
            other => format!("保存备份失败：{other}"),
        })?;
        Ok(Some(BackupExportSummary {
            path: normalize_display_path(&dest),
            document_count,
            annotation_count,
        }))
    })
    .await
}

#[tauri::command]
pub async fn import_sync_backup(
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<BackupImportSummary>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .file()
        .set_title("导入配置与批注备份")
        .add_filter("JSON 备份", &["json"]);
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(dialog.blocking_pick_file())).await?;
    let Some(picked_path) = picked else {
        return Ok(None);
    };
    let source_path = match picked_path {
        FilePath::Path(p) => p,
        #[cfg(mobile)]
        other @ FilePath::Url(_) => {
            let app_clone = app.clone();
            return run_blocking(move || {
                let bytes = crate::mobile_io::read_mobile_picked_file_bounded(
                    &app_clone,
                    other,
                    MAX_BACKUP_BYTES,
                )?;
                let raw = String::from_utf8(bytes)
                    .map_err(|_| "备份文件不是有效的 UTF-8 编码。".to_string())?;
                let bundle: PortableBackupBundle =
                    serde_json::from_str(&raw).map_err(|err| format!("备份文件格式无效：{err}"))?;
                let state = app_clone.state::<AppState>();
                let summary = apply_sync_backup_bundle(bundle, &state)?;
                Ok(Some(summary))
            })
            .await;
        }
        #[cfg(desktop)]
        FilePath::Url(_) => return Err("不支持从该位置读取备份。".to_string()),
    };

    run_blocking(move || {
        if is_unc_path(&source_path) || !source_path.is_absolute() {
            return Err("不支持从网络路径、相对路径或设备路径导入备份。".to_string());
        }
        let mut prefix = PathBuf::new();
        for comp in source_path.components() {
            prefix.push(comp);
            if matches!(
                comp,
                std::path::Component::Prefix(_) | std::path::Component::RootDir
            ) {
                continue;
            }
            let meta = fs::symlink_metadata(&prefix)
                .map_err(|err| format!("无法校验备份路径信息：{err}"))?;
            if meta.file_type().is_symlink() {
                return Err("备份路径不允许包含符号链接。".to_string());
            }
        }
        let meta = fs::symlink_metadata(&source_path)
            .map_err(|err| format!("无法读取备份文件信息：{err}"))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err("备份文件必须是本地常规文件。".to_string());
        }
        let canonical_source = canonicalize_local_path(&source_path)
            .map_err(|err| format!("无法校验备份文件路径：{err}"))?;
        if !paths_equal(&canonical_source, &source_path) {
            return Err("备份路径不允许包含符号链接。".to_string());
        }
        let buf = read_file_bounded(&canonical_source, MAX_BACKUP_BYTES as u64)
            .map_err(|err| format!("读取备份文件失败：{err}"))?;
        let raw =
            String::from_utf8(buf).map_err(|_| "备份文件不是有效的 UTF-8 编码。".to_string())?;
        let bundle: PortableBackupBundle =
            serde_json::from_str(&raw).map_err(|err| format!("备份文件格式无效：{err}"))?;
        let state = app.state::<AppState>();
        let summary = apply_sync_backup_bundle(bundle, &state)?;
        Ok(Some(summary))
    })
    .await
}
