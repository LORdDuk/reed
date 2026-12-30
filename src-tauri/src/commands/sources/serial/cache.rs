//! The queue lock in SourceState serializes eviction, cache writes and publication.
//! Never follow links, remove directories, or guess that an arbitrary file is ours.
use super::*;
use std::{sync::OnceLock, time::SystemTime};

const LIMIT: u64 = 256 * 1024 * 1024;
const FULL: &str = "连载缓存已达上限，请在设置的本地容量中清理缓存，或先完成待恢复的更新";
const UNAVAILABLE: &str = "无法完整读取或清理连载缓存，请检查应用目录权限";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::commands) struct Usage {
    used: u64,
    limit: u64,
    reclaimable: u64,
    busy: bool,
}

impl Usage {
    pub(in crate::commands::sources) fn mark_busy(&mut self) {
        self.busy = true;
        self.reclaimable = 0;
    }
}

fn if_present<T>(result: std::io::Result<T>) -> R<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(UNAVAILABLE.into()),
    }
}

struct Entry {
    book: PathBuf,
    path: PathBuf,
    bytes: u64,
    modified: SystemTime,
    verify_current: Option<Arc<OnceLock<bool>>>,
}

#[derive(Default)]
pub(super) struct Budget {
    used: u64,
    evictable: Vec<Entry>,
}

fn stage_name(s: &str) -> bool {
    let token = s
        .strip_prefix(".reed-stage-")
        .and_then(|n| n.strip_suffix(".epub"))
        .or_else(|| s.strip_prefix(".reed-write-"));
    token.is_some_and(|id| id.len() == 24 && id.bytes().all(|c| c.is_ascii_alphanumeric()))
}

fn existing_size(path: &Path) -> R<u64> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(meta.len()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        _ => Err(UNAVAILABLE.into()),
    }
}

