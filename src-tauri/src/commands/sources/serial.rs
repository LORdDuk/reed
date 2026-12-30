//! Each subscription owns a private directory. Only content IDs, never URLs or headers, are persisted.
pub(in crate::commands) mod cache;
mod transaction;
pub(crate) use transaction::recover;

use super::{
    super::{AppState, OpenTargetMode, OpenTargetResponse, RequestStamp},
    download::{child, digest, filename, validate},
    *,
};
use reed_sources::{
    crawler,
    epub_builder::{EpubBuilder, MAX_BOOK_BYTES},
    opds::Format,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path};
const META: &str = ".reed-source-meta.json";
const JOURNAL: &str = ".pending";
const OLD: &str = ".previous";
const BACKUP: &str = ".previous.json";
const IO: &str = "连载文件不可用或保存失败，未覆盖已有版本";
const REVIEW: &str = "章节删除、正文更改或匹配不唯一，原书与标注已保留，请核对后另存一份";
type R<T> = Result<T, String>;
fn hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().take(16).map(|b| format!("{b:02x}")).collect()
}
fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}
#[derive(Serialize, Deserialize, Clone)]
struct Chapter {
    id: String,
    title: String,
    summary: String,
}
#[derive(Serialize, Deserialize)]
struct Meta {
    #[serde(default)]
    generation: String,
    title: String,
    source: String,
    digest: String,
    #[serde(default)]
    origin: String,
    chapters: Vec<Chapter>,
}
#[derive(Serialize)]
pub(crate) struct Listed {
    key: String,
    title: String,
    count: usize,
    source: String,
}
fn safe(dir: &Path, file: &str) -> bool {
    reader_core::reject_symlink_components_under(dir, Path::new(file)).is_ok()
}
fn read(dir: &Path, file: &str, limit: u64) -> R<Vec<u8>> {
    let path = dir.join(file);
    if !safe(dir, file) || !path.is_file() || fs::metadata(&path).map_err(|_| IO)?.len() > limit {
        return Err(IO.into());
    }
    use std::io::Read;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|_| IO)?;
    if bytes.len() as u64 > limit {
        return Err(IO.into());
    }
    Ok(bytes)
}
fn metadata(dir: &Path, name: &str) -> R<Meta> {
    let m: Meta = serde_json::from_slice(&read(dir, name, 6 * 1024 * 1024)?).map_err(|_| IO)?;
    if m.chapters.len() > 3000
        || m.chapters.iter().any(|c| !valid_id(&c.id))
        || !valid_id(&m.digest)
    {
        return Err(IO.into());
    }
    Ok(m)
}
fn write(dir: &Path, name: &str, data: &[u8]) -> R<()> {
    let mut temp = tempfile::Builder::new()
        .prefix(".reed-write-")
        .rand_bytes(24)
        .tempfile_in(dir)
        .map_err(|_| IO)?;
    temp.write_all(data)
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|_| IO)?;
    temp.persist(dir.join(name)).map_err(|_| IO)?;
    Ok(())
}
fn try_directories(root: &Path) -> R<Vec<(String, PathBuf)>> {
    let parent = root.join("sources-library");
    match fs::symlink_metadata(&parent) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Ok(m) if m.is_dir() && safe(root, "sources-library") => {}
        _ => return Err(IO.into()),
    }
    let mut dirs = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in fs::read_dir(&parent).map_err(|_| IO)? {
        let entry = entry.map_err(|_| IO)?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some(id) = name.strip_prefix("serial-") else {
            continue;
        };
        // Preserve the actual directory name for older libraries, even on case-sensitive disks.
        let key = id.to_ascii_lowercase();
        if !valid_id(&key) {
            continue;
        }
        if !entry.file_type().map_err(|_| IO)?.is_dir()
            || !safe(&parent, &name)
            || !seen.insert(key.clone())
        {
            return Err(IO.into());
        }
        dirs.push((key, entry.path()));
    }
    Ok(dirs)
}

pub(super) fn list(root: &Path) -> R<Vec<Listed>> {
    Ok(try_directories(root)?
        .into_iter()
        .filter_map(|(key, dir)| {
            let meta = metadata(&dir, META).ok()?;
            safe(&dir, &filename(&meta.title, Format::Epub)).then_some(Listed {
                key,
                title: meta.title,
                source: meta.source,
                count: meta.chapters.len(),
            })
        })
        .collect())
}

