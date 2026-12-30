#[cfg(mobile)]
use super::run_blocking;
#[cfg(mobile)]
use crate::state::AppState;
use tauri::AppHandle;
#[cfg(mobile)]
use tauri::Manager;
use tauri_plugin_reed_android::{
    PendingIntentsResponse, ReaderMetrics, ReedAndroidExt, SystemBarsOptions, TtsCommand,
    TtsVoiceModel,
};

#[tauri::command]
pub async fn android_set_selection_toolbar(visible: bool, app: AppHandle) -> Result<bool, String> {
    super::run_blocking(move || app.reed_android().set_selection_toolbar(visible)).await
}

#[tauri::command]
pub async fn android_reader_metrics(app: AppHandle) -> Result<ReaderMetrics, String> {
    super::run_blocking(move || app.reed_android().reader_metrics()).await
}

#[tauri::command]
pub fn android_set_system_bars(options: SystemBarsOptions, app: AppHandle) -> Result<(), String> {
    app.reed_android().set_system_bars(options)
}

#[tauri::command]
pub fn android_set_keep_screen_on(enabled: bool, app: AppHandle) -> Result<(), String> {
    app.reed_android().set_keep_screen_on(enabled)
}

#[tauri::command]
pub fn android_set_screen_brightness(
    brightness: Option<f32>,
    app: AppHandle,
) -> Result<(), String> {
    app.reed_android().set_screen_brightness(brightness)
}

#[tauri::command]
pub fn android_set_volume_key_paging(enabled: bool, app: AppHandle) -> Result<(), String> {
    app.reed_android().set_volume_key_paging(enabled)
}

#[tauri::command]
pub async fn android_tts_get_voices(app: AppHandle) -> Result<Vec<TtsVoiceModel>, String> {
    super::run_blocking(move || app.reed_android().tts_get_voices().map(|r| r.voices)).await
}

#[tauri::command]
pub async fn android_tts_command(request: TtsCommand, app: AppHandle) -> Result<(), String> {
    if request.session_id.is_empty() || request.session_id.len() > 96 {
        return Err("无效的听书会话".into());
    }
    if request.action == "start"
        && (request.blocks.is_empty()
            || request.index >= request.blocks.len()
            || request.blocks.len() > 100_000
            || request.blocks.iter().map(String::len).sum::<usize>() > 12 * 1024 * 1024
            || request.boundaries.len() > request.blocks.len())
    {
        return Err("本章正文过长或不可用，无法启动后台听书。".into());
    }
    super::run_blocking(move || app.reed_android().tts_command(request)).await
}

#[tauri::command]
pub async fn android_consume_pending_intents(
    app: AppHandle,
) -> Result<PendingIntentsResponse, String> {
    super::run_blocking(move || app.reed_android().consume_pending_intents()).await
}

#[tauri::command]
pub async fn android_exit_app(app: AppHandle) -> Result<(), String> {
    super::run_blocking(move || {
        app.reed_android().exit_app()?;
        #[cfg(mobile)]
        {
            let reader = app.state::<AppState>();
            reader.stop_searches(false);
            reader.cancel_backlinks_jobs();
            app.state::<super::sources::SourceState>()
                .stop_requests(false);
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn import_incoming_content_uris(
    uris: Vec<String>,
    mode: Option<super::OpenTargetMode>,
    app: AppHandle,
) -> Result<Option<u64>, String> {
    #[cfg(mobile)]
    {
        let app_clone = app.clone();
        let paths = run_blocking(move || {
            crate::mobile_io::import_content_uri_strings(
                &app_clone,
                uris,
                mode != Some(super::OpenTargetMode::Browse),
            )
        })
        .await?;
        if paths.is_empty() {
            return Ok(None);
        }
        let state = app.state::<AppState>();
        Ok(Some(state.authorize_targets(paths)))
    }
    #[cfg(desktop)]
    {
        let _ = (uris, mode, app);
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_intents_preserve_each_action_and_its_uri_group() {
        let batch = serde_json::json!({
            "items": [
                {"action": "view", "uris": ["content://p/1"]},
                {"action": "send_multiple", "uris": ["content://p/2", "content://p/3"]},
                {"action": "recent", "uris": []}
            ],
            "overflow": true
        });
        let parsed: PendingIntentsResponse = serde_json::from_value(batch.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), batch);
    }

    #[test]
    fn system_bars_options_serde_round_trip() {
        let opts = SystemBarsOptions {
            immersive: true,
            dark_icons: false,
            status_bar_color: "#0b0b0c".to_string(),
            nav_bar_color: "#0b0b0c".to_string(),
        };
        let json = serde_json::to_string(&opts).expect("serialize SystemBarsOptions");
        assert!(json.contains("\"darkIcons\":false"));
        assert!(json.contains("\"statusBarColor\":\"#0b0b0c\""));
        let decoded: SystemBarsOptions =
            serde_json::from_str(&json).expect("deserialize SystemBarsOptions");
        assert_eq!(decoded, opts);
    }

    #[test]
    fn pending_intents_response_defaults_and_round_trips() {
        let empty: PendingIntentsResponse =
            serde_json::from_str("{}").expect("deserialize empty pending intents");
        assert!(empty.items.is_empty());
        assert!(!empty.overflow);

        let full = PendingIntentsResponse {
            items: vec![tauri_plugin_reed_android::models::ReaderIntent {
                uris: vec!["content://com.android.externalstorage.documents/doc/1".to_string()],
                action: "view".to_string(),
            }],
            overflow: false,
        };
        let json = serde_json::to_string(&full).expect("serialize PendingIntentsResponse");
        let decoded: PendingIntentsResponse =
            serde_json::from_str(&json).expect("deserialize PendingIntentsResponse");
        assert_eq!(decoded, full);
    }

    #[test]
    fn unit_deserializes_from_android_null_resolve() {
        serde_json::from_str::<()>("null").expect("null resolves to unit");
    }
}
