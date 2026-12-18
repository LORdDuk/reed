use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use reader_core::{
    canonical_display_path, is_supported_document_file, CloseBehavior, MarkdownDialect,
    RawHtmlPolicy, StateStore, WorkspaceScope, WorkspaceSnapshot,
};
use tauri::{AppHandle, Manager};

/// Monotonic `(session_epoch, seq)` stamp so a WebView reload cleanly starts a new epoch
/// while invalidating any stale in-flight requests from prior epochs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct RequestStamp {
    pub session_epoch: u64,
    pub seq: u64,
}

/// Latest registered WebView session epoch and per-epoch request sequence.
#[derive(Debug, Default)]
pub struct RequestTracker {
    pub session_epoch: u64,
    pub latest_request_seq: u64,
}

/// Currently active workspace snapshot paired with its authoritative security scope.
#[derive(Debug, Clone)]
pub struct ActiveWorkspace {
    pub scope: WorkspaceScope,
    pub snapshot: WorkspaceSnapshot,
}

/// Pending out-of-scope relative Markdown navigation awaiting explicit user confirmation.
#[derive(Debug, Clone)]
pub struct PendingRelativeLink {
    pub stamp: RequestStamp,
    pub target_path: PathBuf,
    pub suggested_folder: PathBuf,
    pub fragment: Option<String>,
}

/// Single lock-protected session state combining persisted state and active workspace scope.
pub struct SessionState {
    pub store: StateStore,
    pub active: Option<ActiveWorkspace>,
    pub last_committed: RequestStamp,
    pub pending_relative_link: Option<PendingRelativeLink>,
}

/// Resolved backend action when the user requests to close the main window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseIntent {
    AllowExit,
    PromptUser,
    HideToTray,
    RequestFlushAndExit,
}

/// Shared application state managed by Tauri.
pub struct AppState {
    pub session: Mutex<SessionState>,
    pub request_tracker: Mutex<RequestTracker>,
    pub pending_launch_target: Mutex<Option<PathBuf>>,
    pub tray_available: AtomicBool,
    pub allow_exit: AtomicBool,
    pub exit_in_progress: AtomicBool,
    pub exit_generation: AtomicU64,
}

impl AppState {
    pub fn new(state_file: PathBuf) -> Self {
        Self {
            session: Mutex::new(SessionState {
                store: StateStore::load(state_file),
                active: None,
                last_committed: RequestStamp::default(),
                pending_relative_link: None,
            }),
            request_tracker: Mutex::new(RequestTracker::default()),
            pending_launch_target: Mutex::new(None),
            tray_available: AtomicBool::new(false),
            allow_exit: AtomicBool::new(false),
            exit_in_progress: AtomicBool::new(false),
            exit_generation: AtomicU64::new(0),
        }
    }

    pub fn set_pending_launch_target(&self, path: PathBuf) {
        if let Ok(mut slot) = self.pending_launch_target.lock() {
            *slot = Some(path);
        }
    }

    pub fn take_pending_launch_target(&self) -> Option<PathBuf> {
        self.pending_launch_target
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
    }

    pub fn get_raw_html_policy(&self) -> RawHtmlPolicy {
        self.session
            .lock()
            .map(|guard| guard.store.state().raw_html_policy)
            .unwrap_or_default()
    }

    pub fn current_dialect(&self) -> MarkdownDialect {
        MarkdownDialect {
            raw_html: self.get_raw_html_policy(),
            ..MarkdownDialect::default()
        }
    }

    pub fn set_tray_available(&self, available: bool) {
        self.tray_available.store(available, Ordering::SeqCst);
    }

    pub fn is_tray_available(&self) -> bool {
        self.tray_available.load(Ordering::SeqCst)
    }

    pub fn mark_allow_exit(&self) {
        self.allow_exit.store(true, Ordering::SeqCst);
    }

    pub fn should_allow_exit(&self) -> bool {
        self.allow_exit.load(Ordering::SeqCst)
    }

    pub fn try_begin_exit(&self) -> Option<u64> {
        if !self.exit_in_progress.swap(true, Ordering::SeqCst) {
            Some(self.exit_generation.fetch_add(1, Ordering::SeqCst) + 1)
        } else {
            None
        }
    }

    pub fn cancel_exit(&self) {
        self.exit_generation.fetch_add(1, Ordering::SeqCst);
        self.exit_in_progress.store(false, Ordering::SeqCst);
    }

    pub fn is_exit_generation_active(&self, generation: u64) -> bool {
        self.exit_in_progress.load(Ordering::SeqCst)
            && !self.should_allow_exit()
            && self.exit_generation.load(Ordering::SeqCst) == generation
    }

    pub fn get_close_behavior(&self) -> CloseBehavior {
        self.session
            .lock()
            .map(|guard| guard.store.state().close_behavior)
            .unwrap_or_default()
    }

    pub fn resolve_close_intent(&self) -> CloseIntent {
        if self.should_allow_exit() {
            return CloseIntent::AllowExit;
        }
        match (self.get_close_behavior(), self.is_tray_available()) {
            (CloseBehavior::MinimizeToTray, true) => CloseIntent::HideToTray,
            (CloseBehavior::MinimizeToTray, false) | (CloseBehavior::Exit, _) => {
                CloseIntent::RequestFlushAndExit
            }
            (CloseBehavior::Ask, _) => CloseIntent::PromptUser,
        }
    }

