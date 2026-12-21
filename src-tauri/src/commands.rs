use std::fs;
use std::path::{Path, PathBuf};

use reader_core::{
    canonical_display_path, canonicalize_local_path, contains_file,
    export_annotations_markdown as render_annotations_markdown, inspect_relative_markdown,
    is_supported_document_file, is_unc_path, normalize_display_path, open_target,
    path_has_ignored_dir_relative_to, path_is_within, paths_equal,
    read_document_in_scope_at_section, Annotation, AnnotationAnchor, CloseBehavior,
    DocumentFormat, HighlightColor, PageOrientation, PaperSize, PdfExportOptions,
    RawHtmlPolicy, ReaderPreferences, ReadingPosition, RecentEntry, RelativeMarkdownResolution,
    RenderedDocument, SearchOptions, ThemeMode, WorkspaceKind, WorkspaceNode, WorkspaceScope,
    WorkspaceSearchResponse, WorkspaceSnapshot, WorkspaceTarget, MAX_OPENED_WORKSPACES,
};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::state::{
    resolve_samples_dir, ActiveScopeSnapshot, ActiveWorkspace, AppState, PendingRelativeLink,
    RequestStamp,
};

const STALE_REQUEST_ERR: &str = "Superseded by a newer navigation request.";

async fn run_blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|err| format!("Background task failed: {err}"))?
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapPayload {
    pub session_epoch: u64,
    pub theme: ThemeMode,
    pub preferences: ReaderPreferences,
    pub close_behavior: CloseBehavior,
    pub raw_html_policy: RawHtmlPolicy,
    pub auto_check_updates: bool,
    pub app_version: String,
    pub install_kind: crate::updater::InstallKind,
    pub tray_available: bool,
    pub recent_files: Vec<RecentEntry>,
    pub workspace: Option<WorkspaceSnapshot>,
    pub workspaces: Vec<WorkspaceSnapshot>,
    pub active_document: Option<RenderedDocument>,
    pub active_position: Option<ReadingPosition>,
    pub samples_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed_launch_token: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenTargetResponse {
    pub workspace: WorkspaceSnapshot,
    pub workspaces: Vec<WorkspaceSnapshot>,
    pub document: Option<RenderedDocument>,
    pub position: Option<ReadingPosition>,
    pub recent_files: Vec<RecentEntry>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadFileResponse {
    pub workspace: WorkspaceSnapshot,
    pub document: RenderedDocument,
    pub position: Option<ReadingPosition>,
    pub recent_files: Vec<RecentEntry>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum RelativeOpenResponse {
    #[serde(rename_all = "camelCase")]
    Opened {
        workspace: WorkspaceSnapshot,
        document: Box<RenderedDocument>,
        position: Option<ReadingPosition>,
        recent_files: Vec<RecentEntry>,
        fragment: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    RequiresConfirmation {
        token: u64,
        target_path: String,
        target_file_name: String,
        suggested_folder: String,
        suggested_folder_name: String,
        fragment: Option<String>,
        single_file_mode: bool,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmRelativeResponse {
    pub workspace: WorkspaceSnapshot,
    pub workspaces: Vec<WorkspaceSnapshot>,
    pub document: Option<RenderedDocument>,
    pub position: Option<ReadingPosition>,
    pub recent_files: Vec<RecentEntry>,
    pub fragment: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshWorkspacesResponse {
    pub workspace: Option<WorkspaceSnapshot>,
    pub workspaces: Vec<WorkspaceSnapshot>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMutationResponse {
    pub workspace: Option<WorkspaceSnapshot>,
    pub workspaces: Vec<WorkspaceSnapshot>,
    pub recent_files: Vec<RecentEntry>,
    pub active_changed: bool,
    pub document: Option<RenderedDocument>,
    pub position: Option<ReadingPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_path: Option<String>,
}

fn snapshots_of(workspaces: &[ActiveWorkspace]) -> Vec<WorkspaceSnapshot> {
    workspaces.iter().map(|ws| ws.snapshot.clone()).collect()
}

fn merge_workspace_list(
    existing: &[ActiveWorkspace],
    incoming: ActiveWorkspace,
) -> Vec<ActiveWorkspace> {
    let incoming_root = PathBuf::from(&incoming.snapshot.root_path);
    let mut next: Vec<ActiveWorkspace> = Vec::with_capacity(existing.len() + 1);
    let mut replaced = false;

    for ws in existing {
        let ws_root = PathBuf::from(&ws.snapshot.root_path);
        if incoming.snapshot.kind == WorkspaceKind::Folder
            && ws.snapshot.kind == WorkspaceKind::SingleFile
            && path_is_within(&ws_root, &incoming_root)
        {
            continue;
        }
        if ws.snapshot.kind == incoming.snapshot.kind && paths_equal(&ws_root, &incoming_root) {
            if !replaced {
                next.push(incoming.clone());
                replaced = true;
            }
            continue;
        }
        next.push(ws.clone());
    }

    if !replaced {
        next.push(incoming.clone());
    }

    while next.len() > MAX_OPENED_WORKSPACES {
        if let Some(evict_idx) = next.iter().position(|ws| {
            !(ws.snapshot.kind == incoming.snapshot.kind
                && paths_equal(Path::new(&ws.snapshot.root_path), &incoming_root))
        }) {
            next.remove(evict_idx);
        } else {
            break;
        }
    }

    next
}

fn first_file_in_nodes(nodes: &[WorkspaceNode]) -> Option<&str> {
    for node in nodes {
        if node.is_dir {
            if let Some(found) = first_file_in_nodes(&node.children) {
                return Some(found);
            }
        } else {
            return Some(&node.path);
        }
    }
    None
}

fn sync_watcher_from_state(app: &AppHandle, state: &AppState, active_file: Option<&str>) {
    let Some(watcher) = app.try_state::<crate::watcher::WorkspaceWatcherState>() else {
        return;
    };
    let workspaces = state.get_workspaces();
    let roots: Vec<crate::watcher::WatchRoot> = workspaces
        .iter()
        .map(|ws| crate::watcher::WatchRoot {
            kind: ws.snapshot.kind,
            root_path: PathBuf::from(&ws.snapshot.root_path),
        })
        .collect();
    let active_path = active_file
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| state.get_active_document_path())
        .or_else(|| {
            state
                .get_active_workspace()
                .filter(|a| a.snapshot.kind == WorkspaceKind::SingleFile)
                .map(|a| PathBuf::from(a.snapshot.root_path))
        });
    watcher.sync_targets(app, roots, active_path);
}

#[tauri::command]
pub async fn bootstrap_session(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BootstrapPayload, String> {
    let stamp = state.begin_new_session();
    state.mark_webview_ready();
    let samples_dir = resolve_samples_dir(&app);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let payload = bootstrap_session_with_stamp(samples_dir, stamp, &state)?;
        let active_path = payload
            .active_document
            .as_ref()
            .and_then(|d| d.path.as_deref());
        sync_watcher_from_state(&app, &state, active_path);
        Ok(payload)
    })
    .await
}

#[cfg(test)]
pub(crate) fn bootstrap_session_with_samples(
    samples_dir: Option<PathBuf>,
    state: &AppState,
) -> Result<BootstrapPayload, String> {
    let stamp = state.begin_new_session();
    state.mark_webview_ready();
    bootstrap_session_with_stamp(samples_dir, stamp, state)
}

pub(crate) fn bootstrap_session_with_stamp(
    samples_dir: Option<PathBuf>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<BootstrapPayload, String> {
    let samples_available = samples_dir.is_some();
    let app_version = env!("CARGO_PKG_VERSION").to_string();
    let install_kind = crate::updater::detect_install_kind();

    let (
        theme,
        preferences,
        close_behavior,
        raw_html_policy,
        auto_check_updates,
        opened_targets,
        last_target,
        last_active_file,
        recent_files,
    ) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let s = session.store.state();
        (
            s.theme,
            s.preferences.clone(),
            s.close_behavior,
            s.raw_html_policy,
            s.auto_check_updates,
            s.opened_targets.clone(),
            s.last_target.clone(),
            s.last_active_file.clone(),
            s.recent_files.clone(),
        )
    };
    let tray_available = state.is_tray_available();

    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    let pending_launch = state.take_pending_launch_target();
    let consumed_launch_token = pending_launch.as_ref().and_then(|p| p.authorized_token);
    let launch_target = pending_launch.map(|p| p.path);

    let mut restored_workspaces: Vec<ActiveWorkspace> = Vec::new();
    let mut bootstrap_error: Option<String> = None;

    for target in &opened_targets {
        let p = Path::new(&target.path);
        if is_unc_path(p) || !p.exists() {
            continue;
        }
        if target.kind == WorkspaceKind::SingleFile {
            let canonical = canonical_display_path(p);
            if restored_workspaces.iter().any(|ws| {
                ws.snapshot.kind == WorkspaceKind::Folder && ws.scope.allows_document(&canonical)
            }) {
                continue;
            }
        }
        if let Ok(snapshot) = open_target(p) {
            if let Ok(scope) = WorkspaceScope::from_snapshot(&snapshot) {
                restored_workspaces =
                    merge_workspace_list(&restored_workspaces, ActiveWorkspace { scope, snapshot });
            }
        }
    }

    if restored_workspaces.is_empty() {
        if let Some(target) = last_target.as_ref() {
            let p = Path::new(&target.path);
            if !is_unc_path(p) && p.exists() {
                if let Ok(snapshot) = open_target(p) {
                    if let Ok(scope) = WorkspaceScope::from_snapshot(&snapshot) {
                        restored_workspaces = merge_workspace_list(
                            &restored_workspaces,
                            ActiveWorkspace { scope, snapshot },
                        );
                    }
                }
            }
        }
    }

    // Install restored workspaces first so launch_target merges cleanly on top of them.
    // Do NOT pre-sync `active_scope` with a stale `active_format` before rendering the initial document.
    {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        session.workspaces = restored_workspaces.clone();
        session.active = restored_workspaces.first().cloned();
        session.active_format = None;
        session.active_document_path = None;
        state.sync_active_scope(None);
    }

    if let Some(launch_path) = launch_target {
        match open_workspace_internal_with_stamp(
            &launch_path,
            last_active_file.as_deref(),
            stamp,
            state,
        ) {
            Ok(opened) => {
                return Ok(BootstrapPayload {
                    session_epoch: stamp.session_epoch,
                    theme,
                    preferences,
                    close_behavior,
                    raw_html_policy,
                    auto_check_updates,
                    app_version,
                    install_kind,
                    tray_available,
                    recent_files: opened.recent_files,
                    workspace: Some(opened.workspace),
                    workspaces: opened.workspaces,
                    active_document: opened.document,
                    active_position: opened.position,
                    samples_available,
                    bootstrap_error,
                    consumed_launch_token,
                });
            }
            Err(err) if err == STALE_REQUEST_ERR => return Err(err),
            Err(err) => {
                bootstrap_error = Some(err);
            }
        }
    }

    if restored_workspaces.is_empty() {
        if let Some(samples_path) = samples_dir {
            match open_workspace_internal_with_stamp(&samples_path, None, stamp, state) {
                Ok(opened) => {
                    return Ok(BootstrapPayload {
                        session_epoch: stamp.session_epoch,
                        theme,
                        preferences,
                        close_behavior,
                        raw_html_policy,
                        auto_check_updates,
                        app_version,
                        install_kind,
                        tray_available,
                        recent_files: opened.recent_files,
                        workspace: Some(opened.workspace),
                        workspaces: opened.workspaces,
                        active_document: opened.document,
                        active_position: opened.position,
                        samples_available,
                        bootstrap_error,
                        consumed_launch_token,
                    });
                }
                Err(err) if err == STALE_REQUEST_ERR => return Err(err),
                Err(err) => {
                    if bootstrap_error.is_none() {
                        bootstrap_error = Some(err);
                    }
                }
            }
        }
    }

    if !restored_workspaces.is_empty() {
        let mut chosen: Option<(ActiveWorkspace, Option<String>)> = None;

        if let Some(active_str) = last_active_file.as_deref() {
            let active_path = Path::new(active_str);
            if !is_unc_path(active_path) && active_path.exists() {
                let canonical = canonical_display_path(active_path);
                if let Some(ws) = state.find_workspace_for_document(&canonical) {
                    chosen = Some((ws, Some(normalize_display_path(&canonical))));
                }
            }
        }

        if chosen.is_none() {
            if let Some(last) = last_target.as_ref() {
                let last_path = Path::new(&last.path);
                if let Some(ws) = restored_workspaces.iter().find(|ws| {
                    ws.snapshot.kind == last.kind
                        && paths_equal(Path::new(&ws.snapshot.root_path), last_path)
                }) {
                    chosen = Some((ws.clone(), ws.snapshot.initial_file.clone()));
                }
            }
        }

        if chosen.is_none() {
            let ws = restored_workspaces
                .iter()
                .find(|w| w.snapshot.initial_file.is_some())
                .unwrap_or(&restored_workspaces[0]);
            chosen = Some((ws.clone(), ws.snapshot.initial_file.clone()));
        }

        if let Some((active_ws, preferred_file)) = chosen {
            let dialect = state.current_dialect();
            let active_doc = match preferred_file.as_deref() {
                Some(fp) if Path::new(fp).exists() => {
                    let target_path = Path::new(fp);
                    let saved_section = saved_section_for_path(state, target_path);
                    match read_document_in_scope_at_section(
                        target_path,
                        saved_section,
                        &active_ws.scope,
                        &dialect,
                    ) {
                        Ok(doc) => Some(doc),
                        Err(err) => {
                            if bootstrap_error.is_none() {
                                bootstrap_error = Some(err.to_string());
                            }
                            None
                        }
                    }
                }
                _ => None,
            };

            let mut session = state.session.lock().map_err(|e| e.to_string())?;
            if state.is_request_stale(stamp) {
                return Err(STALE_REQUEST_ERR.to_string());
            }
            session.workspaces = restored_workspaces;
            session.active = Some(active_ws.clone());
            session.active_format = active_doc.as_ref().map(|d| d.format);
            session.active_document_path = active_doc
                .as_ref()
                .and_then(|d| d.path.as_deref())
                .map(PathBuf::from);
            session.pending_relative_link = None;
            session.last_committed = stamp;
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope: active_ws.scope.clone(),
                active_format: session.active_format,
            }));

            let active_position = active_doc
                .as_ref()
                .and_then(|d| d.path.as_deref())
                .and_then(|p| session.store.get_position(p));
            let workspaces = snapshots_of(&session.workspaces);
            let recent_files = session.store.state().recent_files.clone();

            return Ok(BootstrapPayload {
                session_epoch: stamp.session_epoch,
                theme,
                preferences,
                close_behavior,
                raw_html_policy,
                auto_check_updates,
                app_version,
                install_kind,
                tray_available,
                recent_files,
                workspace: Some(active_ws.snapshot),
                workspaces,
                active_document: active_doc,
                active_position,
                samples_available,
                bootstrap_error,
                consumed_launch_token,
            });
        }
    }

    state.clear_active_workspace_if_current(stamp);
    Ok(BootstrapPayload {
        session_epoch: stamp.session_epoch,
        theme,
        preferences,
        close_behavior,
        raw_html_policy,
        auto_check_updates,
        app_version,
        install_kind,
        tray_available,
        recent_files,
        workspace: None,
        workspaces: Vec::new(),
        active_document: None,
        active_position: None,
        samples_available,
        bootstrap_error,
        consumed_launch_token,
    })
}

#[tauri::command]
pub async fn pick_workspace_file(
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<u64>, String> {
    use tauri_plugin_dialog::DialogExt;

    let mut builder = app
        .dialog()
        .file()
        .add_filter(
            "支持的文档 (Markdown / TXT / EPUB / PDF)",
            &["md", "markdown", "mdown", "mkd", "txt", "epub", "pdf"],
        )
        .add_filter("Markdown", &["md", "markdown", "mdown", "mkd"])
        .add_filter("PDF 文档", &["pdf"])
        .add_filter("EPUB 电子书", &["epub"])
        .add_filter("纯文本 (TXT)", &["txt"]);
    #[cfg(any(windows, target_os = "macos"))]
    {
        builder = builder.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(builder.blocking_pick_files())).await?;
    let Some(file_paths) = picked else {
        return Ok(None);
    };
    let mut paths = Vec::with_capacity(file_paths.len());
    for file_path in file_paths {
        paths.push(file_path.into_path().map_err(|err| err.to_string())?);
    }
    if paths.is_empty() {
        return Ok(None);
    }
    let state = app.state::<AppState>();
    Ok(Some(state.authorize_targets(paths)))
}

#[tauri::command]
pub async fn pick_workspace_folder(
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<u64>, String> {
    use tauri_plugin_dialog::DialogExt;

    let mut builder = app.dialog().file();
    #[cfg(any(windows, target_os = "macos"))]
    {
        builder = builder.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(builder.blocking_pick_folder())).await?;
    let Some(folder_path) = picked else {
        return Ok(None);
    };
    let path = folder_path.into_path().map_err(|err| err.to_string())?;
    let state = app.state::<AppState>();
    Ok(Some(state.authorize_target(path)))
}

#[tauri::command]
pub async fn open_authorized_target(
    token: u64,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = open_authorized_target_with_stamp(token, stamp, &state)?;
        sync_watcher_from_state(&app, &state, res.document.as_ref().and_then(|d| d.path.as_deref()));
        Ok(res)
    })
    .await
}

pub(crate) fn open_authorized_target_with_stamp(
    token: u64,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    let target_paths = state.take_authorized_targets(token);
    state.clear_pending_launch_target_if_token(token);
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    let Some(mut paths) = target_paths.filter(|p| !p.is_empty()) else {
        return Err("Target authorization expired or is invalid.".to_string());
    };
    paths.truncate(MAX_OPENED_WORKSPACES);
    let preferred_file = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.state().last_active_file.clone()
    };

    if paths.len() == 1 {
        return open_workspace_internal_with_stamp(&paths[0], preferred_file.as_deref(), stamp, state);
    }

    // Multi-file/folder batch: scan all valid targets in memory first, then commit atomically
    // in one transaction so a single bad file cannot leave backend state diverged from UI.
    let existing_folders: Vec<ActiveWorkspace> = state
        .get_workspaces()
        .into_iter()
        .filter(|ws| ws.snapshot.kind == WorkspaceKind::Folder)
        .collect();
    let mut batch_folders: Vec<PathBuf> = Vec::new();
    for p in &paths {
        if !is_unc_path(p) && p.is_dir() {
            batch_folders.push(canonical_display_path(p));
        }
    }

    let mut valid_workspaces: Vec<ActiveWorkspace> = Vec::new();
    let mut first_err: Option<String> = None;
    let mut preferred_from_batch: Option<String> = None;

    for target_path in &paths {
        if state.is_request_stale(stamp) {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        if !is_unc_path(target_path) && target_path.is_file() {
            let canon_file = canonical_display_path(target_path);
            let covered_by_batch = batch_folders.iter().any(|fr| {
                path_is_within(&canon_file, fr)
                    && !path_has_ignored_dir_relative_to(&canon_file, fr)
            });
            if covered_by_batch {
                if preferred_from_batch.is_none() {
                    preferred_from_batch = Some(normalize_display_path(&canon_file));
                }
                continue;
            }
            if let Some(covering_ws) = existing_folders
                .iter()
                .filter(|ws| {
                    let root = Path::new(&ws.snapshot.root_path);
                    ws.scope.allows_document(&canon_file)
                        && !path_has_ignored_dir_relative_to(&canon_file, root)
                        && root.is_dir()
                })
                .max_by_key(|ws| Path::new(&ws.snapshot.root_path).components().count())
            {
                let folder_root = PathBuf::from(&covering_ws.snapshot.root_path);
                if let Ok(snapshot) = open_target(&folder_root) {
                    if let Ok(scope) = WorkspaceScope::from_snapshot(&snapshot) {
                        if preferred_from_batch.is_none() {
                            preferred_from_batch = Some(normalize_display_path(&canon_file));
                        }
                        valid_workspaces = merge_workspace_list(
                            &valid_workspaces,
                            ActiveWorkspace { scope, snapshot },
                        );
                        continue;
                    }
                }
            }
        }
        match open_target(target_path) {
            Ok(snapshot) => match WorkspaceScope::from_snapshot(&snapshot) {
                Ok(scope) => {
                    valid_workspaces =
                        merge_workspace_list(&valid_workspaces, ActiveWorkspace { scope, snapshot });
                }
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err.to_string());
                    }
                }
            },
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err.to_string());
                }
            }
        }
    }

    if valid_workspaces.is_empty() {
        return Err(first_err.unwrap_or_else(|| "No valid targets to open.".to_string()));
    }

    let focused_ws = valid_workspaces[0].clone();
    let selected_file = preferred_from_batch
        .as_deref()
        .or(preferred_file.as_deref())
        .filter(|candidate| {
            !is_unc_path(Path::new(candidate))
                && Path::new(candidate).exists()
                && contains_file(&focused_ws.snapshot, candidate)
        })
        .map(str::to_string)
        .or_else(|| focused_ws.snapshot.initial_file.clone());

    let dialect = state.current_dialect();
    let document = match selected_file.as_deref() {
        Some(file_path) => {
            let target_path = Path::new(file_path);
            let saved_section = saved_section_for_path(state, target_path);
            Some(
                read_document_in_scope_at_section(
                    target_path,
                    saved_section,
                    &focused_ws.scope,
                    &dialect,
                )
                .map_err(|e| e.to_string())?,
            )
        }
        None => None,
    };

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let mut merged = session.workspaces.clone();
    for ws in valid_workspaces.iter().rev() {
        merged = merge_workspace_list(&merged, ws.clone());
    }
    let focused_target = WorkspaceTarget {
        kind: focused_ws.snapshot.kind,
        path: focused_ws.snapshot.root_path.clone(),
    };

    session
        .store
        .update_and_save(|persisted| {
            for ws in valid_workspaces.iter().rev() {
                persisted.add_opened_target(WorkspaceTarget {
                    kind: ws.snapshot.kind,
                    path: ws.snapshot.root_path.clone(),
                });
            }
            persisted.last_target = Some(focused_target.clone());
            if let Some(doc) = document.as_ref() {
                if let Some(doc_path) = doc.path.as_ref() {
                    let file_name = doc.file_name.clone().unwrap_or_else(|| doc.title.clone());
                    persisted.record_open_file(
                        doc_path.clone(),
                        doc.title.clone(),
                        file_name,
                        Some(&focused_target),
                    );
                }
            }
        })
        .map_err(|err| err.to_string())?;

    session.workspaces = merged;
    session.active = Some(focused_ws.clone());
    session.active_format = document.as_ref().map(|d| d.format);
    session.active_document_path = document
        .as_ref()
        .and_then(|d| d.path.as_deref())
        .map(PathBuf::from);
    session.pending_relative_link = None;
    session.last_committed = stamp;
    state.sync_active_scope(Some(ActiveScopeSnapshot {
        scope: focused_ws.scope.clone(),
        active_format: session.active_format,
    }));

    let pos = document
        .as_ref()
        .and_then(|doc| doc.path.as_deref())
        .and_then(|p| session.store.get_position(p));
    let recent_files = session.store.state().recent_files.clone();
    let workspaces = snapshots_of(&session.workspaces);
    drop(session);

    for ws in &valid_workspaces {
        state.clear_pending_launch_target_if_matches(Path::new(&ws.snapshot.root_path));
    }

    Ok(OpenTargetResponse {
        workspace: focused_ws.snapshot,
        workspaces,
        document,
        position: pos,
        recent_files,
    })
}

