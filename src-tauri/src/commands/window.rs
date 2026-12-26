use super::*;

#[cfg(any(windows, test))]
pub(crate) fn parse_windows_font_registry_name(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('@') {
        return Vec::new();
    }
    let without_suffix = if let Some(idx) = trimmed.rfind(" (") {
        let tail = trimmed[idx + 2..].trim_end();
        if let Some(stripped) = tail.strip_suffix(')') {
            let inside = stripped.to_ascii_lowercase();
            if inside.contains("truetype")
                || inside.contains("opentype")
                || inside.contains("all res")
                || inside.contains("plotter")
            {
                &trimmed[..idx]
            } else {
                trimmed
            }
        } else {
            trimmed
        }
    } else {
        trimmed
    };

    const STYLE_SUFFIXES: &[&str] = &[
        "regular",
        "bold",
        "italic",
        "light",
        "medium",
        "semibold",
        "thin",
        "black",
        "heavy",
        "extralight",
        "extrabold",
        "oblique",
        "demibold",
        "condensed",
        "narrow",
    ];

    const NON_TEXT_FONTS: &[&str] = &[
        "wingdings",
        "wingdings 2",
        "wingdings 3",
        "webdings",
        "symbol",
        "marlett",
        "mt extra",
        "holo mdl2 assets",
        "hololens mdl2 assets",
        "segoe mdl2 assets",
        "segoe fluent icons",
        "segoe ui emoji",
        "segoe ui symbol",
        "zwadobef",
    ];

    let mut out = Vec::new();
    for part in without_suffix.split(" & ") {
        let mut candidate = part.trim();
        if candidate.is_empty() || candidate.starts_with('@') {
            continue;
        }
        while let Some((prefix, last_word)) = candidate.rsplit_once(' ') {
            let lower_last = last_word.to_ascii_lowercase();
            if STYLE_SUFFIXES.contains(&lower_last.as_str()) {
                candidate = prefix.trim_end();
            } else {
                break;
            }
        }
        let cleaned = reader_core::sanitize_custom_font_family(candidate);
        if !cleaned.is_empty()
            && !cleaned.starts_with('@')
            && !NON_TEXT_FONTS.contains(&cleaned.to_ascii_lowercase().as_str())
        {
            out.push(cleaned);
        }
    }
    out
}

#[cfg(windows)]
fn enumerate_system_fonts_os() -> Vec<String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ,
    };

    const ERROR_SUCCESS: u32 = 0;
    const ERROR_NO_MORE_ITEMS: u32 = 259;
    const MAX_VALUES_PER_HIVE: u32 = 4_096;

    struct RegKeyGuard(HKEY);
    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was successfully opened by `RegOpenKeyExW`.
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    let subkey: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut fonts: Vec<String> = Vec::new();

    for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: `subkey` is null-terminated UTF-16 and `hkey` is a valid out-pointer.
        let status = unsafe { RegOpenKeyExW(hive, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
        if status != ERROR_SUCCESS || hkey.is_null() {
            continue;
        }
        let _guard = RegKeyGuard(hkey);

        let mut name_buf = vec![0u16; 512];
        for index in 0..MAX_VALUES_PER_HIVE {
            let mut name_len = name_buf.len() as u32;
            // SAFETY: `name_buf` has capacity `name_len` UTF-16 code units; optional output pointers are null.
            let res = unsafe {
                RegEnumValueW(
                    hkey,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if res == ERROR_NO_MORE_ITEMS {
                break;
            }
            if res != ERROR_SUCCESS {
                continue;
            }
            let raw_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            for family in parse_windows_font_registry_name(&raw_name) {
                let key = family.to_ascii_lowercase();
                if seen.insert(key) {
                    fonts.push(family);
                }
            }
        }
    }

    fonts.sort_by_key(|a| a.to_ascii_lowercase());
    fonts
}

#[cfg(not(windows))]
fn enumerate_system_fonts_os() -> Vec<String> {
    Vec::new()
}

#[tauri::command]
pub async fn list_system_fonts() -> Result<Vec<String>, String> {
    run_blocking(|| Ok(enumerate_system_fonts_os())).await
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
        set_reader_preferences_impl(preferences, &state)
    })
    .await
}

#[tauri::command]
pub async fn set_window_mode(
    patch: crate::window_mode::WindowModePatch,
    persist_relaxed: Option<bool>,
    app: AppHandle,
) -> Result<crate::window_mode::WindowModeSnapshot, String> {
    let app_handle = app.clone();
    run_blocking(move || {
        let wm_state = app_handle.state::<crate::window_mode::WindowModeState>();
        let _transaction = wm_state
            .command_serialization_lock
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let (next_prefs, persisted_changed) = wm_state.preview_persisted_preferences(&patch);

        if persisted_changed {
            let app_state = app_handle.state::<AppState>();
            let mut session = app_state.session.lock().map_err(|e| e.to_string())?;
            if persist_relaxed == Some(true) {
                session
                    .store
                    .update_and_save_relaxed(|persisted| {
                        persisted.set_window_preferences(next_prefs)
                    })
                    .map_err(|err| err.to_string())?;
            } else {
                session
                    .store
                    .update_and_save(|persisted| persisted.set_window_preferences(next_prefs))
                    .map_err(|err| err.to_string())?;
            }
        }

        let (snapshot, outcome) = wm_state.apply_patch(patch);
        crate::window_mode::apply_native_window_state(
            &app_handle,
            &wm_state,
            &snapshot,
            outcome.entering_borderless,
            outcome.exiting_borderless,
        );
        Ok(snapshot)
    })
    .await
}

