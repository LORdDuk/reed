mod commands;
mod mobile_io;
mod pdf_export;
mod protocol;
mod request_history;
mod state;
#[cfg(desktop)]
mod tray;
mod updater;
#[cfg(desktop)]
mod watcher;
mod window_mode;

#[cfg(desktop)]
use tauri::Emitter;
use tauri::Manager;

use crate::state::AppState;
#[cfg(desktop)]
use crate::state::CloseIntent;

fn resolve_app_data_dir<E: std::fmt::Display>(
    resolved: Result<std::path::PathBuf, E>,
) -> Result<std::path::PathBuf, String> {
    let dir = resolved
        .map_err(|err| format!("无法确定应用私有数据目录，已拒绝回退到公共临时目录：{err}"))?;
    if dir.as_os_str().is_empty() {
        return Err("应用私有数据目录为空，已拒绝回退到公共临时目录。".to_string());
    }
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(format!(
                    "应用私有数据目录不是有效目录（拒绝符号链接或文件）：{}",
                    dir.display()
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(format!(
                "检查应用私有数据目录失败（{}）：{err}",
                dir.display()
            ));
        }
    }
    Ok(dir)
}

enum PaneRoute {
    Primary,
    Secondary { token: String },
}

fn resolve_pane_route(query: Option<&str>) -> Result<PaneRoute, ()> {
    let Some(q) = query else {
        return Ok(PaneRoute::Primary);
    };
    if q.is_empty() {
        return Ok(PaneRoute::Primary);
    }
    let mut pane_secondary = false;
    let mut token: Option<String> = None;
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        if let Some((k, v)) = pair.split_once('=') {
            if k == "pane" {
                if v == "secondary" {
                    pane_secondary = true;
                } else {
                    return Err(());
                }
            } else if k == "token" {
                if v.is_empty() || token.is_some() {
                    return Err(());
                }
                token = Some(v.to_string());
            }
        } else if pair == "pane" || pair == "token" {
            return Err(());
        }
    }
    if pane_secondary {
        let tok = token.ok_or(())?;
        Ok(PaneRoute::Secondary { token: tok })
    } else if token.is_some() {
        Err(())
    } else {
        Ok(PaneRoute::Primary)
    }
}

