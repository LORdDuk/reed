use std::path::{Path, PathBuf};

use reader_core::{
    canonical_display_path, contains_file, inspect_relative_markdown, is_unc_path,
    normalize_display_path, open_target, paths_equal, read_document_in_scope_at_section,
    CloseBehavior, RawHtmlPolicy, ReaderPreferences, ReadingPosition, RecentEntry,
    RelativeMarkdownResolution, RenderedDocument, ThemeMode, WorkspaceKind, WorkspaceScope,
    WorkspaceSnapshot, WorkspaceTarget,
};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::state::{
    resolve_samples_dir, ActiveScopeSnapshot, ActiveWorkspace, AppState, PendingRelativeLink,
    RequestStamp,
};

const STALE_REQUEST_ERR: &str = "Superseded by a newer navigation request.";

async fn run_blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|err| format!("Background task failed: {err}"))?
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapPayload {
    pub session_epoch: u64,
    pub theme: ThemeMode,
    pub preferences: ReaderPreferences,
    pub close_behavior: CloseBehavior,
    pub raw_html_policy: RawHtmlPolicy,
    pub auto_check_updates: bool,
    pub app_version: String,
    pub install_kind: crate::updater::InstallKind,
    pub tray_available: bool,
    pub recent_files: Vec<RecentEntry>,
    pub workspace: Option<WorkspaceSnapshot>,
    pub active_document: Option<RenderedDocument>,
    pub active_position: Option<ReadingPosition>,
    pub samples_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed_launch_token: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenTargetResponse {
    pub workspace: WorkspaceSnapshot,
    pub document: Option<RenderedDocument>,
    pub position: Option<ReadingPosition>,
    pub recent_files: Vec<RecentEntry>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadFileResponse {
    pub document: RenderedDocument,
    pub position: Option<ReadingPosition>,
    pub recent_files: Vec<RecentEntry>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum RelativeOpenResponse {
    #[serde(rename_all = "camelCase")]
    Opened {
        document: RenderedDocument,
        position: Option<ReadingPosition>,
        recent_files: Vec<RecentEntry>,
        fragment: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    RequiresConfirmation {
        token: u64,
        target_path: String,
        target_file_name: String,
        suggested_folder: String,
        suggested_folder_name: String,
        fragment: Option<String>,
        single_file_mode: bool,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmRelativeResponse {
    pub workspace: WorkspaceSnapshot,
    pub document: Option<RenderedDocument>,
    pub position: Option<ReadingPosition>,
    pub recent_files: Vec<RecentEntry>,
    pub fragment: Option<String>,
}

#[tauri::command]
pub async fn bootstrap_session(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BootstrapPayload, String> {
    let stamp = state.begin_new_session();
    state.mark_webview_ready();
    let samples_dir = resolve_samples_dir(&app);
    run_blocking(move || {
        let state = app.state::<AppState>();
        bootstrap_session_with_stamp(samples_dir, stamp, &state)
    })
    .await
}

#[cfg(test)]
pub(crate) fn bootstrap_session_with_samples(
    samples_dir: Option<PathBuf>,
    state: &AppState,
) -> Result<BootstrapPayload, String> {
    let stamp = state.begin_new_session();
    state.mark_webview_ready();
    bootstrap_session_with_stamp(samples_dir, stamp, state)
}

pub(crate) fn bootstrap_session_with_stamp(
    samples_dir: Option<PathBuf>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<BootstrapPayload, String> {
    let samples_available = samples_dir.is_some();
    let app_version = env!("CARGO_PKG_VERSION").to_string();
    let install_kind = crate::updater::detect_install_kind();

    let (
        theme,
        preferences,
        close_behavior,
        raw_html_policy,
        auto_check_updates,
        last_target,
        last_active_file,
        recent_files,
    ) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let s = session.store.state();
        (
            s.theme,
            s.preferences,
            s.close_behavior,
            s.raw_html_policy,
            s.auto_check_updates,
            s.last_target.clone(),
            s.last_active_file.clone(),
            s.recent_files.clone(),
        )
    };
    let tray_available = state.is_tray_available();

    let pending_launch = state.take_pending_launch_target();
    let consumed_launch_token = pending_launch.as_ref().and_then(|p| p.authorized_token);
    let launch_target = pending_launch.map(|p| p.path);

    let restored_target = last_target
        .filter(|target| {
            let p = Path::new(&target.path);
            !is_unc_path(p) && p.exists()
        })
        .map(|target| PathBuf::from(&target.path));

    let candidates: Vec<(PathBuf, Option<&str>)> = [
        launch_target.map(|p| (p, last_active_file.as_deref())),
        restored_target.map(|p| (p, last_active_file.as_deref())),
        samples_dir.map(|p| (p, None)),
    ]
    .into_iter()
    .flatten()
    .collect();

    let mut bootstrap_error: Option<String> = None;
    for (path, preferred) in candidates {
        match open_workspace_internal_with_stamp(&path, preferred, stamp, state) {
            Ok(opened) => {
                return Ok(BootstrapPayload {
                    session_epoch: stamp.session_epoch,
                    theme,
                    preferences,
                    close_behavior,
                    raw_html_policy,
                    auto_check_updates,
                    app_version,
                    install_kind,
                    tray_available,
                    recent_files: opened.recent_files,
                    workspace: Some(opened.workspace),
                    active_document: opened.document,
                    active_position: opened.position,
                    samples_available,
                    bootstrap_error,
                    consumed_launch_token,
                });
            }
            Err(err) if err == STALE_REQUEST_ERR => return Err(err),
            Err(err) => {
                if bootstrap_error.is_none() {
                    bootstrap_error = Some(err);
                }
            }
        }
    }

    state.clear_active_workspace_if_current(stamp);
    Ok(BootstrapPayload {
        session_epoch: stamp.session_epoch,
        theme,
        preferences,
        close_behavior,
        raw_html_policy,
        auto_check_updates,
        app_version,
        install_kind,
        tray_available,
        recent_files,
        workspace: None,
        active_document: None,
        active_position: None,
        samples_available,
        bootstrap_error,
        consumed_launch_token,
    })
}

#[tauri::command]
pub async fn pick_workspace_file(
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<u64>, String> {
    use tauri_plugin_dialog::DialogExt;

    let mut builder = app
        .dialog()
        .file()
        .add_filter(
            "支持的文档 (Markdown / TXT / EPUB / PDF)",
            &["md", "markdown", "mdown", "mkd", "txt", "epub", "pdf"],
        )
        .add_filter("Markdown", &["md", "markdown", "mdown", "mkd"])
        .add_filter("PDF 文档", &["pdf"])
        .add_filter("EPUB 电子书", &["epub"])
        .add_filter("纯文本 (TXT)", &["txt"]);
    #[cfg(any(windows, target_os = "macos"))]
    {
        builder = builder.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(builder.blocking_pick_file())).await?;
    let Some(file_path) = picked else {
        return Ok(None);
    };
    let path = file_path.into_path().map_err(|err| err.to_string())?;
    let state = app.state::<AppState>();
    Ok(Some(state.authorize_target(path)))
}

#[tauri::command]
pub async fn pick_workspace_folder(
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<u64>, String> {
    use tauri_plugin_dialog::DialogExt;

    let mut builder = app.dialog().file();
    #[cfg(any(windows, target_os = "macos"))]
    {
        builder = builder.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(builder.blocking_pick_folder())).await?;
    let Some(folder_path) = picked else {
        return Ok(None);
    };
    let path = folder_path.into_path().map_err(|err| err.to_string())?;
    let state = app.state::<AppState>();
    Ok(Some(state.authorize_target(path)))
}

#[tauri::command]
pub async fn open_authorized_target(
    token: u64,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        open_authorized_target_with_stamp(token, stamp, &state)
    })
    .await
}

pub(crate) fn open_authorized_target_with_stamp(
    token: u64,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    let target_path = state.take_authorized_target(token);
    state.clear_pending_launch_target_if_token(token);
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    let Some(path) = target_path else {
        return Err("Target authorization expired or is invalid.".to_string());
    };
    let preferred_file = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.state().last_active_file.clone()
    };

    open_workspace_internal_with_stamp(&path, preferred_file.as_deref(), stamp, state)
}

#[tauri::command]
pub async fn open_sample_workspace(
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    let samples_dir = resolve_samples_dir(&app)
        .ok_or_else(|| "Sample workspace directory was not found.".to_string())?;
    run_blocking(move || {
        let state = app.state::<AppState>();
        open_workspace_internal_with_stamp(&samples_dir, None, stamp, &state)
    })
    .await
}

#[tauri::command]
pub async fn read_markdown_file(
    path: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ReadFileResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        read_markdown_file_with_stamp(&path, stamp, &state)
    })
    .await
}

#[tauri::command]
pub async fn read_document_section(
    path: String,
    section_index: usize,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ReadFileResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        read_document_section_with_stamp(&path, section_index, stamp, &state)
    })
    .await
}

#[tauri::command]
pub async fn open_relative_markdown(
    base_path: String,
    relative_href: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RelativeOpenResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        open_relative_markdown_with_stamp(&base_path, &relative_href, stamp, &state)
    })
    .await
}

