use serde::de::DeserializeOwned;
use tauri::{plugin::PluginApi, AppHandle, Runtime};

#[cfg(target_os = "android")]
use tauri::plugin::PluginHandle;

#[cfg(target_os = "android")]
use crate::models::{
    BrightnessRequest, FetchManifestRequest, FetchManifestResponse, KeepScreenOnRequest,
    OpenUrlRequest, SafListRequest, VolumeKeyPagingRequest,
};
use crate::models::{
    PendingIntentsResponse, ReaderMetrics, SafTreeListing, SystemBarsOptions, TtsCommand,
    TtsVoicesResponse,
};

#[cfg(target_os = "android")]
const PLUGIN_IDENTIFIER: &str = "io.github.lordduk.reed.android";

#[cfg(target_os = "android")]
pub fn init<R: Runtime, C: DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> Result<ReedAndroid<R>, String> {
    let handle = api
        .register_android_plugin(PLUGIN_IDENTIFIER, "ReedAndroidPlugin")
        .map_err(|err| err.to_string())?;
    Ok(ReedAndroid(handle))
}

#[cfg(not(target_os = "android"))]
pub fn init<R: Runtime, C: DeserializeOwned>(
    app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<ReedAndroid<R>, String> {
    Ok(ReedAndroid(app.clone()))
}

#[cfg(target_os = "android")]
#[derive(Debug)]
pub struct ReedAndroid<R: Runtime>(PluginHandle<R>);

#[cfg(target_os = "android")]
impl<R: Runtime> Clone for ReedAndroid<R> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

#[cfg(not(target_os = "android"))]
#[derive(Debug, Clone)]
pub struct ReedAndroid<R: Runtime>(#[allow(dead_code)] AppHandle<R>);

#[cfg(target_os = "android")]
impl<R: Runtime> ReedAndroid<R> {
    pub fn reader_metrics(&self) -> Result<ReaderMetrics, String> {
        self.0
            .run_mobile_plugin("readerMetrics", ())
            .map_err(|err| err.to_string())
    }

    pub fn set_selection_toolbar(&self, visible: bool) -> Result<bool, String> {
        #[derive(serde::Deserialize)]
        struct Status {
            hidden: bool,
        }

        let status: Status = self
            .0
            .run_mobile_plugin(
                "setSelectionToolbar",
                serde_json::json!({ "visible": visible }),
            )
            .map_err(|err| err.to_string())?;
        Ok(status.hidden)
    }

    pub fn set_system_bars(&self, opts: SystemBarsOptions) -> Result<(), String> {
        let _: () = self
            .0
            .run_mobile_plugin("setSystemBars", opts)
            .map_err(|err| err.to_string())?;
        Ok(())
    }

    pub fn set_keep_screen_on(&self, enabled: bool) -> Result<(), String> {
        let _: () = self
            .0
            .run_mobile_plugin("setKeepScreenOn", KeepScreenOnRequest { enabled })
            .map_err(|err| err.to_string())?;
        Ok(())
    }

    pub fn set_screen_brightness(&self, brightness: Option<f32>) -> Result<(), String> {
        let _: () = self
            .0
            .run_mobile_plugin("setScreenBrightness", BrightnessRequest { brightness })
            .map_err(|err| err.to_string())?;
        Ok(())
    }

    pub fn set_volume_key_paging(&self, enabled: bool) -> Result<(), String> {
        let _: () = self
            .0
            .run_mobile_plugin("setVolumeKeyPaging", VolumeKeyPagingRequest { enabled })
            .map_err(|err| err.to_string())?;
        Ok(())
    }

    pub fn tts_get_voices(&self) -> Result<TtsVoicesResponse, String> {
        self.0
            .run_mobile_plugin("ttsGetVoices", ())
            .map_err(|err| err.to_string())
    }

    pub fn tts_command(&self, request: TtsCommand) -> Result<(), String> {
        self.0
            .run_mobile_plugin("ttsCommand", request)
            .map_err(|err| err.to_string())
    }

    pub fn document_display_name(&self, uri: &str) -> Option<String> {
        #[derive(serde::Deserialize)]
        struct DisplayName {
            name: String,
        }
        let result: DisplayName = self
            .0
            .run_mobile_plugin("documentDisplayName", serde_json::json!({ "uri": uri }))
            .ok()?;
        Some(result.name)
    }

    pub fn pick_reader_font(
        &self,
        recover: bool,
    ) -> Result<Option<crate::models::PickedFont>, String> {
        let command = if recover {
            "recoverReaderFont"
        } else {
            "pickReaderFont"
        };
        self.0
            .run_mobile_plugin(command, ())
            .map_err(|err| err.to_string())
    }

    pub fn pick_saf_directory(&self) -> Result<Option<SafTreeListing>, String> {
        let res: Option<SafTreeListing> = self
            .0
            .run_mobile_plugin("pickSafDirectory", ())
            .map_err(|err| err.to_string())?;
        Ok(res.filter(|listing| !listing.tree_uri.trim().is_empty()))
    }

    pub fn list_saf_directory(&self, tree_uri: &str) -> Result<SafTreeListing, String> {
        self.0
            .run_mobile_plugin(
                "listSafDirectory",
                SafListRequest {
                    tree_uri: tree_uri.to_string(),
                },
            )
            .map_err(|err| err.to_string())
    }

    pub fn fetch_update_manifest(&self, url: &str) -> Result<String, String> {
        let res: FetchManifestResponse = self
            .0
            .run_mobile_plugin(
                "fetchUpdateManifest",
                FetchManifestRequest {
                    url: url.to_string(),
                },
            )
            .map_err(|err| err.to_string())?;
        Ok(res.body)
    }

    pub fn consume_pending_intents(&self) -> Result<PendingIntentsResponse, String> {
        self.0
            .run_mobile_plugin("consumePendingIntents", ())
            .map_err(|err| err.to_string())
    }

    pub fn open_external_url(&self, url: &str) -> Result<(), String> {
        let _: () = self
            .0
            .run_mobile_plugin(
                "openExternalUrl",
                OpenUrlRequest {
                    url: url.to_string(),
                },
            )
            .map_err(|err| err.to_string())?;
        Ok(())
    }

    pub fn exit_app(&self) -> Result<(), String> {
        let _: () = self
            .0
            .run_mobile_plugin("exitApp", ())
            .map_err(|err| err.to_string())?;
        Ok(())
    }
}

#[cfg(not(target_os = "android"))]
impl<R: Runtime> ReedAndroid<R> {
    pub fn reader_metrics(&self) -> Result<ReaderMetrics, String> {
        Ok(ReaderMetrics::default())
    }

    pub fn set_selection_toolbar(&self, _visible: bool) -> Result<bool, String> {
        Ok(false)
    }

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

    pub fn tts_command(&self, _request: TtsCommand) -> Result<(), String> {
        Err("Android TTS is unavailable on this platform.".to_string())
    }

    pub fn pick_saf_directory(&self) -> Result<Option<SafTreeListing>, String> {
        Err("Android SAF directory picker is unavailable on this mobile platform.".to_string())
    }

    pub fn list_saf_directory(&self, _tree_uri: &str) -> Result<SafTreeListing, String> {
        Err("Android SAF directory listing is unavailable on this mobile platform.".to_string())
    }

    pub fn fetch_update_manifest(&self, _url: &str) -> Result<String, String> {
        Err("Android manifest fetch is unavailable on this mobile platform.".to_string())
    }

    pub fn consume_pending_intents(&self) -> Result<PendingIntentsResponse, String> {
        Ok(PendingIntentsResponse::default())
    }

    pub fn open_external_url(&self, _url: &str) -> Result<(), String> {
        Err("Android plugin is unavailable on this mobile platform.".to_string())
    }

    pub fn exit_app(&self) -> Result<(), String> {
        Ok(())
    }
}
