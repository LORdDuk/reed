use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use flate2::read::{DeflateDecoder, GzDecoder};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::plaintext::decode_text_bytes;
use crate::workspace::{canonicalize_local_path, is_unc_path, normalize_display_path};

pub const MAX_DICTIONARY_QUERY_CHARS: usize = 120;
pub const MAX_STARDICT_ZIP_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_STARDICT_ZIP_ENTRIES: usize = 16;
pub const MAX_STARDICT_ZIP_UNCOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

/// Safely extract a StarDict `.zip` bundle (`.ifo` + `.idx`/`.dict`/`.dict.dz`/`.syn`)
/// into `dest_dir` and return the path to the single extracted `.ifo` file.
pub fn extract_stardict_zip_into_dir(
    zip_bytes: &[u8],
    dest_dir: &Path,
) -> Result<PathBuf, CoreError> {
    extract_stardict_archive(std::io::Cursor::new(zip_bytes), dest_dir)
}

/// Stream a seekable, staged archive to new, bounded files. Never overwrite
/// an existing dictionary even if the archive contains a duplicate filename.
pub fn extract_stardict_archive<R: Read + Seek>(
    mut input: R,
    dest_dir: &Path,
) -> Result<PathBuf, CoreError> {
    let size = input.seek(SeekFrom::End(0))?;
    if size == 0 || size > MAX_STARDICT_ZIP_BYTES as u64 {
        return Err(CoreError::FileTooLarge {
            path: dest_dir.display().to_string(),
            size_bytes: size,
            limit_bytes: MAX_STARDICT_ZIP_BYTES as u64,
        });
    }
    input.rewind()?;
    let mut archive = zip::ZipArchive::new(input)
        .map_err(|err| CoreError::InvalidPath(format!("无法解析词典 ZIP 压缩包：{err}")))?;

    if archive.is_empty() || archive.len() > MAX_STARDICT_ZIP_ENTRIES {
        return Err(CoreError::InvalidPath(format!(
            "StarDict 压缩包条目数量异常（允许 1–{MAX_STARDICT_ZIP_ENTRIES} 个文件）。"
        )));
    }

    match fs::symlink_metadata(dest_dir) {
        Ok(meta) => {
            if is_reparse_or_symlink(&meta) || !meta.is_dir() {
                return Err(CoreError::OutOfScope(
                    "词典解压目录不允许为符号链接或非目录。".to_string(),
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(dest_dir)
                .map_err(|e| CoreError::InvalidPath(format!("无法创建词典解压目录：{e}")))?;
            let created_meta = fs::symlink_metadata(dest_dir)
                .map_err(|e| CoreError::InvalidPath(format!("无法校验词典解压目录：{e}")))?;
            if is_reparse_or_symlink(&created_meta) || !created_meta.is_dir() {
                return Err(CoreError::OutOfScope(
                    "词典解压目录不允许为符号链接或非目录。".to_string(),
                ));
            }
        }
        Err(err) => {
            return Err(CoreError::InvalidPath(format!(
                "无法访问词典解压目录：{err}"
            )));
        }
    }

    let mut total_written = 0u64;
    let mut seen_names = std::collections::HashSet::new();
    let mut ifo_paths = Vec::new();
    let mut created_files = Vec::new();

    let cleanup = |files: &[PathBuf]| {
        for p in files {
            let _ = fs::remove_file(p);
        }
    };

    for idx in 0..archive.len() {
        let mut entry = archive.by_index(idx).map_err(|err| {
            cleanup(&created_files);
            CoreError::InvalidPath(format!("读取词典压缩包条目失败：{err}"))
        })?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry.name().replace('\\', "/");
        if raw_name.starts_with('/')
            || raw_name.contains('\0')
            || raw_name.split('/').any(|seg| seg == "..")
        {
            cleanup(&created_files);
            return Err(CoreError::InvalidPath(
                "词典压缩包包含非法路径条目。".to_string(),
            ));
        }
        let file_name = raw_name
            .rsplit('/')
            .find(|s| !s.is_empty())
            .unwrap_or("")
            .trim()
            .to_string();
        let lower = file_name.to_ascii_lowercase();
        let allowed = lower.ends_with(".ifo")
            || lower.ends_with(".idx")
            || lower.ends_with(".dict")
            || lower.ends_with(".dict.dz")
            || lower.ends_with(".syn");
        if !allowed {
            continue;
        }
        if !crate::filenames::portable_segment(&file_name)
            || file_name.starts_with('.')
            || !seen_names.insert(lower.clone())
        {
            cleanup(&created_files);
            return Err(CoreError::InvalidPath(
                "词典压缩包包含重复或非法文件名".into(),
            ));
        }

        let target = dest_dir.join(&file_name);
        let mut output = File::create_new(&target).map_err(|err| {
            cleanup(&created_files);
            CoreError::InvalidPath(format!("无法创建词典文件：{err}"))
        })?;
        created_files.push(target.clone());
        let remaining = MAX_STARDICT_ZIP_UNCOMPRESSED_BYTES.saturating_sub(total_written);
        let read = std::io::copy(&mut entry.by_ref().take(remaining + 1), &mut output)
            .and_then(|n| output.sync_all().map(|()| n));
        drop(output);
        let read = read.map_err(|err| {
            cleanup(&created_files);
            CoreError::InvalidPath(format!("解压词典文件失败：{err}"))
        })?;
        total_written = total_written.saturating_add(read);
        if total_written > MAX_STARDICT_ZIP_UNCOMPRESSED_BYTES {
            cleanup(&created_files);
            return Err(CoreError::FileTooLarge {
                path: file_name,
                size_bytes: total_written,
                limit_bytes: MAX_STARDICT_ZIP_UNCOMPRESSED_BYTES,
            });
        }
        if lower.ends_with(".ifo") {
            ifo_paths.push(target);
        }
    }

    if ifo_paths.len() != 1 {
        cleanup(&created_files);
        return Err(CoreError::InvalidPath(
            "StarDict 压缩包中必须且只能包含一个 .ifo 词典描述文件。".to_string(),
        ));
    }

    Ok(ifo_paths.remove(0))
}
const MAX_IFO_BYTES: u64 = 256 * 1024;
const MAX_IDX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DICT_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PLAIN_DICT_FALLBACK_BYTES: u64 = 64 * 1024 * 1024;
const MAX_GLOSSARY_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DICTIONARY_ENTRIES: usize = 500_000;
const MAX_ENTRY_BYTES: usize = 64 * 1024;
const MAX_RESULTS: usize = 8;
const MAX_SUGGESTIONS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DictionaryFormat {
    Stardict,
    Tsv,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryInfo {
    pub name: String,
    pub path: String,
    pub format: DictionaryFormat,
    pub entry_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryEntry {
    pub word: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phonetic: Option<String>,
    pub definition: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryLookupResponse {
    pub configured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictionary_name: Option<String>,
    pub query: String,
    pub entries: Vec<DictionaryEntry>,
    pub suggestions: Vec<String>,
}

#[derive(Debug)]
struct GlossaryItem {
    word: String,
    lower: String,
    phonetic: Option<String>,
    definition: String,
}

#[derive(Debug)]
struct StarDictIndexEntry {
    word: String,
    lower: String,
    offset: u64,
    size: u32,
}

#[derive(Debug)]
struct DictZipMeta {
    data_start: u64,
    chunk_len: u64,
    chunk_offsets: Vec<u64>,
}

/// Identity stamp of one dictionary source file (primary file or companion `.idx`/`.dict`/`.dict.dz`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictionarySourceStamp {
    pub canonical_path: PathBuf,
    pub size_bytes: u64,
    pub modified: Option<SystemTime>,
    pub file_identity: DictionaryFileIdentity,
}

/// Stable identity of an opened dictionary source, used to distinguish atomic replacements that
/// preserve both file size and modification time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictionaryFileIdentity {
    Unix {
        device: u64,
        inode: u64,
        change_time_seconds: i64,
        change_time_nanoseconds: i64,
    },
    Windows {
        volume_serial: u32,
        file_index: u64,
    },
    Fallback {
        created: Option<SystemTime>,
    },
}

/// Cache identity of a local dictionary: the primary canonical path plus stable-ordered stamps
/// for every file the loaded dictionary depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictionaryCacheKey {
    pub canonical_ifo: PathBuf,
    /// At least `.ifo` + `.idx` + the actually used `.dict`/`.dict.dz` for StarDict; a single
    /// entry for `.tsv`/`.txt`/`.json` glossaries. Order is stable.
    pub sources: Vec<DictionarySourceStamp>,
}

#[derive(Debug)]
enum DictPayload {
    PlainFile(DictionarySourceStamp),
    DictZip {
        stamp: DictionarySourceStamp,
        meta: DictZipMeta,
    },
    PlainGzipFallback {
        data: Vec<u8>,
        stamp: DictionarySourceStamp,
    },
}

#[derive(Debug)]
enum DictionaryBackend {
    Glossary {
        entries: Vec<GlossaryItem>,
        exact_map: HashMap<String, Vec<usize>>,
        sorted_lower: Vec<(String, String)>,
    },
    StarDict {
        entries: Vec<StarDictIndexEntry>,
        sorted_indices: Vec<usize>,
        exact_map: HashMap<String, Vec<usize>>,
        same_type_sequence: Option<String>,
        payload: DictPayload,
    },
}

#[derive(Debug)]
pub struct LoadedDictionary {
    info: DictionaryInfo,
    backend: DictionaryBackend,
    cache_key: DictionaryCacheKey,
}

impl LoadedDictionary {
    pub fn info(&self) -> &DictionaryInfo {
        &self.info
    }

    /// Re-validate every source file against its load-time stamp: path safety (no UNC, no
    /// symlink/junction/reparse point on any ancestor or the leaf, canonical path unchanged),
    /// then re-open and compare size, mtime, and platform file identity. Unix identity includes
    /// ctime; Windows identity uses volume serial and file index. Any mismatch returns `Err`.
    pub fn revalidate_sources(&self) -> Result<(), CoreError> {
        let Some(primary) = self.cache_key.sources.first() else {
            return Err(CoreError::InvalidPath(normalize_display_path(
                &self.cache_key.canonical_ifo,
            )));
        };
        if primary.canonical_path != self.cache_key.canonical_ifo {
            return Err(CoreError::OutOfScope(normalize_display_path(
                &self.cache_key.canonical_ifo,
            )));
        }
        for stamp in &self.cache_key.sources {
            revalidate_source_stamp(stamp)?;
        }
        Ok(())
    }

    pub fn lookup(&self, raw_query: &str) -> DictionaryLookupResponse {
        let query = normalize_query(raw_query);
        if query.is_empty() {
            return DictionaryLookupResponse {
                configured: true,
                dictionary_name: Some(self.info.name.clone()),
                query: String::new(),
                entries: Vec::new(),
                suggestions: Vec::new(),
            };
        }

        let lower = query.to_lowercase();
        let mut candidates = vec![lower.clone()];
        for stem in english_inflection_candidates(&lower) {
            if !candidates.contains(&stem) {
                candidates.push(stem);
            }
        }

        let mut found: Vec<DictionaryEntry> = Vec::new();
        for cand in &candidates {
            found = self.lookup_exact_lower(cand);
            if !found.is_empty() {
                break;
            }
        }

        let suggestions = if found.is_empty() {
            self.prefix_suggestions(&lower, MAX_SUGGESTIONS)
        } else {
            Vec::new()
        };

        DictionaryLookupResponse {
            configured: true,
            dictionary_name: Some(self.info.name.clone()),
            query,
            entries: found,
            suggestions,
        }
    }

    fn lookup_exact_lower(&self, lower: &str) -> Vec<DictionaryEntry> {
        match &self.backend {
            DictionaryBackend::Glossary {
                entries, exact_map, ..
            } => {
                let Some(indices) = exact_map.get(lower) else {
                    return Vec::new();
                };
                indices
                    .iter()
                    .take(MAX_RESULTS)
                    .filter_map(|&idx| entries.get(idx))
                    .map(|item| DictionaryEntry {
                        word: item.word.clone(),
                        phonetic: item.phonetic.clone(),
                        definition: item.definition.clone(),
                    })
                    .collect()
            }
            DictionaryBackend::StarDict {
                entries,
                exact_map,
                same_type_sequence,
                payload,
                ..
            } => {
                let Some(indices) = exact_map.get(lower) else {
                    return Vec::new();
                };
                let mut out = Vec::new();
                for &idx in indices.iter().take(MAX_RESULTS) {
                    let Some(entry) = entries.get(idx) else {
                        continue;
                    };
                    if let Ok(raw_bytes) =
                        read_stardict_entry_bytes(payload, entry.offset, entry.size)
                    {
                        if let Some((phonetic, definition)) =
                            parse_stardict_entry_data(&raw_bytes, same_type_sequence.as_deref())
                        {
                            out.push(DictionaryEntry {
                                word: entry.word.clone(),
                                phonetic,
                                definition,
                            });
                        }
                    }
                }
                out
            }
        }
    }

    fn prefix_suggestions(&self, prefix_lower: &str, limit: usize) -> Vec<String> {
        if prefix_lower.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut seen = HashMap::<String, ()>::new();

        match &self.backend {
            DictionaryBackend::Glossary { sorted_lower, .. } => {
                let start = sorted_lower.partition_point(|(k, _)| k.as_str() < prefix_lower);
                for (k, word) in sorted_lower.iter().skip(start) {
                    if !k.starts_with(prefix_lower) {
                        break;
                    }
                    if seen.insert(k.clone(), ()).is_none() {
                        out.push(word.clone());
                        if out.len() >= limit {
                            break;
                        }
                    }
                }
            }
            DictionaryBackend::StarDict {
                entries,
                sorted_indices,
                ..
            } => {
                let start = sorted_indices.partition_point(|&idx| {
                    entries
                        .get(idx)
                        .is_some_and(|e| e.lower.as_str() < prefix_lower)
                });
                for &idx in sorted_indices.iter().skip(start) {
                    let Some(e) = entries.get(idx) else {
                        continue;
                    };
                    if !e.lower.starts_with(prefix_lower) {
                        break;
                    }
                    if seen.insert(e.lower.clone(), ()).is_none() {
                        out.push(e.word.clone());
                        if out.len() >= limit {
                            break;
                        }
                    }
                }
            }
        }
        out
    }
}

use crate::workspace::is_reparse_or_symlink;

/// Validate that `path` is local (non-UNC/device), contains no `..` traversal, and that every
/// ancestor component and the leaf itself is a plain filesystem entry (no symlink, and on Windows
/// no junction or other reparse point). Returns the canonical absolute path.
fn reject_symlink_or_unc(path: &Path) -> Result<PathBuf, CoreError> {
    if is_unc_path(path) {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    if path
        .components()
        .any(|comp| matches!(comp, Component::ParentDir))
    {
        return Err(CoreError::InvalidPath(normalize_display_path(path)));
    }
    let mut cur = PathBuf::new();
    let mut saw_normal = false;
    let mut leaf_meta: Option<fs::Metadata> = None;
    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                return Err(CoreError::InvalidPath(normalize_display_path(path)));
            }
            Component::CurDir => continue,
            Component::Normal(_) => saw_normal = true,
            Component::Prefix(_) | Component::RootDir => {}
        }
        cur.push(comp.as_os_str());
        if !saw_normal {
            continue;
        }
        let meta = match fs::symlink_metadata(&cur) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(CoreError::NotFound(normalize_display_path(path)));
            }
            Err(err) => return Err(CoreError::Io(err)),
        };
        if is_reparse_or_symlink(&meta) {
            return Err(CoreError::OutOfScope(normalize_display_path(&cur)));
        }
        leaf_meta = Some(meta);
    }
    if !saw_normal || !leaf_meta.is_some_and(|meta| meta.is_file()) {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    let canonical = canonicalize_local_path(path)?;
    if is_unc_path(&canonical) || !canonical.is_file() {
        return Err(CoreError::OutOfScope(normalize_display_path(&canonical)));
    }
    Ok(canonical)
}

