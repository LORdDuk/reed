use std::sync::Mutex;

use reader_core::{TransparencyMode, WindowPreferences};
use serde::{Deserialize, Serialize};
#[cfg(desktop)]
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalSize};

#[cfg(any(desktop, test))]
pub const NORMAL_MIN_WIDTH: f64 = 840.0;
#[cfg(any(desktop, test))]
pub const NORMAL_MIN_HEIGHT: f64 = 560.0;
#[cfg(any(desktop, test))]
pub const BORDERLESS_MIN_WIDTH: f64 = 320.0;
#[cfg(any(desktop, test))]
pub const BORDERLESS_MIN_HEIGHT: f64 = 160.0;

#[cfg(any(desktop, test))]
pub const LOCK_HANDLE_HALF_WIDTH_LOGICAL: f64 = 102.0;
#[cfg(any(desktop, test))]
pub const LOCK_HANDLE_TOP_LOGICAL: f64 = 0.0;
#[cfg(any(desktop, test))]
pub const LOCK_HANDLE_BOTTOM_LOGICAL: f64 = 40.0;

/// Check whether a physical screen coordinate lies inside the top-center movable handle
/// displayed while Window Lock (click-through) is active.
#[cfg(any(desktop, test))]
pub fn cursor_in_lock_handle(
    cursor_x: i32,
    cursor_y: i32,
    win_left: i32,
    win_top: i32,
    win_right: i32,
    win_bottom: i32,
    scale: f64,
) -> bool {
    if win_right <= win_left || win_bottom <= win_top {
        return false;
    }
    let eff_scale = if scale.is_finite() && scale > 0.1 {
        scale
    } else {
        1.0
    };
    let center_x = f64::from(win_left) + (f64::from(win_right - win_left) / 2.0);
    let half_w = LOCK_HANDLE_HALF_WIDTH_LOGICAL * eff_scale;
    let top_y = f64::from(win_top) + LOCK_HANDLE_TOP_LOGICAL * eff_scale;
    let bottom_y =
        (f64::from(win_top) + LOCK_HANDLE_BOTTOM_LOGICAL * eff_scale).min(f64::from(win_bottom));

    let cx = f64::from(cursor_x);
    let cy = f64::from(cursor_y);
    cx >= center_x - half_w && cx <= center_x + half_w && cy >= top_y && cy <= bottom_y
}

/// Tracks pointer interaction with the locked movable handle so:
/// - hovering over the handle (button up) enables mouse input over the handle;
/// - dragging started inside the handle stays interactive even if the cursor briefly outruns it;
/// - dragging started in an underlying app outside the handle stays click-through.
#[cfg(any(desktop, test))]
#[derive(Debug, Default)]
pub struct LockHandleInteraction {
    dragging_handle: bool,
    dragging_outside: bool,
    prev_down: bool,
}

#[cfg(any(desktop, test))]
impl LockHandleInteraction {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, in_handle: bool, lbutton_down: bool, overlay_open: bool) -> bool {
        let just_pressed = lbutton_down && !self.prev_down;
        let just_released = !lbutton_down && self.prev_down;
        self.prev_down = lbutton_down;

        if just_pressed {
            if overlay_open || in_handle {
                self.dragging_handle = true;
                self.dragging_outside = false;
            } else {
                self.dragging_handle = false;
                self.dragging_outside = true;
            }
        } else if just_released {
            self.dragging_handle = false;
            self.dragging_outside = false;
        }

        if overlay_open || self.dragging_handle {
            true
        } else if self.dragging_outside {
            false
        } else {
            in_handle
        }
    }
}

#[cfg(desktop)]
pub const EVENT_WINDOW_MODE_CHANGED: &str = "reed://window-mode-changed";

#[cfg(windows)]
const HOTKEY_TOGGLE_WINDOW_LOCK_ID: i32 = 1;

/// Full runtime window mode state exposed to the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowModeSnapshot {
    pub borderless: bool,
    pub transparency_mode: TransparencyMode,
    pub background_opacity: u8,
    pub full_opacity: u8,
    pub text_halo: bool,
    pub always_on_top: bool,
    pub window_locked: bool,
    pub click_through_on_window_lock: bool,
    pub global_hotkey_active: bool,
}

impl Default for WindowModeSnapshot {
    fn default() -> Self {
        Self::from_preferences(WindowPreferences::default())
    }
}

impl WindowModeSnapshot {
    pub fn from_preferences(prefs: WindowPreferences) -> Self {
        let p = prefs.sanitized();
        Self {
            borderless: false,
            transparency_mode: p.transparency_mode,
            background_opacity: p.background_opacity,
            full_opacity: p.full_opacity,
            text_halo: p.text_halo,
            always_on_top: p.always_on_top,
            window_locked: false,
            click_through_on_window_lock: p.click_through_on_window_lock,
            global_hotkey_active: false,
        }
    }

    pub fn to_preferences(&self) -> WindowPreferences {
        WindowPreferences {
            transparency_mode: self.transparency_mode,
            background_opacity: self.background_opacity,
            full_opacity: self.full_opacity,
            text_halo: self.text_halo,
            always_on_top: self.always_on_top,
            click_through_on_window_lock: self.click_through_on_window_lock,
        }
        .sanitized()
    }
}