#[tauri::command]
pub async fn confirm_relative_markdown(
    token: u64,
    open_folder: bool,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<ConfirmRelativeResponse>, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    let stamp = state.register_request(session_epoch, request_seq);
    let (target_path, suggested_folder) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        let Some(item) = session.pending_relative_link.as_ref().filter(|item| {
            item.stamp.session_epoch == stamp.session_epoch && item.stamp.seq == token
        }) else {
            return Err("Pending relative link confirmation expired or does not match.".to_string());
        };
        (item.target_path.clone(), item.suggested_folder.clone())
    };

    let prompt_message = if open_folder {
        format!(
            "即将切换工作区文件夹并读取外部文档：\n文件夹：{}\n目标文件：{}\n\n确认授权打开吗？",
            normalize_display_path(&suggested_folder),
            normalize_display_path(&target_path)
        )
    } else {
        format!(
            "即将以单文件模式授权打开外部文档：\n{}\n\n确认授权打开吗？",
            normalize_display_path(&target_path)
        )
    };

    let mut dialog = app
        .dialog()
        .message(prompt_message)
        .title("确认切换阅读范围")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "允许打开".to_string(),
            "取消".to_string(),
        ));
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.parent(&window);
    }

    let approved = run_blocking(move || Ok(dialog.blocking_show())).await?;
    if !approved {
        let state = app.state::<AppState>();
        if let Ok(mut session) = state.session.lock() {
            let matches = session.pending_relative_link.as_ref().is_some_and(|item| {
                item.stamp.session_epoch == stamp.session_epoch && item.stamp.seq == token
            });
            if matches {
                session.pending_relative_link = None;
            }
        }
        return Ok(None);
    }

    run_blocking(move || {
        let state = app.state::<AppState>();
        confirm_relative_markdown_with_stamp(token, open_folder, stamp, &state).map(Some)
    })
    .await
}

#[tauri::command]
pub async fn open_recent_file(
    path: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        open_recent_file_with_stamp(&path, stamp, &state)
    })
    .await
}

#[tauri::command]
pub async fn save_reading_position(
    path: String,
    position: ReadingPosition,
    flush: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let save_seq = state.next_position_save_seq();
    let sync_disk = flush.unwrap_or(false);
    run_blocking(move || {
        let state = app.state::<AppState>();
        save_reading_position_with_seq(&path, position, sync_disk, save_seq, &state)
    })
    .await
}

pub(crate) fn save_reading_position_with_seq(
    path: &str,
    position: ReadingPosition,
    sync_disk: bool,
    save_seq: u64,
    state: &AppState,
) -> Result<(), String> {
    let key = position_seq_key(path);
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if session
        .last_position_save_seq
        .get(&key)
        .copied()
        .unwrap_or(0)
        > save_seq
    {
        return Ok(());
    }
    if sync_disk {
        session
            .store
            .update_and_save(|persisted| persisted.save_position(path, position))
            .map_err(|err| err.to_string())?;
    } else {
        session
            .store
            .update_and_save_relaxed(|persisted| persisted.save_position(path, position))
            .map_err(|err| err.to_string())?;
    }
    session.last_position_save_seq.insert(key, save_seq);
    Ok(())
}

fn position_seq_key(path: &str) -> String {
    let canonical = normalize_display_path(&canonical_display_path(Path::new(path))).replace('\\', "/");
    #[cfg(windows)]
    {
        canonical.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        canonical
    }
}

#[tauri::command]
pub async fn set_theme(theme: ThemeMode, app: AppHandle) -> Result<ThemeMode, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        session
            .store
            .update_and_save(|persisted| persisted.set_theme(theme))
            .map_err(|err| err.to_string())?;
        Ok(theme)
    })
    .await
}

#[tauri::command]
pub async fn set_reader_preferences(
    preferences: ReaderPreferences,
    app: AppHandle,
) -> Result<ReaderPreferences, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let sanitized = preferences.sanitized();
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        session
            .store
            .update_and_save(|persisted| persisted.set_preferences(sanitized))
            .map_err(|err| err.to_string())?;
        Ok(sanitized)
    })
    .await
}

#[tauri::command]
pub async fn set_close_behavior(
    behavior: CloseBehavior,
    app: AppHandle,
) -> Result<CloseBehavior, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_close_behavior_impl(behavior, &state)
    })
    .await
}

pub(crate) fn set_close_behavior_impl(
    behavior: CloseBehavior,
    state: &AppState,
) -> Result<CloseBehavior, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_close_behavior(behavior))
        .map_err(|err| err.to_string())?;
    Ok(behavior)
}

#[tauri::command]
pub async fn set_raw_html_policy(
    policy: RawHtmlPolicy,
    app: AppHandle,
) -> Result<RawHtmlPolicy, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_raw_html_policy_impl(policy, &state)
    })
    .await
}

pub(crate) fn set_raw_html_policy_impl(
    policy: RawHtmlPolicy,
    state: &AppState,
) -> Result<RawHtmlPolicy, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_raw_html_policy(policy))
        .map_err(|err| err.to_string())?;
    Ok(policy)
}

#[tauri::command]
pub async fn set_auto_check_updates(enabled: bool, app: AppHandle) -> Result<bool, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_auto_check_updates_impl(enabled, &state)
    })
    .await
}

pub(crate) fn set_auto_check_updates_impl(
    enabled: bool,
    state: &AppState,
) -> Result<bool, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_auto_check_updates(enabled))
        .map_err(|err| err.to_string())?;
    Ok(enabled)
}

