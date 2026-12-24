use std::io::Cursor;
use std::time::Duration;

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager, WebviewWindow};

use crate::state::{AppState, BeginExitOutcome};

pub const TRAY_ID: &str = "main-tray";

const TRAY_LIGHT_PNG: &[u8] = include_bytes!("../icons/tray-light.png");
const TRAY_DARK_PNG: &[u8] = include_bytes!("../icons/tray-dark.png");

fn decode_png_rgba(bytes: &[u8]) -> Result<Image<'static>, String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|err| format!("Failed to read tray PNG header: {err}"))?;
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| "Tray PNG buffer size overflow".to_string())?;
    let mut buf = vec![0; buf_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|err| format!("Failed to decode tray PNG frame: {err}"))?;
    let raw = &buf[..info.buffer_size()];

    let rgba = match info.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in raw.as_chunks::<3>().0 {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        other => {
            return Err(format!("Unsupported tray PNG color type: {other:?}"));
        }
    };

    Ok(Image::new_owned(rgba, info.width, info.height))
}

pub(crate) fn tray_icon_for_taskbar(taskbar_is_light: bool) -> Result<Image<'static>, String> {
    if taskbar_is_light {
        decode_png_rgba(TRAY_LIGHT_PNG)
    } else {
        decode_png_rgba(TRAY_DARK_PNG)
    }
}

fn is_system_taskbar_light(window: Option<&WebviewWindow>) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::ERROR_SUCCESS;
        use windows_sys::Win32::System::Registry::{
            RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
        };

        let subkey: Vec<u16> =
            "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
                .encode_utf16()
                .collect();
        let value_name: Vec<u16> = "SystemUsesLightTheme\0".encode_utf16().collect();
        let mut data: u32 = 0;
        let mut data_size: u32 = std::mem::size_of::<u32>() as u32;

        // SAFETY: Both string slices are null-terminated UTF-16 buffers, and `data`
        // points to a valid stack `u32` whose byte length is supplied in `data_size`.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value_name.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast(),
                &mut data_size,
            )
        };
        if status == ERROR_SUCCESS {
            return data != 0;
        }
    }

    window
        .and_then(|w| w.theme().ok())
        .is_some_and(|theme| matches!(theme, tauri::Theme::Light))
}

pub fn show_and_focus_main_window(app: &AppHandle) {
    let _ = crate::window_mode::unlock_if_window_locked(app);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn refresh_tray_icon(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let window = app.get_webview_window("main");
    let taskbar_is_light = is_system_taskbar_light(window.as_ref());
    if let Ok(icon) = tray_icon_for_taskbar(taskbar_is_light) {
        let _ = tray.set_icon(Some(icon));
    }
}

fn cancel_timed_out_exit(state: &AppState, generation: u64) -> bool {
    state.cancel_exit_if_generation(generation)
}

pub fn begin_graceful_exit(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        app.exit(0);
        return;
    };

    let exit_gen = match state.begin_exit_attempt() {
        BeginExitOutcome::Started(exit_gen) => exit_gen,
        BeginExitOutcome::ForceExitNow => {
            app.exit(0);
            return;
        }
        BeginExitOutcome::AlreadyInProgress => return,
    };

    if let Some(window) = app.get_webview_window("main") {
        if window.emit("reed://request-exit-flush", exit_gen).is_err() {
            state.mark_allow_exit();
            app.exit(0);
            return;
        }

        let app_handle = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2500));
            let Some(state) = app_handle.try_state::<AppState>() else {
                return;
            };
            if cancel_timed_out_exit(&state, exit_gen) {
                // Prefer leaving the reader available over dropping a slow or
                // unacknowledged position flush.
                show_and_focus_main_window(&app_handle);
            }
        });
    } else {
        state.mark_allow_exit();
        app.exit(0);
    }
}

pub fn setup_tray(app: &App) -> Result<(), String> {
    let show_item = MenuItem::with_id(app, "tray_show", "显示主窗口", true, None::<&str>)
        .map_err(|err| err.to_string())?;
    let unlock_item = MenuItem::with_id(
        app,
        "tray_unlock",
        "解锁窗口 (Ctrl+Alt+L)",
        true,
        None::<&str>,
    )
    .map_err(|err| err.to_string())?;
    let reset_item =
        MenuItem::with_id(app, "tray_reset_window", "恢复常规窗口", true, None::<&str>)
            .map_err(|err| err.to_string())?;
    let separator = PredefinedMenuItem::separator(app).map_err(|err| err.to_string())?;
    let quit_item = MenuItem::with_id(app, "tray_quit", "退出 留白 · Reed", true, None::<&str>)
        .map_err(|err| err.to_string())?;
    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &unlock_item,
            &reset_item,
            &separator,
            &quit_item,
        ],
    )
    .map_err(|err| err.to_string())?;

    let main_window = app.get_webview_window("main");
    let taskbar_is_light = is_system_taskbar_light(main_window.as_ref());
    let icon = tray_icon_for_taskbar(taskbar_is_light)
        .ok()
        .or_else(|| app.default_window_icon().cloned())
        .ok_or_else(|| "No tray icon resource available".to_string())?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("留白 · Reed")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray_show" => show_and_focus_main_window(app),
            "tray_unlock" => crate::window_mode::unlock_window_lock_and_focus(app),
            "tray_reset_window" => crate::window_mode::reset_window_mode_from_system(app),
            "tray_quit" => begin_graceful_exit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_and_focus_main_window(tray.app_handle());
            }
        })
        .build(app)
        .map(|_| ())
        .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_embedded_light_and_dark_tray_icons() {
        let light = tray_icon_for_taskbar(true).expect("decode light tray png");
        assert_eq!(light.width(), 32);
        assert_eq!(light.height(), 32);
        assert_eq!(light.rgba().len(), 32 * 32 * 4);

        let dark = tray_icon_for_taskbar(false).expect("decode dark tray png");
        assert_eq!(dark.width(), 32);
        assert_eq!(dark.height(), 32);
        assert_eq!(dark.rgba().len(), 32 * 32 * 4);
    }

    #[test]
    fn timed_out_graceful_exit_cancels_and_allows_retry() {
        let temp = tempfile::TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("exit-timeout.json"));
        let first = state.try_begin_exit().expect("exit starts");

        assert!(cancel_timed_out_exit(&state, first));
        assert!(!state.is_exit_generation_active(first));

        let retry = state.try_begin_exit().expect("exit can be retried");
        assert!(retry > first);
        assert!(state.is_exit_generation_active(retry));
    }

    #[test]
    fn stale_exit_timeout_does_not_cancel_a_newer_exit_attempt() {
        let temp = tempfile::TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("stale-exit-timeout.json"));
        let first = state.try_begin_exit().expect("first exit starts");
        state.cancel_exit();
        let retry = state.try_begin_exit().expect("retry starts");

        assert!(!cancel_timed_out_exit(&state, first));
        assert!(state.is_exit_generation_active(retry));
    }
}
