use tauri::{
    plugin::{Builder, TauriPlugin},
    Manager, Runtime,
};

#[cfg(desktop)]
mod desktop;
#[cfg(mobile)]
mod mobile;
pub mod models;

#[cfg(desktop)]
use desktop as platform;
#[cfg(mobile)]
use mobile as platform;

pub use models::{
    BrightnessRequest, EmptyResponse, FetchManifestRequest, FetchManifestResponse,
    KeepScreenOnRequest, OpenUrlRequest, PendingIntentsResponse, ReaderMetrics, SafListRequest,
    SafTreeEntry, SafTreeListing, SystemBarsOptions, TtsCommand, TtsVoiceModel, TtsVoicesResponse,
    VolumeKeyPagingRequest,
};
pub use platform::ReedAndroid;

/// Extensions to `tauri::App`, `tauri::AppHandle`, and `tauri::Window` to access Reed Android APIs.
pub trait ReedAndroidExt<R: Runtime> {
    fn reed_android(&self) -> &ReedAndroid<R>;
}

impl<R: Runtime, T: Manager<R>> ReedAndroidExt<R> for T {
    fn reed_android(&self) -> &ReedAndroid<R> {
        self.state::<ReedAndroid<R>>().inner()
    }
}

/// Initializes the Reed Android native integration plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("reed-android")
        .setup(|app, api| {
            let reed_android = platform::init(app, api)
                .map_err(|err| -> Box<dyn std::error::Error> { err.into() })?;
            app.manage(reed_android);
            Ok(())
        })
        .build()
}
