//! A journal is durable before replacing either the EPUB or its metadata. A
//! matching generation in reader state is the sole commit point. File cleanup
//! is retryable and cannot turn a committed update into a failed import.
use super::*;
use reader_core::StateStore;

const RECOVERY: &str = "连载恢复未完成。请检查可用空间和目录权限后重启，原书和更新现场已保留。";
const MAX_META: u64 = 6 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    generation: String,
    title: String,
    digest: String,
    previous: Option<String>,
}

fn sync_dir(_dir: &Path) -> R<()> {
    #[cfg(unix)]
    fs::File::open(_dir)
        .and_then(|d| d.sync_all())
        .map_err(|_| IO)?;
    Ok(())
}

fn exists(dir: &Path, name: &str) -> R<bool> {
    let path = dir.join(name);
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && safe(dir, name) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => Err(IO.into()),
    }
}

fn matches_file(dir: &Path, name: &str, expected: &str) -> R<()> {
    if !exists(dir, name)?
        || hex(&digest(
            &dir.join(name),
            MAX_BOOK_BYTES,
            &CancellationToken::new(),
        )?) != expected
    {
        return Err(RECOVERY.into());
    }
    Ok(())
}

fn clear(dir: &Path) -> R<()> {
    sync_dir(dir)?;
    fs::remove_file(dir.join(JOURNAL)).map_err(|_| IO)?;
    sync_dir(dir)
}

// Rename the synced before-images instead of allocating another book-sized copy
// on a full disk. Both steps can be retried after a crash between the renames.
fn restore_previous(dir: &Path, expected: Option<&str>) -> R<()> {
    let has_meta = exists(dir, BACKUP)?;
    let old = metadata(dir, if has_meta { BACKUP } else { META })?;
    if expected.is_some_and(|digest| digest != old.digest) {
        return Err(RECOVERY.into());
    }
    let name = filename(&old.title, Format::Epub);
    let has_book = exists(dir, OLD)?;
    matches_file(dir, if has_book { OLD } else { &name }, &old.digest)?;
    exists(dir, &name)?;
    exists(dir, META)?;
    if has_book {
        fs::rename(dir.join(OLD), dir.join(&name)).map_err(|_| RECOVERY)?;
    }
    if has_meta {
        fs::rename(dir.join(BACKUP), dir.join(META)).map_err(|_| RECOVERY)?;
    }
    clear(dir)
}

fn reconcile(dir: &Path, is_committed: impl FnOnce(&str) -> bool) -> R<()> {
    if !exists(dir, JOURNAL)? {
        return Ok(());
    }
    let data = read(dir, JOURNAL, 64 * 1024)?;
    if data == b"pending" {
        // Only the old builds wrote unversioned journals.
        return restore_previous(dir, None);
    }
    let pending: Pending = serde_json::from_slice(&data).map_err(|_| RECOVERY)?;
    if !valid_id(&pending.generation)
        || !valid_id(&pending.digest)
        || pending.previous.as_ref().is_some_and(|d| !valid_id(d))
    {
        return Err(RECOVERY.into());
    }
    let name = filename(&pending.title, Format::Epub);
    if is_committed(&pending.generation) {
        let current = metadata(dir, META)?;
        if current.generation != pending.generation
            || current.digest != pending.digest
            || current.title != pending.title
        {
            return Err(RECOVERY.into());
        }
        matches_file(dir, &name, &pending.digest)?;
        // A failed unlink only postpones cleanup; progress already points at the new file.
        let _ = clear(dir);
        return Ok(());
    }
    if let Some(previous) = pending.previous {
        return restore_previous(dir, Some(&previous));
    }
    // The initial import never reached the shelf. Remove only our own exact files.
    let has_meta = exists(dir, META)?;
    if has_meta && metadata(dir, META)?.generation != pending.generation {
        return Err(RECOVERY.into());
    }
    if exists(dir, &name)? {
        matches_file(dir, &name, &pending.digest)?;
        fs::remove_file(dir.join(name)).map_err(|_| RECOVERY)?;
    }
    if has_meta {
        fs::remove_file(dir.join(META)).map_err(|_| RECOVERY)?;
    }
    clear(dir)
}

pub(crate) fn recover(root: &Path, store: &mut StateStore) {
    if store.is_read_only() {
        return;
    }
    let Ok(dirs) = try_directories(root) else {
        store.suspend_writes(RECOVERY);
        return;
    };
    for (key, dir) in dirs {
        // A parser fallback is not evidence that publication did not commit.
        // Keep the journal and both editions for manual recovery in this case.
        if store.loaded_corrupt_state() && !matches!(exists(&dir, JOURNAL), Ok(false)) {
            store.suspend_writes(RECOVERY);
            return;
        }
        // Legacy Windows versions could leave an older lower-case receipt and
        // the current one under a mixed-case spelling for the same directory.
        if reconcile(&dir, |generation| {
            store
                .state()
                .serial_commits
                .iter()
                .any(|(id, saved)| id.eq_ignore_ascii_case(&key) && saved == generation)
        })
        .is_err()
        {
            store.suspend_writes(RECOVERY);
            return;
        }
    }
}

