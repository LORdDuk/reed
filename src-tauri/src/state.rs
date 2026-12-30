use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
#[cfg(any(desktop, test))]
use std::time::Duration;
use std::time::Instant;

use reader_core::{
    canonical_display_path, is_unc_path, path_has_ignored_dir_relative_to, path_is_within,
    paths_equal, DocumentFormat, FileAnnotationStore, MarkdownDialect, RawHtmlPolicy, StateStore,
    WorkspaceKind, WorkspaceScope, WorkspaceSearchEngine, WorkspaceSnapshot,
};
#[cfg(any(desktop, test))]
use reader_core::{is_supported_document_file, CloseBehavior};
use tauri::{AppHandle, Manager};

const MAX_AUTHORIZED_TARGETS: usize = 32;
const MAX_CLIENT_REQUEST_SEQ_AHEAD: u64 = 1_024;
#[cfg(any(desktop, test))]
const UNRESPONSIVE_EXIT_RETRY_WINDOW: Duration = Duration::from_secs(10);
#[cfg(any(desktop, test))]
const UNACKED_CLOSE_FORCE_AFTER: Duration = Duration::from_millis(1500);
#[cfg(desktop)]
const UPDATE_EXIT_TTL: Duration = Duration::from_secs(60);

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

/// Lightweight read-only scope snapshot decoupled from `SessionState` for custom protocol handlers.
#[derive(Debug, Clone)]
pub struct ActiveScopeSnapshot {
    pub scope: WorkspaceScope,
    pub active_format: Option<DocumentFormat>,
}

/// Rust-minted single-use authorization tokens for UI-triggered workspace openings.
#[derive(Debug, Default)]
struct AuthorizedTargets {
    next_token: u64,
    entries: VecDeque<(u64, Vec<PathBuf>)>,
}

/// Launch target passed on startup or via single-instance activation.
#[derive(Debug, Clone)]
pub struct PendingLaunchTarget {
    pub path: PathBuf,
    pub authorized_token: Option<u64>,
}

/// Atomic state machine governing graceful exit, flush timeouts, and unresponsive WebView escapes.
#[derive(Debug, Default)]
struct ExitState {
    webview_ready: bool,
    allow_exit: bool,
    #[cfg_attr(not(any(desktop, test)), allow(dead_code))]
    update_exit_allowed_until: Option<Instant>,
    in_progress: bool,
    generation: u64,
    last_timed_out_at: Option<Instant>,
    pending_ui_close_at: Option<Instant>,
}

#[cfg_attr(not(any(desktop, test)), allow(dead_code))]
fn exit_is_allowed(s: &ExitState) -> bool {
    s.allow_exit
        || s.update_exit_allowed_until
            .is_some_and(|until| Instant::now() < until)
}

/// Outcome of requesting a graceful exit attempt.
#[cfg(any(desktop, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeginExitOutcome {
    Started(u64),
    ForceExitNow,
    AlreadyInProgress,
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
    pub workspaces: Vec<ActiveWorkspace>,
    /// Ephemeral browsing workspace (e.g. a single file opened outside the bookshelf).
    ///
    /// Never persisted and never included in `session.workspaces`, `get_workspaces()`,
    /// `BootstrapPayload.workspaces`, `OpenTargetResponse.workspaces`, or
    /// `persisted.opened_targets`. It only participates in document lookup fallbacks.
    pub ephemeral_workspace: Option<ActiveWorkspace>,
    pub active_format: Option<DocumentFormat>,
    pub active_document_path: Option<PathBuf>,
    pub last_committed: RequestStamp,
    pub pending_relative_link: Option<PendingRelativeLink>,
    pub last_position_save_seq: HashMap<String, u64>,
}

impl SessionState {
    pub fn record_position_seq(&mut self, key: String, seq: u64) {
        let saved = &mut self.last_position_save_seq;
        // A single restore can advance every position on a full shelf.
        if saved.len() >= reader_core::MAX_SHELF_FILES && !saved.contains_key(&key) {
            if let Some(oldest) = saved
                .iter()
                .min_by_key(|(_, s)| **s)
                .map(|(k, _)| k.clone())
            {
                saved.remove(&oldest);
            }
        }
        saved.insert(key, seq);
    }
}

/// Authorized single-use PDF export target bound to its source document and session epoch.
#[derive(Debug, Clone)]
pub struct AuthorizedPdfExport {
    pub dest_path: PathBuf,
    pub source_doc_path: PathBuf,
    pub session_epoch: u64,
}

/// Owned RAII guard that releases the active PDF export lock when dropped.
pub struct PdfExportGuard {
    flag: Arc<AtomicBool>,
}

impl Drop for PdfExportGuard {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::Release);
    }
}

/// Cached local offline dictionary bound to the full core source fingerprint
/// (canonical `.ifo` / glossary path plus every companion source stamp).
pub struct CachedDictionary {
    pub key: reader_core::dictionary::DictionaryCacheKey,
    pub loaded: Arc<reader_core::LoadedDictionary>,
}

/// Resolved backend action when the user requests to close the main window.
#[cfg(any(desktop, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseIntent {
    AllowExit,
    PromptUser,
    HideToTray,
    RequestFlushAndExit,
}

#[derive(Default)]
struct SecondaryScopeState {
    generation: u64,
    snapshot: Option<ActiveScopeSnapshot>,
    token: String,
}

fn generate_secondary_token(generation: u64) -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut h1 = RandomState::new().build_hasher();
    let mut h2 = RandomState::new().build_hasher();
    let now_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    h1.write_u64(generation);
    h1.write_u128(now_ns);
    h1.write_u32(pid);
    h2.write_u32(pid);
    h2.write_u64(generation.rotate_left(17));
    h2.write_u128(now_ns.rotate_right(29));
    format!("{:016x}{:016x}", h1.finish(), h2.finish())
}

