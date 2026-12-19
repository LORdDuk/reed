use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use reader_core::{
    is_supported_document_file, path_is_within, paths_equal, should_ignore_dir,
    strip_prefix_components, WorkspaceKind, MAX_OPENED_WORKSPACES,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(250);
const MAX_DEBOUNCE_WAIT: Duration = Duration::from_secs(1);
const MAX_PENDING_EVENTS: usize = 256;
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
    _watcher: RecommendedWatcher,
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

fn is_stopped(stop_rx: &mpsc::Receiver<()>) -> bool {
    matches!(
        stop_rx.try_recv(),
        Ok(()) | Err(TryRecvError::Disconnected)
    )
}

impl WorkspaceWatcherState {
    pub fn sync_targets(
        &self,
        app: &AppHandle,
        mut roots: Vec<WatchRoot>,
        active_file: Option<PathBuf>,
    ) {
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };

        roots.truncate(MAX_OPENED_WORKSPACES);
        if roots.is_empty() {
            *guard = None;
            return;
        }

        let signature = normalized_signature(&roots);
        if let Some(existing) = guard.as_ref() {
            if existing.signature == signature {
                if let Ok(mut active_slot) = existing.active_file.lock() {
                    *active_slot = active_file;
                }
                return;
            }
        }

        // Drop old watcher (signals stop_tx in Drop) before creating the new OS handle.
        *guard = None;

        let (event_tx, event_rx) = mpsc::channel::<WatchEvent>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let active_file_shared = Arc::new(Mutex::new(active_file));

        let watcher_result = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(ev) = res {
                if is_content_or_lifecycle_event(ev.kind) {
                    let _ = event_tx.send(WatchEvent {
                        kind: ev.kind,
                        paths: ev.paths,
                    });
                }
            }
        });

        let Ok(mut watcher) = watcher_result else {
            return;
        };

        // Deduplicate nested folder roots (keep outermost folders only).
        let mut raw_folders: Vec<PathBuf> = roots
            .iter()
            .filter(|r| r.kind == WorkspaceKind::Folder)
            .map(|r| r.root_path.clone())
            .collect();
        raw_folders.sort_by_key(|p| p.components().count());

        let mut folder_roots: Vec<PathBuf> = Vec::new();
        for folder in raw_folders {
            if folder_roots.iter().any(|outer| path_is_within(&folder, outer)) {
                continue;
            }
            folder_roots.push(folder);
        }

        let mut watched_any = false;
        for folder in &folder_roots {
            if watcher.watch(folder, RecursiveMode::Recursive).is_ok() {
                watched_any = true;
            }
        }

        let mut watched_parents: Vec<PathBuf> = Vec::new();
        for root in roots.iter().filter(|r| r.kind == WorkspaceKind::SingleFile) {
            let Some(parent) = root.root_path.parent() else {
                continue;
            };
            if folder_roots.iter().any(|fr| path_is_within(parent, fr)) {
                continue;
            }
            if watched_parents.iter().any(|p| paths_equal(p, parent)) {
                continue;
            }
            if watcher.watch(parent, RecursiveMode::NonRecursive).is_ok() {
                watched_parents.push(parent.to_path_buf());
                watched_any = true;
            }
        }

        if !watched_any {
            return;
        }

        let app_handle = app.clone();
        let watched_roots = roots;
        let active_file_thread = Arc::clone(&active_file_shared);

        thread::spawn(move || {
            let mut pending: Vec<WatchEvent> = Vec::new();
            let mut first_event_at: Option<Instant> = None;
            let mut deadline: Option<Instant> = None;

            loop {
                if is_stopped(&stop_rx) {
                    break;
                }
                let timeout = match deadline {
                    Some(dl) => dl.saturating_duration_since(Instant::now()),
                    None => Duration::from_millis(500),
                };
                match event_rx.recv_timeout(timeout) {
                    Ok(ev) => {
                        if is_stopped(&stop_rx) {
                            break;
                        }
                        let current_active = active_file_thread
                            .lock()
                            .ok()
                            .and_then(|slot| slot.clone());
                        // Pre-filter irrelevant events (e.g. .git / target / node_modules noise)
                        // so background builds cannot starve active document reloads.
                        if classify_watch_events(
                            &watched_roots,
                            current_active.as_deref(),
                            std::slice::from_ref(&ev),
                        )
                        .is_none()
                        {
                            continue;
                        }
                        if pending.len() < MAX_PENDING_EVENTS {
                            pending.push(ev);
                        }
                        let now = Instant::now();
                        let burst_start = *first_event_at.get_or_insert(now);
                        let cap_deadline = burst_start + MAX_DEBOUNCE_WAIT;
                        deadline = Some((now + DEBOUNCE_WINDOW).min(cap_deadline));
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if is_stopped(&stop_rx) {
                            break;
                        }
                        if let Some(dl) = deadline {
                            if Instant::now() >= dl && !pending.is_empty() {
                                let batch = std::mem::take(&mut pending);
                                first_event_at = None;
                                deadline = None;
                                let current_active = active_file_thread
                                    .lock()
                                    .ok()
                                    .and_then(|slot| slot.clone());
                                if let Some(payload) = classify_watch_events(
                                    &watched_roots,
                                    current_active.as_deref(),
                                    &batch,
                                ) {
                                    if is_stopped(&stop_rx) {
                                        break;
                                    }
                                    if let Some(window) = app_handle.get_webview_window("main") {
                                        let _ = window.emit(WORKSPACE_CHANGED_EVENT, payload);
                                    }
                                }
                            }
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });

        *guard = Some(ActiveWatcher {
            signature,
            active_file: active_file_shared,
            _watcher: watcher,
            stop_tx,
        });
    }
}

fn should_ignore_path(root: &Path, path: &Path) -> bool {
    let Some(rel) = strip_prefix_components(path, root) else {
        return true;
    };
    for comp in rel.components() {
        if let Component::Normal(part) = comp {
            let text = part.to_string_lossy();
            if should_ignore_dir(&text) {
                return true;
            }
        }
    }
    false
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
                                || path.extension().is_none()
                                || path.is_dir())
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
    use notify::event::{CreateKind, DataChange, RemoveKind, RenameMode};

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
}