fn stamp_for_canonical(canonical: &Path) -> Result<DictionarySourceStamp, CoreError> {
    let file = match File::open(canonical) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(CoreError::NotFound(normalize_display_path(canonical)));
        }
        Err(err) => return Err(CoreError::Io(err)),
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(CoreError::OutOfScope(normalize_display_path(canonical)));
    }
    Ok(DictionarySourceStamp {
        canonical_path: canonical.to_path_buf(),
        size_bytes: meta.len(),
        modified: meta.modified().ok(),
        file_identity: file_identity_from_handle(&file, &meta),
    })
}

fn file_identity_from_handle(_file: &File, meta: &fs::Metadata) -> DictionaryFileIdentity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        DictionaryFileIdentity::Unix {
            device: meta.dev(),
            inode: meta.ino(),
            change_time_seconds: meta.ctime(),
            change_time_nanoseconds: meta.ctime_nsec(),
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
        let ok = unsafe { GetFileInformationByHandle(_file.as_raw_handle(), &mut info) };
        if ok != 0 {
            DictionaryFileIdentity::Windows {
                volume_serial: info.dwVolumeSerialNumber,
                file_index: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
            }
        } else {
            DictionaryFileIdentity::Fallback {
                created: meta.created().ok(),
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        DictionaryFileIdentity::Fallback {
            created: meta.created().ok(),
        }
    }
}

/// Validate a source path (all ancestors + leaf) and capture its current stamp.
fn capture_source(path: &Path) -> Result<DictionarySourceStamp, CoreError> {
    let canonical = reject_symlink_or_unc(path)?;
    stamp_for_canonical(&canonical)
}

/// Re-validate the path chain, open the source, and verify the opened handle's metadata still
/// matches the load-time stamp (size, mtime, and platform file identity). The returned handle is
/// the one to read from.
fn open_source_checked(stamp: &DictionarySourceStamp) -> Result<File, CoreError> {
    let canonical = reject_symlink_or_unc(&stamp.canonical_path)?;
    if canonical != stamp.canonical_path {
        return Err(CoreError::OutOfScope(normalize_display_path(&canonical)));
    }
    let file = File::open(&canonical)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.len() != stamp.size_bytes
        || meta.modified().ok() != stamp.modified
        || file_identity_from_handle(&file, &meta) != stamp.file_identity
    {
        return Err(CoreError::Render(format!(
            "词典源文件在读取前发生变化：{}",
            normalize_display_path(&stamp.canonical_path)
        )));
    }
    Ok(file)
}

fn revalidate_source_stamp(stamp: &DictionarySourceStamp) -> Result<(), CoreError> {
    open_source_checked(stamp).map(|_| ())
}

fn read_source_bounded(stamp: &DictionarySourceStamp, limit: u64) -> Result<Vec<u8>, CoreError> {
    if stamp.size_bytes > limit {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(&stamp.canonical_path),
            size_bytes: stamp.size_bytes,
            limit_bytes: limit,
        });
    }
    let file = open_source_checked(stamp)?;
    let mut buf = Vec::with_capacity(stamp.size_bytes.min(1024 * 1024) as usize + 1);
    let mut limited = file.take(limit.saturating_add(1));
    limited.read_to_end(&mut buf)?;
    let len = buf.len() as u64;
    if len > limit {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(&stamp.canonical_path),
            size_bytes: len,
            limit_bytes: limit,
        });
    }
    Ok(buf)
}

