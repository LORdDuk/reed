//! Portable records only. No workspace grants, application policy or book bytes.
use crate::annotations::{
    Annotation, PortableBackupBundle, PortableDocumentBackup, MAX_BACKUP_BYTES,
    MAX_BACKUP_DOCUMENTS,
};
use crate::state::*;
use crate::workspace::{normalize_display_path, path_compare_key};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

pub const VERSION: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Section {
    Preferences,
    Annotations,
    Bookmarks,
    BookTags,
    BookMetadata,
    Favorites,
    Positions,
    ReadingStats,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChapterIdentity {
    pub chapter_id: String,
    pub index: usize,
    pub content_sha256: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BookIdentity {
    pub book_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_book_id: Option<String>,
    #[serde(default)]
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chapters: Vec<ChapterIdentity>,
}

impl BookIdentity {
    // Deterministic bootstrap for pre-v2 local records. The ID travels with a
    // rename or an explicit restore. It never grants access or proves content.
    pub fn local(key: &str) -> Self {
        Self {
            book_id: PortableDocumentBackup::content_id(format!("reed:book:v2:{key}").as_bytes()),
            ..Self::default()
        }
    }

    // A different book may occupy a path that was previously renamed.
    pub(crate) fn unused_local(state: &PersistedState, key: &str) -> Self {
        let mut id = Self::local(key);
        let mut suffix = 0usize;
        while state
            .book_identities
            .iter()
            .any(|(other, known)| other != key && known.book_id == id.book_id)
        {
            suffix += 1;
            id = Self::local(&format!("{key}\0{suffix}"));
        }
        id
    }

    pub fn remember(&mut self, path: &str) {
        self.known_paths.retain(|p| p != path);
        self.known_paths.insert(0, path.to_owned());
        self.known_paths.truncate(4);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Preferences {
    pub theme: ThemeMode,
    pub reader: ReaderPreferences,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Totals {
    pub total_seconds: u64,
    pub daily_seconds: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Favorite {
    pub title: String,
    pub pinned_at: u64,
}

// Reserved for M6. A v2 snapshot cannot delete a local record.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordRevision {
    pub record_id: String,
    pub device_id: String,
    pub revision: u64,
    pub deleted: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Document {
    pub identity: BookIdentity,
    pub doc_path: String,
    pub file_name: String,
    #[serde(default)]
    pub relative_hint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<Annotation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookmarks: Vec<BookmarkEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub book_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub book_metadata: Option<BookCustomMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favorite: Option<Favorite>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<ReadingPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revisions: Vec<RecordRevision>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Bundle {
    pub version: u32,
    pub exported_at: u64,
    pub sections: BTreeSet<Section>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferences: Option<Preferences>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading_stats: Option<Totals>,
    pub documents: Vec<Document>,
}

fn path_key(path: &str) -> String {
    path_compare_key(&normalize_display_path(Path::new(path)))
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn valid_identifier(value: &str, max_bytes: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max_bytes && !value.chars().any(char::is_control)
}

fn valid_path_hint(value: &str) -> bool {
    value.len() <= 32768 && !value.chars().any(char::is_control)
}

fn valid_favorite_title(value: &str) -> bool {
    !value.trim().is_empty()
        && !value.chars().any(char::is_control)
        && value.chars().count() <= 1024
}

impl Bundle {
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BACKUP_BYTES {
            return Err("备份文件超过 20 MiB。".into());
        }
        #[derive(Deserialize)]
        struct Header {
            version: u32,
            #[serde(rename = "documents")]
            _documents: serde::de::IgnoredAny,
        }
        let header: Header = serde_json::from_slice(bytes).map_err(|_| "备份文件格式无效。")?;
        let bundle = match header.version {
            1 => {
                let mut v1: PortableBackupBundle =
                    serde_json::from_slice(bytes).map_err(|_| "v1 备份文件格式无效。")?;
                // Older packages accepted either spelling of hex digits.
                for doc in &mut v1.documents {
                    if let Some(sum) = &mut doc.content_sha256 {
                        sum.make_ascii_lowercase();
                    }
                }
                Self::from_records(
                    None,
                    [Section::Preferences, Section::Annotations].into(),
                    v1,
                )
            }
            VERSION => serde_json::from_slice(bytes).map_err(|_| "v2 备份文件格式无效。")?,
            _ => return Err("不支持的备份版本。".into()),
        };
        bundle.validate()?;
        Ok(bundle)
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        if self.version != VERSION {
            return Err("请使用原 v1 导出接口。".into());
        }
        self.validate()?;
        let data = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if data.len() > MAX_BACKUP_BYTES {
            return Err("备份超过 20 MiB，请分区导出。".into());
        }
        Ok(data)
    }

    // A legacy bundle is also the already-scoped annotation input for a v2 export.
    pub fn from_records(
        state: Option<&PersistedState>,
        sections: BTreeSet<Section>,
        notes: PortableBackupBundle,
    ) -> Self {
        use Section::*;
        let mut records: BTreeMap<String, Document> = BTreeMap::new();
        let mut stats = None;
        if sections.contains(&Annotations) {
            for item in notes.documents {
                if item.annotations.is_empty() {
                    continue;
                }
                let key = path_key(&item.doc_path);
                // Keep duplicate v1 rows separate so validation can reject them.
                let record_key = if records.contains_key(&key) {
                    format!("duplicate:{}:{key}", records.len())
                } else {
                    key.clone()
                };
                records.insert(
                    record_key,
                    Document {
                        identity: BookIdentity::local(&key),
                        doc_path: item.doc_path,
                        file_name: item.file_name,
                        relative_hint: item.relative_hint,
                        content_sha256: item.content_sha256,
                        annotations: item.annotations,
                        ..Document::default()
                    },
                );
            }
        }
        if let Some(s) = state {
            let mut row = |path: &str| {
                let key = path_key(path);
                records.entry(key.clone()).or_insert_with(|| Document {
                    identity: BookIdentity::local(&key),
                    doc_path: path.to_owned(),
                    file_name: path.rsplit(['/', '\\']).next().unwrap_or(path).into(),
                    ..Document::default()
                });
                key
            };
            let mut keys = BTreeSet::new();
            for (section, paths) in [
                (Bookmarks, s.bookmarks.keys().collect::<Vec<_>>()),
                (BookTags, s.book_tags.keys().collect()),
                (BookMetadata, s.book_metadata.keys().collect()),
                (Positions, s.positions.keys().collect()),
                (
                    ReadingStats,
                    s.reading_stats.document_seconds.keys().collect(),
                ),
                (
                    Favorites,
                    s.favorite_files.iter().map(|f| &f.path).collect(),
                ),
            ] {
                if sections.contains(&section) {
                    for path in paths {
                        keys.insert(row(path));
                    }
                }
            }
            for (key, d) in &mut records {
                d.identity = s
                    .book_identities
                    .get(key)
                    .cloned()
                    .unwrap_or_else(|| BookIdentity::unused_local(s, key));
                if !keys.contains(key) {
                    continue;
                }
                if sections.contains(&Bookmarks) {
                    d.bookmarks = s.bookmarks.get(key).cloned().unwrap_or_default();
                }
                if sections.contains(&BookTags) {
                    d.book_tags = s.book_tags.get(key).cloned().unwrap_or_default();
                }
                if sections.contains(&BookMetadata) {
                    d.book_metadata = s.book_metadata.get(key).cloned();
                }
                if sections.contains(&Positions) {
                    d.position = s.positions.get(key).cloned();
                }
                if sections.contains(&ReadingStats) {
                    d.reading_seconds = s.reading_stats.document_seconds.get(key).copied();
                }
                if sections.contains(&Favorites) {
                    d.favorite = s
                        .favorite_files
                        .iter()
                        .find(|f| path_key(&f.path) == *key)
                        .map(|f| Favorite {
                            title: f.title.clone(),
                            pinned_at: f.pinned_at,
                        });
                }
            }
            if sections.contains(&ReadingStats) {
                stats = Some(Totals {
                    total_seconds: s.reading_stats.total_seconds,
                    daily_seconds: s.reading_stats.daily_seconds.clone(),
                });
            }
        }
        Self {
            version: if state.is_some() { VERSION } else { 1 },
            exported_at: notes.exported_at,
            preferences: sections
                .contains(&Preferences)
                .then_some(self::Preferences {
                    theme: notes.theme,
                    reader: notes.preferences,
                }),
            reading_stats: stats,
            sections,
            documents: records.into_values().collect(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        use Section::*;
        if self.sections.is_empty()
            || self.documents.len() > MAX_BACKUP_DOCUMENTS
            || self.sections.contains(&Preferences) != self.preferences.is_some()
            || self.sections.contains(&ReadingStats) != self.reading_stats.is_some()
        {
            return Err("备份分区不完整或文档数量超过 2,000 篇。".into());
        }
        if self.reading_stats.as_ref().is_some_and(|t| {
            t.daily_seconds.len() > MAX_READING_STATS_DAYS
                || t.daily_seconds.keys().any(|k| !is_valid_date_key(k))
        }) {
            return Err("阅读统计日期无效。".into());
        }
        let mut ids = HashSet::new();
        for d in &self.documents {
            let id = &d.identity;
            if !valid_identifier(&id.book_id, 128)
                || id
                    .source_id
                    .as_deref()
                    .is_some_and(|v| !valid_identifier(v, 128))
                || id
                    .source_book_id
                    .as_deref()
                    .is_some_and(|v| !valid_identifier(v, 1024))
                || !ids.insert(&id.book_id)
                || id.known_paths.len() > 4
                || id.chapters.len() > 3000
                || id.known_paths.iter().any(|p| !valid_path_hint(p))
                || !valid_path_hint(&d.doc_path)
                || !valid_path_hint(&d.relative_hint)
                || !valid_identifier(&d.file_name, 32768)
                || d.favorite
                    .as_ref()
                    .is_some_and(|f| !valid_favorite_title(&f.title))
                || d.content_sha256
                    .as_deref()
                    .is_some_and(|s| !valid_digest(s))
                || !d.revisions.is_empty()
                || !d.parts().is_subset(&self.sections)
                || d.parts().is_empty()
            {
                return Err("备份中存在重复标识、无效记录或不支持的分区。".into());
            }
            let mut chapters = HashSet::new();
            if id.chapters.iter().any(|c| {
                !valid_identifier(&c.chapter_id, 128)
                    || !chapters.insert(&c.chapter_id)
                    || c.content_sha256
                        .as_deref()
                        .is_some_and(|s| !valid_digest(s))
            }) {
                return Err("章节标识无效或重复。".into());
            }
            let mut marks = HashSet::new();
            if d.bookmarks.len() > MAX_BOOKMARKS_PER_DOC
                || d.bookmarks.iter().any(|b| {
                    b.id.is_empty()
                        || !marks.insert(&b.id)
                        || sanitize_bookmark_entry(b.clone()) != *b
                })
                || sanitize_book_tags(&d.book_tags) != d.book_tags
                || d.book_metadata
                    .as_ref()
                    .is_some_and(|m| m.is_empty() || sanitize_book_custom_meta(m.clone()) != *m)
                || d.position
                    .as_ref()
                    .is_some_and(|p| sanitize_reading_position(p.clone()) != *p)
            {
                return Err("书签、标签、书目或阅读进度无效。".into());
            }
        }
        Ok(())
    }
}

impl Document {
    pub fn parts(&self) -> BTreeSet<Section> {
        use Section::*;
        [
            (Annotations, !self.annotations.is_empty()),
            (Bookmarks, !self.bookmarks.is_empty()),
            (BookTags, !self.book_tags.is_empty()),
            (BookMetadata, self.book_metadata.is_some()),
            (Favorites, self.favorite.is_some()),
            (Positions, self.position.is_some()),
            (ReadingStats, self.reading_seconds.is_some()),
        ]
        .into_iter()
        .filter_map(|(section, present)| present.then_some(section))
        .collect()
    }

    /// Only ever update a clone. Do not use the regular bounded setters here:
    /// their eviction rules are appropriate for live history, not a restore.
    pub fn merge_records(
        &self,
        candidate: &mut PersistedState,
        path: &str,
        selected: &BTreeSet<Section>,
        replace: bool,
    ) -> Result<(), String> {
        use Section::*;
        let key = path_key(path);
        if self.parts().is_disjoint(selected) {
            return Ok(());
        }
        if self.identity.book_id != BookIdentity::local(&key).book_id
            || !self.identity.known_paths.is_empty()
            || self.identity.source_id.is_some()
            || self.identity.source_book_id.is_some()
            || !self.identity.chapters.is_empty()
            || self.identity.revision != 0
        {
            let mut identity = self.identity.clone();
            if key != path_key(&self.doc_path) {
                identity.remember(&self.doc_path);
            }
            if !candidate
                .book_identities
                .iter()
                .any(|(other, id)| other != &key && id.book_id == identity.book_id)
            {
                candidate
                    .book_identities
                    .entry(key.clone())
                    .or_insert(identity);
            }
        }
        if selected.contains(&Bookmarks) && !self.bookmarks.is_empty() {
            let local = candidate.bookmarks.entry(key.clone()).or_default();
            for mark in &self.bookmarks {
                if let Some(old) = local.iter_mut().find(|b| b.id == mark.id) {
                    if replace {
                        *old = mark.clone();
                    }
                } else {
                    local.push(mark.clone());
                }
            }
            if local.len() > MAX_BOOKMARKS_PER_DOC {
                return Err(format!("「{}」合并后超过 100 个书签。", self.file_name));
            }
            *local = dedup_and_bound_bookmarks(std::mem::take(local));
        }
        if selected.contains(&BookTags) && !self.book_tags.is_empty() {
            let local = candidate.book_tags.entry(key.clone()).or_default();
            for tag in &self.book_tags {
                if !local.iter().any(|t| t.to_lowercase() == tag.to_lowercase()) {
                    local.push(tag.clone());
                }
            }
            if local.len() > MAX_TAGS_PER_BOOK {
                return Err(format!("「{}」合并后超过 10 个标签。", self.file_name));
            }
        }
        if let Some(meta) = self
            .book_metadata
            .as_ref()
            .filter(|_| selected.contains(&BookMetadata))
        {
            if replace || !candidate.book_metadata.contains_key(&key) {
                candidate.book_metadata.insert(key.clone(), meta.clone());
            }
        }
        if let Some(pos) = self
            .position
            .as_ref()
            .filter(|_| selected.contains(&Positions))
        {
            if replace || !candidate.positions.contains_key(&key) {
                candidate.positions.insert(key.clone(), pos.clone());
            }
        }
        if let Some(f) = self
            .favorite
            .as_ref()
            .filter(|_| selected.contains(&Favorites))
        {
            let local = candidate
                .favorite_files
                .iter_mut()
                .find(|entry| path_key(&entry.path) == key);
            if let Some(old) = local {
                if replace {
                    old.title = f.title.clone();
                    old.pinned_at = f.pinned_at;
                }
            } else {
                candidate.favorite_files.push(FavoriteEntry {
                    path: path.to_owned(),
                    title: f.title.clone(),
                    file_name: Path::new(path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    pinned_at: f.pinned_at,
                    workspace_kind: None,
                    workspace_root: None,
                });
            }
        }
        if let Some(seconds) = self
            .reading_seconds
            .filter(|_| selected.contains(&ReadingStats))
        {
            let local = candidate
                .reading_stats
                .document_seconds
                .entry(key)
                .or_default();
            *local = (*local).max(seconds);
        }
        Ok(())
    }
}

impl Totals {
    pub fn merge(&self, stats: &mut ReadingStats) {
        for (date, secs) in &self.daily_seconds {
            let local = stats.daily_seconds.entry(date.clone()).or_default();
            *local = (*local).max(*secs);
        }
        // The two breakdowns can overlap. Each is independently a lower
        // bound on the total, never an additional source of reading time.
        let days = stats
            .daily_seconds
            .values()
            .copied()
            .fold(0u64, u64::saturating_add);
        let books = stats
            .document_seconds
            .values()
            .copied()
            .fold(0u64, u64::saturating_add);
        stats.total_seconds = stats
            .total_seconds
            .max(self.total_seconds)
            .max(days)
            .max(books);
    }
}

pub(crate) fn check_limits(
    state: &PersistedState,
    old: &PersistedState,
) -> Result<(), crate::CoreError> {
    state.validate_library_growth(old)?;
    if state.positions.len() > MAX_SAVED_POSITIONS
        || state.favorite_files.len() > MAX_FAVORITE_FILES
        || state.reading_stats.document_seconds.len() > MAX_READING_STATS_DOCS
        || state.reading_stats.daily_seconds.len() > MAX_READING_STATS_DAYS
        // Pre-existing overflow must not block an unrelated, non-growing restore.
        || state.book_identities.len() > MAX_BACKUP_DOCUMENTS.max(old.book_identities.len())
    {
        return Err(crate::CoreError::Render(
            "合并后阅读进度、收藏、书籍标识或统计超过容量，请减少选择。".into(),
        ));
    }
    if serde_json::to_vec(state)?.len() as u64 > MAX_STATE_FILE_BYTES {
        return Err(crate::CoreError::Render("恢复后的状态超过 16 MiB。".into()));
    }
    Ok(())
}