fn constant_time_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Shared application state managed by Tauri.
pub struct AppState {
    #[cfg(mobile)]
    pub(crate) data_dir: PathBuf,
    search_requests: Mutex<SearchRequests>,
    pub session: Mutex<SessionState>,
    pub active_scope: RwLock<Option<ActiveScopeSnapshot>>,
    secondary_scope: RwLock<SecondaryScopeState>,
    pub request_tracker: Mutex<RequestTracker>,
    authorized_targets: Mutex<AuthorizedTargets>,
    pub pending_launch_target: Mutex<Option<PendingLaunchTarget>>,
    pub tray_available: AtomicBool,
    exit_state: Mutex<ExitState>,
    position_save_seq: AtomicU64,
    pub annotations: FileAnnotationStore,
    pub(crate) backup_inbox: Mutex<crate::commands::BackupInbox>,
    pub search_engine: WorkspaceSearchEngine,
    search_seq: AtomicU64,
    pdf_export_in_progress: Arc<AtomicBool>,
    #[cfg(any(desktop, test))]
    pdf_export_token_seq: AtomicU64,
    pending_pdf_export: Mutex<Option<(u64, AuthorizedPdfExport)>>,
    backlinks_job: AtomicU64,
    dictionary_cache: Mutex<Option<CachedDictionary>>,
    #[cfg(any(desktop, test))]
    last_window_bounds: Mutex<Option<reader_core::SavedWindowBounds>>,
    #[cfg(any(desktop, test))]
    close_behavior: Mutex<CloseBehavior>,
}

#[derive(Default)]
struct SearchRequests {
    active: Option<(String, u64)>,
    history: crate::request_history::RequestHistory,
}

impl AppState {
    pub fn new(state_file: PathBuf) -> Self {
        let data_dir = state_file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let mut store = StateStore::load(state_file);
        crate::commands::sources::serial::recover(&data_dir, &mut store);
        let annotations = FileAnnotationStore::new(data_dir.join("annotations"));
        annotations.recover_pending_restore(&mut store);
        store.finish_startup_recovery();
        #[cfg(any(desktop, test))]
        let initial_window_bounds = store.state().saved_window_bounds.clone();
        #[cfg(any(desktop, test))]
        let close_behavior = store.state().close_behavior;
        Self {
            #[cfg(mobile)]
            data_dir,
            session: Mutex::new(SessionState {
                store,
                active: None,
                workspaces: Vec::new(),
                ephemeral_workspace: None,
                active_format: None,
                active_document_path: None,
                last_committed: RequestStamp::default(),
                pending_relative_link: None,
                last_position_save_seq: HashMap::new(),
            }),
            active_scope: RwLock::new(None),
            secondary_scope: RwLock::new(SecondaryScopeState::default()),
            request_tracker: Mutex::new(RequestTracker::default()),
            authorized_targets: Mutex::new(AuthorizedTargets::default()),
            pending_launch_target: Mutex::new(None),
            tray_available: AtomicBool::new(false),
            exit_state: Mutex::new(ExitState::default()),
            position_save_seq: AtomicU64::new(0),
            annotations,
            backup_inbox: Mutex::default(),
            search_engine: WorkspaceSearchEngine::new(),
            search_seq: AtomicU64::new(0),
            search_requests: Mutex::default(),
            pdf_export_in_progress: Arc::new(AtomicBool::new(false)),
            #[cfg(any(desktop, test))]
            pdf_export_token_seq: AtomicU64::new(0),
            pending_pdf_export: Mutex::new(None),
            backlinks_job: AtomicU64::new(0),
            dictionary_cache: Mutex::new(None),
            #[cfg(any(desktop, test))]
            last_window_bounds: Mutex::new(initial_window_bounds),
            #[cfg(any(desktop, test))]
            close_behavior: Mutex::new(close_behavior),
        }
    }

    pub fn is_pdf_export_in_progress(&self) -> bool {
        self.pdf_export_in_progress.load(Ordering::Acquire)
    }

