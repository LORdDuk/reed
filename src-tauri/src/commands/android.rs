#[cfg(mobile)]
use super::run_blocking;
#[cfg(mobile)]
use crate::state::AppState;
use tauri::AppHandle;
#[cfg(mobile)]
use tauri::Manager;
use tauri_plugin_reed_android::{
    PendingIntentsResponse, ReedAndroidExt, SystemBarsOptions, TtsVoiceModel,
};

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
pub fn android_tts_get_voices(app: AppHandle) -> Result<Vec<TtsVoiceModel>, String> {
    app.reed_android().tts_get_voices().map(|r| r.voices)
}

#[tauri::command]
pub fn android_tts_speak(
    text: String,
    rate: f32,
    voice_id: Option<String>,
    utterance_id: String,
    app: AppHandle,
) -> Result<(), String> {
    app.reed_android()
        .tts_speak(&text, rate, voice_id.as_deref(), &utterance_id)
}

#[tauri::command]
pub fn android_tts_stop(app: AppHandle) -> Result<(), String> {
    app.reed_android().tts_stop()
}

#[tauri::command]
pub fn android_consume_pending_intents(app: AppHandle) -> Result<PendingIntentsResponse, String> {
    app.reed_android().consume_pending_intents()
}

#[tauri::command]
pub fn android_exit_app(app: AppHandle) -> Result<(), String> {
    app.reed_android().exit_app()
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
        assert!(empty.uris.is_empty());
        assert_eq!(empty.action, None);

        let full = PendingIntentsResponse {
            uris: vec!["content://com.android.externalstorage.documents/doc/1".to_string()],
            action: Some("view".to_string()),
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
