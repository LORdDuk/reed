use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::format::{is_markdown_file, is_supported_document_file};
use crate::markdown::extract_frontmatter_aliases;
use crate::workspace::{
    canonicalize_local_path, has_url_scheme, is_unc_path, normalize_display_path, path_compare_key,
    path_lookup_key, paths_equal, percent_decode_str, reject_symlink_components_under,
    strip_prefix_components, WorkspaceKind, WorkspaceNode, WorkspaceScope, WorkspaceSnapshot,
    MAX_DOCUMENT_BYTES,
};

pub const MAX_BACKLINK_SCAN_FILES: usize = 1_500;
pub const MAX_BACKLINK_SCAN_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_BACKLINK_ITEMS: usize = 200;
pub const MAX_BACKLINKS_PER_FILE: usize = 3;
pub const MAX_SNIPPET_CHARS: usize = 140;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WikilinkPreview {
    pub target_path: String,
    pub title: String,
    pub file_name: String,
    pub excerpt: String,
    pub fragment: Option<String>,
    pub block_id: Option<String>,
    pub format: String,
}

fn strip_leading_frontmatter(source: &str) -> (Option<String>, &str) {
    let trimmed = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut lines = trimmed.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return (None, trimmed);
    };
    if first.trim() != "---" {
        return (None, trimmed);
    }
    let mut offset = first.len();
    let mut title = None;
    for line in lines {
        offset += line.len();
        let t = line.trim();
        if t == "---" || t == "..." {
            return (title, &trimmed[offset..]);
        }
        if title.is_none() {
            if let Some(rest) = t.strip_prefix("title:") {
                let cleaned = rest.trim().trim_matches('"').trim_matches('\'').trim();
                if !cleaned.is_empty() {
                    title = Some(cleaned.to_string());
                }
            }
        }
    }
    (None, trimmed)
}

