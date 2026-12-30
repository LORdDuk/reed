#[cfg(desktop)]
use std::future::Future;
#[cfg(desktop)]
use std::path::Path;

use serde::Serialize;
use tauri::AppHandle;
#[cfg(desktop)]
use tauri::{Emitter, Manager};
#[cfg(desktop)]
use tauri_plugin_updater::{Update, UpdaterExt};

#[cfg(desktop)]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(desktop)]
use std::sync::{Arc, Mutex};
#[cfg(desktop)]
use std::time::{Duration, Instant};

#[cfg(desktop)]
use crate::state::AppState;

const RELEASES_LATEST_URL: &str = "https://github.com/LORdDuk/reed/releases/latest";
const RELEASES_TAG_PREFIX: &str = "https://github.com/LORdDuk/reed/releases/tag/";
#[cfg(desktop)]
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
#[cfg(desktop)]
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
#[cfg(desktop)]
const PROGRESS_THROTTLE_BYTES: u64 = 64 * 1024;
#[cfg(desktop)]
const PROGRESS_THROTTLE_INTERVAL: Duration = Duration::from_millis(100);
#[cfg(desktop)]
const MAX_UPDATE_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024;
#[cfg(desktop)]
const MAX_UPDATE_REDIRECTS: usize = 5;
#[cfg(desktop)]
const UPDATE_PROGRESS_EVENT: &str = "reed://update-progress";

#[cfg(desktop)]
fn validate_update_download_url(raw: &str) -> Result<(), String> {
    let parsed =
        tauri::Url::parse(raw.trim()).map_err(|_| "更新包下载地址格式无效。".to_string())?;
    if parsed.scheme() != "https" {
        return Err("更新包下载地址必须使用 HTTPS。".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("更新包下载地址不允许包含用户凭据信息。".to_string());
    }
    if parsed.port().is_some_and(|p| p != 443) {
        return Err("更新包下载地址仅允许标准 HTTPS 443 端口。".to_string());
    }
    let Some(host) = parsed.host_str() else {
        return Err("更新包下载地址缺少主机名。".to_string());
    };
    let host_clean = host.trim_end_matches('.').to_ascii_lowercase();
    let allowed = matches!(
        host_clean.as_str(),
        "github.com"
            | "objects.githubusercontent.com"
            | "github-releases.githubusercontent.com"
            | "release-assets.githubusercontent.com"
    );
    if !allowed {
        return Err(format!("拒绝从非 GitHub 官方域名下载更新包：{host}"));
    }
    Ok(())
}

#[cfg(desktop)]
fn validate_update_redirect_target(url: &str, previous_hops: usize) -> Result<(), String> {
    if previous_hops >= MAX_UPDATE_REDIRECTS {
        return Err(format!(
            "更新包下载重定向次数超过安全上限（最多 {MAX_UPDATE_REDIRECTS} 次）。"
        ));
    }
    validate_update_download_url(url)
}

#[cfg(desktop)]
fn build_update_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        match validate_update_redirect_target(attempt.url().as_str(), attempt.previous().len()) {
            Ok(()) => attempt.follow(),
            Err(msg) => attempt.error(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                msg,
            )),
        }
    })
}

#[cfg(desktop)]
async fn race_download_with_size_guard<F, T, E>(
    download_fut: F,
    oversized: &AtomicBool,
    notify: &tokio::sync::Notify,
) -> Result<Result<T, E>, ()>
where
    F: Future<Output = Result<T, E>>,
{
    let mut download_fut = std::pin::pin!(download_fut);
    let notified = notify.notified();
    let mut notified = std::pin::pin!(notified);
    std::future::poll_fn(|cx| {
        if oversized.load(Ordering::Acquire) || notified.as_mut().poll(cx).is_ready() {
            return std::task::Poll::Ready(Err(()));
        }
        let polled = download_fut.as_mut().poll(cx);
        if oversized.load(Ordering::Acquire) || notified.as_mut().poll(cx).is_ready() {
            return std::task::Poll::Ready(Err(()));
        }
        match polled {
            std::task::Poll::Ready(result) => std::task::Poll::Ready(Ok(result)),
            std::task::Poll::Pending => std::task::Poll::Pending,
        }
    })
    .await
}

