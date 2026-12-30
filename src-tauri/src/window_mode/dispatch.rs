//! One FIFO for settings, tray and hotkey requests. Only the consumer awaits
//! persistence and the UI callback. The window event loop only enqueues work.
use super::{WindowModePatch, WindowModeSnapshot, WindowModeState};
use reader_core::WindowPreferences;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Manager};
use tokio::sync::{mpsc, oneshot};

type Job = Pin<Box<dyn Future<Output = ()> + Send>>;
type Reply<T> = oneshot::Receiver<Result<T, String>>;

pub(super) struct WindowQueue {
    sender: mpsc::UnboundedSender<Job>,
    stopped: Arc<AtomicBool>,
}

impl WindowQueue {
    pub(super) fn new() -> Self {
        let (sender, mut pending) = mpsc::unbounded_channel::<Job>();
        let stopped = Arc::new(AtomicBool::new(false));
        let closed = stopped.clone();
        tauri::async_runtime::spawn(async move {
            while let Some(job) = pending.recv().await {
                if closed.load(Ordering::Acquire) {
                    break;
                }
                job.await;
            }
        });
        Self { sender, stopped }
    }

    fn submit<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, String>> + Send + 'static,
    ) -> Reply<T> {
        let (reply, result) = oneshot::channel();
        if !self.stopped.load(Ordering::Acquire) {
            // Closing the WebView or dropping a system action's reply doesn't cancel the work.
            let _ = self.sender.send(Box::pin(async move {
                let outcome = work.await;
                if let Err(Err(error)) = reply.send(outcome) {
                    eprintln!("Window operation failed: {error}");
                }
            }));
        }
        result
    }

    pub(super) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }
}

pub(crate) enum Change {
    Patch(WindowModePatch, bool),
    Reset,
    #[cfg(desktop)]
    TrayReset,
    #[cfg(desktop)]
    Reveal,
    #[cfg(windows)]
    ToggleLock,
}

impl Change {
    fn preferences(&self, state: &WindowModeState) -> Option<(WindowPreferences, bool)> {
        match self {
            Self::Patch(patch, relaxed) => {
                let (next, changed) = state.preview_persisted_preferences(patch);
                changed.then_some((next, *relaxed))
            }
            Self::Reset => Some((WindowPreferences::default(), false)),
            #[cfg(desktop)]
            Self::TrayReset => Some((WindowPreferences::default(), false)),
            #[cfg(desktop)]
            Self::Reveal => None,
            #[cfg(windows)]
            Self::ToggleLock => None,
        }
    }

    fn transition(
        self,
        state: &WindowModeState,
    ) -> Option<(WindowModeSnapshot, super::TransitionOutcome)> {
        match self {
            Self::Patch(patch, _) => Some(state.apply_patch(patch)),
            Self::Reset => Some(state.reset_all()),
            #[cfg(desktop)]
            Self::TrayReset => Some(state.reset_all()),
            #[cfg(desktop)]
            Self::Reveal => state.unlock_if_locked(),
            #[cfg(windows)]
            Self::ToggleLock => Some(state.toggle_window_lock()),
        }
    }

