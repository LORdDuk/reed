mod commands;
mod protocol;
mod state;
mod tray;

use tauri::{Emitter, Manager};

use crate::state::{AppState, CloseIntent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            tray::show_and_focus_main_window(app);
            if let Some(target) =
                state::extract_launch_target(&args, Some(std::path::Path::new(&cwd)))
            {
                if let Some(app_state) = app.try_state::<AppState>() {
                    app_state.set_pending_launch_target(target.clone());
                }
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.emit(
                        "reed://open-external-target",
                        reader_core::normalize_display_path(&target),
                    );
                }
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .register_uri_scheme_protocol(reader_core::ASSET_PROTOCOL_SCHEME, |ctx, request| {
            let scope = ctx
                .app_handle()
                .try_state::<AppState>()
                .and_then(|app_state| app_state.get_active_scope());
            protocol::handle_mdasset_request(scope, request.method(), request.uri().path())
        })
        .register_uri_scheme_protocol(reader_core::BOOK_ASSET_PROTOCOL_SCHEME, |ctx, request| {
            let scope = ctx
                .app_handle()
                .try_state::<AppState>()
                .and_then(|app_state| app_state.get_active_scope());
            protocol::handle_bookasset_request(scope, request.method(), request.uri().path())
        })
        .register_uri_scheme_protocol(reader_core::PDF_PROTOCOL_SCHEME, |ctx, request| {
            let scope = ctx
                .app_handle()
                .try_state::<AppState>()
                .and_then(|app_state| app_state.get_active_scope());
            let range_hdr = request
                .headers()
                .get(tauri::http::header::RANGE)
                .and_then(|v| v.to_str().ok());
            let origin_hdr = request
                .headers()
                .get(tauri::http::header::ORIGIN)
                .and_then(|v| v.to_str().ok());
            protocol::handle_pdfdoc_request(
                scope,
                request.method(),
                request.uri().path(),
                range_hdr,
                origin_hdr,
            )
        })
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("reed"));
            let state_file = data_dir.join("reader-state.json");
            let app_state = AppState::new(state_file);
            let launch_args: Vec<String> = std::env::args().collect();
            if let Some(target) = state::extract_launch_target(&launch_args, None) {
                app_state.set_pending_launch_target(target);
            }
            app.manage(app_state);

            match tray::setup_tray(app) {
                Ok(()) => app.state::<AppState>().set_tray_available(true),
                Err(err) => {
                    eprintln!("System tray initialization failed, continuing without tray: {err}");
                    app.state::<AppState>().set_tray_available(false);
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::ThemeChanged(_) => {
                tray::refresh_tray_icon(window.app_handle());
            }
            tauri::WindowEvent::CloseRequested { api, .. } => {
                if let Some(state) = window.app_handle().try_state::<AppState>() {
                    match state.resolve_close_intent() {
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
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap_session,
            commands::open_workspace_target,
            commands::open_sample_workspace,
            commands::read_markdown_file,
            commands::read_document_section,
            commands::open_relative_markdown,
            commands::confirm_relative_markdown,
            commands::open_recent_file,
            commands::save_reading_position,
            commands::set_theme,
            commands::set_reader_preferences,
            commands::set_close_behavior,
            commands::set_raw_html_policy,
            commands::open_external_url,
            commands::hide_to_tray,
            commands::finalize_exit,
            commands::cancel_graceful_exit,
            commands::show_main_window,
        ])
        .run(tauri::generate_context!())
        .expect("error while running reed");
}
