mod commands;
mod protocol;
mod state;

use tauri::Manager;

use crate::state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .register_uri_scheme_protocol(reader_core::ASSET_PROTOCOL_SCHEME, |ctx, request| {
            let scope = ctx
                .app_handle()
                .try_state::<AppState>()
                .and_then(|app_state| app_state.get_active_scope());
            protocol::handle_mdasset_request(scope, request.method(), request.uri().path())
        })
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("md-reader"));
            let state_file = data_dir.join("reader-state.json");
            app.manage(AppState::new(state_file));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap_session,
            commands::open_workspace_target,
            commands::open_sample_workspace,
            commands::read_markdown_file,
            commands::open_relative_markdown,
            commands::confirm_relative_markdown,
            commands::open_recent_file,
            commands::save_reading_position,
            commands::set_theme,
            commands::set_reader_preferences,
        ])
        .run(tauri::generate_context!())
        .expect("error while running md-reader");
}