fn stardict_companion_base(ifo_path: &Path) -> Result<(PathBuf, String), CoreError> {
    let parent = ifo_path
        .parent()
        .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(ifo_path)))?;
    let stem = ifo_path
        .file_stem()
        .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(ifo_path)))?;
    Ok((parent.to_path_buf(), stem.to_string_lossy().into_owned()))
}

/// Pick the actually used StarDict payload file (`.dict.dz` wins over `.dict`, matching the
/// loader) and capture its validated stamp. Returns `(stamp, is_dictzip_candidate)`.
fn select_stardict_payload_source(
    parent: &Path,
    stem: &str,
) -> Result<(DictionarySourceStamp, bool), CoreError> {
    let dz_candidate = parent.join(format!("{stem}.dict.dz"));
    let dict_candidate = parent.join(format!("{stem}.dict"));
    if fs::symlink_metadata(&dz_candidate).is_ok() {
        return Ok((capture_source(&dz_candidate)?, true));
    }
    if fs::symlink_metadata(&dict_candidate).is_ok() {
        return Ok((capture_source(&dict_candidate)?, false));
    }
    Err(CoreError::NotFound(
        "未找到同名 .dict 或 .dict.dz 数据文件。".to_string(),
    ))
}

/// Compute the cache key for a local dictionary: the primary canonical path plus validated stamps
/// for every companion file the dictionary loader actually reads. Companion selection mirrors
/// [`load_local_dictionary`] so a cached entry is invalidated when any source changes.
pub fn dictionary_cache_key(ifo_path: &Path) -> Result<DictionaryCacheKey, CoreError> {
    let primary = capture_source(ifo_path)?;
    let canonical = primary.canonical_path.clone();
    let ext = canonical
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let mut sources = Vec::new();
    match ext.as_str() {
        "ifo" => {
            let (parent, stem) = stardict_companion_base(&canonical)?;
            let idx_stamp = capture_source(&parent.join(format!("{stem}.idx")))?;
            let (payload_stamp, _) = select_stardict_payload_source(&parent, &stem)?;
            sources.push(primary);
            sources.push(idx_stamp);
            sources.push(payload_stamp);
        }
        "tsv" | "txt" | "json" => {
            sources.push(primary);
        }
        _ => {
            return Err(CoreError::InvalidPath(format!(
                "不支持的词典格式：.{ext}（支持 StarDict .ifo、.tsv、.txt、.json）"
            )));
        }
    }
    Ok(DictionaryCacheKey {
        canonical_ifo: canonical,
        sources,
    })
}

/// Load a local offline dictionary (`.ifo` StarDict, `.tsv`/`.txt` glossary, or `.json` glossary).
pub fn load_local_dictionary(path: &Path) -> Result<LoadedDictionary, CoreError> {
    let primary = capture_source(path)?;
    let canonical = primary.canonical_path.clone();
    let ext = canonical
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "ifo" => load_stardict_dictionary(&primary),
        "tsv" | "txt" => load_tsv_dictionary(&primary),
        "json" => load_json_dictionary(&primary),
        _ => Err(CoreError::InvalidPath(format!(
            "不支持的词典格式：.{ext}（支持 StarDict .ifo、.tsv、.txt、.json）"
        ))),
    }
}

fn normalize_query(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '.' | ','
                    | ';'
                    | ':'
                    | '!'
                    | '?'
                    | '"'
                    | '\''
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '“'
                    | '”'
                    | '‘'
                    | '’'
                    | '，'
                    | '。'
                    | '；'
                    | '：'
                    | '！'
                    | '？'
                    | '（'
                    | '）'
                    | '【'
                    | '】'
                    | '《'
                    | '》'
                    | '、'
            )
    });
    trimmed.chars().take(MAX_DICTIONARY_QUERY_CHARS).collect()
}

fn english_inflection_candidates(lower: &str) -> Vec<String> {
    let mut cands = Vec::new();
    let stripped = lower
        .strip_suffix("'s")
        .or_else(|| lower.strip_suffix("’s"))
        .unwrap_or(lower);
    if stripped != lower && !stripped.is_empty() {
        cands.push(stripped.to_string());
    }
    let w = stripped;
    // English suffix rules only apply to ASCII-letter words. Non-ASCII queries (CJK, emoji,
    // mixed scripts) must never be byte-sliced: UTF-8 code units can share trailing bytes
    // (e.g. "盛" = E7 9B 9B) and slicing at `len - 1` would panic off a char boundary.
    if !w.bytes().all(|b| b.is_ascii_alphabetic()) {
        return cands;
    }
    if w.len() >= 4 && w.ends_with("ies") {
        cands.push(format!("{}y", &w[..w.len() - 3]));
    }
    if w.len() >= 4 && w.ends_with("ied") {
        cands.push(format!("{}y", &w[..w.len() - 3]));
    }
    // Plural candidates: `-es` is not always the suffix. `cares` is care + s (not car + es)
    // and `notes` is note + s (not not + es), so try the plain `-s` stem first; the `-es`
    // stem stays in the list as the fallback for genuine `-es` plurals (`boxes`, `watches`).
    if w.len() >= 3 && w.ends_with('s') && !w.ends_with("ss") {
        cands.push(w[..w.len() - 1].to_string());
    }
    if w.len() >= 4 && w.ends_with("es") {
        cands.push(w[..w.len() - 2].to_string());
    }
    if w.len() >= 4 && w.ends_with("ed") {
        let base = &w[..w.len() - 2];
        cands.push(base.to_string());
        cands.push(format!("{base}e"));
        if base.len() >= 3 && base.as_bytes()[base.len() - 1] == base.as_bytes()[base.len() - 2] {
            cands.push(base[..base.len() - 1].to_string());
        }
    }
    if w.len() >= 5 && w.ends_with("ing") {
        let base = &w[..w.len() - 3];
        cands.push(base.to_string());
        cands.push(format!("{base}e"));
        if base.len() >= 3 && base.as_bytes()[base.len() - 1] == base.as_bytes()[base.len() - 2] {
            cands.push(base[..base.len() - 1].to_string());
        }
    }
    if w.len() >= 4 && w.ends_with("er") {
        let base = &w[..w.len() - 2];
        cands.push(base.to_string());
        cands.push(format!("{base}e"));
    }
    if w.len() >= 5 && w.ends_with("est") {
        let base = &w[..w.len() - 3];
        cands.push(base.to_string());
        cands.push(format!("{base}e"));
    }
    cands
}

fn build_glossary_backend(items: Vec<GlossaryItem>) -> DictionaryBackend {
    let mut exact_map: HashMap<String, Vec<usize>> = HashMap::new();
    let mut sorted_lower: Vec<(String, String)> = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        exact_map.entry(item.lower.clone()).or_default().push(idx);
        sorted_lower.push((item.lower.clone(), item.word.clone()));
    }
    sorted_lower.sort_by(|a, b| a.0.cmp(&b.0));
    DictionaryBackend::Glossary {
        entries: items,
        exact_map,
        sorted_lower,
    }
}

