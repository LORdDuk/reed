use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use notify::event::{ModifyKind, RemoveKind};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use reader_core::{
    is_supported_document_file, path_is_within, paths_equal, should_ignore_dir,
    strip_prefix_components, WorkspaceKind,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

const WATCH_RETRY: Duration = Duration::from_secs(30);
const DEBOUNCE_WINDOW: Duration = Duration::from_millis(250);
const MAX_DEBOUNCE_WAIT: Duration = Duration::from_secs(1);
const WORKSPACE_CHANGED_EVENT: &str = "reed://workspace-changed";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchRoot {
    pub kind: WorkspaceKind,
    pub root_path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceChangePayload {
    pub active_document_changed: bool,
    pub tree_changed: bool,
}

#[derive(Debug, Clone)]
struct WatchEvent {
    kind: EventKind,
    paths: Vec<PathBuf>,
}

struct ActiveWatcher {
    signature: Vec<(u8, String)>,
    active_file: Arc<Mutex<Option<PathBuf>>>,
    successful: Arc<Mutex<Vec<(u8, String)>>>,
    stop_tx: mpsc::Sender<()>,
}

impl Drop for ActiveWatcher {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(());
    }
}

#[derive(Default)]
pub struct WorkspaceWatcherState {
    inner: Mutex<Option<ActiveWatcher>>,
}

fn normalized_signature(roots: &[WatchRoot]) -> Vec<(u8, String)> {
    let mut sig: Vec<(u8, String)> = roots
        .iter()
        .map(|r| {
            let kind_tag = match r.kind {
                WorkspaceKind::Folder => 1,
                WorkspaceKind::SingleFile => 0,
            };
            let normalized = {
                let raw = r.root_path.to_string_lossy().replace('\\', "/");
                #[cfg(windows)]
                {
                    raw.to_lowercase()
                }
                #[cfg(not(windows))]
                {
                    raw
                }
            };
            (kind_tag, normalized)
        })
        .collect();
    sig.sort();
    sig.dedup();
    sig
}

// A failed parent must not suppress a healthy nested folder. Remember only
// successful OS registrations and retry the missing ones on the same handle.
#[derive(Default)]
struct RegisteredRoots {
    folders: Vec<PathBuf>,
    parents: Vec<PathBuf>,
}

impl RegisteredRoots {
    fn recursive(&self, path: &Path) -> bool {
        self.folders.iter().any(|outer| path_is_within(path, outer))
    }

    fn covers(&self, root: &WatchRoot) -> bool {
        match root.kind {
            WorkspaceKind::Folder => self.recursive(&root.root_path),
            WorkspaceKind::SingleFile => root.root_path.parent().is_some_and(|parent| {
                self.recursive(parent) || self.parents.iter().any(|p| paths_equal(p, parent))
            }),
        }
    }

    fn refresh(
        &mut self,
        roots: &[WatchRoot],
        mut register: impl FnMut(&Path, RecursiveMode) -> bool,
    ) -> Vec<WatchRoot> {
        let mut folders: Vec<_> = roots
            .iter()
            .filter(|r| r.kind == WorkspaceKind::Folder)
            .collect();
        folders.sort_by_key(|r| r.root_path.components().count());
        for folder in folders {
            if !self.covers(folder) && register(&folder.root_path, RecursiveMode::Recursive) {
                self.folders.push(folder.root_path.clone());
            }
        }
        let mut attempted = Vec::<PathBuf>::new();
        for file in roots.iter().filter(|r| r.kind == WorkspaceKind::SingleFile) {
            let Some(parent) = file.root_path.parent() else {
                continue;
            };
            if self.covers(file) || attempted.iter().any(|p| paths_equal(p, parent)) {
                continue;
            }
            attempted.push(parent.to_owned());
            if register(parent, RecursiveMode::NonRecursive) {
                self.parents.push(parent.to_owned());
            }
        }
        roots.iter().filter(|r| self.covers(r)).cloned().collect()
    }
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

fn is_stopped(stop_rx: &mpsc::Receiver<()>) -> bool {
    matches!(stop_rx.try_recv(), Ok(()) | Err(TryRecvError::Disconnected))
}

impl WorkspaceWatcherState {
    pub fn folder_keys(&self) -> Vec<String> {
        let guard = lock_unpoisoned(&self.inner);
        guard
            .as_ref()
            .map(|watcher| {
                lock_unpoisoned(&watcher.successful)
                    .iter()
                    .filter(|(kind, _)| *kind == 1)
                    .map(|(_, key)| key.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn shutdown(&self) {
        *lock_unpoisoned(&self.inner) = None;
    }

    pub fn sync_targets(
        &self,
        app: &AppHandle,
        roots: Vec<WatchRoot>,
        active_file: Option<PathBuf>,
    ) {
        let mut guard = lock_unpoisoned(&self.inner);

        if roots.is_empty() {
            *guard = None;
            return;
        }

        let signature = normalized_signature(&roots);
        if let Some(existing) = guard.as_ref() {
            if existing.signature == signature {
                let mut active_slot = lock_unpoisoned(&existing.active_file);
                *active_slot = active_file;
                return;
            }
        }

        // A changed target set replaces the worker. Failed registrations
        // alone do not change the requested signature.
        *guard = None;

        let (event_tx, event_rx) = mpsc::sync_channel::<WatchEvent>(512);
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let active_file_shared = Arc::new(Mutex::new(active_file));
        let overflowed = Arc::new(AtomicBool::new(false));
        let overflow_tx = Arc::clone(&overflowed);

        let watcher_result = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(ev) = res {
                if is_content_or_lifecycle_event(ev.kind) {
                    let has_non_ignored = ev.paths.iter().any(|p| {
                        !p.components().any(|c| match c {
                            Component::Normal(part) => {
                                let name = part.to_string_lossy();
                                name == ".git" || name == "node_modules" || name == "target"
                            }
                            _ => false,
                        })
                    });
                    if has_non_ignored
                        && matches!(
                            event_tx.try_send(WatchEvent {
                                kind: ev.kind,
                                paths: ev.paths,
                            }),
                            Err(mpsc::TrySendError::Full(_))
                        )
                    {
                        overflow_tx.store(true, Ordering::Release);
                    }
                }
            }
        });

        let Ok(mut watcher) = watcher_result else {
            return;
        };

        let mut registered = RegisteredRoots::default();
        let mut watched_roots =
            registered.refresh(&roots, |path, mode| watcher.watch(path, mode).is_ok());
        let successful = Arc::new(Mutex::new(normalized_signature(&watched_roots)));
        let keys = successful.clone();
        let app_handle = app.clone();
        let active_file_thread = Arc::clone(&active_file_shared);

        thread::spawn(move || {
            let mut retry = Instant::now() + WATCH_RETRY;
            let mut pending_active = false;
            let mut pending_tree = false;
            let mut first_event_at: Option<Instant> = None;
            let mut deadline: Option<Instant> = None;

            let arm_deadline = |first_at: &mut Option<Instant>, dl: &mut Option<Instant>| {
                let now = Instant::now();
                let burst_start = *first_at.get_or_insert(now);
                let cap_deadline = burst_start + MAX_DEBOUNCE_WAIT;
                *dl = Some((now + DEBOUNCE_WINDOW).min(cap_deadline));
            };

            let flush_if_due = |active: &mut bool,
                                tree: &mut bool,
                                first_at: &mut Option<Instant>,
                                dl: &mut Option<Instant>| {
                if let Some(target_dl) = *dl {
                    if Instant::now() >= target_dl && (*active || *tree) {
                        let payload = WorkspaceChangePayload {
                            active_document_changed: *active,
                            tree_changed: *tree,
                        };
                        *active = false;
                        *tree = false;
                        *first_at = None;
                        *dl = None;
                        if let Some(window) = app_handle.get_webview_window("main") {
                            let _ = window.emit(WORKSPACE_CHANGED_EVENT, payload);
                        }
                    }
                }
            };

            loop {
                if is_stopped(&stop_rx) {
                    break;
                }
                if watched_roots.len() < roots.len() && Instant::now() >= retry {
                    let next =
                        registered.refresh(&roots, |path, mode| watcher.watch(path, mode).is_ok());
                    if next.len() != watched_roots.len() {
                        *lock_unpoisoned(&keys) = normalized_signature(&next);
                        watched_roots = next;
                        // Refresh the restored root once to catch changes that
                        // happened before its watch could be established.
                        overflowed.store(true, Ordering::Release);
                    }
                    retry = Instant::now() + WATCH_RETRY;
                }
                // Always flush overdue changes BEFORE recv_timeout so continuous filesystem noise
                // cannot starve the debounce timer indefinitely.
                let current_active = lock_unpoisoned(&active_file_thread).clone();
                if apply_overflow_if_needed(
                    &overflowed,
                    &watched_roots,
                    current_active.as_deref(),
                    &mut pending_active,
                    &mut pending_tree,
                ) {
                    arm_deadline(&mut first_event_at, &mut deadline);
                }
                flush_if_due(
                    &mut pending_active,
                    &mut pending_tree,
                    &mut first_event_at,
                    &mut deadline,
                );
                let timeout = match deadline {
                    Some(dl) => dl.saturating_duration_since(Instant::now()),
                    None => Duration::from_millis(500),
                };
                match event_rx.recv_timeout(timeout) {
                    Ok(ev) => {
                        if is_stopped(&stop_rx) {
                            break;
                        }
                        let current_active = lock_unpoisoned(&active_file_thread).clone();
                        if apply_overflow_if_needed(
                            &overflowed,
                            &watched_roots,
                            current_active.as_deref(),
                            &mut pending_active,
                            &mut pending_tree,
                        ) {
                            arm_deadline(&mut first_event_at, &mut deadline);
                        }
                        if let Some(classified) = classify_watch_events(
                            &watched_roots,
                            current_active.as_deref(),
                            std::slice::from_ref(&ev),
                        ) {
                            pending_active |= classified.active_document_changed;
                            pending_tree |= classified.tree_changed;
                            arm_deadline(&mut first_event_at, &mut deadline);
                        }
                        flush_if_due(
                            &mut pending_active,
                            &mut pending_tree,
                            &mut first_event_at,
                            &mut deadline,
                        );
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if is_stopped(&stop_rx) {
                            break;
                        }
                        let current_active = lock_unpoisoned(&active_file_thread).clone();
                        if apply_overflow_if_needed(
                            &overflowed,
                            &watched_roots,
                            current_active.as_deref(),
                            &mut pending_active,
                            &mut pending_tree,
                        ) {
                            arm_deadline(&mut first_event_at, &mut deadline);
                        }
                        flush_if_due(
                            &mut pending_active,
                            &mut pending_tree,
                            &mut first_event_at,
                            &mut deadline,
                        );
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });

        *guard = Some(ActiveWatcher {
            signature,
            active_file: active_file_shared,
            successful,
            stop_tx,
        });
    }
}

fn apply_overflow_if_needed(
    overflowed: &AtomicBool,
    watched_roots: &[WatchRoot],
    active_file: Option<&Path>,
    pending_active: &mut bool,
    pending_tree: &mut bool,
) -> bool {
    if !overflowed.swap(false, Ordering::AcqRel) {
        return false;
    }
    if watched_roots
        .iter()
        .any(|r| r.kind == WorkspaceKind::Folder)
    {
        *pending_tree = true;
    }
    if active_file.is_some() {
        *pending_active = true;
    }
    true
}

fn should_ignore_path(root: &Path, path: &Path) -> bool {
    let Some(rel) = strip_prefix_components(path, root) else {
        return true;
    };
    let check_target = if is_supported_document_file(path) {
        rel.parent().unwrap_or_else(|| Path::new(""))
    } else {
        &rel
    };
    for comp in check_target.components() {
        if let Component::Normal(part) = comp {
            let text = part.to_string_lossy();
            if should_ignore_dir(&text) {
                return true;
            }
        }
    }
    false
}

fn is_transient_temp_path(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if name.ends_with('~') {
        return true;
    }
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("tmp" | "swp" | "swo" | "bak" | "part" | "crdownload" | "download")
    )
}

fn is_structural_event(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
    )
}

fn is_content_or_lifecycle_event(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(_)
            | EventKind::Remove(_)
            | EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Name(_) | ModifyKind::Any)
    )
}

fn classify_watch_events(
    roots: &[WatchRoot],
    active_file: Option<&Path>,
    events: &[WatchEvent],
) -> Option<WorkspaceChangePayload> {
    let mut active_document_changed = false;
    let mut tree_changed = false;

    for ev in events {
        if !is_content_or_lifecycle_event(ev.kind) {
            continue;
        }
        let structural = is_structural_event(ev.kind);

        for path in &ev.paths {
            for root in roots {
                match root.kind {
                    WorkspaceKind::SingleFile => {
                        if paths_equal(path, &root.root_path) {
                            if active_file.is_some_and(|a| paths_equal(path, a)) {
                                active_document_changed = true;
                            }
                            if matches!(
                                ev.kind,
                                EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
                            ) {
                                tree_changed = true;
                            }
                        }
                    }
                    WorkspaceKind::Folder => {
                        if !path_is_within(path, &root.root_path) {
                            continue;
                        }
                        if should_ignore_path(&root.root_path, path) {
                            continue;
                        }
                        if active_file.is_some_and(|a| paths_equal(path, a)) {
                            active_document_changed = true;
                        }
                        if structural
                            && (is_supported_document_file(path)
                                || (path.extension().is_none() && !is_transient_temp_path(path))
                                || path.is_dir()
                                || matches!(ev.kind, EventKind::Remove(RemoveKind::Folder)))
                        {
                            tree_changed = true;
                        }
                    }
                }
            }
        }
    }

    if active_document_changed || tree_changed {
        Some(WorkspaceChangePayload {
            active_document_changed,
            tree_changed,
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, DataChange, RenameMode};

    #[test]
    fn failed_root_is_retried_without_replacing_healthy_or_nested_handles() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("offline");
        let healthy = tmp.path().join("good");
        let nested = parent.join("nested");
        let folder = |p: &Path| WatchRoot {
            kind: WorkspaceKind::Folder,
            root_path: p.to_owned(),
        };
        let file = |p: &str| WatchRoot {
            kind: WorkspaceKind::SingleFile,
            root_path: tmp.path().join(p),
        };
        let roots = vec![
            folder(&parent),
            folder(&nested),
            folder(&healthy),
            file("good/a.md"),
            file("new/f.md"),
            file("new/b.md"),
        ];
        let mut requested = Vec::new();
        let mut registered = RegisteredRoots::default();
        let first = registered.refresh(&roots, |path, _| {
            requested.push(path.to_owned());
            path != parent && path != tmp.path().join("new")
        });
        assert_eq!(requested.len(), 4);
        assert_eq!(first.len(), 3);
        assert!(first.contains(&folder(&nested)));
        assert!(first.contains(&file("good/a.md")));
        requested.clear();
        let all = registered.refresh(&roots, |path, _| {
            requested.push(path.to_owned());
            true
        });
        assert_eq!(requested, vec![parent, tmp.path().join("new")]);
        assert_eq!(all, roots);
        registered.refresh(&roots, |_, _| panic!("healthy handles should be reused"));
    }

    #[test]
    fn single_file_watcher_triggers_only_for_target_file() {
        let root = PathBuf::from(r"C:\Docs\note.md");
        let sibling = PathBuf::from(r"C:\Docs\other.md");
        let roots = vec![WatchRoot {
            kind: WorkspaceKind::SingleFile,
            root_path: root.clone(),
        }];

        assert_eq!(
            classify_watch_events(
                &roots,
                Some(&root),
                &[WatchEvent {
                    kind: EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
                    paths: vec![root.clone()],
                }]
            ),
            Some(WorkspaceChangePayload {
                active_document_changed: true,
                tree_changed: true,
            })
        );

        assert_eq!(
            classify_watch_events(
                &roots,
                Some(&root),
                &[WatchEvent {
                    kind: EventKind::Modify(ModifyKind::Data(DataChange::Content)),
                    paths: vec![sibling],
                }]
            ),
            None
        );
    }

    #[test]
    fn folder_watcher_classifies_active_edit_tree_changes_and_ignores_hidden() {
        let root = PathBuf::from(r"C:\Docs");
        let active = root.join("chapter-1.md");
        let sibling = root.join("chapter-2.md");
        let hidden = root.join(".git").join("index");
        let ignored_ext = root.join("notes.tmp");
        let roots = vec![WatchRoot {
            kind: WorkspaceKind::Folder,
            root_path: root.clone(),
        }];

        assert_eq!(
            classify_watch_events(
                &roots,
                Some(&active),
                &[WatchEvent {
                    kind: EventKind::Modify(ModifyKind::Data(DataChange::Content)),
                    paths: vec![active.clone()],
                }]
            ),
            Some(WorkspaceChangePayload {
                active_document_changed: true,
                tree_changed: false,
            })
        );

        assert_eq!(
            classify_watch_events(
                &roots,
                Some(&active),
                &[
                    WatchEvent {
                        kind: EventKind::Create(CreateKind::File),
                        paths: vec![sibling],
                    },
                    WatchEvent {
                        kind: EventKind::Remove(RemoveKind::File),
                        paths: vec![hidden, ignored_ext],
                    }
                ]
            ),
            Some(WorkspaceChangePayload {
                active_document_changed: false,
                tree_changed: true,
            })
        );

        assert_eq!(
            classify_watch_events(
                &roots,
                Some(&active),
                &[WatchEvent {
                    kind: EventKind::Modify(ModifyKind::Data(DataChange::Content)),
                    paths: vec![
                        root.join(".reed").join("notes.json"),
                        root.join("dist").join("bundle.md"),
                        root.join("NODE_MODULES").join("pkg").join("README.md"),
                        root.join("temp.swp"),
                    ],
                }]
            ),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn dot_prefixed_ancestor_dir_with_different_case_still_triggers_events() {
        let root = PathBuf::from(r"C:\Users\alice\.config\docs");
        let event_path = PathBuf::from(r"c:\users\alice\.config\docs\note.md");
        let roots = vec![WatchRoot {
            kind: WorkspaceKind::Folder,
            root_path: root,
        }];

        assert_eq!(
            classify_watch_events(
                &roots,
                Some(&event_path),
                &[WatchEvent {
                    kind: EventKind::Modify(ModifyKind::Data(DataChange::Content)),
                    paths: vec![event_path.clone()],
                }]
            ),
            Some(WorkspaceChangePayload {
                active_document_changed: true,
                tree_changed: false,
            })
        );
    }

    #[test]
    fn dot_containing_directory_creation_triggers_tree_refresh() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().to_path_buf();
        let dot_dir = root.join("v1.0");
        std::fs::create_dir_all(&dot_dir).unwrap();

        let roots = vec![WatchRoot {
            kind: WorkspaceKind::Folder,
            root_path: root,
        }];
        assert_eq!(
            classify_watch_events(
                &roots,
                None,
                &[WatchEvent {
                    kind: EventKind::Create(CreateKind::Folder),
                    paths: vec![dot_dir],
                }]
            ),
            Some(WorkspaceChangePayload {
                active_document_changed: false,
                tree_changed: true,
            })
        );
    }

    #[test]
    fn multi_root_watcher_tracks_folder_and_standalone_file_simultaneously() {
        let folder = PathBuf::from(r"C:\Docs");
        let standalone = PathBuf::from(r"D:\Notes\memo.md");
        let unrelated = PathBuf::from(r"D:\Notes\other.md");
        let active = folder.join("a.md");

        let roots = vec![
            WatchRoot {
                kind: WorkspaceKind::Folder,
                root_path: folder.clone(),
            },
            WatchRoot {
                kind: WorkspaceKind::SingleFile,
                root_path: standalone.clone(),
            },
        ];

        assert_eq!(
            classify_watch_events(
                &roots,
                Some(&active),
                &[WatchEvent {
                    kind: EventKind::Remove(RemoveKind::File),
                    paths: vec![standalone],
                }]
            ),
            Some(WorkspaceChangePayload {
                active_document_changed: false,
                tree_changed: true,
            })
        );

        assert_eq!(
            classify_watch_events(
                &roots,
                Some(&active),
                &[WatchEvent {
                    kind: EventKind::Modify(ModifyKind::Data(DataChange::Content)),
                    paths: vec![unrelated],
                }]
            ),
            None
        );
    }

    #[test]
    fn dot_prefixed_document_and_deleted_dot_folder_trigger_events() {
        let root = PathBuf::from(r"C:\Docs");
        let dot_doc = root.join(".notes.md");
        let deleted_dot_dir = root.join("v1.0");
        let roots = vec![WatchRoot {
            kind: WorkspaceKind::Folder,
            root_path: root.clone(),
        }];

        assert_eq!(
            classify_watch_events(
                &roots,
                Some(&dot_doc),
                &[WatchEvent {
                    kind: EventKind::Modify(ModifyKind::Data(DataChange::Content)),
                    paths: vec![dot_doc.clone()],
                }]
            ),
            Some(WorkspaceChangePayload {
                active_document_changed: true,
                tree_changed: false,
            })
        );

        assert_eq!(
            classify_watch_events(
                &roots,
                None,
                &[WatchEvent {
                    kind: EventKind::Remove(RemoveKind::Folder),
                    paths: vec![deleted_dot_dir],
                }]
            ),
            Some(WorkspaceChangePayload {
                active_document_changed: false,
                tree_changed: true,
            })
        );
    }

    #[test]
    fn apply_overflow_does_nothing_when_not_overflowed() {
        let overflowed = AtomicBool::new(false);
        let roots = vec![WatchRoot {
            kind: WorkspaceKind::Folder,
            root_path: PathBuf::from(r"C:\Docs"),
        }];
        let active = PathBuf::from(r"C:\Docs\a.md");
        let mut pending_active = false;
        let mut pending_tree = false;

        assert!(!apply_overflow_if_needed(
            &overflowed,
            &roots,
            Some(&active),
            &mut pending_active,
            &mut pending_tree,
        ));
        assert!(!overflowed.load(Ordering::Acquire));
        assert!(!pending_active);
        assert!(!pending_tree);
    }

    #[test]
    fn apply_overflow_marks_tree_and_active_for_folder_root() {
        let overflowed = AtomicBool::new(true);
        let roots = vec![WatchRoot {
            kind: WorkspaceKind::Folder,
            root_path: PathBuf::from(r"C:\Docs"),
        }];
        let active = PathBuf::from(r"C:\Docs\a.md");
        let mut pending_active = false;
        let mut pending_tree = false;

        assert!(apply_overflow_if_needed(
            &overflowed,
            &roots,
            Some(&active),
            &mut pending_active,
            &mut pending_tree,
        ));
        assert!(!overflowed.load(Ordering::Acquire));
        assert!(pending_active);
        assert!(pending_tree);
    }

    #[test]
    fn apply_overflow_leaves_active_unset_without_active_file() {
        let overflowed = AtomicBool::new(true);
        let roots = vec![WatchRoot {
            kind: WorkspaceKind::Folder,
            root_path: PathBuf::from(r"C:\Docs"),
        }];
        let mut pending_active = false;
        let mut pending_tree = false;

        assert!(apply_overflow_if_needed(
            &overflowed,
            &roots,
            None,
            &mut pending_active,
            &mut pending_tree,
        ));
        assert!(pending_tree);
        assert!(!pending_active);
    }

    #[test]
    fn apply_overflow_marks_active_only_for_single_file_root() {
        let overflowed = AtomicBool::new(true);
        let roots = vec![WatchRoot {
            kind: WorkspaceKind::SingleFile,
            root_path: PathBuf::from(r"D:\Notes\memo.md"),
        }];
        let active = PathBuf::from(r"D:\Notes\memo.md");
        let mut pending_active = false;
        let mut pending_tree = false;

        assert!(apply_overflow_if_needed(
            &overflowed,
            &roots,
            Some(&active),
            &mut pending_active,
            &mut pending_tree,
        ));
        assert!(pending_active);
        assert!(!pending_tree);
    }
}
