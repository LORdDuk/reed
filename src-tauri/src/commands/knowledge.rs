use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    id: String,
    retry_paths: Option<Vec<String>>,
}

#[tauri::command]
pub fn cancel_workspace_search(request_id: String, state: State<'_, AppState>) -> bool {
    state.cancel_search(request_id)
}

// Dropping the command future does not stop spawn_blocking. Invalidate only
// our own sequence so the worker can exit and a newer search stays current.
pub(super) struct SearchGuard<'a>(pub(super) &'a AppState, pub(super) Option<u64>);

impl Drop for SearchGuard<'_> {
    fn drop(&mut self) {
        if let Some(seq) = self.1 {
            self.0.end_search(seq, true);
        }
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn search_workspace(
    request: Option<SearchRequest>,
    query: String,
    case_sensitive: Option<bool>,
    format_filter: Option<DocumentFormat>,
    root_filter: Option<String>,
    limit: Option<usize>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<WorkspaceSearchResponse, String> {
    let (id, retry_paths) = match request {
        Some(request) => (Some(request.id), request.retry_paths),
        None => (None, None),
    };
    if retry_paths
        .as_ref()
        .is_some_and(|paths| paths.is_empty() || paths.len() > reader_core::MAX_SKIPPED_ENTRIES)
    {
        return Err("请选择 1 至 100 个文档重试。".into());
    }
    let my_seq = state.begin_search(id)?;
    let mut guard = SearchGuard(&state, Some(my_seq));
    let opts = SearchOptions {
        query,
        case_sensitive: case_sensitive.unwrap_or(false),
        limit: limit.unwrap_or(200),
        max_hits_per_file: 5,
        format_filter,
        root_filter,
    };
    let result = run_blocking(move || {
        let state = app.state::<AppState>();
        let retry_keys =
            retry_paths.map(|paths| paths.iter().map(|p| path_compare_key_local(p)).collect());
        search_selected_impl(opts, my_seq, &state, retry_keys.as_ref())
    })
    .await;
    let current = state.finish_search(my_seq);
    guard.1 = None;
    if !current {
        return Err("检索已停止".into());
    }
    result
}

#[cfg(test)]
pub(crate) fn search_workspace_impl(
    options: SearchOptions,
    search_seq: u64,
    state: &AppState,
) -> Result<WorkspaceSearchResponse, String> {
    search_selected_impl(options, search_seq, state, None)
}

pub(super) fn search_selected_impl(
    options: SearchOptions,
    search_seq: u64,
    state: &AppState,
    retry_keys: Option<&HashSet<String>>,
) -> Result<WorkspaceSearchResponse, String> {
    let cancelled = || state.current_search_seq() != search_seq;
    let (pairs, offline) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let mut pairs = Vec::with_capacity(session.workspaces.len());
        for ws in &session.workspaces {
            if cancelled() {
                return Err("检索已停止".into());
            }
            pairs.push((ws.scope.clone(), ws.snapshot.clone()));
        }
        let offline = unavailable_shelf_targets(&session)
            .into_iter()
            .filter(|target| {
                options.root_filter.as_deref().is_none_or(|root| {
                    root.trim().is_empty() || paths_equal(Path::new(&target.path), Path::new(root))
                })
            })
            .filter(|target| {
                retry_keys.is_none_or(|keys| keys.contains(&path_compare_key_local(&target.path)))
            })
            .map(|target| target.path)
            .collect();
        (pairs, offline)
    };
    let mut result = state
        .search_engine
        .search_selected(&pairs, &options, retry_keys, cancelled)
        .map_err(|err| err.to_string())?;
    if cancelled() {
        return Err("检索已停止".into());
    }
    result.coverage.offline_roots = offline;
    Ok(result)
}

pub(crate) fn open_wikilink_with_stamp(
    base_path: &str,
    wikilink_target: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<RelativeOpenResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    let canonical_base = resolve_scoped_local_path(
        Path::new(base_path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: false,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let ws_pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let mut ws_pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = session
            .workspaces
            .iter()
            .map(|w| (w.scope.clone(), w.snapshot.clone()))
            .collect();
        if let Some(eph) = &session.ephemeral_workspace {
            ws_pairs.push((eph.scope.clone(), eph.snapshot.clone()));
        }
        ws_pairs
    };
    if ws_pairs.is_empty() {
        return Err("No active workspace is open.".to_string());
    }
    match resolve_wikilink_target(&canonical_base, wikilink_target, &ws_pairs)
        .map_err(|err| err.to_string())?
    {
        WikilinkResolution::SameDocument { fragment, block_id } => {
            let active = state
                .find_workspace_for_document(&canonical_base)
                .or_else(|| state.get_active_workspace())
                .ok_or_else(|| "No active workspace is open.".to_string())?;
            let dialect = state.current_dialect();
            let document =
                read_document_in_scope_at_section(&canonical_base, None, &active.scope, &dialect)
                    .map_err(|err| err.to_string())?;
            let (position, recent_files) = record_document_open(state, &document, &active, stamp)?;
            Ok(RelativeOpenResponse::Opened {
                workspace: active.snapshot,
                document: Box::new(document),
                position,
                recent_files,
                fragment,
                block_id,
            })
        }
        WikilinkResolution::InWorkspace {
            path,
            fragment,
            block_id,
            ..
        } => {
            let target_ws = state
                .find_workspace_for_document(&path)
                .or_else(|| state.get_active_workspace())
                .ok_or_else(|| "No active workspace contains the target document.".to_string())?;
            let saved_position = if fragment.is_some() || block_id.is_some() {
                None
            } else {
                saved_position_for_path(state, &path)
            };
            let dialect = state.current_dialect();
            let document = read_document_in_scope_at_position(
                &path,
                saved_position.as_ref(),
                &target_ws.scope,
                &dialect,
            )
            .map_err(|err| err.to_string())?;
            let (position, recent_files) =
                record_document_open(state, &document, &target_ws, stamp)?;
            Ok(RelativeOpenResponse::Opened {
                workspace: target_ws.snapshot,
                document: Box::new(document),
                position,
                recent_files,
                fragment,
                block_id,
            })
        }
    }
}

#[tauri::command]
pub async fn open_wikilink(
    base_path: String,
    wikilink_target: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RelativeOpenResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = open_wikilink_with_stamp(&base_path, &wikilink_target, stamp, &state)?;
        if let RelativeOpenResponse::Opened { ref document, .. } = res {
            sync_watcher_from_state(&app, &state, document.path.as_deref());
        }
        Ok(res)
    })
    .await
}