    pub fn try_begin_pdf_export(&self) -> Option<PdfExportGuard> {
        if self
            .pdf_export_in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            Some(PdfExportGuard {
                flag: Arc::clone(&self.pdf_export_in_progress),
            })
        } else {
            None
        }
    }

    #[cfg(any(desktop, test))]
    pub fn authorize_pdf_export(
        &self,
        dest_path: PathBuf,
        source_doc_path: PathBuf,
        session_epoch: u64,
    ) -> u64 {
        let token = self.pdf_export_token_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let mut guard = self
            .pending_pdf_export
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *guard = Some((
            token,
            AuthorizedPdfExport {
                dest_path,
                source_doc_path,
                session_epoch,
            },
        ));
        token
    }

    pub fn clear_pending_pdf_export(&self) {
        let mut guard = self
            .pending_pdf_export
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *guard = None;
    }

    pub fn clear_dictionary_cache(&self) {
        let mut guard = self
            .dictionary_cache
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *guard = None;
    }

    pub fn get_cached_dictionary(
        &self,
        key: &reader_core::dictionary::DictionaryCacheKey,
    ) -> Option<Arc<reader_core::LoadedDictionary>> {
        let guard = self
            .dictionary_cache
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        guard
            .as_ref()
            .filter(|entry| entry.key == *key)
            .map(|entry| Arc::clone(&entry.loaded))
    }

    pub fn set_cached_dictionary(&self, entry: CachedDictionary) {
        let mut guard = self
            .dictionary_cache
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *guard = Some(entry);
    }

    /// Marks a new backlinks scan as the only current one; any older in-flight scan observes
    /// `is_backlinks_job_current(old) == false` and stops cooperatively.
    pub fn begin_backlinks_job(&self) -> u64 {
        self.backlinks_job
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1)
    }

    pub fn is_backlinks_job_current(&self, job: u64) -> bool {
        job != 0 && self.backlinks_job.load(Ordering::SeqCst) == job
    }

    pub fn cancel_backlinks_jobs(&self) {
        self.backlinks_job.fetch_add(1, Ordering::SeqCst);
    }

    pub fn take_authorized_pdf_export(&self, token: u64) -> Option<AuthorizedPdfExport> {
        let mut guard = self
            .pending_pdf_export
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if guard.as_ref().is_some_and(|(stored, _)| *stored == token) {
            guard.take().map(|(_, entry)| entry)
        } else {
            None
        }
    }

    pub fn current_session_epoch(&self) -> u64 {
        self.request_tracker
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .session_epoch
    }

    pub fn begin_search(&self, id: Option<String>) -> Result<u64, String> {
        let mut requests = self.search_requests.lock().map_err(|e| e.to_string())?;
        if id
            .as_ref()
            .is_some_and(|id| id.trim().is_empty() || id.len() > 128)
        {
            return Err("无效的检索请求 ID".into());
        }
        if requests.history.stale(id.as_deref())
            || requests
                .active
                .as_ref()
                .is_some_and(|(other, _)| Some(other) == id.as_ref())
        {
            return Err("检索已停止".into());
        }
        if let Some((old, _)) = requests.active.take() {
            requests.history.finish(old);
        }
        let seq = self.next_search_seq();
        requests.active = id.map(|id| (id, seq));
        Ok(seq)
    }

    pub fn cancel_search(&self, id: String) -> bool {
        if id.trim().is_empty() || id.len() > 128 {
            return false;
        }
        let mut requests = self
            .search_requests
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if requests
            .active
            .as_ref()
            .is_some_and(|(active, seq)| *active == id && *seq == self.current_search_seq())
        {
            self.next_search_seq();
            requests.active = None;
            requests.history.finish(id);
            return true;
        }
        requests.history.cancel_unknown(id);
        false
    }

    pub fn finish_search(&self, seq: u64) -> bool {
        self.end_search(seq, false)
    }

    pub fn end_search(&self, seq: u64, cancelled: bool) -> bool {
        let mut requests = self
            .search_requests
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if requests
            .active
            .as_ref()
            .is_some_and(|(_, current)| seq == *current)
        {
            if let Some((id, _)) = requests.active.take() {
                requests.history.finish(id);
            }
        }
        let current = self.current_search_seq() == seq;
        if current && cancelled {
            self.next_search_seq();
        }
        current
    }

    pub fn stop_searches(&self, exiting: bool) {
        let mut requests = self
            .search_requests
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some((id, _)) = requests.active.take() {
            requests.history.finish(id);
        }
        if exiting {
            requests.history.close();
        }
        self.next_search_seq();
    }

    pub fn next_search_seq(&self) -> u64 {
        self.search_seq.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn current_search_seq(&self) -> u64 {
        self.search_seq.load(Ordering::SeqCst)
    }

    /// Refuse filesystem mutations before moving a book when recovery has
    /// already disabled the matching state and annotation writes.
    pub(crate) fn ensure_library_writable(&self) -> Result<(), String> {
        let session = self.session.lock().map_err(|e| e.to_string())?;
        if let Some(reason) = session.store.read_only_reason() {
            return Err(reason.to_owned());
        }
        Ok(())
    }

    pub fn next_position_save_seq(&self) -> u64 {
        self.position_save_seq.fetch_add(1, Ordering::SeqCst) + 1
    }

    #[cfg(any(desktop, test))]
    pub fn authorize_target(&self, path: PathBuf) -> u64 {
        self.authorize_targets(vec![path])
    }

    pub fn authorize_targets(&self, paths: Vec<PathBuf>) -> u64 {
        let mut guard = self
            .authorized_targets
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        guard.next_token = guard.next_token.saturating_add(1).max(1);
        let token = guard.next_token;
        while guard.entries.len() >= MAX_AUTHORIZED_TARGETS {
            guard.entries.pop_front();
        }
        guard.entries.push_back((token, paths));
        token
    }

    pub fn take_authorized_targets(&self, token: u64) -> Option<Vec<PathBuf>> {
        let mut guard = self
            .authorized_targets
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let pos = guard.entries.iter().position(|(tok, _)| *tok == token)?;
        guard.entries.remove(pos).map(|(_, paths)| paths)
    }

    #[cfg(test)]
    pub fn take_authorized_target(&self, token: u64) -> Option<PathBuf> {
        self.take_authorized_targets(token)
            .and_then(|mut paths| paths.drain(..).next())
    }

    pub fn discard_authorized_target(&self, token: u64) {
        let mut guard = self
            .authorized_targets
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if let Some(pos) = guard.entries.iter().position(|(tok, _)| *tok == token) {
            guard.entries.remove(pos);
        }
    }

    #[cfg(any(desktop, test))]
    pub fn set_pending_launch_target(&self, path: PathBuf) {
        let mut slot = self
            .pending_launch_target
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *slot = Some(PendingLaunchTarget {
            path,
            authorized_token: None,
        });
    }

    #[cfg(any(desktop, test))]
    pub fn set_pending_launch_target_and_authorize(&self, path: PathBuf) -> u64 {
        let token = self.authorize_target(path.clone());
        let displaced_token = {
            let mut slot = self
                .pending_launch_target
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            let prev = slot.replace(PendingLaunchTarget {
                path,
                authorized_token: Some(token),
            });
            prev.and_then(|pending| pending.authorized_token)
        };
        if let Some(old_token) = displaced_token {
            self.discard_authorized_target(old_token);
        }
        token
    }

    pub fn peek_pending_launch_target(&self) -> Option<PendingLaunchTarget> {
        self.pending_launch_target
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    #[cfg(test)]
    pub fn take_pending_launch_target(&self) -> Option<PendingLaunchTarget> {
        let taken = {
            let mut slot = self
                .pending_launch_target
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            slot.take()
        };
        if let Some(token) = taken.as_ref().and_then(|pending| pending.authorized_token) {
            self.discard_authorized_target(token);
        }
        taken
    }

    pub fn clear_pending_launch_target_if_matches(&self, opened_path: &Path) {
        if is_unc_path(opened_path) {
            return;
        }
        let opened_canonical = canonical_display_path(opened_path);
        let taken = {
            let mut slot = self
                .pending_launch_target
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            let matches = slot.as_ref().is_some_and(|pending| {
                !is_unc_path(&pending.path)
                    && paths_equal(&canonical_display_path(&pending.path), &opened_canonical)
            });
            if matches {
                slot.take()
            } else {
                None
            }
        };
        if let Some(token) = taken.and_then(|pending| pending.authorized_token) {
            self.discard_authorized_target(token);
        }
    }

    pub fn clear_pending_launch_target_if_token(&self, token: u64) {
        let mut slot = self
            .pending_launch_target
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let matches = slot
            .as_ref()
            .is_some_and(|pending| pending.authorized_token == Some(token));
        if matches {
            *slot = None;
        }
    }

    pub fn get_raw_html_policy(&self) -> RawHtmlPolicy {
        self.session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .store
            .state()
            .raw_html_policy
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

    #[cfg(any(desktop, test))]
    pub fn record_normal_window_bounds(&self, width: u32, height: u32, x: i32, y: i32) {
        let next = reader_core::SavedWindowBounds {
            width,
            height,
            x: Some(x),
            y: Some(y),
            maximized: false,
        }
        .sanitized();
        let mut guard = self
            .last_window_bounds
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *guard = Some(next);
    }

    #[cfg(desktop)]
    pub fn record_maximized_window_state(&self, maximized: bool) {
        let mut guard = self
            .last_window_bounds
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if let Some(existing) = guard.as_mut() {
            existing.maximized = maximized;
        } else {
            *guard = Some(reader_core::SavedWindowBounds {
                width: reader_core::DEFAULT_WINDOW_WIDTH,
                height: reader_core::DEFAULT_WINDOW_HEIGHT,
                x: None,
                y: None,
                maximized,
            });
        }
    }

    #[cfg(any(desktop, test))]
    pub fn current_cached_window_bounds(&self) -> Option<reader_core::SavedWindowBounds> {
        self.last_window_bounds
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    #[cfg(any(desktop, test))]
    pub fn clear_cached_window_bounds(&self) {
        let mut guard = self
            .last_window_bounds
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *guard = None;
    }

    pub fn mark_webview_ready(&self) {
        let mut s = self
            .exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        s.webview_ready = true;
        s.last_timed_out_at = None;
    }

    #[cfg(test)]
    pub fn is_webview_ready(&self) -> bool {
        self.exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .webview_ready
    }

    #[cfg(any(desktop, test))]
    pub fn mark_allow_exit(&self) {
        let mut s = self
            .exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        s.allow_exit = true;
        s.in_progress = false;
        s.last_timed_out_at = None;
        s.pending_ui_close_at = None;
    }

    pub fn ack_close_event(&self) {
        let mut s = self
            .exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        s.pending_ui_close_at = None;
    }

    #[cfg(any(desktop, test))]
    pub fn should_allow_exit(&self) -> bool {
        let s = self
            .exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        exit_is_allowed(&s)
    }

    #[cfg(test)]
    pub fn try_begin_exit(&self) -> Option<u64> {
        let mut s = self
            .exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if !exit_is_allowed(&s) && !s.in_progress {
            s.in_progress = true;
            s.generation = s.generation.saturating_add(1);
            Some(s.generation)
        } else {
            None
        }
    }

    #[cfg(any(desktop, test))]
    pub fn begin_exit_attempt(&self) -> BeginExitOutcome {
        let mut s = self
            .exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if exit_is_allowed(&s) {
            return BeginExitOutcome::ForceExitNow;
        }
        if !s.webview_ready {
            s.allow_exit = true;
            s.in_progress = false;
            return BeginExitOutcome::ForceExitNow;
        }
        if s.in_progress {
            return BeginExitOutcome::AlreadyInProgress;
        }
        if s.last_timed_out_at
            .is_some_and(|t| t.elapsed() <= UNRESPONSIVE_EXIT_RETRY_WINDOW)
        {
            s.allow_exit = true;
            s.in_progress = false;
            s.last_timed_out_at = None;
            return BeginExitOutcome::ForceExitNow;
        }
        s.in_progress = true;
        s.generation = s.generation.saturating_add(1);
        BeginExitOutcome::Started(s.generation)
    }

    pub fn cancel_exit(&self) {
        let mut s = self
            .exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        s.in_progress = false;
        s.generation = s.generation.saturating_add(1);
        s.last_timed_out_at = None;
    }

    #[cfg(any(desktop, test))]
    pub fn cancel_exit_if_generation(&self, generation: u64) -> bool {
        let mut s = self
            .exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if s.in_progress && !exit_is_allowed(&s) && s.generation == generation {
            s.in_progress = false;
            s.generation = s.generation.saturating_add(1);
            s.last_timed_out_at = Some(Instant::now());
            true
        } else {
            false
        }
    }

    pub fn try_finalize_exit(&self, generation: Option<u64>) -> bool {
        let mut s = self
            .exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if let Some(expected) = generation {
            if !s.in_progress || s.generation != expected {
                return false;
            }
        }
        s.allow_exit = true;
        s.in_progress = false;
        s.last_timed_out_at = None;
        s.pending_ui_close_at = None;
        true
    }

    #[cfg(desktop)]
    pub fn allow_immediate_exit(&self) {
        let mut s = self
            .exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        s.update_exit_allowed_until = Some(Instant::now() + UPDATE_EXIT_TTL);
        s.in_progress = false;
        s.last_timed_out_at = None;
        s.pending_ui_close_at = None;
    }

    #[cfg(desktop)]
    pub fn reset_allow_exit(&self) {
        let mut s = self
            .exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        s.update_exit_allowed_until = None;
    }

    #[cfg(test)]
    pub fn is_exit_generation_active(&self, generation: u64) -> bool {
        let s = self
            .exit_state
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        s.in_progress && !exit_is_allowed(&s) && s.generation == generation
    }

    #[cfg(any(desktop, test))]
    pub fn get_close_behavior(&self) -> CloseBehavior {
        // CloseRequested runs on the window thread. Never wait for session I/O here.
        *self
            .close_behavior
            .lock()
            .unwrap_or_else(|err| err.into_inner())
    }

    #[cfg(any(desktop, test))]
    pub fn cache_close_behavior(&self, behavior: CloseBehavior) {
        *self
            .close_behavior
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = behavior;
    }

    #[cfg(any(desktop, test))]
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

    #[cfg(any(desktop, test))]
    pub fn resolve_window_close_intent(&self) -> CloseIntent {
        {
            let mut s = self
                .exit_state
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            if exit_is_allowed(&s)
                || !s.webview_ready
                || s.last_timed_out_at
                    .is_some_and(|t| t.elapsed() <= UNRESPONSIVE_EXIT_RETRY_WINDOW)
                || s.pending_ui_close_at
                    .is_some_and(|t| t.elapsed() >= UNACKED_CLOSE_FORCE_AFTER)
            {
                s.allow_exit = true;
                s.update_exit_allowed_until = None;
                s.in_progress = false;
                s.last_timed_out_at = None;
                s.pending_ui_close_at = None;
                return CloseIntent::AllowExit;
            }
        }
        let intent = self.resolve_close_intent();
        if matches!(intent, CloseIntent::PromptUser | CloseIntent::HideToTray) {
            let mut s = self
                .exit_state
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            if s.pending_ui_close_at.is_none() {
                s.pending_ui_close_at = Some(Instant::now());
            }
        }
        intent
    }

    pub fn begin_new_session(&self) -> RequestStamp {
        self.clear_pending_pdf_export();
        self.clear_secondary_scope();
        self.cancel_backlinks_jobs();
        let mut tracker = self
            .request_tracker
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        tracker.session_epoch = tracker.session_epoch.saturating_add(1);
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
            .unwrap_or_else(|err| err.into_inner());
        if tracker.session_epoch == 0 {
            tracker.session_epoch = 1;
        }

        let epoch = session_epoch.unwrap_or(tracker.session_epoch);
        if epoch != tracker.session_epoch {
            return RequestStamp {
                session_epoch: epoch,
                seq: client_seq.unwrap_or(0),
            };
        }

        let seq = match client_seq {
            Some(seq)
                if seq
                    <= tracker
                        .latest_request_seq
                        .saturating_add(MAX_CLIENT_REQUEST_SEQ_AHEAD) =>
            {
                tracker.latest_request_seq = tracker.latest_request_seq.max(seq);
                seq
            }
            Some(_) => {
                // Client stamps are hints only. Normalize implausibly distant values so a
                // malformed/compromised WebView cannot poison the epoch's monotonic counter.
                tracker.latest_request_seq = tracker.latest_request_seq.saturating_add(1);
                tracker.latest_request_seq
            }
            None => {
                tracker.latest_request_seq = tracker.latest_request_seq.saturating_add(1);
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
            .unwrap_or_else(|err| err.into_inner());
        stamp.session_epoch != tracker.session_epoch || stamp.seq < tracker.latest_request_seq
    }

    pub fn is_session_epoch_stale(&self, session_epoch: u64) -> bool {
        let tracker = self
            .request_tracker
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        tracker.session_epoch != 0 && tracker.session_epoch != session_epoch
    }

    pub(crate) fn sync_active_scope(&self, snapshot: Option<ActiveScopeSnapshot>) {
        let mut guard = self
            .active_scope
            .write()
            .unwrap_or_else(|err| err.into_inner());
        *guard = snapshot;
    }

    pub fn get_active_scope(&self) -> Option<WorkspaceScope> {
        let guard = self
            .active_scope
            .read()
            .unwrap_or_else(|err| err.into_inner());
        guard.as_ref().map(|snapshot| snapshot.scope.clone())
    }

    pub fn get_active_mdasset_scope(&self) -> Option<WorkspaceScope> {
        let guard = self
            .active_scope
            .read()
            .unwrap_or_else(|err| err.into_inner());
        Self::mdasset_scope_from_snapshot(guard.as_ref()?)
    }

    pub fn next_secondary_generation(&self) -> u64 {
        let mut guard = self
            .secondary_scope
            .write()
            .unwrap_or_else(|err| err.into_inner());
        guard.generation = guard.generation.saturating_add(1);
        guard.generation
    }

    #[cfg(test)]
    pub(crate) fn sync_secondary_scope(&self, snapshot: Option<ActiveScopeSnapshot>) {
        let mut guard = self
            .secondary_scope
            .write()
            .unwrap_or_else(|err| err.into_inner());
        guard.generation = guard.generation.saturating_add(1);
        guard.token = if snapshot.is_some() {
            generate_secondary_token(guard.generation)
        } else {
            String::new()
        };
        guard.snapshot = snapshot;
    }

    pub(crate) fn commit_secondary_scope_if_gen(
        &self,
        expected_gen: u64,
        snapshot: ActiveScopeSnapshot,
    ) -> Option<String> {
        let mut guard = self
            .secondary_scope
            .write()
            .unwrap_or_else(|err| err.into_inner());
        if guard.generation != expected_gen {
            return None;
        }
        let token = generate_secondary_token(guard.generation);
        guard.token = token.clone();
        guard.snapshot = Some(snapshot);
        Some(token)
    }

    pub(crate) fn clear_secondary_scope(&self) {
        let mut guard = self
            .secondary_scope
            .write()
            .unwrap_or_else(|err| err.into_inner());
        guard.generation = guard.generation.saturating_add(1);
        guard.token.clear();
        guard.snapshot = None;
    }

    pub(crate) fn update_secondary_single_file_if_matches(
        &self,
        old_canonical: &Path,
        replacement: Option<ActiveScopeSnapshot>,
    ) {
        let mut guard = self
            .secondary_scope
            .write()
            .unwrap_or_else(|err| err.into_inner());
        let matches = matches!(
            &guard.snapshot,
            Some(ActiveScopeSnapshot {
                scope: WorkspaceScope::SingleFile { file, .. },
                ..
            }) if paths_equal(file, old_canonical)
        );
        if matches {
            if replacement.is_none() {
                guard.generation = guard.generation.saturating_add(1);
                guard.token.clear();
            }
            guard.snapshot = replacement;
        }
    }

    pub(crate) fn prune_secondary_scope(&self, workspaces: &[ActiveWorkspace]) {
        let mut guard = self
            .secondary_scope
            .write()
            .unwrap_or_else(|err| err.into_inner());
        let Some(ref sec_snap) = guard.snapshot else {
            return;
        };
        let sec_scope = &sec_snap.scope;
        let still_covered = workspaces.iter().any(|ws| match (&ws.scope, sec_scope) {
            (WorkspaceScope::Folder { root: r_ws }, WorkspaceScope::Folder { root: r_sec }) => {
                path_is_within(r_sec, r_ws) && !path_has_ignored_dir_relative_to(r_sec, r_ws)
            }
            (WorkspaceScope::Folder { root: r_ws }, WorkspaceScope::SingleFile { file, .. }) => {
                path_is_within(file, r_ws) && !path_has_ignored_dir_relative_to(file, r_ws)
            }
            (
                WorkspaceScope::SingleFile { file: f_ws, .. },
                WorkspaceScope::SingleFile { file: f_sec, .. },
            ) => paths_equal(f_ws, f_sec),
            _ => false,
        });
        if !still_covered {
            guard.generation = guard.generation.saturating_add(1);
            guard.token.clear();
            guard.snapshot = None;
        }
    }

    #[cfg(test)]
    pub fn get_secondary_scope(&self) -> Option<WorkspaceScope> {
        let guard = self
            .secondary_scope
            .read()
            .unwrap_or_else(|err| err.into_inner());
        guard
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.scope.clone())
    }

    pub fn get_secondary_scope_for_token(&self, token: &str) -> Option<WorkspaceScope> {
        if token.is_empty() {
            return None;
        }
        let guard = self
            .secondary_scope
            .read()
            .unwrap_or_else(|err| err.into_inner());
        if guard.token.is_empty()
            || !constant_time_eq_bytes(guard.token.as_bytes(), token.as_bytes())
        {
            return None;
        }
        guard
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.scope.clone())
    }

    #[cfg(test)]
    pub fn get_secondary_mdasset_scope(&self) -> Option<WorkspaceScope> {
        let guard = self
            .secondary_scope
            .read()
            .unwrap_or_else(|err| err.into_inner());
        Self::mdasset_scope_from_snapshot(guard.snapshot.as_ref()?)
    }

    pub fn get_secondary_mdasset_scope_for_token(&self, token: &str) -> Option<WorkspaceScope> {
        if token.is_empty() {
            return None;
        }
        let guard = self
            .secondary_scope
            .read()
            .unwrap_or_else(|err| err.into_inner());
        if guard.token.is_empty()
            || !constant_time_eq_bytes(guard.token.as_bytes(), token.as_bytes())
        {
            return None;
        }
        Self::mdasset_scope_from_snapshot(guard.snapshot.as_ref()?)
    }

    fn mdasset_scope_from_snapshot(snapshot: &ActiveScopeSnapshot) -> Option<WorkspaceScope> {
        match &snapshot.scope {
            WorkspaceScope::Folder { .. } => Some(snapshot.scope.clone()),
            WorkspaceScope::SingleFile { asset_root, .. } => {
                if snapshot
                    .active_format
                    .is_some_and(DocumentFormat::supports_relative_local_assets)
                    && asset_root.parent().is_some()
                {
                    Some(snapshot.scope.clone())
                } else {
                    None
                }
            }
        }
    }

    pub fn get_active_workspace(&self) -> Option<ActiveWorkspace> {
        self.session
            .lock()
            .ok()
            .and_then(|guard| guard.active.clone())
    }

    pub fn get_workspaces(&self) -> Vec<ActiveWorkspace> {
        self.session
            .lock()
            .ok()
            .map(|guard| guard.workspaces.clone())
            .unwrap_or_default()
    }

    /// Returns the ephemeral browsing workspace, if any (never part of `workspaces`).
    #[cfg(test)]
    pub fn get_ephemeral_workspace(&self) -> Option<ActiveWorkspace> {
        self.session
            .lock()
            .ok()
            .and_then(|guard| guard.ephemeral_workspace.clone())
    }

    /// Clears the ephemeral browsing workspace (e.g. when leaving an out-of-shelf document).
    #[cfg(test)]
    pub fn clear_ephemeral_workspace(&self) {
        if let Ok(mut guard) = self.session.lock() {
            guard.ephemeral_workspace = None;
        }
    }

    fn find_workspace_in_slice(
        workspaces: &[ActiveWorkspace],
        canonical_path: &Path,
        active_root: Option<&str>,
    ) -> Option<ActiveWorkspace> {
        let mut best_folder: Option<(usize, bool, &ActiveWorkspace)> = None;
        for ws in workspaces {
            if ws.snapshot.kind != WorkspaceKind::Folder
                || !ws.scope.allows_document(canonical_path)
            {
                continue;
            }
            let depth = Path::new(&ws.snapshot.root_path).components().count();
            let is_active = active_root.is_some_and(|r| r == ws.snapshot.root_path);
            let replace = match best_folder {
                None => true,
                Some((best_depth, best_active, _)) => {
                    depth > best_depth || (depth == best_depth && is_active && !best_active)
                }
            };
            if replace {
                best_folder = Some((depth, is_active, ws));
            }
        }
        if let Some((_, _, ws)) = best_folder {
            return Some(ws.clone());
        }
        workspaces
            .iter()
            .find(|ws| {
                Path::new(&ws.snapshot.root_path).as_os_str() == canonical_path.as_os_str()
                    && ws.scope.allows_document(canonical_path)
            })
            .or_else(|| {
                workspaces
                    .iter()
                    .find(|ws| ws.scope.allows_document(canonical_path))
            })
            .cloned()
    }

    pub fn find_workspace_for_document(&self, canonical_path: &Path) -> Option<ActiveWorkspace> {
        let guard = self.session.lock().ok()?;
        let active_root = guard
            .active
            .as_ref()
            .map(|ws| ws.snapshot.root_path.as_str());

        if let Some(ws) =
            Self::find_workspace_in_slice(&guard.workspaces, canonical_path, active_root)
        {
            return Some(ws);
        }
        if let Some(active) = guard.active.as_ref() {
            if active.scope.allows_document(canonical_path) {
                return Some(active.clone());
            }
        }
        // Fallback: ephemeral browsing workspace (never persisted or listed in `workspaces`).
        guard
            .ephemeral_workspace
            .as_ref()
            .filter(|ws| ws.scope.allows_document(canonical_path))
            .cloned()
    }

    pub fn get_active_document_path(&self) -> Option<PathBuf> {
        self.session
            .lock()
            .ok()
            .and_then(|guard| guard.active_document_path.clone())
    }

    pub fn clear_active_workspace_if_current(&self, stamp: RequestStamp) {
        if let Ok(mut guard) = self.session.lock() {
            if !self.is_request_stale(stamp) && stamp >= guard.last_committed {
                guard.active = None;
                guard.workspaces.clear();
                guard.ephemeral_workspace = None;
                guard.active_format = None;
                guard.active_document_path = None;
                guard.pending_relative_link = None;
                guard.last_committed = stamp;
                self.sync_active_scope(None);
                self.clear_secondary_scope();
            }
        }
    }
}

#[cfg(any(mobile, test))]
const BUNDLED_WELCOME_MD: &str = include_str!("../../samples/welcome.md");

#[cfg(any(mobile, test))]
pub fn ensure_embedded_samples_dir(app_data_dir: &Path) -> Option<PathBuf> {
    use std::fs;
    let samples_dir = app_data_dir.join("samples");
    match fs::symlink_metadata(&samples_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return None;
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if fs::create_dir_all(&samples_dir).is_err() {
                return None;
            }
            let meta = fs::symlink_metadata(&samples_dir).ok()?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return None;
            }
        }
        Err(_) => return None,
    }
    let welcome_path = samples_dir.join("welcome.md");
    let needs_write = match fs::symlink_metadata(&welcome_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return None;
            }
            fs::read_to_string(&welcome_path)
                .map(|existing| existing != BUNDLED_WELCOME_MD)
                .unwrap_or(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
        Err(_) => return None,
    };
    if needs_write && fs::write(&welcome_path, BUNDLED_WELCOME_MD).is_err() {
        return None;
    }
    Some(samples_dir)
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

    #[cfg(mobile)]
    {
        if let Ok(data_dir) = crate::mobile_io::private_root(app) {
            if let Some(embedded) = ensure_embedded_samples_dir(&data_dir) {
                return Some(embedded);
            }
        }
    }

    None
}

/// Inspect CLI / single-instance arguments and return the first existing directory or supported document.
#[cfg(any(desktop, test))]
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

        if is_unc_path(&candidate) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&candidate) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() || (meta.is_file() && is_supported_document_file(&candidate)) {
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

    #[test]
    fn request_tracker_rejects_forged_future_epochs_and_normalizes_overflow_sequences() {
        let temp = TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("tracker.json"));

        let initial = state.begin_new_session();
        assert_eq!(initial.session_epoch, 1);

        let forged = state.register_request(Some(u64::MAX), Some(1));
        assert!(state.is_request_stale(forged));

        let next = state.begin_new_session();
        assert_eq!(next.session_epoch, 2);

        let max_seq = state.register_request(Some(2), Some(u64::MAX));
        assert_eq!(max_seq.seq, 2);
        assert!(!state.is_request_stale(max_seq));
        let after_max = state.register_request(Some(2), None);
        assert_eq!(after_max.seq, 3);
    }

    #[test]
    fn mdasset_scope_rejects_non_markdown_single_file_workspaces() {
        let temp = TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("mdasset-scope.json"));
        let pdf_path = temp.path().join("paper.pdf");
        let md_path = temp.path().join("note.md");
        fs::write(&pdf_path, b"%PDF-1.4\n%%EOF\n").unwrap();
        fs::write(&md_path, "# Note").unwrap();

        {
            let mut guard = state.session.lock().unwrap();
            let scope = WorkspaceScope::from_single_file(&pdf_path).unwrap();
            let snapshot = reader_core::open_target(&pdf_path).unwrap();
            guard.active = Some(ActiveWorkspace {
                scope: scope.clone(),
                snapshot,
            });
            guard.active_format = Some(DocumentFormat::Pdf);
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope,
                active_format: Some(DocumentFormat::Pdf),
            }));
        }
        assert!(state.get_active_mdasset_scope().is_none());

        {
            let mut guard = state.session.lock().unwrap();
            let scope = WorkspaceScope::from_single_file(&md_path).unwrap();
            let snapshot = reader_core::open_target(&md_path).unwrap();
            guard.active = Some(ActiveWorkspace {
                scope: scope.clone(),
                snapshot,
            });
            guard.active_format = Some(DocumentFormat::Markdown);
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope,
                active_format: Some(DocumentFormat::Markdown),
            }));
        }
        assert!(state.get_active_mdasset_scope().is_some());

        let html_path = temp.path().join("page.html");
        let csv_path = temp.path().join("data.csv");
        fs::write(&html_path, "<h1>Hi</h1>").unwrap();
        fs::write(&csv_path, "a,b\n1,2\n").unwrap();

        {
            let mut guard = state.session.lock().unwrap();
            let scope = WorkspaceScope::from_single_file(&html_path).unwrap();
            let snapshot = reader_core::open_target(&html_path).unwrap();
            guard.active = Some(ActiveWorkspace {
                scope: scope.clone(),
                snapshot,
            });
            guard.active_format = Some(DocumentFormat::Html);
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope,
                active_format: Some(DocumentFormat::Html),
            }));
        }
        assert!(state.get_active_mdasset_scope().is_some());

        {
            let mut guard = state.session.lock().unwrap();
            let scope = WorkspaceScope::from_single_file(&csv_path).unwrap();
            let snapshot = reader_core::open_target(&csv_path).unwrap();
            guard.active = Some(ActiveWorkspace {
                scope: scope.clone(),
                snapshot,
            });
            guard.active_format = Some(DocumentFormat::Tabular);
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope,
                active_format: Some(DocumentFormat::Tabular),
            }));
        }
        assert!(state.get_active_mdasset_scope().is_none());
    }

    #[test]
    fn authorized_target_tokens_are_single_use_and_bounded() {
        let temp = TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("auth-tokens.json"));

        let first = state.authorize_target(temp.path().join("first.md"));
        assert!(state.take_authorized_target(first + 999).is_none());
        assert_eq!(
            state.take_authorized_target(first),
            Some(temp.path().join("first.md"))
        );
        assert!(state.take_authorized_target(first).is_none());

        let mut tokens = Vec::new();
        for idx in 0..(MAX_AUTHORIZED_TARGETS + 5) {
            tokens.push(state.authorize_target(temp.path().join(format!("doc-{idx}.md"))));
        }
        for evicted in &tokens[..5] {
            assert!(state.take_authorized_target(*evicted).is_none());
        }
        assert!(state.take_authorized_target(tokens[5]).is_some());
    }

    #[test]
    fn exit_state_prevents_stale_finalize_and_unresponsive_webview_trap() {
        let temp = TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("exit-state.json"));

        // Before webview is ready, close & quit exit immediately without waiting on WebView.
        assert!(!state.is_webview_ready());
        assert_eq!(state.resolve_window_close_intent(), CloseIntent::AllowExit);

        let fresh = AppState::new(temp.path().join("exit-state-2.json"));
        assert_eq!(fresh.begin_exit_attempt(), BeginExitOutcome::ForceExitNow);

        let live = AppState::new(temp.path().join("exit-state-3.json"));
        live.mark_webview_ready();
        let gen1 = match live.begin_exit_attempt() {
            BeginExitOutcome::Started(gen_id) => gen_id,
            other => panic!("expected Started, got {other:?}"),
        };
        assert_eq!(
            live.begin_exit_attempt(),
            BeginExitOutcome::AlreadyInProgress
        );
        assert!(live.cancel_exit_if_generation(gen1));
        assert!(
            !live.try_finalize_exit(Some(gen1)),
            "stale finalize after timeout must be ignored"
        );
        assert!(!live.should_allow_exit());

        // Even though the stale flush arrived after timeout, it must not clear
        // `last_timed_out_at`, so an immediate retry forces exit cleanly.
        assert_eq!(live.begin_exit_attempt(), BeginExitOutcome::ForceExitNow);
        assert!(live.should_allow_exit());

        // Under Ask / MinimizeToTray, an unacked UI close transitions to AllowExit after timeout.
        let frozen_ask = AppState::new(temp.path().join("exit-state-frozen-ask.json"));
        frozen_ask.mark_webview_ready();
        assert_eq!(
            frozen_ask.resolve_window_close_intent(),
            CloseIntent::PromptUser
        );
        {
            let mut es = frozen_ask.exit_state.lock().unwrap();
            es.pending_ui_close_at =
                Some(Instant::now() - UNACKED_CLOSE_FORCE_AFTER - Duration::from_millis(50));
        }
        assert_eq!(
            frozen_ask.resolve_window_close_intent(),
            CloseIntent::AllowExit
        );

        let explicit = AppState::new(temp.path().join("exit-state-4.json"));
        explicit.mark_webview_ready();
        assert!(explicit.try_finalize_exit(None));
        assert!(explicit.should_allow_exit());
    }

    #[test]
    fn backlinks_job_generation_invalidates_older_jobs_and_new_sessions() {
        let temp = TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("backlinks-job.json"));

        assert!(!state.is_backlinks_job_current(0));
        let first = state.begin_backlinks_job();
        assert!(first > 0);
        assert!(state.is_backlinks_job_current(first));

        let second = state.begin_backlinks_job();
        assert_ne!(first, second);
        assert!(!state.is_backlinks_job_current(first));
        assert!(state.is_backlinks_job_current(second));

        state.cancel_backlinks_jobs();
        assert!(!state.is_backlinks_job_current(second));

        let third = state.begin_backlinks_job();
        assert!(state.is_backlinks_job_current(third));
        state.begin_new_session();
        assert!(!state.is_backlinks_job_current(third));
    }

    #[test]
    fn ephemeral_workspace_is_lookup_fallback_and_not_listed_or_persisted() {
        let temp = TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("ephemeral.json"));
        let outside = temp.path().join("outside.md");
        fs::write(&outside, "# Outside").unwrap();
        let canonical = canonical_display_path(&outside);
        let make_ws = || ActiveWorkspace {
            scope: WorkspaceScope::from_single_file(&outside).unwrap(),
            snapshot: reader_core::open_target(&outside).unwrap(),
        };

        state.session.lock().unwrap().ephemeral_workspace = Some(make_ws());
        assert!(state.get_workspaces().is_empty());
        assert!(state.get_ephemeral_workspace().is_some());
        assert!(state.find_workspace_for_document(&canonical).is_some());
        assert!(state
            .session
            .lock()
            .unwrap()
            .store
            .state()
            .opened_targets
            .is_empty());

        state.clear_ephemeral_workspace();
        assert!(state.get_ephemeral_workspace().is_none());
        assert!(state.find_workspace_for_document(&canonical).is_none());

        // Clearing the active workspace also drops any ephemeral browsing workspace.
        let stamp = state.begin_new_session();
        state.session.lock().unwrap().ephemeral_workspace = Some(make_ws());
        state.clear_active_workspace_if_current(stamp);
        assert!(state.get_ephemeral_workspace().is_none());
        assert!(state.get_workspaces().is_empty());
    }

    #[test]
    fn ensure_embedded_samples_dir_writes_welcome_guide_idempotently() {
        let temp = TempDir::new().unwrap();
        let first = ensure_embedded_samples_dir(temp.path()).expect("samples dir created");
        let welcome = first.join("welcome.md");
        assert!(welcome.is_file());
        let content = fs::read_to_string(&welcome).unwrap();
        assert!(content.contains("留白"));
        let second = ensure_embedded_samples_dir(temp.path()).expect("samples dir reused");
        assert_eq!(first, second);
        assert_eq!(fs::read_to_string(&welcome).unwrap(), content);
    }
}