fn forbidden_pane_response() -> tauri::http::Response<Vec<u8>> {
    tauri::http::Response::builder()
        .status(tauri::http::StatusCode::FORBIDDEN)
        .header(
            tauri::http::header::CONTENT_TYPE,
            "text/plain; charset=utf-8",
        )
        .header(tauri::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(b"Invalid pane routing parameter".to_vec())
        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

#[cfg(mobile)]
fn mobile_reader_window(
    app: &tauri::AppHandle,
    label: impl Into<String>,
) -> tauri::WebviewWindowBuilder<'_, tauri::Wry, tauri::AppHandle> {
    tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::App("index.html".into()))
        .on_navigation(is_allowed_webview_navigation)
        .on_new_window(|_url, _features| tauri::webview::NewWindowResponse::Deny)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            tray::show_and_focus_main_window(app);
            if let Some(target) =
                state::extract_launch_target(&args, Some(std::path::Path::new(&cwd)))
            {
                let token = app
                    .try_state::<AppState>()
                    .map(|app_state| app_state.set_pending_launch_target_and_authorize(target));
                if let (Some(token), Some(window)) = (token, app.get_webview_window("main")) {
                    let _ = window.emit("reed://open-authorized-target", token);
                }
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build());
    #[cfg(mobile)]
    let builder = builder.plugin(tauri_plugin_fs::init());

    let builder = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_reed_android::init())
        .register_asynchronous_uri_scheme_protocol(
            reader_core::ASSET_PROTOCOL_SCHEME,
            |ctx, request, responder| {
                let route = match resolve_pane_route(request.uri().query()) {
                    Ok(v) => v,
                    Err(()) => {
                        responder.respond(forbidden_pane_response());
                        return;
                    }
                };
                let scope = ctx
                    .app_handle()
                    .try_state::<AppState>()
                    .and_then(|app_state| match &route {
                        PaneRoute::Secondary { token } => {
                            app_state.get_secondary_mdasset_scope_for_token(token)
                        }
                        PaneRoute::Primary => app_state.get_active_mdasset_scope(),
                    });
                let method = request.method().clone();
                let uri_path = request.uri().path().to_string();
                let origin_hdr = request
                    .headers()
                    .get(tauri::http::header::ORIGIN)
                    .map(|v| v.to_str().map(str::to_string).map_err(|_| ()));
                tauri::async_runtime::spawn_blocking(move || {
                    let origin_ref = origin_hdr
                        .as_ref()
                        .map(|res| res.as_deref().map_err(|_| ()));
                    let response = protocol::handle_mdasset_request_checked(
                        scope, &method, &uri_path, origin_ref,
                    );
                    responder.respond(response);
                });
            },
        )
        .register_asynchronous_uri_scheme_protocol(
            reader_core::BOOK_ASSET_PROTOCOL_SCHEME,
            |ctx, request, responder| {
                let route = match resolve_pane_route(request.uri().query()) {
                    Ok(v) => v,
                    Err(()) => {
                        responder.respond(forbidden_pane_response());
                        return;
                    }
                };
                let scope = ctx
                    .app_handle()
                    .try_state::<AppState>()
                    .and_then(|app_state| match &route {
                        PaneRoute::Secondary { token } => {
                            app_state.get_secondary_scope_for_token(token)
                        }
                        PaneRoute::Primary => app_state.get_active_scope(),
                    });
                let method = request.method().clone();
                let uri_path = request.uri().path().to_string();
                let origin_hdr = request
                    .headers()
                    .get(tauri::http::header::ORIGIN)
                    .map(|v| v.to_str().map(str::to_string).map_err(|_| ()));
                tauri::async_runtime::spawn_blocking(move || {
                    let origin_ref = origin_hdr
                        .as_ref()
                        .map(|res| res.as_deref().map_err(|_| ()));
                    let response = protocol::handle_bookasset_request_checked(
                        scope, &method, &uri_path, origin_ref,
                    );
                    responder.respond(response);
                });
            },
        )
        .register_asynchronous_uri_scheme_protocol(
            reader_core::PDF_PROTOCOL_SCHEME,
            |ctx, request, responder| {
                let route = match resolve_pane_route(request.uri().query()) {
                    Ok(v) => v,
                    Err(()) => {
                        responder.respond(forbidden_pane_response());
                        return;
                    }
                };
                let scope = ctx
                    .app_handle()
                    .try_state::<AppState>()
                    .and_then(|app_state| match &route {
                        PaneRoute::Secondary { token } => {
                            app_state.get_secondary_scope_for_token(token)
                        }
                        PaneRoute::Primary => app_state.get_active_scope(),
                    });
                let method = request.method().clone();
                let uri_path = request.uri().path().to_string();
                let range_hdr = request
                    .headers()
                    .get(tauri::http::header::RANGE)
                    .map(|v| v.to_str().map(str::to_string).map_err(|_| ()));
                let origin_hdr = request
                    .headers()
                    .get(tauri::http::header::ORIGIN)
                    .map(|v| v.to_str().map(str::to_string).map_err(|_| ()));
                tauri::async_runtime::spawn_blocking(move || {
                    let range_ref = range_hdr.as_ref().map(|res| res.as_deref().map_err(|_| ()));
                    let origin_ref = origin_hdr
                        .as_ref()
                        .map(|res| res.as_deref().map_err(|_| ()));
                    let response = protocol::handle_pdfdoc_request_checked(
                        scope, &method, &uri_path, range_ref, origin_ref,
                    );
                    responder.respond(response);
                });
            },
        )
        .setup(|app| {
            let data_dir = resolve_app_data_dir(app.path().app_data_dir())
                .map_err(|msg| -> Box<dyn std::error::Error> { msg.into() })?;
            // Android may return /data/user/0 while canonical file handles use
            // /data/data. Resolve the trusted root once, before any child paths
            // are used as identities or passed to strict file verification.
            #[cfg(target_os = "android")]
            let data_dir = reader_core::canonicalize_local_path(&data_dir)?;
            let state_file = data_dir.join("reader-state.json");
            let app_state = AppState::new(state_file);
            let initial_window_prefs = app_state
                .session
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .store
                .state()
                .window_preferences
                .clone();
            #[cfg(desktop)]
            {
                let launch_args: Vec<String> = std::env::args().collect();
                if let Some(target) = state::extract_launch_target(&launch_args, None) {
                    app_state.set_pending_launch_target(target);
                }
            }
            #[cfg(desktop)]
            let (remember_window_bounds, saved_window_bounds) = {
                let guard = app_state.session.lock().unwrap_or_else(|e| e.into_inner());
                let st = guard.store.state();
                (st.remember_window_bounds, st.saved_window_bounds.clone())
            };
            #[cfg(mobile)]
            app_state.set_tray_available(false);
            let sources = commands::sources::SourceState::new(data_dir);
            sources.initialize();
            app.manage(sources);
            app.manage(app_state);
            app.manage(window_mode::WindowModeState::from_persisted(
                initial_window_prefs,
            ));
            #[cfg(mobile)]
            app.manage(updater::UpdaterState);
            #[cfg(desktop)]
            app.manage(updater::UpdaterState::default());
            #[cfg(desktop)]
            app.manage(watcher::WorkspaceWatcherState::default());

            #[cfg(desktop)]
            {
                let init_w = if remember_window_bounds {
                    saved_window_bounds
                        .as_ref()
                        .map(|b| f64::from(b.width))
                        .unwrap_or(f64::from(reader_core::DEFAULT_WINDOW_WIDTH))
                } else {
                    f64::from(reader_core::DEFAULT_WINDOW_WIDTH)
                };
                let init_h = if remember_window_bounds {
                    saved_window_bounds
                        .as_ref()
                        .map(|b| f64::from(b.height))
                        .unwrap_or(f64::from(reader_core::DEFAULT_WINDOW_HEIGHT))
                } else {
                    f64::from(reader_core::DEFAULT_WINDOW_HEIGHT)
                };

                let main_window = tauri::WebviewWindowBuilder::new(
                    app,
                    "main",
                    tauri::WebviewUrl::App("index.html".into()),
                )
                .title("留白 · Reed")
                .inner_size(init_w, init_h)
                .min_inner_size(840.0, 560.0)
                .decorations(false)
                .transparent(true)
                .shadow(true)
                .on_navigation(is_allowed_webview_navigation)
                .on_new_window(|_url, _features| tauri::webview::NewWindowResponse::Deny)
                .build()?;

                if remember_window_bounds {
                    if let Some(bounds) = saved_window_bounds {
                        if let (Some(x), Some(y)) = (bounds.x, bounds.y) {
                            let scale = main_window.scale_factor().unwrap_or(1.0);
                            let phys_w = (f64::from(bounds.width) * scale).round() as i32;
                            let phys_h = (f64::from(bounds.height) * scale).round() as i32;
                            let monitors: Vec<(i32, i32, i32, i32)> = main_window
                                .available_monitors()
                                .unwrap_or_default()
                                .into_iter()
                                .map(|m| {
                                    let p = m.position();
                                    let s = m.size();
                                    (p.x, p.y, s.width as i32, s.height as i32)
                                })
                                .collect();
                            if is_window_rect_visible_on_monitors(x, y, phys_w, phys_h, &monitors) {
                                let _ =
                                    main_window.set_position(tauri::PhysicalPosition::new(x, y));
                            }
                        }
                        if bounds.maximized {
                            let _ = main_window.maximize();
                        }
                    }
                }
            }

            #[cfg(desktop)]
            {
                window_mode::apply_initial_window_state(app.handle());
                app.state::<window_mode::WindowModeState>()
                    .start_global_hotkey(app.handle().clone());
            }

            #[cfg(mobile)]
            mobile_reader_window(app.handle(), "main").build()?;

            #[cfg(desktop)]
            match tray::setup_tray(app) {
                Ok(()) => app.state::<AppState>().set_tray_available(true),
                Err(err) => {
                    eprintln!("System tray initialization failed, continuing without tray: {err}");
                    app.state::<AppState>().set_tray_available(false);
                }
            }

            Ok(())
        });

    #[cfg(desktop)]
    let builder = builder.on_window_event(|window, event| match event {
        tauri::WindowEvent::ThemeChanged(_) => {
            tray::refresh_tray_icon(window.app_handle());
        }
        tauri::WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
            if window.label() == "main" {
                if let Some(wm) = window
                    .app_handle()
                    .try_state::<window_mode::WindowModeState>()
                {
                    wm.set_scale_factor(*scale_factor);
                }
            }
        }
        tauri::WindowEvent::Resized(_) | tauri::WindowEvent::Moved(_) => {
            if window.label() == "main" {
                capture_live_window_bounds(window.app_handle());
            }
        }
        tauri::WindowEvent::Focused(false) => {
            if window.label() == "main" {
                drop(window_mode::save_bounds(window.app_handle()));
            }
        }
        tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) => {
            if window.label() == "main" {
                handle_authorized_drop(window.app_handle(), paths);
            }
        }
        tauri::WindowEvent::CloseRequested { api, .. } => {
            if window.label() != "main" {
                return;
            }
            drop(window_mode::save_bounds(window.app_handle()));
            if let Some(state) = window.app_handle().try_state::<AppState>() {
                match state.resolve_window_close_intent() {
                    CloseIntent::AllowExit => {}
                    CloseIntent::PromptUser => {
                        api.prevent_close();
                        let _ = window.unminimize();
                        let _ = window.show();
                        let _ = window.set_focus();
                        let _ = window.emit("reed://close-requested", ());
                    }
                    CloseIntent::HideToTray => {
                        api.prevent_close();
                        let _ = window.emit("reed://request-hide-to-tray", ());
                    }
                    CloseIntent::RequestFlushAndExit => {
                        api.prevent_close();
                        tray::begin_graceful_exit(window.app_handle());
                    }
                }
            }
        }
        _ => {}
    });

    builder
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap_session,
            commands::pick_workspace_file,
            commands::pick_workspace_folder,
            commands::open_authorized_target,
            commands::open_sample_workspace,
            commands::read_markdown_file,
            commands::read_document_section,
            commands::get_book_cover,
            commands::sources::list_serial_books,
            commands::sources::test_source_rule,
            commands::sources::preview_legado,
            commands::sources::browse_source,
            commands::sources::download_source,
            commands::sources::list_sources,
            commands::sources::save_source,
            commands::sources::remove_source,
            commands::sources::fetch_source_cover,
            commands::sources::cancel_source_request,
            commands::read_secondary_document,
            commands::clear_secondary_document,
            commands::refresh_active_document,
            commands::refresh_active_workspace,
            commands::open_wikilink,
            commands::preview_wikilink,
            commands::list_backlinks,
            commands::search_workspace,
            commands::cancel_workspace_search,
            commands::watched_shelf_roots,
            commands::list_annotations,
            commands::create_annotation,
            commands::update_annotation,
            commands::delete_annotation,
            commands::export_annotations_markdown,
            commands::save_annotations_markdown,
            commands::list_all_annotations,
            commands::export_all_annotations_markdown,
            commands::save_all_annotations_markdown,
            commands::pick_pdf_export_target,
            commands::export_authorized_pdf,
            commands::pick_pdf_extract_target,
            commands::export_extracted_pdf_pages,
            commands::pick_dictionary_file,
            commands::clear_dictionary,
            commands::get_dictionary_info,
            commands::lookup_dictionary,
            commands::close_workspace_root,
            commands::remove_library_item,
            commands::batch_remove_library_items,
            commands::add_to_shelf,
            commands::remove_recent_file,
            commands::prune_missing_recent_files,
            commands::clear_recent_files,
            commands::clear_library_records,
            commands::reset_reading_position,
            commands::reveal_in_explorer,
            commands::rename_scoped_file,
            commands::trash_scoped_file,
            commands::open_relative_markdown,
            commands::confirm_relative_markdown,
            commands::open_recent_file,
            commands::toggle_favorite_file,
            commands::open_favorite_file,
            commands::open_in_external_editor,
            commands::save_exported_media,
            commands::save_reading_position,
            commands::list_bookmarks,
            commands::add_bookmark,
            commands::delete_bookmark,
            commands::set_book_tags,
            commands::set_book_metadata,
            commands::batch_update_book_tags,
            commands::record_reading_time,
            commands::list_system_fonts,
            commands::set_theme,
            commands::set_reader_preferences,
            commands::set_window_mode,
            commands::reset_window_mode,
            commands::set_lock_overlay_interactive,
            commands::set_close_behavior,
            commands::set_raw_html_policy,
            commands::set_annotation_storage,
            commands::export_sync_backup,
            commands::import_sync_backup,
            commands::export_sync_backup_v2,
            commands::get_storage_usage,
            commands::sources::clear_serial_cache,
            commands::review_sync_backup_target,
            commands::preview_sync_backup,
            commands::apply_sync_backup_selection,
            commands::cancel_sync_backup_preview,
            commands::set_auto_check_updates,
            commands::set_remember_window_bounds,
            commands::reset_window_bounds,
            commands::open_external_url,
            updater::check_for_updates,
            updater::install_available_update,
            updater::reset_update_exit_guard,
            commands::hide_to_tray,
            commands::ack_close_event,
            commands::finalize_exit,
            commands::cancel_graceful_exit,
            commands::show_main_window,
            #[cfg(target_os = "android")]
            commands::android_import_font,
            #[cfg(target_os = "android")]
            commands::android_list_fonts,
            #[cfg(target_os = "android")]
            commands::android_read_font,
            #[cfg(target_os = "android")]
            commands::android_remove_font,
            commands::android_set_selection_toolbar,
            commands::android_reader_metrics,
            commands::android_set_system_bars,
            commands::android_set_keep_screen_on,
            commands::android_set_screen_brightness,
            commands::android_set_volume_key_paging,
            commands::android_tts_get_voices,
            commands::android_tts_command,
            commands::android_consume_pending_intents,
            commands::android_exit_app,
            commands::import_incoming_content_uris,
        ])
        .build(tauri::generate_context!())
        .expect("error while building reed")
        .run(|app_handle, event| {
            // A new task can reach onCreate before Android destroys its predecessor.
            // Bind it while the old window still exists, so retiring the old one
            // cannot exit the runtime or unregister this WebView's listeners.
            #[cfg(target_os = "android")]
            if let tauri::RunEvent::ActivityRequested {
                activity_id,
                activity_name,
            } = &event
            {
                if activity_name == "MainActivity" {
                    let label = format!("android-reader-{activity_id}");
                    if let Err(err) = mobile_reader_window(app_handle, label)
                        .activity_id(*activity_id)
                        .build()
                    {
                        eprintln!("Failed to attach the replacement Android reader: {err}");
                    }
                }
            }
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    state.stop_searches(true);
                    state.cancel_backlinks_jobs();
                }
                if let Some(sources) = app_handle.try_state::<commands::sources::SourceState>() {
                    sources.stop_requests(true);
                }
                #[cfg(desktop)]
                if let Some(watcher) = app_handle.try_state::<watcher::WorkspaceWatcherState>() {
                    watcher.shutdown();
                }
                if let Some(wm) = app_handle.try_state::<window_mode::WindowModeState>() {
                    wm.shutdown();
                }
            }
        });
}