/// Partial update patch sent from the frontend when adjusting window modes.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowModePatch {
    pub borderless: Option<bool>,
    pub transparency_mode: Option<TransparencyMode>,
    pub background_opacity: Option<u8>,
    pub full_opacity: Option<u8>,
    pub text_halo: Option<bool>,
    pub always_on_top: Option<bool>,
    pub window_locked: Option<bool>,
    pub click_through_on_window_lock: Option<bool>,
}

/// Authoritative native window flags derived from a `WindowModeSnapshot`.
#[cfg(any(desktop, test))]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NativeWindowFlags {
    pub resizable: bool,
    pub always_on_top: bool,
    pub ignore_cursor_events: bool,
    pub shadow: bool,
    pub min_width: f64,
    pub min_height: f64,
}

#[cfg(any(desktop, test))]
pub fn compute_native_flags(snapshot: &WindowModeSnapshot) -> NativeWindowFlags {
    let lock_click_through = snapshot.window_locked && snapshot.click_through_on_window_lock;
    let shadow = !snapshot.borderless
        && (snapshot.transparency_mode == TransparencyMode::Off
            || (snapshot.transparency_mode == TransparencyMode::Background
                && snapshot.background_opacity >= 60));
    let (min_width, min_height) = if snapshot.borderless {
        (BORDERLESS_MIN_WIDTH, BORDERLESS_MIN_HEIGHT)
    } else {
        (NORMAL_MIN_WIDTH, NORMAL_MIN_HEIGHT)
    };
    NativeWindowFlags {
        resizable: !snapshot.window_locked,
        always_on_top: snapshot.always_on_top,
        ignore_cursor_events: lock_click_through,
        shadow,
        min_width,
        min_height,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PreLockSnapshot {
    borderless: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransitionOutcome {
    pub changed: bool,
    pub persisted_changed: bool,
    pub entering_borderless: bool,
    pub exiting_borderless: bool,
    pub unlocked_from_lock: bool,
}

#[cfg(windows)]
type MonitorHandle = std::sync::Arc<std::sync::atomic::AtomicBool>;

#[derive(Debug)]
struct WindowModeInner {
    snapshot: WindowModeSnapshot,
    pre_lock: Option<PreLockSnapshot>,
    #[cfg(desktop)]
    pre_borderless_size: Option<(u32, u32)>,
    #[cfg(windows)]
    click_through_monitor: Option<MonitorHandle>,
}

/// Shared managed state for desktop window modes, lock snapshots, and global hotkey lifecycle.
pub struct WindowModeState {
    inner: Mutex<WindowModeInner>,
    /// Serializes preview/persist/apply transactions across UI and system reset commands.
    pub command_serialization_lock: Mutex<()>,
    #[cfg(desktop)]
    native_apply_lock: Mutex<()>,
    #[cfg(windows)]
    overlay_interactive: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(windows)]
    scale_factor_bits: std::sync::Arc<std::sync::atomic::AtomicU64>,
    #[cfg(windows)]
    monitor_generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
    #[cfg(windows)]
    hotkey_thread_id: std::sync::Arc<std::sync::atomic::AtomicU32>,
    #[cfg(windows)]
    shutdown_requested: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl WindowModeState {
    pub fn from_persisted(prefs: WindowPreferences) -> Self {
        Self {
            inner: Mutex::new(WindowModeInner {
                snapshot: WindowModeSnapshot::from_preferences(prefs),
                pre_lock: None,
                #[cfg(desktop)]
                pre_borderless_size: None,
                #[cfg(windows)]
                click_through_monitor: None,
            }),
            command_serialization_lock: Mutex::new(()),
            #[cfg(desktop)]
            native_apply_lock: Mutex::new(()),
            #[cfg(windows)]
            overlay_interactive: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(windows)]
            scale_factor_bits: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(
                1.0_f64.to_bits(),
            )),
            #[cfg(windows)]
            monitor_generation: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            #[cfg(windows)]
            hotkey_thread_id: std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0)),
            #[cfg(windows)]
            shutdown_requested: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn set_scale_factor(&self, scale: f64) {
        #[cfg(windows)]
        {
            let valid = if scale.is_finite() && scale > 0.0 {
                scale.max(0.5)
            } else {
                1.0
            };
            self.scale_factor_bits
                .store(valid.to_bits(), std::sync::atomic::Ordering::Release);
        }
        #[cfg(not(windows))]
        let _ = scale;
    }

    pub fn set_lock_overlay_interactive(&self, active: bool) {
        #[cfg(windows)]
        self.overlay_interactive
            .store(active, std::sync::atomic::Ordering::Release);
        #[cfg(not(windows))]
        let _ = active;
    }

    pub fn snapshot(&self) -> WindowModeSnapshot {
        self.inner
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .snapshot
            .clone()
    }

    #[cfg(any(desktop, test))]
    pub fn is_borderless_or_locked(&self) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        guard.snapshot.borderless || guard.snapshot.window_locked
    }

    pub fn preview_persisted_preferences(
        &self,
        patch: &WindowModePatch,
    ) -> (WindowPreferences, bool) {
        let guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        let mut simulated = guard.snapshot.clone();
        let prev_prefs = simulated.to_preferences();
        if let Some(mode) = patch.transparency_mode {
            simulated.transparency_mode = mode;
        }
        if let Some(bg) = patch.background_opacity {
            simulated.background_opacity = bg.min(95);
        }
        if let Some(full) = patch.full_opacity {
            simulated.full_opacity = full.clamp(15, 95);
        }
        if let Some(halo) = patch.text_halo {
            simulated.text_halo = halo;
        }
        if let Some(on_top) = patch.always_on_top {
            simulated.always_on_top = on_top;
        }
        if let Some(click_through) = patch.click_through_on_window_lock {
            simulated.click_through_on_window_lock = click_through;
        }
        let was_locked = simulated.window_locked;
        let explicit_borderless = patch.borderless;
        if let Some(want_locked) = patch.window_locked {
            if want_locked && !was_locked {
                simulated.window_locked = true;
                simulated.borderless = true;
            } else if !want_locked && was_locked {
                simulated.window_locked = false;
                if let Some(saved) = guard.pre_lock {
                    simulated.borderless = explicit_borderless.unwrap_or(saved.borderless);
                } else if let Some(b) = explicit_borderless {
                    simulated.borderless = b;
                }
            }
        } else if let Some(b) = explicit_borderless {
            if !simulated.window_locked {
                simulated.borderless = b;
            }
        }
        let next_prefs = simulated.to_preferences();
        (next_prefs.clone(), next_prefs != prev_prefs)
    }

    pub fn apply_patch(&self, patch: WindowModePatch) -> (WindowModeSnapshot, TransitionOutcome) {
        let mut guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        self.apply_patch_locked(&mut guard, patch)
    }

    fn apply_patch_locked(
        &self,
        guard: &mut WindowModeInner,
        patch: WindowModePatch,
    ) -> (WindowModeSnapshot, TransitionOutcome) {
        let prev_snapshot = guard.snapshot.clone();
        let prev_prefs = prev_snapshot.to_preferences();
        let was_borderless = prev_snapshot.borderless;
        let was_locked = prev_snapshot.window_locked;

        if let Some(mode) = patch.transparency_mode {
            guard.snapshot.transparency_mode = mode;
        }
        if let Some(bg) = patch.background_opacity {
            guard.snapshot.background_opacity = bg.min(95);
        }
        if let Some(full) = patch.full_opacity {
            guard.snapshot.full_opacity = full.clamp(15, 95);
        }
        if let Some(halo) = patch.text_halo {
            guard.snapshot.text_halo = halo;
        }
        if let Some(on_top) = patch.always_on_top {
            guard.snapshot.always_on_top = on_top;
        }
        if let Some(click_through) = patch.click_through_on_window_lock {
            guard.snapshot.click_through_on_window_lock = click_through;
        }

        let explicit_borderless = patch.borderless;
        if let Some(want_locked) = patch.window_locked {
            if want_locked && !was_locked {
                guard.pre_lock = Some(PreLockSnapshot {
                    borderless: prev_snapshot.borderless,
                });
                guard.snapshot.window_locked = true;
                guard.snapshot.borderless = true;
            } else if !want_locked && was_locked {
                guard.snapshot.window_locked = false;
                if let Some(saved) = guard.pre_lock.take() {
                    guard.snapshot.borderless = explicit_borderless.unwrap_or(saved.borderless);
                } else if let Some(b) = explicit_borderless {
                    guard.snapshot.borderless = b;
                }
            }
        } else if let Some(b) = explicit_borderless {
            if !guard.snapshot.window_locked {
                guard.snapshot.borderless = b;
            }
        }

        let next_snapshot = guard.snapshot.clone();
        let outcome = TransitionOutcome {
            changed: next_snapshot != prev_snapshot,
            persisted_changed: next_snapshot.to_preferences() != prev_prefs,
            entering_borderless: !was_borderless && next_snapshot.borderless,
            exiting_borderless: was_borderless && !next_snapshot.borderless,
            unlocked_from_lock: was_locked && !next_snapshot.window_locked,
        };
        if !next_snapshot.window_locked {
            self.set_lock_overlay_interactive(false);
        }
        (next_snapshot, outcome)
    }

    #[cfg(any(desktop, test))]
    pub fn toggle_window_lock(&self) -> (WindowModeSnapshot, TransitionOutcome) {
        let mut guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        let locked = guard.snapshot.window_locked;
        self.apply_patch_locked(
            &mut guard,
            WindowModePatch {
                window_locked: Some(!locked),
                ..WindowModePatch::default()
            },
        )
    }

    #[cfg(any(desktop, test))]
    pub fn unlock_if_locked(&self) -> Option<(WindowModeSnapshot, TransitionOutcome)> {
        let mut guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        if !guard.snapshot.window_locked {
            return None;
        }
        Some(self.apply_patch_locked(
            &mut guard,
            WindowModePatch {
                window_locked: Some(false),
                ..WindowModePatch::default()
            },
        ))
    }

    pub fn reset_all(&self) -> (WindowModeSnapshot, TransitionOutcome) {
        let mut guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        let prev_snapshot = guard.snapshot.clone();
        let prev_prefs = prev_snapshot.to_preferences();
        let hotkey_active = prev_snapshot.global_hotkey_active;
        guard.pre_lock = None;
        guard.snapshot = WindowModeSnapshot {
            global_hotkey_active: hotkey_active,
            ..WindowModeSnapshot::default()
        };
        let next_snapshot = guard.snapshot.clone();
        let outcome = TransitionOutcome {
            changed: next_snapshot != prev_snapshot,
            persisted_changed: next_snapshot.to_preferences() != prev_prefs,
            entering_borderless: !prev_snapshot.borderless && next_snapshot.borderless,
            exiting_borderless: prev_snapshot.borderless && !next_snapshot.borderless,
            unlocked_from_lock: prev_snapshot.window_locked && !next_snapshot.window_locked,
        };
        self.set_lock_overlay_interactive(false);
        (next_snapshot, outcome)
    }

    #[cfg(desktop)]
    fn set_pre_borderless_size(&self, size: (u32, u32)) {
        let mut guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        if guard.pre_borderless_size.is_none() {
            guard.pre_borderless_size = Some(size);
        }
    }

    #[cfg(desktop)]
    fn take_pre_borderless_size(&self) -> Option<(u32, u32)> {
        self.inner
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .pre_borderless_size
            .take()
    }

    #[cfg(windows)]
    fn set_hotkey_active(&self, active: bool) {
        let mut guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        guard.snapshot.global_hotkey_active = active;
    }

    #[cfg(windows)]
    pub fn start_global_hotkey(&self, app: AppHandle) {
        use std::sync::atomic::Ordering;
        use std::sync::{mpsc, Arc};
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

        let hotkey_tid_worker = Arc::clone(&self.hotkey_thread_id);
        let shutdown_worker = Arc::clone(&self.shutdown_requested);
        let (tx, rx) = mpsc::sync_channel::<bool>(1);
        let spawn_result = std::thread::Builder::new()
            .name("reed-hotkey".to_string())
            .spawn(move || {
                // SAFETY: Calls Win32 `GetCurrentThreadId` and registers a process-local
                // global hotkey `Ctrl+Alt+L` on this thread's message queue.
                let tid = unsafe { GetCurrentThreadId() };
                let ok = unsafe {
                    RegisterHotKey(
                        std::ptr::null_mut(),
                        HOTKEY_TOGGLE_WINDOW_LOCK_ID,
                        MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                        u32::from(b'L'),
                    ) != 0
                };
                if ok {
                    hotkey_tid_worker.store(tid, Ordering::Release);
                    if shutdown_worker.load(Ordering::Acquire) {
                        hotkey_tid_worker.store(0, Ordering::Release);
                        // SAFETY: Matches the successful `RegisterHotKey` call on this thread.
                        unsafe {
                            UnregisterHotKey(std::ptr::null_mut(), HOTKEY_TOGGLE_WINDOW_LOCK_ID);
                        }
                        let _ = tx.send(false);
                        return;
                    }
                }
                let _ = tx.send(ok);
                if !ok {
                    return;
                }

                // SAFETY: Standard Win32 message loop for receiving `WM_HOTKEY` / `WM_QUIT`.
                let mut msg: MSG = unsafe { std::mem::zeroed() };
                while !shutdown_worker.load(Ordering::Acquire)
                    && unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0
                {
                    if msg.message == WM_HOTKEY
                        && msg.wParam == HOTKEY_TOGGLE_WINDOW_LOCK_ID as usize
                    {
                        toggle_window_lock_from_system(&app);
                    }
                }

                hotkey_tid_worker.store(0, Ordering::Release);
                // SAFETY: Matches the successful `RegisterHotKey` call on this thread.
                unsafe {
                    UnregisterHotKey(std::ptr::null_mut(), HOTKEY_TOGGLE_WINDOW_LOCK_ID);
                }
            });

        if spawn_result.is_ok() {
            if let Ok(ok) = rx.recv_timeout(std::time::Duration::from_secs(2)) {
                self.set_hotkey_active(ok && !self.shutdown_requested.load(Ordering::Acquire));
                if !ok {
                    eprintln!("Failed to register global hotkey Ctrl+Alt+L (may be in use).");
                }
            }
        }
    }

    #[cfg(not(windows))]
    #[allow(dead_code)]
    pub fn start_global_hotkey(&self, _app: tauri::AppHandle) {}

    #[cfg(windows)]
    pub fn stop_click_through_monitor(&self) {
        use std::sync::atomic::Ordering;
        self.overlay_interactive.store(false, Ordering::Release);
        self.monitor_generation.fetch_add(1, Ordering::AcqRel);
        let taken = self
            .inner
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .click_through_monitor
            .take();
        if let Some(stop_flag) = taken {
            stop_flag.store(true, Ordering::Release);
        }
    }

    #[cfg(windows)]
    pub fn sync_click_through_monitor(&self, app: &AppHandle, enable: bool) {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::time::Duration;
        use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetCursorPos, GetWindowLongW, GetWindowRect, IsWindow, SetWindowLongW, GWL_EXSTYLE,
            WS_EX_LAYERED, WS_EX_TRANSPARENT,
        };

        if !enable {
            self.stop_click_through_monitor();
            return;
        }

        let Some(window) = app.get_webview_window("main") else {
            return;
        };
        let Ok(raw_hwnd) = window.hwnd() else {
            return;
        };
        if let Ok(scale) = window.scale_factor() {
            self.set_scale_factor(scale);
        }

        let (stop_flag, my_gen) = {
            let mut guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
            if !guard.snapshot.window_locked || !guard.snapshot.click_through_on_window_lock {
                return;
            }
            if guard.click_through_monitor.is_some() {
                return;
            }
            let my_gen = self.monitor_generation.fetch_add(1, Ordering::AcqRel) + 1;
            let stop_flag = Arc::new(AtomicBool::new(false));
            guard.click_through_monitor = Some(Arc::clone(&stop_flag));
            (stop_flag, my_gen)
        };

        let hwnd_val = raw_hwnd.0 as isize;
        let stop_worker = Arc::clone(&stop_flag);
        let gen_worker = Arc::clone(&self.monitor_generation);
        let scale_bits_worker = Arc::clone(&self.scale_factor_bits);
        let overlay_worker = Arc::clone(&self.overlay_interactive);
        let app_worker = app.clone();

        let spawned = std::thread::Builder::new()
            .name("reed-lock-handle".to_string())
            .spawn(move || {
                let mut interaction = LockHandleInteraction::new();
                let mut currently_interactive = false;
                let hwnd = hwnd_val as HWND;

                while !stop_worker.load(Ordering::Acquire)
                    && gen_worker.load(Ordering::Acquire) == my_gen
                {
                    // SAFETY: `IsWindow` is safe to probe for window liveness before geometry queries.
                    if unsafe { IsWindow(hwnd) } == 0 {
                        break;
                    }
                    let mut pt = POINT { x: 0, y: 0 };
                    let mut rect = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    // SAFETY: `pt` and `rect` are valid stack structs, and `hwnd` belongs to this process.
                    let has_geo = unsafe {
                        GetCursorPos(&mut pt) != 0 && GetWindowRect(hwnd, &mut rect) != 0
                    };
                    let lbutton_down = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) < 0 };
                    let scale = f64::from_bits(scale_bits_worker.load(Ordering::Acquire)).max(0.5);
                    let in_handle = has_geo
                        && cursor_in_lock_handle(
                            pt.x,
                            pt.y,
                            rect.left,
                            rect.top,
                            rect.right,
                            rect.bottom,
                            scale,
                        );
                    let want_interactive = interaction.update(
                        in_handle,
                        lbutton_down,
                        overlay_worker.load(Ordering::Acquire),
                    );

                    if want_interactive != currently_interactive {
                        let stop_apply = Arc::clone(&stop_worker);
                        let gen_apply = Arc::clone(&gen_worker);
                        let _ = app_worker.run_on_main_thread(move || {
                            if stop_apply.load(Ordering::Acquire)
                                || gen_apply.load(Ordering::Acquire) != my_gen
                            {
                                return;
                            }
                            let main_hwnd = hwnd_val as HWND;
                            // SAFETY: Runs on the HWND-owning main thread; checks liveness and
                            // toggles only `WS_EX_TRANSPARENT` while preserving `WS_EX_LAYERED`.
                            unsafe {
                                if IsWindow(main_hwnd) == 0 {
                                    return;
                                }
                                let ex_style = GetWindowLongW(main_hwnd, GWL_EXSTYLE) as u32;
                                let next_style = if want_interactive {
                                    (ex_style | WS_EX_LAYERED) & !WS_EX_TRANSPARENT
                                } else {
                                    ex_style | WS_EX_LAYERED | WS_EX_TRANSPARENT
                                };
                                if next_style != ex_style {
                                    SetWindowLongW(main_hwnd, GWL_EXSTYLE, next_style as i32);
                                }
                            }
                        });
                        currently_interactive = want_interactive;
                    }

                    std::thread::sleep(Duration::from_millis(16));
                }
            });

        if spawned.is_err() {
            let mut guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
            if guard
                .click_through_monitor
                .as_ref()
                .is_some_and(|existing| Arc::ptr_eq(existing, &stop_flag))
            {
                guard.click_through_monitor = None;
            }
        }
    }

    #[cfg(windows)]
    pub fn shutdown(&self) {
        use std::sync::atomic::Ordering;
        self.shutdown_requested.store(true, Ordering::Release);
        self.stop_click_through_monitor();
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};

        {
            let mut guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
            guard.snapshot.global_hotkey_active = false;
        }
        let tid = self.hotkey_thread_id.swap(0, Ordering::AcqRel);
        if tid != 0 {
            // SAFETY: Posts `WM_QUIT` to the live hotkey message thread so it unregisters cleanly.
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
    }

    #[cfg(not(windows))]
    #[allow(dead_code)]
    pub fn shutdown(&self) {}
}