/// Distribution type of the currently running executable.
#[cfg_attr(mobile, allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum InstallKind {
    Nsis,
    Portable,
    Dev,
    #[cfg_attr(not(mobile), allow(dead_code))]
    Mobile,
}

pub fn detect_install_kind() -> InstallKind {
    #[cfg(mobile)]
    {
        InstallKind::Mobile
    }
    #[cfg(desktop)]
    {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf));
        match exe_dir {
            Some(dir) => detect_install_kind_in_dir(&dir, cfg!(debug_assertions)),
            None if cfg!(debug_assertions) => InstallKind::Dev,
            None => InstallKind::Portable,
        }
    }
}

#[cfg(desktop)]
fn detect_install_kind_in_dir(exe_dir: &Path, is_debug: bool) -> InstallKind {
    if is_debug {
        return InstallKind::Dev;
    }
    if exe_dir.join("uninstall.exe").is_file() {
        InstallKind::Nsis
    } else {
        InstallKind::Portable
    }
}

#[cfg_attr(mobile, allow(dead_code))]
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum UpdateCheckResponse {
    #[serde(rename_all = "camelCase")]
    Available {
        token: u64,
        current_version: String,
        latest_version: String,
        pub_date: Option<String>,
        notes: Option<String>,
        release_url: String,
        install_kind: InstallKind,
        can_auto_install: bool,
    },
    #[serde(rename_all = "camelCase")]
    UpToDate {
        current_version: String,
        install_kind: InstallKind,
    },
}

#[cfg(desktop)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateProgressEvent {
    token: u64,
    phase: &'static str,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
}

#[cfg(desktop)]
struct PendingUpdate {
    token: u64,
    update: Update,
}

#[cfg(desktop)]
#[derive(Default)]
pub struct UpdaterState {
    next_token: AtomicU64,
    pending: Mutex<Option<PendingUpdate>>,
    installing: Arc<AtomicBool>,
}

#[cfg(mobile)]
#[derive(Default)]
pub struct UpdaterState;

#[cfg(desktop)]
struct InstallingGuard(Arc<AtomicBool>);

#[cfg(desktop)]
impl InstallingGuard {
    fn try_acquire(flag: &Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self(Arc::clone(flag)))
    }
}

#[cfg(desktop)]
impl Drop for InstallingGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn release_version(raw: &str) -> Option<semver::Version> {
    let bare = raw.strip_prefix('v').unwrap_or(raw);
    if bare.len() > 64 {
        return None;
    }
    semver::Version::parse(bare).ok()
}

fn eligible(current: &semver::Version, candidate: &semver::Version) -> bool {
    // Build metadata never changes precedence. Stable installations only
    // follow stable releases, even across major-version boundaries.
    (candidate.pre.is_empty() || !current.pre.is_empty())
        && current.cmp_precedence(candidate).is_lt()
}

fn is_newer_semver(current: &str, candidate: &str) -> bool {
    matches!((release_version(current),release_version(candidate)),
        (Some(current),Some(candidate)) if eligible(&current,&candidate))
}

fn release_url(prefix: &str, version: &str) -> String {
    release_version(version).map_or_else(
        || RELEASES_LATEST_URL.to_string(),
        |v| format!("{RELEASES_TAG_PREFIX}{prefix}v{v}"),
    )
}

#[cfg(desktop)]
fn build_release_url(version: &str) -> String {
    release_url("", version)
}

#[cfg(desktop)]
fn desktop_offer(current: &str, normalized: &str, raw: &serde_json::Value) -> bool {
    // The plugin normalizes all leading 'v' characters. Check the original
    // signed-release descriptor before minting an install token, too.
    let announced = raw
        .get("version")
        .or_else(|| raw.get("name"))
        .and_then(|value| value.as_str());
    announced
        .and_then(release_version)
        .is_some_and(|v| v.to_string() == normalized)
        && is_newer_semver(current, normalized)
}