#[tauri::command]
pub async fn open_sample_workspace(
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    let samples_dir = resolve_samples_dir(&app)
        .ok_or_else(|| "Sample workspace directory was not found.".to_string())?;
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = open_workspace_internal_with_stamp(&samples_dir, None, stamp, &state)?;
        sync_watcher_from_state(&app, &state, res.document.as_ref().and_then(|d| d.path.as_deref()));
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn read_markdown_file(
    path: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ReadFileResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = read_markdown_file_with_stamp(&path, stamp, &state)?;
        sync_watcher_from_state(&app, &state, res.document.path.as_deref());
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn refresh_active_document(
    path: String,
    section_index: Option<usize>,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RenderedDocument, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        refresh_active_document_with_stamp(&path, section_index, stamp, &state)
    })
    .await
}

pub(crate) fn refresh_active_document_with_stamp(
    path: &str,
    section_index: Option<usize>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<RenderedDocument, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    let target_path = Path::new(path);
    if is_unc_path(target_path) {
        return Err(format!("Network (UNC) or device paths are not supported: {path}"));
    }
    let canonical = canonicalize_local_path(target_path).map_err(|err| err.to_string())?;
    let owning = state
        .find_workspace_for_document(&canonical)
        .ok_or_else(|| "No active workspace contains this document.".to_string())?;
    let dialect = state.current_dialect();
    let doc = read_document_in_scope_at_section(
        &canonical,
        section_index,
        &owning.scope,
        &dialect,
    )
    .map_err(|err| err.to_string())?;
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    Ok(doc)
}

#[tauri::command]
pub async fn refresh_active_workspace(
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RefreshWorkspacesResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = refresh_active_workspace_with_stamp(stamp, &state)?;
        sync_watcher_from_state(&app, &state, None);
        Ok(res)
    })
    .await
}

pub(crate) fn refresh_active_workspace_with_stamp(
    stamp: RequestStamp,
    state: &AppState,
) -> Result<RefreshWorkspacesResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    let current_list = state.get_workspaces();
    if current_list.is_empty() {
        return Err("No active workspace is open.".to_string());
    }

    let mut refreshed_map: Vec<(WorkspaceKind, PathBuf, Option<ActiveWorkspace>)> =
        Vec::with_capacity(current_list.len());
    for existing in &current_list {
        let root_path = PathBuf::from(&existing.snapshot.root_path);
        if is_unc_path(&root_path) || !root_path.exists() {
            refreshed_map.push((existing.snapshot.kind, root_path, None));
            continue;
        }
        match open_target(&root_path) {
            Ok(refreshed) => match WorkspaceScope::from_snapshot(&refreshed) {
                Ok(scope) => {
                    refreshed_map.push((
                        existing.snapshot.kind,
                        root_path,
                        Some(ActiveWorkspace {
                            scope,
                            snapshot: refreshed,
                        }),
                    ));
                }
                Err(_) => {
                    refreshed_map.push((existing.snapshot.kind, root_path, Some(existing.clone())));
                }
            },
            Err(_) => {
                // Keep existing entry on transient read error (e.g. editor atomic replace).
                refreshed_map.push((existing.snapshot.kind, root_path, Some(existing.clone())));
            }
        }
    }

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    // Merge refreshed snapshots into the *current* workspace list by root path so concurrently
    // opened or closed roots are never wiped out by a background directory refresh.
    let mut merged: Vec<ActiveWorkspace> = Vec::with_capacity(session.workspaces.len());
    for cur in &session.workspaces {
        let cur_root = Path::new(&cur.snapshot.root_path);
        if let Some((_, _, outcome)) = refreshed_map
            .iter()
            .find(|(kind, rp, _)| *kind == cur.snapshot.kind && paths_equal(rp, cur_root))
        {
            if let Some(refreshed) = outcome {
                merged.push(refreshed.clone());
            }
        } else {
            merged.push(cur.clone());
        }
    }

    let prev_active_root = session
        .active
        .as_ref()
        .map(|a| (a.snapshot.kind, PathBuf::from(&a.snapshot.root_path)));
    let kept_active = prev_active_root.as_ref().and_then(|(kind, rp)| {
        merged
            .iter()
            .find(|ws| ws.snapshot.kind == *kind && paths_equal(Path::new(&ws.snapshot.root_path), rp))
            .cloned()
    });
    let active_changed_ws = kept_active.is_none();
    let next_active = kept_active.or_else(|| merged.first().cloned());

    session.workspaces = merged;
    session.active = next_active.clone();
    if active_changed_ws {
        session.active_format = None;
        session.active_document_path = None;
        state.sync_active_scope(None);
    } else {
        state.sync_active_scope(next_active.as_ref().map(|cur| ActiveScopeSnapshot {
            scope: cur.scope.clone(),
            active_format: session.active_format,
        }));
    }

    Ok(RefreshWorkspacesResponse {
        workspace: next_active.map(|a| a.snapshot),
        workspaces: snapshots_of(&session.workspaces),
    })
}

#[tauri::command]
pub async fn read_document_section(
    path: String,
    section_index: usize,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ReadFileResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = read_document_section_with_stamp(&path, section_index, stamp, &state)?;
        sync_watcher_from_state(&app, &state, res.document.path.as_deref());
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn open_relative_markdown(
    base_path: String,
    relative_href: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RelativeOpenResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = open_relative_markdown_with_stamp(&base_path, &relative_href, stamp, &state)?;
        if let RelativeOpenResponse::Opened { ref document, .. } = res {
            sync_watcher_from_state(&app, &state, document.path.as_deref());
        }
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn confirm_relative_markdown(
    token: u64,
    open_folder: bool,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<ConfirmRelativeResponse>, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    let stamp = state.register_request(session_epoch, request_seq);
    let (target_path, suggested_folder) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        let Some(item) = session.pending_relative_link.as_ref().filter(|item| {
            item.stamp.session_epoch == stamp.session_epoch && item.stamp.seq == token
        }) else {
            return Err("Pending relative link confirmation expired or does not match.".to_string());
        };
        (item.target_path.clone(), item.suggested_folder.clone())
    };

    let prompt_message = if open_folder {
        format!(
            "即将切换工作区文件夹并读取外部文档：\n文件夹：{}\n目标文件：{}\n\n确认授权打开吗？",
            normalize_display_path(&suggested_folder),
            normalize_display_path(&target_path)
        )
    } else {
        format!(
            "即将以单文件模式授权打开外部文档：\n{}\n\n确认授权打开吗？",
            normalize_display_path(&target_path)
        )
    };

    let mut dialog = app
        .dialog()
        .message(prompt_message)
        .title("确认切换阅读范围")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "允许打开".to_string(),
            "取消".to_string(),
        ));
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.parent(&window);
    }

    let approved = run_blocking(move || Ok(dialog.blocking_show())).await?;
    if !approved {
        let state = app.state::<AppState>();
        if let Ok(mut session) = state.session.lock() {
            let matches = session.pending_relative_link.as_ref().is_some_and(|item| {
                item.stamp.session_epoch == stamp.session_epoch && item.stamp.seq == token
            });
            if matches {
                session.pending_relative_link = None;
            }
        }
        return Ok(None);
    }

    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = confirm_relative_markdown_with_stamp(token, open_folder, stamp, &state)?;
        sync_watcher_from_state(&app, &state, res.document.as_ref().and_then(|d| d.path.as_deref()));
        Ok(Some(res))
    })
    .await
}

#[tauri::command]
pub async fn open_recent_file(
    path: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = open_recent_file_with_stamp(&path, stamp, &state)?;
        sync_watcher_from_state(&app, &state, res.document.as_ref().and_then(|d| d.path.as_deref()));
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn save_reading_position(
    path: String,
    position: ReadingPosition,
    flush: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let save_seq = state.next_position_save_seq();
    let sync_disk = flush.unwrap_or(false);
    run_blocking(move || {
        let state = app.state::<AppState>();
        save_reading_position_with_seq(&path, position, sync_disk, save_seq, &state)
    })
    .await
}

pub(crate) fn save_reading_position_with_seq(
    path: &str,
    position: ReadingPosition,
    sync_disk: bool,
    save_seq: u64,
    state: &AppState,
) -> Result<(), String> {
    let key = position_seq_key(path);
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if session
        .last_position_save_seq
        .get(&key)
        .copied()
        .unwrap_or(0)
        > save_seq
    {
        return Ok(());
    }
    if sync_disk {
        session
            .store
            .update_and_save(|persisted| persisted.save_position(path, position))
            .map_err(|err| err.to_string())?;
    } else {
        session
            .store
            .update_and_save_relaxed(|persisted| persisted.save_position(path, position))
            .map_err(|err| err.to_string())?;
    }
    session.last_position_save_seq.insert(key, save_seq);
    Ok(())
}

fn position_seq_key(path: &str) -> String {
    let raw_path = Path::new(path);
    let normalized = if is_unc_path(raw_path) {
        normalize_display_path(raw_path)
    } else {
        normalize_display_path(&canonical_display_path(raw_path))
    }
    .replace('\\', "/");
    #[cfg(windows)]
    {
        normalized.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        normalized
    }
}

#[tauri::command]
pub async fn set_theme(theme: ThemeMode, app: AppHandle) -> Result<ThemeMode, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        session
            .store
            .update_and_save(|persisted| persisted.set_theme(theme))
            .map_err(|err| err.to_string())?;
        Ok(theme)
    })
    .await
}

#[tauri::command]
pub async fn set_reader_preferences(
    preferences: ReaderPreferences,
    app: AppHandle,
) -> Result<ReaderPreferences, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_reader_preferences_impl(preferences, &state)
    })
    .await
}

pub(crate) fn set_reader_preferences_impl(
    preferences: ReaderPreferences,
    state: &AppState,
) -> Result<ReaderPreferences, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_preferences(preferences))
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().preferences.clone())
}

#[tauri::command]
pub async fn set_close_behavior(
    behavior: CloseBehavior,
    app: AppHandle,
) -> Result<CloseBehavior, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_close_behavior_impl(behavior, &state)
    })
    .await
}

pub(crate) fn set_close_behavior_impl(
    behavior: CloseBehavior,
    state: &AppState,
) -> Result<CloseBehavior, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_close_behavior(behavior))
        .map_err(|err| err.to_string())?;
    Ok(behavior)
}

#[tauri::command]
pub async fn set_raw_html_policy(
    policy: RawHtmlPolicy,
    app: AppHandle,
) -> Result<RawHtmlPolicy, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_raw_html_policy_impl(policy, &state)
    })
    .await
}

pub(crate) fn set_raw_html_policy_impl(
    policy: RawHtmlPolicy,
    state: &AppState,
) -> Result<RawHtmlPolicy, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_raw_html_policy(policy))
        .map_err(|err| err.to_string())?;
    Ok(policy)
}

