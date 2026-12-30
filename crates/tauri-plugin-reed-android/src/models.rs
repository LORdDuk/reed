use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderMetrics {
    pub width: u32,
    pub back_left: u32,
    pub back_right: u32,
    pub battery: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemBarsOptions {
    pub immersive: bool,
    pub dark_icons: bool,
    pub status_bar_color: String,
    pub nav_bar_color: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeepScreenOnRequest {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenUrlRequest {
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PendingIntentsResponse {
    pub items: Vec<ReaderIntent>,
    pub overflow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReaderIntent {
    pub action: String,
    pub uris: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrightnessRequest {
    pub brightness: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeKeyPagingRequest {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsVoiceModel {
    #[serde(rename = "voiceURI")]
    pub voice_uri: String,
    pub name: String,
    pub lang: String,
    pub default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsVoicesResponse {
    #[serde(default)]
    pub voices: Vec<TtsVoiceModel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsCommand {
    pub session_id: String,
    pub action: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub blocks: Vec<String>,
    #[serde(default)]
    pub boundaries: Vec<usize>,
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub rate: f32,
    #[serde(default)]
    pub voice_id: String,
    #[serde(default)]
    pub sleep: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafTreeEntry {
    pub uri: String,
    pub relative_path: String,
    #[serde(default)]
    pub size: Option<u64>,
    pub last_modified: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafTreeListing {
    #[serde(default)]
    pub tree_uri: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub entries: Vec<SafTreeEntry>,
    #[serde(default)]
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafListRequest {
    pub tree_uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchManifestRequest {
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchManifestResponse {
    pub body: String,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub struct EmptyResponse {}

#[derive(serde::Deserialize)]
pub struct PickedFont {
    pub uri: String,
    pub name: String,
}