#[tauri::command]
pub async fn reset_window_mode(
    app: AppHandle,
) -> Result<crate::window_mode::WindowModeSnapshot, String> {
    let app_handle = app.clone();
    run_blocking(move || {
        let wm_state = app_handle.state::<crate::window_mode::WindowModeState>();
        let _transaction = wm_state
            .command_serialization_lock
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let app_state = app_handle.state::<AppState>();
        let default_prefs = reader_core::WindowPreferences::default();
        {
            let mut session = app_state.session.lock().map_err(|e| e.to_string())?;
            session
                .store
                .update_and_save(|persisted| persisted.set_window_preferences(default_prefs))
                .map_err(|err| err.to_string())?;
        }
        let (snapshot, outcome) = wm_state.reset_all();
        crate::window_mode::apply_native_window_state(
            &app_handle,
            &wm_state,
            &snapshot,
            outcome.entering_borderless,
            outcome.exiting_borderless,
        );
        Ok(snapshot)
    })
    .await
}

#[tauri::command]
pub fn set_lock_overlay_interactive(active: bool, app: AppHandle) {
    if let Some(wm_state) = app.try_state::<crate::window_mode::WindowModeState>() {
        wm_state.set_lock_overlay_interactive(active);
    }
}

pub(crate) fn set_reader_preferences_impl(
    preferences: ReaderPreferences,
    state: &AppState,
) -> Result<ReaderPreferences, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_preferences(preferences))
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().preferences.clone())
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

pub(crate) fn set_auto_check_updates_impl(enabled: bool, state: &AppState) -> Result<bool, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_auto_check_updates(enabled))
        .map_err(|err| err.to_string())?;
    Ok(enabled)
}

#[tauri::command]
pub async fn set_remember_window_bounds(enabled: bool, app: AppHandle) -> Result<bool, String> {
    #[cfg(desktop)]
    if enabled {
        crate::capture_live_window_bounds(&app);
    }
    let result = run_blocking({
        let app = app.clone();
        move || {
            let state = app.state::<AppState>();
            set_remember_window_bounds_impl(enabled, &state)
        }
    })
    .await?;
    #[cfg(desktop)]
    if enabled {
        crate::persist_window_bounds_if_enabled(&app);
    }
    Ok(result)
}

pub(crate) fn set_remember_window_bounds_impl(
    enabled: bool,
    state: &AppState,
) -> Result<bool, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_remember_window_bounds(enabled))
        .map_err(|err| err.to_string())?;
    drop(session);
    #[cfg(any(desktop, test))]
    if !enabled {
        state.clear_cached_window_bounds();
    }
    Ok(enabled)
}

#[tauri::command]
pub async fn reset_window_bounds(app: AppHandle) -> Result<(), String> {
    #[cfg(desktop)]
    {
        if let Some(window) = app.get_webview_window("main") {
            if window.is_maximized().unwrap_or(false) {
                let _ = window.unmaximize();
            }
            let _ = window.set_size(tauri::LogicalSize::new(
                f64::from(reader_core::DEFAULT_WINDOW_WIDTH),
                f64::from(reader_core::DEFAULT_WINDOW_HEIGHT),
            ));
            let _ = window.center();
            crate::persist_window_bounds_if_enabled(&app);
        }
        Ok(())
    }
    #[cfg(mobile)]
    {
        let _ = app;
        Ok(())
    }
}

fn has_ascii_prefix_ignore_case(raw: &str, prefix: &str) -> bool {
    raw.len() >= prefix.len()
        && raw.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn is_non_public_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let octets = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || octets[0] == 0
        || (octets[0] == 100 && (64..=127).contains(&octets[1]))
}

fn is_non_public_ipv6(ip: std::net::Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_non_public_ipv4(v4);
    }
    let segs = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || segs[..6] == [0; 6]
        || (segs[0] & 0xfe00) == 0xfc00
        || (segs[0] & 0xffc0) == 0xfe80
        || (segs[0] & 0xffc0) == 0xfec0
        || (segs[0] == 0x2001 && segs[1] == 0x0000)
        || (segs[0] == 0x2001 && segs[1] == 0x0db8)
        || segs[0] == 0x2002
}

fn is_local_or_private_domain(clean_host: &str) -> bool {
    let lower = clean_host.to_ascii_lowercase();
    lower.is_empty()
        || lower == "localhost"
        || lower == "localhost.localdomain"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
}