pub(crate) fn validate_external_url(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err("External URL is empty or too long.".to_string());
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '"' | '\'' | '\\' | '<' | '>'))
    {
        return Err("External URL contains invalid characters.".to_string());
    }

    let parsed = tauri::Url::parse(trimmed)
        .map_err(|_| "Malformed external URL.".to_string())?;

    match parsed.scheme() {
        "http" | "https" => {
            let Some(host) = parsed.host_str().filter(|h| !h.is_empty()) else {
                return Err("External HTTP(S) URL is missing a host.".to_string());
            };
            if host.eq_ignore_ascii_case("mdasset.localhost")
                || host.eq_ignore_ascii_case("bookasset.localhost")
                || host.eq_ignore_ascii_case("pdfdoc.localhost")
            {
                return Err("Internal protocol hosts cannot be opened externally.".to_string());
            }
            Ok(trimmed)
        }
        "mailto" => {
            if parsed.path().trim().is_empty() {
                return Err("External mailto URL is missing an address.".to_string());
            }
            Ok(trimmed)
        }
        _ => Err("Only http://, https://, and mailto: URLs can be opened externally.".to_string()),
    }
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), String> {
    let valid = validate_external_url(&url)?.to_string();

    run_blocking(move || {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Com::{
                CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            };
            use windows_sys::Win32::UI::Shell::ShellExecuteW;
            use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

            // SAFETY: Initializes COM in STA mode on this Tokio blocking thread for
            // `ShellExecuteW` and uninitializes it on return when initialization succeeded.
            let hr = unsafe {
                CoInitializeEx(
                    std::ptr::null(),
                    (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
                )
            };
            let open_op: Vec<u16> = "open\0".encode_utf16().collect();
            let target: Vec<u16> = valid.encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: Both `open_op` and `target` are null-terminated UTF-16 buffers,
            // and null pointers are passed for unused window/parameter/directory args.
            let result = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    open_op.as_ptr(),
                    target.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                )
            };
            if hr >= 0 {
                // SAFETY: Matches the successful `CoInitializeEx` call on this thread.
                unsafe { CoUninitialize() };
            }
            if (result as isize) <= 32 {
                return Err(format!(
                    "Failed to open URL in system browser (ShellExecute code {}).",
                    result as isize
                ));
            }
            Ok(())
        }

        #[cfg(target_os = "macos")]
        {
            let mut child = std::process::Command::new("open")
                .arg(&valid)
                .spawn()
                .map_err(|err| format!("Failed to open URL: {err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let mut child = std::process::Command::new("xdg-open")
                .arg(&valid)
                .spawn()
                .map_err(|err| format!("Failed to open URL: {err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }
    })
    .await
}

#[tauri::command]
pub fn hide_to_tray(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.ack_close_event();
    if !state.is_tray_available() {
        return Err("System tray is currently unavailable.".to_string());
    }
    if let Some(window) = app.get_webview_window("main") {
        window.hide().map_err(|err| err.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub fn ack_close_event(state: State<'_, AppState>) {
    state.ack_close_event();
}

#[tauri::command]
pub fn finalize_exit(
    generation: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> bool {
    if state.try_finalize_exit(generation) {
        app.exit(0);
        true
    } else {
        false
    }
}

#[tauri::command]
pub fn cancel_graceful_exit(app: AppHandle, state: State<'_, AppState>) {
    state.ack_close_event();
    state.cancel_exit();
    crate::tray::show_and_focus_main_window(&app);
}

#[tauri::command]
pub fn show_main_window(app: AppHandle) {
    crate::tray::show_and_focus_main_window(&app);
}

fn saved_section_for_path(state: &AppState, path: &Path) -> Option<usize> {
    let canonical = canonical_display_path(path);
    let key = normalize_display_path(&canonical);
    state
        .session
        .lock()
        .ok()
        .and_then(|guard| guard.store.get_position(&key))
        .and_then(|pos| pos.section_index)
}

pub(crate) fn read_markdown_file_with_stamp(
    path: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<ReadFileResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let active = state
        .get_active_workspace()
        .ok_or_else(|| "No active workspace is open.".to_string())?;

    let target_path = Path::new(path);
    let saved_section = saved_section_for_path(state, target_path);
    let dialect = state.current_dialect();
    let document = read_document_in_scope_at_section(
        target_path,
        saved_section,
        &active.scope,
        &dialect,
    )
    .map_err(|err| err.to_string())?;

    let (position, recent_files) = record_document_open(state, &document, &active.snapshot, stamp)?;

    Ok(ReadFileResponse {
        document,
        position,
        recent_files,
    })
}

pub(crate) fn read_document_section_with_stamp(
    path: &str,
    section_index: usize,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<ReadFileResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let active = state
        .get_active_workspace()
        .ok_or_else(|| "No active workspace is open.".to_string())?;

    let dialect = state.current_dialect();
    let document = read_document_in_scope_at_section(
        Path::new(path),
        Some(section_index),
        &active.scope,
        &dialect,
    )
    .map_err(|err| err.to_string())?;

    let actual_section = document
        .section
        .as_ref()
        .map(|s| s.index)
        .unwrap_or(section_index);
    let initial_heading = document
        .toc
        .iter()
        .find(|item| item.section_index == Some(actual_section))
        .map(|item| item.id.clone());

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let same_active_workspace = session.active.as_ref().is_some_and(|cur| {
        cur.snapshot.kind == active.snapshot.kind
            && cur.snapshot.root_path == active.snapshot.root_path
    });
    if !same_active_workspace {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let doc_path = document
        .path
        .clone()
        .unwrap_or_else(|| normalize_display_path(Path::new(path)));
    let next_pos = ReadingPosition {
        scroll_top: 0.0,
        scroll_ratio: 0.0,
        active_heading_id: initial_heading,
        section_index: document.section.as_ref().map(|s| s.index),
        page_offset_ratio: None,
        updated_at: 0,
    };

    session
        .store
        .update_and_save(|persisted| {
            persisted.save_position(&doc_path, next_pos);
        })
        .map_err(|err| err.to_string())?;

    session.active_format = Some(document.format);
    session.pending_relative_link = None;
    session.last_committed = stamp;
    let active_scope_snapshot = session.active.as_ref().map(|cur| ActiveScopeSnapshot {
        scope: cur.scope.clone(),
        active_format: session.active_format,
    });
    state.sync_active_scope(active_scope_snapshot);

    let position = session.store.get_position(&doc_path);
    let recent_files = session.store.state().recent_files.clone();
    Ok(ReadFileResponse {
        document,
        position,
        recent_files,
    })
}

pub(crate) fn open_relative_markdown_with_stamp(
    base_path: &str,
    relative_href: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<RelativeOpenResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let active = state
        .get_active_workspace()
        .ok_or_else(|| "No active workspace is open.".to_string())?;

    match inspect_relative_markdown(Path::new(base_path), relative_href, &active.scope)
        .map_err(|err| err.to_string())?
    {
        RelativeMarkdownResolution::InScope { path, fragment } => {
            let saved_section = if fragment.is_some() {
                None
            } else {
                saved_section_for_path(state, &path)
            };
            let dialect = state.current_dialect();
            let document = read_document_in_scope_at_section(
                &path,
                saved_section,
                &active.scope,
                &dialect,
            )
            .map_err(|err| err.to_string())?;
            let (position, recent_files) =
                record_document_open(state, &document, &active.snapshot, stamp)?;

            Ok(RelativeOpenResponse::Opened {
                document,
                position,
                recent_files,
                fragment,
            })
        }
        RelativeMarkdownResolution::RequiresScopeSwitch {
            target_path,
            suggested_folder,
            fragment,
            single_file_mode,
        } => {
            let target_path_str = normalize_display_path(&target_path);
            let target_file_name = target_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| target_path_str.clone());
            let suggested_folder_str = normalize_display_path(&suggested_folder);
            let suggested_folder_name = suggested_folder
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| suggested_folder_str.clone());

            let mut session = state.session.lock().map_err(|e| e.to_string())?;
            if state.is_request_stale(stamp) || stamp < session.last_committed {
                return Err(STALE_REQUEST_ERR.to_string());
            }

            session.pending_relative_link = Some(PendingRelativeLink {
                stamp,
                target_path,
                suggested_folder,
                fragment: fragment.clone(),
            });

            Ok(RelativeOpenResponse::RequiresConfirmation {
                token: stamp.seq,
                target_path: target_path_str,
                target_file_name,
                suggested_folder: suggested_folder_str,
                suggested_folder_name,
                fragment,
                single_file_mode,
            })
        }
    }
}

pub(crate) fn confirm_relative_markdown_with_stamp(
    token: u64,
    open_folder: bool,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<ConfirmRelativeResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let pending = {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        let matches = session.pending_relative_link.as_ref().is_some_and(|item| {
            item.stamp.session_epoch == stamp.session_epoch && item.stamp.seq == token
        });
        if !matches {
            return Err(
                "Pending relative link confirmation expired or does not match.".to_string(),
            );
        }
        session.pending_relative_link.take().expect("checked above")
    };

    let target_str = normalize_display_path(&pending.target_path);
    let open_root = if open_folder {
        pending.suggested_folder.as_path()
    } else {
        pending.target_path.as_path()
    };

    let opened = open_workspace_internal_with_stamp(open_root, Some(&target_str), stamp, state)?;

    Ok(ConfirmRelativeResponse {
        workspace: opened.workspace,
        document: opened.document,
        position: opened.position,
        recent_files: opened.recent_files,
        fragment: pending.fragment,
    })
}

pub(crate) fn open_recent_file_with_stamp(
    path: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let (recent_entry, active) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        (session.store.find_recent(path), session.active.clone())
    };

    let recent_entry =
        recent_entry.ok_or_else(|| format!("File is not in recent reading history: {path}"))?;

    let target_file = Path::new(&recent_entry.path);
    if is_unc_path(target_file) {
        return Err(format!(
            "Network (UNC) or device paths are not supported: {}",
            recent_entry.path
        ));
    }
    if !target_file.exists() || !target_file.is_file() {
        return Err(format!("Recent file no longer exists: {}", recent_entry.path));
    }

    let canonical_target = canonical_display_path(target_file);
    let canonical_target_str = normalize_display_path(&canonical_target);
    if let Some(active) = active {
        if active.scope.allows_markdown(&canonical_target)
            && Path::new(&active.snapshot.root_path).exists()
        {
            let saved_section = saved_section_for_path(state, &canonical_target);
            let dialect = state.current_dialect();
            let document = read_document_in_scope_at_section(
                &canonical_target,
                saved_section,
                &active.scope,
                &dialect,
            )
            .map_err(|err| err.to_string())?;
            let (position, recent_files) =
                record_document_open(state, &document, &active.snapshot, stamp)?;
            return Ok(OpenTargetResponse {
                workspace: active.snapshot,
                document: Some(document),
                position,
                recent_files,
            });
        }
    }

    if recent_entry.workspace_kind == Some(WorkspaceKind::Folder) {
        if let Some(root_str) = recent_entry.workspace_root.as_deref() {
            let root_path = Path::new(root_str);
            if !is_unc_path(root_path) && root_path.is_dir() {
                if let Ok(candidate_ws) = open_target(root_path) {
                    if contains_file(&candidate_ws, &canonical_target_str) {
                        match open_workspace_internal_with_stamp(
                            root_path,
                            Some(&canonical_target_str),
                            stamp,
                            state,
                        ) {
                            Ok(opened) => {
                                if opened
                                    .document
                                    .as_ref()
                                    .and_then(|d| d.path.as_deref())
                                    .is_some_and(|p| paths_equal(Path::new(p), &canonical_target))
                                {
                                    return Ok(opened);
                                }
                            }
                            Err(err) if err == STALE_REQUEST_ERR => return Err(err),
                            Err(_) => {}
                        }
                    }
                }
            }
        }
    }

    open_workspace_internal_with_stamp(target_file, Some(&canonical_target_str), stamp, state)
}

fn record_document_open(
    state: &AppState,
    document: &RenderedDocument,
    expected_workspace: &WorkspaceSnapshot,
    stamp: RequestStamp,
) -> Result<(Option<ReadingPosition>, Vec<RecentEntry>), String> {
    let target = WorkspaceTarget {
        kind: expected_workspace.kind,
        path: expected_workspace.root_path.clone(),
    };

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let same_active_workspace = session.active.as_ref().is_some_and(|active| {
        active.snapshot.kind == expected_workspace.kind
            && active.snapshot.root_path == expected_workspace.root_path
    });
    if !same_active_workspace {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    session
        .store
        .update_and_save(|persisted| {
            if let Some(doc_path) = document.path.as_ref() {
                let file_name = document
                    .file_name
                    .clone()
                    .unwrap_or_else(|| document.title.clone());
                persisted.record_open_file(
                    doc_path.clone(),
                    document.title.clone(),
                    file_name,
                    Some(&target),
                );
            }
        })
        .map_err(|err| err.to_string())?;

    session.active_format = Some(document.format);
    session.pending_relative_link = None;
    session.last_committed = stamp;
    let active_scope_snapshot = session.active.as_ref().map(|cur| ActiveScopeSnapshot {
        scope: cur.scope.clone(),
        active_format: session.active_format,
    });
    state.sync_active_scope(active_scope_snapshot);

    let pos = document
        .path
        .as_deref()
        .and_then(|p| session.store.get_position(p));
    let recent = session.store.state().recent_files.clone();
    Ok((pos, recent))
}

pub(crate) fn open_workspace_internal_with_stamp(
    path: &Path,
    preferred_file: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let workspace = open_target(path).map_err(|err| err.to_string())?;
    let scope = WorkspaceScope::from_snapshot(&workspace).map_err(|err| err.to_string())?;

    let selected_file = preferred_file
        .filter(|candidate| Path::new(candidate).exists() && contains_file(&workspace, candidate))
        .map(str::to_string)
        .or_else(|| workspace.initial_file.clone());

    let dialect = state.current_dialect();
    let document = match selected_file.as_deref() {
        Some(file_path) => {
            let target_path = Path::new(file_path);
            let saved_section = saved_section_for_path(state, target_path);
            Some(
                read_document_in_scope_at_section(target_path, saved_section, &scope, &dialect)
                    .map_err(|e| e.to_string())?,
            )
        }
        None => None,
    };

    let target = WorkspaceTarget {
        kind: workspace.kind,
        path: workspace.root_path.clone(),
    };

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    session
        .store
        .update_and_save(|persisted| {
            persisted.record_open_target(target.clone());
            if let Some(doc) = document.as_ref() {
                if let Some(doc_path) = doc.path.as_ref() {
                    let file_name = doc.file_name.clone().unwrap_or_else(|| doc.title.clone());
                    persisted.record_open_file(
                        doc_path.clone(),
                        doc.title.clone(),
                        file_name,
                        Some(&target),
                    );
                }
            }
        })
        .map_err(|err| err.to_string())?;

    session.active = Some(ActiveWorkspace {
        scope: scope.clone(),
        snapshot: workspace.clone(),
    });
    session.active_format = document.as_ref().map(|d| d.format);
    session.pending_relative_link = None;
    session.last_committed = stamp;
    state.sync_active_scope(Some(ActiveScopeSnapshot {
        scope,
        active_format: session.active_format,
    }));

    let pos = document
        .as_ref()
        .and_then(|doc| doc.path.as_deref())
        .and_then(|p| session.store.get_position(p));
    let recent_files = session.store.state().recent_files.clone();
    drop(session);

    state.clear_pending_launch_target_if_matches(Path::new(&workspace.root_path));

    Ok(OpenTargetResponse {
        workspace,
        document,
        position: pos,
        recent_files,
    })
}

#[cfg(test)]
pub(crate) fn open_workspace_internal(
    path: &Path,
    preferred_file: Option<&str>,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(None, None);
    open_workspace_internal_with_stamp(path, preferred_file, stamp, state)
}

#[cfg(test)]
pub(crate) fn read_markdown_file_impl(
    path: &str,
    state: &AppState,
) -> Result<ReadFileResponse, String> {
    let stamp = state.register_request(None, None);
    read_markdown_file_with_stamp(path, stamp, state)
}

#[cfg(test)]
pub(crate) fn open_relative_markdown_impl(
    base_path: &str,
    relative_href: &str,
    state: &AppState,
) -> Result<RelativeOpenResponse, String> {
    let stamp = state.register_request(None, None);
    open_relative_markdown_with_stamp(base_path, relative_href, stamp, state)
}

#[cfg(test)]
pub(crate) fn open_recent_file_impl(
    path: &str,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(None, None);
    open_recent_file_with_stamp(path, stamp, state)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use crate::state::CloseIntent;

    use super::*;

    #[test]
    fn enforces_scope_on_read_and_relative_links_and_switches_workspace_for_recent_files() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        let a1 = folder_a.join("a1.md");
        let a2 = folder_a.join("a2.md");
        let b1 = folder_b.join("b1.md");
        let single = temp.path().join("single.md");

        fs::write(&a1, "# A1\n\n[Go A2](a2.md#sec)").unwrap();
        fs::write(&a2, "# A2\n\n## sec").unwrap();
        fs::write(&b1, "# B1").unwrap();
        fs::write(&single, "# Single").unwrap();

        let state = AppState::new(state_file);

        // Open folder A -> opens a1.md
        let opened_a = open_workspace_internal(&folder_a, None, &state).unwrap();
        assert_eq!(opened_a.workspace.kind, WorkspaceKind::Folder);

        // Relative link inside folder A works and returns fragment
        let rel = open_relative_markdown_impl(&a1.to_string_lossy(), "a2.md#sec", &state).unwrap();
        match rel {
            RelativeOpenResponse::Opened {
                document, fragment, ..
            } => {
                assert_eq!(document.title, "A2");
                assert_eq!(fragment.as_deref(), Some("sec"));
            }
            other => panic!("expected Opened, got {other:?}"),
        }

        // Relative link escaping folder A requires explicit confirmation and does NOT switch scope yet
        let escape =
            open_relative_markdown_impl(&a1.to_string_lossy(), "../folder-b/b1.md", &state)
                .unwrap();
        assert!(matches!(
            escape,
            RelativeOpenResponse::RequiresConfirmation {
                single_file_mode: false,
                ..
            }
        ));
        assert_eq!(
            state.get_active_workspace().unwrap().snapshot.display_name,
            "folder-a"
        );

        // Direct read_markdown_file outside active scope is rejected
        let direct_outside = read_markdown_file_impl(&b1.to_string_lossy(), &state);
        assert!(direct_outside.is_err());

        // Open folder B and single file so both appear in recent history
        open_workspace_internal(&folder_b, None, &state).unwrap();
        open_workspace_internal(&single, None, &state).unwrap();

        // Clicking a1.md in recent files switches workspace back to folder A
        let switched = open_recent_file_impl(&a1.to_string_lossy(), &state).unwrap();
        assert_eq!(switched.workspace.kind, WorkspaceKind::Folder);
        assert_eq!(switched.workspace.display_name, "folder-a");
        assert_eq!(switched.document.as_ref().unwrap().title, "A1");

        // Clicking single.md in recent files opens it as a single-file workspace
        let switched_single = open_recent_file_impl(&single.to_string_lossy(), &state).unwrap();
        assert_eq!(switched_single.workspace.kind, WorkspaceKind::SingleFile);
        assert_eq!(switched_single.document.as_ref().unwrap().title, "Single");
    }

    #[test]
    fn preserves_active_workspace_and_scope_when_state_save_fails() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        let a1 = folder_a.join("a1.md");
        let b1 = folder_b.join("b1.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&b1, "# B1").unwrap();

        let state = AppState::new(state_file.clone());
        open_workspace_internal(&folder_a, None, &state).unwrap();

        // Lock state file read-only so switching to folder_b fails at persistence time.
        let mut perms = fs::metadata(&state_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&state_file, perms).unwrap();

        let err = open_workspace_internal(&folder_b, None, &state)
            .expect_err("workspace switch must fail when state persistence fails");
        assert!(!err.is_empty());

        // Restore write permission for cleanup.
        let mut restore_perms = fs::metadata(&state_file).unwrap().permissions();
        restore_perms.set_readonly(false);
        fs::set_permissions(&state_file, restore_perms).unwrap();

        // Active workspace, scope, and persisted store must all remain at folder_a.
        let active = state.get_active_workspace().expect("folder_a still active");
        assert_eq!(active.snapshot.display_name, "folder-a");
        assert!(active.scope.allows_markdown(&canonical_display_path(&a1)));
        assert!(!active.scope.allows_markdown(&canonical_display_path(&b1)));

        assert!(read_markdown_file_impl(&b1.to_string_lossy(), &state).is_err());
        assert!(read_markdown_file_impl(&a1.to_string_lossy(), &state).is_ok());

        let session = state.session.lock().unwrap();
        assert_eq!(
            session.store.state().last_active_file.as_deref(),
            Some(canonical_display_path(&a1).to_string_lossy().as_ref())
        );
    }

    #[test]
    fn rejects_stale_out_of_order_workspace_switch_without_mutating_backend_state() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        let a1 = folder_a.join("a1.md");
        let b1 = folder_b.join("b1.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&b1, "# B1").unwrap();

        let state = AppState::new(state_file);

        // (a) seq=1 registered first, seq=2 registered & committed to folder-b
        let stamp1 = state.register_request(Some(1), Some(1));
        let stamp2 = state.register_request(Some(1), Some(2));
        open_workspace_internal_with_stamp(&folder_b, None, stamp2, &state).unwrap();

        // Out-of-order seq=1 trying to commit folder-a must be rejected and leave folder-b intact
        let stale_err = open_workspace_internal_with_stamp(&folder_a, None, stamp1, &state)
            .expect_err("stale seq=1 must be rejected");
        assert_eq!(stale_err, STALE_REQUEST_ERR);

        let active = state.get_active_workspace().unwrap();
        assert_eq!(active.snapshot.display_name, "folder-b");
        assert!(active.scope.allows_markdown(&canonical_display_path(&b1)));
        assert!(!active.scope.allows_markdown(&canonical_display_path(&a1)));

        // (b) seq=3 registered, seq=4 registered (not yet committed) -> seq=3 already stale
        let stamp3 = state.register_request(Some(1), Some(3));
        let _stamp4 = state.register_request(Some(1), Some(4));
        let superseded_err = open_workspace_internal_with_stamp(&folder_a, None, stamp3, &state)
            .expect_err("seq=3 superseded by registered seq=4");
        assert_eq!(superseded_err, STALE_REQUEST_ERR);
        assert_eq!(
            state.get_active_workspace().unwrap().snapshot.display_name,
            "folder-b"
        );
    }

    #[test]
    fn rejects_stale_document_read_after_workspace_switch() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        let a1 = folder_a.join("a1.md");
        let a2 = folder_a.join("a2.md");
        let b1 = folder_b.join("b1.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&a2, "# A2").unwrap();
        fs::write(&b1, "# B1").unwrap();

        let state = AppState::new(state_file);

        let stamp1 = state.register_request(Some(1), Some(1));
        open_workspace_internal_with_stamp(&folder_a, None, stamp1, &state).unwrap();

        // Register read for a2 at seq=2, then workspace switches to folder-b at seq=3
        let stamp2 = state.register_request(Some(1), Some(2));
        let stamp3 = state.register_request(Some(1), Some(3));
        open_workspace_internal_with_stamp(&folder_b, None, stamp3, &state).unwrap();

        let err = read_markdown_file_with_stamp(&a2.to_string_lossy(), stamp2, &state)
            .expect_err("stale read after workspace switch must be rejected");
        assert_eq!(err, STALE_REQUEST_ERR);

        let session = state.session.lock().unwrap();
        assert_eq!(
            session.store.state().last_active_file.as_deref(),
            Some(canonical_display_path(&b1).to_string_lossy().as_ref())
        );
    }

    #[test]
    fn prompts_and_authorizes_relative_link_from_single_file_workspace() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let book_dir = temp.path().join("book");
        fs::create_dir_all(&book_dir).unwrap();

        let guide = book_dir.join("guide.md");
        let chapter = book_dir.join("chapter.md");
        fs::write(&guide, "# Guide\n\n[Next](chapter.md#part2)").unwrap();
        fs::write(&chapter, "# Chapter\n\n## part2").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&guide, None, &state).unwrap();

        // Following sibling link from SingleFile workspace prompts instead of reading silently
        let prompt =
            open_relative_markdown_impl(&guide.to_string_lossy(), "chapter.md#part2", &state)
                .unwrap();
        let token = match prompt {
            RelativeOpenResponse::RequiresConfirmation {
                token,
                target_file_name,
                suggested_folder_name,
                fragment,
                single_file_mode,
                ..
            } => {
                assert!(single_file_mode);
                assert_eq!(target_file_name, "chapter.md");
                assert_eq!(suggested_folder_name, "book");
                assert_eq!(fragment.as_deref(), Some("part2"));
                token
            }
            other => panic!("expected RequiresConfirmation, got {other:?}"),
        };

        // Workspace remains SingleFile(guide.md) before confirmation
        assert_eq!(
            state.get_active_workspace().unwrap().snapshot.kind,
            WorkspaceKind::SingleFile
        );

        // Wrong token fails cleanly
        let bad_stamp = state.register_request(None, None);
        assert!(
            confirm_relative_markdown_with_stamp(token + 999, true, bad_stamp, &state).is_err()
        );

        // Confirm with open_folder=true switches to parent folder and opens chapter.md
        let confirm_stamp = state.register_request(None, None);
        let confirmed = confirm_relative_markdown_with_stamp(token, true, confirm_stamp, &state)
            .expect("confirmed folder switch");
        assert_eq!(confirmed.workspace.kind, WorkspaceKind::Folder);
        assert_eq!(confirmed.workspace.display_name, "book");
        assert_eq!(confirmed.document.as_ref().unwrap().title, "Chapter");
        assert_eq!(confirmed.fragment.as_deref(), Some("part2"));

        // Re-open guide as SingleFile and confirm with open_folder=false -> switches to SingleFile(chapter.md)
        open_workspace_internal(&guide, None, &state).unwrap();
        let prompt2 =
            open_relative_markdown_impl(&guide.to_string_lossy(), "chapter.md", &state).unwrap();
        let token2 = match prompt2 {
            RelativeOpenResponse::RequiresConfirmation { token, .. } => token,
            other => panic!("expected RequiresConfirmation, got {other:?}"),
        };
        let confirm_stamp2 = state.register_request(None, None);
        let single_res =
            confirm_relative_markdown_with_stamp(token2, false, confirm_stamp2, &state)
                .expect("confirmed single-file switch");
        assert_eq!(single_res.workspace.kind, WorkspaceKind::SingleFile);
        assert_eq!(single_res.document.as_ref().unwrap().title, "Chapter");
    }

    #[test]
    fn allows_fresh_bootstrap_and_navigation_after_webview_reload() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let samples_dir = temp.path().join("samples");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&samples_dir).unwrap();
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        fs::write(samples_dir.join("welcome.md"), "# Welcome").unwrap();
        let a1 = folder_a.join("a1.md");
        let a2 = folder_a.join("a2.md");
        let b1 = folder_b.join("b1.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&a2, "# A2").unwrap();
        fs::write(&b1, "# B1").unwrap();

        let state = AppState::new(state_file);

        // Session 1: initial bootstrap -> epoch=1, then advance request seq to 6
        let boot1 = bootstrap_session_with_samples(Some(samples_dir.clone()), &state).unwrap();
        assert_eq!(boot1.session_epoch, 1);

        let s1_open_a = state.register_request(Some(1), Some(2));
        open_workspace_internal_with_stamp(&folder_a, None, s1_open_a, &state).unwrap();

        let s1_read_a2 = state.register_request(Some(1), Some(6));
        read_markdown_file_with_stamp(&a2.to_string_lossy(), s1_read_a2, &state).unwrap();

        // Simulate WebView reload without restarting Tauri process -> fresh session_epoch=2
        let boot2 = bootstrap_session_with_samples(Some(samples_dir), &state).unwrap();
        assert_eq!(boot2.session_epoch, 2);
        assert_eq!(
            boot2.workspace.as_ref().unwrap().display_name,
            "folder-a"
        );
        assert_eq!(boot2.active_document.as_ref().unwrap().title, "A2");

        // Late in-flight request from epoch=1 (even with seq=99) must be rejected in epoch=2
        let late_epoch1 = state.register_request(Some(1), Some(99));
        let stale_err =
            open_workspace_internal_with_stamp(&folder_b, None, late_epoch1, &state)
                .expect_err("old epoch request must be rejected after reload");
        assert_eq!(stale_err, STALE_REQUEST_ERR);
        assert_eq!(
            state.get_active_workspace().unwrap().snapshot.display_name,
            "folder-a"
        );

        // Fresh navigation in epoch=2 starting with low client seq=2 must succeed immediately!
        let fresh_epoch2 = state.register_request(Some(2), Some(2));
        let opened_b =
            open_workspace_internal_with_stamp(&folder_b, None, fresh_epoch2, &state)
                .expect("fresh navigation in epoch=2 must not be treated as stale");
        assert_eq!(opened_b.workspace.display_name, "folder-b");
        assert_eq!(opened_b.document.as_ref().unwrap().title, "B1");
    }

    #[test]
    fn close_intent_handles_preferences_tray_fallback_and_exit_override() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("close-state.json");
        let state = AppState::new(state_file.clone());

        state.set_tray_available(true);
        assert_eq!(state.resolve_close_intent(), CloseIntent::PromptUser);

        set_close_behavior_impl(CloseBehavior::MinimizeToTray, &state)
            .expect("save minimize-to-tray");
        assert_eq!(state.resolve_close_intent(), CloseIntent::HideToTray);

        // When tray is unavailable, MinimizeToTray safely falls back to exit rather than stranding hidden windows.
        state.set_tray_available(false);
        assert_eq!(
            state.resolve_close_intent(),
            CloseIntent::RequestFlushAndExit
        );

        // Transactional persistence failure keeps previous close_behavior unchanged.
        let mut perms = fs::metadata(&state_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&state_file, perms).unwrap();
        assert!(set_close_behavior_impl(CloseBehavior::Exit, &state).is_err());
        assert_eq!(state.get_close_behavior(), CloseBehavior::MinimizeToTray);

        let mut restore_perms = fs::metadata(&state_file).unwrap().permissions();
        restore_perms.set_readonly(false);
        fs::set_permissions(&state_file, restore_perms).unwrap();

        set_close_behavior_impl(CloseBehavior::Exit, &state).expect("save exit");
        assert_eq!(
            state.resolve_close_intent(),
            CloseIntent::RequestFlushAndExit
        );

        state.mark_allow_exit();
        assert_eq!(state.resolve_close_intent(), CloseIntent::AllowExit);
    }

    #[test]
    fn opens_txt_document_and_switches_sections_with_saved_progress() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("txt-state.json");
        let docs_dir = temp.path().join("books");
        fs::create_dir_all(&docs_dir).unwrap();

        let txt_path = docs_dir.join("story.txt");
        let filler = "这是用于填充分节阈值的正文段落文字。\n".repeat(4500);
        let full_txt = format!("第一章 开始\n{filler}\n第二章 转折\n{filler}\n第三章 尾声\n最终结局段落。\n");
        fs::write(&txt_path, full_txt.as_bytes()).unwrap();

        let state = AppState::new(state_file.clone());
        let opened = open_workspace_internal(&txt_path, None, &state).expect("open txt");
        let doc0 = opened.document.as_ref().expect("doc0 present");
        assert_eq!(doc0.toc.len(), 3);
        let sec0 = doc0.section.as_ref().expect("section info present");
        assert_eq!(sec0.index, 0);
        assert_eq!(sec0.total, 3);

        let stamp = state.register_request(None, None);
        let switched = read_document_section_with_stamp(
            &txt_path.to_string_lossy(),
            2,
            stamp,
            &state,
        )
        .expect("switch to section 2");
        assert_eq!(switched.document.section.as_ref().unwrap().index, 2);
        assert!(switched.document.html.contains("最终结局段落。"));

        // Reload AppState from disk and verify re-opening restores section 2 automatically
        let reloaded = AppState::new(state_file);
        let restored = open_workspace_internal(&txt_path, None, &reloaded).expect("reopen txt");
        assert_eq!(restored.document.unwrap().section.unwrap().index, 2);
    }

    #[test]
    fn epub_workspace_opens_switches_chapters_and_restores_saved_chapter() {
        use std::io::Write;
        use reader_core::DocumentFormat;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("epub-state.json");
        let docs_dir = temp.path().join("library");
        fs::create_dir_all(&docs_dir).unwrap();
        let epub_path = docs_dir.join("reader-test.epub");

        {
            let file = fs::File::create(&epub_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            let deflated =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

            zip.start_file("mimetype", stored).unwrap();
            zip.write_all(b"application/epub+zip").unwrap();

            zip.start_file("META-INF/container.xml", deflated).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#,
            )
            .unwrap();

            zip.start_file("OEBPS/content.opf", deflated).unwrap();
            zip.write_all(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>电子书闭环测试</dc:title></metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="c1"/><itemref idref="c2"/></spine>
</package>"#
                    .as_bytes(),
            )
            .unwrap();

            zip.start_file("OEBPS/nav.xhtml", deflated).unwrap();
            zip.write_all(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol>
  <li><a href="c1.xhtml">第一章</a></li>
  <li><a href="c2.xhtml">第二章</a></li>
</ol></nav></body></html>"#
                    .as_bytes(),
            )
            .unwrap();

            zip.start_file("OEBPS/c1.xhtml", deflated).unwrap();
            zip.write_all(b"<html><body><h1>Ch 1</h1><p>First chapter</p></body></html>")
                .unwrap();
            zip.start_file("OEBPS/c2.xhtml", deflated).unwrap();
            zip.write_all(b"<html><body><h1>Ch 2</h1><p>Second chapter body</p></body></html>")
                .unwrap();
            zip.finish().unwrap();
        }

        let state = AppState::new(state_file.clone());
        let opened = open_workspace_internal(&epub_path, None, &state).expect("open epub");
        let doc0 = opened.document.as_ref().expect("doc0");
        assert_eq!(doc0.format, DocumentFormat::Epub);
        assert_eq!(doc0.toc.len(), 2);
        assert_eq!(doc0.section.as_ref().unwrap().index, 0);

        let stamp = state.register_request(None, None);
        let switched = read_document_section_with_stamp(
            &epub_path.to_string_lossy(),
            1,
            stamp,
            &state,
        )
        .expect("switch to chapter 1");
        assert_eq!(switched.document.section.as_ref().unwrap().index, 1);
        assert!(switched.document.html.contains("Second chapter body"));

        let reloaded = AppState::new(state_file);
        let restored = open_workspace_internal(&epub_path, None, &reloaded).expect("reopen epub");
        assert_eq!(restored.document.unwrap().section.unwrap().index, 1);
    }

    #[test]
    fn pdf_workspace_opens_and_persists_saved_page_position() {
        use reader_core::DocumentFormat;

        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("pdf-state.json");
        let docs_dir = temp.path().join("library");
        fs::create_dir_all(&docs_dir).unwrap();
        let pdf_path = docs_dir.join("manual.pdf");
        let pdf_bytes = b"%PDF-1.4\n%minimal pdf stream\n%%EOF\n";
        fs::write(&pdf_path, pdf_bytes).unwrap();

        let state = AppState::new(state_file.clone());
        let opened = open_workspace_internal(&pdf_path, None, &state).expect("open pdf");
        let doc = opened.document.as_ref().expect("pdf document");
        assert_eq!(doc.format, DocumentFormat::Pdf);
        assert_eq!(doc.title, "manual");
        assert_eq!(doc.file_size_bytes, Some(pdf_bytes.len() as u64));
        assert!(doc
            .resource_url
            .as_deref()
            .is_some_and(|url| url.contains("pdfdoc")));

        let canonical_key = doc.path.clone().unwrap();
        {
            let mut session = state.session.lock().unwrap();
            session
                .store
                .update_and_save(|persisted| {
                    persisted.save_position(
                        &canonical_key,
                        ReadingPosition {
                            scroll_top: 420.0,
                            scroll_ratio: 0.45,
                            active_heading_id: Some("pdf-page-5".to_string()),
                            section_index: Some(4),
                            page_offset_ratio: Some(0.35),
                            updated_at: 1700000555,
                        },
                    );
                })
                .expect("save pdf position");
        }

        let reloaded = AppState::new(state_file);
        let restored = open_workspace_internal(&pdf_path, None, &reloaded).expect("reopen pdf");
        let restored_pos = restored.position.expect("saved pdf position");
        assert_eq!(restored_pos.section_index, Some(4));
        assert_eq!(restored_pos.page_offset_ratio, Some(0.35));
        assert_eq!(
            restored_pos.active_heading_id.as_deref(),
            Some("pdf-page-5")
        );
    }

    #[test]
    fn exit_generation_cancels_cleanly_on_save_failure_and_allows_retry() {
        let temp = TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("exit-gen.json"));

        let gen1 = state.try_begin_exit().expect("first graceful exit begins");
        assert!(state.is_exit_generation_active(gen1));
        assert!(
            state.try_begin_exit().is_none(),
            "duplicate begin while in progress must be ignored"
        );

        state.cancel_exit();
        assert!(
            !state.is_exit_generation_active(gen1),
            "cancelled generation must prevent 1500ms failsafe exit"
        );

        let gen2 = state
            .try_begin_exit()
            .expect("retry after cancel starts new generation");
        assert!(gen2 > gen1);
        assert!(state.is_exit_generation_active(gen2));

        state.mark_allow_exit();
        assert!(!state.is_exit_generation_active(gen2));
    }

    #[test]
    fn validate_external_url_allows_web_and_mailto_and_blocks_dangerous_schemes() {
        assert_eq!(
            validate_external_url(" https://github.com/LORdDuk/reed ").unwrap(),
            "https://github.com/LORdDuk/reed"
        );
        assert_eq!(
            validate_external_url("http://example.com").unwrap(),
            "http://example.com"
        );
        assert_eq!(
            validate_external_url("mailto:reader@example.com").unwrap(),
            "mailto:reader@example.com"
        );

        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("file:///C:/Windows/win.ini").is_err());
        assert!(validate_external_url("ms-msdt:/id").is_err());
        assert!(validate_external_url("https://").is_err());
        assert!(validate_external_url("https://example.com/a b").is_err());
        assert!(validate_external_url("https://\"").is_err());
        assert!(validate_external_url(r"https://\foo").is_err());
        assert!(validate_external_url("http://@").is_err());
        assert!(validate_external_url("mailto:a\" --arg").is_err());
        assert!(validate_external_url("http://mdasset.localhost/pic.png").is_err());
    }

    #[test]
    fn bootstrap_prioritizes_pending_launch_target_over_last_target() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("launch-state.json");
        let last_dir = temp.path().join("last-dir");
        let cli_doc = temp.path().join("cli-note.md");
        fs::create_dir_all(&last_dir).unwrap();
        fs::write(last_dir.join("old.md"), "# Old").unwrap();
        fs::write(&cli_doc, "# CLI Launch").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&last_dir, None, &state).unwrap();

        state.set_pending_launch_target(cli_doc.clone());
        let boot = bootstrap_session_with_samples(None, &state).unwrap();
        assert_eq!(boot.active_document.as_ref().unwrap().title, "CLI Launch");
        assert!(state.take_pending_launch_target().is_none());
    }

    #[test]
    fn set_raw_html_policy_persists_and_affects_markdown_rendering() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("html-policy-state.json");
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let note = docs.join("note.md");
        fs::write(
            &note,
            "# Title\n\n<details><summary>Open</summary><p>Safe</p></details>\n<script>alert(1)</script>\n",
        )
        .unwrap();

        let state = AppState::new(state_file.clone());
        let first = open_workspace_internal(&note, None, &state).unwrap();
        assert!(!first.document.unwrap().html.contains("<details>"));

        let saved = set_raw_html_policy_impl(RawHtmlPolicy::Sanitized, &state).unwrap();
        assert_eq!(saved, RawHtmlPolicy::Sanitized);

        let updated = read_markdown_file_impl(&note.to_string_lossy(), &state).unwrap();
        assert!(updated.document.html.contains("<details><summary>Open</summary>"));
        assert!(!updated.document.html.contains("<script"));

        let reloaded = AppState::new(state_file);
        assert_eq!(reloaded.get_raw_html_policy(), RawHtmlPolicy::Sanitized);
    }

    #[test]
    fn open_workspace_clears_stale_pending_launch_target_before_reload() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("reload-launch-state.json");
        let file_a = temp.path().join("file-a.md");
        let file_b = temp.path().join("file-b.md");
        fs::write(&file_a, "# File A").unwrap();
        fs::write(&file_b, "# File B").unwrap();

        let state = AppState::new(state_file);
        state.set_pending_launch_target(file_a.clone());
        open_workspace_internal(&file_a, None, &state).unwrap();
        open_workspace_internal(&file_b, None, &state).unwrap();

        let reboot = bootstrap_session_with_samples(None, &state).unwrap();
        assert_eq!(reboot.active_document.as_ref().unwrap().title, "File B");
    }

    #[test]
    fn open_authorized_target_requires_valid_single_use_token() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("auth-open-state.json");
        let doc_path = temp.path().join("doc.md");
        fs::write(&doc_path, "# Authorized Doc").unwrap();

        let state = AppState::new(state_file);
        let token = state.authorize_target(doc_path);

        let stamp1 = state.register_request(None, None);
        let opened = open_authorized_target_with_stamp(token, stamp1, &state)
            .expect("single-use authorized token opens target");
        assert_eq!(opened.document.unwrap().title, "Authorized Doc");

        // Replaying the same token or passing an unknown token must be rejected.
        let stamp2 = state.register_request(None, None);
        assert!(open_authorized_target_with_stamp(token, stamp2, &state).is_err());
        let stamp3 = state.register_request(None, None);
        assert!(open_authorized_target_with_stamp(token + 42, stamp3, &state).is_err());
    }

    #[test]
    fn opening_unrelated_workspace_does_not_clobber_pending_launch_target() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("pending-match-state.json");
        let file_a = temp.path().join("a.md");
        let file_b = temp.path().join("b.md");
        fs::write(&file_a, "# A").unwrap();
        fs::write(&file_b, "# B").unwrap();

        let state = AppState::new(state_file);
        let token = state.set_pending_launch_target_and_authorize(file_b.clone());

        // Opening unrelated file A must preserve pending launch target file B.
        open_workspace_internal(&file_a, None, &state).unwrap();
        let still_pending = state
            .take_pending_launch_target()
            .expect("unrelated open must keep pending launch target");
        assert_eq!(still_pending.authorized_token, Some(token));
        assert!(reader_core::paths_equal(
            &canonical_display_path(&still_pending.path),
            &canonical_display_path(&file_b)
        ));
    }

    #[test]
    fn bootstrap_surfaces_error_and_falls_back_when_launch_target_fails() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("bootstrap-fallback-state.json");
        let samples_dir = temp.path().join("samples");
        fs::create_dir_all(&samples_dir).unwrap();
        fs::write(samples_dir.join("welcome.md"), "# Welcome").unwrap();

        let missing_launch = temp.path().join("nonexistent-launch.md");
        let state = AppState::new(state_file);
        state.set_pending_launch_target(missing_launch);

        let boot = bootstrap_session_with_samples(Some(samples_dir), &state).unwrap();
        assert!(boot.bootstrap_error.is_some());
        assert_eq!(
            boot.active_document.as_ref().unwrap().title,
            "Welcome",
            "should fall back to sample workspace instead of blank state"
        );
    }

    #[test]
    fn save_reading_position_ignores_out_of_order_older_sequence() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("pos-seq-state.json");
        let doc = temp.path().join("note.md");
        fs::write(&doc, "# Note").unwrap();
        let doc_str = normalize_display_path(&doc);

        let state = AppState::new(state_file.clone());
        let seq1 = state.next_position_save_seq();
        let seq2 = state.next_position_save_seq();

        save_reading_position_with_seq(
            &doc_str,
            ReadingPosition {
                scroll_top: 900.0,
                scroll_ratio: 0.9,
                active_heading_id: Some("newer".to_string()),
                section_index: None,
                page_offset_ratio: None,
                updated_at: 200,
            },
            true,
            seq2,
            &state,
        )
        .unwrap();

        // Delayed older seq1 must be ignored so it cannot overwrite seq2.
        save_reading_position_with_seq(
            &doc_str,
            ReadingPosition {
                scroll_top: 100.0,
                scroll_ratio: 0.1,
                active_heading_id: Some("older".to_string()),
                section_index: None,
                page_offset_ratio: None,
                updated_at: 100,
            },
            false,
            seq1,
            &state,
        )
        .unwrap();

        let reloaded = AppState::new(state_file);
        let session = reloaded.session.lock().unwrap();
        let saved = session.store.get_position(&doc_str).unwrap();
        assert_eq!(saved.active_heading_id.as_deref(), Some("newer"));
        assert!((saved.scroll_top - 900.0).abs() < f64::EPSILON);
    }

    #[test]
    fn failed_authorized_open_clears_matching_pending_launch_target() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("failed-launch-clear.json");
        let missing = temp.path().join("missing-launch.md");

        let state = AppState::new(state_file);
        let token = state.set_pending_launch_target_and_authorize(missing);
        let stamp = state.register_request(None, None);
        assert!(open_authorized_target_with_stamp(token, stamp, &state).is_err());
        assert!(
            state.take_pending_launch_target().is_none(),
            "failed authorized open must clear matching pending launch target"
        );
    }

    #[test]
    fn open_recent_file_does_not_commit_unrelated_folder_when_truncated() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("recent-truncated.json");
        let docs = temp.path().join("docs");
        let deep = docs.join((0..=13).map(|i| format!("d{i}")).collect::<PathBuf>());
        fs::create_dir_all(&deep).unwrap();

        let top = docs.join("00-top.md");
        let deep_note = deep.join("deep.md");
        fs::write(&top, "# Top").unwrap();
        fs::write(&deep_note, "# Deep Note").unwrap();

        let state = AppState::new(state_file);
        {
            let mut session = state.session.lock().unwrap();
            let deep_str = normalize_display_path(&canonical_display_path(&deep_note));
            let docs_str = normalize_display_path(&canonical_display_path(&docs));
            session
                .store
                .update_and_save(|persisted| {
                    persisted.record_open_file(
                        deep_str,
                        "Deep Note".to_string(),
                        "deep.md".to_string(),
                        Some(&WorkspaceTarget {
                            kind: WorkspaceKind::Folder,
                            path: docs_str,
                        }),
                    );
                })
                .unwrap();
        }

        let res = open_recent_file_impl(&deep_note.to_string_lossy(), &state).unwrap();
        assert_eq!(res.workspace.kind, WorkspaceKind::SingleFile);
        assert_eq!(res.document.as_ref().unwrap().title, "Deep Note");

        // Ensure `00-top.md` was never polluted into recent files.
        let session = state.session.lock().unwrap();
        assert!(session
            .store
            .state()
            .recent_files
            .iter()
            .all(|entry| entry.file_name != "00-top.md"));
    }

    #[test]
    fn bootstrap_exposes_version_install_kind_and_auto_check_updates() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("updater-bootstrap.json");
        let state = AppState::new(state_file);

        let boot = bootstrap_session_with_samples(None, &state).unwrap();
        assert_eq!(boot.app_version, env!("CARGO_PKG_VERSION"));
        assert!(boot.auto_check_updates);
        assert_eq!(boot.install_kind, crate::updater::InstallKind::Dev);

        assert!(!set_auto_check_updates_impl(false, &state).unwrap());
        let reboot = bootstrap_session_with_samples(None, &state).unwrap();
        assert!(!reboot.auto_check_updates);
    }
}
