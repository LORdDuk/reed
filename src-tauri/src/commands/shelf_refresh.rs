//! Validate shelf targets and refresh documents and workspaces against request stamps.
use super::*;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshWorkspacesResponse {
    pub workspace: Option<WorkspaceSnapshot>,
    pub workspaces: Vec<WorkspaceSnapshot>,
    pub unavailable_targets: Vec<WorkspaceTarget>,
    pub reading_progress: HashMap<String, f64>,
}

// Keep catalog order and bound concurrent filesystem calls. Small refreshes
// (including watcher events) stay on the calling blocking worker.
pub(super) fn map_shelf<T: Send>(
    targets: &[WorkspaceTarget],
    f: impl Fn(&WorkspaceTarget) -> T + Sync,
) -> Vec<T> {
    if targets.len() < 32 {
        return targets.iter().map(f).collect();
    }
    std::thread::scope(|scope| {
        let f = &f;
        let workers = targets
            .chunks(targets.len().div_ceil(4))
            .map(|chunk| {
                let work = move || chunk.iter().map(f).collect::<Vec<_>>();
                (std::thread::Builder::new().spawn_scoped(scope, work), work)
            })
            .collect::<Vec<_>>();
        workers
            .into_iter()
            .flat_map(|(worker, fallback)| match worker {
                Ok(handle) => handle
                    .join()
                    .unwrap_or_else(|err| std::panic::resume_unwind(err)),
                Err(_) => fallback(),
            })
            .collect()
    })
}

#[derive(PartialEq, Eq)]
pub(super) enum ShelfTargetStatus {
    Ready,
    Unavailable,
    Invalid,
}

/// Offline paths stay in the catalog, but never confer workspace permissions.
/// Revalidate the original path on each reconnect, including all ancestors.
pub(super) fn shelf_target_status(target: &WorkspaceTarget) -> ShelfTargetStatus {
    use ShelfTargetStatus::*;
    let path = Path::new(&target.path);
    if !path.is_absolute()
        || is_unc_path(path)
        || (target.kind == WorkspaceKind::SingleFile && !is_supported_document_file(path))
    {
        return Invalid;
    }
    let mut prefix = PathBuf::new();
    for part in path.components() {
        prefix.push(part);
        match part {
            std::path::Component::ParentDir => return Invalid,
            std::path::Component::Normal(_) => {}
            _ => continue,
        }
        match fs::symlink_metadata(&prefix) {
            Ok(meta) if metadata_is_reparse_or_symlink(&meta) => return Invalid,
            Ok(_) => {}
            Err(_) => return Unavailable,
        }
    }
    let Ok(canonical) = canonicalize_local_path(path) else {
        return Unavailable;
    };
    if is_unc_path(&canonical) || !paths_equal(&canonical, path) {
        return Invalid;
    }
    match target.kind {
        WorkspaceKind::Folder if canonical.is_dir() => Ready,
        WorkspaceKind::SingleFile if canonical.is_file() => Ready,
        _ => Invalid,
    }
}

pub(super) fn load_shelf_target(target: &WorkspaceTarget) -> Option<ActiveWorkspace> {
    let path = Path::new(&target.path);
    let snapshot = open_target(path).ok()?;
    if snapshot.kind != target.kind || !paths_equal(Path::new(&snapshot.root_path), path) {
        return None;
    }
    let scope = WorkspaceScope::from_snapshot(&snapshot).ok()?;
    Some(ActiveWorkspace { scope, snapshot })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn refresh_active_document(
    path: String,
    section_index: Option<usize>,
    tail_to_end: Option<bool>,
    position: Option<ReadingPosition>,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RenderedDocument, String> {
    let effective_section = if tail_to_end.unwrap_or(false) {
        Some(usize::MAX)
    } else {
        section_index
    };
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let resume = position.as_ref().filter(|pos| {
            !tail_to_end.unwrap_or(false)
                && pos.locator.is_some()
                && pos.section_index == effective_section
        });
        refresh_document_at_position(&path, effective_section, resume, stamp, &state)
    })
    .await
}

#[cfg(test)]
pub(crate) fn refresh_active_document_with_stamp(
    path: &str,
    section_index: Option<usize>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<RenderedDocument, String> {
    refresh_document_at_position(path, section_index, None, stamp, state)
}

fn refresh_document_at_position(
    path: &str,
    section_index: Option<usize>,
    position: Option<&ReadingPosition>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<RenderedDocument, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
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
    // A promoted single file still serves images from its original parent.
    // Re-render against the same scope used by the primary asset protocol.
    let scope = state
        .get_active_scope()
        .filter(|scope| scope.allows_document(&canonical))
        .or_else(|| {
            state
                .find_workspace_for_document(&canonical)
                .map(|ws| ws.scope)
        })
        .ok_or_else(|| "No active workspace contains this document.".to_string())?;
    let dialect = state.current_dialect();
    let doc = if position.is_some() {
        read_document_in_scope_at_position(&canonical, position, &scope, &dialect)
    } else {
        read_document_in_scope_at_section(&canonical, section_index, &scope, &dialect)
    }
    .map_err(|err| err.to_string())?;
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    if state.is_pdf_export_in_progress() {
        return Err(PDF_EXPORT_NAVIGATION_BLOCKED_ERR.to_string());
    }
    Ok(doc)
}

#[tauri::command]
pub fn watched_shelf_roots(#[allow(unused_variables)] app: AppHandle) -> Vec<String> {
    #[cfg(desktop)]
    if let Some(watcher) = app.try_state::<crate::watcher::WorkspaceWatcherState>() {
        return watcher.folder_keys();
    }
    Vec::new()
}

#[tauri::command]
pub async fn refresh_active_workspace(
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    from_watcher: Option<bool>,
    root_path: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RefreshWorkspacesResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = if let Some(path) = root_path {
            refresh_selected(stamp, &state, false, Some(&path))?
        } else if from_watcher.unwrap_or(false) {
            refresh_shelf_with_stamp(stamp, &state, true)?
        } else {
            refresh_active_workspace_with_stamp(stamp, &state)?
        };
        sync_watcher_from_state(&app, &state, None);
        Ok(res)
    })
    .await
}