#[cfg(desktop)]
pub fn apply_native_window_state(
    app: &AppHandle,
    state: &WindowModeState,
    _snapshot: &WindowModeSnapshot,
    entering_borderless: bool,
    exiting_borderless: bool,
) {
    let _apply_guard = state
        .native_apply_lock
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if let Ok(scale) = window.scale_factor() {
        state.set_scale_factor(scale);
    }
    let latest = state.snapshot();
    let flags = compute_native_flags(&latest);

    if entering_borderless {
        if let Ok(size) = window.inner_size() {
            if size.width > 0 && size.height > 0 {
                state.set_pre_borderless_size((size.width, size.height));
            }
        }
    }

    let _ = window.set_min_size(Some(LogicalSize::new(flags.min_width, flags.min_height)));

    if exiting_borderless {
        let saved = state.take_pre_borderless_size();
        let scale = window.scale_factor().unwrap_or(1.0).max(0.5);
        let current = window.inner_size().ok();
        let too_small = current.is_some_and(|s| {
            (f64::from(s.width) / scale) + 1.0 < NORMAL_MIN_WIDTH
                || (f64::from(s.height) / scale) + 1.0 < NORMAL_MIN_HEIGHT
        });
        if too_small {
            if let Some((w, h)) = saved {
                let min_pw = (NORMAL_MIN_WIDTH * scale).ceil() as u32;
                let min_ph = (NORMAL_MIN_HEIGHT * scale).ceil() as u32;
                let _ = window.set_size(PhysicalSize::new(w.max(min_pw), h.max(min_ph)));
            } else {
                let _ = window.set_size(LogicalSize::new(NORMAL_MIN_WIDTH, NORMAL_MIN_HEIGHT));
            }
        }
    }

    let _ = window.set_resizable(flags.resizable);
    let _ = window.set_always_on_top(flags.always_on_top);
    let _ = window.set_shadow(flags.shadow);

    #[cfg(windows)]
    {
        if !flags.ignore_cursor_events {
            state.stop_click_through_monitor();
            let _ = window.set_ignore_cursor_events(false);
        } else {
            let _ = window.set_ignore_cursor_events(true);
            state.sync_click_through_monitor(app, true);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = window.set_ignore_cursor_events(flags.ignore_cursor_events);
    }
}

#[cfg(mobile)]
#[allow(dead_code)]
pub fn apply_native_window_state(
    _app: &tauri::AppHandle,
    _state: &WindowModeState,
    _snapshot: &WindowModeSnapshot,
    _entering_borderless: bool,
    _exiting_borderless: bool,
) {
}

#[cfg(desktop)]
pub fn apply_initial_window_state(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let _ = window.set_background_color(Some(tauri::window::Color(0, 0, 0, 0)));
    if let Some(state) = app.try_state::<WindowModeState>() {
        if let Ok(scale) = window.scale_factor() {
            state.set_scale_factor(scale);
        }
        let snapshot = state.snapshot();
        apply_native_window_state(app, &state, &snapshot, false, false);
    }
}

#[cfg(desktop)]
pub fn emit_window_mode(app: &AppHandle, snapshot: &WindowModeSnapshot) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.emit(EVENT_WINDOW_MODE_CHANGED, snapshot);
    }
}

