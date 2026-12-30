//! Roll back only the sidecars touched by the transaction. The original state
//! file remains the snapshot until its atomic replacement commits the transaction.
use super::*;
use crate::state::{PersistedState, StateStore};
use std::collections::HashSet;

const MAX_JOURNAL_BYTES: usize = 64 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Journal {
    id: String,
    files: Vec<Snapshot>,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    doc: String,
    root: Option<PathBuf>,
    before: Option<String>,
    after_hash: Option<String>,
}

fn journal_path(store: &StateStore) -> PathBuf {
    store.state_file.with_extension("restore-pending.json")
}

fn read_current(path: &Path) -> Result<Option<String>, CoreError> {
    Ok(FileAnnotationStore::read_file_bounded(path, MAX_SIDECAR_BYTES)?.map(|(text, _)| text))
}

fn sync_parent(path: &Path) -> Result<(), CoreError> {
    #[cfg(unix)]
    {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn remove_synced(path: &Path) -> Result<(), CoreError> {
    match fs::remove_file(path) {
        Ok(()) => sync_parent(path),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn atomic_file(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    let dir = path
        .parent()
        .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(path)))?;
    let mut temp = NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| CoreError::Io(e.error))?;
    sync_parent(path)
}

impl Snapshot {
    // Never replay arbitrary file names from a serialized journal.
    fn destination(
        &self,
        notes: &FileAnnotationStore,
        state: &PersistedState,
    ) -> Result<PathBuf, CoreError> {
        let Some(root) = self.root.as_ref() else {
            return Ok(notes.sidecar_path_for_normalized(&self.doc));
        };
        if !state.opened_targets.iter().any(|t| {
            t.kind == crate::WorkspaceKind::Folder && crate::paths_equal(Path::new(&t.path), root)
        }) || !crate::paths_equal(&canonicalize_local_path(root)?, root)
        {
            return Err(CoreError::OutOfScope(normalize_display_path(root)));
        }
        FileAnnotationStore::portable_sidecar_for(Path::new(&self.doc), root)?
            .map(|(_, path, _)| path)
            .ok_or_else(|| CoreError::OutOfScope(self.doc.clone()))
    }

    fn install(&self, path: &Path, content: Option<&str>) -> Result<(), CoreError> {
        if let Some(bytes) = content {
            let parent = path
                .parent()
                .ok_or_else(|| CoreError::InvalidPath(self.doc.clone()))?;
            if self.root.is_some() {
                FileAnnotationStore::ensure_portable_dir_safe(parent)?;
            } else {
                fs::create_dir_all(parent)?;
            }
            atomic_file(path, bytes.as_bytes())
        } else {
            remove_synced(path)
        }
    }

    fn undo(&self, notes: &FileAnnotationStore, state: &PersistedState) -> Result<(), CoreError> {
        let target = self.destination(notes, state)?;
        let current = read_current(&target)?;
        if current == self.before {
            return Ok(());
        }
        if current.as_ref().map(|s| sha256_hex(s.as_bytes())) != self.after_hash {
            return Err(CoreError::Render(
                "批注已被其他操作修改，保留恢复日志。".into(),
            ));
        }
        self.install(&target, self.before.as_deref())
    }
}

impl FileAnnotationStore {
    /// Read-only diff. In particular this must not unarchive or move files.
    pub fn preview_backup_notes(
        &self,
        item: &AnnotationImport<'_>,
    ) -> Result<AnnotationImportStats, CoreError> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut files = Vec::new();
        let mut contents = Vec::new();
        self.plan_notes(item, &mut files, &mut contents)
    }

    fn plan_notes(
        &self,
        item: &AnnotationImport<'_>,
        files: &mut Vec<Snapshot>,
        contents: &mut Vec<Option<String>>,
    ) -> Result<AnnotationImportStats, CoreError> {
        if item.incoming.is_empty() {
            return Ok(AnnotationImportStats::default());
        }
        if item.incoming.len() > MAX_ANNOTATIONS_PER_DOC * 4
            || item
                .incoming
                .iter()
                .any(|a| Self::sanitize_annotation(a).is_none())
        {
            return Err(CoreError::Render("备份含有无效或过多的批注。".into()));
        }
        let normalized = Self::normalized_doc_path(&item.path);
        let portable = match &item.portable_root {
            Some(root) => Some(
                Self::portable_sidecar_for(&item.path, root)?
                    .ok_or_else(|| CoreError::OutOfScope(normalized.clone()))?,
            ),
            None => None,
        };
        let local = self.sidecar_path_for_normalized(&normalized);
        let target = portable.as_ref().map(|(_, p, _)| p).unwrap_or(&local);
        for path in std::iter::once(&local).chain(portable.as_ref().map(|(_, p, _)| p)) {
            if !path.try_exists()?
                && path.parent().is_some_and(Path::is_dir)
                && path
                    .with_extension(format!("{}.recycled", recycle::identity(&item.path)?))
                    .try_exists()?
            {
                return Err(CoreError::Render(
                    "请先打开已从回收站恢复的书籍，再重新预览批注。".into(),
                ));
            }
        }
        let (doc, mut stats) = self.prepare_notes_locked(item, &normalized, portable.as_ref())?;
        stats.skipped = item.incoming.len() - stats.added - stats.conflicts;
        if stats.restored_documents > 0 {
            let after = Self::encode_sidecar(target, &doc)?;
            files.push(Snapshot {
                doc: normalized.clone(),
                root: item.portable_root.clone(),
                before: read_current(target)?,
                after_hash: Some(sha256_hex(after.as_bytes())),
            });
            contents.push(Some(after));
            if portable.is_some() {
                if let Some(before) = read_current(&local)? {
                    files.push(Snapshot {
                        doc: normalized,
                        root: None,
                        before: Some(before),
                        after_hash: None,
                    });
                    contents.push(None);
                }
            }
        }
        Ok(stats)
    }

    pub fn recover_pending_restore(&self, store: &mut StateStore) {
        let mut suspension = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !store.is_read_only() {
            if let Err(e) = self.recover_locked(store) {
                store.suspend_writes(&format!("无法确认上次恢复结果，已保留批注和恢复日志。{e}"));
            }
        }
        *suspension = store.read_only_reason().map(str::to_owned);
    }

    fn recover_locked(&self, store: &StateStore) -> Result<(), CoreError> {
        let path = journal_path(store);
        let Some((json, _)) = Self::read_file_bounded(&path, MAX_JOURNAL_BYTES)? else {
            return Ok(());
        };
        // A parser fallback has lost the receipt. Neither edition is safe to discard.
        if store.loaded_corrupt_state() {
            return Err(CoreError::Render(
                "阅读状态损坏，请先恢复原状态文件并重启。".into(),
            ));
        }
        let journal: Journal = serde_json::from_str(&json)?;
        if store.state().restore_commit.as_ref() == Some(&journal.id) {
            return remove_synced(&path);
        }
        // On restart we do not know which writes had reached disk.
        self.rollback_locked(store, &journal.files)
    }

    fn rollback_locked(&self, store: &StateStore, files: &[Snapshot]) -> Result<(), CoreError> {
        let mut pending = files.iter().rev().peekable();
        let mut undo = || {
            while let Some(file) = pending.peek() {
                file.undo(self, store.state())?;
                pending.next();
            }
            remove_synced(&journal_path(store))
        };
        // A temporary Windows handle without FILE_SHARE_DELETE can block either
        // replacement or removal. Share one backoff budget across the whole undo.
        // Re-resolve and recheck the failed snapshot on every attempt.
        #[cfg(windows)]
        for delay in [10, 20, 40, 80, 160] {
            match undo() {
                Err(CoreError::Io(err)) if matches!(err.raw_os_error(), Some(5 | 32 | 33)) => {
                    std::thread::sleep(std::time::Duration::from_millis(delay));
                }
                result => return result,
            }
        }
        undo()
    }

    pub fn commit_backup(
        &self,
        store: &mut StateStore,
        next: PersistedState,
        items: &[AnnotationImport<'_>],
    ) -> Result<AnnotationImportStats, CoreError> {
        self.commit_backup_with_conflict_policy(store, next, items, |_| true)
    }

    /// Check conflict consent under the same sidecar lock as the restore.
    /// A preview can outlive another edit to a local note.
    pub fn commit_backup_with_conflict_policy(
        &self,
        store: &mut StateStore,
        next: PersistedState,
        items: &[AnnotationImport<'_>],
        allow_conflict_copies: impl Fn(&Path) -> bool,
    ) -> Result<AnnotationImportStats, CoreError> {
        self.commit_checked(store, next, items, allow_conflict_copies, |_| Ok(()))
    }

    fn commit_checked(
        &self,
        store: &mut StateStore,
        mut next: PersistedState,
        items: &[AnnotationImport<'_>],
        allow_conflict_copies: impl Fn(&Path) -> bool,
        mut before_write: impl FnMut(usize) -> Result<(), CoreError>,
    ) -> Result<AnnotationImportStats, CoreError> {
        let mut suspension = self.lock_for_write()?;
        store.ensure_writable()?;
        if let Err(err) = self.recover_locked(store) {
            let reason = format!("无法确认上次恢复结果，已保留批注和恢复日志。{err}");
            store.suspend_writes(&reason);
            *suspension = Some(reason.clone());
            return Err(CoreError::Render(reason));
        }
        let mut files = Vec::new();
        let mut contents = Vec::new();
        let mut stats = AnnotationImportStats::default();
        let mut size = 0;
        let mut seen = HashSet::new();
        for item in items {
            let start = files.len();
            let diff = self.plan_notes(item, &mut files, &mut contents)?;
            if diff.conflicts > 0 && !allow_conflict_copies(&item.path) {
                return Err(CoreError::Render(
                    "预览后本地批注发生冲突，请重新核对。".into(),
                ));
            }
            stats.existing += diff.existing;
            stats.added += diff.added;
            stats.conflicts += diff.conflicts;
            stats.skipped += diff.skipped;
            stats.restored_documents += diff.restored_documents;
            for (file, bytes) in files[start..].iter().zip(&contents[start..]) {
                let target = file.destination(self, store.state())?;
                if !seen.insert(path_compare_key(&normalize_display_path(&target))) {
                    return Err(CoreError::Render("多条记录指向同一批注文件。".into()));
                }
                size += file.before.as_ref().map_or(0, String::len)
                    + bytes.as_ref().map_or(0, String::len);
                if size > MAX_JOURNAL_BYTES {
                    return Err(CoreError::Render(
                        "恢复快照超过 64 MiB，请分批导入。".into(),
                    ));
                }
            }
        }
        if files.is_empty() {
            crate::backup::check_limits(&next, store.state())?;
            if &next != store.state() {
                store.update_and_save(|s| *s = next)?;
            }
            return Ok(stats);
        }
        let path = journal_path(store);
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let mut pending = NamedTempFile::new_in(parent)?;
        let id = pending
            .path()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        next.restore_commit = Some(id.clone());
        crate::backup::check_limits(&next, store.state())?;
        let journal = Journal { id, files };
        serde_json::to_writer(&mut pending, &journal)?;
        if pending.as_file().metadata()?.len() > MAX_JOURNAL_BYTES as u64 {
            return Err(CoreError::Render("恢复快照过大，请分批导入。".into()));
        }
        pending.as_file().sync_all()?;
        pending
            .persist_noclobber(&path)
            .map_err(|err| CoreError::Io(err.error))?;
        let mut attempted = 0;
        let apply = (|| {
            sync_parent(&path)?;
            for (i, (file, content)) in journal.files.iter().zip(&contents).enumerate() {
                before_write(i)?;
                let target = file.destination(self, store.state())?;
                if read_current(&target)? != file.before {
                    return Err(CoreError::Render(
                        "写入期间批注发生变化，请重新预览。".into(),
                    ));
                }
                // A post-rename directory sync can fail even after the file changed.
                attempted = i + 1;
                file.install(&target, content.as_deref())?;
            }
            before_write(contents.len())?;
            store.update_and_save(|s| *s = next)
        })();
        if let Err(e) = apply {
            // Untouched files may have been edited externally. Never undo them
            // or let their current content prevent restoring the earlier writes.
            if let Err(rollback) = self.rollback_locked(store, &journal.files[..attempted]) {
                let reason =
                    format!("恢复未完成，请保留恢复日志并重新连接书库后重启。{e}。{rollback}");
                store.suspend_writes(&reason);
                *suspension = Some(reason.clone());
                return Err(CoreError::Render(reason));
            }
            return Err(e);
        }
        // Failure to remove the receipt is safe: the commit ID is already durable.
        let _ = remove_synced(&path);
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::WorkspaceTarget;

    fn sample(id: &str) -> Annotation {
        Annotation {
            id: id.to_owned(),
            anchor: AnnotationAnchor {
                section_id: None,
                exact: "quote".into(),
                prefix: String::new(),
                suffix: String::new(),
                source_line: 1,
                heading_title: None,
                heading_id: None,
                section_index: None,
            },
            color: HighlightColor::Yellow,
            note: "from backup".into(),
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn restore_second_sidecar_and_state_failures_undo_exact_bytes() {
        // An app-data sidecar followed by a new portable one exercises both undo paths.
        for fail_at in [1, 2] {
            let temp = tempfile::TempDir::new().unwrap();
            let root = canonical_display_path(temp.path());
            let file = root.join("state.json");
            let mut store = StateStore::load(file.clone());
            let notes = FileAnnotationStore::new(root.join("annotations"));
            let a = root.join("a.md");
            let b = root.join("b.md");
            fs::write(&a, "first").unwrap();
            fs::write(&b, "second").unwrap();
            store
                .update_and_save(|s| {
                    s.opened_targets.push(WorkspaceTarget {
                        kind: crate::WorkspaceKind::Folder,
                        path: normalize_display_path(&root),
                    })
                })
                .unwrap();
            let original = fs::read(&file).unwrap();
            notes
                .merge_annotations_with_root(&a, None, &[sample("local")])
                .unwrap();
            let local = notes.sidecar_path_for_normalized(&normalize_display_path(&a));
            let portable = FileAnnotationStore::portable_sidecar_for(&b, &root)
                .unwrap()
                .unwrap()
                .1;
            let before = fs::read(&local).unwrap();
            let incoming = [sample("new")];
            let items = [
                AnnotationImport {
                    path: a,
                    portable_root: None,
                    incoming: &incoming,
                },
                AnnotationImport {
                    path: b,
                    portable_root: Some(root.clone()),
                    incoming: &incoming,
                },
            ];
            let mut candidate = store.state().clone();
            candidate.theme = ThemeMode::Sepia;
            let failure = notes
                .commit_checked(
                    &mut store,
                    candidate,
                    &items,
                    |_| true,
                    |index| {
                        if index == fail_at {
                            assert_ne!(fs::read(&local).unwrap(), before);
                            assert_eq!(portable.exists(), fail_at == 2);
                            return Err(CoreError::Render("injected failure".into()));
                        }
                        Ok(())
                    },
                )
                .unwrap_err();
            assert!(
                matches!(&failure, CoreError::Render(msg) if msg == "injected failure"),
                "failed at {fail_at}, rollback reported {failure}"
            );
            assert_eq!(fs::read(&local).unwrap(), before);
            assert_eq!(fs::read(&file).unwrap(), original);
            assert!(!portable.exists());
            assert!(!journal_path(&store).exists());
        }
    }

    #[test]
    fn rollback_never_touches_a_later_file_changed_before_its_write() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let mut state = StateStore::load(root.join("state.json"));
        let notes = FileAnnotationStore::new(root.join("annotations"));
        let incoming = [sample("incoming")];
        let items = ["a.md", "b.md"].map(|name| AnnotationImport {
            path: root.join(name),
            portable_root: None,
            incoming: &incoming,
        });
        for item in &items {
            fs::write(&item.path, "book").unwrap();
        }
        let [a, b] = items
            .each_ref()
            .map(|item| notes.sidecar_path_for_normalized(&normalize_display_path(&item.path)));
        let next = state.state().clone();
        let external = br#"{"version":1,"docPath":"b.md","annotations":[]}"#;
        let failure = notes
            .commit_checked(
                &mut state,
                next,
                &items,
                |_| true,
                |index| {
                    if index == 1 {
                        assert!(a.exists());
                        fs::write(&b, external)?;
                    }
                    Ok(())
                },
            )
            .unwrap_err();
        assert!(
            failure.to_string().contains("写入期间批注发生变化"),
            "{failure}"
        );
        assert_eq!(fs::read(b).unwrap(), external);
        assert!(!a.exists(), "{failure}");
        assert!(!state.is_read_only());
        assert!(!journal_path(&state).exists());
    }

    #[cfg(windows)]
    #[test]
    fn rollback_rechecks_a_temporarily_locked_sidecar_before_replacing_or_removing_it() {
        use std::os::windows::fs::OpenOptionsExt;
        for before in [Some("before"), None] {
            let temp = tempfile::TempDir::new().unwrap();
            let root = canonical_display_path(temp.path());
            let mut state = StateStore::load(root.join("state.json"));
            let notes = FileAnnotationStore::new(root.join("annotations"));
            let doc = normalize_display_path(&root.join("a.md"));
            let target = notes.sidecar_path_for_normalized(&doc);
            fs::create_dir_all(&notes.dir).unwrap();
            fs::write(&target, "after").unwrap();
            let journal = Journal {
                id: "uncommitted".into(),
                files: vec![Snapshot {
                    doc,
                    root: None,
                    before: before.map(str::to_owned),
                    after_hash: Some(sha256_hex(b"after")),
                }],
            };
            fs::write(journal_path(&state), serde_json::to_vec(&journal).unwrap()).unwrap();
            // FILE_SHARE_READ | FILE_SHARE_WRITE, temporarily deny atomic replacement.
            let lock = fs::OpenOptions::new()
                .read(true)
                .share_mode(3)
                .open(&target)
                .unwrap();
            let unlock = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(35));
                drop(lock);
            });
            notes.recover_pending_restore(&mut state);
            unlock.join().unwrap();
            assert!(!state.is_read_only(), "{:?}", state.read_only_reason());
            assert_eq!(read_current(&target).unwrap().as_deref(), before);
            assert!(!journal_path(&state).exists());
        }
    }

    #[test]
    fn fresh_restore_receipt_after_corrupt_startup_survives_delayed_cleanup() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let file = root.join("state.json");
        fs::write(&file, "{").unwrap();
        let mut store = StateStore::load(file.clone());
        let notes = FileAnnotationStore::new(root.join("annotations"));
        let book = root.join("a.md");
        fs::write(&book, "book").unwrap();
        let log = journal_path(&store);
        notes.recover_pending_restore(&mut store);
        store.finish_startup_recovery();
        store.update_and_save_relaxed(|_| {}).unwrap();
        assert!(store.loaded_corrupt_state());

        let incoming = [sample("fresh")];
        let items = [AnnotationImport {
            path: book.clone(),
            portable_root: None,
            incoming: &incoming,
        }];
        let mut receipt = Vec::new();
        let candidate = store.state().clone();
        notes
            .commit_checked(
                &mut store,
                candidate,
                &items,
                |_| true,
                |_| {
                    receipt = fs::read(&log)?;
                    Ok(())
                },
            )
            .unwrap();
        assert!(!store.loaded_corrupt_state());
        assert!(!receipt.is_empty());
        // Recreate the exact journal left by a failed post-commit unlink.
        fs::write(&log, &receipt).unwrap();
        let candidate = store.state().clone();
        notes.commit_backup(&mut store, candidate, &[]).unwrap();
        assert!(!store.is_read_only());
        assert!(!log.exists());
        fs::write(&log, &receipt).unwrap();
        let mut reopened = StateStore::load(file);
        notes.recover_pending_restore(&mut reopened);
        assert!(!reopened.is_read_only());
        assert!(!log.exists());
        assert_eq!(notes.list(&book).unwrap().len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn rollback_preserves_a_persistent_lock_and_conflicts_until_restart_can_undo() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = tempfile::TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let file = root.join("state.json");
        let mut state = StateStore::load(file.clone());
        let notes = FileAnnotationStore::new(root.join("annotations"));
        let doc = root.join("a.md");
        fs::write(&doc, "book").unwrap();
        let target = notes.sidecar_path_for_normalized(&normalize_display_path(&doc));
        let log = journal_path(&state);
        let mut lock = None;
        let incoming = [sample("new")];
        let next = state.state().clone();
        notes
            .commit_checked(
                &mut state,
                next,
                &[AnnotationImport {
                    path: doc,
                    portable_root: None,
                    incoming: &incoming,
                }],
                |_| true,
                |index| {
                    if index == 1 {
                        lock = Some(
                            fs::OpenOptions::new()
                                .read(true)
                                .share_mode(3)
                                .open(&target)?,
                        );
                        return Err(CoreError::Render("state write failed".into()));
                    }
                    Ok(())
                },
            )
            .unwrap_err();
        assert!(lock.is_some() && state.is_read_only() && log.exists());
        assert!(notes.lock_for_write().is_err());
        drop(lock);
        let applied = fs::read(&target).unwrap();
        fs::write(&target, "external edit").unwrap();
        let mut reopened = StateStore::load(file.clone());
        notes.recover_pending_restore(&mut reopened);
        assert!(reopened.is_read_only() && log.exists());
        assert_eq!(fs::read(&target).unwrap(), b"external edit");

        // Only after the conflict has been resolved can the journal be replayed.
        fs::write(&target, applied).unwrap();
        let mut repaired = StateStore::load(file);
        notes.recover_pending_restore(&mut repaired);
        assert!(!repaired.is_read_only() && notes.lock_for_write().is_ok());
        assert!(!target.exists() && !log.exists());
    }

    #[test]
    fn a_save_alone_cannot_certify_an_unchecked_corrupt_snapshot() {
        let temp = tempfile::TempDir::new().unwrap();
        let file = canonical_display_path(temp.path()).join("state.json");
        fs::write(&file, "{").unwrap();
        let mut store = StateStore::load(file);
        store.update_and_save(|_| {}).unwrap();
        assert!(store.loaded_corrupt_state());
    }

    #[test]
    fn restore_restart_distinguishes_uncommitted_files_from_committed_receipts() {
        for committed in [false, true] {
            let temp = tempfile::TempDir::new().unwrap();
            let root = canonical_display_path(temp.path());
            let file = root.join("state.json");
            let mut store = StateStore::load(file.clone());
            let notes = FileAnnotationStore::new(root.join("annotations"));
            let path = root.join("a.md");
            fs::write(&path, "book").unwrap();
            let local = notes.sidecar_path_for_normalized(&normalize_display_path(&path));
            fs::create_dir_all(&notes.dir).unwrap();
            fs::write(&local, "after").unwrap();
            let journal = Journal {
                id: "example".into(),
                files: vec![Snapshot {
                    doc: normalize_display_path(&path),
                    root: None,
                    before: Some("before".into()),
                    after_hash: Some(sha256_hex(b"after")),
                }],
            };
            fs::write(journal_path(&store), serde_json::to_vec(&journal).unwrap()).unwrap();
            store
                .update_and_save(|s| s.restore_commit = committed.then_some(journal.id))
                .unwrap();
            drop(store);
            let mut reopened = StateStore::load(file);
            notes.recover_pending_restore(&mut reopened);
            assert!(!reopened.is_read_only());
            assert!(!journal_path(&reopened).exists());
            assert_eq!(
                fs::read_to_string(&local).unwrap(),
                if committed { "after" } else { "before" }
            );
        }
    }

    #[test]
    fn corrupt_state_preserves_journal_and_committed_notes_until_repair() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let file = root.join("state.json");
        let mut store = StateStore::load(file.clone());
        let notes = FileAnnotationStore::new(root.join("annotations"));
        let book = root.join("a.md");
        fs::write(&book, "book").unwrap();
        notes
            .merge_annotations_with_root(&book, None, &[sample("new")])
            .unwrap();
        let doc = normalize_display_path(&book);
        let local = notes.sidecar_path_for_normalized(&doc);
        let new = fs::read(&local).unwrap();
        let journal = Journal {
            id: "committed".into(),
            files: vec![Snapshot {
                doc,
                root: None,
                before: None,
                after_hash: Some(sha256_hex(&new)),
            }],
        };
        let log = journal_path(&store);
        let receipt = serde_json::to_vec(&journal).unwrap();
        fs::write(&log, &receipt).unwrap();
        store
            .update_and_save(|s| s.restore_commit = Some(journal.id))
            .unwrap();
        let healthy = fs::read(&file).unwrap();
        fs::write(&file, "{").unwrap();
        let mut broken = StateStore::load(file.clone());
        assert!(broken.loaded_corrupt_state());
        notes.recover_pending_restore(&mut broken);
        broken.finish_startup_recovery();
        assert!(broken.loaded_corrupt_state());
        assert!(broken.is_read_only());
        assert_eq!(fs::read(&log).unwrap(), receipt);
        assert_eq!(fs::read(&local).unwrap(), new);
        assert_eq!(notes.list(&book).unwrap().len(), 1);
        assert!(notes.delete(&book, "new").is_err());
        assert!(notes
            .merge_annotations_with_root(&book, None, &[sample("extra")])
            .is_err());
        assert_eq!(fs::read(&local).unwrap(), new);
        assert!(broken.save().is_err());
        assert_eq!(fs::read(&file).unwrap(), b"{");

        fs::write(&file, healthy).unwrap();
        let mut repaired = StateStore::load(file);
        notes.recover_pending_restore(&mut repaired);
        assert!(!repaired.is_read_only());
        assert!(!log.exists());
        assert_eq!(fs::read(&local).unwrap(), new);
        assert!(notes.delete(&book, "new").unwrap());
    }

    #[test]
    fn startup_preserves_the_first_write_suspension_and_skips_journal() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let mut store = StateStore::load(root.join("state.json"));
        let notes = FileAnnotationStore::new(root.join("annotations"));
        let log = journal_path(&store);
        fs::write(&log, "{bad journal").unwrap();
        store.suspend_writes("serial recovery");
        notes.recover_pending_restore(&mut store);
        assert_eq!(store.read_only_reason(), Some("serial recovery"));
        assert_eq!(fs::read_to_string(log).unwrap(), "{bad journal");
    }
}