#[cfg(desktop)]
fn emit_progress(
    app: &AppHandle,
    token: u64,
    phase: &'static str,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.emit(
            UPDATE_PROGRESS_EVENT,
            UpdateProgressEvent {
                token,
                phase,
                downloaded_bytes,
                total_bytes,
            },
        );
    }
}

#[cfg(desktop)]
#[tauri::command]
pub async fn check_for_updates(app: AppHandle) -> Result<UpdateCheckResponse, String> {
    let updater_state = app.state::<UpdaterState>();
    if updater_state.installing.load(Ordering::Acquire) {
        return Err("正在下载或安装更新，请稍候。".to_string());
    }
    let install_kind = detect_install_kind();
    let current_version = current_app_version();

    let updater = app
        .updater_builder()
        .version_comparator(|current, candidate| eligible(&current, &candidate.version))
        .timeout(DOWNLOAD_TIMEOUT)
        .configure_client(|builder| builder.redirect(build_update_redirect_policy()))
        .build()
        .map_err(|err| format!("Failed to initialize updater: {err}"))?;

    let maybe_update = tokio::time::timeout(CHECK_TIMEOUT, updater.check())
        .await
        .map_err(|_| "检查更新超时，请检查网络连接后重试。".to_string())?
        .map_err(|err| format!("Failed to check for updates: {err}"))?;

    if updater_state.installing.load(Ordering::Acquire) {
        return Err("正在下载或安装更新，请稍候。".to_string());
    }

    let Some(update) = maybe_update
        .filter(|update| desktop_offer(&current_version, &update.version, &update.raw_json))
    else {
        if let Ok(mut slot) = updater_state.pending.lock() {
            *slot = None;
        }
        return Ok(UpdateCheckResponse::UpToDate {
            current_version,
            install_kind,
        });
    };

    validate_update_download_url(update.download_url.as_str())?;

    let latest_version = update.version.clone();
    let pub_date = update
        .date
        .map(|d| format!("{:04}-{:02}-{:02}", d.year(), d.month() as u8, d.day()));
    let notes = update
        .body
        .clone()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let release_url = build_release_url(&latest_version);
    let can_auto_install = install_kind == InstallKind::Nsis;

    let token = updater_state
        .next_token
        .fetch_add(1, Ordering::Relaxed)
        .saturating_add(1);

    {
        let mut slot = updater_state
            .pending
            .lock()
            .map_err(|_| "Updater state lock poisoned.".to_string())?;
        if updater_state.installing.load(Ordering::Acquire) {
            return Err("正在下载或安装更新，请稍候。".to_string());
        }
        *slot = Some(PendingUpdate { token, update });
    }

    Ok(UpdateCheckResponse::Available {
        token,
        current_version,
        latest_version,
        pub_date,
        notes,
        release_url,
        install_kind,
        can_auto_install,
    })
}

pub fn current_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[cfg(any(mobile, test))]
fn build_android_release_url(version: &str) -> String {
    release_url("android-", version)
}

#[cfg(any(mobile, test))]
const MOBILE_LATEST_MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/LORdDuk/reed/release-metadata/android-latest.json";
#[cfg(any(mobile, test))]
const MAX_MOBILE_MANIFEST_BYTES: usize = 256 * 1024;