impl Prepared {
    pub(in crate::commands::sources) fn publish(
        self,
        cancel: &CancellationToken,
        stamp: RequestStamp,
        state: &AppState,
    ) -> R<OpenTargetResponse> {
        self.publish_with_hooks(cancel, stamp, state, || {}, clear)
    }

    pub(super) fn publish_with_hooks(
        self,
        cancel: &CancellationToken,
        stamp: RequestStamp,
        state: &AppState,
        before_commit: impl FnOnce(),
        cleanup: impl FnOnce(&Path) -> R<()>,
    ) -> R<OpenTargetResponse> {
        let Self {
            dir,
            mut meta,
            bytes,
            old,
        } = self;
        state.ensure_library_writable()?;
        if cancel.is_cancelled() {
            return Err("已取消".into());
        }
        if state.is_request_stale(stamp) {
            return Err(crate::commands::STALE_REQUEST_ERR.into());
        }
        let key = dir
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("serial-"))
            .map(str::to_ascii_lowercase)
            .filter(|k| valid_id(k))
            .ok_or(IO)?;
        if exists(&dir, JOURNAL)? {
            return Err(RECOVERY.into());
        }
        let mut tmp = tempfile::Builder::new()
            .prefix(".reed-stage-")
            .rand_bytes(24)
            .suffix(".epub")
            .tempfile_in(&dir)
            .map_err(|_| IO)?;
        meta.generation = hash(tmp.path().file_name().ok_or(IO)?.as_encoded_bytes());
        tmp.write_all(&bytes)
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|_| IO)?;
        drop(bytes);
        if cancel.is_cancelled() {
            return Err("已取消".into());
        }
        validate(tmp.path(), Format::Epub, cancel)?;
        let name = filename(&meta.title, Format::Epub);
        let dst = dir.join(&name);
        let mut migration = None;
        let manifest = serde_json::to_vec(&meta).map_err(|_| IO)?;
        if manifest.len() > MAX_META as usize {
            return Err(IO.into());
        }
        if let Some(old) = &old {
            if !safe(&dir, &name) || hex(&digest(&dst, MAX_BOOK_BYTES, cancel)?) != old.digest {
                return Err(IO.into());
            }
            let plan = Migration::new(&dst, &old.chapters, &meta.chapters)?;
            {
                let session = state.session.lock().map_err(|_| IO)?;
                plan.check(&session, &state.annotations)?;
            }
            migration = Some(plan);
            write(&dir, OLD, &read(&dir, &name, MAX_BOOK_BYTES as u64)?)?;
            write(&dir, BACKUP, &read(&dir, META, MAX_META)?)?;
        } else if exists(&dir, &name)? || exists(&dir, META)? {
            return Err(IO.into());
        }
        let journal = Pending {
            generation: meta.generation.clone(),
            title: meta.title.clone(),
            digest: meta.digest.clone(),
            previous: old.as_ref().map(|m| m.digest.clone()),
        };
        write(
            &dir,
            JOURNAL,
            &serde_json::to_vec(&journal).map_err(|_| IO)?,
        )?;
        let result = (|| {
            sync_dir(&dir)?;
            if cancel.is_cancelled() {
                return Err("已取消".into());
            }
            tmp.persist(&dst).map_err(|_| IO.to_string())?;
            write(&dir, META, &manifest)?;
            sync_dir(&dir)?;
            if cancel.is_cancelled() {
                return Err("已取消".into());
            }
            before_commit();
            let token = state.authorize_targets(vec![dst.clone()]);
            crate::commands::open_authorized_with_import(
                token,
                stamp,
                Some(OpenTargetMode::Import),
                state,
                |session| {
                    if cancel.is_cancelled() {
                        return Err("已取消".into());
                    }
                    if let Some(plan) = &migration {
                        plan.check(session, &state.annotations)?;
                    }
                    Ok(())
                },
                |saved| {
                    let updated_path = migration.as_ref().map(|plan| plan.apply(saved));
                    saved
                        .serial_commits
                        .retain(|id, _| !id.eq_ignore_ascii_case(&key));
                    saved.serial_commits.insert(key, meta.generation);
                    updated_path
                },
            )
        })();
        if result.is_ok() {
            let _ = cleanup(&dir);
        } else if reconcile(&dir, |_| false).is_err() {
            let mut session = state.session.lock().map_err(|_| IO)?;
            session.store.suspend_writes(RECOVERY);
            state.annotations.suspend_writes(RECOVERY);
            return Err(RECOVERY.into());
        }
        result
    }
}
