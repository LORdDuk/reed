mod commands;
mod mobile_io;
mod pdf_export;
mod protocol;
mod state;
#[cfg(desktop)]
mod tray;
mod updater;
#[cfg(desktop)]
mod watcher;
mod window_mode;

use tauri::Manager;
#[cfg(desktop)]
use tauri::Emitter;

use crate::state::AppState;
#[cfg(desktop)]
use crate::state::CloseIntent;

fn resolve_pane_route(query: Option<&str>) -> Result<bool, ()> {
    let Some(q) = query else {
        return Ok(false);
    };
    if q.is_empty() {
        return Ok(false);
    }
    let mut pane_secondary: Option<bool> = None;
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        if let Some((k, v)) = pair.split_once('=') {
            if k == "pane" {
                if v == "secondary" {
                    if pane_secondary == Some(false) {
                        return Err(());
                    }
                    pane_secondary = Some(true);
                } else {
                    return Err(());
                }
            }
        } else if pair == "pane" {
            return Err(());
        }
    }
    Ok(pane_secondary.unwrap_or(false))
}

fn forbidden_pane_response() -> tauri::http::Response<Vec<u8>> {
    tauri::http::Response::builder()
        .status(tauri::http::StatusCode::FORBIDDEN)
        .header(tauri::http::header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(tauri::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(b"Invalid pane routing parameter".to_vec())
        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            let _ = window_mode::unlock_if_window_locked(app);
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
        .register_asynchronous_uri_scheme_protocol(
            reader_core::ASSET_PROTOCOL_SCHEME,
            |ctx, request, responder| {
                let is_secondary = match resolve_pane_route(request.uri().query()) {
                    Ok(v) => v,
                    Err(()) => {
                        responder.respond(forbidden_pane_response());
                        return;
                    }
                };
                let scope = ctx
                    .app_handle()
                    .try_state::<AppState>()
                    .and_then(|app_state| {
                        if is_secondary {
                            app_state.get_secondary_mdasset_scope()
                        } else {
                            app_state.get_active_mdasset_scope()
                        }
                    });
                let method = request.method().clone();
                let uri_path = request.uri().path().to_string();
                tauri::async_runtime::spawn_blocking(move || {
                    let response = protocol::handle_mdasset_request(scope, &method, &uri_path);
                    responder.respond(response);
                });
            },
        )
        .register_asynchronous_uri_scheme_protocol(
            reader_core::BOOK_ASSET_PROTOCOL_SCHEME,
            |ctx, request, responder| {
                let is_secondary = match resolve_pane_route(request.uri().query()) {
                    Ok(v) => v,
                    Err(()) => {
                        responder.respond(forbidden_pane_response());
                        return;
                    }
                };
                let scope = ctx
                    .app_handle()
                    .try_state::<AppState>()
                    .and_then(|app_state| {
                        if is_secondary {
                            app_state.get_secondary_scope()
                        } else {
                            app_state.get_active_scope()
                        }
                    });
                let method = request.method().clone();
                let uri_path = request.uri().path().to_string();
                tauri::async_runtime::spawn_blocking(move || {
                    let response = protocol::handle_bookasset_request(scope, &method, &uri_path);
                    responder.respond(response);
                });
            },
        )
        .register_asynchronous_uri_scheme_protocol(
            reader_core::PDF_PROTOCOL_SCHEME,
            |ctx, request, responder| {
                let is_secondary = match resolve_pane_route(request.uri().query()) {
                    Ok(v) => v,
                    Err(()) => {
                        responder.respond(forbidden_pane_response());
                        return;
                    }
                };
                let scope = ctx
                    .app_handle()
                    .try_state::<AppState>()
                    .and_then(|app_state| {
                        if is_secondary {
                            app_state.get_secondary_scope()
                        } else {
                            app_state.get_active_scope()
                        }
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
                    let origin_ref =
                        origin_hdr.as_ref().map(|res| res.as_deref().map_err(|_| ()));
                    let response = protocol::handle_pdfdoc_request_checked(
                        scope, &method, &uri_path, range_ref, origin_ref,
                    );
                    responder.respond(response);
                });
            },
        )
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("reed"));
            let state_file = data_dir.join("reader-state.json");
            let app_state = AppState::new(state_file);
            let initial_window_prefs = app_state
                .session
                .lock()
                .map(|guard| guard.store.state().window_preferences.clone())
                .unwrap_or_default();
            #[cfg(desktop)]
            {
                let launch_args: Vec<String> = std::env::args().collect();
                if let Some(target) = state::extract_launch_target(&launch_args, None) {
                    app_state.set_pending_launch_target(target);
                }
            }
            #[cfg(mobile)]
            app_state.set_tray_available(false);
            app.manage(app_state);
            app.manage(window_mode::WindowModeState::from_persisted(
                initial_window_prefs,
            ));
            app.manage(updater::UpdaterState::default());
            #[cfg(desktop)]
            app.manage(watcher::WorkspaceWatcherState::default());

            #[cfg(desktop)]
            tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .title("留白 · Reed")
            .inner_size(1280.0, 820.0)
            .min_inner_size(840.0, 560.0)
            .decorations(false)
            .transparent(true)
            .shadow(true)
            .on_navigation(is_allowed_webview_navigation)
            .on_new_window(|_url, _features| tauri::webview::NewWindowResponse::Deny)
            .build()?;

            #[cfg(desktop)]
            {
                window_mode::apply_initial_window_state(app.handle());
                app.state::<window_mode::WindowModeState>()
                    .start_global_hotkey(app.handle().clone());
            }

            #[cfg(mobile)]
            tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .on_navigation(is_allowed_webview_navigation)
            .build()?;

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
    let builder = builder
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::ThemeChanged(_) => {
                tray::refresh_tray_icon(window.app_handle());
            }
            tauri::WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if window.label() == "main" {
                    if let Some(wm) = window.app_handle().try_state::<window_mode::WindowModeState>()
                    {
                        wm.set_scale_factor(*scale_factor);
                    }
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
            commands::read_secondary_document,
            commands::clear_secondary_document,
            commands::refresh_active_document,
            commands::refresh_active_workspace,
            commands::search_workspace,
            commands::list_annotations,
            commands::create_annotation,
            commands::update_annotation,
            commands::delete_annotation,
            commands::export_annotations_markdown,
            commands::save_annotations_markdown,
            commands::pick_pdf_export_target,
            commands::export_authorized_pdf,
            commands::close_workspace_root,
            commands::remove_recent_file,
            commands::prune_missing_recent_files,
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
            commands::set_auto_check_updates,
            commands::open_external_url,
            updater::check_for_updates,
            updater::install_available_update,
            updater::reset_update_exit_guard,
            commands::hide_to_tray,
            commands::ack_close_event,
            commands::finalize_exit,
            commands::cancel_graceful_exit,
            commands::show_main_window,
        ])
        .build(tauri::generate_context!())
        .expect("error while building reed")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(wm) = app_handle.try_state::<window_mode::WindowModeState>() {
                    wm.shutdown();
                }
            }
        });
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
}