#[cfg(any(mobile, test))]
pub(crate) fn parse_mobile_latest_manifest(
    body: &str,
    current_version: &str,
) -> Result<UpdateCheckResponse, String> {
    if body.len() > MAX_MOBILE_MANIFEST_BYTES {
        return Err("更新清单体积超过安全上限。".to_string());
    }
    #[derive(serde::Deserialize)]
    struct LatestManifest {
        version: String,
        #[serde(default)]
        notes: Option<String>,
        #[serde(default)]
        pub_date: Option<String>,
    }

    let parsed: LatestManifest =
        serde_json::from_str(body).map_err(|err| format!("解析更新清单失败：{err}"))?;
    let latest_version = release_version(&parsed.version)
        .ok_or("更新清单版本号无效")?
        .to_string();
    if !is_newer_semver(current_version, &latest_version) {
        return Ok(UpdateCheckResponse::UpToDate {
            current_version: current_version.to_string(),
            install_kind: InstallKind::Mobile,
        });
    }
    let pub_date = parsed
        .pub_date
        .map(|d| d.chars().take(10).collect::<String>())
        .filter(|s| !s.is_empty());
    let notes = parsed
        .notes
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let release_url = build_android_release_url(&latest_version);
    Ok(UpdateCheckResponse::Available {
        token: 0,
        current_version: current_version.to_string(),
        latest_version,
        pub_date,
        notes,
        release_url,
        install_kind: InstallKind::Mobile,
        can_auto_install: false,
    })
}

#[cfg(mobile)]
#[tauri::command]
pub async fn check_for_updates(app: AppHandle) -> Result<UpdateCheckResponse, String> {
    use tauri_plugin_reed_android::ReedAndroidExt;

    let current_version = current_app_version();
    let app_clone = app.clone();
    let body = tokio::task::spawn_blocking(move || {
        app_clone
            .reed_android()
            .fetch_update_manifest(MOBILE_LATEST_MANIFEST_URL)
    })
    .await
    .map_err(|err| format!("检查更新任务异常中止：{err}"))??;
    parse_mobile_latest_manifest(&body, &current_version)
}