pub(crate) fn refresh_active_workspace_with_stamp(
    stamp: RequestStamp,
    state: &AppState,
) -> Result<RefreshWorkspacesResponse, String> {
    refresh_shelf_with_stamp(stamp, state, false)
}

pub(super) fn shelf_key(kind: WorkspaceKind, path: &str) -> (bool, String) {
    (kind == WorkspaceKind::Folder, path_compare_key_local(path))
}

pub(super) fn unavailable_shelf_targets(
    session: &crate::state::SessionState,
) -> Vec<WorkspaceTarget> {
    let available: HashSet<_> = session
        .workspaces
        .iter()
        .map(|ws| shelf_key(ws.snapshot.kind, &ws.snapshot.root_path))
        .collect();
    session
        .store
        .state()
        .opened_targets
        .iter()
        .filter(|t| !available.contains(&shelf_key(t.kind, &t.path)))
        .cloned()
        .collect()
}

pub(super) fn refresh_shelf_with_stamp(
    stamp: RequestStamp,
    state: &AppState,
    from_watcher: bool,
) -> Result<RefreshWorkspacesResponse, String> {
    refresh_selected(stamp, state, from_watcher, None)
}

pub(super) fn refresh_selected(
    stamp: RequestStamp,
    state: &AppState,
    from_watcher: bool,
    root: Option<&str>,
) -> Result<RefreshWorkspacesResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    // Automatic events refresh just the monitored roots. An explicit refresh
    // also retries offline catalog entries, even when no live scopes remain.
    let targets = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let mut targets = if from_watcher {
            live_roots(
                &session.workspaces,
                session.ephemeral_workspace.as_ref(),
                session.active_document_path.as_deref(),
            )
        } else {
            session.workspaces.iter().collect()
        }
        .into_iter()
        .map(|ws| WorkspaceTarget {
            kind: ws.snapshot.kind,
            path: ws.snapshot.root_path.clone(),
        })
        .collect::<Vec<_>>();
        if !from_watcher {
            targets.extend(unavailable_shelf_targets(&session));
        }
        if let Some(path) = root {
            let key = path_compare_key_local(path);
            targets.retain(|target| path_compare_key_local(&target.path) == key);
            if targets.is_empty() {
                return Err("该路径已不在书架中。".into());
            }
        }
        targets
    };
    let mut refreshed = map_shelf(&targets, |target| {
        let result = if !state.is_request_stale(stamp)
            && shelf_target_status(target) == ShelfTargetStatus::Ready
        {
            load_shelf_target(target)
        } else {
            None
        };
        (shelf_key(target.kind, &target.path), result)
    })
    .into_iter()
    .collect::<HashMap<_, _>>();

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    let mut merged = Vec::with_capacity(session.workspaces.len());
    for current in std::mem::take(&mut session.workspaces) {
        match refreshed.remove(&shelf_key(
            current.snapshot.kind,
            &current.snapshot.root_path,
        )) {
            Some(Some(next)) => merged.push(next),
            Some(None) => {}
            None => merged.push(current),
        }
    }
    if from_watcher {
        if let Some(ws) = session.ephemeral_workspace.as_mut() {
            // Keep an active transient document isolated from the shelf. A
            // rename may briefly remove it, so retain the old scope for retry.
            if let Some(Some(next)) =
                refreshed.remove(&shelf_key(ws.snapshot.kind, &ws.snapshot.root_path))
            {
                *ws = next;
            }
        }
    }
    // A concurrent close must win over a slow reconnect. Re-check membership
    // against the current persisted catalog, never an old copy from the client.
    for target in &session.store.state().opened_targets {
        if let Some(Some(next)) = refreshed.remove(&shelf_key(target.kind, &target.path)) {
            merged.push(next);
        }
    }
    let reading_progress = if from_watcher {
        HashMap::new()
    } else {
        collect_reading_progress_from_state(session.store.state(), &merged)
    };

    let prev_active_root = session
        .active
        .as_ref()
        .map(|a| (a.snapshot.kind, PathBuf::from(&a.snapshot.root_path)));
    let kept_active = prev_active_root.as_ref().and_then(|(kind, rp)| {
        merged
            .iter()
            .chain(session.ephemeral_workspace.iter())
            .find(|ws| {
                ws.snapshot.kind == *kind && paths_equal(Path::new(&ws.snapshot.root_path), rp)
            })
            .cloned()
    });
    // Import can promote the displayed standalone book into a folder. Its
    // rendered URLs remain relative to the original file until the next read.
    let kept_active = kept_active.or_else(|| {
        let current = session.active.as_ref()?;
        let path = session.active_document_path.as_deref()?;
        (current.snapshot.kind == WorkspaceKind::SingleFile
            && paths_equal(Path::new(&current.snapshot.root_path), path)
            && merged.iter().any(|ws| folder_lists(ws, path)))
        .then(|| current.clone())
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
    state.prune_secondary_scope(&session.workspaces);

    Ok(RefreshWorkspacesResponse {
        workspace: next_active.map(|a| a.snapshot),
        workspaces: snapshots_of(&session.workspaces),
        unavailable_targets: unavailable_shelf_targets(&session),
        reading_progress,
    })
}