fn load_tsv_dictionary(stamp: &DictionarySourceStamp) -> Result<LoadedDictionary, CoreError> {
    let path = stamp.canonical_path.as_path();
    let bytes = read_source_bounded(stamp, MAX_GLOSSARY_FILE_BYTES)?;
    let (decoded, _) = decode_text_bytes(&bytes);
    let mut items = Vec::new();
    for raw_line in decoded.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 2 {
            continue;
        }
        let word = parts[0].trim();
        if word.is_empty() {
            continue;
        }
        let (phonetic, def_raw) = if parts.len() >= 3 && !parts[1].trim().is_empty() {
            (Some(parts[1].trim().to_string()), parts[2..].join("\t"))
        } else {
            (None, parts[1..].join("\t"))
        };
        let definition = def_raw.replace("\\n", "\n").trim().to_string();
        if definition.is_empty() {
            continue;
        }
        items.push(GlossaryItem {
            word: word.to_string(),
            lower: word.to_lowercase(),
            phonetic,
            definition,
        });
        if items.len() >= MAX_DICTIONARY_ENTRIES {
            break;
        }
    }

    if items.is_empty() {
        return Err(CoreError::Render(
            "词库文件中未解析到有效词条（格式：词条<Tab>释义）。".to_string(),
        ));
    }
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "离线词典".to_string());
    let entry_count = items.len();
    Ok(LoadedDictionary {
        info: DictionaryInfo {
            name,
            path: normalize_display_path(path),
            format: DictionaryFormat::Tsv,
            entry_count,
        },
        backend: build_glossary_backend(items),
        cache_key: DictionaryCacheKey {
            canonical_ifo: stamp.canonical_path.clone(),
            sources: vec![stamp.clone()],
        },
    })
}

#[derive(Deserialize)]
struct JsonGlossaryRecord {
    word: String,
    #[serde(default)]
    phonetic: Option<String>,
    definition: String,
}

fn load_json_dictionary(stamp: &DictionarySourceStamp) -> Result<LoadedDictionary, CoreError> {
    let path = stamp.canonical_path.as_path();
    let bytes = read_source_bounded(stamp, MAX_GLOSSARY_FILE_BYTES)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|err| CoreError::Render(format!("JSON 词典解析失败：{err}")))?;

    let mut items = Vec::new();
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let word = k.trim();
                let def_opt = match v {
                    serde_json::Value::String(s) => Some(s),
                    _ => None,
                };
                if word.is_empty() {
                    continue;
                }
                if let Some(def) = def_opt
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    items.push(GlossaryItem {
                        word: word.to_string(),
                        lower: word.to_lowercase(),
                        phonetic: None,
                        definition: def,
                    });
                }
                if items.len() >= MAX_DICTIONARY_ENTRIES {
                    break;
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for elem in arr {
                if let Ok(rec) = serde_json::from_value::<JsonGlossaryRecord>(elem) {
                    let word = rec.word.trim();
                    let def = rec.definition.trim();
                    if word.is_empty() || def.is_empty() {
                        continue;
                    }
                    items.push(GlossaryItem {
                        word: word.to_string(),
                        lower: word.to_lowercase(),
                        phonetic: rec
                            .phonetic
                            .map(|p| p.trim().to_string())
                            .filter(|p| !p.is_empty()),
                        definition: def.to_string(),
                    });
                    if items.len() >= MAX_DICTIONARY_ENTRIES {
                        break;
                    }
                }
            }
        }
        _ => {
            return Err(CoreError::Render(
                "JSON 词典必须是对象 {word: def} 或词条数组。".to_string(),
            ));
        }
    }

    if items.is_empty() {
        return Err(CoreError::Render("JSON 词典中未找到有效词条。".to_string()));
    }
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "JSON 离线词典".to_string());
    let entry_count = items.len();
    Ok(LoadedDictionary {
        info: DictionaryInfo {
            name,
            path: normalize_display_path(path),
            format: DictionaryFormat::Json,
            entry_count,
        },
        backend: build_glossary_backend(items),
        cache_key: DictionaryCacheKey {
            canonical_ifo: stamp.canonical_path.clone(),
            sources: vec![stamp.clone()],
        },
    })
}

fn load_stardict_dictionary(
    ifo_stamp: &DictionarySourceStamp,
) -> Result<LoadedDictionary, CoreError> {
    let ifo_path = ifo_stamp.canonical_path.as_path();
    let ifo_bytes = read_source_bounded(ifo_stamp, MAX_IFO_BYTES)?;
    let (ifo_text, _) = decode_text_bytes(&ifo_bytes);
    if !ifo_text.starts_with("StarDict's dict ifo file") {
        return Err(CoreError::Render(
            "不是有效的 StarDict .ifo 词典描述文件。".to_string(),
        ));
    }

    let mut bookname: Option<String> = None;
    let mut idx_offset_bits: u32 = 32;
    let mut same_type_sequence: Option<String> = None;
    for line in ifo_text.lines().skip(1) {
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let k = key.trim();
        let v = val.trim();
        match k {
            "bookname" if !v.is_empty() => bookname = Some(v.to_string()),
            "idxoffsetbits" => {
                if let Ok(bits) = v.parse::<u32>() {
                    if bits == 32 || bits == 64 {
                        idx_offset_bits = bits;
                    } else {
                        return Err(CoreError::Render(format!(
                            "不支持的 StarDict idxoffsetbits：{bits}"
                        )));
                    }
                }
            }
            "sametypesequence" if !v.is_empty() => same_type_sequence = Some(v.to_string()),
            _ => {}
        }
    }

    let (parent, stem_str) = stardict_companion_base(ifo_path)?;

    let idx_stamp = capture_source(&parent.join(format!("{stem_str}.idx")))?;
    let idx_bytes = read_source_bounded(&idx_stamp, MAX_IDX_BYTES)?;
    let entries = parse_stardict_idx(&idx_bytes, idx_offset_bits)?;
    if entries.is_empty() {
        return Err(CoreError::Render("StarDict .idx 索引为空。".to_string()));
    }

    let (payload_stamp, payload_is_dz) = select_stardict_payload_source(&parent, &stem_str)?;
    let payload = if payload_is_dz {
        if payload_stamp.size_bytes > MAX_DICT_FILE_BYTES {
            return Err(CoreError::FileTooLarge {
                path: normalize_display_path(&payload_stamp.canonical_path),
                size_bytes: payload_stamp.size_bytes,
                limit_bytes: MAX_DICT_FILE_BYTES,
            });
        }
        if let Some(meta) = parse_dictzip_header(&payload_stamp)? {
            DictPayload::DictZip {
                stamp: payload_stamp.clone(),
                meta,
            }
        } else {
            let mut file = open_source_checked(&payload_stamp)?;
            let mut decoder = GzDecoder::new(&mut file).take(MAX_PLAIN_DICT_FALLBACK_BYTES + 1);
            let mut data = Vec::new();
            decoder.read_to_end(&mut data)?;
            if data.len() as u64 > MAX_PLAIN_DICT_FALLBACK_BYTES {
                return Err(CoreError::FileTooLarge {
                    path: normalize_display_path(&payload_stamp.canonical_path),
                    size_bytes: data.len() as u64,
                    limit_bytes: MAX_PLAIN_DICT_FALLBACK_BYTES,
                });
            }
            DictPayload::PlainGzipFallback {
                data,
                stamp: payload_stamp.clone(),
            }
        }
    } else {
        if payload_stamp.size_bytes > MAX_DICT_FILE_BYTES {
            return Err(CoreError::FileTooLarge {
                path: normalize_display_path(&payload_stamp.canonical_path),
                size_bytes: payload_stamp.size_bytes,
                limit_bytes: MAX_DICT_FILE_BYTES,
            });
        }
        DictPayload::PlainFile(payload_stamp.clone())
    };

    let mut exact_map: HashMap<String, Vec<usize>> = HashMap::new();
    let mut sorted_indices: Vec<usize> = (0..entries.len()).collect();
    for (idx, entry) in entries.iter().enumerate() {
        exact_map.entry(entry.lower.clone()).or_default().push(idx);
    }
    sorted_indices.sort_by(|&a, &b| entries[a].lower.cmp(&entries[b].lower));

    let entry_count = entries.len();
    let name = bookname.unwrap_or(stem_str);
    Ok(LoadedDictionary {
        info: DictionaryInfo {
            name,
            path: normalize_display_path(ifo_path),
            format: DictionaryFormat::Stardict,
            entry_count,
        },
        backend: DictionaryBackend::StarDict {
            entries,
            sorted_indices,
            exact_map,
            same_type_sequence,
            payload,
        },
        cache_key: DictionaryCacheKey {
            canonical_ifo: ifo_stamp.canonical_path.clone(),
            sources: vec![ifo_stamp.clone(), idx_stamp, payload_stamp],
        },
    })
}

fn parse_stardict_idx(
    bytes: &[u8],
    offset_bits: u32,
) -> Result<Vec<StarDictIndexEntry>, CoreError> {
    let offset_bytes = if offset_bits == 64 { 8usize } else { 4usize };
    let mut pos = 0usize;
    let mut entries = Vec::new();
    while pos < bytes.len() && entries.len() < MAX_DICTIONARY_ENTRIES {
        let Some(rel_nul) = bytes[pos..].iter().position(|&b| b == 0) else {
            break;
        };
        let word_slice = &bytes[pos..pos + rel_nul];
        pos += rel_nul + 1;
        if pos + offset_bytes + 4 > bytes.len() {
            return Err(CoreError::Render(
                "StarDict .idx 索引数据截断。".to_string(),
            ));
        }
        let offset = if offset_bytes == 8 {
            u64::from_be_bytes([
                bytes[pos],
                bytes[pos + 1],
                bytes[pos + 2],
                bytes[pos + 3],
                bytes[pos + 4],
                bytes[pos + 5],
                bytes[pos + 6],
                bytes[pos + 7],
            ])
        } else {
            u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]) as u64
        };
        pos += offset_bytes;
        let size = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
        pos += 4;
        let word = String::from_utf8_lossy(word_slice).trim().to_string();
        if word.is_empty() {
            continue;
        }
        let lower = word.to_lowercase();
        entries.push(StarDictIndexEntry {
            word,
            lower,
            offset,
            size,
        });
    }
    Ok(entries)
}