#[cfg(desktop)]
#[tauri::command]
pub async fn install_available_update(token: u64, app: AppHandle) -> Result<(), String> {
    if detect_install_kind() != InstallKind::Nsis {
        return Err(
            "当前为便携版或开发构建，请前往 GitHub Releases 下载最新安装包或便携包。".to_string(),
        );
    }

    let updater_state = app.state::<UpdaterState>();
    let Some(_guard) = InstallingGuard::try_acquire(&updater_state.installing) else {
        return Err("正在下载或安装更新，请稍候。".to_string());
    };

    let pending = {
        let mut slot = updater_state
            .pending
            .lock()
            .map_err(|_| "Updater state lock poisoned.".to_string())?;
        match slot.as_ref() {
            Some(entry) if entry.token == token => slot.take().expect("checked above"),
            _ => {
                return Err("更新信息已过期，请重新检查更新。".to_string());
            }
        }
    };
    validate_update_download_url(pending.update.download_url.as_str())?;

    let progress_app = app.clone();
    let downloaded = Arc::new(AtomicU64::new(0));
    let oversized = Arc::new(AtomicBool::new(false));
    let oversized_notify = Arc::new(tokio::sync::Notify::new());
    let last_emitted_bytes = Mutex::new(0u64);
    let last_emitted_at = Mutex::new(None::<Instant>);
    let total_seen = Arc::new(Mutex::new(None::<u64>));

    let dl_bytes = Arc::clone(&downloaded);
    let dl_oversized = Arc::clone(&oversized);
    let dl_oversized_notify = Arc::clone(&oversized_notify);
    let dl_total = Arc::clone(&total_seen);
    let finish_app = app.clone();
    let finish_bytes = Arc::clone(&downloaded);
    let finish_total = Arc::clone(&total_seen);

    let dl_res = match race_download_with_size_guard(
        pending.update.download(
            move |chunk_len, content_length| {
                let current = dl_bytes
                    .fetch_add(chunk_len as u64, Ordering::Relaxed)
                    .saturating_add(chunk_len as u64);
                if current > MAX_UPDATE_DOWNLOAD_BYTES
                    || content_length.is_some_and(|tot| tot > MAX_UPDATE_DOWNLOAD_BYTES)
                {
                    dl_oversized.store(true, Ordering::Release);
                    dl_oversized_notify.notify_one();
                }
                if let Ok(mut slot) = dl_total.lock() {
                    if content_length.is_some() {
                        *slot = content_length;
                    }
                }
                let should_emit = match (last_emitted_bytes.lock(), last_emitted_at.lock()) {
                    (Ok(mut last_b), Ok(mut last_t)) => {
                        let first = last_t.is_none();
                        let time_elapsed =
                            last_t.is_some_and(|t| t.elapsed() >= PROGRESS_THROTTLE_INTERVAL);
                        let bytes_elapsed =
                            current.saturating_sub(*last_b) >= PROGRESS_THROTTLE_BYTES;
                        let complete = content_length.is_some_and(|tot| current >= tot);
                        if first || time_elapsed || bytes_elapsed || complete {
                            *last_b = current;
                            *last_t = Some(Instant::now());
                            true
                        } else {
                            false
                        }
                    }
                    _ => false,
                };
                if should_emit {
                    emit_progress(&progress_app, token, "downloading", current, content_length);
                }
            },
            move || {
                let final_bytes = finish_bytes.load(Ordering::Relaxed);
                let final_total = finish_total.lock().ok().and_then(|g| *g);
                emit_progress(&finish_app, token, "downloading", final_bytes, final_total);
            },
        ),
        &oversized,
        &oversized_notify,
    )
    .await
    {
        Ok(result) => result,
        Err(()) => {
            return Err("更新包体积超过安全上限（128 MiB），已取消安装。".to_string());
        }
    };

    let bytes = match dl_res {
        Ok(bytes) => {
            if oversized.load(Ordering::Acquire) || bytes.len() as u64 > MAX_UPDATE_DOWNLOAD_BYTES {
                return Err("更新包体积超过安全上限（128 MiB），已取消安装。".to_string());
            }
            bytes
        }
        Err(err) => {
            // Keep pending update retryable if a newer check has not replaced it.
            if let Ok(mut slot) = updater_state.pending.lock() {
                if slot.is_none() {
                    *slot = Some(pending);
                }
            }
            return Err(format!("下载或校验更新包失败：{err}"));
        }
    };

    let total_len = total_seen
        .lock()
        .ok()
        .and_then(|g| *g)
        .unwrap_or(bytes.len() as u64);
    emit_progress(
        &app,
        token,
        "installing",
        bytes.len() as u64,
        Some(total_len),
    );

    let app_state = app.state::<AppState>();
    app_state.allow_immediate_exit();

    let update_to_install = pending.update;
    let install_res = tokio::task::spawn_blocking(move || update_to_install.install(bytes))
        .await
        .map_err(|err| format!("安装任务异常中止：{err}"))
        .and_then(|r| r.map_err(|err| format!("启动更新安装器失败：{err}")));
    if let Err(err) = install_res {
        app_state.reset_allow_exit();
        return Err(err);
    }

    Ok(())
}

#[cfg(mobile)]
#[tauri::command]
pub async fn install_available_update(_token: u64, _app: AppHandle) -> Result<(), String> {
    Err("移动端暂不支持应用内自动更新，请通过发布页下载新版 APK。".to_string())
}

#[cfg(desktop)]
#[tauri::command]
pub fn reset_update_exit_guard(state: tauri::State<'_, AppState>) {
    state.reset_allow_exit();
}

#[cfg(mobile)]
#[tauri::command]
pub fn reset_update_exit_guard() {}

