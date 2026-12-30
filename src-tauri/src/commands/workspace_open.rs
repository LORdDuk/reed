//! Authorized imports and durable changes to workspace membership.
use super::*;

#[tauri::command]
pub async fn open_authorized_target(
    token: u64,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    mode: Option<OpenTargetMode>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = open_authorized_target_with_stamp(token, stamp, mode, &state)?;
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
        Ok(res)
    })
    .await
}

pub(crate) fn open_authorized_target_with_stamp(
    token: u64,
    stamp: RequestStamp,
    mode: Option<OpenTargetMode>,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    open_authorized_with_import(token, stamp, mode, state, |_| Ok(()), |_| None)
}

pub(super) fn open_authorized_with_import(
    token: u64,
    stamp: RequestStamp,
    mode: Option<OpenTargetMode>,
    state: &AppState,
    check_import: impl FnOnce(&crate::state::SessionState) -> Result<(), String>,
    on_import: impl FnOnce(&mut reader_core::PersistedState) -> Option<String>,
) -> Result<OpenTargetResponse, String> {
    let mode = mode.unwrap_or(OpenTargetMode::Browse);
    // A second-instance / drag-drop open token must not swap the document while PrintToPdf
    // is capturing the current DOM. Checked before the token is consumed so it stays usable.
    ensure_pdf_export_navigation_allowed(state)?;
    let target_paths = state.take_authorized_targets(token);
    state.clear_pending_launch_target_if_token(token);
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    let Some(paths) = target_paths.filter(|p| !p.is_empty()) else {
        return Err("Target authorization expired or is invalid.".to_string());
    };
    check_pick_count(paths.len())?;
    // Limit recursive work before scanning, even when mixed with a large
    // selection of cheap single-file entries. The final check also accounts
    // for folders that were already on the shelf.
    if paths.len() > reader_core::MAX_OPENED_WORKSPACES {
        let folders: HashSet<_> = paths
            .iter()
            .filter(|p| !is_unc_path(p) && p.is_dir())
            .map(|p| path_compare_key_local(&normalize_display_path(&canonical_display_path(p))))
            .collect();
        reader_core::ShelfUsage {
            files: 0,
            folders: folders.len(),
        }
        .validate()?;
    }
    let preferred_file = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.state().last_active_file.clone()
    };

    if matches!(mode, OpenTargetMode::Import) {
        let mut imported: Vec<ActiveWorkspace> = Vec::new();
        let mut first_err: Option<String> = None;
        let mut valid = 0usize;
        for target_path in &paths {
            if state.is_request_stale(stamp) {
                return Err(STALE_REQUEST_ERR.to_string());
            }
            match open_target(target_path) {
                Ok(snapshot) => match WorkspaceScope::from_snapshot(&snapshot) {
                    Ok(scope) => {
                        valid += 1;
                        merge_workspace_into(&mut imported, ActiveWorkspace { scope, snapshot });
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

        if imported.is_empty() {
            return Err(first_err.unwrap_or_else(|| "No valid targets to import.".to_string()));
        }

        let focused_ws = imported[0].clone();
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        ensure_pdf_export_navigation_allowed(state)?;

        let mut merged = session.workspaces.clone();
        for ws in imported.iter().rev() {
            merge_workspace_into(&mut merged, ws.clone());
        }
        check_shelf_capacity(&merged)?;
        let added = merged
            .iter()
            .filter(|ws| {
                !session.workspaces.iter().any(|old| {
                    old.snapshot.kind == ws.snapshot.kind
                        && paths_equal(
                            Path::new(&old.snapshot.root_path),
                            Path::new(&ws.snapshot.root_path),
                        )
                })
            })
            .count();
        let preserve_reader = session.active_document_path.is_some();
        let clears_ephemeral = session
            .ephemeral_workspace
            .as_ref()
            .map(|ephemeral| {
                let ephemeral_root = Path::new(&ephemeral.snapshot.root_path);
                imported.iter().any(|ws| {
                    let imported_root = Path::new(&ws.snapshot.root_path);
                    ephemeral_root == imported_root
                        || path_is_within(ephemeral_root, imported_root)
                        || path_is_within(imported_root, ephemeral_root)
                })
            })
            .unwrap_or(false);

        let catalog = merged_catalog(&session, &merged);
        let focused_ws = if focused_ws.snapshot.kind == WorkspaceKind::SingleFile {
            merged
                .iter()
                .find(|ws| folder_lists(ws, Path::new(&focused_ws.snapshot.root_path)))
                .cloned()
                .unwrap_or(focused_ws)
        } else {
            focused_ws
        };
        // A serial can be downloaded while a book is being read. Validate the
        // latest records and migrate them under the same lock as the commit.
        check_import(&session)?;
        let mut updated_path = None;
        session
            .store
            .update_and_save(|persisted| {
                updated_path = on_import(persisted);
                let previous_target = persisted.last_target.clone();
                persisted.opened_targets = catalog;
                persisted.last_target = if preserve_reader {
                    previous_target
                } else {
                    Some(WorkspaceTarget {
                        kind: focused_ws.snapshot.kind,
                        path: focused_ws.snapshot.root_path.clone(),
                    })
                };
            })
            .map_err(|err| err.to_string())?;

        if let Some(path) = &updated_path {
            session.record_position_seq(position_seq_key(path), state.next_position_save_seq());
        }
        session.workspaces = merged;
        if clears_ephemeral {
            session.ephemeral_workspace = None;
        }
        if !preserve_reader {
            session.active = Some(focused_ws.clone());
            session.pending_relative_link = None;
            session.active_format = None;
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope: focused_ws.scope.clone(),
                active_format: None,
            }));
        }
        // A shelf import must not change the primary resource root of the
        // displayed document, even if its single-file root was just promoted.
        session.last_committed = stamp;
        state.prune_secondary_scope(&session.workspaces);

        let unavailable_targets = unavailable_shelf_targets(&session);
        let reading_progress =
            collect_reading_progress_from_state(session.store.state(), &imported);
        let recent_files = session.store.state().recent_files.clone();
        let workspaces = snapshots_of(&session.workspaces);
        drop(session);

        for ws in &imported {
            state.clear_pending_launch_target_if_matches(Path::new(&ws.snapshot.root_path));
        }

        return Ok(OpenTargetResponse {
            workspace: focused_ws.snapshot,
            workspaces,
            document: None,
            position: None,
            recent_files,
            opened_file_explicitly: false,
            shelf_import: Some(ShelfImportSummary {
                requested: paths.len(),
                added,
                covered: valid - added,
                updated_path,
                failed: paths.len() - valid,
                unavailable_targets,
                reading_progress,
            }),
        });
    }

    if paths.len() == 1 {
        return open_workspace_internal_with_options(
            &paths[0],
            preferred_file.as_deref(),
            false,
            stamp,
            state,
        );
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
    let mut opened_file_explicitly = false;

    for target_path in &paths {
        if state.is_request_stale(stamp) {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        if !is_unc_path(target_path) && target_path.is_file() {
            opened_file_explicitly = true;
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
                    valid_workspaces = merge_workspace_list(
                        &valid_workspaces,
                        ActiveWorkspace { scope, snapshot },
                    );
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
    let single_file_focus = focused_ws.snapshot.kind == WorkspaceKind::SingleFile;
    let formal_workspaces: Vec<ActiveWorkspace> = valid_workspaces
        .iter()
        .filter(|ws| ws.snapshot.kind != WorkspaceKind::SingleFile)
        .cloned()
        .collect();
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
            let saved_position = saved_position_for_path(state, target_path);
            Some(
                read_document_in_scope_at_position(
                    target_path,
                    saved_position.as_ref(),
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
    // Scanning/rendering a multi-file batch can take a while. Re-check the export guard while
    // holding the session lock so a PDF export that started in the meantime cannot be switched
    // away from its document between the entry check and this commit.
    ensure_pdf_export_navigation_allowed(state)?;

    let mut merged = session.workspaces.clone();
    for ws in formal_workspaces.iter().rev() {
        merge_workspace_into(&mut merged, ws.clone());
    }
    check_shelf_capacity(&merged)?;
    let focused_target = WorkspaceTarget {
        kind: focused_ws.snapshot.kind,
        path: focused_ws.snapshot.root_path.clone(),
    };

    let catalog = merged_catalog(&session, &merged);
    session
        .store
        .update_and_save(|persisted| {
            persisted.opened_targets = catalog;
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
    if single_file_focus {
        session.ephemeral_workspace = Some(focused_ws.clone());
    }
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
    state.prune_secondary_scope(&session.workspaces);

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
        opened_file_explicitly,
        shelf_import: None,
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
        let sample_target = resolve_sample_guide_target(&samples_dir);
        let res = open_workspace_internal_with_options(&sample_target, None, false, stamp, &state)?;
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
        Ok(res)
    })
    .await
}

#[cfg(test)]
pub(crate) fn open_workspace_internal_with_stamp(
    path: &Path,
    preferred_file: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    open_workspace_internal_with_options(path, preferred_file, true, stamp, state)
}

pub(crate) fn open_workspace_internal_with_options(
    target_path: &Path,
    preferred_file: Option<&str>,
    persist_to_shelf: bool,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    // If opening a single file that already lives inside an opened Folder workspace, reuse the deepest covering folder.
    if !is_unc_path(target_path) && target_path.exists() && target_path.is_file() {
        let canonical_file = canonical_display_path(target_path);
        let covering_folder = state
            .get_workspaces()
            .into_iter()
            .filter(|ws| {
                let root = Path::new(&ws.snapshot.root_path);
                folder_lists(ws, &canonical_file)
                    && !path_has_ignored_dir_relative_to(&canonical_file, root)
                    && root.is_dir()
            })
            .max_by_key(|ws| Path::new(&ws.snapshot.root_path).components().count());
        if let Some(folder_ws) = covering_folder {
            let folder_root = PathBuf::from(&folder_ws.snapshot.root_path);
            let refreshed = open_target(&folder_root).map_err(|err| err.to_string())?;
            let scope = WorkspaceScope::from_snapshot(&refreshed).map_err(|err| err.to_string())?;
            let canonical_file_str = normalize_display_path(&canonical_file);
            let saved_position = saved_position_for_path(state, &canonical_file);
            let dialect = state.current_dialect();
            let document = read_document_in_scope_at_position(
                &canonical_file,
                saved_position.as_ref(),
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
            ensure_pdf_export_navigation_allowed(state)?;

            let merged = merge_workspace_list(&session.workspaces, active_ws.clone());
            let catalog = merged_catalog(&session, &merged);
            session
                .store
                .update_and_save(|persisted| {
                    persisted.opened_targets = catalog;
                    persisted.last_target = Some(target.clone());
                    let file_name = document
                        .file_name
                        .clone()
                        .unwrap_or_else(|| document.title.clone());
                    persisted.record_open_file(
                        document
                            .path
                            .clone()
                            .unwrap_or_else(|| canonical_file_str.clone()),
                        document.title.clone(),
                        file_name,
                        Some(&target),
                    );
                })
                .map_err(|err| err.to_string())?;

            session.workspaces = merged;
            let clear_ephemeral = match session.ephemeral_workspace.as_ref() {
                Some(ws) => {
                    ws.snapshot.root_path == refreshed.root_path
                        || (refreshed.kind == WorkspaceKind::Folder
                            && scope.allows_document(Path::new(&ws.snapshot.root_path)))
                }
                None => false,
            };
            if clear_ephemeral {
                session.ephemeral_workspace = None;
            }
            state.prune_secondary_scope(&session.workspaces);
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
                opened_file_explicitly: true,
                shelf_import: None,
            });
        }
    }

    let workspace = open_target(target_path).map_err(|err| err.to_string())?;
    let scope = WorkspaceScope::from_snapshot(&workspace).map_err(|err| err.to_string())?;

    let preferred_selected = preferred_file
        .filter(|candidate| {
            let candidate_path = Path::new(candidate);
            !is_unc_path(candidate_path)
                && candidate_path.exists()
                && contains_file(&workspace, candidate)
        })
        .map(|candidate| candidate.to_string());
    let selected_file = preferred_selected.or_else(|| workspace.initial_file.clone());

    let dialect = state.current_dialect();
    let document = match selected_file.as_deref() {
        Some(file_path) => {
            let target_path = Path::new(file_path);
            let saved_position = saved_position_for_path(state, target_path);
            Some(
                read_document_in_scope_at_position(
                    target_path,
                    saved_position.as_ref(),
                    &scope,
                    &dialect,
                )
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
    ensure_pdf_export_navigation_allowed(state)?;

    let has_existing_single_file_override = session.workspaces.iter().any(|ws| {
        ws.snapshot.kind == WorkspaceKind::SingleFile
            && ws.snapshot.root_path == workspace.root_path
    });
    let use_ephemeral_workspace = !persist_to_shelf
        && workspace.kind == WorkspaceKind::SingleFile
        && !has_existing_single_file_override;
    let merged = if use_ephemeral_workspace {
        None
    } else {
        let next = merge_workspace_list(&session.workspaces, active_ws.clone());
        check_shelf_capacity(&next)?;
        Some(next)
    };

    let catalog = merged
        .as_deref()
        .map(|roots| merged_catalog(&session, roots));
    session
        .store
        .update_and_save(|persisted| {
            if let Some(targets) = catalog {
                persisted.opened_targets = targets;
                persisted.last_target = Some(target.clone());
            }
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

    if let Some(merged) = merged {
        session.workspaces = merged;
        let clear_ephemeral = match session.ephemeral_workspace.as_ref() {
            Some(ws) => {
                ws.snapshot.root_path == workspace.root_path
                    || (workspace.kind == WorkspaceKind::Folder
                        && scope.allows_document(Path::new(&ws.snapshot.root_path)))
            }
            None => false,
        };
        if clear_ephemeral {
            session.ephemeral_workspace = None;
        }
    } else {
        session.ephemeral_workspace = Some(active_ws.clone());
    }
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
    state.prune_secondary_scope(&session.workspaces);

    let pos = document
        .as_ref()
        .and_then(|doc| doc.path.as_deref())
        .and_then(|p| session.store.get_position(p));
    let recent_files = session.store.state().recent_files.clone();
    let workspaces = snapshots_of(&session.workspaces);
    drop(session);

    state.clear_pending_launch_target_if_matches(Path::new(&workspace.root_path));

    let opened_file_explicitly = workspace.kind == WorkspaceKind::SingleFile;
    Ok(OpenTargetResponse {
        workspace,
        workspaces,
        document,
        position: pos,
        recent_files,
        opened_file_explicitly,
        shelf_import: None,
    })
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
        let res =
            close_workspace_root_with_stamp(&root_path, active_path.as_deref(), stamp, &state)?;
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
    ensure_pdf_export_navigation_allowed(state)?;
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

    let (remaining, removed_active, recent_files, favorite_files) = {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        ensure_pdf_export_navigation_allowed(state)?;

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

        let removed_active = session
            .active
            .as_ref()
            .is_some_and(|a| paths_equal(Path::new(&a.snapshot.root_path), &target_root))
            || active_canon.as_ref().is_some_and(|ap_canon| {
                removed_ws
                    .as_ref()
                    .is_some_and(|ws| ws.scope.allows_document(ap_canon))
                    && !remaining
                        .iter()
                        .any(|ws| ws.scope.allows_document(ap_canon))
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
        // A newer navigation took over while we were reading the fallback doc.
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