    pub fn begin_new_session(&self) -> RequestStamp {
        let mut tracker = self
            .request_tracker
            .lock()
            .expect("request_tracker mutex poisoned");
        tracker.session_epoch += 1;
        tracker.latest_request_seq = 1;
        RequestStamp {
            session_epoch: tracker.session_epoch,
            seq: 1,
        }
    }

    pub fn register_request(
        &self,
        session_epoch: Option<u64>,
        client_seq: Option<u64>,
    ) -> RequestStamp {
        let mut tracker = self
            .request_tracker
            .lock()
            .expect("request_tracker mutex poisoned");
        if tracker.session_epoch == 0 {
            tracker.session_epoch = 1;
        }

        let epoch = session_epoch.unwrap_or(tracker.session_epoch);
        if epoch < tracker.session_epoch {
            return RequestStamp {
                session_epoch: epoch,
                seq: client_seq.unwrap_or(0),
            };
        }

        if epoch > tracker.session_epoch {
            tracker.session_epoch = epoch;
            tracker.latest_request_seq = client_seq.unwrap_or(1);
            return RequestStamp {
                session_epoch: epoch,
                seq: tracker.latest_request_seq,
            };
        }

        let seq = match client_seq {
            Some(seq) => {
                tracker.latest_request_seq = tracker.latest_request_seq.max(seq);
                seq
            }
            None => {
                tracker.latest_request_seq += 1;
                tracker.latest_request_seq
            }
        };

        RequestStamp {
            session_epoch: epoch,
            seq,
        }
    }

    pub fn is_request_stale(&self, stamp: RequestStamp) -> bool {
        let tracker = self
            .request_tracker
            .lock()
            .expect("request_tracker mutex poisoned");
        stamp
            < RequestStamp {
                session_epoch: tracker.session_epoch,
                seq: tracker.latest_request_seq,
            }
    }

    pub fn get_active_scope(&self) -> Option<WorkspaceScope> {
        self.session
            .lock()
            .ok()
            .and_then(|guard| guard.active.as_ref().map(|a| a.scope.clone()))
    }

    pub fn get_active_workspace(&self) -> Option<ActiveWorkspace> {
        self.session
            .lock()
            .ok()
            .and_then(|guard| guard.active.clone())
    }

    pub fn clear_active_workspace_if_current(&self, stamp: RequestStamp) {
        if let Ok(mut guard) = self.session.lock() {
            if !self.is_request_stale(stamp) && stamp >= guard.last_committed {
                guard.active = None;
                guard.pending_relative_link = None;
                guard.last_committed = stamp;
            }
        }
    }
}

/// Locate the bundled `samples/` directory in dev builds or packaged installations.
pub fn resolve_samples_dir(app: &AppHandle) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    {
        let dev_samples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../samples");
        if dev_samples.is_dir() {
            return Some(dev_samples);
        }
    }

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            let sibling = exe_dir.join("samples");
            if sibling.is_dir() {
                return Some(sibling);
            }
        }
    }

    if let Ok(resource_dir) = app.path().resource_dir() {
        let direct = resource_dir.join("samples");
        if direct.is_dir() {
            return Some(direct);
        }
        let up_samples = resource_dir.join("_up_/samples");
        if up_samples.is_dir() {
            return Some(up_samples);
        }
    }

    None
}

/// Inspect CLI / single-instance arguments and return the first existing directory or supported document.
pub fn extract_launch_target(args: &[String], cwd: Option<&Path>) -> Option<PathBuf> {
    let base_dir = cwd
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok());

    for raw in args.iter().skip(1) {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('-') {
            continue;
        }
        let candidate_raw = Path::new(trimmed);
        let candidate = if candidate_raw.is_absolute() {
            candidate_raw.to_path_buf()
        } else if let Some(ref base) = base_dir {
            base.join(candidate_raw)
        } else {
            candidate_raw.to_path_buf()
        };

        if candidate.exists() && (candidate.is_dir() || is_supported_document_file(&candidate)) {
            return Some(canonical_display_path(&candidate));
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use std::fs;
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn extract_launch_target_resolves_docs_and_folders_and_skips_flags() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let note = docs.join("readme.md");
        let pdf = docs.join("paper.pdf");
        let exe = docs.join("helper.exe");
        fs::write(&note, "# Hello").unwrap();
        fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").unwrap();
        fs::write(&exe, b"MZ").unwrap();

        let args_with_flag = vec![
            "reed.exe".to_string(),
            "--minimized".to_string(),
            note.to_string_lossy().into_owned(),
        ];
        assert_eq!(
            extract_launch_target(&args_with_flag, None),
            Some(canonical_display_path(&note))
        );

        let args_rel_pdf = vec!["reed.exe".to_string(), "paper.pdf".to_string()];
        assert_eq!(
            extract_launch_target(&args_rel_pdf, Some(&docs)),
            Some(canonical_display_path(&pdf))
        );

        let args_folder = vec!["reed.exe".to_string(), docs.to_string_lossy().into_owned()];
        assert_eq!(
            extract_launch_target(&args_folder, None),
            Some(canonical_display_path(&docs))
        );

        let args_unsupported = vec![
            "reed.exe".to_string(),
            exe.to_string_lossy().into_owned(),
            docs.join("missing.md").to_string_lossy().into_owned(),
        ];
        assert_eq!(extract_launch_target(&args_unsupported, None), None);
    }
}