fn parse_dictzip_header(stamp: &DictionarySourceStamp) -> Result<Option<DictZipMeta>, CoreError> {
    let mut file = open_source_checked(stamp)?;
    let mut fixed = [0u8; 10];
    if file.read_exact(&mut fixed).is_err() {
        return Ok(None);
    }
    if fixed[0] != 0x1F || fixed[1] != 0x8B || fixed[2] != 8 {
        return Err(CoreError::Render(
            "无效的 .dict.dz (GZIP) 文件头。".to_string(),
        ));
    }
    let flg = fixed[3];
    if (flg & 0x04) == 0 {
        return Ok(None);
    }
    let mut xlen_buf = [0u8; 2];
    file.read_exact(&mut xlen_buf)?;
    let xlen = u16::from_le_bytes(xlen_buf) as usize;
    if xlen > 256 * 1024 {
        return Err(CoreError::Render("dictzip FEXTRA 头部过大。".to_string()));
    }
    let mut extra = vec![0u8; xlen];
    file.read_exact(&mut extra)?;

    // Parse subfields for `RA` (dictzip random access table).
    let mut ra_payload: Option<&[u8]> = None;
    let mut i = 0usize;
    while i + 4 <= extra.len() {
        let si1 = extra[i];
        let si2 = extra[i + 1];
        let slen = u16::from_le_bytes([extra[i + 2], extra[i + 3]]) as usize;
        i += 4;
        if i + slen > extra.len() {
            break;
        }
        if si1 == b'R' && si2 == b'A' {
            ra_payload = Some(&extra[i..i + slen]);
            break;
        }
        i += slen;
    }

    let Some(ra) = ra_payload else {
        return Ok(None);
    };
    if ra.len() < 6 {
        return Ok(None);
    }
    let ver = u16::from_le_bytes([ra[0], ra[1]]);
    let chlen = u16::from_le_bytes([ra[2], ra[3]]) as u64;
    let chcnt = u16::from_le_bytes([ra[4], ra[5]]) as usize;
    if ver != 1 || chlen == 0 || chcnt == 0 || ra.len() < 6 + chcnt * 2 {
        return Ok(None);
    }

    // Skip optional FNAME (0x08), FCOMMENT (0x10), FHCRC (0x02) to locate start of deflate stream.
    let skip_cstring = |f: &mut File| -> Result<(), CoreError> {
        let mut b = [0u8; 1];
        for _ in 0..4096 {
            let n = f.read(&mut b)?;
            if n == 0 || b[0] == 0 {
                return Ok(());
            }
        }
        Err(CoreError::Render("dictzip 头部字段异常。".to_string()))
    };
    if (flg & 0x08) != 0 {
        skip_cstring(&mut file)?;
    }
    if (flg & 0x10) != 0 {
        skip_cstring(&mut file)?;
    }
    if (flg & 0x02) != 0 {
        let mut crc = [0u8; 2];
        file.read_exact(&mut crc)?;
    }
    let data_start = file.stream_position()?;

    let mut chunk_offsets = Vec::with_capacity(chcnt + 1);
    let mut running = 0u64;
    chunk_offsets.push(0);
    for c in 0..chcnt {
        let base = 6 + c * 2;
        let comp_len = u16::from_le_bytes([ra[base], ra[base + 1]]) as u64;
        running = running.saturating_add(comp_len);
        chunk_offsets.push(running);
    }

    Ok(Some(DictZipMeta {
        data_start,
        chunk_len: chlen,
        chunk_offsets,
    }))
}

fn read_stardict_entry_bytes(
    payload: &DictPayload,
    offset: u64,
    size: u32,
) -> Result<Vec<u8>, CoreError> {
    let want_len = (size as usize).min(MAX_ENTRY_BYTES);
    if want_len == 0 {
        return Ok(Vec::new());
    }
    match payload {
        DictPayload::PlainFile(stamp) => {
            let mut file = open_source_checked(stamp)?;
            file.seek(SeekFrom::Start(offset))?;
            let mut buf = vec![0u8; want_len];
            let n = file.read(&mut buf)?;
            buf.truncate(n);
            Ok(buf)
        }
        DictPayload::PlainGzipFallback { data, stamp } => {
            revalidate_source_stamp(stamp)?;
            let start = usize::try_from(offset)
                .unwrap_or(data.len())
                .min(data.len());
            let end = start.saturating_add(want_len).min(data.len());
            Ok(data[start..end].to_vec())
        }
        DictPayload::DictZip { stamp, meta } => {
            let chlen = meta.chunk_len;
            if chlen == 0 {
                return Err(CoreError::Render("dictzip 块长度无效。".to_string()));
            }
            let chcnt_u64 = meta.chunk_offsets.len().saturating_sub(1) as u64;
            let first_chunk_u64 = offset / chlen;
            let last_byte = offset.saturating_add((want_len as u64).saturating_sub(1));
            let last_chunk_u64 = last_byte / chlen;
            if first_chunk_u64 >= chcnt_u64 || last_chunk_u64.saturating_sub(first_chunk_u64) > 8 {
                return Err(CoreError::Render(
                    "词条偏移超出 dictzip 块范围。".to_string(),
                ));
            }
            // Reject values that do not fit in `usize` (32-bit platforms) instead of truncating.
            let first_chunk = usize::try_from(first_chunk_u64)
                .map_err(|_| CoreError::Render("词条偏移超出 dictzip 块范围。".to_string()))?;
            let last_chunk = usize::try_from(last_chunk_u64)
                .map_err(|_| CoreError::Render("词条偏移超出 dictzip 块范围。".to_string()))?;
            let chcnt = usize::try_from(chcnt_u64)
                .map_err(|_| CoreError::Render("dictzip 块数量超出范围。".to_string()))?;
            if first_chunk >= chcnt || chcnt == 0 {
                return Err(CoreError::Render(
                    "词条偏移超出 dictzip 块范围。".to_string(),
                ));
            }
            let clamped_last = last_chunk.min(chcnt - 1);
            let comp_start = meta
                .data_start
                .saturating_add(meta.chunk_offsets[first_chunk]);
            let comp_end = meta
                .data_start
                .saturating_add(meta.chunk_offsets[clamped_last + 1]);
            let comp_len_u64 = comp_end.saturating_sub(comp_start);
            if comp_len_u64 == 0 || comp_len_u64 > 2 * 1024 * 1024 {
                return Err(CoreError::Render("dictzip 数据块大小异常。".to_string()));
            }
            let comp_len = usize::try_from(comp_len_u64)
                .map_err(|_| CoreError::Render("dictzip 数据块大小异常。".to_string()))?;
            let mut file = open_source_checked(stamp)?;
            file.seek(SeekFrom::Start(comp_start))?;
            let mut comp_buf = vec![0u8; comp_len];
            file.read_exact(&mut comp_buf)?;

            let chunk_span = (clamped_last - first_chunk + 1) as u64;
            let mut decoder = DeflateDecoder::new(&comp_buf[..])
                .take(chlen.saturating_mul(chunk_span).min(512 * 1024));
            let mut inflated = Vec::new();
            decoder.read_to_end(&mut inflated)?;

            let local_start_u64 = offset - first_chunk_u64 * chlen;
            let local_start = usize::try_from(local_start_u64)
                .map_err(|_| CoreError::Render("词条偏移超出 dictzip 块范围。".to_string()))?;
            if local_start >= inflated.len() {
                return Ok(Vec::new());
            }
            let local_end = local_start.saturating_add(want_len).min(inflated.len());
            Ok(inflated[local_start..local_end].to_vec())
        }
    }
}

fn decode_html_entities_plain(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            if semi <= 10 {
                let ent = &after[..semi];
                let decoded = match ent {
                    "amp" => Some("&".to_string()),
                    "lt" => Some("<".to_string()),
                    "gt" => Some(">".to_string()),
                    "quot" => Some("\"".to_string()),
                    "apos" | "#39" => Some("'".to_string()),
                    "nbsp" => Some(" ".to_string()),
                    _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                        u32::from_str_radix(&ent[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                            .map(|c| c.to_string())
                    }
                    _ if ent.starts_with('#') => ent[1..]
                        .parse::<u32>()
                        .ok()
                        .and_then(char::from_u32)
                        .map(|c| c.to_string()),
                    _ => None,
                };
                if let Some(rep) = decoded {
                    out.push_str(&rep);
                    rest = &after[semi + 1..];
                    continue;
                }
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Find the byte offset of the `>` closing a markup tag that starts right after `<`.
/// Quoted attribute values may contain `>`; returns `None` when the tag is unterminated.
fn find_markup_tag_end(rest: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, &b) in rest.as_bytes().iter().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(idx),
            None => {}
        }
    }
    None
}