fn mapping(old: &[Chapter], next: &[Chapter]) -> Vec<Option<usize>> {
    let mut counts = vec![0; next.len()];
    let mut indices: Vec<_> =
        old.iter()
            .map(|a| {
                let mut candidates = next.iter().enumerate().filter(|(_, b)| {
                    b.summary == a.summary && (b.id == a.id || b.title == a.title)
                });
                let (idx, _) = candidates.next()?;
                if candidates.next().is_some() {
                    return None;
                }
                counts[idx] += 1;
                Some(idx)
            })
            .collect();
    // Two old chapters cannot both claim the same new chapter.
    for idx in &mut indices {
        if idx.is_some_and(|i| counts[i] != 1) {
            *idx = None;
        }
    }
    indices
}

fn section_id(chapter: &Chapter) -> String {
    hash(format!("EPUB/ch{}.xhtml", chapter.id).as_bytes())
}

struct Migration {
    path: PathBuf,
    indices: Vec<Option<usize>>,
    section_ids: Vec<String>,
    stable: HashMap<String, usize>,
}

impl Migration {
    fn new(path: &Path, old: &[Chapter], next: &[Chapter]) -> R<Self> {
        let indices = mapping(old, next);
        if indices.iter().all(Option::is_none) {
            return Err(REVIEW.into());
        }
        // Hash each chapter once outside the session lock. The same index
        // serves both checks, including the notes added during publication.
        let section_ids: Vec<_> = next.iter().map(section_id).collect();
        let mut stable = HashMap::new();
        for (chapter, index) in old.iter().zip(&indices) {
            if let Some(n) = *index {
                if chapter.id == next[n].id {
                    stable.insert(section_ids[n].clone(), n);
                }
            }
        }
        Ok(Self {
            path: reader_core::canonical_display_path(path),
            indices,
            section_ids,
            stable,
        })
    }

    fn position_target(&self, p: &reader_core::ReadingPosition) -> Option<usize> {
        if let Some(id) = p.locator.as_ref().and_then(|loc| loc.section_id.as_ref()) {
            return self.stable.get(id).copied();
        }
        p.section_index.and_then(|i| self.moved(i))
    }

    fn moved(&self, i: usize) -> Option<usize> {
        self.indices.get(i).copied().flatten()
    }

    fn check(
        &self,
        session: &crate::state::SessionState,
        notes: &reader_core::FileAnnotationStore,
    ) -> R<()> {
        let key = reader_core::normalize_display_path(&self.path);
        let saved = session.store.state();
        let missing = |i: usize| self.moved(i).is_none();
        if saved.get_position(&key).is_some_and(|p| {
            let anchored = p.section_index.is_some()
                || p.locator
                    .as_ref()
                    .is_some_and(|loc| loc.section_id.is_some());
            anchored && self.position_target(&p).is_none()
        }) || saved
            .get_bookmarks(&key)
            .iter()
            .any(|b| b.section_index.is_some_and(missing))
        {
            return Err(REVIEW.into());
        }
        let portable =
            super::super::annotations::portable_root_in_session(&self.path, session, true);
        for note in notes
            .list_with_root(&self.path, portable.as_deref())
            .map_err(|_| IO)?
        {
            let anchor = note.anchor;
            if let Some(id) = anchor.section_id {
                if !self.stable.contains_key(&id) {
                    return Err(REVIEW.into());
                }
            } else if anchor
                .section_index
                .is_some_and(|i| self.moved(i) != Some(i))
            {
                return Err(REVIEW.into());
            }
        }
        Ok(())
    }

    fn apply(&self, saved: &mut reader_core::PersistedState) -> String {
        let key = reader_core::normalize_display_path(&self.path);
        if let Some(mut p) = saved.get_position(&key) {
            if let Some(n) = self.position_target(&p) {
                p.section_index = Some(n);
                p.section_total = Some(self.section_ids.len());
                if let Some(locator) = &mut p.locator {
                    locator.section_id = Some(self.section_ids[n].clone());
                    locator.book_ratio =
                        (n as f64 + p.scroll_ratio) / self.section_ids.len() as f64;
                }
                saved.save_position(&key, p);
            }
        }
        if let Some(bookmarks) = saved
            .bookmarks
            .get_mut(&reader_core::path_compare_key(&key))
        {
            for b in bookmarks {
                if let Some(index) = b.section_index.and_then(|i| self.moved(i)) {
                    b.section_index = Some(index);
                }
            }
        }
        key
    }
}

