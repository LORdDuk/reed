//! Verify a bounded number of local handles ahead of the text reader. Workers do
//! no parsing, cache mutation or hit counting. The caller always consumes results
//! in shelf order, so byte limits, deduplication and hit limits remain deterministic.
use super::*;
use std::sync::mpsc;
use std::thread::{Builder, Scope};

pub(super) struct Candidate<'a> {
    pub scope: &'a WorkspaceScope,
    pub snapshot: &'a WorkspaceSnapshot,
    pub node: &'a WorkspaceNode,
    pub root: Arc<PathBuf>,
    pub within: Option<&'a Path>,
    pub filter: Option<DocumentFormat>,
}

pub(super) enum Probe {
    Skip,
    Unreadable,
    Ready {
        canonical: PathBuf,
        format: DocumentFormat,
        handle: Option<File>,
    },
}

impl Candidate<'_> {
    fn inspect(&self) -> Probe {
        let path = Path::new(&self.node.path);
        let folder = self.snapshot.kind == WorkspaceKind::Folder;
        if folder
            && strip_prefix_components(path, &self.root)
                .is_some_and(|rel| reject_symlink_components_under(&self.root, &rel).is_err())
        {
            return Probe::Unreadable;
        }
        if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Probe::Unreadable;
        }
        let Ok(canonical) = canonicalize_local_path(path) else {
            return Probe::Unreadable;
        };
        if !canonical.is_file() || !self.scope.allows_document(&canonical) {
            return Probe::Unreadable;
        }
        if folder
            && (path_has_ignored_dir_relative_to(&canonical, self.scope.asset_root())
                || self
                    .within
                    .is_some_and(|filter| !path_is_within(&canonical, filter)))
        {
            return Probe::Skip;
        }
        let Some(format) = DocumentFormat::from_path(&canonical) else {
            return Probe::Skip;
        };
        if self.filter.is_some_and(|filter| format != filter) {
            return Probe::Skip;
        }
        let handle = if format == DocumentFormat::Cbz {
            None
        } else {
            open_verified_canonical_file(&canonical).ok()
        };
        Probe::Ready {
            canonical,
            format,
            handle,
        }
    }
}

type Checked<'a> = Result<(Candidate<'a>, Probe), CoreError>;

fn stopped() -> CoreError {
    CoreError::Render("文件检索工作线程意外停止".into())
}

/// Each worker owns at most one outstanding candidate. Dropping the iterator
/// closes the senders, including on cancellation or early hit-limit return.
pub(super) fn ordered<'s, 'a: 's>(
    pool: &'s Scope<'s, '_>,
    mut jobs: std::vec::IntoIter<Candidate<'a>>,
) -> Result<impl Iterator<Item = Checked<'a>> + 's, CoreError> {
    let mut slots = VecDeque::new();
    if jobs.len() >= 32 {
        let maximum = if cfg!(target_os = "android") { 2 } else { 4 };
        let count = std::thread::available_parallelism()
            .map_or(2, |n| n.get())
            .min(maximum);
        for _ in 0..count {
            let (job_tx, job_rx) = mpsc::sync_channel::<Candidate<'a>>(1);
            let (answer_tx, answer_rx) = mpsc::sync_channel(1);
            if Builder::new()
                .name("reed-search-file".into())
                .spawn_scoped(pool, move || {
                    while let Ok(candidate) = job_rx.recv() {
                        let probe = candidate.inspect();
                        if answer_tx.send((candidate, probe)).is_err() {
                            break;
                        }
                    }
                })
                .is_err()
            {
                break;
            }
            if let Some(job) = jobs.next() {
                job_tx.send(job).map_err(|_| stopped())?;
                slots.push_back((job_tx, answer_rx));
            }
        }
    }
    Ok(std::iter::from_fn(move || {
        let Some((tx, rx)) = slots.pop_front() else {
            let job = jobs.next()?;
            let probe = job.inspect();
            return Some(Ok((job, probe)));
        };
        let Ok(answer) = rx.recv() else {
            return Some(Err(stopped()));
        };
        if let Some(next) = jobs.next() {
            if tx.send(next).is_err() {
                return Some(Err(stopped()));
            }
            slots.push_back((tx, rx));
        }
        Some(Ok(answer))
    }))
}