/// Parse the lowercase tag name and whether it is a closing tag from tag inner text (without
/// `<`/`>`). Returns `None` for comments/doctype/processing instructions.
fn parse_markup_tag_name(inner: &str) -> Option<(String, bool, bool)> {
    let trimmed = inner.trim();
    if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.starts_with('?') {
        return None;
    }
    let self_closing = trimmed.ends_with('/');
    let (closing, rest) = match trimmed.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, trimmed),
    };
    let rest = rest.trim_start();
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
        .collect::<String>()
        .to_ascii_lowercase();
    if name.is_empty() {
        return None;
    }
    Some((name, closing, self_closing))
}

/// Skip raw text of a `<script>`/`<style>` element up to and including its matching closing tag
/// (case-insensitive). Returns `raw.len()` when no closing tag exists.
fn skip_raw_text_element(raw: &str, from: usize, name: &str) -> usize {
    let bytes = raw.as_bytes();
    let needle = format!("</{name}");
    let needle_bytes = needle.as_bytes();
    let nlen = needle_bytes.len();
    let mut i = from;
    while i + nlen <= bytes.len() {
        if bytes[i] == b'<'
            && bytes[i..i + nlen].eq_ignore_ascii_case(needle_bytes)
            && matches!(
                bytes.get(i + nlen),
                Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r') | Some(b'/')
            )
        {
            let Some(rel_end) = raw[i + nlen..].find('>') else {
                return raw.len();
            };
            return i + nlen + rel_end + 1;
        }
        i += 1;
    }
    raw.len()
}