pub(super) fn preview_wikilink_impl(
    base_path: &str,
    wikilink_target: &str,
    state: &AppState,
) -> Result<WikilinkPreview, String> {
    let canonical_base = resolve_scoped_local_path(
        Path::new(base_path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: false,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let ws_pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let mut ws_pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = session
            .workspaces
            .iter()
            .map(|w| (w.scope.clone(), w.snapshot.clone()))
            .collect();
        if let Some(eph) = &session.ephemeral_workspace {
            ws_pairs.push((eph.scope.clone(), eph.snapshot.clone()));
        }
        ws_pairs
    };
    if ws_pairs.is_empty() {
        return Err("No active workspace is open.".to_string());
    }
    let (target_path, fragment, block_id) =
        match resolve_wikilink_target(&canonical_base, wikilink_target, &ws_pairs)
            .map_err(|err| err.to_string())?
        {
            WikilinkResolution::SameDocument { fragment, block_id } => {
                (canonical_base, fragment, block_id)
            }
            WikilinkResolution::InWorkspace {
                path,
                fragment,
                block_id,
                ..
            } => (path, fragment, block_id),
        };

    let format = DocumentFormat::from_path(&target_path).unwrap_or(DocumentFormat::Markdown);
    let file_name = target_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let fallback_title = target_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| file_name.clone());

    let (title, excerpt) = match format {
        DocumentFormat::Markdown
        | DocumentFormat::PlainText
        | DocumentFormat::Tabular
        | DocumentFormat::Html => {
            use std::io::Read;
            let bytes = fs::File::open(&target_path)
                .and_then(|mut f| {
                    let mut buf = Vec::with_capacity(8192);
                    f.by_ref().take(65_536).read_to_end(&mut buf)?;
                    Ok(buf)
                })
                .map_err(|err| format!("读取双链预览失败：{err}"))?;
            let text = String::from_utf8_lossy(&bytes);
            let title_hint = if format == DocumentFormat::Markdown {
                extract_markdown_title_hint(&text)
            } else {
                None
            };
            let excerpt = if format == DocumentFormat::Markdown {
                extract_markdown_preview_excerpt(
                    &text,
                    fragment.as_deref(),
                    block_id.as_deref(),
                    560,
                )
            } else {
                text.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .take(6)
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            (title_hint.unwrap_or(fallback_title), excerpt)
        }
        DocumentFormat::Pdf => (fallback_title, "PDF 文档 · 点击打开查看".to_string()),
        DocumentFormat::Epub => (fallback_title, "EPUB 电子书 · 点击打开查看".to_string()),
        DocumentFormat::Mobi => (
            fallback_title,
            "MOBI/AZW3 电子书 · 点击打开查看".to_string(),
        ),
        DocumentFormat::Docx => (fallback_title, "Word 文档 · 点击打开查看".to_string()),
        DocumentFormat::Xlsx => (fallback_title, "Excel 表格 · 点击打开查看".to_string()),
        DocumentFormat::Pptx => (
            fallback_title,
            "PowerPoint 演示文稿 · 点击打开查看".to_string(),
        ),
        DocumentFormat::Cbz => (fallback_title, "CBZ 漫画 · 点击打开查看".to_string()),
    };

    let format_str = match format {
        DocumentFormat::Markdown => "markdown",
        DocumentFormat::PlainText => "plain-text",
        DocumentFormat::Tabular => "tabular",
        DocumentFormat::Html => "html",
        DocumentFormat::Docx => "docx",
        DocumentFormat::Xlsx => "xlsx",
        DocumentFormat::Pptx => "pptx",
        DocumentFormat::Epub => "epub",
        DocumentFormat::Mobi => "mobi",
        DocumentFormat::Pdf => "pdf",
        DocumentFormat::Cbz => "cbz",
    }
    .to_string();

    Ok(WikilinkPreview {
        target_path: normalize_display_path(&target_path),
        title,
        file_name,
        excerpt,
        fragment,
        block_id,
        format: format_str,
    })
}

#[tauri::command]
pub async fn preview_wikilink(
    base_path: String,
    wikilink_target: String,
    app: AppHandle,
) -> Result<WikilinkPreview, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        preview_wikilink_impl(&base_path, &wikilink_target, &state)
    })
    .await
}