#[tauri::command]
pub async fn set_auto_check_updates(enabled: bool, app: AppHandle) -> Result<bool, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_auto_check_updates_impl(enabled, &state)
    })
    .await
}

pub(crate) fn set_auto_check_updates_impl(
    enabled: bool,
    state: &AppState,
) -> Result<bool, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_auto_check_updates(enabled))
        .map_err(|err| err.to_string())?;
    Ok(enabled)
}

pub(crate) fn validate_external_url(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err("External URL is empty or too long.".to_string());
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '"' | '\'' | '\\' | '<' | '>'))
    {
        return Err("External URL contains invalid characters.".to_string());
    }

    let parsed = tauri::Url::parse(trimmed)
        .map_err(|_| "Malformed external URL.".to_string())?;

    match parsed.scheme() {
        "http" | "https" => {
            let Some(host) = parsed.host_str().filter(|h| !h.is_empty()) else {
                return Err("External HTTP(S) URL is missing a host.".to_string());
            };
            if host.trim_end_matches('.').eq_ignore_ascii_case("mdasset.localhost")
                || host.trim_end_matches('.').eq_ignore_ascii_case("bookasset.localhost")
                || host.trim_end_matches('.').eq_ignore_ascii_case("pdfdoc.localhost")
            {
                return Err("Internal protocol hosts cannot be opened externally.".to_string());
            }
            Ok(trimmed)
        }
        "mailto" => {
            if parsed.path().trim().is_empty() {
                return Err("External mailto URL is missing an address.".to_string());
            }
            Ok(trimmed)
        }
        _ => Err("Only http://, https://, and mailto: URLs can be opened externally.".to_string()),
    }
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), String> {
    let valid = validate_external_url(&url)?.to_string();

    run_blocking(move || {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Com::{
                CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            };
            use windows_sys::Win32::UI::Shell::ShellExecuteW;
            use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

            // SAFETY: Initializes COM in STA mode on this Tokio blocking thread for
            // `ShellExecuteW` and uninitializes it on return when initialization succeeded.
            let hr = unsafe {
                CoInitializeEx(
                    std::ptr::null(),
                    (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
                )
            };
            let open_op: Vec<u16> = "open\0".encode_utf16().collect();
            let target: Vec<u16> = valid.encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: Both `open_op` and `target` are null-terminated UTF-16 buffers,
            // and null pointers are passed for unused window/parameter/directory args.
            let result = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    open_op.as_ptr(),
                    target.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                )
            };
            if hr >= 0 {
                // SAFETY: Matches the successful `CoInitializeEx` call on this thread.
                unsafe { CoUninitialize() };
            }
            if (result as isize) <= 32 {
                return Err(format!(
                    "Failed to open URL in system browser (ShellExecute code {}).",
                    result as isize
                ));
            }
            Ok(())
        }

        #[cfg(target_os = "macos")]
        {
            let mut child = std::process::Command::new("open")
                .arg(&valid)
                .spawn()
                .map_err(|err| format!("Failed to open URL: {err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let mut child = std::process::Command::new("xdg-open")
                .arg(&valid)
                .spawn()
                .map_err(|err| format!("Failed to open URL: {err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }
    })
    .await
}

#[tauri::command]
pub fn hide_to_tray(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.ack_close_event();
    if !state.is_tray_available() {
        return Err("System tray is currently unavailable.".to_string());
    }
    if let Some(window) = app.get_webview_window("main") {
        window.hide().map_err(|err| err.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub fn ack_close_event(state: State<'_, AppState>) {
    state.ack_close_event();
}

#[tauri::command]
pub fn finalize_exit(
    generation: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> bool {
    if state.try_finalize_exit(generation) {
        app.exit(0);
        true
    } else {
        false
    }
}

#[tauri::command]
pub fn cancel_graceful_exit(app: AppHandle, state: State<'_, AppState>) {
    state.ack_close_event();
    state.cancel_exit();
    crate::tray::show_and_focus_main_window(&app);
}

#[tauri::command]
pub fn show_main_window(app: AppHandle) {
    crate::tray::show_and_focus_main_window(&app);
}

fn saved_section_for_path(state: &AppState, path: &Path) -> Option<usize> {
    let canonical = canonical_display_path(path);
    let key = normalize_display_path(&canonical);
    state
        .session
        .lock()
        .ok()
        .and_then(|guard| guard.store.get_position(&key))
        .and_then(|pos| pos.section_index)
}

pub(crate) fn read_markdown_file_with_stamp(
    path: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<ReadFileResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let target_path = Path::new(path);
    if is_unc_path(target_path) {
        return Err(format!("Network (UNC) or device paths are not supported: {path}"));
    }
    let canonical = canonicalize_local_path(target_path).map_err(|err| err.to_string())?;
    let owning = state
        .find_workspace_for_document(&canonical)
        .ok_or_else(|| "No active workspace contains this document.".to_string())?;

    let saved_section = saved_section_for_path(state, &canonical);
    let dialect = state.current_dialect();
    let document = read_document_in_scope_at_section(
        &canonical,
        saved_section,
        &owning.scope,
        &dialect,
    )
    .map_err(|err| err.to_string())?;

    let (position, recent_files) = record_document_open(state, &document, &owning, stamp)?;

    Ok(ReadFileResponse {
        workspace: owning.snapshot,
        document,
        position,
        recent_files,
    })
}

pub(crate) fn read_document_section_with_stamp(
    path: &str,
    section_index: usize,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<ReadFileResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let target_path = Path::new(path);
    if is_unc_path(target_path) {
        return Err(format!("Network (UNC) or device paths are not supported: {path}"));
    }
    let canonical = canonicalize_local_path(target_path).map_err(|err| err.to_string())?;
    let owning = state
        .find_workspace_for_document(&canonical)
        .ok_or_else(|| "No active workspace contains this document.".to_string())?;

    let dialect = state.current_dialect();
    let document = read_document_in_scope_at_section(
        &canonical,
        Some(section_index),
        &owning.scope,
        &dialect,
    )
    .map_err(|err| err.to_string())?;

    let actual_section = document
        .section
        .as_ref()
        .map(|s| s.index)
        .unwrap_or(section_index);
    let initial_heading = document
        .toc
        .iter()
        .find(|item| item.section_index == Some(actual_section))
        .map(|item| item.id.clone());

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let still_present = session.workspaces.iter().any(|cur| {
        cur.snapshot.kind == owning.snapshot.kind
            && paths_equal(
                Path::new(&cur.snapshot.root_path),
                Path::new(&owning.snapshot.root_path),
            )
    });
    if !still_present {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let doc_path = document
        .path
        .clone()
        .unwrap_or_else(|| normalize_display_path(target_path));
    let next_pos = ReadingPosition {
        scroll_top: 0.0,
        scroll_ratio: 0.0,
        active_heading_id: initial_heading,
        section_index: document.section.as_ref().map(|s| s.index),
        page_offset_ratio: None,
        updated_at: 0,
    };

    let pos_seq = state.next_position_save_seq();
    session
        .store
        .update_and_save(|persisted| {
            persisted.save_position(&doc_path, next_pos);
        })
        .map_err(|err| err.to_string())?;
    session
        .last_position_save_seq
        .insert(position_seq_key(&doc_path), pos_seq);

    session.active = Some(owning.clone());
    session.active_format = Some(document.format);
    session.active_document_path = document.path.as_deref().map(PathBuf::from);
    session.pending_relative_link = None;
    session.last_committed = stamp;
    state.sync_active_scope(Some(ActiveScopeSnapshot {
        scope: owning.scope.clone(),
        active_format: session.active_format,
    }));

    let position = session.store.get_position(&doc_path);
    let recent_files = session.store.state().recent_files.clone();
    Ok(ReadFileResponse {
        workspace: owning.snapshot,
        document,
        position,
        recent_files,
    })
}

pub(crate) fn open_relative_markdown_with_stamp(
    base_path: &str,
    relative_href: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<RelativeOpenResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let base = Path::new(base_path);
    if is_unc_path(base) {
        return Err(format!("Network (UNC) or device paths are not supported: {base_path}"));
    }
    let canonical_base = canonicalize_local_path(base).map_err(|err| err.to_string())?;
    let active = state
        .find_workspace_for_document(&canonical_base)
        .or_else(|| state.get_active_workspace())
        .ok_or_else(|| "No active workspace is open.".to_string())?;

    match inspect_relative_markdown(&canonical_base, relative_href, &active.scope)
        .map_err(|err| err.to_string())?
    {
        RelativeMarkdownResolution::InScope { path, fragment } => {
            let saved_section = if fragment.is_some() {
                None
            } else {
                saved_section_for_path(state, &path)
            };
            let dialect = state.current_dialect();
            let document = read_document_in_scope_at_section(
                &path,
                saved_section,
                &active.scope,
                &dialect,
            )
            .map_err(|err| err.to_string())?;
            let (position, recent_files) = record_document_open(state, &document, &active, stamp)?;

            Ok(RelativeOpenResponse::Opened {
                workspace: active.snapshot,
                document: Box::new(document),
                position,
                recent_files,
                fragment,
            })
        }
        RelativeMarkdownResolution::RequiresScopeSwitch {
            target_path,
            suggested_folder,
            fragment,
            single_file_mode,
        } => {
            // If another already-opened workspace contains the target file, open it seamlessly.
            if let Some(other_ws) = state.find_workspace_for_document(&target_path) {
                let saved_section = if fragment.is_some() {
                    None
                } else {
                    saved_section_for_path(state, &target_path)
                };
                let dialect = state.current_dialect();
                let document = read_document_in_scope_at_section(
                    &target_path,
                    saved_section,
                    &other_ws.scope,
                    &dialect,
                )
                .map_err(|err| err.to_string())?;
                let (position, recent_files) =
                    record_document_open(state, &document, &other_ws, stamp)?;
                return Ok(RelativeOpenResponse::Opened {
                    workspace: other_ws.snapshot,
                    document: Box::new(document),
                    position,
                    recent_files,
                    fragment,
                });
            }

            let target_path_str = normalize_display_path(&target_path);
            let target_file_name = target_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| target_path_str.clone());
            let suggested_folder_str = normalize_display_path(&suggested_folder);
            let suggested_folder_name = suggested_folder
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| suggested_folder_str.clone());

            let mut session = state.session.lock().map_err(|e| e.to_string())?;
            if state.is_request_stale(stamp) || stamp < session.last_committed {
                return Err(STALE_REQUEST_ERR.to_string());
            }

            session.pending_relative_link = Some(PendingRelativeLink {
                stamp,
                target_path,
                suggested_folder,
                fragment: fragment.clone(),
            });

            Ok(RelativeOpenResponse::RequiresConfirmation {
                token: stamp.seq,
                target_path: target_path_str,
                target_file_name,
                suggested_folder: suggested_folder_str,
                suggested_folder_name,
                fragment,
                single_file_mode,
            })
        }
    }
}

pub(crate) fn confirm_relative_markdown_with_stamp(
    token: u64,
    open_folder: bool,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<ConfirmRelativeResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let pending = {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        let matches = session.pending_relative_link.as_ref().is_some_and(|item| {
            item.stamp.session_epoch == stamp.session_epoch && item.stamp.seq == token
        });
        if !matches {
            return Err(
                "Pending relative link confirmation expired or does not match.".to_string(),
            );
        }
        session.pending_relative_link.take().expect("checked above")
    };

    let target_str = normalize_display_path(&pending.target_path);
    let open_root = if open_folder {
        pending.suggested_folder.as_path()
    } else {
        pending.target_path.as_path()
    };

    let opened = open_workspace_internal_with_stamp(open_root, Some(&target_str), stamp, state)?;

    Ok(ConfirmRelativeResponse {
        workspace: opened.workspace,
        workspaces: opened.workspaces,
        document: opened.document,
        position: opened.position,
        recent_files: opened.recent_files,
        fragment: pending.fragment,
    })
}

pub(crate) fn open_recent_file_with_stamp(
    path: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let recent_entry = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.find_recent(path)
    };

    let recent_entry =
        recent_entry.ok_or_else(|| format!("File is not in recent reading history: {path}"))?;

    let target_file = Path::new(&recent_entry.path);
    if is_unc_path(target_file) {
        return Err(format!(
            "Network (UNC) or device paths are not supported: {}",
            recent_entry.path
        ));
    }
    if !target_file.exists() || !target_file.is_file() {
        return Err(format!("Recent file no longer exists: {}", recent_entry.path));
    }

    let canonical_target = canonical_display_path(target_file);
    let canonical_target_str = normalize_display_path(&canonical_target);

    if let Some(owning) = state.find_workspace_for_document(&canonical_target) {
        if Path::new(&owning.snapshot.root_path).exists() {
            let saved_section = saved_section_for_path(state, &canonical_target);
            let dialect = state.current_dialect();
            let document = read_document_in_scope_at_section(
                &canonical_target,
                saved_section,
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
            });
        }
    }

    if recent_entry.workspace_kind == Some(WorkspaceKind::Folder) {
        if let Some(root_str) = recent_entry.workspace_root.as_deref() {
            let root_path = Path::new(root_str);
            if !is_unc_path(root_path) && root_path.is_dir() {
                if let Ok(candidate_ws) = open_target(root_path) {
                    if contains_file(&candidate_ws, &canonical_target_str) {
                        match open_workspace_internal_with_stamp(
                            root_path,
                            Some(&canonical_target_str),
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

    open_workspace_internal_with_stamp(target_file, Some(&canonical_target_str), stamp, state)
}

fn record_document_open(
    state: &AppState,
    document: &RenderedDocument,
    expected_workspace: &ActiveWorkspace,
    stamp: RequestStamp,
) -> Result<(Option<ReadingPosition>, Vec<RecentEntry>), String> {
    let target = WorkspaceTarget {
        kind: expected_workspace.snapshot.kind,
        path: expected_workspace.snapshot.root_path.clone(),
    };

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let still_present = session.workspaces.iter().any(|ws| {
        ws.snapshot.kind == expected_workspace.snapshot.kind
            && paths_equal(
                Path::new(&ws.snapshot.root_path),
                Path::new(&expected_workspace.snapshot.root_path),
            )
    });
    if !still_present {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    session
        .store
        .update_and_save(|persisted| {
            persisted.last_target = Some(target.clone());
            if let Some(doc_path) = document.path.as_ref() {
                let file_name = document
                    .file_name
                    .clone()
                    .unwrap_or_else(|| document.title.clone());
                persisted.record_open_file(
                    doc_path.clone(),
                    document.title.clone(),
                    file_name,
                    Some(&target),
                );
            }
        })
        .map_err(|err| err.to_string())?;

    session.active = Some(expected_workspace.clone());
    session.active_format = Some(document.format);
    session.active_document_path = document.path.as_deref().map(PathBuf::from);
    session.pending_relative_link = None;
    session.last_committed = stamp;
    state.sync_active_scope(Some(ActiveScopeSnapshot {
        scope: expected_workspace.scope.clone(),
        active_format: session.active_format,
    }));

    let pos = document
        .path
        .as_deref()
        .and_then(|p| session.store.get_position(p));
    let recent = session.store.state().recent_files.clone();
    Ok((pos, recent))
}

pub(crate) fn open_workspace_internal_with_stamp(
    path: &Path,
    preferred_file: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    // If opening a single file that already lives inside an opened Folder workspace, reuse the deepest covering folder.
    if !is_unc_path(path) && path.exists() && path.is_file() {
        let canonical_file = canonical_display_path(path);
        let covering_folder = state
            .get_workspaces()
            .into_iter()
            .filter(|ws| {
                let root = Path::new(&ws.snapshot.root_path);
                ws.snapshot.kind == WorkspaceKind::Folder
                    && ws.scope.allows_document(&canonical_file)
                    && !path_has_ignored_dir_relative_to(&canonical_file, root)
                    && root.is_dir()
            })
            .max_by_key(|ws| Path::new(&ws.snapshot.root_path).components().count());
        if let Some(folder_ws) = covering_folder {
            let folder_root = PathBuf::from(&folder_ws.snapshot.root_path);
            let refreshed = open_target(&folder_root).map_err(|err| err.to_string())?;
            let scope = WorkspaceScope::from_snapshot(&refreshed).map_err(|err| err.to_string())?;
            let canonical_file_str = normalize_display_path(&canonical_file);
            let saved_section = saved_section_for_path(state, &canonical_file);
            let dialect = state.current_dialect();
            let document = read_document_in_scope_at_section(
                &canonical_file,
                saved_section,
                &scope,
                &dialect,
            )
            .map_err(|e| e.to_string())?;

            let target = WorkspaceTarget {
                kind: refreshed.kind,
                path: refreshed.root_path.clone(),
            };
            let active_ws = ActiveWorkspace {
                scope: scope.clone(),
                snapshot: refreshed.clone(),
            };

            let mut session = state.session.lock().map_err(|e| e.to_string())?;
            if state.is_request_stale(stamp) || stamp < session.last_committed {
                return Err(STALE_REQUEST_ERR.to_string());
            }

            session
                .store
                .update_and_save(|persisted| {
                    persisted.last_target = Some(target.clone());
                    let file_name = document
                        .file_name
                        .clone()
                        .unwrap_or_else(|| document.title.clone());
                    persisted.record_open_file(
                        document.path.clone().unwrap_or_else(|| canonical_file_str.clone()),
                        document.title.clone(),
                        file_name,
                        Some(&target),
                    );
                })
                .map_err(|err| err.to_string())?;

            session.workspaces = merge_workspace_list(&session.workspaces, active_ws.clone());
            session.active = Some(active_ws);
            session.active_format = Some(document.format);
            session.active_document_path = document.path.as_deref().map(PathBuf::from);
            session.pending_relative_link = None;
            session.last_committed = stamp;
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope,
                active_format: session.active_format,
            }));

            let pos = document
                .path
                .as_deref()
                .and_then(|p| session.store.get_position(p));
            let recent_files = session.store.state().recent_files.clone();
            let workspaces = snapshots_of(&session.workspaces);
            drop(session);

            state.clear_pending_launch_target_if_matches(&canonical_file);
            return Ok(OpenTargetResponse {
                workspace: refreshed,
                workspaces,
                document: Some(document),
                position: pos,
                recent_files,
            });
        }
    }

    let workspace = open_target(path).map_err(|err| err.to_string())?;
    let scope = WorkspaceScope::from_snapshot(&workspace).map_err(|err| err.to_string())?;

    let selected_file = preferred_file
        .filter(|candidate| {
            let p = Path::new(candidate);
            !is_unc_path(p) && p.exists() && contains_file(&workspace, candidate)
        })
        .map(str::to_string)
        .or_else(|| workspace.initial_file.clone());

    let dialect = state.current_dialect();
    let document = match selected_file.as_deref() {
        Some(file_path) => {
            let target_path = Path::new(file_path);
            let saved_section = saved_section_for_path(state, target_path);
            Some(
                read_document_in_scope_at_section(target_path, saved_section, &scope, &dialect)
                    .map_err(|e| e.to_string())?,
            )
        }
        None => None,
    };

    let target = WorkspaceTarget {
        kind: workspace.kind,
        path: workspace.root_path.clone(),
    };
    let active_ws = ActiveWorkspace {
        scope: scope.clone(),
        snapshot: workspace.clone(),
    };

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    session
        .store
        .update_and_save(|persisted| {
            persisted.add_opened_target(target.clone());
            if let Some(doc) = document.as_ref() {
                if let Some(doc_path) = doc.path.as_ref() {
                    let file_name = doc.file_name.clone().unwrap_or_else(|| doc.title.clone());
                    persisted.record_open_file(
                        doc_path.clone(),
                        doc.title.clone(),
                        file_name,
                        Some(&target),
                    );
                }
            }
        })
        .map_err(|err| err.to_string())?;

    session.workspaces = merge_workspace_list(&session.workspaces, active_ws.clone());
    session.active = Some(active_ws);
    session.active_format = document.as_ref().map(|d| d.format);
    session.active_document_path = document
        .as_ref()
        .and_then(|d| d.path.as_deref())
        .map(PathBuf::from);
    session.pending_relative_link = None;
    session.last_committed = stamp;
    state.sync_active_scope(Some(ActiveScopeSnapshot {
        scope,
        active_format: session.active_format,
    }));

    let pos = document
        .as_ref()
        .and_then(|doc| doc.path.as_deref())
        .and_then(|p| session.store.get_position(p));
    let recent_files = session.store.state().recent_files.clone();
    let workspaces = snapshots_of(&session.workspaces);
    drop(session);

    state.clear_pending_launch_target_if_matches(Path::new(&workspace.root_path));

    Ok(OpenTargetResponse {
        workspace,
        workspaces,
        document,
        position: pos,
        recent_files,
    })
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let cleaned = stem.trim_end_matches([' ', '.']);
    let upper = cleaned.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return true;
    }
    if let Some(rest) = upper.strip_prefix("COM").or_else(|| upper.strip_prefix("LPT")) {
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
    let stem = trimmed
        .split_once('.')
        .map(|(s, _)| s)
        .unwrap_or(trimmed);
    if stem.is_empty() || is_windows_reserved_stem(stem) {
        return Err("文件名是系统保留名称，请换一个名称。".to_string());
    }
    if !is_supported_document_file(Path::new(trimmed)) {
        return Err("请保留受支持的扩展名（.md / .markdown / .mdown / .mkd / .txt / .epub / .pdf）。".to_string());
    }
    Ok(trimmed.to_string())
}

fn validate_mutable_document_target(
    raw_path: &Path,
    state: &AppState,
    allow_recent: bool,
) -> Result<PathBuf, String> {
    if is_unc_path(raw_path) {
        return Err("不支持操作网络路径或设备路径。".to_string());
    }
    let meta = match fs::symlink_metadata(raw_path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err("文件已不存在。".to_string());
        }
        Err(err) => return Err(format!("读取文件信息失败：{err}")),
    };
    if meta.file_type().is_symlink() {
        return Err("出于安全考虑，不支持操作符号链接。".to_string());
    }
    if !meta.file_type().is_file() {
        return Err("仅支持操作常规文档文件，不支持操作文件夹。".to_string());
    }

    let canonical = canonicalize_local_path(raw_path).map_err(|err| err.to_string())?;
    if !canonical.is_file() {
        return Err("仅支持操作常规文档文件，不支持操作文件夹。".to_string());
    }
    if !is_supported_document_file(&canonical) {
        return Err(
            "仅支持操作受支持的文档文件（.md / .markdown / .mdown / .mkd / .txt / .epub / .pdf）。"
                .to_string(),
        );
    }

    let in_recent = allow_recent && is_path_in_recent_files(state, &canonical);
    let in_allowed_workspace = state.get_workspaces().iter().any(|ws| {
        if !ws.scope.allows_document(&canonical) {
            return false;
        }
        if ws.snapshot.kind == WorkspaceKind::Folder {
            return !path_has_ignored_dir_relative_to(
                &canonical,
                Path::new(&ws.snapshot.root_path),
            );
        }
        true
    });
    if in_allowed_workspace || in_recent {
        return Ok(canonical);
    }

    Err("目标文件不在当前已打开工作区内。".to_string())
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

fn is_path_in_recent_files(state: &AppState, canonical_path: &Path) -> bool {
    let display = normalize_display_path(canonical_path);
    state
        .session
        .lock()
        .ok()
        .and_then(|guard| guard.store.find_recent(&display))
        .is_some()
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
pub async fn close_workspace_root(
    root_path: String,
    active_path: Option<String>,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FileMutationResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = close_workspace_root_with_stamp(&root_path, active_path.as_deref(), stamp, &state)?;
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

pub(crate) fn close_workspace_root_with_stamp(
    root_path: &str,
    active_path: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<FileMutationResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    let raw_root = Path::new(root_path);
    if is_unc_path(raw_root) {
        return Err("不支持操作网络路径或设备路径。".to_string());
    }
    let target_root = canonical_display_path(raw_root);
    let active_canon = active_path
        .filter(|s| !s.is_empty())
        .map(Path::new)
        .filter(|p| !is_unc_path(p))
        .map(canonical_display_path);

    let (remaining, removed_active, recent_files) = {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }

        let removed_ws = session
            .workspaces
            .iter()
            .find(|ws| paths_equal(Path::new(&ws.snapshot.root_path), &target_root))
            .cloned();

        let remaining: Vec<ActiveWorkspace> = session
            .workspaces
            .iter()
            .filter(|ws| !paths_equal(Path::new(&ws.snapshot.root_path), &target_root))
            .cloned()
            .collect();

        let removed_active = session.active.as_ref().is_some_and(|a| {
            paths_equal(Path::new(&a.snapshot.root_path), &target_root)
        }) || active_canon.as_ref().is_some_and(|ap_canon| {
            removed_ws
                .as_ref()
                .is_some_and(|ws| ws.scope.allows_document(ap_canon))
                && !remaining.iter().any(|ws| ws.scope.allows_document(ap_canon))
        });

        // Persist BEFORE mutating in-memory `session.workspaces` so save failures roll back cleanly.
        session
            .store
            .update_and_save(|persisted| {
                persisted.remove_opened_target(root_path);
                if removed_active {
                    persisted.last_active_file = None;
                }
            })
            .map_err(|err| err.to_string())?;

        session.workspaces = remaining.clone();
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
        )
    };

    if !removed_active {
        let current_active = state.get_active_workspace().map(|a| a.snapshot);
        return Ok(FileMutationResponse {
            workspace: current_active,
            workspaces: snapshots_of(&remaining),
            recent_files,
            active_changed: false,
            document: None,
            position: None,
            renamed_path: None,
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
                let saved_section = saved_section_for_path(state, target_file);
                let dialect = state.current_dialect();
                let doc = read_document_in_scope_at_section(
                    target_file,
                    saved_section,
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
        // A newer navigation took over while we were reading the fallback doc.
        return Ok(FileMutationResponse {
            workspace: session.active.as_ref().map(|a| a.snapshot.clone()),
            workspaces: snapshots_of(&session.workspaces),
            recent_files: session.store.state().recent_files.clone(),
            active_changed: false,
            document: None,
            position: None,
            renamed_path: None,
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
        active_changed: true,
        document: commit_doc,
        position: pos_out,
        renamed_path: None,
    })
}

#[tauri::command]
pub async fn remove_recent_file(
    path: String,
    app: AppHandle,
) -> Result<Vec<RecentEntry>, String> {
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
pub async fn reveal_in_explorer(
    path: String,
    open_dir: Option<bool>,
    app: AppHandle,
) -> Result<(), String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let raw_path = Path::new(&path);
        if is_unc_path(raw_path) {
            return Err("不支持打开网络路径或设备路径。".to_string());
        }
        let meta = fs::symlink_metadata(raw_path).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                "目标文件或文件夹已不存在。".to_string()
            } else {
                format!("无法读取目标信息：{err}")
            }
        })?;
        if meta.file_type().is_symlink() {
            return Err("出于安全考虑，不支持在资源管理器中直接打开符号链接。".to_string());
        }
        let canonical = canonicalize_local_path(raw_path).map_err(|err| err.to_string())?;

        let allowed = state.is_path_in_any_workspace_or_dir(&canonical)
            || is_path_in_recent_files(&state, &canonical);
        if !allowed {
            return Err("目标路径不在当前已打开工作区或最近阅读记录中。".to_string());
        }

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

        #[cfg(all(unix, not(target_os = "macos")))]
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
        let res = rename_scoped_file_with_stamp(
            &path,
            &new_name,
            active_path.as_deref(),
            stamp,
            &state,
        )?;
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

    // Distinguish true self/case-only rename from colliding distinct file (including symlinks).
    let dest_meta = fs::symlink_metadata(&dest).ok();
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

    if old_name != valid_name {
        fs::rename(&canonical, &dest).map_err(|err| format!("重命名失败：{err}"))?;
    }
    let new_canonical = canonicalize_local_path(&dest).unwrap_or_else(|_| dest.clone());
    let new_display = normalize_display_path(&new_canonical);

    let current_workspaces = state.get_workspaces();
    let refreshed_workspaces =
        rescan_workspaces_after_mutation(&current_workspaces, Some((&canonical, &new_canonical)), None);

    let new_owning = refreshed_workspaces
        .iter()
        .find(|ws| ws.scope.allows_document(&new_canonical))
        .cloned();

    let (next_doc, next_pos) = if active_changed {
        if let Some(ref owning) = new_owning {
            let saved_section = saved_section_for_path(state, &canonical);
            let dialect = state.current_dialect();
            match read_document_in_scope_at_section(
                &new_canonical,
                saved_section,
                &owning.scope,
                &dialect,
            ) {
                Ok(doc) => (Some(doc), None),
                Err(err) => {
                    // Roll back rename when changing extensions makes the active document unreadable.
                    if old_name != valid_name {
                        let _ = fs::rename(&dest, &canonical);
                    }
                    return Err(format!("重命名后无法读取该文档（已自动恢复原文件名）：{err}"));
                }
            }
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let new_title_opt = next_doc.as_ref().map(|d| d.title.as_str());
    // Migrate sidecar annotations outside `session` lock after readability rollback checks passed.
    if !paths_equal(&canonical, &new_canonical) || old_name != valid_name {
        if let Err(err) = state.annotations.rename_document(&canonical, &new_canonical) {
            eprintln!("Failed to migrate annotations on rename: {err}");
        }
    }

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let _ = session.store.update_and_save(|persisted| {
        persisted.rename_file_history(&old_display, &new_display, &valid_name, new_title_opt);
    });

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
        if let Some(refreshed) = refreshed_workspaces
            .iter()
            .find(|ws| ws.snapshot.kind == cur.snapshot.kind && paths_equal(Path::new(&ws.snapshot.root_path), match_root))
        {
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
        active_changed: effective_active_changed,
        document: if effective_active_changed { next_doc } else { None },
        position: pos,
        renamed_path: Some(new_display),
    })
}

fn move_file_to_recycle_bin(canonical: &Path) -> Result<(), String> {
    let display = normalize_display_path(canonical);
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        use windows::Win32::Storage::FileSystem::GetVolumePathNameW;
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL,
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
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
            if vol_ok.is_ok() {
                let mut info = SHQUERYRBINFO {
                    cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
                    i64Size: 0,
                    i64NumItems: 0,
                };
                // SAFETY: `vol_buf` contains a null-terminated volume root path from `GetVolumePathNameW`.
                let query_hr = unsafe { SHQueryRecycleBinW(vol_buf.as_ptr(), &mut info) };
                if query_hr < 0 {
                    return Err(
                        "目标磁盘不支持系统回收站，已取消删除以防止文件被永久移除。".to_string(),
                    );
                }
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
        let hr = unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
        };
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

    #[cfg(all(unix, not(target_os = "macos")))]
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

    let mut dialog = app
        .dialog()
        .message(format!(
            "确定要将以下文件移入回收站吗？\n\n{}\n{}\n\n你可以随时从系统回收站恢复该文件。",
            file_name, display
        ))
        .title("确认移入回收站")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "移入回收站".to_string(),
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
        let res = trash_scoped_file_with_deleter_confirmed(
            &path,
            Some(&canonical),
            active_path.as_deref(),
            stamp,
            &state,
            move_file_to_recycle_bin,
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

    deleter(&canonical)?;
    if let Err(err) = state.annotations.remove_document(&canonical) {
        eprintln!("Failed to remove trashed file annotations: {err}");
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
                    let saved_section = saved_section_for_path(state, target_file);
                    let dialect = state.current_dialect();
                    next_doc = read_document_in_scope_at_section(
                        target_file,
                        saved_section,
                        &ws.scope,
                        &dialect,
                    )
                    .ok();
                }
            }
        }
    }

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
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

    // Patch matching workspaces inside current `session.workspaces` (removing deleted SingleFile root).
    let mut merged: Vec<ActiveWorkspace> = Vec::with_capacity(session.workspaces.len());
    for cur in &session.workspaces {
        let cur_root = Path::new(&cur.snapshot.root_path);
        if cur.snapshot.kind == WorkspaceKind::SingleFile && paths_equal(cur_root, &canonical) {
            continue;
        }
        if let Some(refreshed) = refreshed_workspaces
            .iter()
            .find(|ws| ws.snapshot.kind == cur.snapshot.kind && paths_equal(Path::new(&ws.snapshot.root_path), cur_root))
        {
            merged.push(refreshed.clone());
        } else {
            merged.push(cur.clone());
        }
    }
    session.workspaces = merged;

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
        active_changed: effective_active_changed,
        document: if effective_active_changed { next_doc } else { None },
        position: pos,
        renamed_path: None,
    })
}

fn validate_scoped_annotation_doc(path: &str, state: &AppState) -> Result<PathBuf, String> {
    let raw = Path::new(path);
    if is_unc_path(raw) {
        return Err("不支持对网络路径或设备路径进行批注操作。".to_string());
    }
    let meta = fs::symlink_metadata(raw)
        .map_err(|_| "目标文档不在当前已打开工作区内或不可用。".to_string())?;
    if meta.file_type().is_symlink() {
        return Err("出于安全考虑，不支持对符号链接进行批注操作。".to_string());
    }
    let canonical = canonicalize_local_path(raw)
        .map_err(|_| "目标文档不在当前已打开工作区内或不可用。".to_string())?;

    // Check workspace membership BEFORE revealing file type or format details.
    let workspaces = state.get_workspaces();
    let allowed_ws = workspaces.iter().any(|ws| {
        if !ws.scope.allows_document(&canonical) {
            return false;
        }
        if ws.snapshot.kind == WorkspaceKind::Folder {
            return !path_has_ignored_dir_relative_to(
                &canonical,
                Path::new(&ws.snapshot.root_path),
            );
        }
        true
    });
    if !allowed_ws {
        return Err("目标文档不在当前已打开工作区内或不可用。".to_string());
    }
    if !canonical.is_file() {
        return Err("目标不是受支持的常规文档文件。".to_string());
    }
    match DocumentFormat::from_path(&canonical) {
        Some(DocumentFormat::Pdf) => Err("PDF 文档暂不支持批注操作。".to_string()),
        Some(DocumentFormat::Markdown | DocumentFormat::PlainText | DocumentFormat::Epub) => {
            Ok(canonical)
        }
        None => Err("目标不是受支持的常规文档文件。".to_string()),
    }
}

#[tauri::command]
pub async fn search_workspace(
    query: String,
    case_sensitive: Option<bool>,
    format_filter: Option<DocumentFormat>,
    root_filter: Option<String>,
    limit: Option<usize>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<WorkspaceSearchResponse, String> {
    let my_seq = state.next_search_seq();
    let opts = SearchOptions {
        query,
        case_sensitive: case_sensitive.unwrap_or(false),
        limit: limit.unwrap_or(200),
        max_hits_per_file: 5,
        format_filter,
        root_filter,
    };
    run_blocking(move || {
        let state = app.state::<AppState>();
        search_workspace_impl(opts, my_seq, &state)
    })
    .await
}

pub(crate) fn search_workspace_impl(
    options: SearchOptions,
    search_seq: u64,
    state: &AppState,
) -> Result<WorkspaceSearchResponse, String> {
    let pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = state
        .get_workspaces()
        .into_iter()
        .map(|ws| (ws.scope, ws.snapshot))
        .collect();
    state
        .search_engine
        .search_workspaces(&pairs, &options, || state.current_search_seq() != search_seq)
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn list_annotations(path: String, app: AppHandle) -> Result<Vec<Annotation>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        list_annotations_impl(&path, &state)
    })
    .await
}

pub(crate) fn list_annotations_impl(path: &str, state: &AppState) -> Result<Vec<Annotation>, String> {
    let canonical = validate_scoped_annotation_doc(path, state)?;
    state
        .annotations
        .list(&canonical)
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
    state
        .annotations
        .create(&canonical, anchor, color, note)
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
    state
        .annotations
        .update(&canonical, id, color, note)
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn delete_annotation(
    path: String,
    id: String,
    app: AppHandle,
) -> Result<bool, String> {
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
    state
        .annotations
        .delete(&canonical, id)
        .map_err(|err| err.to_string())
}

fn build_annotations_markdown_export(
    path: &str,
    doc_title: Option<&str>,
    state: &AppState,
) -> Result<(String, String), String> {
    let canonical = validate_scoped_annotation_doc(path, state)?;
    let items = state
        .annotations
        .list(&canonical)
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

fn sanitize_export_file_stem(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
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
        FilePath::Url(_) => return Err("不支持导出到该目标位置。".to_string()),
    };

    run_blocking(move || {
        reader_core::FileAnnotationStore::write_markdown_export(&dest, &markdown).map_err(|err| {
            match err {
                reader_core::CoreError::OutOfScope(_) => {
                    "不支持导出到网络路径、设备路径或包含符号链接的目录。".to_string()
                }
                reader_core::CoreError::InvalidPath(_) => {
                    "导出文件名不合法，请使用 .md / .markdown 扩展名且避免保留名称或覆盖符号链接。"
                        .to_string()
                }
                other => format!("保存导出文件失败：{other}"),
            }
        })?;
        Ok(Some(normalize_display_path(&dest)))
    })
    .await
}

fn ensure_active_exportable_document(state: &AppState) -> Result<PathBuf, String> {
    let session = state.session.lock().map_err(|e| e.to_string())?;
    let Some(doc_path) = session.active_document_path.clone() else {
        return Err("当前没有可导出的打开文档。".to_string());
    };
    if session.active_format == Some(DocumentFormat::Pdf) {
        return Err("PDF 文档本身不支持再次导出为 PDF。".to_string());
    }
    Ok(doc_path)
}

fn sanitize_pdf_export_file_name(raw_title: Option<&str>, active_doc_path: Option<&Path>) -> String {
    let fallback_stem = active_doc_path
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("document");
    let raw_stem = raw_title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_stem);
    let without_ext = if raw_stem.len() > 4
        && raw_stem.as_bytes()[raw_stem.len() - 4..].eq_ignore_ascii_case(b".pdf")
    {
        &raw_stem[..raw_stem.len() - 4]
    } else {
        raw_stem
    };
    let cleaned: String = without_ext
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let truncated: String = cleaned.trim().chars().take(120).collect();
    let trimmed = truncated.trim_end_matches(['.', ' ']);
    let head = trimmed
        .split_once('.')
        .map(|(s, _)| s)
        .unwrap_or(trimmed)
        .trim_end_matches(['.', ' ']);
    let stem = if trimmed.is_empty() || head.is_empty() || is_windows_reserved_stem(head) {
        "document".to_string()
    } else {
        trimmed.to_string()
    };
    format!("{stem}.pdf")
}

fn map_pdf_export_validation_error(err: reader_core::CoreError) -> String {
    match err {
        reader_core::CoreError::OutOfScope(_) => {
            "不支持导出到网络路径、设备路径或包含符号链接的目录。".to_string()
        }
        reader_core::CoreError::InvalidPath(_) => {
            "导出文件名不合法，请使用 .pdf 扩展名且避免保留名称或覆盖符号链接。".to_string()
        }
        other => format!("导出路径校验失败：{other}"),
    }
}

#[tauri::command]
pub async fn pick_pdf_export_target(
    doc_title: Option<String>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<u64>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    let (default_name, source_doc_path, session_epoch) = {
        let app_clone = app.clone();
        run_blocking(move || {
            let state = app_clone.state::<AppState>();
            if state.is_pdf_export_in_progress() {
                return Err("正在导出 PDF，请等待当前导出完成。".to_string());
            }
            let active_path = ensure_active_exportable_document(&state)?;
            let epoch = state.current_session_epoch();
            let default_name = sanitize_pdf_export_file_name(
                doc_title.as_deref(),
                Some(active_path.as_path()),
            );
            Ok((default_name, active_path, epoch))
        })
        .await?
    };

    let mut dialog = app
        .dialog()
        .file()
        .set_title("导出为 PDF")
        .set_file_name(&default_name)
        .add_filter("PDF", &["pdf"]);
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(dialog.blocking_save_file())).await?;
    let Some(picked_path) = picked else {
        app.state::<AppState>().clear_pending_pdf_export();
        return Ok(None);
    };

    let dest = match picked_path {
        FilePath::Path(p) => p,
        FilePath::Url(_) => {
            app.state::<AppState>().clear_pending_pdf_export();
            return Err("不支持导出到该目标位置。".to_string());
        }
    };

    run_blocking(move || {
        let state = app.state::<AppState>();
        let current_doc = ensure_active_exportable_document(&state).inspect_err(|_| {
            state.clear_pending_pdf_export();
        })?;
        if !paths_equal(&current_doc, &source_doc_path)
            || state.current_session_epoch() != session_epoch
        {
            state.clear_pending_pdf_export();
            return Err("当前打开的文档已变更，请重新选择导出位置。".to_string());
        }
        let safe_dest = reader_core::validate_pdf_export_path(&dest).map_err(|err| {
            state.clear_pending_pdf_export();
            map_pdf_export_validation_error(err)
        })?;
        let token = state.authorize_pdf_export(safe_dest, source_doc_path, session_epoch);
        Ok(Some(token))
    })
    .await
}

#[tauri::command]
pub async fn export_authorized_pdf(
    token: u64,
    paper_size: PaperSize,
    orientation: PageOrientation,
    include_backgrounds: bool,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<String, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let guard = state
            .try_begin_pdf_export()
            .ok_or_else(|| "正在导出 PDF，请等待当前导出完成。".to_string())?;
        let authorized = state
            .take_authorized_pdf_export(token)
            .ok_or_else(|| "PDF 导出授权已失效，请重新选择保存位置。".to_string())?;
        if authorized.session_epoch != state.current_session_epoch() {
            return Err("会话状态已刷新，请重新选择 PDF 保存位置。".to_string());
        }
        let current_doc = ensure_active_exportable_document(&state)?;
        if !paths_equal(&current_doc, &authorized.source_doc_path) {
            return Err("当前文档已切换，已取消导出以免写入错误文件。".to_string());
        }

        let display_dest = normalize_display_path(&authorized.dest_path);
        let options = PdfExportOptions {
            output_path: display_dest.clone(),
            paper_size,
            orientation,
            include_backgrounds,
            margin_top_in: 0.55,
            margin_bottom_in: 0.55,
            margin_left_in: 0.55,
            margin_right_in: 0.55,
        };
        crate::pdf_export::WebView2PdfExporter::new(window)
            .export_pdf_with_guard(&options, guard)
            .map_err(|err| match err {
                reader_core::CoreError::OutOfScope(_)
                | reader_core::CoreError::InvalidPath(_) => map_pdf_export_validation_error(err),
                other => other.to_string(),
            })?;
        Ok(display_dest)
    })
    .await
}

#[cfg(test)]
pub(crate) fn open_workspace_internal(
    path: &Path,
    preferred_file: Option<&str>,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(None, None);
    open_workspace_internal_with_stamp(path, preferred_file, stamp, state)
}

#[cfg(test)]
pub(crate) fn read_markdown_file_impl(
    path: &str,
    state: &AppState,
) -> Result<ReadFileResponse, String> {
    let stamp = state.register_request(None, None);
    read_markdown_file_with_stamp(path, stamp, state)
}

#[cfg(test)]
pub(crate) fn open_relative_markdown_impl(
    base_path: &str,
    relative_href: &str,
    state: &AppState,
) -> Result<RelativeOpenResponse, String> {
    let stamp = state.register_request(None, None);
    open_relative_markdown_with_stamp(base_path, relative_href, stamp, state)
}

#[cfg(test)]
pub(crate) fn open_recent_file_impl(
    path: &str,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(None, None);
    open_recent_file_with_stamp(path, stamp, state)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use crate::state::CloseIntent;

    use super::*;

    #[test]
    fn enforces_scope_on_read_and_relative_links_and_switches_workspace_for_recent_files() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        let a1 = folder_a.join("a1.md");
        let a2 = folder_a.join("a2.md");
        let b1 = folder_b.join("b1.md");
        let single = temp.path().join("single.md");

        fs::write(&a1, "# A1\n\n[Go A2](a2.md#sec)").unwrap();
        fs::write(&a2, "# A2\n\n## sec").unwrap();
        fs::write(&b1, "# B1").unwrap();
        fs::write(&single, "# Single").unwrap();

        let state = AppState::new(state_file);

        // Open folder A -> opens a1.md
        let opened_a = open_workspace_internal(&folder_a, None, &state).unwrap();
        assert_eq!(opened_a.workspace.kind, WorkspaceKind::Folder);

        // Relative link inside folder A works and returns fragment
        let rel = open_relative_markdown_impl(&a1.to_string_lossy(), "a2.md#sec", &state).unwrap();
        match rel {
            RelativeOpenResponse::Opened {
                document, fragment, ..
            } => {
                assert_eq!(document.title, "A2");
                assert_eq!(fragment.as_deref(), Some("sec"));
            }
            other => panic!("expected Opened, got {other:?}"),
        }

        // Relative link escaping folder A requires explicit confirmation and does NOT switch scope yet
        let escape =
            open_relative_markdown_impl(&a1.to_string_lossy(), "../folder-b/b1.md", &state)
                .unwrap();
        assert!(matches!(
            escape,
            RelativeOpenResponse::RequiresConfirmation {
                single_file_mode: false,
                ..
            }
        ));
        assert_eq!(
            state.get_active_workspace().unwrap().snapshot.display_name,
            "folder-a"
        );

        // Direct read_markdown_file outside active scope is rejected
        let direct_outside = read_markdown_file_impl(&b1.to_string_lossy(), &state);
        assert!(direct_outside.is_err());

        // Open folder B and single file so both appear in recent history
        open_workspace_internal(&folder_b, None, &state).unwrap();
        open_workspace_internal(&single, None, &state).unwrap();

        // Clicking a1.md in recent files switches workspace back to folder A
        let switched = open_recent_file_impl(&a1.to_string_lossy(), &state).unwrap();
        assert_eq!(switched.workspace.kind, WorkspaceKind::Folder);
        assert_eq!(switched.workspace.display_name, "folder-a");
        assert_eq!(switched.document.as_ref().unwrap().title, "A1");

        // Clicking single.md in recent files opens it as a single-file workspace
        let switched_single = open_recent_file_impl(&single.to_string_lossy(), &state).unwrap();
        assert_eq!(switched_single.workspace.kind, WorkspaceKind::SingleFile);
        assert_eq!(switched_single.document.as_ref().unwrap().title, "Single");
    }

    #[test]
    fn preserves_active_workspace_and_scope_when_state_save_fails() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        let a1 = folder_a.join("a1.md");
        let b1 = folder_b.join("b1.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&b1, "# B1").unwrap();

        let state = AppState::new(state_file.clone());
        open_workspace_internal(&folder_a, None, &state).unwrap();

        // Lock state file read-only so switching to folder_b fails at persistence time.
        let mut perms = fs::metadata(&state_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&state_file, perms).unwrap();

        let err = open_workspace_internal(&folder_b, None, &state)
            .expect_err("workspace switch must fail when state persistence fails");
        assert!(!err.is_empty());

        // Restore write permission for cleanup.
        let mut restore_perms = fs::metadata(&state_file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        restore_perms.set_readonly(false);
        fs::set_permissions(&state_file, restore_perms).unwrap();

        // Active workspace, scope, and persisted store must all remain at folder_a.
        let active = state.get_active_workspace().expect("folder_a still active");
        assert_eq!(active.snapshot.display_name, "folder-a");
        assert!(active.scope.allows_markdown(&canonical_display_path(&a1)));
        assert!(!active.scope.allows_markdown(&canonical_display_path(&b1)));

        assert!(read_markdown_file_impl(&b1.to_string_lossy(), &state).is_err());
        assert!(read_markdown_file_impl(&a1.to_string_lossy(), &state).is_ok());

        let session = state.session.lock().unwrap();
        assert_eq!(
            session.store.state().last_active_file.as_deref(),
            Some(canonical_display_path(&a1).to_string_lossy().as_ref())
        );
    }

    #[test]
    fn rejects_stale_out_of_order_workspace_switch_without_mutating_backend_state() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        let a1 = folder_a.join("a1.md");
        let b1 = folder_b.join("b1.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&b1, "# B1").unwrap();

        let state = AppState::new(state_file);

        // (a) seq=1 registered first, seq=2 registered & committed to folder-b
        let stamp1 = state.register_request(Some(1), Some(1));
        let stamp2 = state.register_request(Some(1), Some(2));
        open_workspace_internal_with_stamp(&folder_b, None, stamp2, &state).unwrap();

        // Out-of-order seq=1 trying to commit folder-a must be rejected and leave folder-b intact
        let stale_err = open_workspace_internal_with_stamp(&folder_a, None, stamp1, &state)
            .expect_err("stale seq=1 must be rejected");
        assert_eq!(stale_err, STALE_REQUEST_ERR);

        let active = state.get_active_workspace().unwrap();
        assert_eq!(active.snapshot.display_name, "folder-b");
        assert!(active.scope.allows_markdown(&canonical_display_path(&b1)));
        assert!(!active.scope.allows_markdown(&canonical_display_path(&a1)));

        // (b) seq=3 registered, seq=4 registered (not yet committed) -> seq=3 already stale
        let stamp3 = state.register_request(Some(1), Some(3));
        let _stamp4 = state.register_request(Some(1), Some(4));
        let superseded_err = open_workspace_internal_with_stamp(&folder_a, None, stamp3, &state)
            .expect_err("seq=3 superseded by registered seq=4");
        assert_eq!(superseded_err, STALE_REQUEST_ERR);
        assert_eq!(
            state.get_active_workspace().unwrap().snapshot.display_name,
            "folder-b"
        );
    }

    #[test]
    fn rejects_stale_document_read_after_workspace_switch() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        let a1 = folder_a.join("a1.md");
        let a2 = folder_a.join("a2.md");
        let b1 = folder_b.join("b1.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&a2, "# A2").unwrap();
        fs::write(&b1, "# B1").unwrap();

        let state = AppState::new(state_file);

        let stamp1 = state.register_request(Some(1), Some(1));
        open_workspace_internal_with_stamp(&folder_a, None, stamp1, &state).unwrap();

        // Register read for a2 at seq=2, then workspace switches to folder-b at seq=3
        let stamp2 = state.register_request(Some(1), Some(2));
        let stamp3 = state.register_request(Some(1), Some(3));
        open_workspace_internal_with_stamp(&folder_b, None, stamp3, &state).unwrap();

        let err = read_markdown_file_with_stamp(&a2.to_string_lossy(), stamp2, &state)
            .expect_err("stale read after workspace switch must be rejected");
        assert_eq!(err, STALE_REQUEST_ERR);

        let session = state.session.lock().unwrap();
        assert_eq!(
            session.store.state().last_active_file.as_deref(),
            Some(canonical_display_path(&b1).to_string_lossy().as_ref())
        );
    }

    #[test]
    fn prompts_and_authorizes_relative_link_from_single_file_workspace() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let book_dir = temp.path().join("book");
        fs::create_dir_all(&book_dir).unwrap();

        let guide = book_dir.join("guide.md");
        let chapter = book_dir.join("chapter.md");
        fs::write(&guide, "# Guide\n\n[Next](chapter.md#part2)").unwrap();
        fs::write(&chapter, "# Chapter\n\n## part2").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&guide, None, &state).unwrap();

        // Following sibling link from SingleFile workspace prompts instead of reading silently
        let prompt =
            open_relative_markdown_impl(&guide.to_string_lossy(), "chapter.md#part2", &state)
                .unwrap();
        let token = match prompt {
            RelativeOpenResponse::RequiresConfirmation {
                token,
                target_file_name,
                suggested_folder_name,
                fragment,
                single_file_mode,
                ..
            } => {
                assert!(single_file_mode);
                assert_eq!(target_file_name, "chapter.md");
                assert_eq!(suggested_folder_name, "book");
                assert_eq!(fragment.as_deref(), Some("part2"));
                token
            }
            other => panic!("expected RequiresConfirmation, got {other:?}"),
        };

        // Workspace remains SingleFile(guide.md) before confirmation
        assert_eq!(
            state.get_active_workspace().unwrap().snapshot.kind,
            WorkspaceKind::SingleFile
        );

        // Wrong token fails cleanly
        let bad_stamp = state.register_request(None, None);
        assert!(
            confirm_relative_markdown_with_stamp(token + 999, true, bad_stamp, &state).is_err()
        );

        // Confirm with open_folder=true switches to parent folder and opens chapter.md
        let confirm_stamp = state.register_request(None, None);
        let confirmed = confirm_relative_markdown_with_stamp(token, true, confirm_stamp, &state)
            .expect("confirmed folder switch");
        assert_eq!(confirmed.workspace.kind, WorkspaceKind::Folder);
        assert_eq!(confirmed.workspace.display_name, "book");
        assert_eq!(confirmed.document.as_ref().unwrap().title, "Chapter");
        assert_eq!(confirmed.fragment.as_deref(), Some("part2"));

        // Re-open guide as SingleFile (close `book` folder first so single-file scope is isolated)
        let close_stamp = state.register_request(None, None);
        close_workspace_root_with_stamp(&book_dir.to_string_lossy(), None, close_stamp, &state)
            .expect("close book folder");
        open_workspace_internal(&guide, None, &state).unwrap();
        let prompt2 =
            open_relative_markdown_impl(&guide.to_string_lossy(), "chapter.md", &state).unwrap();
        let token2 = match prompt2 {
            RelativeOpenResponse::RequiresConfirmation { token, .. } => token,
            other => panic!("expected RequiresConfirmation, got {other:?}"),
        };
        let confirm_stamp2 = state.register_request(None, None);
        let single_res =
            confirm_relative_markdown_with_stamp(token2, false, confirm_stamp2, &state)
                .expect("confirmed single-file switch");
        assert_eq!(single_res.workspace.kind, WorkspaceKind::SingleFile);
        assert_eq!(single_res.document.as_ref().unwrap().title, "Chapter");
    }

    #[test]
    fn allows_fresh_bootstrap_and_navigation_after_webview_reload() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let samples_dir = temp.path().join("samples");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&samples_dir).unwrap();
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        fs::write(samples_dir.join("welcome.md"), "# Welcome").unwrap();
        let a1 = folder_a.join("a1.md");
        let a2 = folder_a.join("a2.md");
        let b1 = folder_b.join("b1.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&a2, "# A2").unwrap();
        fs::write(&b1, "# B1").unwrap();

        let state = AppState::new(state_file);

        // Session 1: initial bootstrap -> epoch=1, then advance request seq to 6
        let boot1 = bootstrap_session_with_samples(Some(samples_dir.clone()), &state).unwrap();
        assert_eq!(boot1.session_epoch, 1);

        let s1_open_a = state.register_request(Some(1), Some(2));
        open_workspace_internal_with_stamp(&folder_a, None, s1_open_a, &state).unwrap();

        let s1_read_a2 = state.register_request(Some(1), Some(6));
        read_markdown_file_with_stamp(&a2.to_string_lossy(), s1_read_a2, &state).unwrap();

        // Simulate WebView reload without restarting Tauri process -> fresh session_epoch=2
        let boot2 = bootstrap_session_with_samples(Some(samples_dir), &state).unwrap();
        assert_eq!(boot2.session_epoch, 2);
        assert_eq!(
            boot2.workspace.as_ref().unwrap().display_name,
            "folder-a"
        );
        assert_eq!(boot2.active_document.as_ref().unwrap().title, "A2");

        // Late in-flight request from epoch=1 (even with seq=99) must be rejected in epoch=2
        let late_epoch1 = state.register_request(Some(1), Some(99));
        let stale_err =
            open_workspace_internal_with_stamp(&folder_b, None, late_epoch1, &state)
                .expect_err("old epoch request must be rejected after reload");
        assert_eq!(stale_err, STALE_REQUEST_ERR);
        assert_eq!(
            state.get_active_workspace().unwrap().snapshot.display_name,
            "folder-a"
        );

        // Fresh navigation in epoch=2 starting with low client seq=2 must succeed immediately!
        let fresh_epoch2 = state.register_request(Some(2), Some(2));
        let opened_b =
            open_workspace_internal_with_stamp(&folder_b, None, fresh_epoch2, &state)
                .expect("fresh navigation in epoch=2 must not be treated as stale");
        assert_eq!(opened_b.workspace.display_name, "folder-b");
        assert_eq!(opened_b.document.as_ref().unwrap().title, "B1");
    }

    #[test]
    fn close_intent_handles_preferences_tray_fallback_and_exit_override() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("close-state.json");
        let state = AppState::new(state_file.clone());

        state.set_tray_available(true);
        assert_eq!(state.resolve_close_intent(), CloseIntent::PromptUser);

        set_close_behavior_impl(CloseBehavior::MinimizeToTray, &state)
            .expect("save minimize-to-tray");
        assert_eq!(state.resolve_close_intent(), CloseIntent::HideToTray);

        // When tray is unavailable, MinimizeToTray safely falls back to exit rather than stranding hidden windows.
        state.set_tray_available(false);
        assert_eq!(
            state.resolve_close_intent(),
            CloseIntent::RequestFlushAndExit
        );

        // Transactional persistence failure keeps previous close_behavior unchanged.
        let mut perms = fs::metadata(&state_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&state_file, perms).unwrap();
        assert!(set_close_behavior_impl(CloseBehavior::Exit, &state).is_err());
        assert_eq!(state.get_close_behavior(), CloseBehavior::MinimizeToTray);

        let mut restore_perms = fs::metadata(&state_file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        restore_perms.set_readonly(false);
        fs::set_permissions(&state_file, restore_perms).unwrap();

        set_close_behavior_impl(CloseBehavior::Exit, &state).expect("save exit");
        assert_eq!(
            state.resolve_close_intent(),
            CloseIntent::RequestFlushAndExit
        );

        state.mark_allow_exit();
        assert_eq!(state.resolve_close_intent(), CloseIntent::AllowExit);
    }

    #[test]
    fn opens_txt_document_and_switches_sections_with_saved_progress() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("txt-state.json");
        let docs_dir = temp.path().join("books");
        fs::create_dir_all(&docs_dir).unwrap();

        let txt_path = docs_dir.join("story.txt");
        let filler = "这是用于填充分节阈值的正文段落文字。\n".repeat(4500);
        let full_txt = format!("第一章 开始\n{filler}\n第二章 转折\n{filler}\n第三章 尾声\n最终结局段落。\n");
        fs::write(&txt_path, full_txt.as_bytes()).unwrap();

        let state = AppState::new(state_file.clone());
        let opened = open_workspace_internal(&txt_path, None, &state).expect("open txt");
        let doc0 = opened.document.as_ref().expect("doc0 present");
        assert_eq!(doc0.toc.len(), 3);
        let sec0 = doc0.section.as_ref().expect("section info present");
        assert_eq!(sec0.index, 0);
        assert_eq!(sec0.total, 3);

        let stamp = state.register_request(None, None);
        let switched = read_document_section_with_stamp(
            &txt_path.to_string_lossy(),
            2,
            stamp,
            &state,
        )
        .expect("switch to section 2");
        assert_eq!(switched.document.section.as_ref().unwrap().index, 2);
        assert!(switched.document.html.contains("最终结局段落。"));

        // Reload AppState from disk and verify re-opening restores section 2 automatically
        let reloaded = AppState::new(state_file);
        let restored = open_workspace_internal(&txt_path, None, &reloaded).expect("reopen txt");
        assert_eq!(restored.document.unwrap().section.unwrap().index, 2);
    }

    #[test]
    fn epub_workspace_opens_switches_chapters_and_restores_saved_chapter() {
        use std::io::Write;
        use reader_core::DocumentFormat;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("epub-state.json");
        let docs_dir = temp.path().join("library");
        fs::create_dir_all(&docs_dir).unwrap();
        let epub_path = docs_dir.join("reader-test.epub");

        {
            let file = fs::File::create(&epub_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            let deflated =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

            zip.start_file("mimetype", stored).unwrap();
            zip.write_all(b"application/epub+zip").unwrap();

            zip.start_file("META-INF/container.xml", deflated).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#,
            )
            .unwrap();

            zip.start_file("OEBPS/content.opf", deflated).unwrap();
            zip.write_all(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>电子书闭环测试</dc:title></metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="c1"/><itemref idref="c2"/></spine>
</package>"#
                    .as_bytes(),
            )
            .unwrap();

            zip.start_file("OEBPS/nav.xhtml", deflated).unwrap();
            zip.write_all(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol>
  <li><a href="c1.xhtml">第一章</a></li>
  <li><a href="c2.xhtml">第二章</a></li>
</ol></nav></body></html>"#
                    .as_bytes(),
            )
            .unwrap();

            zip.start_file("OEBPS/c1.xhtml", deflated).unwrap();
            zip.write_all(b"<html><body><h1>Ch 1</h1><p>First chapter</p></body></html>")
                .unwrap();
            zip.start_file("OEBPS/c2.xhtml", deflated).unwrap();
            zip.write_all(b"<html><body><h1>Ch 2</h1><p>Second chapter body</p></body></html>")
                .unwrap();
            zip.finish().unwrap();
        }

        let state = AppState::new(state_file.clone());
        let opened = open_workspace_internal(&epub_path, None, &state).expect("open epub");
        let doc0 = opened.document.as_ref().expect("doc0");
        assert_eq!(doc0.format, DocumentFormat::Epub);
        assert_eq!(doc0.toc.len(), 2);
        assert_eq!(doc0.section.as_ref().unwrap().index, 0);

        let stamp = state.register_request(None, None);
        let switched = read_document_section_with_stamp(
            &epub_path.to_string_lossy(),
            1,
            stamp,
            &state,
        )
        .expect("switch to chapter 1");
        assert_eq!(switched.document.section.as_ref().unwrap().index, 1);
        assert!(switched.document.html.contains("Second chapter body"));

        let reloaded = AppState::new(state_file);
        let restored = open_workspace_internal(&epub_path, None, &reloaded).expect("reopen epub");
        assert_eq!(restored.document.unwrap().section.unwrap().index, 1);
    }

    #[test]
    fn pdf_workspace_opens_and_persists_saved_page_position() {
        use reader_core::DocumentFormat;

        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("pdf-state.json");
        let docs_dir = temp.path().join("library");
        fs::create_dir_all(&docs_dir).unwrap();
        let pdf_path = docs_dir.join("manual.pdf");
        let pdf_bytes = b"%PDF-1.4\n%minimal pdf stream\n%%EOF\n";
        fs::write(&pdf_path, pdf_bytes).unwrap();

        let state = AppState::new(state_file.clone());
        let opened = open_workspace_internal(&pdf_path, None, &state).expect("open pdf");
        let doc = opened.document.as_ref().expect("pdf document");
        assert_eq!(doc.format, DocumentFormat::Pdf);
        assert_eq!(doc.title, "manual");
        assert_eq!(doc.file_size_bytes, Some(pdf_bytes.len() as u64));
        assert!(doc
            .resource_url
            .as_deref()
            .is_some_and(|url| url.contains("pdfdoc")));

        let canonical_key = doc.path.clone().unwrap();
        {
            let mut session = state.session.lock().unwrap();
            session
                .store
                .update_and_save(|persisted| {
                    persisted.save_position(
                        &canonical_key,
                        ReadingPosition {
                            scroll_top: 420.0,
                            scroll_ratio: 0.45,
                            active_heading_id: Some("pdf-page-5".to_string()),
                            section_index: Some(4),
                            page_offset_ratio: Some(0.35),
                            updated_at: 1700000555,
                        },
                    );
                })
                .expect("save pdf position");
        }

        let reloaded = AppState::new(state_file);
        let restored = open_workspace_internal(&pdf_path, None, &reloaded).expect("reopen pdf");
        let restored_pos = restored.position.expect("saved pdf position");
        assert_eq!(restored_pos.section_index, Some(4));
        assert_eq!(restored_pos.page_offset_ratio, Some(0.35));
        assert_eq!(
            restored_pos.active_heading_id.as_deref(),
            Some("pdf-page-5")
        );
    }

    #[test]
    fn exit_generation_cancels_cleanly_on_save_failure_and_allows_retry() {
        let temp = TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("exit-gen.json"));

        let gen1 = state.try_begin_exit().expect("first graceful exit begins");
        assert!(state.is_exit_generation_active(gen1));
        assert!(
            state.try_begin_exit().is_none(),
            "duplicate begin while in progress must be ignored"
        );

        state.cancel_exit();
        assert!(
            !state.is_exit_generation_active(gen1),
            "cancelled generation must prevent 1500ms failsafe exit"
        );

        let gen2 = state
            .try_begin_exit()
            .expect("retry after cancel starts new generation");
        assert!(gen2 > gen1);
        assert!(state.is_exit_generation_active(gen2));

        state.mark_allow_exit();
        assert!(!state.is_exit_generation_active(gen2));
    }

    #[test]
    fn validate_external_url_allows_web_and_mailto_and_blocks_dangerous_schemes() {
        assert_eq!(
            validate_external_url(" https://github.com/LORdDuk/reed ").unwrap(),
            "https://github.com/LORdDuk/reed"
        );
        assert_eq!(
            validate_external_url("http://example.com").unwrap(),
            "http://example.com"
        );
        assert_eq!(
            validate_external_url("mailto:reader@example.com").unwrap(),
            "mailto:reader@example.com"
        );

        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("file:///C:/Windows/win.ini").is_err());
        assert!(validate_external_url("ms-msdt:/id").is_err());
        assert!(validate_external_url("https://").is_err());
        assert!(validate_external_url("https://example.com/a b").is_err());
        assert!(validate_external_url("https://\"").is_err());
        assert!(validate_external_url(r"https://\foo").is_err());
        assert!(validate_external_url("http://@").is_err());
        assert!(validate_external_url("mailto:a\" --arg").is_err());
        assert!(validate_external_url("http://mdasset.localhost/pic.png").is_err());
    }

    #[test]
    fn bootstrap_prioritizes_pending_launch_target_over_last_target() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("launch-state.json");
        let last_dir = temp.path().join("last-dir");
        let cli_doc = temp.path().join("cli-note.md");
        fs::create_dir_all(&last_dir).unwrap();
        fs::write(last_dir.join("old.md"), "# Old").unwrap();
        fs::write(&cli_doc, "# CLI Launch").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&last_dir, None, &state).unwrap();

        state.set_pending_launch_target(cli_doc.clone());
        let boot = bootstrap_session_with_samples(None, &state).unwrap();
        assert_eq!(boot.active_document.as_ref().unwrap().title, "CLI Launch");
        assert!(state.take_pending_launch_target().is_none());
    }

    #[test]
    fn set_raw_html_policy_persists_and_affects_markdown_rendering() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("html-policy-state.json");
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let note = docs.join("note.md");
        fs::write(
            &note,
            "# Title\n\n<details><summary>Open</summary><p>Safe</p></details>\n<script>alert(1)</script>\n",
        )
        .unwrap();

        let state = AppState::new(state_file.clone());
        let first = open_workspace_internal(&note, None, &state).unwrap();
        assert!(!first.document.unwrap().html.contains("<details>"));

        let saved = set_raw_html_policy_impl(RawHtmlPolicy::Sanitized, &state).unwrap();
        assert_eq!(saved, RawHtmlPolicy::Sanitized);

        let updated = read_markdown_file_impl(&note.to_string_lossy(), &state).unwrap();
        assert!(updated.document.html.contains("<details><summary>Open</summary>"));
        assert!(!updated.document.html.contains("<script"));

        let reloaded = AppState::new(state_file);
        assert_eq!(reloaded.get_raw_html_policy(), RawHtmlPolicy::Sanitized);
    }

    #[test]
    fn open_workspace_clears_stale_pending_launch_target_before_reload() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("reload-launch-state.json");
        let file_a = temp.path().join("file-a.md");
        let file_b = temp.path().join("file-b.md");
        fs::write(&file_a, "# File A").unwrap();
        fs::write(&file_b, "# File B").unwrap();

        let state = AppState::new(state_file);
        state.set_pending_launch_target(file_a.clone());
        open_workspace_internal(&file_a, None, &state).unwrap();
        open_workspace_internal(&file_b, None, &state).unwrap();

        let reboot = bootstrap_session_with_samples(None, &state).unwrap();
        assert_eq!(reboot.active_document.as_ref().unwrap().title, "File B");
    }

    #[test]
    fn open_authorized_target_requires_valid_single_use_token() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("auth-open-state.json");
        let doc_path = temp.path().join("doc.md");
        fs::write(&doc_path, "# Authorized Doc").unwrap();

        let state = AppState::new(state_file);
        let token = state.authorize_target(doc_path);

        let stamp1 = state.register_request(None, None);
        let opened = open_authorized_target_with_stamp(token, stamp1, &state)
            .expect("single-use authorized token opens target");
        assert_eq!(opened.document.unwrap().title, "Authorized Doc");

        // Replaying the same token or passing an unknown token must be rejected.
        let stamp2 = state.register_request(None, None);
        assert!(open_authorized_target_with_stamp(token, stamp2, &state).is_err());
        let stamp3 = state.register_request(None, None);
        assert!(open_authorized_target_with_stamp(token + 42, stamp3, &state).is_err());
    }

    #[test]
    fn opening_unrelated_workspace_does_not_clobber_pending_launch_target() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("pending-match-state.json");
        let file_a = temp.path().join("a.md");
        let file_b = temp.path().join("b.md");
        fs::write(&file_a, "# A").unwrap();
        fs::write(&file_b, "# B").unwrap();

        let state = AppState::new(state_file);
        let token = state.set_pending_launch_target_and_authorize(file_b.clone());

        // Opening unrelated file A must preserve pending launch target file B.
        open_workspace_internal(&file_a, None, &state).unwrap();
        let still_pending = state
            .take_pending_launch_target()
            .expect("unrelated open must keep pending launch target");
        assert_eq!(still_pending.authorized_token, Some(token));
        assert!(reader_core::paths_equal(
            &canonical_display_path(&still_pending.path),
            &canonical_display_path(&file_b)
        ));
    }

    #[test]
    fn bootstrap_surfaces_error_and_falls_back_when_launch_target_fails() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("bootstrap-fallback-state.json");
        let samples_dir = temp.path().join("samples");
        fs::create_dir_all(&samples_dir).unwrap();
        fs::write(samples_dir.join("welcome.md"), "# Welcome").unwrap();

        let missing_launch = temp.path().join("nonexistent-launch.md");
        let state = AppState::new(state_file);
        state.set_pending_launch_target(missing_launch);

        let boot = bootstrap_session_with_samples(Some(samples_dir), &state).unwrap();
        assert!(boot.bootstrap_error.is_some());
        assert_eq!(
            boot.active_document.as_ref().unwrap().title,
            "Welcome",
            "should fall back to sample workspace instead of blank state"
        );
    }

    #[test]
    fn save_reading_position_ignores_out_of_order_older_sequence() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("pos-seq-state.json");
        let doc = temp.path().join("note.md");
        fs::write(&doc, "# Note").unwrap();
        let doc_str = normalize_display_path(&doc);

        let state = AppState::new(state_file.clone());
        let seq1 = state.next_position_save_seq();
        let seq2 = state.next_position_save_seq();

        save_reading_position_with_seq(
            &doc_str,
            ReadingPosition {
                scroll_top: 900.0,
                scroll_ratio: 0.9,
                active_heading_id: Some("newer".to_string()),
                section_index: None,
                page_offset_ratio: None,
                updated_at: 200,
            },
            true,
            seq2,
            &state,
        )
        .unwrap();

        // Delayed older seq1 must be ignored so it cannot overwrite seq2.
        save_reading_position_with_seq(
            &doc_str,
            ReadingPosition {
                scroll_top: 100.0,
                scroll_ratio: 0.1,
                active_heading_id: Some("older".to_string()),
                section_index: None,
                page_offset_ratio: None,
                updated_at: 100,
            },
            false,
            seq1,
            &state,
        )
        .unwrap();

        let reloaded = AppState::new(state_file);
        let session = reloaded.session.lock().unwrap();
        let saved = session.store.get_position(&doc_str).unwrap();
        assert_eq!(saved.active_heading_id.as_deref(), Some("newer"));
        assert!((saved.scroll_top - 900.0).abs() < f64::EPSILON);
    }

    #[test]
    fn failed_authorized_open_clears_matching_pending_launch_target() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("failed-launch-clear.json");
        let missing = temp.path().join("missing-launch.md");

        let state = AppState::new(state_file);
        let token = state.set_pending_launch_target_and_authorize(missing);
        let stamp = state.register_request(None, None);
        assert!(open_authorized_target_with_stamp(token, stamp, &state).is_err());
        assert!(
            state.take_pending_launch_target().is_none(),
            "failed authorized open must clear matching pending launch target"
        );
    }

    #[test]
    fn open_recent_file_does_not_commit_unrelated_folder_when_truncated() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("recent-truncated.json");
        let docs = temp.path().join("docs");
        let deep = docs.join((0..=13).map(|i| format!("d{i}")).collect::<PathBuf>());
        fs::create_dir_all(&deep).unwrap();

        let top = docs.join("00-top.md");
        let deep_note = deep.join("deep.md");
        fs::write(&top, "# Top").unwrap();
        fs::write(&deep_note, "# Deep Note").unwrap();

        let state = AppState::new(state_file);
        {
            let mut session = state.session.lock().unwrap();
            let deep_str = normalize_display_path(&canonical_display_path(&deep_note));
            let docs_str = normalize_display_path(&canonical_display_path(&docs));
            session
                .store
                .update_and_save(|persisted| {
                    persisted.record_open_file(
                        deep_str,
                        "Deep Note".to_string(),
                        "deep.md".to_string(),
                        Some(&WorkspaceTarget {
                            kind: WorkspaceKind::Folder,
                            path: docs_str,
                        }),
                    );
                })
                .unwrap();
        }

        let res = open_recent_file_impl(&deep_note.to_string_lossy(), &state).unwrap();
        assert_eq!(res.workspace.kind, WorkspaceKind::SingleFile);
        assert_eq!(res.document.as_ref().unwrap().title, "Deep Note");

        // Ensure `00-top.md` was never polluted into recent files.
        let session = state.session.lock().unwrap();
        assert!(session
            .store
            .state()
            .recent_files
            .iter()
            .all(|entry| entry.file_name != "00-top.md"));
    }

    #[test]
    fn bootstrap_exposes_version_install_kind_and_auto_check_updates() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("updater-bootstrap.json");
        let state = AppState::new(state_file);

        let boot = bootstrap_session_with_samples(None, &state).unwrap();
        assert_eq!(boot.app_version, env!("CARGO_PKG_VERSION"));
        assert!(boot.auto_check_updates);
        assert_eq!(boot.install_kind, crate::updater::InstallKind::Dev);

        assert!(!set_auto_check_updates_impl(false, &state).unwrap());
        let reboot = bootstrap_session_with_samples(None, &state).unwrap();
        assert!(!reboot.auto_check_updates);
    }

    #[test]
    fn refresh_active_document_and_workspace_respect_scope_without_reordering_recent() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("refresh-test.json");
        let docs = temp.path().join("docs");
        let outside = temp.path().join("outside.md");
        fs::create_dir_all(&docs).unwrap();
        let a = docs.join("a.md");
        let b = docs.join("b.md");
        fs::write(&a, "# A v1").unwrap();
        fs::write(&b, "# B").unwrap();
        fs::write(&outside, "# Secret").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&docs, Some(&a.to_string_lossy()), &state).unwrap();
        read_markdown_file_impl(&b.to_string_lossy(), &state).unwrap();

        // Recent order is now [b, a]. Refreshing `a` must not bump `a` ahead of `b`.
        fs::write(&a, "# A v2\nUpdated externally").unwrap();
        let stamp = state.register_request(None, None);
        let refreshed =
            refresh_active_document_with_stamp(&a.to_string_lossy(), None, stamp, &state).unwrap();
        assert_eq!(refreshed.title, "A v2");
        assert!(refreshed.html.contains("Updated externally"));

        {
            let session = state.session.lock().unwrap();
            assert_eq!(session.store.state().recent_files[0].file_name, "b.md");
        }

        // Out-of-scope refresh must be rejected.
        let outside_stamp = state.register_request(None, None);
        assert!(
            refresh_active_document_with_stamp(&outside.to_string_lossy(), None, outside_stamp, &state)
                .is_err()
        );

        // Creating a new markdown file in docs should appear after refresh_active_workspace.
        let c = docs.join("c.md");
        fs::write(&c, "# C").unwrap();
        let ws_stamp = state.register_request(None, None);
        let refreshed_res = refresh_active_workspace_with_stamp(ws_stamp, &state).unwrap();
        let ws = refreshed_res.workspace.expect("active workspace present");
        assert_eq!(ws.file_count, 3);
        assert!(contains_file(&ws, &normalize_display_path(&canonical_display_path(&c))));
    }

    #[test]
    fn multi_root_shelf_persists_coexists_reuses_folder_and_closes_roots() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("shelf-state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();
        let a1 = folder_a.join("a1.md");
        let a2 = folder_a.join("a2.md");
        let b1 = folder_b.join("b1.md");
        let single = temp.path().join("loose.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&a2, "# A2").unwrap();
        fs::write(&b1, "# B1").unwrap();
        fs::write(&single, "# Loose").unwrap();

        let state = AppState::new(state_file.clone());
        open_workspace_internal(&folder_a, None, &state).unwrap();
        let res_b = open_workspace_internal(&folder_b, None, &state).unwrap();
        assert_eq!(res_b.workspaces.len(), 2);

        let res_s = open_workspace_internal(&single, None, &state).unwrap();
        assert_eq!(res_s.workspaces.len(), 3);

        // Opening a2.md inside already-opened folder_a reuses folder_a without adding a duplicate root.
        let res_a2 = open_workspace_internal(&a2, None, &state).unwrap();
        assert_eq!(res_a2.workspaces.len(), 3);
        assert_eq!(res_a2.workspace.display_name, "folder-a");
        assert_eq!(res_a2.document.as_ref().unwrap().title, "A2");

        // Reloading AppState restores all 3 roots and active document.
        let reloaded = AppState::new(state_file);
        let boot = bootstrap_session_with_samples(None, &reloaded).unwrap();
        assert_eq!(boot.workspaces.len(), 3);
        assert_eq!(boot.active_document.as_ref().unwrap().title, "A2");

        // Closing non-active root (`single`) leaves active doc untouched and keeps file on disk.
        let close_non_active = reloaded.register_request(None, None);
        let closed = close_workspace_root_with_stamp(
            &single.to_string_lossy(),
            boot.active_document.as_ref().and_then(|d| d.path.as_deref()),
            close_non_active,
            &reloaded,
        )
        .unwrap();
        assert!(!closed.active_changed);
        assert_eq!(closed.workspaces.len(), 2);
        assert!(single.exists());

        // Closing active root (`folder-a`) falls back cleanly to `folder-b`.
        let close_active = reloaded.register_request(None, None);
        let closed2 = close_workspace_root_with_stamp(
            &folder_a.to_string_lossy(),
            boot.active_document.as_ref().and_then(|d| d.path.as_deref()),
            close_active,
            &reloaded,
        )
        .unwrap();
        assert!(closed2.active_changed);
        assert_eq!(closed2.workspaces.len(), 1);
        assert_eq!(closed2.workspace.as_ref().unwrap().display_name, "folder-b");
        assert_eq!(closed2.document.as_ref().unwrap().title, "B1");
    }

    #[test]
    fn rename_remove_recent_and_trash_enforce_scope_and_update_state() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("ops-state.json");
        let docs = temp.path().join("docs");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let a = docs.join("alpha.md");
        let b = docs.join("beta.md");
        let secret = outside.join("secret.md");
        fs::write(&a, "# Alpha").unwrap();
        fs::write(&b, "# Beta").unwrap();
        fs::write(&secret, "# Secret").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&docs, Some(&a.to_string_lossy()), &state).unwrap();

        // Reject invalid filenames & out-of-scope renames.
        let s1 = state.register_request(None, None);
        assert!(rename_scoped_file_with_stamp(&a.to_string_lossy(), "../evil.md", None, s1, &state).is_err());
        let s2 = state.register_request(None, None);
        assert!(rename_scoped_file_with_stamp(&a.to_string_lossy(), "alpha.exe", None, s2, &state).is_err());
        let s3 = state.register_request(None, None);
        assert!(rename_scoped_file_with_stamp(&a.to_string_lossy(), "CON.md", None, s3, &state).is_err());
        let s4 = state.register_request(None, None);
        assert!(rename_scoped_file_with_stamp(&a.to_string_lossy(), "beta.md", None, s4, &state).is_err());
        let s5 = state.register_request(None, None);
        assert!(rename_scoped_file_with_stamp(&secret.to_string_lossy(), "stolen.md", None, s5, &state).is_err());

        // Rename active alpha.md -> gamma.md
        let a_canon = normalize_display_path(&canonical_display_path(&a));
        let s6 = state.register_request(None, None);
        let renamed = rename_scoped_file_with_stamp(
            &a_canon,
            "gamma.md",
            Some(&a_canon),
            s6,
            &state,
        )
        .unwrap();
        assert!(renamed.active_changed);
        let gamma = docs.join("gamma.md");
        assert!(gamma.exists());
        assert!(!a.exists());
        assert_eq!(renamed.document.as_ref().unwrap().file_name.as_deref(), Some("gamma.md"));
        assert_eq!(renamed.recent_files[0].file_name, "gamma.md");

        // Trash rejects out-of-scope file and folder path.
        let s7 = state.register_request(None, None);
        assert!(
            trash_scoped_file_with_deleter(&secret.to_string_lossy(), None, s7, &state, |_| Ok(()))
                .is_err()
        );
        let s8 = state.register_request(None, None);
        assert!(
            trash_scoped_file_with_deleter(&docs.to_string_lossy(), None, s8, &state, |_| Ok(()))
                .is_err()
        );

        // Trash active gamma.md (using temp fs::remove_file deleter in unit test) falls back to beta.md.
        let gamma_canon = normalize_display_path(&canonical_display_path(&gamma));
        let s9 = state.register_request(None, None);
        let trashed = trash_scoped_file_with_deleter(
            &gamma_canon,
            Some(&gamma_canon),
            s9,
            &state,
            |p| fs::remove_file(p).map_err(|e| e.to_string()),
        )
        .unwrap();
        assert!(trashed.active_changed);
        assert!(!gamma.exists());
        assert_eq!(trashed.document.as_ref().unwrap().file_name.as_deref(), Some("beta.md"));
        assert!(trashed.recent_files.iter().all(|r| r.file_name != "gamma.md"));

        // Removing beta from recent list does not delete beta.md from disk.
        let b_canon = normalize_display_path(&canonical_display_path(&b));
        read_markdown_file_impl(&b_canon, &state).unwrap();
        let after_remove = remove_recent_file_impl(&b_canon, &state).unwrap();
        assert!(after_remove.iter().all(|r| r.file_name != "beta.md"));
        assert!(b.exists());
    }

    #[test]
    fn blocks_renaming_or_trashing_non_documents_and_ignored_dirs_and_hardens_reserved_names() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("sec-ops.json");
        let docs = temp.path().join("docs");
        let git_dir = docs.join(".git");
        fs::create_dir_all(&git_dir).unwrap();
        let env_file = docs.join(".env");
        let git_note = git_dir.join("notes.md");
        let ok_note = docs.join("ok.md");
        fs::write(&env_file, "SECRET=123").unwrap();
        fs::write(&git_note, "# Internal").unwrap();
        fs::write(&ok_note, "# OK").unwrap();

        let state = AppState::new(state_file.clone());
        open_workspace_internal(&docs, None, &state).unwrap();

        // P0: cannot rename .env -> leak.txt or read it back!
        let s1 = state.register_request(None, None);
        assert!(rename_scoped_file_with_stamp(
            &env_file.to_string_lossy(),
            "leak.txt",
            Some(&env_file.to_string_lossy()),
            s1,
            &state
        )
        .is_err());
        assert!(env_file.exists());

        // P0: cannot trash .env or .git/notes.md!
        let s2 = state.register_request(None, None);
        assert!(trash_scoped_file_with_deleter(
            &env_file.to_string_lossy(),
            None,
            s2,
            &state,
            |_| panic!("must not delete .env")
        )
        .is_err());
        let s3 = state.register_request(None, None);
        assert!(trash_scoped_file_with_deleter(
            &git_note.to_string_lossy(),
            None,
            s3,
            &state,
            |_| panic!("must not delete .git/notes.md")
        )
        .is_err());

        // Windows reserved names with trailing space or 0 index rejected.
        assert!(validate_new_file_name("CON .md").is_err());
        assert!(validate_new_file_name("COM0.md").is_err());
        assert!(validate_new_file_name("LPT0.txt").is_err());

        // Multi-file open with [bad.exe, ok.md] commits ok.md cleanly without error divergence.
        let bad_exe = temp.path().join("bad.exe");
        fs::write(&bad_exe, b"MZ").unwrap();
        let tok = state.authorize_targets(vec![bad_exe, ok_note.clone()]);
        let s4 = state.register_request(None, None);
        let batch_res = open_authorized_target_with_stamp(tok, s4, &state).unwrap();
        assert_eq!(batch_res.document.as_ref().unwrap().title, "OK");

        // Close rollback: read-only state file must leave in-memory `session.workspaces` intact.
        let mut perms = fs::metadata(&state_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&state_file, perms).unwrap();
        let s5 = state.register_request(None, None);
        assert!(close_workspace_root_with_stamp(&docs.to_string_lossy(), None, s5, &state).is_err());
        let mut restore = fs::metadata(&state_file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        restore.set_readonly(false);
        fs::set_permissions(&state_file, restore).unwrap();
        assert!(!state.get_workspaces().is_empty());
    }

    #[test]
    fn renaming_single_file_markdown_away_never_leaks_mdasset_format_to_pdf() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("mdasset-leak.json");
        let pdf_dir = temp.path().join("pdf-dir");
        let md_dir = temp.path().join("md-dir");
        fs::create_dir_all(&pdf_dir).unwrap();
        fs::create_dir_all(&md_dir).unwrap();
        let pdf = pdf_dir.join("statement.pdf");
        let md = md_dir.join("note.md");
        fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").unwrap();
        fs::write(&md, "# Note").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&pdf, None, &state).unwrap();
        open_workspace_internal(&md, None, &state).unwrap();
        assert!(state.get_active_mdasset_scope().is_some());

        // Rename note.md without passing active_path: `session.active` must stay on note2.md
        // and never leak `Some(Markdown)` onto statement.pdf.
        let s = state.register_request(None, None);
        rename_scoped_file_with_stamp(&md.to_string_lossy(), "note2.md", None, s, &state).unwrap();
        let active = state.get_active_workspace().unwrap();
        assert!(active.snapshot.root_path.ends_with("note2.md"));
        assert_eq!(
            state.get_active_document_path().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
            Some("note2.md".to_string())
        );

        // Removing note2.md falls back to statement.pdf with mdasset scope disabled.
        let note2 = md_dir.join("note2.md");
        let s2 = state.register_request(None, None);
        trash_scoped_file_with_deleter(
            &note2.to_string_lossy(),
            Some(&note2.to_string_lossy()),
            s2,
            &state,
            |p| fs::remove_file(p).map_err(|e| e.to_string()),
        )
        .unwrap();
        assert!(state.get_active_mdasset_scope().is_none());
    }

    #[test]
    fn search_workspace_enforces_scope_filters_and_counts_pdfs() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let dir_a = temp.path().join("folder-a");
        let dir_b = temp.path().join("folder-b");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();
        fs::create_dir_all(&outside).unwrap();

        fs::write(dir_a.join("guide.md"), "# Guide\nKeyword horizon appears here.\n").unwrap();
        fs::write(dir_a.join("notes.txt"), "Another horizon line.\n").unwrap();
        fs::write(dir_a.join("scan.pdf"), b"%PDF-1.4\n%%EOF\n").unwrap();
        fs::write(dir_b.join("memo.md"), "Folder B horizon match.\n").unwrap();
        fs::write(outside.join("secret.md"), "horizon must never leak.\n").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&dir_a, None, &state).unwrap();
        open_workspace_internal(&dir_b, None, &state).unwrap();

        let seq = state.next_search_seq();
        let all = search_workspace_impl(
            SearchOptions {
                query: "horizon".into(),
                ..Default::default()
            },
            seq,
            &state,
        )
        .unwrap();
        assert_eq!(all.total_hits, 3);
        assert_eq!(all.skipped_pdf_files, 1);
        assert!(all.groups.iter().all(|g| !g.path.contains("outside")));

        let only_a_md = search_workspace_impl(
            SearchOptions {
                query: "horizon".into(),
                format_filter: Some(DocumentFormat::Markdown),
                root_filter: Some(normalize_display_path(&dir_a)),
                ..Default::default()
            },
            seq,
            &state,
        )
        .unwrap();
        assert_eq!(only_a_md.total_hits, 1);
        assert_eq!(only_a_md.groups[0].file_name, "guide.md");
    }

    #[test]
    fn annotation_commands_enforce_scope_crud_export_and_migrate_on_rename() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let docs = temp.path().join("docs");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let note = docs.join("book.md");
        let outside_note = outside.join("secret.md");
        fs::write(&note, "# Book\n\nNotable passage here.\n").unwrap();
        fs::write(&outside_note, "# Secret\nHidden.\n").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&docs, None, &state).unwrap();

        // Out-of-scope and UNC paths rejected.
        assert!(list_annotations_impl(&outside_note.to_string_lossy(), &state).is_err());
        assert!(list_annotations_impl(r"\\server\share\book.md", &state).is_err());

        let anchor = AnnotationAnchor {
            exact: "Notable passage".to_string(),
            prefix: String::new(),
            suffix: " here.".to_string(),
            source_line: 3,
            section_index: None,
            heading_id: Some("book".to_string()),
            heading_title: Some("Book".to_string()),
        };
        let created = create_annotation_impl(
            &note.to_string_lossy(),
            anchor,
            HighlightColor::Yellow,
            "My thought".to_string(),
            &state,
        )
        .unwrap();
        assert_eq!(list_annotations_impl(&note.to_string_lossy(), &state).unwrap().len(), 1);

        let updated = update_annotation_impl(
            &note.to_string_lossy(),
            &created.id,
            Some(HighlightColor::Blue),
            Some("Updated note".to_string()),
            &state,
        )
        .unwrap();
        assert_eq!(updated.color, HighlightColor::Blue);
        assert_eq!(updated.note, "Updated note");

        let exported =
            export_annotations_markdown_impl(&note.to_string_lossy(), Some("My Book"), &state)
                .unwrap();
        assert!(exported.contains("# 《My Book》批注笔记"));
        assert!(exported.contains("> Notable passage"));
        assert!(exported.contains("靛蓝"));
        assert!(exported.contains("Updated note"));

        // Renaming document migrates sidecar annotations seamlessly.
        let s = state.register_request(None, None);
        rename_scoped_file_with_stamp(
            &note.to_string_lossy(),
            "book-renamed.md",
            Some(&note.to_string_lossy()),
            s,
            &state,
        )
        .unwrap();
        let renamed = docs.join("book-renamed.md");
        let after_rename = list_annotations_impl(&renamed.to_string_lossy(), &state).unwrap();
        assert_eq!(after_rename.len(), 1);
        assert_eq!(after_rename[0].note, "Updated note");

        assert!(delete_annotation_impl(&renamed.to_string_lossy(), &created.id, &state).unwrap());
        assert!(list_annotations_impl(&renamed.to_string_lossy(), &state).unwrap().is_empty());

        // Empty export rejected consistently.
        assert!(
            export_annotations_markdown_impl(&renamed.to_string_lossy(), None, &state).is_err()
        );
        // Reserved dotted stem sanitized.
        assert_eq!(sanitize_export_file_stem("CON.notes"), "annotations");

        // PDF annotation commands rejected.
        let pdf = docs.join("paper.pdf");
        fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").unwrap();
        assert!(list_annotations_impl(&pdf.to_string_lossy(), &state).is_err());

        // Trashing a document cleans up its sidecar annotations so recreating the path won't resurrect them.
        let disposable = docs.join("disposable.md");
        fs::write(&disposable, "# Bye\n\nTemporary quote.\n").unwrap();
        create_annotation_impl(
            &disposable.to_string_lossy(),
            AnnotationAnchor {
                exact: "Temporary quote.".to_string(),
                prefix: String::new(),
                suffix: String::new(),
                source_line: 3,
                section_index: None,
                heading_id: None,
                heading_title: None,
            },
            HighlightColor::Yellow,
            "should be deleted".to_string(),
            &state,
        )
        .unwrap();
        let ts = state.register_request(None, None);
        trash_scoped_file_with_deleter(
            &disposable.to_string_lossy(),
            None,
            ts,
            &state,
            |p| fs::remove_file(p).map_err(|e| e.to_string()),
        )
        .unwrap();
        fs::write(&disposable, "# Reborn\n").unwrap();
        assert!(list_annotations_impl(&disposable.to_string_lossy(), &state)
            .unwrap()
            .is_empty());

        // Nested explicitly opened folder inside an ignored dir allows annotations.
        let nested_docs = docs.join(".docs");
        fs::create_dir_all(&nested_docs).unwrap();
        let nested_note = nested_docs.join("hidden-ok.md");
        fs::write(&nested_note, "# Nested\n").unwrap();
        open_workspace_internal(&nested_docs, None, &state).unwrap();
        assert!(list_annotations_impl(&nested_note.to_string_lossy(), &state).is_ok());
    }

    #[test]
    fn reader_preferences_and_pdf_export_authorization_guards() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let note = docs.join("chapter.md");
        let pdf = docs.join("paper.pdf");
        fs::write(&note, "# Hello\n\nBody.\n").unwrap();
        fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").unwrap();

        let state = AppState::new(temp.path().join("state.json"));
        let saved = set_reader_preferences_impl(
            ReaderPreferences {
                font_size: 19,
                line_height: 1.9,
                content_width: 900,
                paragraph_spacing: 3.5,
                font_family: reader_core::FontFamilyPreset::Serif,
                custom_font_family: "  LXGW; \"WenKai\"  ".to_string(),
                reading_layout: reader_core::ReadingLayout::Dual,
            },
            &state,
        )
        .unwrap();
        assert!((saved.paragraph_spacing - 2.0).abs() < f64::EPSILON);
        assert_eq!(saved.font_family, reader_core::FontFamilyPreset::Serif);
        assert_eq!(saved.custom_font_family, "LXGW WenKai");
        assert_eq!(saved.reading_layout, reader_core::ReadingLayout::Dual);

        // No active document rejected.
        assert!(ensure_active_exportable_document(&state).is_err());

        // Markdown active document allowed.
        open_workspace_internal(&note, None, &state).unwrap();
        assert!(ensure_active_exportable_document(&state).is_ok());

        // PDF active document rejected.
        open_workspace_internal(&pdf, None, &state).unwrap();
        assert!(ensure_active_exportable_document(&state).is_err());

        // Authorized PDF export token is single-use and bound to source doc + session epoch.
        let out_pdf = docs.join("out.pdf");
        let epoch = state.current_session_epoch();
        let token = state.authorize_pdf_export(out_pdf.clone(), note.clone(), epoch);
        assert!(state.take_authorized_pdf_export(token + 999).is_none());
        let consumed = state.take_authorized_pdf_export(token).expect("valid token");
        assert_eq!(consumed.dest_path, out_pdf);
        assert_eq!(consumed.source_doc_path, note);
        assert_eq!(consumed.session_epoch, epoch);
        assert!(state.take_authorized_pdf_export(token).is_none());

        // Session reload clears any pending PDF export token.
        let stale_token = state.authorize_pdf_export(out_pdf.clone(), note.clone(), epoch);
        let _ = state.begin_new_session();
        assert!(state.take_authorized_pdf_export(stale_token).is_none());

        // Concurrency guard allows only one active export at a time.
        let guard = state.try_begin_pdf_export().expect("first guard");
        assert!(state.is_pdf_export_in_progress());
        assert!(state.try_begin_pdf_export().is_none());
        drop(guard);
        assert!(!state.is_pdf_export_in_progress());
        assert!(state.try_begin_pdf_export().is_some());

        // Filename sanitization handles empty, reserved, double-.pdf, and illegal chars.
        assert_eq!(sanitize_pdf_export_file_name(Some("CON.draft"), None), "document.pdf");
        assert_eq!(sanitize_pdf_export_file_name(Some("a/b:c*"), None), "a_b_c_.pdf");
        assert_eq!(sanitize_pdf_export_file_name(Some("report.pdf"), None), "report.pdf");
        assert_eq!(
            sanitize_pdf_export_file_name(None, Some(Path::new("D:/books/essay.md"))),
            "essay.pdf"
        );
        assert_eq!(sanitize_pdf_export_file_name(Some("   "), None), "document.pdf");
        assert_eq!(sanitize_pdf_export_file_name(Some("欢迎使用"), None), "欢迎使用.pdf");
        assert_eq!(sanitize_pdf_export_file_name(Some("笔记.PDF"), None), "笔记.pdf");
        assert_eq!(sanitize_pdf_export_file_name(Some("CONIN$"), None), "document.pdf");
    }

    #[test]
    fn v0101_security_and_state_consistency_regressions() {
        let temp = TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("state.json"));

        // Trailing-dot internal hosts rejected by external URL validator.
        assert!(validate_external_url("http://mdasset.localhost./pic.png").is_err());
        assert!(validate_external_url("https://bookasset.localhost./a/b.png").is_err());

        // Renaming active SingleFile .md -> .pdf with stale active_path: None MUST check authoritative
        // backend active_document_path: invalid PDF bytes roll back cleanly, valid rename to .txt revokes mdasset scope.
        let dir = temp.path().join("single");
        fs::create_dir_all(&dir).unwrap();
        let md_file = dir.join("note.md");
        fs::write(&md_file, "# Hello").unwrap();
        open_workspace_internal(&md_file, None, &state).unwrap();
        assert!(state.get_active_mdasset_scope().is_some());

        let s_bad_pdf = state.register_request(None, None);
        assert!(rename_scoped_file_with_stamp(
            &md_file.to_string_lossy(),
            "note.pdf",
            None,
            s_bad_pdf,
            &state
        )
        .is_err());
        assert!(md_file.exists());
        assert!(state.get_active_mdasset_scope().is_some());

        let s_ren = state.register_request(None, None);
        let ren_res = rename_scoped_file_with_stamp(
            &md_file.to_string_lossy(),
            "note.txt",
            None,
            s_ren,
            &state,
        )
        .unwrap();
        assert!(ren_res.renamed_path.is_some());
        assert!(state.get_active_mdasset_scope().is_none());

        // Outer folder does NOT hijack explicitly opened file inside an ignored dir.
        let repo = temp.path().join("repo");
        let hidden = repo.join(".docs");
        fs::create_dir_all(&hidden).unwrap();
        let root_md = repo.join("README.md");
        let hidden_md = hidden.join("guide.md");
        fs::write(&root_md, "# Root").unwrap();
        fs::write(&hidden_md, "# Hidden").unwrap();
        open_workspace_internal(&repo, None, &state).unwrap();
        let opened_hidden = open_workspace_internal(&hidden_md, None, &state).unwrap();
        assert_eq!(opened_hidden.workspace.kind, WorkspaceKind::SingleFile);

        // Explicitly opened nested hidden folder allows file mutation despite outer repo being present.
        open_workspace_internal(&hidden, None, &state).unwrap();
        assert!(validate_mutable_document_target(&hidden_md, &state, false).is_ok());

        // refresh_active_workspace rejects stale stamp after scan.
        let stale_stamp = RequestStamp {
            session_epoch: state.current_session_epoch(),
            seq: 0,
        };
        assert!(refresh_active_workspace_with_stamp(stale_stamp, &state).is_err());

        // read_document_section advances last_position_save_seq so older queued saves cannot revert section.
        let txt_file = repo.join("novel.txt");
        let filler = "这是用于填充分节阈值的正文段落文字。\n".repeat(4500);
        let content = format!("第一章 开始\n{filler}\n第二章 转折\n{filler}\n第三章 尾声\n最终结局段落。\n");
        fs::write(&txt_file, content).unwrap();
        open_workspace_internal(&txt_file, None, &state).unwrap();
        let old_seq = state.next_position_save_seq();
        let sec_stamp = state.register_request(None, None);
        let _ = read_document_section_with_stamp(&txt_file.to_string_lossy(), 1, sec_stamp, &state)
            .unwrap();
        save_reading_position_with_seq(
            &txt_file.to_string_lossy(),
            ReadingPosition {
                scroll_top: 10.0,
                scroll_ratio: 0.1,
                active_heading_id: None,
                section_index: Some(0),
                page_offset_ratio: None,
                updated_at: 1,
            },
            true,
            old_seq,
            &state,
        )
        .unwrap();
        let saved_sec = saved_section_for_path(&state, &txt_file);
        assert_eq!(saved_sec, Some(1));

        // Stale-stamp trash on active SingleFile clears session.active and active_scope (no dangling scope).
        let del_file = temp.path().join("ephemeral.md");
        fs::write(&del_file, "# Temp").unwrap();
        open_workspace_internal(&del_file, None, &state).unwrap();
        assert!(state.get_active_scope().is_some());
        let stale_trash_stamp = state.register_request(None, None);
        // Simulate concurrent newer request advancing latest_request_seq before trash acquires session lock.
        let _newer_stamp = state.register_request(None, None);
        // Remove manually via deleter inside stale-stamp trash call.
        let res = trash_scoped_file_with_deleter_confirmed(
            &del_file.to_string_lossy(),
            None,
            None,
            stale_trash_stamp,
            &state,
            |_| Ok(()),
        );
        // Rejected cleanly at entry while stale.
        assert!(res.is_err());

        // Now verify mid-flight staleness: advance latest_request_seq INSIDE the deleter (after entry check, before lock).
        let fresh_trash_stamp = state.register_request(None, None);
        let _ = trash_scoped_file_with_deleter_confirmed(
            &del_file.to_string_lossy(),
            None,
            None,
            fresh_trash_stamp,
            &state,
            |p| {
                let _ = state.register_request(None, None);
                fs::remove_file(p).map_err(|e| e.to_string())
            },
        )
        .unwrap();
        assert!(state.get_active_workspace().is_none());
        assert!(state.get_active_scope().is_none());
    }
}