fn strip_markup_to_plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let len = raw.len();
    let mut i = 0usize;
    while i < len {
        if bytes[i] == b'<' {
            let next = bytes.get(i + 1).copied();
            let plausible_tag = matches!(
                next,
                Some(b) if b.is_ascii_alphabetic() || b == b'/' || b == b'!' || b == b'?'
            );
            if !plausible_tag {
                out.push('<');
                i += 1;
                continue;
            }
            if raw[i..].starts_with("<!--") {
                match raw[i + 4..].find("-->") {
                    Some(rel_close) => {
                        i = i + 4 + rel_close + 3;
                        continue;
                    }
                    None => break,
                }
            }
            let Some(rel_end) = find_markup_tag_end(&raw[i + 1..]) else {
                // Unterminated `<...` at end of input: keep the remainder as literal text
                // instead of silently dropping it.
                out.push_str(&raw[i..]);
                break;
            };
            let tag_end = i + 1 + rel_end;
            let inner = &raw[i + 1..tag_end];
            i = tag_end + 1;
            let Some((name, closing, self_closing)) = parse_markup_tag_name(inner) else {
                continue;
            };
            if matches!(
                name.as_str(),
                "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "dtrn" | "ex"
            ) && !out.ends_with('\n')
            {
                out.push('\n');
            }
            if !closing && !self_closing && matches!(name.as_str(), "script" | "style") {
                i = skip_raw_text_element(raw, i, &name);
            }
            continue;
        }
        let ch = raw[i..].chars().next().unwrap_or('\u{fffd}');
        out.push(ch);
        i += ch.len_utf8();
    }
    let decoded = decode_html_entities_plain(&out);
    decoded
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_stardict_entry_data(
    raw: &[u8],
    same_type_sequence: Option<&str>,
) -> Option<(Option<String>, String)> {
    let mut phonetic: Option<String> = None;
    let mut parts: Vec<String> = Vec::new();
    let mut pos = 0usize;

    let handle_field =
        |kind: char, slice: &[u8], phonetic: &mut Option<String>, parts: &mut Vec<String>| {
            if slice.is_empty() {
                return;
            }
            let text = String::from_utf8_lossy(slice);
            match kind {
                't' | 'y' => {
                    let p = text.trim();
                    if !p.is_empty() && phonetic.is_none() {
                        *phonetic = Some(p.to_string());
                    }
                }
                'h' | 'g' | 'x' => {
                    let clean = strip_markup_to_plain_text(&text);
                    if !clean.is_empty() {
                        parts.push(clean);
                    }
                }
                'm' => {
                    let clean = text.trim();
                    if !clean.is_empty() {
                        parts.push(clean.to_string());
                    }
                }
                _ => {}
            }
        };

    if let Some(seq) = same_type_sequence {
        let chars: Vec<char> = seq.chars().collect();
        for (idx, &kind) in chars.iter().enumerate() {
            if pos >= raw.len() {
                break;
            }
            let is_last = idx + 1 == chars.len();
            if kind.is_ascii_lowercase() {
                if is_last {
                    handle_field(kind, &raw[pos..], &mut phonetic, &mut parts);
                    pos = raw.len();
                } else if let Some(rel_nul) = raw[pos..].iter().position(|&b| b == 0) {
                    handle_field(kind, &raw[pos..pos + rel_nul], &mut phonetic, &mut parts);
                    pos += rel_nul + 1;
                } else {
                    handle_field(kind, &raw[pos..], &mut phonetic, &mut parts);
                    pos = raw.len();
                }
            } else {
                if pos + 4 > raw.len() {
                    break;
                }
                let len = u32::from_be_bytes([raw[pos], raw[pos + 1], raw[pos + 2], raw[pos + 3]])
                    as usize;
                pos += 4;
                let end = pos.saturating_add(len).min(raw.len());
                handle_field(
                    kind.to_ascii_lowercase(),
                    &raw[pos..end],
                    &mut phonetic,
                    &mut parts,
                );
                pos = end;
            }
        }
    } else {
        while pos < raw.len() {
            let kind = raw[pos] as char;
            pos += 1;
            if kind.is_ascii_lowercase() {
                let end = raw[pos..]
                    .iter()
                    .position(|&b| b == 0)
                    .map_or(raw.len(), |r| pos + r);
                handle_field(kind, &raw[pos..end], &mut phonetic, &mut parts);
                pos = (end + 1).min(raw.len());
            } else if kind.is_ascii_uppercase() {
                if pos + 4 > raw.len() {
                    break;
                }
                let len = u32::from_be_bytes([raw[pos], raw[pos + 1], raw[pos + 2], raw[pos + 3]])
                    as usize;
                pos += 4;
                let end = pos.saturating_add(len).min(raw.len());
                pos = end;
            } else {
                break;
            }
        }
    }

    let definition = parts.join("\n").trim().to_string();
    if definition.is_empty() {
        None
    } else {
        Some((phonetic, definition))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;
    use tempfile::TempDir;

    #[test]
    fn loads_tsv_glossary_with_inflection_and_suggestions() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("sample.tsv");
        fs::write(
            &path,
            "# comment\nrun\t/rʌn/\tv. 跑；运行\\nn. 跑步\nbook\t/bʊk/\tn. 书籍\nbookmark\tn. 书签\n",
        )
        .unwrap();

        let dict = load_local_dictionary(&path).unwrap();
        assert_eq!(dict.info().format, DictionaryFormat::Tsv);
        assert_eq!(dict.info().entry_count, 3);

        let exact = dict.lookup("“Run!”");
        assert_eq!(exact.entries.len(), 1);
        assert_eq!(exact.entries[0].phonetic.as_deref(), Some("/rʌn/"));
        assert!(exact.entries[0].definition.contains('\n'));

        let inflected = dict.lookup("running");
        assert_eq!(inflected.entries.len(), 1);
        assert_eq!(inflected.entries[0].word, "run");

        let books = dict.lookup("books");
        assert_eq!(books.entries.len(), 1);
        assert_eq!(books.entries[0].word, "book");

        let miss = dict.lookup("bo");
        assert!(miss.entries.is_empty());
        assert_eq!(miss.suggestions, vec!["book", "bookmark"]);
    }

    #[test]
    fn loads_json_object_and_array_glossaries() {
        let temp = TempDir::new().unwrap();
        let obj_path = temp.path().join("obj.json");
        fs::write(&obj_path, r#"{"Reed":"芦苇；留白阅读器","paper":"纸张"}"#).unwrap();
        let d1 = load_local_dictionary(&obj_path).unwrap();
        assert_eq!(d1.lookup("reed").entries[0].definition, "芦苇；留白阅读器");

        let arr_path = temp.path().join("arr.json");
        fs::write(
            &arr_path,
            r#"[{"word":"Serene","phonetic":"/səˈriːn/","definition":"宁静的"}]"#,
        )
        .unwrap();
        let d2 = load_local_dictionary(&arr_path).unwrap();
        let res = d2.lookup("serene");
        assert_eq!(res.entries[0].phonetic.as_deref(), Some("/səˈriːn/"));
        assert_eq!(res.entries[0].definition, "宁静的");
    }

    #[test]
    fn loads_stardict_plain_and_dictzip_and_strips_html() {
        let temp = TempDir::new().unwrap();
        let entry1 = b"/k\xc9\x91\xcb\x90m/\0<b>calm</b><br/>adj. \xe5\xae\x89\xe9\x9d\x99\xe7\x9a\x84 &amp; \xe5\x85\x8b\xe5\x88\xb6";
        let entry2 = b"/ri\xcb\x90d/\0<script>bad()</script><p>reed: \xe8\x8a\xa6\xe8\x8b\x87</p>";

        let mut plain_dict = Vec::new();
        let off1 = 0u32;
        plain_dict.extend_from_slice(entry1);
        let len1 = entry1.len() as u32;
        let off2 = plain_dict.len() as u32;
        plain_dict.extend_from_slice(entry2);
        let len2 = entry2.len() as u32;

        let mut idx = Vec::new();
        idx.extend_from_slice(b"calm\0");
        idx.extend_from_slice(&off1.to_be_bytes());
        idx.extend_from_slice(&len1.to_be_bytes());
        idx.extend_from_slice(b"reed\0");
        idx.extend_from_slice(&off2.to_be_bytes());
        idx.extend_from_slice(&len2.to_be_bytes());

        let ifo = format!(
            "StarDict's dict ifo file\nversion=2.4.2\nwordcount=2\nidxfilesize={}\nbookname=TestDict\nsametypesequence=th\n",
            idx.len()
        );
        let ifo_path = temp.path().join("test.ifo");
        fs::write(&ifo_path, &ifo).unwrap();
        fs::write(temp.path().join("test.idx"), &idx).unwrap();
        fs::write(temp.path().join("test.dict"), &plain_dict).unwrap();

        let d_plain = load_local_dictionary(&ifo_path).unwrap();
        assert_eq!(d_plain.info().name, "TestDict");
        let r1 = d_plain.lookup("calm");
        assert_eq!(r1.entries.len(), 1);
        assert!(r1.entries[0].definition.contains("安静的 & 克制"));
        assert!(!r1.entries[0].definition.contains("<b>"));
        let r2 = d_plain.lookup("reed");
        assert!(!r2.entries[0].definition.contains("<script>"));
        assert!(r2.entries[0].definition.contains("reed: 芦苇"));

        // Build a real RFC 1952 dictzip (.dict.dz) with RA chunk table
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&plain_dict).unwrap();
        let deflated = enc.finish().unwrap();
        let chunk_len = 1024u16;
        let mut ra = Vec::new();
        ra.extend_from_slice(&1u16.to_le_bytes()); // ver = 1
        ra.extend_from_slice(&chunk_len.to_le_bytes());
        ra.extend_from_slice(&1u16.to_le_bytes()); // chcnt = 1
        ra.extend_from_slice(&(deflated.len() as u16).to_le_bytes());
        let mut fextra = Vec::new();
        fextra.extend_from_slice(b"RA");
        fextra.extend_from_slice(&(ra.len() as u16).to_le_bytes());
        fextra.extend_from_slice(&ra);

        let mut dz = Vec::new();
        dz.extend_from_slice(&[0x1F, 0x8B, 0x08, 0x04, 0, 0, 0, 0, 0, 0]);
        dz.extend_from_slice(&(fextra.len() as u16).to_le_bytes());
        dz.extend_from_slice(&fextra);
        dz.extend_from_slice(&deflated);
        dz.extend_from_slice(&[0u8; 8]); // dummy trailer (unused by random-access chunk reader)

        fs::remove_file(temp.path().join("test.dict")).unwrap();
        fs::write(temp.path().join("test.dict.dz"), &dz).unwrap();
        let d_dz = load_local_dictionary(&ifo_path).unwrap();
        let rz = d_dz.lookup("calm");
        assert_eq!(rz.entries.len(), 1);
        assert!(rz.entries[0].definition.contains("安静的 & 克制"));
        let dz_key = dictionary_cache_key(&ifo_path).unwrap();
        assert_eq!(dz_key.sources.len(), 3);
        assert!(dz_key.sources[2]
            .canonical_path
            .to_string_lossy()
            .ends_with(".dict.dz"));
        d_dz.revalidate_sources().unwrap();
    }

    fn write_mini_stardict(dir: &Path, stem: &str) -> PathBuf {
        let entry = b"<b>calm</b>";
        let mut idx = Vec::new();
        idx.extend_from_slice(b"calm\0");
        idx.extend_from_slice(&0u32.to_be_bytes());
        idx.extend_from_slice(&(entry.len() as u32).to_be_bytes());
        let ifo = format!(
            "StarDict's dict ifo file\nversion=2.4.2\nwordcount=1\nidxfilesize={}\nbookname=Mini\nsametypesequence=h\n",
            idx.len()
        );
        let ifo_path = dir.join(format!("{stem}.ifo"));
        fs::write(&ifo_path, ifo).unwrap();
        fs::write(dir.join(format!("{stem}.idx")), &idx).unwrap();
        fs::write(dir.join(format!("{stem}.dict")), entry).unwrap();
        ifo_path
    }

    #[test]
    fn english_inflection_candidates_never_panic_on_multibyte_suffixes() {
        // "盛" is E7 9B 9B: the trailing bytes are equal, so the old byte-slicing code
        // (`&base[..base.len() - 1]`) cut a UTF-8 char in half and panicked.
        assert!(english_inflection_candidates("盛ed").is_empty());
        assert!(english_inflection_candidates("a盛ed").is_empty());
        assert!(english_inflection_candidates("感es").is_empty());
        assert!(english_inflection_candidates("😀ing").is_empty());
        // Possessive stripping still runs before the ASCII-only suffix rules.
        assert_eq!(
            english_inflection_candidates("盛's"),
            vec!["盛".to_string()]
        );
        // ASCII inflection behaviour is unchanged.
        let running = english_inflection_candidates("running");
        assert!(running.contains(&"run".to_string()));
        assert!(running.contains(&"runn".to_string()));
        assert!(running.contains(&"runne".to_string()));
        assert!(english_inflection_candidates("books").contains(&"book".to_string()));
        assert!(english_inflection_candidates("cities").contains(&"city".to_string()));

        let temp = TempDir::new().unwrap();
        let path = temp.path().join("mixed.tsv");
        fs::write(&path, "盛\tshèng\nrun\tv. 跑\n").unwrap();
        let dict = load_local_dictionary(&path).unwrap();
        let res = dict.lookup("盛ed");
        assert!(res.entries.is_empty());
        assert_eq!(res.query, "盛ed");
        assert!(dict.lookup("a盛ed").entries.is_empty());
        assert_eq!(dict.lookup("running").entries.len(), 1);
    }

    #[test]
    fn strips_script_style_and_preserves_unterminated_markup() {
        assert_eq!(
            strip_markup_to_plain_text("<script>alert('x')</script><p>safe</p>"),
            "safe"
        );
        assert_eq!(
            strip_markup_to_plain_text("<style>.a{color:red}</style>word"),
            "word"
        );
        assert_eq!(
            strip_markup_to_plain_text("<SCRIPT type=\"x\">bad()</SCRIPT>ok"),
            "ok"
        );
        assert_eq!(
            strip_markup_to_plain_text("a<script>var s = \"</p>\";</script>b"),
            "ab"
        );
        // Unterminated `<` at EOF is kept as literal text instead of being swallowed.
        assert_eq!(strip_markup_to_plain_text("term <b"), "term <b");
        assert_eq!(strip_markup_to_plain_text("x <span class"), "x <span class");
        // `<` that does not open a tag is ordinary text.
        assert_eq!(
            strip_markup_to_plain_text("1 < 2 and 3 > 2"),
            "1 < 2 and 3 > 2"
        );
        // Comments are dropped without leaking their body.
        assert_eq!(strip_markup_to_plain_text("a<!-- secret -->b"), "ab");
        // Entity decoding still applies to kept text.
        assert_eq!(strip_markup_to_plain_text("<b>a &amp; b</b> <"), "a & b <");
    }

    #[test]
    fn cache_key_covers_companions_and_revalidates_all_sources() {
        let temp = TempDir::new().unwrap();
        let ifo_path = write_mini_stardict(temp.path(), "mini");
        let key = dictionary_cache_key(&ifo_path).unwrap();
        assert!(key.canonical_ifo.is_absolute());
        assert_eq!(
            key.canonical_ifo.file_name().unwrap().to_string_lossy(),
            "mini.ifo"
        );
        assert_eq!(key.sources.len(), 3);
        let names: Vec<String> = key
            .sources
            .iter()
            .map(|s| {
                s.canonical_path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, vec!["mini.ifo", "mini.idx", "mini.dict"]);
        for stamp in &key.sources {
            assert_eq!(
                stamp.size_bytes,
                fs::metadata(&stamp.canonical_path).unwrap().len()
            );
            assert!(stamp.modified.is_some());
        }

        let dict = load_local_dictionary(&ifo_path).unwrap();
        assert_eq!(dict.lookup("calm").entries.len(), 1);
        dict.revalidate_sources().unwrap();

        // Changing companion `.dict` invalidates the cache key and loaded stamps, and lookup
        // refuses to serve bytes from the changed file.
        let dict_path = temp.path().join("mini.dict");
        fs::write(&dict_path, b"<b>calm</b> changed").unwrap();
        let key_after_dict = dictionary_cache_key(&ifo_path).unwrap();
        assert_ne!(key, key_after_dict);
        assert!(dict.revalidate_sources().is_err());
        assert!(dict.lookup("calm").entries.is_empty());

        // A fresh load validates again and matches the new key.
        let dict2 = load_local_dictionary(&ifo_path).unwrap();
        assert_eq!(dict2.lookup("calm").entries.len(), 1);
        dict2.revalidate_sources().unwrap();

        // Changing `.idx` invalidates too.
        let original_idx = fs::read(temp.path().join("mini.idx")).unwrap();
        fs::write(temp.path().join("mini.idx"), b"changed").unwrap();
        assert!(dict2.revalidate_sources().is_err());
        assert_ne!(dictionary_cache_key(&ifo_path).unwrap(), key_after_dict);

        // Changing `.ifo` invalidates too.
        fs::write(temp.path().join("mini.idx"), &original_idx).unwrap();
        let dict3 = load_local_dictionary(&ifo_path).unwrap();
        dict3.revalidate_sources().unwrap();
        let ifo_text = fs::read_to_string(&ifo_path).unwrap();
        fs::write(&ifo_path, format!("{ifo_text}\n# touched\n")).unwrap();
        assert!(dict3.revalidate_sources().is_err());
        assert_ne!(
            dictionary_cache_key(&ifo_path).unwrap().sources[0],
            key_after_dict.sources[0]
        );
    }

    #[test]
    fn glossary_cache_key_has_single_source_and_rejects_bad_paths() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("g.tsv");
        fs::write(&path, "run\tv. 跑\n").unwrap();
        let key = dictionary_cache_key(&path).unwrap();
        assert_eq!(key.sources.len(), 1);
        assert_eq!(key.sources[0].canonical_path, key.canonical_ifo);
        let dict = load_local_dictionary(&path).unwrap();
        dict.revalidate_sources().unwrap();
        fs::write(&path, "run\tv. 跑；运行\n").unwrap();
        assert_ne!(dictionary_cache_key(&path).unwrap(), key);
        assert!(dict.revalidate_sources().is_err());

        // Missing files, unsupported extensions, and `..` traversal all fail without panicking.
        let missing = temp.path().join("missing.tsv");
        assert!(matches!(
            dictionary_cache_key(&missing),
            Err(CoreError::NotFound(_))
        ));
        let bad_ext = temp.path().join("x.bin");
        fs::write(&bad_ext, b"x").unwrap();
        assert!(matches!(
            dictionary_cache_key(&bad_ext),
            Err(CoreError::InvalidPath(_))
        ));
        let traversal = temp.path().join("nested").join("..").join("g.tsv");
        assert!(matches!(
            dictionary_cache_key(&traversal),
            Err(CoreError::InvalidPath(_))
        ));
        let missing_ancestor = temp.path().join("nope").join("sub").join("x.tsv");
        assert!(matches!(
            dictionary_cache_key(&missing_ancestor),
            Err(CoreError::NotFound(_))
        ));
    }

    #[test]
    fn rejects_unc_device_and_directory_targets() {
        let unc = Path::new(r"\\server\share\dict\test.ifo");
        assert!(matches!(
            dictionary_cache_key(unc),
            Err(CoreError::OutOfScope(_))
        ));
        assert!(matches!(
            load_local_dictionary(unc),
            Err(CoreError::OutOfScope(_))
        ));
        let device = Path::new(r"\\.\C:\dict\test.ifo");
        assert!(matches!(
            dictionary_cache_key(device),
            Err(CoreError::OutOfScope(_))
        ));

        let temp = TempDir::new().unwrap();
        let dir_target = temp.path().join("folder.tsv");
        fs::create_dir_all(&dir_target).unwrap();
        assert!(matches!(
            dictionary_cache_key(&dir_target),
            Err(CoreError::OutOfScope(_))
        ));
        assert!(matches!(
            load_local_dictionary(&dir_target),
            Err(CoreError::OutOfScope(_))
        ));
    }

    #[cfg(windows)]
    #[test]
    fn rejects_junction_ancestors_and_symlink_leaves() {
        let temp = TempDir::new().unwrap();
        let real = temp.path().join("real");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("d.tsv"), "run\tv. 跑\n").unwrap();
        let link = temp.path().join("link");
        let created = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if created && link.exists() {
            let via_link = link.join("d.tsv");
            assert!(matches!(
                load_local_dictionary(&via_link),
                Err(CoreError::OutOfScope(_))
            ));
            assert!(matches!(
                dictionary_cache_key(&via_link),
                Err(CoreError::OutOfScope(_))
            ));
            // Also verify the other companions are unreachable through a junction ancestor.
            let ifo_via_link = link.join("mini.ifo");
            assert!(matches!(
                dictionary_cache_key(&ifo_via_link),
                Err(CoreError::OutOfScope(_))
            ));
            let _ = fs::remove_dir(&link);
        }

        let target = temp.path().join("target.tsv");
        fs::write(&target, "a\tb\n").unwrap();
        let sym = temp.path().join("sym.tsv");
        if std::os::windows::fs::symlink_file(&target, &sym).is_ok() {
            assert!(matches!(
                load_local_dictionary(&sym),
                Err(CoreError::OutOfScope(_))
            ));
            assert!(matches!(
                dictionary_cache_key(&sym),
                Err(CoreError::OutOfScope(_))
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_ancestors_and_leaves() {
        use std::os::unix::fs::symlink;
        let temp = TempDir::new().unwrap();
        let real = temp.path().join("real");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("d.tsv"), "run\tv. 跑\n").unwrap();
        let dir_link = temp.path().join("link");
        symlink(&real, &dir_link).unwrap();
        assert!(matches!(
            load_local_dictionary(&dir_link.join("d.tsv")),
            Err(CoreError::OutOfScope(_))
        ));
        assert!(matches!(
            dictionary_cache_key(&dir_link.join("d.tsv")),
            Err(CoreError::OutOfScope(_))
        ));
        let file_link = temp.path().join("file.tsv");
        symlink(real.join("d.tsv"), &file_link).unwrap();
        assert!(matches!(
            load_local_dictionary(&file_link),
            Err(CoreError::OutOfScope(_))
        ));
    }

    #[test]
    fn extract_stardict_zip_valid_and_rejects_traversal() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let make_zip = |files: &[(&str, &[u8])]| -> Vec<u8> {
            let mut cursor = std::io::Cursor::new(Vec::new());
            {
                let mut w = ZipWriter::new(&mut cursor);
                let opts =
                    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
                for (name, data) in files {
                    w.start_file(*name, opts).unwrap();
                    w.write_all(data).unwrap();
                }
                w.finish().unwrap();
            }
            cursor.into_inner()
        };

        let dict_data = b"a test word";
        let mut idx_data = Vec::new();
        idx_data.extend_from_slice(b"reed\0");
        idx_data.extend_from_slice(&0u32.to_be_bytes());
        idx_data.extend_from_slice(&(dict_data.len() as u32).to_be_bytes());
        let ifo = format!(
            "StarDict's dict ifo file\nversion=2.4.2\nbookname=Mini\nwordcount=1\nidxfilesize={}\nsametypesequence=m\n",
            idx_data.len()
        );

        let valid_zip = make_zip(&[
            ("mini/mini.ifo", ifo.as_bytes()),
            ("mini/mini.idx", &idx_data),
            ("mini/mini.dict", dict_data),
        ]);
        let temp = TempDir::new().unwrap();
        let ifo_path = extract_stardict_zip_into_dir(&valid_zip, &temp.path().join("sd")).unwrap();
        let loaded = load_local_dictionary(&ifo_path).unwrap();
        let res = loaded.lookup("reed");
        assert_eq!(res.entries.len(), 1);
        assert!(res.entries[0].definition.contains("test word"));

        let before = fs::read(&ifo_path).unwrap();
        let clash = make_zip(&[("new.idx", &idx_data), ("mini.ifo", b"replacement")]);
        assert!(extract_stardict_zip_into_dir(&clash, &temp.path().join("sd")).is_err());
        assert_eq!(fs::read(&ifo_path).unwrap(), before);
        assert!(!temp.path().join("sd/new.idx").exists());
        for name in [
            "misleading\u{202e}.ifo",
            "name\u{2067}.ifo",
            "LPT¹.ifo",
            "CONOUT$.ifo",
        ] {
            let unsafe_name = make_zip(&[(name, ifo.as_bytes())]);
            assert!(
                extract_stardict_zip_into_dir(&unsafe_name, &temp.path().join("unsafe")).is_err()
            );
        }
        let bad_zip = make_zip(&[("../evil.ifo", ifo.as_bytes())]);
        assert!(extract_stardict_zip_into_dir(&bad_zip, &temp.path().join("bad")).is_err());

        let no_ifo_zip = make_zip(&[("mini/mini.dict", dict_data)]);
        assert!(extract_stardict_zip_into_dir(&no_ifo_zip, &temp.path().join("noifo")).is_err());

        let reserved_zip = make_zip(&[("mini/CON.ifo", ifo.as_bytes())]);
        assert!(
            extract_stardict_zip_into_dir(&reserved_zip, &temp.path().join("reserved")).is_err()
        );
    }
}