pub(super) struct Prepared {
    dir: PathBuf,
    meta: Meta,
    bytes: Vec<u8>,
    old: Option<Meta>,
}
// Run the entire single-writer pipeline on a blocking worker. All filesystem,
// compression and digest work stays off the async executor. The owned writer
// permit remains on the worker if its command future is dropped.
pub(super) fn build(
    root: &Path,
    items: &[Offer],
    session: &SourceSession,
    request: &ImportRequest,
    token: &CancellationToken,
    progress: &tauri::ipc::Channel<Progress>,
) -> R<Prepared> {
    if token.is_cancelled() {
        return Err("已取消".into());
    }
    let book = items.first().and_then(|o| o.book.as_ref()).ok_or(IO)?;
    let source = session.source();
    let mut identity = format!("{}:{}", source.id, book.url);
    if request.partial {
        for o in items {
            identity.push_str(&hash(o.link.chapter_key().as_bytes()))
        }
    }
    let origin = hash(identity.as_bytes());
    let dirs = try_directories(root)?;
    let key = if let Some(key) = request.replace.as_ref() {
        if request.partial || !valid_id(key) {
            return Err(IO.into());
        }
        key.clone()
    } else {
        let existing = dirs.iter().find_map(|(id, path)| {
            metadata(path, META)
                .ok()
                .filter(|m| m.origin == origin)
                .map(|_| id.clone())
        });
        existing.unwrap_or_else(|| origin.clone())
    };
    let dir = match dirs.into_iter().find(|(id, _)| id == &key) {
        Some((_, path)) => path,
        None if request.replace.is_some() => return Err(IO.into()),
        None => child(&child(root, "sources-library")?, &format!("serial-{key}"))?,
    };
    if dir.join(JOURNAL).try_exists().map_err(|_| IO)? {
        return Err("连载正在等待恢复，请检查目录权限并重新启动应用。".into());
    }
    let old = if dir.join(META).try_exists().map_err(|_| IO)? {
        Some(metadata(&dir, META)?)
    } else {
        None
    };
    if request.replace.is_none()
        && old
            .as_ref()
            .is_some_and(|m| !m.origin.is_empty() && m.origin != origin)
    {
        return Err("本书已换源，若需切回请明确选择换源目标".into());
    }
    if request.replace.is_some() && old.is_none() {
        return Err(IO.into());
    }
    let title = old
        .as_ref()
        .map_or_else(|| book.title.clone(), |o| o.title.clone());
    let mut builder =
        EpubBuilder::new(&format!("urn:reed:{key}"), &title, None).map_err(describe)?;
    let mut chapters = Vec::new();
    let cache = child(&dir, ".chapters")?;
    let mut budget = cache::Budget::for_book(root, &dir, old.as_ref())?;
    let rule_id = hash(&serde_json::to_vec(&source.rule).map_err(|_| IO)?);
    let mut used = std::collections::HashSet::new();
    let mut total = 0;
    for (i, offer) in items.iter().enumerate() {
        if token.is_cancelled() {
            return Err("已取消，完成的章节可续抓".into());
        }
        let key = hash(offer.link.chapter_key().as_bytes());
        let cache_name = hash(
            format!(
                "{rule_id}:{}:{}:{}:{key}",
                source.id, source.base_url, offer.title
            )
            .as_bytes(),
        );
        let cached = if request.refresh {
            None
        } else {
            read(&cache, &cache_name, reed_sources::MAX_PAGE_BYTES as u64)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
        };
        let body = match cached {
            Some(body) => body,
            None => tokio::runtime::Handle::current()
                .block_on(crawler::chapter(session, &offer.link, token))
                .map_err(|e| format!("第 {} 章失败，重试可续抓。{}", i + 1, describe(e)))?,
        };
        total += body.len();
        if total > MAX_BOOK_BYTES {
            return Err("全书超过 64 MiB，请减少选章".into());
        }
        let summary = hash(body.as_bytes());
        let mut id = key.clone();
        if let Some(old) = &old {
            let mut matched = old
                .chapters
                .iter()
                .filter(|c| c.title == offer.title && c.summary == summary);
            if let Some(m) = matched.next() {
                if matched.next().is_none() {
                    id = m.id.clone()
                }
            }
        }
        if !used.insert(id.clone()) {
            return Err(REVIEW.into());
        }
        builder
            .add_stable_chapter(&id, &offer.title, &body, token)
            .map_err(describe)?;
        if request.refresh || !cache.join(&cache_name).exists() {
            budget.save_chapter(&cache, &cache_name, body.as_bytes())?
        }
        chapters.push(Chapter {
            id,
            title: offer.title.clone(),
            summary,
        });
        let _ = progress.send(Progress {
            received: i + 1,
            total: Some(items.len() as u64),
        });
    }
    let bytes = builder.finish(None, token).map_err(describe)?;
    Ok(Prepared {
        dir,
        meta: Meta {
            generation: String::new(),
            source: source.id.clone(),
            origin,
            title,
            digest: hash(&bytes),
            chapters,
        },
        bytes,
        old,
    })
}

#[cfg(test)]
mod tests;