#[cfg(desktop)]
pub fn toggle_window_lock_from_system(app: &AppHandle) {
    let Some(state) = app.try_state::<WindowModeState>() else {
        return;
    };
    let (snapshot, outcome) = state.toggle_window_lock();
    apply_native_window_state(
        app,
        &state,
        &snapshot,
        outcome.entering_borderless,
        outcome.exiting_borderless,
    );
    if outcome.unlocked_from_lock {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
    }
    emit_window_mode(app, &snapshot);
}

#[cfg(desktop)]
pub fn unlock_if_window_locked(app: &AppHandle) -> bool {
    let Some(state) = app.try_state::<WindowModeState>() else {
        return false;
    };
    let Some((snapshot, outcome)) = state.unlock_if_locked() else {
        return false;
    };
    apply_native_window_state(
        app,
        &state,
        &snapshot,
        outcome.entering_borderless,
        outcome.exiting_borderless,
    );
    emit_window_mode(app, &snapshot);
    true
}

#[cfg(desktop)]
pub fn unlock_window_lock_and_focus(app: &AppHandle) {
    let _ = unlock_if_window_locked(app);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

#[cfg(desktop)]
pub fn reset_window_mode_from_system(app: &AppHandle) {
    let Some(wm_state) = app.try_state::<WindowModeState>() else {
        return;
    };
    let _transaction = wm_state
        .command_serialization_lock
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let (snapshot, outcome) = wm_state.reset_all();
    if let Some(app_state) = app.try_state::<crate::state::AppState>() {
        if let Ok(mut session) = app_state.session.lock() {
            let prefs = snapshot.to_preferences();
            let _ = session
                .store
                .update_and_save(|persisted| persisted.set_window_preferences(prefs));
        }
    }
    apply_native_window_state(
        app,
        &wm_state,
        &snapshot,
        outcome.entering_borderless,
        outcome.exiting_borderless,
    );
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
    emit_window_mode(app, &snapshot);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_native_flags_covers_normal_transparent_and_lock_states() {
        let normal = WindowModeSnapshot::default();
        assert_eq!(
            compute_native_flags(&normal),
            NativeWindowFlags {
                resizable: true,
                always_on_top: false,
                ignore_cursor_events: false,
                shadow: true,
                min_width: NORMAL_MIN_WIDTH,
                min_height: NORMAL_MIN_HEIGHT,
            }
        );

        let bg_high = WindowModeSnapshot {
            transparency_mode: TransparencyMode::Background,
            background_opacity: 60,
            ..normal.clone()
        };
        assert!(compute_native_flags(&bg_high).shadow);

        let bg_low = WindowModeSnapshot {
            transparency_mode: TransparencyMode::Background,
            background_opacity: 59,
            ..normal.clone()
        };
        assert!(!compute_native_flags(&bg_low).shadow);

        let full_tr = WindowModeSnapshot {
            transparency_mode: TransparencyMode::Full,
            full_opacity: 65,
            ..normal.clone()
        };
        assert!(!compute_native_flags(&full_tr).shadow);

        let locked_click_through = WindowModeSnapshot {
            borderless: true,
            window_locked: true,
            click_through_on_window_lock: true,
            always_on_top: false,
            ..normal.clone()
        };
        let lcf = compute_native_flags(&locked_click_through);
        assert!(!lcf.resizable);
        assert!(!lcf.always_on_top);
        assert!(lcf.ignore_cursor_events);
        assert!(!lcf.shadow);
        assert_eq!(lcf.min_width, BORDERLESS_MIN_WIDTH);
        assert_eq!(lcf.min_height, BORDERLESS_MIN_HEIGHT);

        let locked_click_through_pinned = WindowModeSnapshot {
            always_on_top: true,
            ..locked_click_through
        };
        assert!(compute_native_flags(&locked_click_through_pinned).always_on_top);

        let locked_interactive = WindowModeSnapshot {
            borderless: true,
            window_locked: true,
            click_through_on_window_lock: false,
            always_on_top: false,
            ..normal
        };
        let lif = compute_native_flags(&locked_interactive);
        assert!(!lif.resizable);
        assert!(!lif.always_on_top);
        assert!(!lif.ignore_cursor_events);
        assert!(!lif.shadow);
    }

    #[test]
    fn window_lock_restores_pre_lock_borderless_and_never_persists_runtime_lock() {
        let state = WindowModeState::from_persisted(WindowPreferences {
            transparency_mode: TransparencyMode::Background,
            background_opacity: 30,
            full_opacity: 70,
            text_halo: true,
            always_on_top: false,
            click_through_on_window_lock: true,
        });
        assert!(!state.snapshot().borderless);
        assert!(!state.snapshot().window_locked);

        // Lock from normal window -> enters borderless & records pre-lock normal state.
        let (locked, out_lock) = state.toggle_window_lock();
        assert!(locked.window_locked);
        assert!(locked.borderless);
        assert!(out_lock.entering_borderless);
        assert!(!out_lock.persisted_changed);

        // Toggling always_on_top while locked must persist across unlock (decoupled).
        let (pinned_while_locked, out_pin) = state.apply_patch(WindowModePatch {
            always_on_top: Some(true),
            ..WindowModePatch::default()
        });
        assert!(pinned_while_locked.always_on_top);
        assert!(out_pin.persisted_changed);

        // Unlock -> restores normal (non-borderless) window cleanly, keeps always_on_top.
        let (unlocked, out_unlock) = state.toggle_window_lock();
        assert!(!unlocked.window_locked);
        assert!(!unlocked.borderless);
        assert!(unlocked.always_on_top);
        assert!(out_unlock.exiting_borderless);
        assert!(out_unlock.unlocked_from_lock);

        // Enter borderless first, then lock & unlock -> stays borderless!
        let (borderless, _) = state.apply_patch(WindowModePatch {
            borderless: Some(true),
            ..WindowModePatch::default()
        });
        assert!(borderless.borderless);
        let (locked2, _) = state.toggle_window_lock();
        assert!(locked2.window_locked);
        assert!(locked2.borderless);
        let (unlocked2, out_unlock2) = state.unlock_if_locked().expect("was locked");
        assert!(!unlocked2.window_locked);
        assert!(unlocked2.borderless);
        assert!(!out_unlock2.exiting_borderless);

        // Reset restores defaults and preserves hotkey flag.
        let (reset, out_reset) = state.reset_all();
        assert!(!reset.borderless);
        assert!(!reset.window_locked);
        assert_eq!(reset.transparency_mode, TransparencyMode::Off);
        assert!(out_reset.exiting_borderless);
        assert!(out_reset.persisted_changed);
    }

    #[test]
    fn startup_clamps_and_never_auto_locks_or_hides_chrome() {
        let state = WindowModeState::from_persisted(WindowPreferences {
            transparency_mode: TransparencyMode::Full,
            background_opacity: 200,
            full_opacity: 3,
            text_halo: false,
            always_on_top: true,
            click_through_on_window_lock: true,
        });
        let snap = state.snapshot();
        assert_eq!(snap.background_opacity, 95);
        assert_eq!(snap.full_opacity, 15);
        assert!(!snap.borderless);
        assert!(!snap.window_locked);
        assert!(snap.always_on_top);
    }

    #[test]
    fn cursor_in_lock_handle_respects_dpi_and_bounds() {
        // Window at (100, 50) .. (900, 650), width 800, center x = 500.
        // At 1.0x DPI: half width = 102 -> handle x in [398, 602], y in [50, 90].
        assert!(cursor_in_lock_handle(500, 62, 100, 50, 900, 650, 1.0));
        assert!(cursor_in_lock_handle(398, 50, 100, 50, 900, 650, 1.0));
        assert!(cursor_in_lock_handle(602, 90, 100, 50, 900, 650, 1.0));
        assert!(!cursor_in_lock_handle(397, 62, 100, 50, 900, 650, 1.0));
        assert!(!cursor_in_lock_handle(500, 91, 100, 50, 900, 650, 1.0));
        assert!(!cursor_in_lock_handle(500, 49, 100, 50, 900, 650, 1.0));

        // At 1.5x DPI: half width = 153, height = 60 -> x in [347, 653], y in [50, 110].
        assert!(cursor_in_lock_handle(350, 108, 100, 50, 900, 650, 1.5));
        assert!(!cursor_in_lock_handle(340, 70, 100, 50, 900, 650, 1.5));

        // Minimized / invalid rect returns false.
        assert!(!cursor_in_lock_handle(0, 0, 0, 0, 0, 0, 1.0));
    }

    #[test]
    fn lock_handle_interaction_never_hijacks_outside_drags() {
        let mut inter = LockHandleInteraction::new();

        // Idle outside -> click-through.
        assert!(!inter.update(false, false, false));
        // Hover over handle (button up) -> interactive.
        assert!(inter.update(true, false, false));
        // Press inside handle -> stays interactive while dragging even outside handle rect.
        assert!(inter.update(true, true, false));
        assert!(inter.update(false, true, false));
        // Release outside handle -> immediately back to click-through.
        assert!(!inter.update(false, false, false));

        // Press outside handle -> stays click-through even when crossing over handle!
        assert!(!inter.update(false, true, false));
        assert!(!inter.update(true, true, false));
        // Release over handle -> becomes interactive again.
        assert!(inter.update(true, false, false));

        // Open mini-menu popover keeps the window interactive even when cursor moves outside.
        assert!(inter.update(false, false, true));
        assert!(inter.update(false, true, true));
        // Closing popover restores click-through outside handle once released.
        assert!(!inter.update(false, false, false));
    }

    #[test]
    fn preview_persisted_preferences_and_atomic_lock_transitions() {
        let state = WindowModeState::from_persisted(WindowPreferences {
            transparency_mode: TransparencyMode::Off,
            background_opacity: 25,
            full_opacity: 65,
            text_halo: true,
            always_on_top: false,
            click_through_on_window_lock: true,
        });

        let (preview, changed) = state.preview_persisted_preferences(&WindowModePatch {
            full_opacity: Some(50),
            ..WindowModePatch::default()
        });
        assert!(changed);
        assert_eq!(preview.full_opacity, 50);
        // Must NOT mutate state before persistence succeeds.
        assert_eq!(state.snapshot().full_opacity, 65);

        let (locked, lock_outcome) = state.toggle_window_lock();
        assert!(locked.window_locked);
        assert!(locked.borderless);
        assert!(lock_outcome.entering_borderless);

        // Non-mutating preview of unlocking does not mutate lock/borderless or persist borderless.
        let (_unlock_preview, unlock_changed) =
            state.preview_persisted_preferences(&WindowModePatch {
                window_locked: Some(false),
                ..WindowModePatch::default()
            });
        assert!(!unlock_changed);
        assert!(state.snapshot().window_locked);

        let unlocked = state.unlock_if_locked().expect("should unlock");
        assert!(!unlocked.0.window_locked);
        assert!(!unlocked.0.borderless);
        assert!(unlocked.1.unlocked_from_lock);
        assert!(state.unlock_if_locked().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn stop_click_through_monitor_signals_stop_and_bumps_generation_without_blocking() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let state = WindowModeState::from_persisted(WindowPreferences::default());
        let flag = Arc::new(AtomicBool::new(false));
        let gen_before = state.monitor_generation.load(Ordering::Acquire);
        {
            let mut guard = state.inner.lock().unwrap();
            guard.click_through_monitor = Some(Arc::clone(&flag));
        }
        state.stop_click_through_monitor();
        assert!(flag.load(Ordering::Acquire));
        assert!(state.monitor_generation.load(Ordering::Acquire) > gen_before);
        assert!(state.inner.lock().unwrap().click_through_monitor.is_none());
    }

    #[test]
    fn is_borderless_or_locked_recovers_from_poisoned_mutex() {
        use std::sync::Arc;

        let state = Arc::new(WindowModeState::from_persisted(WindowPreferences::default()));
        let _ = state.apply_patch(WindowModePatch {
            borderless: Some(true),
            ..WindowModePatch::default()
        });

        let poisoned_state = Arc::clone(&state);
        let handle = std::thread::spawn(move || {
            let _guard = poisoned_state.inner.lock().unwrap();
            panic!("intentional poison for test");
        });
        assert!(handle.join().is_err());

        assert!(state.snapshot().borderless);
        assert!(state.is_borderless_or_locked());
    }
}