    fn apply(self, app: &AppHandle) -> Result<WindowModeSnapshot, String> {
        let state = app.state::<WindowModeState>();
        if state.queue.stopped.load(Ordering::Acquire) {
            return Err("Window is closing".into());
        }
        #[cfg(desktop)]
        let reveal = matches!(self, Self::TrayReset | Self::Reveal);
        #[cfg(desktop)]
        let system = !matches!(self, Self::Patch(..) | Self::Reset);
        let result = self.transition(&state);
        #[cfg(desktop)]
        {
            let mut focus = reveal;
            if let Some((snapshot, outcome)) = &result {
                super::apply_native_window_state(
                    app,
                    &state,
                    snapshot,
                    outcome.entering_borderless,
                    outcome.exiting_borderless,
                );
                if system {
                    focus |= outcome.unlocked_from_lock;
                    super::emit_window_mode(app, snapshot);
                }
            }
            if focus {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        }
        Ok(result
            .map(|(snapshot, _)| snapshot)
            .unwrap_or_else(|| state.snapshot()))
    }
}

fn save_preferences(app: AppHandle, prefs: WindowPreferences, relaxed: bool) -> Result<(), String> {
    let state = app.state::<crate::AppState>();
    let mut session = state.session.lock().map_err(|err| err.to_string())?;
    if relaxed {
        session
            .store
            .update_and_save_relaxed(|p| p.set_window_preferences(prefs))
    } else {
        session
            .store
            .update_and_save(|p| p.set_window_preferences(prefs))
    }
    .map_err(|err| err.to_string())
}

async fn process(app: AppHandle, change: Change) -> Result<WindowModeSnapshot, String> {
    let persist = change.preferences(&app.state::<WindowModeState>());
    if let Some((prefs, relaxed)) = persist {
        let handle = app.clone();
        let result =
            crate::commands::run_blocking(move || save_preferences(handle, prefs, relaxed)).await;
        #[cfg(desktop)]
        if matches!(change, Change::TrayReset) {
            // The tray reset is an escape hatch even if the state file is unwritable.
            if let Err(error) = result {
                eprintln!("Could not save tray reset: {error}");
            }
        } else {
            result?;
        }
        #[cfg(mobile)]
        result?;
    }
    #[cfg(desktop)]
    return on_main(&app, move |handle| change.apply(handle)).await;
    #[cfg(mobile)]
    change.apply(&app)
}

#[cfg(desktop)]
async fn on_main<T: Send + 'static>(
    app: &AppHandle,
    work: impl FnOnce(&AppHandle) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (reply, done) = oneshot::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if !handle
            .state::<WindowModeState>()
            .queue
            .stopped
            .load(Ordering::Acquire)
        {
            let _ = reply.send(work(&handle));
        }
    })
    .map_err(|err| err.to_string())?;
    done.await
        .map_err(|_| "Window closed before applying settings".to_string())?
}

fn submit<T: Send + 'static>(
    app: &AppHandle,
    work: impl Future<Output = Result<T, String>> + Send + 'static,
) -> Reply<T> {
    // A second instance can request a reveal before setup has created the window.
    match app.try_state::<WindowModeState>() {
        Some(state) => state.queue.submit(work),
        None => oneshot::channel().1,
    }
}

pub(crate) fn enqueue(app: &AppHandle, change: Change) -> Reply<WindowModeSnapshot> {
    submit(app, process(app.clone(), change))
}

#[cfg(desktop)]
pub(crate) fn save_bounds(app: &AppHandle) -> Reply<()> {
    // Capture while the window is still visible, before a hide/close callback returns.
    crate::capture_live_window_bounds(app);
    submit(app, persist_bounds(app.clone()))
}

#[cfg(desktop)]
pub(crate) fn remember_bounds(app: &AppHandle, enabled: bool) -> Reply<bool> {
    let handle = app.clone();
    submit(app, async move {
        let writer = handle.clone();
        crate::commands::run_blocking(move || {
            crate::commands::set_remember_window_bounds_impl(
                enabled,
                &writer.state::<crate::AppState>(),
            )
        })
        .await?;
        if enabled {
            on_main(&handle, |app| {
                crate::capture_live_window_bounds(app);
                Ok(())
            })
            .await?;
            persist_bounds(handle).await?;
        }
        Ok(enabled)
    })
}

#[cfg(desktop)]
pub(crate) fn reset_bounds(app: &AppHandle) -> Reply<()> {
    let handle = app.clone();
    submit(app, async move {
        on_main(&handle, |app| {
            if let Some(window) = app.get_webview_window("main") {
                if window.is_maximized().unwrap_or(false) {
                    window.unmaximize().map_err(|err| err.to_string())?;
                }
                window
                    .set_size(tauri::LogicalSize::new(
                        f64::from(reader_core::DEFAULT_WINDOW_WIDTH),
                        f64::from(reader_core::DEFAULT_WINDOW_HEIGHT),
                    ))
                    .map_err(|err| err.to_string())?;
                window.center().map_err(|err| err.to_string())?;
                crate::capture_live_window_bounds(app);
            }
            Ok(())
        })
        .await?;
        persist_bounds(handle).await
    })
}