#[cfg(any(desktop, test))]
pub(crate) fn is_window_rect_visible_on_monitors(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    monitors: &[(i32, i32, i32, i32)],
) -> bool {
    if width <= 0 || height <= 0 || monitors.is_empty() {
        return false;
    }
    let right = x.saturating_add(width);
    let bottom = y.saturating_add(height);
    monitors.iter().any(|&(mx, my, mw, mh)| {
        if mw <= 0 || mh <= 0 {
            return false;
        }
        let m_right = mx.saturating_add(mw);
        let m_bottom = my.saturating_add(mh);
        let overlap_w = right.min(m_right).saturating_sub(x.max(mx));
        let overlap_h = bottom.min(m_bottom).saturating_sub(y.max(my));
        let titlebar_visible = y >= my.saturating_sub(16) && y <= m_bottom.saturating_sub(48);
        overlap_w >= 120 && overlap_h >= 80 && titlebar_visible
    })
}

#[cfg(desktop)]
pub(crate) fn capture_live_window_bounds(app: &tauri::AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    if let Some(wm) = app.try_state::<window_mode::WindowModeState>() {
        if wm.is_borderless_or_locked() {
            return;
        }
    }
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if !window.is_visible().unwrap_or(false) || window.is_minimized().unwrap_or(false) {
        return;
    }
    if window.is_maximized().unwrap_or(false) {
        state.record_maximized_window_state(true);
        return;
    }
    let (Ok(inner), Ok(pos)) = (window.inner_size(), window.outer_position()) else {
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let eff_scale = if scale.is_finite() && scale > 0.1 {
        scale
    } else {
        1.0
    };
    let logical_w = (f64::from(inner.width) / eff_scale).round().max(1.0) as u32;
    let logical_h = (f64::from(inner.height) / eff_scale).round().max(1.0) as u32;
    state.record_normal_window_bounds(logical_w, logical_h, pos.x, pos.y);
}

#[cfg(desktop)]
fn handle_authorized_drop(app: &tauri::AppHandle, paths: &[std::path::PathBuf]) {
    if paths.is_empty() {
        return;
    }
    let token = app
        .try_state::<AppState>()
        .map(|state| state.authorize_targets(paths.to_vec()));
    if let (Some(token), Some(window)) = (token, app.get_webview_window("main")) {
        let _ = window.emit("reed://open-authorized-target", token);
    }
}

fn is_allowed_webview_navigation(url: &tauri::Url) -> bool {
    if url.as_str() == "about:blank" {
        return true;
    }

    match (url.scheme(), url.host_str(), url.port_or_known_default()) {
        ("tauri", Some("localhost"), _) => true,
        ("http", Some("tauri.localhost"), Some(80)) => true,
        ("https", Some("tauri.localhost"), Some(443)) => true,
        #[cfg(debug_assertions)]
        ("http", Some("localhost" | "127.0.0.1"), Some(1420)) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webview_navigation_guard_allows_only_app_origins() {
        assert!(is_allowed_webview_navigation(
            &tauri::Url::parse("http://tauri.localhost/index.html").unwrap()
        ));
        assert!(is_allowed_webview_navigation(
            &tauri::Url::parse("https://tauri.localhost/").unwrap()
        ));
        assert!(is_allowed_webview_navigation(
            &tauri::Url::parse("tauri://localhost/index.html").unwrap()
        ));
        assert!(is_allowed_webview_navigation(
            &tauri::Url::parse("about:blank").unwrap()
        ));
        assert!(!is_allowed_webview_navigation(
            &tauri::Url::parse("https://evil.example/phish").unwrap()
        ));
        assert!(!is_allowed_webview_navigation(
            &tauri::Url::parse("file:///C:/Windows/win.ini").unwrap()
        ));
        assert!(!is_allowed_webview_navigation(
            &tauri::Url::parse("http://mdasset.localhost/pic.png").unwrap()
        ));
    }

    #[test]
    fn window_rect_visibility_checks_monitors_and_titlebar() {
        let monitors = [(0, 0, 1920, 1080), (1920, 0, 1920, 1080)];
        assert!(is_window_rect_visible_on_monitors(
            100, 100, 1280, 820, &monitors
        ));
        assert!(is_window_rect_visible_on_monitors(
            2000, 40, 1280, 820, &monitors
        ));
        // Off-screen after secondary monitor disconnected
        assert!(!is_window_rect_visible_on_monitors(
            2000,
            40,
            1280,
            820,
            &[(0, 0, 1920, 1080)]
        ));
        // Titlebar dragged far above top edge
        assert!(!is_window_rect_visible_on_monitors(
            100, -120, 1280, 820, &monitors
        ));
        // Mostly off-screen horizontally
        assert!(!is_window_rect_visible_on_monitors(
            3780, 100, 1280, 820, &monitors
        ));
    }

    #[test]
    fn resolve_app_data_dir_rejects_error_and_non_directory() {
        let err: Result<std::path::PathBuf, &str> = Err("missing");
        assert!(resolve_app_data_dir(err).is_err());

        assert!(resolve_app_data_dir::<&str>(Ok(std::path::PathBuf::new())).is_err());

        let file = tempfile::NamedTempFile::new().unwrap();
        assert!(resolve_app_data_dir::<&str>(Ok(file.path().to_path_buf())).is_err());

        let dir = tempfile::TempDir::new().unwrap();
        assert_eq!(
            resolve_app_data_dir::<&str>(Ok(dir.path().to_path_buf())).unwrap(),
            dir.path().to_path_buf()
        );
    }

    #[test]
    fn resolve_pane_route_requires_token_for_secondary() {
        assert!(matches!(resolve_pane_route(None), Ok(PaneRoute::Primary)));
        assert!(matches!(
            resolve_pane_route(Some("")),
            Ok(PaneRoute::Primary)
        ));
        assert!(resolve_pane_route(Some("pane=secondary")).is_err());
        assert!(resolve_pane_route(Some("pane=secondary&token=")).is_err());
        assert!(resolve_pane_route(Some("token=abc")).is_err());
        assert!(resolve_pane_route(Some("pane=primary")).is_err());
        assert!(matches!(
            resolve_pane_route(Some("pane=secondary&token=deadbeef")),
            Ok(PaneRoute::Secondary { ref token }) if token == "deadbeef"
        ));
    }
}