fn clean_inline_markdown_for_preview(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        // Image ![alt](url) -> [图片]
        if chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '[' {
            if let Some(close_br) = chars[i + 2..].iter().position(|&c| c == ']') {
                let after_br = i + 2 + close_br + 1;
                if after_br < chars.len() && chars[after_br] == '(' {
                    if let Some(close_p) = chars[after_br + 1..].iter().position(|&c| c == ')') {
                        out.push_str("[图片]");
                        i = after_br + 1 + close_p + 1;
                        continue;
                    }
                }
            }
        }
        // Wikilink [[target|alias]] or [[target]]
        if chars[i] == '[' && i + 1 < chars.len() && chars[i + 1] == '[' {
            if let Some(close) = (i + 2..chars.len().saturating_sub(1))
                .find(|&j| chars[j] == ']' && chars[j + 1] == ']')
            {
                let inner: String = chars[i + 2..close].iter().collect();
                let label = inner
                    .split_once('|')
                    .map(|(_, alias)| alias)
                    .unwrap_or(&inner);
                out.push_str(label.trim());
                i = close + 2;
                continue;
            }
        }
        // Markdown link [label](url) -> label
        if chars[i] == '[' {
            if let Some(close_br) = chars[i + 1..].iter().position(|&c| c == ']') {
                let after_br = i + 1 + close_br + 1;
                if after_br < chars.len() && chars[after_br] == '(' {
                    if let Some(close_p) = chars[after_br + 1..].iter().position(|&c| c == ')') {
                        let label: String = chars[i + 1..i + 1 + close_br].iter().collect();
                        out.push_str(&label);
                        i = after_br + 1 + close_p + 1;
                        continue;
                    }
                }
            }
        }
        // Strip inline backticks and bold markers
        if chars[i] == '`' {
            i += 1;
            continue;
        }
        if (chars[i] == '*' || chars[i] == '_') && i + 1 < chars.len() && chars[i + 1] == chars[i] {
            i += 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out.trim().to_string()
}

fn normalize_heading_match_key(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_' || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
}

fn strip_trailing_block_id(line: &str, block_id: &str) -> Option<String> {
    let trimmed = line.trim_end();
    let needle = format!("^{block_id}");
    if !trimmed.ends_with(&needle) {
        return None;
    }
    let before = &trimmed[..trimmed.len() - needle.len()];
    if before.is_empty() || before.ends_with(char::is_whitespace) {
        return Some(before.trim_end().to_string());
    }
    None
}

fn parse_md_heading(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let level = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = trimmed.get(level..)?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some((level, rest.trim()))
}

fn truncate_chars_with_ellipsis(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let end = text
        .char_indices()
        .nth(max_chars.saturating_sub(1))
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    format!("{}…", text[..end].trim_end())
}

pub fn extract_markdown_title_hint(source: &str) -> Option<String> {
    let (fm_title, body) = strip_leading_frontmatter(source);
    if fm_title.is_some() {
        return fm_title;
    }
    for line in body.lines() {
        if let Some((1, text)) = parse_md_heading(line) {
            let cleaned = clean_inline_markdown_for_preview(text);
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
    }
    None
}

pub fn extract_markdown_preview_excerpt(
    source: &str,
    fragment: Option<&str>,
    block_id: Option<&str>,
    max_chars: usize,
) -> String {
    let (_, body) = strip_leading_frontmatter(source);
    let lines: Vec<&str> = body.lines().collect();
    let mut collected: Vec<String> = Vec::new();

    if let Some(bid) = block_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(hit_idx) = lines
            .iter()
            .position(|l| strip_trailing_block_id(l, bid).is_some())
        {
            if let Some(stripped) = strip_trailing_block_id(lines[hit_idx], bid) {
                let cleaned = clean_inline_markdown_for_preview(&stripped);
                if !cleaned.is_empty() {
                    collected.push(cleaned);
                }
            }
            let mut extra = 0usize;
            for line in &lines[hit_idx + 1..] {
                let t = line.trim();
                if t.is_empty() || parse_md_heading(t).is_some() {
                    if extra > 0 {
                        break;
                    }
                    continue;
                }
                let cleaned = clean_inline_markdown_for_preview(t);
                if !cleaned.is_empty() {
                    collected.push(cleaned);
                    extra += 1;
                    if extra >= 2 {
                        break;
                    }
                }
            }
        }
    }

    if collected.is_empty() {
        if let Some(frag) = fragment.map(str::trim).filter(|s| !s.is_empty()) {
            let frag_lower = frag.to_lowercase();
            let frag_slug = normalize_heading_match_key(frag);
            if let Some((h_idx, (h_level, _))) = lines.iter().enumerate().find_map(|(i, l)| {
                let (lvl, text) = parse_md_heading(l)?;
                let text_clean = clean_inline_markdown_for_preview(text);
                let matched = text_clean.to_lowercase() == frag_lower
                    || (!frag_slug.is_empty()
                        && normalize_heading_match_key(&text_clean) == frag_slug);
                if matched {
                    Some((i, (lvl, text)))
                } else {
                    None
                }
            }) {
                for line in &lines[h_idx + 1..] {
                    if let Some((lvl, _)) = parse_md_heading(line) {
                        if lvl <= h_level {
                            break;
                        }
                    }
                    let t = line.trim();
                    if t.is_empty() || t.starts_with("```") {
                        continue;
                    }
                    let cleaned = clean_inline_markdown_for_preview(t);
                    if !cleaned.is_empty() {
                        collected.push(cleaned);
                    }
                    if collected.iter().map(|s| s.len()).sum::<usize>()
                        > max_chars.saturating_mul(2)
                    {
                        break;
                    }
                }
            }
        }
    }

    if collected.is_empty() {
        for line in &lines {
            let t = line.trim();
            if t.is_empty() || t.starts_with("```") {
                continue;
            }
            if let Some((_, text)) = parse_md_heading(t) {
                if collected.is_empty() {
                    let cleaned = clean_inline_markdown_for_preview(text);
                    if !cleaned.is_empty() {
                        collected.push(cleaned);
                    }
                }
                continue;
            }
            let cleaned = clean_inline_markdown_for_preview(t);
            if !cleaned.is_empty() {
                collected.push(cleaned);
            }
            if collected.iter().map(|s| s.len()).sum::<usize>() > max_chars.saturating_mul(2) {
                break;
            }
        }
    }

    let joined = collected.join("\n");
    truncate_chars_with_ellipsis(joined.trim(), max_chars)
}

const MAX_ALIAS_CACHE_ENTRIES: usize = 4_000;
const MAX_LINKS_CACHE_ENTRIES: usize = 2_000;
const MAX_LINKS_CACHE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[allow(dead_code)]
enum BacklinkFileIdentity {
    Unix {
        dev: u64,
        ino: u64,
        ctime: i64,
        ctime_nsec: i64,
    },
    Windows {
        volume_serial: u32,
        file_index: u64,
        change_time: i64,
    },
    Fallback {
        created: Option<SystemTime>,
    },
}

fn backlink_file_identity(file: &fs::File) -> Option<BacklinkFileIdentity> {
    let meta = file.metadata().ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        return Some(BacklinkFileIdentity::Unix {
            dev: meta.dev(),
            ino: meta.ino(),
            ctime: meta.ctime(),
            ctime_nsec: meta.ctime_nsec(),
        });
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
            BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO,
        };
        let mut info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
        let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
        if ok != 0 {
            let mut basic = unsafe { std::mem::zeroed::<FILE_BASIC_INFO>() };
            let basic_ok = unsafe {
                GetFileInformationByHandleEx(
                    file.as_raw_handle(),
                    FileBasicInfo,
                    (&mut basic as *mut FILE_BASIC_INFO).cast(),
                    std::mem::size_of::<FILE_BASIC_INFO>() as u32,
                )
            };
            let change_time = if basic_ok != 0 { basic.ChangeTime } else { 0 };
            return Some(BacklinkFileIdentity::Windows {
                volume_serial: info.dwVolumeSerialNumber,
                file_index: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
                change_time,
            });
        }
    }
    #[cfg(not(unix))]
    {
        Some(BacklinkFileIdentity::Fallback {
            created: meta.created().ok(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct AliasCacheKey {
    path_key: String,
    size: u64,
    modified: Option<SystemTime>,
    identity: BacklinkFileIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct LinksCacheKey {
    path_key: String,
    size: u64,
    modified: Option<SystemTime>,
    identity: BacklinkFileIdentity,
}

#[derive(Debug, Clone)]
struct CachedLinkLine {
    line: usize,
    snippet: String,
    wikilink_paths: Vec<String>,
    relative_dests: Vec<String>,
}

#[derive(Debug, Clone)]
struct CachedMarkdownLinks {
    byte_len: u64,
    valid_utf8: bool,
    title: String,
    lines: Vec<CachedLinkLine>,
    approx_bytes: usize,
}

#[derive(Debug, Default)]
struct BacklinksCache {
    aliases: HashMap<AliasCacheKey, Vec<String>>,
    alias_order: VecDeque<AliasCacheKey>,
    links: HashMap<LinksCacheKey, Arc<CachedMarkdownLinks>>,
    links_order: VecDeque<LinksCacheKey>,
    links_bytes: usize,
}

impl BacklinksCache {
    fn get_aliases(&mut self, key: &AliasCacheKey) -> Option<Vec<String>> {
        let found = self.aliases.get(key)?.clone();
        if let Some(pos) = self.alias_order.iter().position(|k| k == key) {
            self.alias_order.remove(pos);
        }
        self.alias_order.push_back(key.clone());
        Some(found)
    }

    fn insert_aliases(&mut self, key: AliasCacheKey, aliases: Vec<String>) {
        if self.aliases.contains_key(&key) {
            if let Some(pos) = self.alias_order.iter().position(|k| k == &key) {
                self.alias_order.remove(pos);
            }
        }
        while self.aliases.len() >= MAX_ALIAS_CACHE_ENTRIES && !self.alias_order.is_empty() {
            if let Some(oldest) = self.alias_order.pop_front() {
                self.aliases.remove(&oldest);
            }
        }
        self.alias_order.push_back(key.clone());
        self.aliases.insert(key, aliases);
    }

    fn get_links(&mut self, key: &LinksCacheKey) -> Option<Arc<CachedMarkdownLinks>> {
        let found = self.links.get(key).cloned()?;
        if let Some(pos) = self.links_order.iter().position(|k| k == key) {
            self.links_order.remove(pos);
        }
        self.links_order.push_back(key.clone());
        Some(found)
    }

    fn insert_links(&mut self, key: LinksCacheKey, entry: Arc<CachedMarkdownLinks>) {
        if entry.approx_bytes > MAX_LINKS_CACHE_BYTES / 4 {
            return;
        }
        if let Some(prev) = self.links.remove(&key) {
            self.links_bytes = self.links_bytes.saturating_sub(prev.approx_bytes);
            if let Some(pos) = self.links_order.iter().position(|k| k == &key) {
                self.links_order.remove(pos);
            }
        }
        while (self.links.len() >= MAX_LINKS_CACHE_ENTRIES
            || self.links_bytes.saturating_add(entry.approx_bytes) > MAX_LINKS_CACHE_BYTES)
            && !self.links_order.is_empty()
        {
            if let Some(oldest) = self.links_order.pop_front() {
                if let Some(evicted) = self.links.remove(&oldest) {
                    self.links_bytes = self.links_bytes.saturating_sub(evicted.approx_bytes);
                }
            }
        }
        self.links_bytes = self.links_bytes.saturating_add(entry.approx_bytes);
        self.links_order.push_back(key.clone());
        self.links.insert(key, entry);
    }
}

static BACKLINKS_CACHE: OnceLock<Mutex<BacklinksCache>> = OnceLock::new();

fn backlinks_cache() -> &'static Mutex<BacklinksCache> {
    BACKLINKS_CACHE.get_or_init(|| Mutex::new(BacklinksCache::default()))
}

/// Clear the process-wide incremental backlinks and alias cache.
pub fn clear_backlinks_cache() {
    let mut guard = backlinks_cache()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    guard.aliases.clear();
    guard.alias_order.clear();
    guard.links.clear();
    guard.links_order.clear();
    guard.links_bytes = 0;
}

/// Return `(alias_entries, link_entries)` currently held in the backlinks incremental cache.
pub fn backlinks_cache_stats() -> (usize, usize) {
    let guard = backlinks_cache()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    (guard.aliases.len(), guard.links.len())
}

/// Open and verify a canonical file handle ONCE, returning its cache key and open handle
/// so cache misses reuse the exact same verified handle without re-canonicalizing/re-opening.
fn open_verified_backlink_handle(
    path: &Path,
    max_bytes: u64,
) -> Option<(fs::File, fs::Metadata, PathBuf, LinksCacheKey)> {
    let canonical_before = canonicalize_local_path(path).ok()?;
    if !paths_equal(&canonical_before, path) {
        return None;
    }
    let sym_meta = fs::symlink_metadata(path).ok()?;
    if crate::workspace::is_reparse_or_symlink(&sym_meta) || !sym_meta.is_file() {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let opened = file.metadata().ok()?;
    if !opened.is_file() || opened.len() > max_bytes {
        return None;
    }
    let canonical_after = canonicalize_local_path(path).ok()?;
    if !paths_equal(&canonical_after, path) {
        return None;
    }
    let path_file_after = fs::File::open(path).ok()?;
    if !same_file_identity(&file, &path_file_after) {
        return None;
    }
    let identity = backlink_file_identity(&file)?;
    let key = LinksCacheKey {
        path_key: path_compare_key(&normalize_display_path(&canonical_after)),
        size: opened.len(),
        modified: opened.modified().ok(),
        identity,
    };
    Some((file, opened, canonical_after, key))
}

fn read_verified_backlink_bytes(
    mut file: fs::File,
    opened: fs::Metadata,
    path: &Path,
    max_bytes: u64,
) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(opened.len().min(1024 * 1024) as usize);
    (&mut file)
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > max_bytes {
        return None;
    }
    let after_read = file.metadata().ok()?;
    let canonical_after_read = canonicalize_local_path(path).ok()?;
    let path_file_after_read = fs::File::open(path).ok()?;
    if !paths_equal(&canonical_after_read, path)
        || !same_file_identity(&file, &path_file_after_read)
        || opened.len() != after_read.len()
        || opened.modified().ok() != after_read.modified().ok()
    {
        return None;
    }
    Some(bytes)
}

#[cfg(unix)]
fn same_file_identity(left: &fs::File, right: &fs::File) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (left.metadata(), right.metadata()) {
        (Ok(left), Ok(right)) => left.dev() == right.dev() && left.ino() == right.ino(),
        _ => false,
    }
}

#[cfg(windows)]
fn same_file_identity(left: &fs::File, right: &fs::File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut left_info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    let mut right_info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    let left_ok = unsafe { GetFileInformationByHandle(left.as_raw_handle(), &mut left_info) };
    let right_ok = unsafe { GetFileInformationByHandle(right.as_raw_handle(), &mut right_info) };
    left_ok != 0
        && right_ok != 0
        && left_info.dwVolumeSerialNumber == right_info.dwVolumeSerialNumber
        && left_info.nFileIndexHigh == right_info.nFileIndexHigh
        && left_info.nFileIndexLow == right_info.nFileIndexLow
}

#[cfg(not(any(unix, windows)))]
fn same_file_identity(left: &fs::File, right: &fs::File) -> bool {
    match (left.metadata(), right.metadata()) {
        (Ok(left), Ok(right)) => {
            left.is_file()
                && right.is_file()
                && left.len() == right.len()
                && left.modified().ok() == right.modified().ok()
                && left.created().ok() == right.created().ok()
        }
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BacklinkKind {
    RelativeLink,
    Wikilink,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BacklinkEntry {
    pub source_path: String,
    pub source_title: String,
    pub source_file_name: String,
    pub workspace_root: String,
    pub workspace_name: String,
    pub relative_path: String,
    pub line: usize,
    pub snippet: String,
    pub link_kind: BacklinkKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BacklinksResponse {
    pub target_path: String,
    pub items: Vec<BacklinkEntry>,
    pub searched_files: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WikilinkResolution {
    SameDocument {
        fragment: Option<String>,
        block_id: Option<String>,
    },
    InWorkspace {
        path: PathBuf,
        workspace_root: PathBuf,
        fragment: Option<String>,
        block_id: Option<String>,
    },
}

#[derive(Debug, Clone)]
struct IndexedDoc {
    path: PathBuf,
    path_key: String,
    lookup_key: String,
    file_name_lower: String,
    stem_lower: String,
    aliases_lower: Vec<String>,
    relative_posix: String,
    relative_lower: String,
    is_markdown: bool,
    ws_index: usize,
    workspace_root: PathBuf,
    workspace_name: String,
}

const MAX_ALIAS_HEAD_BYTES: u64 = 4096;

fn read_doc_aliases_lower(path: &Path) -> Vec<String> {
    if is_unc_path(path) {
        return Vec::new();
    }
    let Ok(sym_meta) = fs::symlink_metadata(path) else {
        return Vec::new();
    };
    if crate::workspace::is_reparse_or_symlink(&sym_meta) || !sym_meta.is_file() {
        return Vec::new();
    }
    let Ok(canonical) = canonicalize_local_path(path) else {
        return Vec::new();
    };
    let Ok(file) = fs::File::open(&canonical) else {
        return Vec::new();
    };
    let Ok(meta) = file.metadata() else {
        return Vec::new();
    };
    if !meta.is_file() {
        return Vec::new();
    }
    let cache_key = backlink_file_identity(&file).map(|identity| AliasCacheKey {
        path_key: path_compare_key(&normalize_display_path(&canonical)),
        size: meta.len(),
        modified: meta.modified().ok(),
        identity,
    });
    if let Some(ref key) = cache_key {
        let mut guard = backlinks_cache()
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if let Some(hit) = guard.get_aliases(key) {
            return hit;
        }
    }
    let mut buf = Vec::with_capacity(1024);
    if file
        .take(MAX_ALIAS_HEAD_BYTES)
        .read_to_end(&mut buf)
        .is_err()
    {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let aliases: Vec<String> = extract_frontmatter_aliases(&text)
        .into_iter()
        .map(|a| a.to_lowercase())
        .collect();
    if let Some(key) = cache_key {
        let mut guard = backlinks_cache()
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        guard.insert_aliases(key, aliases.clone());
    }
    aliases
}

fn is_valid_block_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    id.len() <= 64
        && first.is_ascii_alphanumeric()
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn collect_workspace_docs(
    workspaces: &[(WorkspaceScope, WorkspaceSnapshot)],
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> Option<Vec<IndexedDoc>> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (ws_index, (_scope, snap)) in workspaces.iter().enumerate() {
        let ws_root = PathBuf::from(&snap.root_path);
        let mut stack: Vec<&WorkspaceNode> = snap.tree.iter().collect();
        while let Some(node) = stack.pop() {
            if is_cancelled() {
                return None;
            }
            if node.is_dir {
                for child in &node.children {
                    stack.push(child);
                }
                continue;
            }
            let p = PathBuf::from(&node.path);
            if is_unc_path(&p) || !is_supported_document_file(&p) {
                continue;
            }
            let display_path = normalize_display_path(&p);
            let key = path_compare_key(&display_path);
            if !seen.insert(key.clone()) {
                continue;
            }
            let lookup_key = path_lookup_key(&display_path);
            let file_name_lower = p
                .file_name()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let stem_lower = p
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let relative_posix = if snap.kind == WorkspaceKind::Folder {
                strip_prefix_components(&p, &ws_root)
                    .map(|rel| normalize_display_path(&rel))
                    .unwrap_or_else(|| node.name.clone())
            } else {
                node.name.clone()
            };
            // `relative_posix` is also the display path, so on Windows it keeps the native
            // `\` separators. Lowercase a POSIX-normalized copy for the root-relative wikilink
            // lookup: `[[sub/guide]]` must match `sub\Guide.md` there too.
            let relative_lower = relative_posix.replace('\\', "/").to_lowercase();
            let is_md = is_markdown_file(&p);
            let aliases_lower = if is_md {
                read_doc_aliases_lower(&p)
            } else {
                Vec::new()
            };
            out.push(IndexedDoc {
                path: p.clone(),
                path_key: key,
                lookup_key,
                file_name_lower,
                stem_lower,
                aliases_lower,
                relative_posix,
                relative_lower,
                is_markdown: is_md,
                ws_index,
                workspace_root: ws_root.clone(),
                workspace_name: snap.display_name.clone(),
            });
        }
    }
    Some(out)
}

fn is_windows_drive_like(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn split_wikilink_raw(raw: &str) -> Result<(String, Option<String>, Option<String>), CoreError> {
    let before_pipe = raw
        .trim()
        .split_once('|')
        .map(|(left, _)| left)
        .unwrap_or(raw.trim());
    let trimmed = before_pipe.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidPath("Empty wikilink target".to_string()));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(CoreError::InvalidPath(
            "Wikilink contains control characters".to_string(),
        ));
    }
    if has_url_scheme(trimmed) || trimmed.starts_with("//") {
        return Err(CoreError::OutOfScope(trimmed.to_string()));
    }

    let (raw_path, fragment, block_id) = match trimmed.split_once('#') {
        Some((p, frag)) => {
            let decoded_frag = percent_decode_str(frag)?;
            let frag_trimmed = decoded_frag.trim();
            if frag_trimmed.is_empty() {
                (p, None, None)
            } else if let Some(raw_block) = frag_trimmed.strip_prefix('^') {
                if is_valid_block_id(raw_block) {
                    (p, None, Some(raw_block.to_string()))
                } else {
                    (p, Some(frag_trimmed.to_string()), None)
                }
            } else {
                (p, Some(frag_trimmed.to_string()), None)
            }
        }
        None => (trimmed, None, None),
    };

    let decoded_path = if raw_path.is_empty() {
        String::new()
    } else {
        percent_decode_str(raw_path)?
    };
    let clean_path = decoded_path.trim().replace('\\', "/");
    if clean_path.starts_with('/') || is_windows_drive_like(&clean_path) {
        return Err(CoreError::OutOfScope(clean_path));
    }
    if Path::new(&clean_path).components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(CoreError::OutOfScope(clean_path));
    }
    Ok((clean_path, fragment, block_id))
}

fn lexical_join_relative(base_dir: &Path, rel_posix: &str) -> Option<PathBuf> {
    let mut parts: Vec<Component<'_>> = base_dir.components().collect();
    for comp in Path::new(rel_posix).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => parts.push(Component::Normal(seg)),
            Component::ParentDir => {
                let last = parts.last()?;
                if matches!(last, Component::Normal(_)) {
                    parts.pop();
                } else {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    let mut out = PathBuf::new();
    for c in parts {
        out.push(c.as_os_str());
    }
    Some(out)
}

fn candidate_target_variants(raw_rel: &str) -> Vec<String> {
    let normalized = raw_rel.trim_start_matches("./").to_string();
    let mut variants = vec![normalized.clone()];
    if !is_supported_document_file(Path::new(&normalized)) {
        variants.push(format!("{normalized}.md"));
        variants.push(format!("{normalized}.mdx"));
    }
    variants
}

fn pick_best_doc_match<'a>(
    base_file: &Path,
    base_ws_index: Option<usize>,
    clean_path: &str,
    docs: &'a [IndexedDoc],
) -> Option<&'a IndexedDoc> {
    let variants = candidate_target_variants(clean_path);
    let variants_lower: Vec<String> = variants.iter().map(|s| s.to_lowercase()).collect();

    // 1. Relative path from base_file.parent(). Prefer an exact-case match (so case-sensitive
    //    filesystems pick the literal file first), then fall back to the case-insensitive lookup
    //    key so mixed-case relative links resolve on Linux/macOS as they do on Windows.
    if let Some(base_dir) = base_file.parent() {
        for variant in &variants {
            if let Some(joined) = lexical_join_relative(base_dir, variant) {
                let key = path_compare_key(&normalize_display_path(&joined));
                if let Some(found) = docs.iter().find(|d| d.path_key == key) {
                    return Some(found);
                }
            }
        }
        for variant in &variants_lower {
            if let Some(joined) = lexical_join_relative(base_dir, variant) {
                let key = path_lookup_key(&normalize_display_path(&joined));
                if let Some(found) = docs.iter().find(|d| d.lookup_key == key) {
                    return Some(found);
                }
            }
        }
    }

    // 2. Exact relative path from any workspace root (prefer same workspace)
    let mut ws_rel_matches: Vec<&IndexedDoc> = docs
        .iter()
        .filter(|d| variants_lower.contains(&d.relative_lower))
        .collect();
    if !ws_rel_matches.is_empty() {
        ws_rel_matches.sort_by_key(|d| {
            let same_ws = u8::from(base_ws_index != Some(d.ws_index));
            (same_ws, d.relative_lower.len(), d.relative_lower.as_str())
        });
        return ws_rel_matches.into_iter().next();
    }

    let needle_lower = clean_path.trim_start_matches("./").to_lowercase();
    let has_slash = needle_lower.contains('/');

    // 3. Exact filename match
    if !has_slash {
        let mut name_matches: Vec<&IndexedDoc> = docs
            .iter()
            .filter(|d| d.file_name_lower == needle_lower)
            .collect();
        if !name_matches.is_empty() {
            name_matches.sort_by_key(|d| {
                let same_ws = u8::from(base_ws_index != Some(d.ws_index));
                (same_ws, d.relative_lower.len(), d.relative_lower.as_str())
            });
            return name_matches.into_iter().next();
        }

        // 4. Exact stem match (prefer markdown/mdx, then same workspace, then shortest relative path)
        let mut stem_matches: Vec<&IndexedDoc> = docs
            .iter()
            .filter(|d| d.stem_lower == needle_lower)
            .collect();
        if !stem_matches.is_empty() {
            stem_matches.sort_by_key(|d| {
                let not_md = u8::from(!d.is_markdown);
                let same_ws = u8::from(base_ws_index != Some(d.ws_index));
                (
                    not_md,
                    same_ws,
                    d.relative_lower.len(),
                    d.relative_lower.as_str(),
                )
            });
            return stem_matches.into_iter().next();
        }

        // 5. Exact frontmatter alias match (case-insensitive, prefer same workspace)
        let mut alias_matches: Vec<&IndexedDoc> = docs
            .iter()
            .filter(|d| d.aliases_lower.iter().any(|a| a == &needle_lower))
            .collect();
        if !alias_matches.is_empty() {
            alias_matches.sort_by_key(|d| {
                let not_md = u8::from(!d.is_markdown);
                let same_ws = u8::from(base_ws_index != Some(d.ws_index));
                (
                    not_md,
                    same_ws,
                    d.relative_lower.len(),
                    d.relative_lower.as_str(),
                )
            });
            return alias_matches.into_iter().next();
        }
    }

    None
}

/// Resolve a `[[wikilink]]` target relative to `base_file` strictly across open workspaces.
pub fn resolve_wikilink_target(
    base_file: &Path,
    raw_target: &str,
    workspaces: &[(WorkspaceScope, WorkspaceSnapshot)],
) -> Result<WikilinkResolution, CoreError> {
    if is_unc_path(base_file) {
        return Err(CoreError::OutOfScope(normalize_display_path(base_file)));
    }
    let (clean_path, fragment, block_id) = split_wikilink_raw(raw_target)?;
    if clean_path.is_empty() {
        return if fragment.is_some() || block_id.is_some() {
            Ok(WikilinkResolution::SameDocument { fragment, block_id })
        } else {
            Err(CoreError::InvalidPath("Empty wikilink target".to_string()))
        };
    }

    let docs = collect_workspace_docs(workspaces, &|| false).ok_or(CoreError::Cancelled)?;
    let base_display = normalize_display_path(base_file);
    let base_key = path_compare_key(&base_display);
    let base_lookup_key = path_lookup_key(&base_display);
    let base_ws_index = docs
        .iter()
        .find(|d| d.path_key == base_key)
        .or_else(|| docs.iter().find(|d| d.lookup_key == base_lookup_key))
        .map(|d| d.ws_index);

    let Some(matched) = pick_best_doc_match(base_file, base_ws_index, &clean_path, &docs) else {
        return Err(CoreError::NotFound(format!("未找到双链目标：{clean_path}")));
    };

    let (scope, snap) = &workspaces[matched.ws_index];
    if snap.kind == WorkspaceKind::Folder {
        // Fail closed: a document that is not strictly under the snapshot root is never resolved.
        let Some(rel) = strip_prefix_components(&matched.path, Path::new(&snap.root_path)) else {
            return Err(CoreError::OutOfScope(normalize_display_path(&matched.path)));
        };
        reject_symlink_components_under(Path::new(&snap.root_path), &rel)?;
    } else if fs::symlink_metadata(&matched.path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(CoreError::OutOfScope(normalize_display_path(&matched.path)));
    }

    let canonical = canonicalize_local_path(&matched.path)?;
    if is_unc_path(&canonical) || !canonical.is_file() || !scope.allows_document(&canonical) {
        return Err(CoreError::OutOfScope(normalize_display_path(&canonical)));
    }

    Ok(WikilinkResolution::InWorkspace {
        path: canonical,
        workspace_root: matched.workspace_root.clone(),
        fragment,
        block_id,
    })
}

fn truncate_snippet(raw: &str) -> String {
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let head: String = chars.by_ref().take(MAX_SNIPPET_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// Strip a leading UTF-8 BOM so a first-line `---` frontmatter marker or `# heading` is still
/// recognized when a document was saved with a BOM.
fn strip_leading_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// Return `(fence_char, fence_len)` when `line` opens a CommonMark code fence.
///
/// A backtick fence's info string may not contain a backtick; a line such as
/// ```` ```code``` ```` or ```` ```[[target]]``` ```` is an inline code span, not a fence opener.
fn fence_open_marker(line: &str) -> Option<(char, usize)> {
    let rest = line.trim_start();
    let first = rest.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = rest.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    let info = &rest[count..];
    if first == '`' && info.contains('`') {
        return None;
    }
    Some((first, count))
}

/// A closing fence must use the same character, be at least as long as the opener, and carry
/// nothing but trailing whitespace after the marker run.
fn fence_close_matches(line: &str, fence_char: char, fence_len: usize) -> bool {
    let rest = line.trim_start();
    let count = rest.chars().take_while(|&c| c == fence_char).count();
    count >= fence_len && rest[count..].trim().is_empty()
}

fn extract_title_from_markdown(text: &str, fallback: &str) -> String {
    let text = strip_leading_bom(text);
    let mut in_frontmatter = false;
    let mut first = true;
    let mut in_fence: Option<(char, usize)> = None;
    for line in text.lines() {
        let t = line.trim();
        if first {
            first = false;
            if t == "---" {
                in_frontmatter = true;
                continue;
            }
        } else if in_frontmatter {
            if t == "---" || t == "..." {
                in_frontmatter = false;
            }
            continue;
        }
        if let Some((fc, flen)) = in_fence {
            if fence_close_matches(line, fc, flen) {
                in_fence = None;
            }
            continue;
        }
        if let Some((fc, flen)) = fence_open_marker(line) {
            in_fence = Some((fc, flen));
            continue;
        }
        if let Some(rest) = t.strip_prefix("# ") {
            let heading = rest.trim();
            if !heading.is_empty() {
                return heading.to_string();
            }
        }
    }
    fallback.to_string()
}

/// Replace inline code spans with a single space. A span opens with a backtick run and closes
/// with the next backtick run of exactly the same length; runs without a matching closer stay
/// literal. Runs and their next-equal-length successors are precomputed so the scan is linear
/// even for long lines full of backticks.
fn strip_inline_code_spans(line: &str) -> Cow<'_, str> {
    if !line.as_bytes().contains(&b'`') {
        return Cow::Borrowed(line);
    }
    let bytes = line.as_bytes();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            runs.push((start, i - start));
        } else {
            i += 1;
        }
    }
    let mut next_same: Vec<Option<usize>> = vec![None; runs.len()];
    let mut last_for_len: HashMap<usize, usize> = HashMap::new();
    for run_idx in (0..runs.len()).rev() {
        let len = runs[run_idx].1;
        next_same[run_idx] = last_for_len.get(&len).copied();
        last_for_len.insert(len, run_idx);
    }

    let mut out = String::with_capacity(line.len());
    let mut cursor = 0usize;
    let mut run_idx = 0usize;
    while run_idx < runs.len() {
        let (run_start, run_len) = runs[run_idx];
        out.push_str(&line[cursor..run_start]);
        if let Some(close_idx) = next_same[run_idx] {
            out.push(' ');
            cursor = runs[close_idx].0 + runs[close_idx].1;
            run_idx = close_idx + 1;
        } else {
            out.push_str(&line[run_start..run_start + run_len]);
            cursor = run_start + run_len;
            run_idx += 1;
        }
    }
    out.push_str(&line[cursor..]);
    Cow::Owned(out)
}

fn extract_wikilinks_from_line(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    if bytes.len() < 5 {
        return out;
    }
    // Positions of every `]]` (overlapping positions included, matching `str::find("]]")`).
    let mut closes: Vec<usize> = Vec::new();
    let mut k = 0usize;
    while k + 1 < bytes.len() {
        if bytes[k] == b']' && bytes[k + 1] == b']' {
            closes.push(k);
        }
        k += 1;
    }
    if closes.is_empty() {
        return out;
    }
    let mut i = 0usize;
    let mut close_cursor = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'[' {
            // Skip embeds like `![[image.png]]`
            if i > 0 && bytes[i - 1] == b'!' {
                i += 2;
                continue;
            }
            let start = i + 2;
            while close_cursor < closes.len() && closes[close_cursor] < start {
                close_cursor += 1;
            }
            let Some(&close) = closes.get(close_cursor) else {
                // No `]]` exists at or after `start`; later `[[` positions are also past every
                // closer, so nothing further can match.
                break;
            };
            let inner = &line[start..close];
            if !inner.is_empty() && !inner.contains('[') && !inner.contains('\n') {
                out.push(inner);
            }
            i = close + 2;
            continue;
        }
        i += 1;
    }
    out
}

fn extract_markdown_link_dests_from_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let trimmed = line.trim_start();
    // Reference link definition: `[id]: dest`
    if trimmed.starts_with('[') && !trimmed.starts_with("[[") {
        if let Some(close_idx) = trimmed.find("]:") {
            let rest = trimmed[close_idx + 2..].trim();
            if !rest.is_empty() {
                let dest = if let Some(inner) = rest.strip_prefix('<') {
                    inner.split_once('>').map(|(d, _)| d)
                } else {
                    rest.split_whitespace().next()
                };
                if let Some(d) = dest.filter(|d| !d.is_empty()) {
                    out.push(d.to_string());
                }
            }
        }
    }

    // Inline links: `[label](dest)` (ignoring images `![alt](dest)`).
    // Everything below is a single forward pass or a precomputed table lookup so adversarial
    // single lines (unclosed `[`, unbalanced `](`, missing `>`) stay linear instead of
    // rescanning to the end of the line for every bracket.
    let bytes = line.as_bytes();
    let len = bytes.len();
    if len < 4 || !line.contains("](") {
        return out;
    }

    // Positions of unescaped `](` pairs, applying the scanner's backslash-pair skipping.
    let mut mids: Vec<usize> = Vec::new();
    let mut j = 0usize;
    while j + 1 < len {
        if bytes[j] == b'\\' {
            j += 2;
            continue;
        }
        if bytes[j] == b']' && bytes[j + 1] == b'(' {
            mids.push(j);
        }
        j += 1;
    }
    if mids.is_empty() {
        return out;
    }

    let mut newlines: Vec<usize> = Vec::new();
    let mut gts: Vec<usize> = Vec::new();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            newlines.push(idx);
        } else if b == b'>' {
            gts.push(idx);
        }
    }

    // `stop_at[k]` is the index of the `)` or whitespace that terminates a bare destination
    // starting at `k` (parentheses nest), or `NO_STOP` when it is unterminated. Computed right
    // to left: `)` stops; `(` jumps to its matching `)` and continues after it; whitespace
    // stops; any other char inherits the answer from the next char.
    const NO_STOP: usize = usize::MAX;
    let mut stop_at: Vec<usize> = vec![NO_STOP; len + 1];
    let mut close_stack: Vec<usize> = Vec::new();
    let mut k = len;
    while k > 0 {
        k -= 1;
        if !line.is_char_boundary(k) {
            stop_at[k] = stop_at[k + 1];
            continue;
        }
        let ch = line[k..].chars().next().unwrap_or('\0');
        if ch == ')' {
            close_stack.push(k);
            stop_at[k] = k;
        } else if ch == '(' {
            stop_at[k] = match close_stack.pop() {
                Some(close) => stop_at[close + 1],
                None => NO_STOP,
            };
        } else if ch.is_whitespace() {
            stop_at[k] = k;
        } else {
            stop_at[k] = stop_at[k + ch.len_utf8()];
        }
    }

    let mut i = 0usize;
    let mut mid_cursor = 0usize;
    let mut nl_cursor = 0usize;
    let mut gt_cursor = 0usize;
    while i < len {
        if bytes[i] == b'[' {
            if i > 0 && bytes[i - 1] == b'!' {
                i += 1;
                continue;
            }
            if i + 1 < len && bytes[i + 1] == b'[' {
                i += 2;
                continue;
            }
            let search_from = i + 1;
            while mid_cursor < mids.len() && mids[mid_cursor] < search_from {
                mid_cursor += 1;
            }
            while nl_cursor < newlines.len() && newlines[nl_cursor] < search_from {
                nl_cursor += 1;
            }
            let mid = mids
                .get(mid_cursor)
                .copied()
                .filter(|&mid| newlines.get(nl_cursor).is_none_or(|&nl| mid < nl));
            if let Some(mid) = mid {
                let dest_start = mid + 2;
                if bytes.get(dest_start) == Some(&b'<') {
                    let after_lt = dest_start + 1;
                    while gt_cursor < gts.len() && gts[gt_cursor] < after_lt {
                        gt_cursor += 1;
                    }
                    if let Some(&gt) = gts.get(gt_cursor) {
                        let clean = line[after_lt..gt].trim();
                        if !clean.is_empty() {
                            out.push(clean.to_string());
                        }
                        i = gt + 1;
                        continue;
                    }
                } else {
                    let stop = stop_at[dest_start];
                    if stop != NO_STOP {
                        let clean = line[dest_start..stop].trim();
                        if !clean.is_empty() {
                            out.push(clean.to_string());
                        }
                        i = stop + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }

    out
}

fn relative_link_matches_target(
    source_file: &Path,
    raw_dest: &str,
    target_lookup_key: &str,
) -> bool {
    let trimmed = raw_dest.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("//")
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || has_url_scheme(trimmed)
        || is_windows_drive_like(trimmed)
    {
        return false;
    }
    let without_hash = trimmed.split('#').next().unwrap_or(trimmed);
    let without_query = without_hash.split('?').next().unwrap_or(without_hash);
    if without_query.is_empty() {
        return false;
    }
    let Ok(decoded) = percent_decode_str(without_query) else {
        return false;
    };
    let clean_rel = decoded.replace('\\', "/");
    if clean_rel.starts_with('/') || is_windows_drive_like(&clean_rel) {
        return false;
    }
    let Some(base_dir) = source_file.parent() else {
        return false;
    };
    let Some(joined) = lexical_join_relative(base_dir, &clean_rel) else {
        return false;
    };
    path_lookup_key(&normalize_display_path(&joined)) == target_lookup_key
}

const CANCELLATION_CHECK_INTERVAL_LINES: usize = 64;

fn extract_cached_markdown_links(
    bytes: Vec<u8>,
    fallback_title: &str,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> Option<CachedMarkdownLinks> {
    let byte_len = bytes.len() as u64;
    let Ok(raw_text) = String::from_utf8(bytes) else {
        return Some(CachedMarkdownLinks {
            byte_len,
            valid_utf8: false,
            title: fallback_title.to_string(),
            lines: Vec::new(),
            approx_bytes: 64,
        });
    };
    let text = strip_leading_bom(&raw_text);
    let mut cached_lines: Vec<CachedLinkLine> = Vec::new();
    let mut approx_bytes = 64usize;
    let mut in_frontmatter = false;
    let mut first_line = true;
    let mut in_fence: Option<(char, usize)> = None;

    for (idx, raw_line) in text.lines().enumerate() {
        if idx % CANCELLATION_CHECK_INTERVAL_LINES == 0 && is_cancelled() {
            return None;
        }
        let trimmed = raw_line.trim();
        if first_line {
            first_line = false;
            if trimmed == "---" {
                in_frontmatter = true;
                continue;
            }
        } else if in_frontmatter {
            if trimmed == "---" || trimmed == "..." {
                in_frontmatter = false;
            }
            continue;
        }
        if let Some((fc, flen)) = in_fence {
            if fence_close_matches(raw_line, fc, flen) {
                in_fence = None;
            }
            continue;
        }
        if let Some((fc, flen)) = fence_open_marker(raw_line) {
            in_fence = Some((fc, flen));
            continue;
        }
        if !raw_line.contains('[') {
            continue;
        }
        let cleaned_line = strip_inline_code_spans(raw_line);
        let cleaned_line = cleaned_line.as_ref();

        let mut wikilink_paths: Vec<String> = Vec::new();
        for raw_wiki in extract_wikilinks_from_line(cleaned_line) {
            if let Ok((clean_path, _frag, _block_id)) = split_wikilink_raw(raw_wiki) {
                if !clean_path.is_empty() {
                    wikilink_paths.push(clean_path);
                }
            }
        }
        let relative_dests = extract_markdown_link_dests_from_line(cleaned_line);
        if wikilink_paths.is_empty() && relative_dests.is_empty() {
            continue;
        }
        let snippet = truncate_snippet(raw_line);
        approx_bytes = approx_bytes
            .saturating_add(std::mem::size_of::<CachedLinkLine>())
            .saturating_add(snippet.capacity())
            .saturating_add(
                wikilink_paths
                    .iter()
                    .map(|s| std::mem::size_of::<String>() + s.capacity())
                    .sum::<usize>(),
            )
            .saturating_add(
                relative_dests
                    .iter()
                    .map(|s| std::mem::size_of::<String>() + s.capacity())
                    .sum::<usize>(),
            );
        cached_lines.push(CachedLinkLine {
            line: idx + 1,
            snippet,
            wikilink_paths,
            relative_dests,
        });
    }

    let title = if cached_lines.is_empty() {
        String::new()
    } else {
        extract_title_from_markdown(text, fallback_title)
    };
    approx_bytes = approx_bytes.saturating_add(title.len());

    Some(CachedMarkdownLinks {
        byte_len,
        valid_utf8: true,
        title,
        lines: cached_lines,
        approx_bytes,
    })
}

/// Find all Markdown/MDX documents across open workspaces that link to `target_path`
/// via standard relative links or `[[wikilinks]]`.
///
/// `is_cancelled` is polled before any filesystem access, before/after each document, and every
/// [`CANCELLATION_CHECK_INTERVAL_LINES`] lines of a document. Once it returns `true`, this
/// function returns `Ok(None)` immediately and never exposes partial results.
pub fn find_backlinks_cancellable(
    target_path: &Path,
    workspaces: &[(WorkspaceScope, WorkspaceSnapshot)],
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Option<BacklinksResponse>, CoreError> {
    if is_cancelled() {
        return Ok(None);
    }
    let canonical_target = canonicalize_local_path(target_path)?;
    if !canonical_target.is_file() {
        return Err(CoreError::OutOfScope(normalize_display_path(
            &canonical_target,
        )));
    }
    let target_display = normalize_display_path(&canonical_target);
    let target_key = path_compare_key(&target_display);
    let target_lookup_key = path_lookup_key(&target_display);
    if is_cancelled() {
        return Ok(None);
    }
    let Some(docs) = collect_workspace_docs(workspaces, is_cancelled) else {
        return Ok(None);
    };

    let mut items = Vec::new();
    let mut searched_files = 0usize;
    let mut scanned_bytes = 0u64;
    let mut truncated = false;

    for doc in &docs {
        if is_cancelled() {
            return Ok(None);
        }
        if !doc.is_markdown {
            continue;
        }
        if paths_equal(&doc.path, &canonical_target) || doc.path_key == target_key {
            continue;
        }
        if searched_files >= MAX_BACKLINK_SCAN_FILES || scanned_bytes >= MAX_BACKLINK_SCAN_BYTES {
            truncated = true;
            break;
        }
        if items.len() >= MAX_BACKLINK_ITEMS {
            truncated = true;
            break;
        }

        let (scope, snap) = &workspaces[doc.ws_index];
        if snap.kind == WorkspaceKind::Folder {
            // Fail closed: only documents strictly under the snapshot root are scanned.
            let Some(rel) = strip_prefix_components(&doc.path, Path::new(&snap.root_path)) else {
                continue;
            };
            if reject_symlink_components_under(Path::new(&snap.root_path), &rel).is_err() {
                continue;
            }
        } else if fs::symlink_metadata(&doc.path).is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        if !scope.allows_markdown(&doc.path) {
            continue;
        }
        if is_cancelled() {
            return Ok(None);
        }
        // Count the attempt before any fallible step: a file that cannot be read, or whose
        // bytes are not valid UTF-8, must still consume the scan budget. Otherwise a
        // workspace full of undecodable `.md` files bypasses both caps completely.
        searched_files += 1;

        let fallback_title = doc
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| doc.relative_posix.clone());

        let doc_links = match open_verified_backlink_handle(&doc.path, MAX_DOCUMENT_BYTES) {
            None => {
                // No bytes were returned; charge the on-disk size so repeated failing reads are
                // not free either.
                if let Ok(meta) = fs::metadata(&doc.path) {
                    scanned_bytes = scanned_bytes.saturating_add(meta.len());
                }
                if scanned_bytes > MAX_BACKLINK_SCAN_BYTES {
                    truncated = true;
                }
                continue;
            }
            Some((file, opened, canon_path, key)) => {
                let cached_hit = {
                    let mut guard = backlinks_cache()
                        .lock()
                        .unwrap_or_else(|err| err.into_inner());
                    guard.get_links(&key)
                };
                match cached_hit {
                    Some(hit) => hit,
                    None => {
                        let Some(bytes) = read_verified_backlink_bytes(
                            file,
                            opened,
                            &canon_path,
                            MAX_DOCUMENT_BYTES,
                        ) else {
                            if let Ok(meta) = fs::metadata(&doc.path) {
                                scanned_bytes = scanned_bytes.saturating_add(meta.len());
                            }
                            if scanned_bytes > MAX_BACKLINK_SCAN_BYTES {
                                truncated = true;
                            }
                            continue;
                        };
                        let Some(parsed) =
                            extract_cached_markdown_links(bytes, &fallback_title, is_cancelled)
                        else {
                            return Ok(None);
                        };
                        let arc = Arc::new(parsed);
                        {
                            let mut guard = backlinks_cache()
                                .lock()
                                .unwrap_or_else(|err| err.into_inner());
                            guard.insert_links(key, Arc::clone(&arc));
                        }
                        arc
                    }
                }
            }
        };

        scanned_bytes = scanned_bytes.saturating_add(doc_links.byte_len);
        if scanned_bytes > MAX_BACKLINK_SCAN_BYTES {
            truncated = true;
        }
        if !doc_links.valid_utf8 {
            continue;
        }

        let mut hits_in_file = 0usize;
        for (line_idx, cached_line) in doc_links.lines.iter().enumerate() {
            if line_idx % CANCELLATION_CHECK_INTERVAL_LINES == 0 && is_cancelled() {
                return Ok(None);
            }
            if hits_in_file >= MAX_BACKLINKS_PER_FILE || items.len() >= MAX_BACKLINK_ITEMS {
                if items.len() >= MAX_BACKLINK_ITEMS {
                    truncated = true;
                }
                break;
            }
            let mut matched_kind: Option<BacklinkKind> = None;

            for clean_path in &cached_line.wikilink_paths {
                if let Some(resolved_doc) =
                    pick_best_doc_match(&doc.path, Some(doc.ws_index), clean_path, &docs)
                {
                    if resolved_doc.path_key == target_key
                        || resolved_doc.lookup_key == target_lookup_key
                    {
                        matched_kind = Some(BacklinkKind::Wikilink);
                        break;
                    }
                }
            }

            if matched_kind.is_none() {
                for dest in &cached_line.relative_dests {
                    if relative_link_matches_target(&doc.path, dest, &target_lookup_key) {
                        matched_kind = Some(BacklinkKind::RelativeLink);
                        break;
                    }
                }
            }

            if let Some(kind) = matched_kind {
                let source_title = if doc_links.title.is_empty() {
                    fallback_title.clone()
                } else {
                    doc_links.title.clone()
                };
                let source_file_name = doc
                    .path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                items.push(BacklinkEntry {
                    source_path: normalize_display_path(&doc.path),
                    source_title,
                    source_file_name,
                    workspace_root: normalize_display_path(&doc.workspace_root),
                    workspace_name: doc.workspace_name.clone(),
                    relative_path: doc.relative_posix.clone(),
                    line: cached_line.line,
                    snippet: cached_line.snippet.clone(),
                    link_kind: kind,
                });
                hits_in_file += 1;
            }
        }
        if is_cancelled() {
            return Ok(None);
        }
    }

    if is_cancelled() {
        return Ok(None);
    }
    items.sort_by(|a, b| {
        a.workspace_name
            .cmp(&b.workspace_name)
            .then_with(|| a.relative_path.cmp(&b.relative_path))
            .then_with(|| a.line.cmp(&b.line))
    });
    if is_cancelled() {
        return Ok(None);
    }

    Ok(Some(BacklinksResponse {
        target_path: target_display,
        items,
        searched_files,
        truncated,
    }))
}

/// Find all Markdown/MDX documents across open workspaces that link to `target_path`
/// via standard relative links or `[[wikilinks]]`.
pub fn find_backlinks(
    target_path: &Path,
    workspaces: &[(WorkspaceScope, WorkspaceSnapshot)],
) -> Result<BacklinksResponse, CoreError> {
    find_backlinks_cancellable(target_path, workspaces, &|| false)?.ok_or(CoreError::Cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{canonical_display_path, open_target};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    use tempfile::TempDir;

    fn make_workspace(dir: &Path) -> Vec<(WorkspaceScope, WorkspaceSnapshot)> {
        let snap = open_target(dir).expect("open workspace");
        let scope = WorkspaceScope::from_snapshot(&snap).expect("scope");
        vec![(scope, snap)]
    }

    #[test]
    fn resolves_wikilinks_and_rejects_traversal() {
        let temp = TempDir::new().unwrap();
        let sub = temp.path().join("guides");
        fs::create_dir_all(&sub).unwrap();
        let note_a = temp.path().join("index.md");
        let note_b = sub.join("arch.md");
        let pdf_c = temp.path().join("manual.pdf");
        fs::write(&note_a, "# Index\nSee [[arch#Design|架构]]\n").unwrap();
        fs::write(&note_b, "# Arch\nBack to [home](../index.md)\n").unwrap();
        fs::write(&pdf_c, b"%PDF-1.4\n%%EOF\n").unwrap();

        let ws = make_workspace(temp.path());

        match resolve_wikilink_target(&note_a, "arch#Design|架构", &ws).unwrap() {
            WikilinkResolution::InWorkspace { path, fragment, .. } => {
                assert!(paths_equal(&path, &canonical_display_path(&note_b)));
                assert_eq!(fragment.as_deref(), Some("Design"));
            }
            _ => panic!("expected in-workspace resolution"),
        }

        match resolve_wikilink_target(&note_a, "#Local", &ws).unwrap() {
            WikilinkResolution::SameDocument { fragment, .. } => {
                assert_eq!(fragment.as_deref(), Some("Local"));
            }
            _ => panic!("expected same-document resolution"),
        }

        match resolve_wikilink_target(&note_a, "manual.pdf", &ws).unwrap() {
            WikilinkResolution::InWorkspace { path, .. } => {
                assert!(paths_equal(&path, &canonical_display_path(&pdf_c)));
            }
            _ => panic!("expected pdf resolution"),
        }

        assert!(resolve_wikilink_target(&note_a, "../outside.md", &ws).is_err());
        assert!(resolve_wikilink_target(&note_a, "javascript:alert(1)", &ws).is_err());
        assert!(resolve_wikilink_target(&note_a, "//evil.com/note", &ws).is_err());
        assert!(resolve_wikilink_target(&note_a, "C:/Windows/win.ini", &ws).is_err());
    }

    #[test]
    fn finds_relative_and_wikilink_backlinks_ignoring_code_images_and_self() {
        let temp = TempDir::new().unwrap();
        let sub = temp.path().join("sub");
        fs::create_dir_all(&sub).unwrap();
        let target = temp.path().join("target.md");
        let wiki_src = temp.path().join("wiki-src.md");
        let rel_src = sub.join("rel-src.md");
        let ignored = temp.path().join("ignored.md");

        fs::write(&target, "# Target\nSelf [[target]] ignored.\n").unwrap();
        fs::write(
            &wiki_src,
            "---\ntitle: Meta\n---\n# Wiki Source\nMention [[target#sec|别名]] here.\n",
        )
        .unwrap();
        fs::write(
            &rel_src,
            "# Rel Source\nRead [this](../target.md#sec) for details.\n",
        )
        .unwrap();
        fs::write(
            &ignored,
            "# Ignored\nInline `[[target]]` and image ![pic](target.md) and embed ![[target]].\n```\n[[target]]\n[x](target.md)\n```\n",
        )
        .unwrap();

        let ws = make_workspace(temp.path());
        let resp = find_backlinks(&target, &ws).unwrap();
        assert_eq!(resp.items.len(), 2);
        assert!(resp
            .items
            .iter()
            .any(|i| i.link_kind == BacklinkKind::Wikilink
                && i.source_title == "Wiki Source"
                && i.line == 5));
        assert!(resp
            .items
            .iter()
            .any(|i| i.link_kind == BacklinkKind::RelativeLink
                && i.source_title == "Rel Source"
                && i.line == 2));
    }

    #[test]
    fn strip_inline_code_spans_respects_run_lengths_and_keeps_trailing_links() {
        assert_eq!(strip_inline_code_spans("`a` x").as_ref(), "  x");
        assert_eq!(strip_inline_code_spans("``a`b`` x").as_ref(), "  x");
        assert_eq!(
            strip_inline_code_spans("````a```b```` [[keep]]").as_ref(),
            "  [[keep]]"
        );
        assert_eq!(
            strip_inline_code_spans("```[[hide]]``` then [[keep]]").as_ref(),
            "  then [[keep]]"
        );
        // No equal-length closing run: ticks stay literal and nothing is swallowed.
        assert_eq!(
            strip_inline_code_spans("`a`` [[keep]]").as_ref(),
            "`a`` [[keep]]"
        );
        assert_eq!(
            strip_inline_code_spans("plain [[keep]]").as_ref(),
            "plain [[keep]]"
        );
        assert_eq!(
            extract_wikilinks_from_line(&strip_inline_code_spans("```[[hide]]``` then [[keep]]")),
            vec!["keep"]
        );
        // Embeds keep their old semantics: skipped, while normal links still count.
        assert_eq!(
            extract_wikilinks_from_line("![[embed]] test [[ok]]"),
            vec!["ok"]
        );
        assert_eq!(extract_wikilinks_from_line("[[a[b]] [[ok]]"), vec!["ok"]);
        assert!(extract_wikilinks_from_line("[[[nested]]").is_empty());
        assert_eq!(
            extract_markdown_link_dests_from_line(
                "[a](one.md) ![img](skip.png) [b](<two words.md>)"
            ),
            vec!["one.md", "two words.md"]
        );
        assert_eq!(
            extract_markdown_link_dests_from_line("[a](one.md \"title\") [b](nested(x).md)"),
            vec!["one.md", "nested(x).md"]
        );
        // Backslash-escaped `](` stays escaped: it neither closes the label nor becomes a link.
        assert!(extract_markdown_link_dests_from_line(r"[a\](skip)").is_empty());
        assert_eq!(
            extract_markdown_link_dests_from_line(r"[a\](skip) [b](real.md)"),
            vec!["real.md"]
        );
        assert_eq!(
            extract_markdown_link_dests_from_line(r"[a](one.md) [x\](y) [b](two.md)"),
            vec!["one.md", "two.md"]
        );
    }

    #[test]
    fn scans_pathological_single_lines_in_linear_time() {
        let started = Instant::now();

        // Unclosed `[[` / `[` / `](` / distinct backtick runs must not degrade to quadratic rescans.
        let unclosed_wikilinks = "[[a".repeat(50_000);
        assert!(extract_wikilinks_from_line(&unclosed_wikilinks).is_empty());
        assert!(extract_markdown_link_dests_from_line(&unclosed_wikilinks).is_empty());

        let unclosed_links = "[a]".repeat(50_000);
        assert!(extract_wikilinks_from_line(&unclosed_links).is_empty());
        assert!(extract_markdown_link_dests_from_line(&unclosed_links).is_empty());

        let unbalanced_parens = "[a](b".repeat(50_000);
        assert!(extract_wikilinks_from_line(&unbalanced_parens).is_empty());
        assert!(extract_markdown_link_dests_from_line(&unbalanced_parens).is_empty());

        let bracketed = "[a".repeat(100_000);
        assert!(extract_wikilinks_from_line(&bracketed).is_empty());
        assert!(extract_markdown_link_dests_from_line(&bracketed).is_empty());

        let unclosed_angles = "[x](<".repeat(50_000);
        assert!(extract_markdown_link_dests_from_line(&unclosed_angles).is_empty());

        let mut backtick_runs = String::new();
        for len in 1..=500 {
            backtick_runs.push_str(&"`".repeat(len));
            backtick_runs.push('a');
        }
        let stripped = strip_inline_code_spans(&backtick_runs);
        assert_eq!(stripped.len(), backtick_runs.len());
        assert_eq!(stripped.as_ref(), backtick_runs.as_str());

        // Sanity: valid links are still found in large lines.
        let mut mixed = "x".repeat(100_000);
        mixed.push_str(" [[target]] [t](target.md)");
        assert_eq!(extract_wikilinks_from_line(&mixed), vec!["target"]);
        assert_eq!(
            extract_markdown_link_dests_from_line(&mixed),
            vec!["target.md"]
        );

        // End-to-end: a pathological single line must not stall backlink scanning of later lines.
        let temp = TempDir::new().unwrap();
        let target = temp.path().join("target.md");
        fs::write(&target, "# Target\n").unwrap();
        let mut body = "[a".repeat(100_000);
        body.push_str("\n[[target]]\n");
        fs::write(temp.path().join("evil.md"), body).unwrap();
        let ws = make_workspace(temp.path());
        let resp = find_backlinks(&target, &ws).unwrap();
        assert_eq!(resp.items.len(), 1);
        assert_eq!(resp.items[0].line, 2);
        assert_eq!(resp.items[0].link_kind, BacklinkKind::Wikilink);

        assert!(
            started.elapsed() < Duration::from_secs(10),
            "pathological single-line scanning took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn handles_utf8_bom_and_inline_triple_backtick_fences() {
        assert_eq!(
            extract_title_from_markdown("\u{feff}# BOM Title\n", "fallback"),
            "BOM Title"
        );
        assert_eq!(
            extract_title_from_markdown(
                "\u{feff}---\ntitle: x\n---\n# After Frontmatter\n",
                "fallback"
            ),
            "After Frontmatter"
        );
        // A line that merely starts with three backticks but continues as inline code is not a
        // fence and must not swallow following headings.
        assert_eq!(
            extract_title_from_markdown("```code```\n# Real Title\n", "fallback"),
            "Real Title"
        );
        assert_eq!(
            extract_title_from_markdown("```[[x]]```\n# Inline Ticks\n", "fallback"),
            "Inline Ticks"
        );
        assert_eq!(
            extract_title_from_markdown("```rust`bad\n# After Bad Info\n", "fallback"),
            "After Bad Info"
        );
        // Real fences still hide headings inside them.
        assert_eq!(
            extract_title_from_markdown(
                "```rust\n# Not A Heading\n```\n# Real Heading\n",
                "fallback"
            ),
            "Real Heading"
        );
        assert_eq!(
            extract_title_from_markdown("~~~md\n# Hidden\n~~~\n# Tilde Heading\n", "fallback"),
            "Tilde Heading"
        );

        let temp = TempDir::new().unwrap();
        let target = temp.path().join("target.md");
        fs::write(&target, "# Target\n").unwrap();

        // BOM before `---` must not disable frontmatter detection (the link-looking frontmatter
        // line is ignored) and BOM before `# ` must not hide the title.
        let bom_src = temp.path().join("bom-src.md");
        fs::write(
            &bom_src,
            "\u{feff}---\ntitle: Meta\nlink: [[target]]\n---\n# BOM Heading\n[[target]]\n",
        )
        .unwrap();

        let tick_src = temp.path().join("tick-src.md");
        fs::write(
            &tick_src,
            concat!(
                "# Inline Tick\n",
                "```[[target]]``` still inline code\n",
                "```code``` and [[target]] after span\n",
                "```rust\n",
                "[[target]] inside fenced block is ignored\n",
                "```\n",
                "[[target]] after fence closes\n",
            ),
        )
        .unwrap();

        let ws = make_workspace(temp.path());
        let resp = find_backlinks(&target, &ws).unwrap();

        let bom: Vec<_> = resp
            .items
            .iter()
            .filter(|i| i.source_file_name == "bom-src.md")
            .collect();
        assert_eq!(bom.len(), 1);
        assert_eq!(bom[0].line, 6);
        assert_eq!(bom[0].source_title, "BOM Heading");

        let ticks: Vec<_> = resp
            .items
            .iter()
            .filter(|i| i.source_file_name == "tick-src.md")
            .collect();
        assert_eq!(ticks.len(), 2);
        assert_eq!(ticks[0].line, 3);
        assert_eq!(ticks[1].line, 7);
        assert_eq!(ticks[0].source_title, "Inline Tick");
    }

    #[test]
    fn matches_mixed_case_relative_paths_across_platforms() {
        let temp = TempDir::new().unwrap();
        let guide = temp.path().join("docs/notes/Deep/Sub");
        let other = temp.path().join("docs/other");
        fs::create_dir_all(&guide).unwrap();
        fs::create_dir_all(&other).unwrap();
        let target = guide.join("TargetNote.md");
        let wiki_src = temp.path().join("docs/notes/WikiSrc.md");
        let rel_src = other.join("RelSrc.md");
        fs::write(&target, "# Mixed Target\n").unwrap();
        fs::write(&wiki_src, "# Wiki Src\n[[deep/sub/targetnote]]\n").unwrap();
        fs::write(
            &rel_src,
            "# Rel Src\n[x](../notes/DEEP/Sub/targetnote.MD)\n",
        )
        .unwrap();

        let unicode_target = guide.join("Ärger.md");
        let unicode_src = guide.join("UnicodeSrc.md");
        fs::write(&unicode_target, "# Ärger\n").unwrap();
        fs::write(&unicode_src, "# Unicode Src\n[[ärger]]\n[u](ärger.md)\n").unwrap();

        let ws = make_workspace(temp.path());
        let target = crate::workspace::canonical_display_path(&target);
        let wiki_src = crate::workspace::canonical_display_path(&wiki_src);

        match resolve_wikilink_target(&wiki_src, "deep/sub/targetnote", &ws).unwrap() {
            WikilinkResolution::InWorkspace { path, .. } => {
                assert!(paths_equal(&path, &canonical_display_path(&target)));
            }
            _ => panic!("expected mixed-case relative wikilink to resolve"),
        }

        let resp = find_backlinks(&target, &ws).unwrap();
        let wiki = resp
            .items
            .iter()
            .find(|i| i.source_file_name == "WikiSrc.md")
            .expect("mixed-case wikilink backlink");
        assert_eq!(wiki.link_kind, BacklinkKind::Wikilink);
        assert_eq!(wiki.line, 2);
        let rel = resp
            .items
            .iter()
            .find(|i| i.source_file_name == "RelSrc.md")
            .expect("mixed-case relative-link backlink");
        assert_eq!(rel.link_kind, BacklinkKind::RelativeLink);
        assert_eq!(rel.line, 2);

        // Display paths keep the real on-disk casing.
        assert_eq!(
            wiki.relative_path.replace('\\', "/"),
            "docs/notes/WikiSrc.md"
        );
        assert_eq!(rel.relative_path.replace('\\', "/"), "docs/other/RelSrc.md");
        assert!(wiki.source_path.ends_with("WikiSrc.md"));
        assert!(wiki.source_path.contains("docs"));

        let unicode_resp = find_backlinks(&unicode_target, &ws).unwrap();
        assert_eq!(
            unicode_resp.items.len(),
            2,
            "items: {:?}",
            unicode_resp.items
        );
        assert!(unicode_resp
            .items
            .iter()
            .any(|i| i.link_kind == BacklinkKind::Wikilink && i.line == 2));
        assert!(unicode_resp
            .items
            .iter()
            .any(|i| i.link_kind == BacklinkKind::RelativeLink && i.line == 3));
        assert!(unicode_resp
            .items
            .iter()
            .all(|i| i.source_path.ends_with("UnicodeSrc.md")));
    }

    #[test]
    fn find_backlinks_rejects_invalid_targets_and_fails_closed_outside_snapshot_root() {
        let temp = TempDir::new().unwrap();
        let ws_dir = temp.path().join("ws");
        let outside_dir = temp.path().join("outside");
        fs::create_dir_all(&ws_dir).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();
        let target = ws_dir.join("target.md");
        let leak = outside_dir.join("leak.md");
        fs::write(&target, "# Target\n").unwrap();
        fs::write(&leak, "# Leak\n[[target]]\n").unwrap();

        // Non-file and UNC targets are rejected just like resolve_wikilink_target does.
        let dir_err = find_backlinks(&ws_dir, &make_workspace(&ws_dir)).unwrap_err();
        assert!(matches!(dir_err, CoreError::OutOfScope(_)));
        let unc_err = find_backlinks(Path::new(r"\\server\share\target.md"), &[]).unwrap_err();
        assert!(matches!(unc_err, CoreError::OutOfScope(_)));
        let missing = ws_dir.join("missing.md");
        let missing_err = find_backlinks(&missing, &[]).unwrap_err();
        assert!(matches!(missing_err, CoreError::NotFound(_)));

        // Fabricated snapshot narrower than its scope: documents outside `snapshot.root_path`
        // must be skipped (fail-closed) instead of being scanned.
        let mut ws = make_workspace(temp.path());
        ws[0].1.root_path = normalize_display_path(&canonical_display_path(&ws_dir));
        let resp = find_backlinks(&target, &ws).unwrap();
        assert!(
            resp.items.is_empty(),
            "outside document must not be scanned: {:?}",
            resp.items
        );
    }

    #[test]
    fn find_backlinks_cancellable_reports_cancellation_without_partial_results() {
        let temp = TempDir::new().unwrap();
        let target = temp.path().join("target.md");
        fs::write(&target, "# Target\n").unwrap();
        for i in 0..4 {
            let mut body = format!("# Source {i}\n");
            for j in 0..200 {
                body.push_str(&format!("line {j} [[target]]\n"));
            }
            fs::write(temp.path().join(format!("src-{i}.md")), body).unwrap();
        }
        let ws = make_workspace(temp.path());

        // Entry cancellation: must return Ok(None) before touching the filesystem.
        let calls = AtomicUsize::new(0);
        let cancelled_at_entry = find_backlinks_cancellable(&target, &ws, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            true
        })
        .unwrap();
        assert!(cancelled_at_entry.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Cancellation triggered mid-scan (after the entry check) must return Ok(None) and never
        // expose partial hits.
        let calls = AtomicUsize::new(0);
        let cancelled_mid_scan =
            find_backlinks_cancellable(&target, &ws, &|| calls.fetch_add(1, Ordering::SeqCst) >= 3)
                .unwrap();
        assert!(cancelled_mid_scan.is_none());
        assert!(calls.load(Ordering::SeqCst) > 3);

        // `find_backlinks` delegates to the cancellable path with an always-false predicate.
        let full = find_backlinks(&target, &ws).unwrap();
        let direct = find_backlinks_cancellable(&target, &ws, &|| false)
            .unwrap()
            .expect("never cancelled");
        assert_eq!(full, direct);
        assert_eq!(full.items.len(), 4 * MAX_BACKLINKS_PER_FILE);
        assert!(!full.truncated);
    }

    #[test]
    fn resolves_frontmatter_aliases_block_refs_and_alias_backlinks() {
        let temp = TempDir::new().unwrap();
        let target = temp.path().join("architecture.md");
        let source = temp.path().join("notes.md");
        fs::write(
            &target,
            "---\ntitle: Architecture\naliases:\n  - Arch Guide\n  - 系统架构\n---\n\n# Architecture\n\nKey point ^kp-1\n",
        )
        .unwrap();
        fs::write(
            &source,
            "# Notes\n\nSee [[Arch Guide|Architecture]] and [[系统架构#^kp-1]].\n",
        )
        .unwrap();
        let ws = make_workspace(temp.path());

        match resolve_wikilink_target(&source, "#^kp-1", &ws).unwrap() {
            WikilinkResolution::SameDocument { fragment, block_id } => {
                assert_eq!(fragment, None);
                assert_eq!(block_id.as_deref(), Some("kp-1"));
            }
            other => panic!("expected SameDocument, got {other:?}"),
        }

        match resolve_wikilink_target(&source, "系统架构#^kp-1", &ws).unwrap() {
            WikilinkResolution::InWorkspace {
                path,
                fragment,
                block_id,
                ..
            } => {
                assert!(paths_equal(&path, &canonical_display_path(&target)));
                assert_eq!(fragment, None);
                assert_eq!(block_id.as_deref(), Some("kp-1"));
            }
            other => panic!("expected InWorkspace, got {other:?}"),
        }

        let backlinks = find_backlinks(&target, &ws).unwrap();
        assert_eq!(backlinks.items.len(), 1);
        assert_eq!(backlinks.items[0].link_kind, BacklinkKind::Wikilink);
        assert!(paths_equal(
            Path::new(&backlinks.items[0].source_path),
            &canonical_display_path(&source)
        ));
    }

    #[test]
    fn extract_markdown_preview_excerpt_supports_frontmatter_heading_and_block_id() {
        let doc = "---\ntitle: 系统设计\naliases:\n  - Arch\n---\n\n# 系统设计\n\n导语包含 **粗体** 和 [[other|别名]]。\n\n## 缓存策略\n\n前缀缓存命中率是核心指标。 ^cache-tip\n后续说明段落。\n\n## 其他章节\n\n不应混入。\n";

        assert_eq!(
            extract_markdown_title_hint(doc).as_deref(),
            Some("系统设计")
        );

        let block_excerpt = extract_markdown_preview_excerpt(doc, None, Some("cache-tip"), 200);
        assert!(block_excerpt.contains("前缀缓存命中率是核心指标。"));
        assert!(!block_excerpt.contains("^cache-tip"));
        assert!(block_excerpt.contains("后续说明段落。"));

        let heading_excerpt = extract_markdown_preview_excerpt(doc, Some("缓存策略"), None, 200);
        assert!(heading_excerpt.contains("前缀缓存命中率是核心指标。"));
        assert!(!heading_excerpt.contains("不应混入。"));

        let body_excerpt = extract_markdown_preview_excerpt(doc, None, None, 200);
        assert!(body_excerpt.contains("导语包含 粗体 和 别名。"));
        assert!(!body_excerpt.contains("aliases:"));
    }

    #[test]
    fn backlinks_cache_populates_and_invalidates_on_file_update() {
        clear_backlinks_cache();
        let temp = TempDir::new().unwrap();
        let target_a = temp.path().join("alpha.md");
        let target_b = temp.path().join("beta.md");
        let source = temp.path().join("index.md");
        fs::write(
            &target_a,
            "---\ntitle: Alpha\naliases:\n  - OldAlias\n---\n# Alpha\n",
        )
        .unwrap();
        fs::write(&target_b, "# Beta\n").unwrap();
        fs::write(&source, "# Index\nSee [[OldAlias]].\n").unwrap();

        let ws = make_workspace(temp.path());
        match resolve_wikilink_target(&source, "OldAlias", &ws).unwrap() {
            WikilinkResolution::InWorkspace { path, .. } => {
                assert!(paths_equal(&path, &canonical_display_path(&target_a)));
            }
            other => panic!("expected OldAlias -> alpha.md, got {other:?}"),
        }

        let first = find_backlinks(&target_a, &ws).unwrap();
        assert_eq!(first.items.len(), 1);
        assert!(paths_equal(
            Path::new(&first.items[0].source_path),
            &canonical_display_path(&source)
        ));
        let (alias_entries, link_entries) = backlinks_cache_stats();
        assert!(alias_entries >= 3);
        assert!(link_entries >= 2);

        // Repeat query hits cache cleanly with identical output.
        let second = find_backlinks(&target_a, &ws).unwrap();
        assert_eq!(first, second);

        // Overwrite with different lengths so size + mtime invalidate cached entries immediately.
        fs::write(
            &target_a,
            "---\ntitle: Alpha Updated\naliases:\n  - NewExpandedAlias\n---\n# Alpha Updated\n",
        )
        .unwrap();
        fs::write(
            &source,
            "# Index Updated\nNow linking to [[beta]] instead of the old target note.\n",
        )
        .unwrap();

        assert!(resolve_wikilink_target(&source, "OldAlias", &ws).is_err());
        match resolve_wikilink_target(&source, "NewExpandedAlias", &ws).unwrap() {
            WikilinkResolution::InWorkspace { path, .. } => {
                assert!(paths_equal(&path, &canonical_display_path(&target_a)));
            }
            other => panic!("expected NewExpandedAlias -> alpha.md, got {other:?}"),
        }

        let alpha_after = find_backlinks(&target_a, &ws).unwrap();
        assert!(alpha_after.items.is_empty());
        let beta_after = find_backlinks(&target_b, &ws).unwrap();
        assert_eq!(beta_after.items.len(), 1);
        assert_eq!(beta_after.items[0].source_title, "Index Updated");
        assert!(paths_equal(
            Path::new(&beta_after.items[0].source_path),
            &canonical_display_path(&source)
        ));
    }
}