#[cfg(desktop)]
async fn persist_bounds(handle: AppHandle) -> Result<(), String> {
    crate::commands::run_blocking(move || {
        let state = handle.state::<crate::AppState>();
        let mut session = state.session.lock().map_err(|err| err.to_string())?;
        let cached = state.current_cached_window_bounds();
        if session.store.state().remember_window_bounds
            && cached.is_some()
            && session.store.state().saved_window_bounds != cached
        {
            session
                .store
                .update_and_save_relaxed(|p| p.set_saved_window_bounds(cached))
                .map_err(|err| err.to_string())?;
        }
        Ok(())
    })
    .await
}

#[cfg(all(test, desktop))]
mod tests {
    use super::*;
    use std::sync::mpsc as sync;
    use std::time::Duration;

    #[test]
    fn queued_changes_do_not_block_the_window_thread_during_io() {
        let state = Arc::new(WindowModeState::from_persisted(WindowPreferences::default()));
        let (started, ready) = sync::channel();
        let (resume, pending) = oneshot::channel();
        let first = state.queue.submit(async move {
            started.send(()).unwrap();
            pending.await.unwrap();
            Ok(())
        });
        ready.recv_timeout(Duration::from_secs(5)).unwrap();

        // A held-up disk write cannot prevent the UI from queuing a tray reset,
        // handling a synchronous size query, or receiving a hotkey.
        let (sent, received) = sync::channel();
        let ui = state.clone();
        let owner = std::thread::spawn(move || {
            let mut replies = vec![];
            for change in [
                Change::Patch(
                    WindowModePatch {
                        borderless: Some(true),
                        ..Default::default()
                    },
                    false,
                ),
                Change::Patch(
                    WindowModePatch {
                        window_locked: Some(true),
                        ..Default::default()
                    },
                    false,
                ),
                Change::Reveal,
                Change::TrayReset,
            ] {
                let target = ui.clone();
                replies.push(
                    ui.queue
                        .submit(async move { Ok(change.transition(&target).unwrap().0) }),
                );
            }
            sent.send((replies, ui.snapshot())).unwrap();
        });
        let (replies, before) = received.recv_timeout(Duration::from_secs(5)).unwrap();
        owner.join().unwrap();
        assert_eq!(before, WindowModeSnapshot::default());
        resume.send(()).unwrap();
        first.blocking_recv().unwrap().unwrap();
        let results: Vec<_> = replies
            .into_iter()
            .map(|r| r.blocking_recv().unwrap().unwrap())
            .collect();
        assert!(results[0].borderless && !results[0].window_locked);
        assert!(results[1].borderless && results[1].window_locked);
        assert!(results[2].borderless && !results[2].window_locked);
        assert_eq!(results[3], WindowModeSnapshot::default());
    }

    #[cfg(windows)]
    #[test]
    fn concurrent_hotkeys_and_tray_reset_drain_before_shutdown() {
        let state = Arc::new(WindowModeState::from_persisted(WindowPreferences::default()));
        let jobs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut threads = Vec::new();
        for worker in 0..4 {
            let shared = state.clone();
            let count = jobs.clone();
            threads.push(std::thread::spawn(move || {
                for n in 0..64 {
                    let change = match worker {
                        0 => Change::ToggleLock,
                        1 => Change::TrayReset,
                        2 => Change::Reveal,
                        _ => Change::Patch(
                            WindowModePatch {
                                borderless: Some(n % 2 == 0),
                                ..Default::default()
                            },
                            true,
                        ),
                    };
                    let target = shared.clone();
                    let complete = count.clone();
                    drop(shared.queue.submit(async move {
                        let _ = change.transition(&target);
                        let current = target.snapshot();
                        assert!(!current.window_locked || current.borderless);
                        complete.fetch_add(1, Ordering::Relaxed);
                        Ok(())
                    }));
                }
            }));
        }
        for thread in threads {
            thread.join().unwrap();
        }
        let target = state.clone();
        let last = state.queue.submit(async move {
            let (snapshot, _) = Change::TrayReset.transition(&target).unwrap();
            target.shutdown();
            Ok(snapshot)
        });
        assert_eq!(
            last.blocking_recv().unwrap().unwrap(),
            WindowModeSnapshot::default()
        );
        assert_eq!(jobs.load(Ordering::Relaxed), 256);
        let rejected = state
            .queue
            .submit(async { panic!("post-exit task executed") });
        let result: Reply<()> = rejected;
        assert!(result.blocking_recv().is_err());
    }
}
