//! Document navigation, stale-request checks and position persistence.
use super::*;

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
            return Err(
                "Pending relative link confirmation expired or does not match.".to_string(),
            );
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

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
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
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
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
        // An external volume may have been detached. Save only the position in app
        // state, using the previously opened path. Never recreate the missing file.
        ScopedPathStatus::MissingInScope => {
            let session = state.session.lock().map_err(|e| e.to_string())?;
            session
                .active_document_path
                .as_deref()
                .into_iter()
                .chain(
                    session
                        .store
                        .state()
                        .recent_files
                        .iter()
                        .map(|r| Path::new(&r.path)),
                )
                .find(|known| paths_equal(known, Path::new(path)))
                .map(Path::to_path_buf)
                .ok_or_else(|| "文档暂时不可用，请重新连接后重试保存进度。".to_string())?
        }
    };
    let canonical_str = normalize_display_path(&canonical);
    let key = position_seq_key(&canonical_str);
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
            .update_and_save(|persisted| persisted.save_position(&canonical_str, position))
            .map_err(|err| err.to_string())?;
    } else {
        session
            .store
            .update_and_save_relaxed(|persisted| persisted.save_position(&canonical_str, position))
            .map_err(|err| err.to_string())?;
    }
    session.record_position_seq(key, save_seq);
    Ok(())
}

pub(super) fn position_seq_key(path: &str) -> String {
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

pub(super) fn saved_position_for_path(state: &AppState, path: &Path) -> Option<ReadingPosition> {
    let canonical = canonical_display_path(path);
    let key = normalize_display_path(&canonical);
    state
        .session
        .lock()
        .ok()
        .and_then(|guard| guard.store.get_position(&key))
}

pub(crate) fn read_markdown_file_with_stamp(
    path: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<ReadFileResponse, String> {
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
    let owning = state
        .find_workspace_for_document(&canonical)
        .ok_or_else(|| "No active workspace contains this document.".to_string())?;

    let saved_position = saved_position_for_path(state, &canonical);
    let dialect = state.current_dialect();
    let document = read_document_in_scope_at_position(
        &canonical,
        saved_position.as_ref(),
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
    let owning = state
        .find_workspace_for_document(&canonical)
        .ok_or_else(|| "No active workspace contains this document.".to_string())?;

    let dialect = state.current_dialect();
    let document =
        read_document_in_scope_at_section(&canonical, Some(section_index), &owning.scope, &dialect)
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
    ensure_pdf_export_navigation_allowed(state)?;

    let matches_owning = |cur: &ActiveWorkspace| {
        cur.snapshot.kind == owning.snapshot.kind
            && paths_equal(
                Path::new(&cur.snapshot.root_path),
                Path::new(&owning.snapshot.root_path),
            )
    };
    let still_present = session.workspaces.iter().any(matches_owning)
        || session
            .ephemeral_workspace
            .as_ref()
            .is_some_and(matches_owning);
    if !still_present {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let doc_path = document
        .path
        .clone()
        .unwrap_or_else(|| normalize_display_path(&canonical));
    // A chapter jump is committed before the WebView has rendered its first
    // paragraph. Keep the section identity even if the app exits at this point.
    let next_pos = ReadingPosition {
        locator: document.section.as_ref().and_then(|section| {
            let id = section.section_ids.get(section.index)?;
            Some(Box::new(reader_core::ParagraphLocator {
                section_id: Some(id.clone()),
                book_ratio: section.index as f64 / section.total.max(1) as f64,
                ..Default::default()
            }))
        }),
        scroll_top: 0.0,
        scroll_ratio: 0.0,
        active_heading_id: initial_heading,
        section_index: document.section.as_ref().map(|s| s.index),
        section_total: document.section.as_ref().map(|s| s.total),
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
    session.record_position_seq(position_seq_key(&doc_path), pos_seq);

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
    let active = state
        .find_workspace_for_document(&canonical_base)
        .or_else(|| state.get_active_workspace())
        .ok_or_else(|| "No active workspace is open.".to_string())?;

    match inspect_relative_markdown(&canonical_base, relative_href, &active.scope)
        .map_err(|err| err.to_string())?
    {
        RelativeMarkdownResolution::InScope { path, fragment } => {
            let saved_position = if fragment.is_some() {
                None
            } else {
                saved_position_for_path(state, &path)
            };
            let dialect = state.current_dialect();
            let document = read_document_in_scope_at_position(
                &path,
                saved_position.as_ref(),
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
                block_id: None,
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
                let saved_position = if fragment.is_some() {
                    None
                } else {
                    saved_position_for_path(state, &target_path)
                };
                let dialect = state.current_dialect();
                let document = read_document_in_scope_at_position(
                    &target_path,
                    saved_position.as_ref(),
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
                    block_id: None,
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
            ensure_pdf_export_navigation_allowed(state)?;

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
    ensure_pdf_export_navigation_allowed(state)?;

    let pending = {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        ensure_pdf_export_navigation_allowed(state)?;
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

    let opened =
        open_workspace_internal_with_options(open_root, Some(&target_str), false, stamp, state)?;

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
    ensure_pdf_export_navigation_allowed(state)?;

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
    let target_sym = fs::symlink_metadata(target_file)
        .map_err(|_| format!("Recent file no longer exists: {}", recent_entry.path))?;
    if target_sym.file_type().is_symlink() || !target_sym.is_file() {
        return Err("出于安全考虑，不支持打开符号链接或非普通文件。".to_string());
    }

    let canonical_target = canonicalize_local_path(target_file).map_err(|err| err.to_string())?;
    if is_unc_path(&canonical_target) {
        return Err(format!(
            "Network (UNC) or device paths are not supported: {}",
            recent_entry.path
        ));
    }
    if path_has_reparse_point_component(target_file)
        || !paths_equal(&canonical_target, Path::new(&recent_entry.path))
    {
        return Err("最近记录路径已变化或经过重解析点，已拒绝打开。".to_string());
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

    if recent_entry.workspace_kind == Some(WorkspaceKind::Folder) {
        if let Some(root_str) = recent_entry.workspace_root.as_deref() {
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

pub(super) fn record_document_open(
    state: &AppState,
    document: &RenderedDocument,
    expected_workspace: &ActiveWorkspace,
    stamp: RequestStamp,
) -> Result<(Option<ReadingPosition>, Vec<RecentEntry>), String> {
    ensure_pdf_export_navigation_allowed(state)?;
    let target = WorkspaceTarget {
        kind: expected_workspace.snapshot.kind,
        path: expected_workspace.snapshot.root_path.clone(),
    };

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let matches_expected = |ws: &ActiveWorkspace| {
        ws.snapshot.kind == expected_workspace.snapshot.kind
            && paths_equal(
                Path::new(&ws.snapshot.root_path),
                Path::new(&expected_workspace.snapshot.root_path),
            )
    };
    let still_present = session
        .workspaces
        .iter()
        .any(|ws| ws.snapshot.kind == target.kind && ws.snapshot.root_path == target.path)
        || session.workspaces.iter().any(matches_expected)
        || session
            .ephemeral_workspace
            .as_ref()
            .is_some_and(matches_expected);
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