pub(super) fn prepare_backlinks_inputs(
    path: &str,
    state: &AppState,
) -> Result<(PathBuf, Vec<(WorkspaceScope, WorkspaceSnapshot)>), String> {
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: false,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let ws_pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let mut ws_pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = session
            .workspaces
            .iter()
            .map(|w| (w.scope.clone(), w.snapshot.clone()))
            .collect();
        if let Some(eph) = &session.ephemeral_workspace {
            ws_pairs.push((eph.scope.clone(), eph.snapshot.clone()));
        }
        ws_pairs
    };
    Ok((canonical, ws_pairs))
}

#[cfg(test)]
pub(super) fn list_backlinks_impl(
    path: &str,
    state: &AppState,
) -> Result<BacklinksResponse, String> {
    let (canonical, ws_pairs) = prepare_backlinks_inputs(path, state)?;
    reader_core::find_backlinks(&canonical, &ws_pairs).map_err(|e| e.to_string())
}

pub(super) fn run_backlinks_job(
    canonical: &Path,
    ws_pairs: &[(WorkspaceScope, WorkspaceSnapshot)],
    job: u64,
    expected_epoch: u64,
    state: &AppState,
) -> Result<BacklinksResponse, String> {
    let is_cancelled =
        || !state.is_backlinks_job_current(job) || state.current_session_epoch() != expected_epoch;
    reader_core::backlinks::find_backlinks_cancellable(canonical, ws_pairs, &is_cancelled)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| STALE_REQUEST_ERR.to_string())
}

fn list_backlinks_cancellable_impl(
    path: &str,
    expected_epoch: u64,
    state: &AppState,
) -> Result<BacklinksResponse, String> {
    // Registering this job immediately supersedes (cancels) any older in-flight scan.
    let job = state.begin_backlinks_job();
    let (canonical, ws_pairs) = prepare_backlinks_inputs(path, state)?;
    run_backlinks_job(&canonical, &ws_pairs, job, expected_epoch, state)
}

pub(super) fn list_backlinks_expected_epoch(
    session_epoch: Option<u64>,
    state: &AppState,
) -> Result<u64, String> {
    let current_epoch = state.current_session_epoch();
    match session_epoch {
        Some(ep) if ep != current_epoch => Err(STALE_REQUEST_ERR.to_string()),
        Some(ep) => Ok(ep),
        None => Ok(current_epoch),
    }
}

#[tauri::command]
pub async fn list_backlinks(
    path: String,
    session_epoch: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BacklinksResponse, String> {
    let expected_epoch = list_backlinks_expected_epoch(session_epoch, &state)?;
    run_blocking(move || {
        let state = app.state::<AppState>();
        list_backlinks_cancellable_impl(&path, expected_epoch, &state)
    })
    .await
}