fn pending(book: &Path) -> bool {
    !matches!(fs::symlink_metadata(book.join(JOURNAL)), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

impl Budget {
    fn scan(root: &Path, active: Option<&Path>) -> R<Self> {
        let mut result = Self::default();
        for (_, book) in try_directories(root)? {
            let protected = pending(&book) || active == Some(book.as_path());
            let current = Arc::new(OnceLock::new());
            for folder in [&book, &book.join(".chapters")] {
                let in_cache = folder != &book;
                if in_cache && !safe(&book, ".chapters") {
                    continue;
                }
                let Some(entries) = if_present(fs::read_dir(folder))? else {
                    continue;
                };
                for entry in entries {
                    let Some(e) = if_present(entry)? else {
                        continue;
                    };
                    let Ok(name) = e.file_name().into_string() else {
                        continue;
                    };
                    let previous = !in_cache && matches!(name.as_str(), OLD | BACKUP);
                    if !(previous || stage_name(&name) || in_cache && valid_id(&name))
                        || !safe(folder, &name)
                    {
                        continue;
                    }
                    // Atomic publication can rename an entry between readdir
                    // and lstat. Missing files contribute no bytes to this scan.
                    let Some(file) = if_present(fs::symlink_metadata(e.path()))? else {
                        continue;
                    };
                    if !file.is_file() {
                        continue;
                    }
                    result.used = result.used.saturating_add(file.len());
                    if protected {
                        continue;
                    }
                    result.evictable.push(Entry {
                        book: book.clone(),
                        path: e.path(),
                        bytes: file.len(),
                        verify_current: previous.then(|| current.clone()),
                        modified: file.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    });
                }
            }
        }
        Ok(result)
    }

    // Reserve the extra space needed for both before-images before caching chapters.
    pub(super) fn for_book(root: &Path, book: &Path, old: Option<&Meta>) -> R<Self> {
        let mut budget = Self::scan(root, Some(book))?;
        budget
            .evictable
            .sort_unstable_by_key(|e| std::cmp::Reverse(e.modified));
        let mut extra = 0;
        if let Some(meta) = old {
            for (source, dest) in [
                (filename(&meta.title, Format::Epub), OLD),
                (META.into(), BACKUP),
            ] {
                let bytes = existing_size(&book.join(source))?;
                extra += bytes.saturating_sub(existing_size(&book.join(dest))?);
            }
        }
        budget.reserve(extra, LIMIT)?;
        Ok(budget)
    }

    fn reserve(&mut self, bytes: u64, limit: u64) -> R<()> {
        if bytes > limit {
            return Err(FULL.into());
        }
        while self.used > limit - bytes {
            let entry = self.evictable.pop().ok_or(FULL)?;
            if !entry.reusable() {
                continue;
            }
            entry.remove()?;
            self.used = self.used.saturating_sub(entry.bytes);
        }
        self.used += bytes;
        Ok(())
    }

    pub(super) fn save_chapter(&mut self, cache: &Path, name: &str, bytes: &[u8]) -> R<()> {
        let prev = existing_size(&cache.join(name))?;
        self.used = self.used.saturating_sub(prev);
        self.reserve(bytes.len() as u64, LIMIT)?;
        write(cache, name, bytes)
    }
}

fn has_current_edition(book: &Path) -> bool {
    metadata(book, META).is_ok_and(|m| {
        let name = filename(&m.title, Format::Epub);
        safe(book, &name)
            && book.join(&name).is_file()
            && digest(&book.join(name), MAX_BOOK_BYTES, &CancellationToken::new())
                .is_ok_and(|bytes| hex(&bytes) == m.digest)
    })
}

impl Entry {
    // Avoid hashing every published book on every download. Only before-images
    // need this check, once per book when actually considered for reclamation.
    fn reusable(&self) -> bool {
        self.verify_current
            .as_ref()
            .is_none_or(|known| *known.get_or_init(|| has_current_edition(&self.book)))
    }

    fn remove(&self) -> R<bool> {
        if if_present(fs::symlink_metadata(&self.path))?.is_none() {
            return Ok(false);
        }
        let library = self.book.parent().ok_or(UNAVAILABLE)?;
        let root = library.parent().ok_or(UNAVAILABLE)?;
        let rel = self.path.strip_prefix(root).map_err(|_| UNAVAILABLE)?;
        reader_core::reject_symlink_components_under(root, rel).map_err(|_| UNAVAILABLE)?;
        if pending(&self.book) || !self.path.is_file() || existing_size(&self.path)? != self.bytes {
            return Err(UNAVAILABLE.into());
        }
        Ok(if_present(fs::remove_file(&self.path))?.is_some())
    }
}

pub(in crate::commands) fn usage(root: &Path, busy: bool) -> R<Usage> {
    let budget = Budget::scan(root, None)?;
    Ok(Usage {
        used: budget.used,
        limit: LIMIT,
        busy,
        reclaimable: if busy {
            0
        } else {
            budget
                .evictable
                .iter()
                .filter(|e| e.reusable())
                .map(|e| e.bytes)
                .sum()
        },
    })
}

pub(in crate::commands) fn clear(root: &Path) -> R<u64> {
    let budget = Budget::scan(root, None)?;
    let mut freed = 0;
    for entry in budget.evictable.into_iter().filter(Entry::reusable) {
        if entry.remove()? {
            freed += entry.bytes;
        }
    }
    Ok(freed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(root: &Path, title: &str, size: usize) -> PathBuf {
        let library = child(root, "sources-library").unwrap();
        let dir = child(&library, &format!("serial-{}", hash(title.as_bytes()))).unwrap();
        let chapters = child(&dir, ".chapters").unwrap();
        write(&chapters, &hash(b"chapter"), &vec![b'x'; size]).unwrap();
        write(&dir, &filename(title, Format::Epub), b"published").unwrap();
        write(
            &dir,
            META,
            &serde_json::to_vec(&Meta {
                title: title.into(),
                generation: String::new(),
                origin: String::new(),
                source: String::new(),
                digest: hash(b"published"),
                chapters: vec![],
            })
            .unwrap(),
        )
        .unwrap();
        dir
    }

    #[test]
    fn global_budget_evicts_only_reusable_files_and_preserves_pending_and_current() {
        let temp = tempfile::tempdir().unwrap();
        let root = reader_core::canonical_display_path(temp.path());
        let idle = series(&root, "idle", 12);
        let live = series(&root, "live", 8);
        let recovering = series(&root, "recovering", 14);
        write(&recovering, JOURNAL, b"pending").unwrap();
        write(&recovering, OLD, b"original").unwrap();
        write(&idle, "other.txt", b"private").unwrap();
        write(&idle.join(".chapters"), "other", b"private").unwrap();
        let mut index = Budget::for_book(&root, &live, None).unwrap();
        assert_eq!(index.used, 42);
        index.reserve(10, 40).unwrap();
        assert!(index.reserve(1, 40).is_err());
        assert!(live.join(".chapters").join(hash(b"chapter")).exists());
        assert!(!idle.join(".chapters").join(hash(b"chapter")).exists());
        write(&idle, OLD, b"old").unwrap();
        write(&idle, BACKUP, b"abc").unwrap();
        assert_eq!(usage(&root, false).unwrap().reclaimable, 14);
        assert_eq!(usage(&root, true).unwrap().reclaimable, 0);
        assert_eq!(clear(&root).unwrap(), 14);
        assert_eq!(clear(&root).unwrap(), 0);
        assert_eq!(usage(&root, false).unwrap().used, 22);
        assert!(recovering.join(OLD).exists() && recovering.join(JOURNAL).exists());
        assert!(recovering.join(".chapters").join(hash(b"chapter")).exists());
        assert!(idle.join("idle.epub").exists() && idle.join(META).exists());
        assert!(idle.join("other.txt").exists() && idle.join(".chapters/other").exists());
    }

    #[test]
    fn cache_does_not_evict_the_last_good_edition_if_the_current_book_is_corrupt() {
        let tmp = tempfile::tempdir().unwrap();
        let root = reader_core::canonical_display_path(tmp.path());
        let book = series(&root, "damaged", 5);
        write(&book, OLD, b"old-good").unwrap();
        write(&book, BACKUP, b"before").unwrap();
        write(&book, "damaged.epub", b"truncated").unwrap();
        let mut budget = Budget::scan(&root, None).unwrap();
        assert_eq!(usage(&root, false).unwrap().reclaimable, 5);
        assert!(budget.reserve(1, 14).is_err());
        assert_eq!(clear(&root).unwrap(), 0);
        assert_eq!(fs::read(book.join(OLD)).unwrap(), b"old-good");
        assert!(book.join(BACKUP).is_file());
        write(&book, "damaged.epub", b"published").unwrap();
        assert_eq!(clear(&root).unwrap(), 14);
    }

    #[test]
    fn vanished_staging_files_are_skipped_but_io_failures_are_reported() {
        let temp = tempfile::tempdir().unwrap();
        let root = reader_core::canonical_display_path(temp.path());
        let book = series(&root, "transient", 1);
        let stage = book.join(format!(".reed-write-{}", "a".repeat(24)));
        fs::write(&stage, b"pending").unwrap();
        let snapshot = Budget::scan(&root, None).unwrap();
        let entry = snapshot.evictable.iter().find(|e| e.path == stage).unwrap();
        fs::remove_file(&stage).unwrap();
        assert!(if_present(fs::symlink_metadata(&stage)).unwrap().is_none());
        assert!(!entry.remove().unwrap());
        assert!(if_present::<()>(Err(std::io::ErrorKind::PermissionDenied.into())).is_err());
        assert_eq!(usage(&root, false).unwrap().used, 1);
    }

    #[test]
    fn cleanup_is_exclusive_and_skips_orphaned_recovery_images() {
        let temp = tempfile::tempdir().unwrap();
        let root = reader_core::canonical_display_path(temp.path());
        let dir = series(&root, "book", 7);
        write(&dir, OLD, b"only remaining copy").unwrap();
        fs::remove_file(dir.join("book.epub")).unwrap();
        let state = SourceState::new(root);
        let guard = state.building.try_lock().unwrap();
        assert!(state.cache_usage().unwrap().busy);
        assert!(state.clear_cache().is_err());
        drop(guard);
        assert_eq!(state.clear_cache().unwrap(), 7);
        assert!(dir.join(OLD).exists());
    }
}