pub(crate) fn validate_external_url(raw: &str) -> Result<String, String> {
    // Bound the original IPC value before trimming it; otherwise arbitrarily large leading or
    // trailing whitespace would bypass the URL length cap and still reach parsing.
    if raw.len() > 4096 {
        return Err("External URL is empty or too long.".to_string());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 {
        return Err("External URL is empty or too long.".to_string());
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '"' | '\\' | '<' | '>'))
    {
        return Err("External URL contains invalid characters.".to_string());
    }

    let parsed = tauri::Url::parse(trimmed).map_err(|_| "Malformed external URL.".to_string())?;

    match parsed.scheme() {
        "http" | "https" => {
            // Require an explicit `://` authority form: `http:host`, `http:/host`, and
            // `http:///host` must not be reinterpreted by the URL parser or shell handlers.
            if !(has_ascii_prefix_ignore_case(trimmed, "http://")
                || has_ascii_prefix_ignore_case(trimmed, "https://"))
            {
                return Err("External HTTP(S) URL must start with http:// or https://.".to_string());
            }
            let scheme_sep = trimmed
                .find("://")
                .map(|idx| idx + 3)
                .unwrap_or(trimmed.len());
            let authority_head = &trimmed[scheme_sep..];
            if authority_head.is_empty()
                || authority_head.starts_with('/')
                || authority_head.starts_with('\\')
            {
                return Err("External HTTP(S) URL is missing a host.".to_string());
            }
            let Some(host) = parsed.host_str().filter(|h| !h.is_empty()) else {
                return Err("External HTTP(S) URL is missing a host.".to_string());
            };
            let clean_host = host.trim_end_matches('.');
            if clean_host.eq_ignore_ascii_case("mdasset.localhost")
                || clean_host.eq_ignore_ascii_case("bookasset.localhost")
                || clean_host.eq_ignore_ascii_case("pdfdoc.localhost")
                || clean_host.eq_ignore_ascii_case("tauri.localhost")
            {
                return Err("Internal protocol hosts cannot be opened externally.".to_string());
            }
            if let Ok(ip) = clean_host.parse::<std::net::Ipv4Addr>() {
                if is_non_public_ipv4(ip) {
                    return Err(
                        "Loopback, link-local, and private network addresses cannot be opened externally."
                            .to_string(),
                    );
                }
            } else if let Some(inner) = clean_host
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
            {
                let ip = inner.parse::<std::net::Ipv6Addr>().map_err(|_| {
                    "Loopback, link-local, and private network addresses cannot be opened externally."
                        .to_string()
                })?;
                if is_non_public_ipv6(ip) {
                    return Err(
                        "Loopback, link-local, and private network addresses cannot be opened externally."
                            .to_string(),
                    );
                }
            } else if is_local_or_private_domain(clean_host) {
                return Err(
                    "Loopback, link-local, and private network addresses cannot be opened externally."
                        .to_string(),
                );
            }
            Ok(parsed.as_str().to_string())
        }
        "mailto" => {
            if parsed.path().trim().is_empty() {
                return Err("External mailto URL is missing an address.".to_string());
            }
            Ok(parsed.as_str().to_string())
        }
        _ => Err("Only http://, https://, and mailto: URLs can be opened externally.".to_string()),
    }
}

#[tauri::command]
pub async fn open_external_url(
    url: String,
    #[allow(unused_variables)] app: AppHandle,
) -> Result<(), String> {
    let valid = validate_external_url(&url)?;

    run_blocking(move || {
        #[cfg(windows)]
        {
            open_windows_external_url(&valid)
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

        #[cfg(all(desktop, unix, not(target_os = "macos")))]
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

        #[cfg(mobile)]
        {
            use tauri_plugin_reed_android::ReedAndroidExt;
            app.reed_android().open_external_url(&valid)
        }
    })
    .await
}

#[tauri::command]
pub fn hide_to_tray(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.ack_close_event();
    #[cfg(mobile)]
    {
        let _ = app;
        return Err("移动端不支持系统托盘。".to_string());
    }
    #[cfg(desktop)]
    {
        if !state.is_tray_available() {
            return Err("System tray is currently unavailable.".to_string());
        }
        crate::persist_window_bounds_if_enabled(&app);
        if let Some(window) = app.get_webview_window("main") {
            window.hide().map_err(|err| err.to_string())?;
        }
        Ok(())
    }
}

#[tauri::command]
pub fn ack_close_event(state: State<'_, AppState>) {
    state.ack_close_event();
}

#[tauri::command]
pub fn finalize_exit(generation: Option<u64>, app: AppHandle, state: State<'_, AppState>) -> bool {
    if state.try_finalize_exit(generation) {
        #[cfg(desktop)]
        crate::persist_window_bounds_if_enabled(&app);
        if let Some(wm_state) = app.try_state::<crate::window_mode::WindowModeState>() {
            wm_state.shutdown();
        }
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
    #[cfg(desktop)]
    crate::tray::show_and_focus_main_window(&app);
    #[cfg(mobile)]
    let _ = app;
}

#[tauri::command]
pub fn show_main_window(app: AppHandle) {
    #[cfg(desktop)]
    crate::tray::show_and_focus_main_window(&app);
    #[cfg(mobile)]
    let _ = app;
}