#[cfg(all(test, desktop))]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn detect_install_kind_distinguishes_dev_nsis_and_portable() {
        let temp = TempDir::new().unwrap();
        assert_eq!(
            detect_install_kind_in_dir(temp.path(), true),
            InstallKind::Dev
        );
        assert_eq!(
            detect_install_kind_in_dir(temp.path(), false),
            InstallKind::Portable
        );

        fs::write(temp.path().join("uninstall.exe"), b"stub").unwrap();
        assert_eq!(
            detect_install_kind_in_dir(temp.path(), false),
            InstallKind::Nsis
        );
        assert_eq!(
            detect_install_kind_in_dir(temp.path(), true),
            InstallKind::Dev
        );
    }

    #[test]
    fn build_release_url_sanitizes_versions() {
        assert_eq!(
            build_release_url("0.6.3"),
            "https://github.com/LORdDuk/reed/releases/tag/v0.6.3"
        );
        assert_eq!(
            build_release_url("v0.7.0-beta.1"),
            "https://github.com/LORdDuk/reed/releases/tag/v0.7.0-beta.1"
        );
        assert_eq!(
            build_release_url("0.6.3/../../evil"),
            "https://github.com/LORdDuk/reed/releases/latest"
        );
        assert_eq!(
            build_release_url(""),
            "https://github.com/LORdDuk/reed/releases/latest"
        );
        assert_eq!(
            build_release_url("0.6.3?foo=bar"),
            "https://github.com/LORdDuk/reed/releases/latest"
        );
    }

    #[test]
    fn validate_update_download_url_allows_only_github_https() {
        assert!(validate_update_download_url(
            "https://github.com/LORdDuk/reed/releases/download/v1.3.0/Reed_1.3.0_x64-setup.exe"
        )
        .is_ok());
        assert!(validate_update_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset/123"
        )
        .is_ok());
        assert!(
            validate_update_download_url("http://github.com/LORdDuk/reed/releases/a.exe").is_err()
        );
        assert!(validate_update_download_url("https://evil.example/Reed.exe").is_err());
    }

    #[test]
    fn validate_update_redirect_target_enforces_hosts_and_hop_limit() {
        let ok_url = "https://objects.githubusercontent.com/github-production-release-asset/123";
        assert!(validate_update_redirect_target(ok_url, 0).is_ok());
        assert!(validate_update_redirect_target(ok_url, 4).is_ok());
        assert!(validate_update_redirect_target(ok_url, 5).is_err());
        assert!(validate_update_redirect_target(
            "http://github.com/LORdDuk/reed/releases/a.exe",
            0
        )
        .is_err());
        assert!(validate_update_redirect_target("https://evil.example/Reed.exe", 0).is_err());
    }

    #[test]
    fn race_download_with_size_guard_aborts_pending_download_immediately() {
        use std::pin::Pin;
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

        static VTABLE: RawWakerVTable = RawWakerVTable::new(
            |_| RawWaker::new(std::ptr::null(), &VTABLE),
            |_| {},
            |_| {},
            |_| {},
        );
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);

        struct PendingDownload {
            dropped: Arc<AtomicBool>,
        }
        impl Drop for PendingDownload {
            fn drop(&mut self) {
                self.dropped.store(true, Ordering::Release);
            }
        }
        impl Future for PendingDownload {
            type Output = Result<Vec<u8>, String>;
            fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Self::Output> {
                Poll::Pending
            }
        }

        let dropped = Arc::new(AtomicBool::new(false));
        let oversized = AtomicBool::new(false);
        let notify = tokio::sync::Notify::new();
        let mut guard = Box::pin(race_download_with_size_guard(
            PendingDownload {
                dropped: Arc::clone(&dropped),
            },
            &oversized,
            &notify,
        ));

        assert!(matches!(guard.as_mut().poll(&mut cx), Poll::Pending));
        assert!(!dropped.load(Ordering::Acquire));

        oversized.store(true, Ordering::Release);
        notify.notify_one();
        assert!(matches!(guard.as_mut().poll(&mut cx), Poll::Ready(Err(()))));

        drop(guard);
        assert!(dropped.load(Ordering::Acquire));
    }

    #[test]
    fn validate_update_download_url_rejects_userinfo_and_non_443_ports() {
        assert!(validate_update_download_url(
            "https://github.com/LORdDuk/reed/releases/download/v1.9.0/Reed_1.9.0_x64-setup.exe"
        )
        .is_ok());
        assert!(validate_update_download_url(
            "https://github.com:443/LORdDuk/reed/releases/download/v1.9.0/Reed_1.9.0_x64-setup.exe"
        )
        .is_ok());
        assert!(validate_update_download_url(
            "https://github.com:8443/LORdDuk/reed/releases/download/v1.9.0/Reed_1.9.0_x64-setup.exe"
        )
        .is_err());
        assert!(validate_update_download_url(
            "https://user:pass@github.com/LORdDuk/reed/releases/download/v1.9.0/Reed_1.9.0_x64-setup.exe"
        )
        .is_err());
        assert!(
            validate_update_download_url("https://evil.example/Reed_1.9.0_x64-setup.exe").is_err()
        );
    }

    #[test]
    fn both_channels_share_release_syntax_and_precedence() {
        for invalid in [
            "",
            "vv2.0.0",
            " 2.0.0",
            "02.0.0",
            "2.00.0",
            "2.0.01",
            "2.1",
            "2.0.0-alpha.01",
            "2.0.0+",
            "3.0.0-alpha..2",
            "2.0.0++sha",
            "3.0.0-",
            "2.0.0/",
            "2.0.0-测试",
        ] {
            assert!(release_version(invalid).is_none(), "{invalid}");
            let raw = serde_json::json!({"version":invalid});
            assert!(parse_mobile_latest_manifest(&raw.to_string(), "1.0.0").is_err());
            #[cfg(desktop)]
            assert!(!desktop_offer("1.0.0", "2.0.0", &raw));
        }
        for (current, announced, expected) in [
            ("2.0.0", "3.0.0-beta.9", false),
            ("2.0.0+1", "v2.0.0+20", false),
            ("2.0.0-rc.2", "2.0.0-rc.10", true),
            ("2.0.0-rc.1", "2.0.0", true),
            ("2.0.0", "v2.1.0+release.4", true),
            ("2.1.0", "2.0.99", false),
        ] {
            let raw = serde_json::json!({"version":announced});
            let mobile = parse_mobile_latest_manifest(&raw.to_string(), current).unwrap();
            assert_eq!(
                matches!(mobile, UpdateCheckResponse::Available { .. }),
                expected
            );
            #[cfg(desktop)]
            assert_eq!(
                desktop_offer(current, announced.trim_start_matches('v'), &raw),
                expected
            );
        }
    }

    #[test]
    fn mobile_latest_manifest_detects_newer_semver_and_builds_url() {
        assert!(is_newer_semver("1.8.1", "1.9.0"));
        assert!(is_newer_semver("1.9.0", "v2.0.0"));
        assert!(is_newer_semver("1.9.0-beta.1", "1.9.0"));
        assert!(is_newer_semver("1.0.0-alpha.1", "1.0.0-alpha.2"));
        assert!(!is_newer_semver("1.0.0", "1.1.0-beta.1"));
        assert!(!is_newer_semver("1.9.0", "1.9.0"));
        assert!(!is_newer_semver("1.9.0", "1.8.9"));

        let json = r#"{
            "version": "1.1.0",
            "notes": "Android 客户端升级",
            "pub_date": "2026-12-26T04:00:00Z"
        }"#;
        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(current_app_version(), manifest["version"].as_str().unwrap());
        assert!(is_newer_semver("1.2.2", &current_app_version()));
        let res = parse_mobile_latest_manifest(json, "1.0.0").unwrap();
        match res {
            UpdateCheckResponse::Available {
                latest_version,
                pub_date,
                notes,
                release_url,
                install_kind,
                can_auto_install,
                ..
            } => {
                assert_eq!(latest_version, "1.1.0");
                assert_eq!(pub_date.as_deref(), Some("2026-12-26"));
                assert_eq!(notes.as_deref(), Some("Android 客户端升级"));
                assert_eq!(
                    release_url,
                    "https://github.com/LORdDuk/reed/releases/tag/android-v1.1.0"
                );
                assert_eq!(install_kind, InstallKind::Mobile);
                assert!(!can_auto_install);
            }
            UpdateCheckResponse::UpToDate { .. } => panic!("expected available update"),
        }
        let oversized = "x".repeat(MAX_MOBILE_MANIFEST_BYTES + 1);
        assert!(parse_mobile_latest_manifest(&oversized, "1.0.0").is_err());
        assert!(MOBILE_LATEST_MANIFEST_URL.starts_with("https://raw.githubusercontent.com/"));
    }
}
