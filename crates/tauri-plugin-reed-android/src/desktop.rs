use serde::de::DeserializeOwned;
use tauri::{plugin::PluginApi, AppHandle, Runtime};

use crate::models::{PendingIntentsResponse, SafTreeListing, SystemBarsOptions, TtsVoicesResponse};

pub fn init<R: Runtime, C: DeserializeOwned>(
    app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<ReedAndroid<R>, String> {
    Ok(ReedAndroid(app.clone()))
}

#[derive(Debug, Clone)]
pub struct ReedAndroid<R: Runtime>(#[allow(dead_code)] AppHandle<R>);

impl<R: Runtime> ReedAndroid<R> {
    pub fn set_system_bars(&self, _opts: SystemBarsOptions) -> Result<(), String> {
        Ok(())
    }

    pub fn set_keep_screen_on(&self, _enabled: bool) -> Result<(), String> {
        Ok(())
    }

    pub fn set_screen_brightness(&self, _brightness: Option<f32>) -> Result<(), String> {
        Ok(())
    }

    pub fn set_volume_key_paging(&self, _enabled: bool) -> Result<(), String> {
        Ok(())
    }

    pub fn tts_get_voices(&self) -> Result<TtsVoicesResponse, String> {
        Ok(TtsVoicesResponse::default())
    }

    pub fn tts_speak(
        &self,
        _text: &str,
        _rate: f32,
        _voice_id: Option<&str>,
        _utterance_id: &str,
    ) -> Result<(), String> {
        Err("Android TTS is unavailable on desktop.".to_string())
    }

    pub fn tts_stop(&self) -> Result<(), String> {
        Ok(())
    }

    pub fn pick_saf_directory(&self) -> Result<Option<SafTreeListing>, String> {
        Err("Android SAF directory picker is unavailable on desktop.".to_string())
    }

    pub fn list_saf_directory(&self, _tree_uri: &str) -> Result<SafTreeListing, String> {
        Err("Android SAF directory listing is unavailable on desktop.".to_string())
    }

    pub fn fetch_update_manifest(&self, _url: &str) -> Result<String, String> {
        Err("Android manifest fetch is unavailable on desktop.".to_string())
    }

    pub fn consume_pending_intents(&self) -> Result<PendingIntentsResponse, String> {
        Ok(PendingIntentsResponse::default())
    }

    pub fn open_external_url(&self, _url: &str) -> Result<(), String> {
        Err("Android plugin is unavailable on desktop.".to_string())
    }

    pub fn exit_app(&self) -> Result<(), String> {
        Ok(())
    }
}
