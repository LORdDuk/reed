mod preflight;

use preflight::{Candidate, Probe};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use serde::{Deserialize, Serialize};

use crate::docx::{extract_docx_searchable_sections_from_file, MAX_DOCX_SEARCH_BYTES};
use crate::epub::{extract_epub_searchable_chapters_from_file, MAX_EPUB_SEARCH_BYTES};
use crate::error::CoreError;
use crate::extensions::{SearchEngine, SearchHit};
use crate::format::DocumentFormat;
use crate::html::{extract_html_searchable_text, MAX_HTML_BYTES};
use crate::mobi::{extract_mobi_searchable_sections_from_file, MAX_MOBI_SEARCH_BYTES};
use crate::pdf_text::{extract_pdf_pages_text_from_bytes_cancellable, MAX_PDF_SEARCH_BYTES};
use crate::plaintext::extract_txt_searchable_sections;
use crate::pptx::{extract_pptx_searchable_sections_from_file, MAX_PPTX_SEARCH_BYTES};
use crate::tabular::{extract_tabular_searchable_sections, MAX_TABULAR_BYTES};
use crate::workspace::{
    canonical_display_path, canonicalize_local_path, is_unc_path, normalize_display_path,
    open_target, open_verified_canonical_file, path_compare_key, path_has_ignored_dir_relative_to,
    path_is_within, paths_equal, read_file_bounded_from_file, reject_symlink_components_under,
    strip_prefix_components, WorkspaceKind, WorkspaceNode, WorkspaceScope, WorkspaceSnapshot,
    MAX_DOCUMENT_BYTES,
};
use crate::xlsx::{extract_xlsx_searchable_sections_from_file, MAX_XLSX_SEARCH_BYTES};

const MAX_CACHE_BYTES: usize = 64 * 1024 * 1024;
const MAX_CACHE_ENTRIES: usize = 1_000;
const MAX_SEARCH_FILES: usize = 2_000;
const MAX_QUERY_CHARS: usize = 512;
const MAX_TXT_SEARCH_BYTES: u64 = 20 * 1024 * 1024;
const MAX_HTML_SEARCH_BYTES: u64 = MAX_HTML_BYTES;
const MAX_TABULAR_SEARCH_BYTES: u64 = MAX_TABULAR_BYTES;
const MAX_UNREAD_SCAN_BYTES: u64 = 128 * 1024 * 1024;
const DEFAULT_SEARCH_LIMIT: usize = 200;
const MAX_SEARCH_LIMIT: usize = 500;
const DEFAULT_MAX_HITS_PER_FILE: usize = 5;
const MAX_HITS_PER_FILE_CAP: usize = 50;
const SNIPPET_BEFORE_CHARS: usize = 48;
const SNIPPET_AFTER_CHARS: usize = 64;
const CONTEXT_LINES_COUNT: usize = 2;
const CONTEXT_LINE_MAX_CHARS: usize = 140;
const CANCEL_CHECK_LINE_INTERVAL: usize = 256;

/// Query configuration for workspace-wide full-text search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchOptions {
    pub query: String,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default = "default_search_limit")]
    pub limit: usize,
    #[serde(default = "default_max_hits_per_file")]
    pub max_hits_per_file: usize,
    #[serde(default)]
    pub format_filter: Option<DocumentFormat>,
    #[serde(default)]
    pub root_filter: Option<String>,
}

fn default_search_limit() -> usize {
    DEFAULT_SEARCH_LIMIT
}

fn default_max_hits_per_file() -> usize {
    DEFAULT_MAX_HITS_PER_FILE
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            query: String::new(),
            case_sensitive: false,
            limit: DEFAULT_SEARCH_LIMIT,
            max_hits_per_file: DEFAULT_MAX_HITS_PER_FILE,
            format_filter: None,
            root_filter: None,
        }
    }
}

/// Search hits grouped by matching file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFileGroup {
    pub path: String,
    pub file_name: String,
    pub workspace_root: String,
    pub workspace_name: String,
    pub relative_path: String,
    pub title: String,
    pub format: DocumentFormat,
    pub total_matches: usize,
    pub hits: Vec<SearchHit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchTruncation {
    FileLimit,
    ByteLimit,
    HitLimit,
}

pub const MAX_SKIPPED_ENTRIES: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SkipReason {
    Unreadable,
    Pdf,
    TooLarge,
    Unsupported,
    ByteLimit,
    FileLimit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedEntry {
    pub path: String,
    pub reason: SkipReason,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SearchCoverage {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped_entries: Vec<SkippedEntry>,
    pub skipped_count: usize,
    pub partial_roots: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub partial_epubs: Vec<(String, usize, usize)>,
    pub offline_roots: Vec<String>,
}

impl SearchCoverage {
    fn skip(&mut self, path: &str, reason: SkipReason) {
        self.skipped_count += 1;
        if self.skipped_entries.len() < MAX_SKIPPED_ENTRIES {
            self.skipped_entries.push(SkippedEntry {
                path: path.into(),
                reason,
            });
        }
    }
}

/// Result payload returned by `WorkspaceSearchEngine::search_workspaces`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSearchResponse {
    pub query: String,
    pub groups: Vec<SearchFileGroup>,
    pub total_hits: usize,
    pub matched_files: usize,
    pub searched_files: usize,
    pub skipped_pdf_files: usize,
    pub skipped_large_files: usize,
    #[serde(default)]
    pub skipped_unreadable_files: usize,
    #[serde(default)]
    pub skipped_unsupported_files: usize,
    pub truncated: bool,
    #[serde(default)]
    pub truncation_reasons: BTreeSet<SearchTruncation>,
    pub elapsed_ms: u64,
    #[serde(flatten)]
    pub coverage: SearchCoverage,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    path_key: String,
    size: u64,
    modified: Option<SystemTime>,
    identity: SearchFileIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[allow(dead_code)]
enum SearchFileIdentity {
    Unix {
        device: u64,
        inode: u64,
        change_time_seconds: i64,
        change_time_nanoseconds: i64,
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

fn search_file_identity(file: &File) -> Option<SearchFileIdentity> {
    let meta = file.metadata().ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(SearchFileIdentity::Unix {
            device: meta.dev(),
            inode: meta.ino(),
            change_time_seconds: meta.ctime(),
            change_time_nanoseconds: meta.ctime_nsec(),
        })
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
            return Some(SearchFileIdentity::Windows {
                volume_serial: info.dwVolumeSerialNumber,
                file_index: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
                change_time,
            });
        }
    }
    #[cfg(not(unix))]
    {
        Some(SearchFileIdentity::Fallback {
            created: meta.created().ok(),
        })
    }
}

#[derive(Debug, Clone)]
struct IndexedSection {
    section_index: Option<usize>,
    section_title: Option<String>,
    page: Option<usize>,
    start_line: usize,
    text: String,
}

#[derive(Debug, Clone)]
struct CachedDocumentText {
    epub_coverage: Option<(usize, usize)>,
    title: String,
    sections: Vec<IndexedSection>,
    byte_size: usize,
}

#[derive(Debug, Default)]
struct SearchCache {
    entries: HashMap<CacheKey, Arc<CachedDocumentText>>,
    order: VecDeque<CacheKey>,
    total_bytes: usize,
    indexed_roots: Vec<PathBuf>,
}

impl SearchCache {
    fn get(&mut self, key: &CacheKey) -> Option<Arc<CachedDocumentText>> {
        let found = self.entries.get(key).cloned()?;
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
        Some(found)
    }

    fn contains(&self, key: &CacheKey) -> bool {
        self.entries.contains_key(key)
    }

    fn insert(&mut self, key: CacheKey, doc: Arc<CachedDocumentText>) {
        if doc.byte_size > MAX_CACHE_BYTES / 4 {
            return;
        }
        if let Some(prev) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.byte_size);
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
        }
        while (self.entries.len() >= MAX_CACHE_ENTRIES
            || self.total_bytes.saturating_add(doc.byte_size) > MAX_CACHE_BYTES)
            && !self.order.is_empty()
        {
            if let Some(oldest) = self.order.pop_front() {
                if let Some(evicted) = self.entries.remove(&oldest) {
                    self.total_bytes = self.total_bytes.saturating_sub(evicted.byte_size);
                }
            }
        }
        self.total_bytes = self.total_bytes.saturating_add(doc.byte_size);
        self.order.push_back(key.clone());
        self.entries.insert(key, doc);
    }
}

/// Thread-safe, bounded-cache workspace full-text search engine implementing `SearchEngine`.
#[derive(Debug, Default)]
pub struct WorkspaceSearchEngine {
    cache: Mutex<SearchCache>,
}

impl WorkspaceSearchEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Search across all supplied `(WorkspaceScope, WorkspaceSnapshot)` pairs with optional cancellation.
    pub fn search_workspaces<F>(
        &self,
        workspaces: &[(WorkspaceScope, WorkspaceSnapshot)],
        options: &SearchOptions,
        is_cancelled: F,
    ) -> Result<WorkspaceSearchResponse, CoreError>
    where
        F: Fn() -> bool,
    {
        self.search_selected(workspaces, options, None, is_cancelled)
    }

    /// A retry can only narrow the current workspace trees. Never open a
    /// client-supplied path or bypass format, root, scope and budget checks.
    pub fn search_selected(
        &self,
        workspaces: &[(WorkspaceScope, WorkspaceSnapshot)],
        options: &SearchOptions,
        retry_keys: Option<&HashSet<String>>,
        is_cancelled: impl Fn() -> bool,
    ) -> Result<WorkspaceSearchResponse, CoreError> {
        let start_time = Instant::now();
        let mut coverage = SearchCoverage::default();
        let query = options.query.trim();
        if query.is_empty() || options.limit == 0 {
            return Ok(empty_response(query, start_time));
        }
        if query.chars().count() > MAX_QUERY_CHARS {
            return Err(CoreError::Render(format!(
                "搜索关键词过长（最多 {MAX_QUERY_CHARS} 字符）。"
            )));
        }

        let limit = options.limit.clamp(1, MAX_SEARCH_LIMIT);
        let max_hits_per_file = options.max_hits_per_file.clamp(1, MAX_HITS_PER_FILE_CAP);
        let folded_query = if options.case_sensitive {
            None
        } else {
            Some(fold_for_search(query))
        };

        let resolved_root_filter: Option<PathBuf> = match options
            .root_filter
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw_filter) => {
                let raw_path = Path::new(raw_filter);
                if is_unc_path(raw_path) {
                    return Ok(empty_response(query, start_time));
                }
                if fs::symlink_metadata(raw_path).is_ok_and(|m| m.file_type().is_symlink()) {
                    return Ok(empty_response(query, start_time));
                }
                for (_, snap) in workspaces {
                    if snap.kind == WorkspaceKind::Folder {
                        let ws_root = Path::new(&snap.root_path);
                        if strip_prefix_components(raw_path, ws_root).is_some_and(|rel| {
                            reject_symlink_components_under(ws_root, &rel).is_err()
                        }) {
                            return Ok(empty_response(query, start_time));
                        }
                    }
                }
                let Ok(canon) = canonicalize_local_path(raw_path) else {
                    return Ok(empty_response(query, start_time));
                };
                Some(canon)
            }
            None => None,
        };

        let mut seen_files: HashSet<String> = HashSet::new();
        let mut groups: Vec<SearchFileGroup> = Vec::new();
        let mut total_hits = 0usize;
        let mut searched_files = 0usize;
        let mut skipped_pdf_files = 0usize;
        let mut skipped_large_files = 0usize;
        let mut skipped_unreadable_files = 0usize;
        let mut skipped_unsupported_files = 0usize;
        let mut truncation_reasons = BTreeSet::new();
        let mut unread_scan_bytes = 0u64;

        let mut candidates = Vec::new();
        for (scope, snapshot) in workspaces {
            if is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            if snapshot.kind == WorkspaceKind::SingleFile
                && retry_keys
                    .is_some_and(|keys| !keys.contains(&path_compare_key(&snapshot.root_path)))
            {
                continue;
            }
            let ws_root_canon =
                if snapshot.kind == WorkspaceKind::SingleFile && resolved_root_filter.is_none() {
                    PathBuf::from(&snapshot.root_path)
                } else {
                    canonical_display_path(Path::new(&snapshot.root_path))
                };
            if let Some(ref filter_canon) = resolved_root_filter {
                let matches_root = paths_equal(&ws_root_canon, filter_canon)
                    || (snapshot.kind == WorkspaceKind::Folder
                        && path_is_within(filter_canon, &ws_root_canon));
                if !matches_root {
                    continue;
                }
            }

            if snapshot.truncated {
                coverage.partial_roots.push(snapshot.root_path.clone());
            }
            let ws_root_canon = Arc::new(ws_root_canon);
            let mut file_nodes = Vec::new();
            collect_file_nodes(&snapshot.tree, &mut file_nodes);

            for node in file_nodes {
                if is_cancelled() {
                    return Err(CoreError::Cancelled);
                }

                let node_path = Path::new(&node.path);
                if is_unc_path(node_path)
                    || retry_keys.is_some_and(|keys| !keys.contains(&path_compare_key(&node.path)))
                {
                    continue;
                }
                candidates.push(Candidate {
                    scope,
                    snapshot,
                    node,
                    root: ws_root_canon.clone(),
                    within: resolved_root_filter.as_deref(),
                    filter: options.format_filter,
                });
            }
        }
        std::thread::scope(|pool| -> Result<(), CoreError> {
            for result in preflight::ordered(pool, candidates.into_iter())? {
                if is_cancelled() {
                    return Err(CoreError::Cancelled);
                }
                let (
                    Candidate {
                        scope,
                        snapshot,
                        node,
                        root: ws_root_canon,
                        ..
                    },
                    probe,
                ) = result?;
                let node_path = Path::new(&node.path);
                // A file may vanish between snapshot and search. Only report
                // paths from this authorized tree and within the requested scope.
                let mut note_unreadable = || {
                    if scope.allows_document(node_path)
                        && options
                            .format_filter
                            .is_none_or(|f| DocumentFormat::from_path(node_path) == Some(f))
                        && resolved_root_filter
                            .as_ref()
                            .is_none_or(|root| path_is_within(node_path, root))
                        && seen_files.insert(path_compare_key(&node.path))
                    {
                        skipped_unreadable_files += 1;
                        coverage.skip(&node.path, SkipReason::Unreadable);
                    }
                };
                let (canonical, format, handle) = match probe {
                    Probe::Ready {
                        canonical,
                        format,
                        handle,
                    } => (canonical, format, handle),
                    Probe::Skip => continue,
                    Probe::Unreadable => {
                        note_unreadable();
                        continue;
                    }
                };
                let canonical_display = normalize_display_path(&canonical);
                let dedup_key = path_compare_key(&canonical_display);
                if !seen_files.insert(dedup_key.clone()) {
                    continue;
                }

                if format == DocumentFormat::Cbz {
                    skipped_unsupported_files += 1;
                    coverage.skip(&canonical_display, SkipReason::Unsupported);
                    continue;
                }
                if searched_files >= MAX_SEARCH_FILES {
                    truncation_reasons.insert(SearchTruncation::FileLimit);
                    coverage.skip(&canonical_display, SkipReason::FileLimit);
                    break;
                }

                let Some(file) = handle else {
                    skipped_unreadable_files += 1;
                    coverage.skip(&canonical_display, SkipReason::Unreadable);
                    continue;
                };
                let Ok(meta) = file.metadata() else {
                    skipped_unreadable_files += 1;
                    coverage.skip(&canonical_display, SkipReason::Unreadable);
                    continue;
                };
                let file_size = meta.len();
                let max_bytes = match format {
                    DocumentFormat::Markdown => MAX_DOCUMENT_BYTES,
                    DocumentFormat::PlainText => MAX_TXT_SEARCH_BYTES,
                    DocumentFormat::Tabular => MAX_TABULAR_SEARCH_BYTES,
                    DocumentFormat::Html => MAX_HTML_SEARCH_BYTES,
                    DocumentFormat::Docx => MAX_DOCX_SEARCH_BYTES,
                    DocumentFormat::Xlsx => MAX_XLSX_SEARCH_BYTES,
                    DocumentFormat::Pptx => MAX_PPTX_SEARCH_BYTES,
                    DocumentFormat::Epub => MAX_EPUB_SEARCH_BYTES,
                    DocumentFormat::Mobi => MAX_MOBI_SEARCH_BYTES,
                    DocumentFormat::Pdf => MAX_PDF_SEARCH_BYTES,
                    DocumentFormat::Cbz => 0,
                };
                if file_size > max_bytes {
                    skipped_large_files += 1;
                    coverage.skip(&canonical_display, SkipReason::TooLarge);
                    continue;
                }

                let modified = meta.modified().ok();
                let Some(identity) = search_file_identity(&file) else {
                    skipped_unreadable_files += 1;
                    coverage.skip(&canonical_display, SkipReason::Unreadable);
                    continue;
                };
                let cache_key = CacheKey {
                    path_key: dedup_key,
                    size: file_size,
                    modified,
                    identity,
                };

                let cached = self
                    .cache
                    .lock()
                    .ok()
                    .and_then(|mut guard| guard.get(&cache_key));

                let doc_text = match cached {
                    Some(hit) => hit,
                    None => {
                        if unread_scan_bytes.saturating_add(file_size) > MAX_UNREAD_SCAN_BYTES {
                            // Continue so already-cached or smaller files can still be searched.
                            truncation_reasons.insert(SearchTruncation::ByteLimit);
                            coverage.skip(&canonical_display, SkipReason::ByteLimit);
                            continue;
                        }
                        let (extracted, decompressed_bytes) = match extract_document_text(
                            file,
                            &canonical,
                            format,
                            max_bytes,
                            &is_cancelled,
                        ) {
                            Ok((doc, raw_bytes)) => (Arc::new(doc), raw_bytes),
                            Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
                            Err(_) => {
                                if format == DocumentFormat::Pdf {
                                    skipped_pdf_files += 1;
                                    coverage.skip(&canonical_display, SkipReason::Pdf);
                                } else {
                                    skipped_unreadable_files += 1;
                                    coverage.skip(&canonical_display, SkipReason::Unreadable);
                                }
                                unread_scan_bytes = unread_scan_bytes.saturating_add(file_size);
                                continue;
                            }
                        };
                        if format == DocumentFormat::Pdf && extracted.sections.is_empty() {
                            skipped_pdf_files += 1;
                            coverage.skip(&canonical_display, SkipReason::Pdf);
                            unread_scan_bytes = unread_scan_bytes.saturating_add(file_size);
                            continue;
                        }
                        unread_scan_bytes =
                            unread_scan_bytes.saturating_add(file_size.max(decompressed_bytes));
                        if let Ok(mut guard) = self.cache.lock() {
                            guard.insert(cache_key, Arc::clone(&extracted));
                        }
                        extracted
                    }
                };

                searched_files += 1;

                if let Some((complete, total)) = doc_text.epub_coverage {
                    if complete < total && coverage.partial_epubs.len() < MAX_SKIPPED_ENTRIES {
                        coverage
                            .partial_epubs
                            .push((canonical_display.clone(), complete, total));
                    }
                }
                let remaining_global = limit.saturating_sub(total_hits);
                let hit_budget = remaining_global.min(max_hits_per_file);
                let (file_hits, file_total_matches, file_matched_lines) = search_indexed_document(
                    &canonical_display,
                    &node.name,
                    &doc_text,
                    format,
                    query,
                    folded_query.as_deref(),
                    options.case_sensitive,
                    hit_budget,
                    &is_cancelled,
                )?;

                if file_total_matches > 0 {
                    if remaining_global == 0 {
                        truncation_reasons.insert(SearchTruncation::HitLimit);
                        break;
                    }
                    total_hits += file_hits.len();
                    // A hit is emitted once per matching line (not per occurrence), so compare
                    // against matched lines: a single line with repeated occurrences is fully
                    // represented and must not be reported as truncated. Whenever the returned
                    // hits omit matching lines — including the per-file `max_hits_per_file`
                    // cap, not only a nearly exhausted global limit — the result is partial.
                    if file_hits.len() < file_matched_lines {
                        truncation_reasons.insert(SearchTruncation::HitLimit);
                    }
                    let relative_path = if snapshot.kind == WorkspaceKind::Folder {
                        strip_prefix_components(&canonical, &ws_root_canon)
                            .map(|rel| normalize_display_path(&rel).replace('\\', "/"))
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| node.name.clone())
                    } else {
                        node.name.clone()
                    };

                    groups.push(SearchFileGroup {
                        path: canonical_display,
                        file_name: node.name.clone(),
                        workspace_root: snapshot.root_path.clone(),
                        workspace_name: snapshot.display_name.clone(),
                        relative_path,
                        title: doc_text.title.clone(),
                        format,
                        total_matches: file_total_matches,
                        hits: file_hits,
                    });
                    if total_hits >= limit
                        && truncation_reasons.contains(&SearchTruncation::HitLimit)
                    {
                        break;
                    }
                }
            }
            Ok(())
        })?;

        if is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        groups.sort_by(|a, b| {
            b.total_matches
                .cmp(&a.total_matches)
                .then_with(|| a.file_name.to_lowercase().cmp(&b.file_name.to_lowercase()))
        });
        let matched_files = groups.len();

        Ok(WorkspaceSearchResponse {
            query: query.to_string(),
            groups,
            total_hits,
            matched_files,
            searched_files,
            skipped_pdf_files,
            skipped_large_files,
            skipped_unreadable_files,
            skipped_unsupported_files,
            truncated: !truncation_reasons.is_empty(),
            truncation_reasons,
            coverage,
            elapsed_ms: start_time.elapsed().as_millis() as u64,
        })
    }
}

fn empty_response(query: &str, start_time: Instant) -> WorkspaceSearchResponse {
    WorkspaceSearchResponse {
        query: query.to_string(),
        groups: Vec::new(),
        total_hits: 0,
        matched_files: 0,
        searched_files: 0,
        skipped_pdf_files: 0,
        skipped_large_files: 0,
        skipped_unreadable_files: 0,
        skipped_unsupported_files: 0,
        truncated: false,
        truncation_reasons: BTreeSet::new(),
        coverage: SearchCoverage::default(),
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    }
}

impl SearchEngine for WorkspaceSearchEngine {
    fn index_workspace(&self, root: &Path) -> Result<(), CoreError> {
        let snapshot = open_target(root)?;
        let canonical = canonicalize_local_path(Path::new(&snapshot.root_path))?;
        let scope = WorkspaceScope::from_snapshot(&snapshot)?;

        let mut file_nodes = Vec::new();
        collect_file_nodes(&snapshot.tree, &mut file_nodes);

        let mut indexed_files = 0usize;
        let mut indexed_bytes = 0u64;
        for node in file_nodes {
            if indexed_files >= MAX_SEARCH_FILES {
                break;
            }
            let p = Path::new(&node.path);
            if snapshot.kind == WorkspaceKind::Folder
                && strip_prefix_components(p, &canonical)
                    .is_some_and(|rel| reject_symlink_components_under(&canonical, &rel).is_err())
            {
                continue;
            }
            if is_unc_path(p) || fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
                continue;
            }
            let Ok(doc_canon) = canonicalize_local_path(p) else {
                continue;
            };
            if !doc_canon.is_file() || !scope.allows_document(&doc_canon) {
                continue;
            }
            if snapshot.kind == WorkspaceKind::Folder
                && path_has_ignored_dir_relative_to(&doc_canon, scope.asset_root())
            {
                continue;
            }
            let Some(format) = DocumentFormat::from_path(&doc_canon) else {
                continue;
            };
            if format == DocumentFormat::Cbz {
                continue;
            }
            let Ok(file) = open_verified_canonical_file(&doc_canon) else {
                continue;
            };
            let Ok(meta) = file.metadata() else {
                continue;
            };
            let max_bytes = match format {
                DocumentFormat::Markdown => MAX_DOCUMENT_BYTES,
                DocumentFormat::PlainText => MAX_TXT_SEARCH_BYTES,
                DocumentFormat::Tabular => MAX_TABULAR_SEARCH_BYTES,
                DocumentFormat::Html => MAX_HTML_SEARCH_BYTES,
                DocumentFormat::Docx => MAX_DOCX_SEARCH_BYTES,
                DocumentFormat::Xlsx => MAX_XLSX_SEARCH_BYTES,
                DocumentFormat::Pptx => MAX_PPTX_SEARCH_BYTES,
                DocumentFormat::Epub => MAX_EPUB_SEARCH_BYTES,
                DocumentFormat::Mobi => MAX_MOBI_SEARCH_BYTES,
                DocumentFormat::Pdf => MAX_PDF_SEARCH_BYTES,
                DocumentFormat::Cbz => 0,
            };
            if meta.len() > max_bytes
                || indexed_bytes.saturating_add(meta.len()) > MAX_UNREAD_SCAN_BYTES
            {
                continue;
            }
            let Some(identity) = search_file_identity(&file) else {
                continue;
            };
            let key = CacheKey {
                path_key: path_compare_key(&normalize_display_path(&doc_canon)),
                size: meta.len(),
                modified: meta.modified().ok(),
                identity,
            };
            indexed_files += 1;
            let already_cached = self
                .cache
                .lock()
                .ok()
                .is_some_and(|guard| guard.contains(&key));
            if already_cached {
                continue;
            }
            indexed_bytes = indexed_bytes.saturating_add(meta.len());
            if let Ok((doc_text, decompressed_bytes)) =
                extract_document_text(file, &doc_canon, format, max_bytes, &|| false)
            {
                indexed_bytes =
                    indexed_bytes.saturating_add(decompressed_bytes.saturating_sub(meta.len()));
                if let Ok(mut guard) = self.cache.lock() {
                    guard.insert(key, Arc::new(doc_text));
                }
            }
        }

        if let Ok(mut guard) = self.cache.lock() {
            if !guard
                .indexed_roots
                .iter()
                .any(|existing| paths_equal(existing, &canonical))
            {
                guard.indexed_roots.push(canonical);
            }
        }
        Ok(())
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, CoreError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let roots: Vec<PathBuf> = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .indexed_roots
            .clone();

        let mut workspaces = Vec::new();
        for root in roots {
            if let Ok(snapshot) = open_target(&root) {
                if let Ok(scope) = WorkspaceScope::from_snapshot(&snapshot) {
                    workspaces.push((scope, snapshot));
                }
            }
        }

        let response = self.search_workspaces(
            &workspaces,
            &SearchOptions {
                query: query.to_string(),
                limit,
                max_hits_per_file: limit,
                ..SearchOptions::default()
            },
            || false,
        )?;
        Ok(response.groups.into_iter().flat_map(|g| g.hits).collect())
    }
}

fn collect_file_nodes<'a>(nodes: &'a [WorkspaceNode], out: &mut Vec<&'a WorkspaceNode>) {
    for node in nodes {
        if node.is_dir {
            collect_file_nodes(&node.children, out);
        } else {
            out.push(node);
        }
    }
}

fn extract_document_text<F>(
    file: File,
    canonical: &Path,
    format: DocumentFormat,
    max_bytes: u64,
    is_cancelled: &F,
) -> Result<(CachedDocumentText, u64), CoreError>
where
    F: Fn() -> bool,
{
    match format {
        DocumentFormat::Markdown => {
            let bytes = read_file_bounded_from_file(file, canonical, max_bytes)?;
            let raw_bytes = bytes.len() as u64;
            let text = String::from_utf8(bytes)
                .map_err(|_| CoreError::NotUtf8(normalize_display_path(canonical)))?;
            let clean = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let title = extract_markdown_title(clean, canonical);
            let normalized = if clean.contains('\r') {
                clean.replace("\r\n", "\n").replace('\r', "\n")
            } else {
                clean.to_string()
            };
            let byte_size = normalized.len();
            Ok((
                CachedDocumentText {
                    epub_coverage: None,
                    title,
                    sections: vec![IndexedSection {
                        section_index: None,
                        section_title: None,
                        page: None,
                        start_line: 1,
                        text: normalized,
                    }],
                    byte_size,
                },
                raw_bytes,
            ))
        }
        DocumentFormat::PlainText => {
            let bytes = read_file_bounded_from_file(file, canonical, max_bytes)?;
            let raw_bytes = bytes.len() as u64;
            let (title, txt_sections) = extract_txt_searchable_sections(&bytes, Some(canonical));
            let mut byte_size = 0usize;
            let sections = txt_sections
                .into_iter()
                .map(|s| {
                    byte_size = byte_size.saturating_add(s.text.len());
                    IndexedSection {
                        section_index: s.section_index,
                        section_title: s.title,
                        page: None,
                        start_line: s.start_line,
                        text: s.text,
                    }
                })
                .collect();
            Ok((
                CachedDocumentText {
                    epub_coverage: None,
                    title,
                    sections,
                    byte_size,
                },
                raw_bytes,
            ))
        }
        DocumentFormat::Tabular => {
            let bytes = read_file_bounded_from_file(file, canonical, max_bytes)?;
            let raw_bytes = bytes.len() as u64;
            let (title, tab_sections) =
                extract_tabular_searchable_sections(&bytes, Some(canonical));
            let mut byte_size = 0usize;
            let sections = tab_sections
                .into_iter()
                .map(|s| {
                    byte_size = byte_size.saturating_add(s.text.len());
                    IndexedSection {
                        section_index: s.section_index,
                        section_title: s.title,
                        page: None,
                        start_line: s.start_line,
                        text: s.text,
                    }
                })
                .collect();
            Ok((
                CachedDocumentText {
                    epub_coverage: None,
                    title,
                    sections,
                    byte_size,
                },
                raw_bytes,
            ))
        }
        DocumentFormat::Html => {
            let bytes = read_file_bounded_from_file(file, canonical, max_bytes)?;
            let raw_bytes = bytes.len() as u64;
            let (title, plain_text) = extract_html_searchable_text(&bytes, Some(canonical));
            let byte_size = plain_text.len();
            Ok((
                CachedDocumentText {
                    epub_coverage: None,
                    title,
                    sections: vec![IndexedSection {
                        section_index: None,
                        section_title: None,
                        page: None,
                        start_line: 1,
                        text: plain_text,
                    }],
                    byte_size,
                },
                raw_bytes,
            ))
        }
        DocumentFormat::Docx => {
            let (title, docx_sections, raw_bytes) =
                extract_docx_searchable_sections_from_file(file, canonical, is_cancelled)?;
            let mut byte_size = 0usize;
            let sections = docx_sections
                .into_iter()
                .map(|s| {
                    byte_size = byte_size.saturating_add(s.text.len());
                    IndexedSection {
                        section_index: s.section_index,
                        section_title: s.title,
                        page: None,
                        start_line: s.start_line,
                        text: s.text,
                    }
                })
                .collect();
            Ok((
                CachedDocumentText {
                    epub_coverage: None,
                    title,
                    sections,
                    byte_size,
                },
                raw_bytes,
            ))
        }
        DocumentFormat::Xlsx => {
            let (title, xlsx_sections, raw_bytes) =
                extract_xlsx_searchable_sections_from_file(file, canonical, is_cancelled)?;
            let mut byte_size = 0usize;
            let sections = xlsx_sections
                .into_iter()
                .map(|s| {
                    byte_size = byte_size.saturating_add(s.text.len());
                    IndexedSection {
                        section_index: s.section_index,
                        section_title: s.title,
                        page: None,
                        start_line: s.start_line,
                        text: s.text,
                    }
                })
                .collect();
            Ok((
                CachedDocumentText {
                    epub_coverage: None,
                    title,
                    sections,
                    byte_size,
                },
                raw_bytes,
            ))
        }
        DocumentFormat::Pptx => {
            let (title, pptx_sections, raw_bytes) =
                extract_pptx_searchable_sections_from_file(file, canonical, is_cancelled)?;
            let mut byte_size = 0usize;
            let sections = pptx_sections
                .into_iter()
                .map(|s| {
                    byte_size = byte_size.saturating_add(s.text.len());
                    IndexedSection {
                        section_index: s.section_index,
                        section_title: s.title,
                        page: None,
                        start_line: s.start_line,
                        text: s.text,
                    }
                })
                .collect();
            Ok((
                CachedDocumentText {
                    epub_coverage: None,
                    title,
                    sections,
                    byte_size,
                },
                raw_bytes,
            ))
        }
        DocumentFormat::Epub => {
            let result = extract_epub_searchable_chapters_from_file(file, canonical, is_cancelled)?;
            let (title, chapters, raw_bytes) = (result.title, result.chapters, result.bytes);
            let mut byte_size = 0usize;
            let sections = chapters
                .into_iter()
                .map(|c| {
                    byte_size = byte_size.saturating_add(c.text.len());
                    IndexedSection {
                        section_index: Some(c.section_index),
                        section_title: Some(c.title),
                        page: None,
                        start_line: 1,
                        text: c.text,
                    }
                })
                .collect();
            Ok((
                CachedDocumentText {
                    epub_coverage: Some((result.complete, result.total)),
                    title,
                    sections,
                    byte_size,
                },
                raw_bytes,
            ))
        }
        DocumentFormat::Mobi => {
            let (title, mobi_sections, raw_bytes) =
                extract_mobi_searchable_sections_from_file(file, canonical, is_cancelled)?;
            let mut byte_size = 0usize;
            let sections = mobi_sections
                .into_iter()
                .map(|s| {
                    byte_size = byte_size.saturating_add(s.text.len());
                    IndexedSection {
                        section_index: Some(s.section_index),
                        section_title: Some(s.title),
                        page: None,
                        start_line: 1,
                        text: s.text,
                    }
                })
                .collect();
            Ok((
                CachedDocumentText {
                    epub_coverage: None,
                    title,
                    sections,
                    byte_size,
                },
                raw_bytes,
            ))
        }
        DocumentFormat::Pdf => {
            if is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            let bytes = read_file_bounded_from_file(file, canonical, max_bytes)?;
            if is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            let raw_bytes = bytes.len() as u64;
            let pages = extract_pdf_pages_text_from_bytes_cancellable(&bytes, is_cancelled)?;
            let title = canonical
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Untitled".to_string());
            let mut byte_size = 0usize;
            let sections = pages
                .into_iter()
                .map(|(page_num, text)| {
                    byte_size = byte_size.saturating_add(text.len());
                    IndexedSection {
                        section_index: Some(page_num.saturating_sub(1)),
                        section_title: Some(format!("第 {page_num} 页")),
                        page: Some(page_num),
                        start_line: 1,
                        text,
                    }
                })
                .collect();
            Ok((
                CachedDocumentText {
                    epub_coverage: None,
                    title,
                    sections,
                    byte_size,
                },
                raw_bytes,
            ))
        }
        DocumentFormat::Cbz => Ok((
            CachedDocumentText {
                epub_coverage: None,
                title: String::new(),
                sections: Vec::new(),
                byte_size: 0,
            },
            0,
        )),
    }
}

fn extract_markdown_title(source: &str, path: &Path) -> String {
    let mut active_fence: Option<(char, usize)> = None;
    for line in source.lines() {
        let trimmed = line.trim_start();
        if let Some((fence_char, fence_len)) = active_fence {
            let count = trimmed.chars().take_while(|&c| c == fence_char).count();
            if count >= fence_len && trimmed[count * fence_char.len_utf8()..].trim().is_empty() {
                active_fence = None;
            }
            continue;
        }
        if let Some(first) = trimmed.chars().next() {
            if first == '`' || first == '~' {
                let count = trimmed.chars().take_while(|&c| c == first).count();
                if count >= 3 {
                    active_fence = Some((first, count));
                    continue;
                }
            }
        }
        if let Some(rest) = trimmed.strip_prefix("# ") {
            let heading = rest.trim().trim_end_matches('#').trim();
            if !heading.is_empty() {
                return heading.to_string();
            }
        }
    }
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Untitled".to_string())
}

#[allow(clippy::too_many_arguments)]
fn search_indexed_document<F>(
    path: &str,
    file_name: &str,
    doc: &CachedDocumentText,
    format: DocumentFormat,
    query: &str,
    folded_query: Option<&str>,
    case_sensitive: bool,
    hit_budget: usize,
    is_cancelled: &F,
) -> Result<(Vec<SearchHit>, usize, usize), CoreError>
where
    F: Fn() -> bool,
{
    let mut hits: Vec<SearchHit> = Vec::new();
    let mut total_matches = 0usize;
    let mut matched_lines = 0usize;
    let mut lines_scanned = 0usize;

    for section in &doc.sections {
        let mut prev_non_empty: VecDeque<String> = VecDeque::with_capacity(CONTEXT_LINES_COUNT);
        let mut pending_after: Vec<(usize, usize)> = Vec::new(); // (hit_index, remaining_needed)

        for (rel_idx, line) in section.text.split('\n').enumerate() {
            lines_scanned += 1;
            if lines_scanned.is_multiple_of(CANCEL_CHECK_LINE_INTERVAL) && is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            let trimmed_non_empty = !line.trim().is_empty();
            if trimmed_non_empty && !pending_after.is_empty() {
                let ctx_line = truncate_context_line(line);
                pending_after.retain_mut(|(hit_idx, rem)| {
                    hits[*hit_idx].context_after.push(ctx_line.clone());
                    *rem -= 1;
                    *rem > 0
                });
            }
            if !line.is_empty() {
                let line_no = section.start_line.saturating_add(rel_idx);
                let (match_count, first_span) =
                    find_match_count_and_first(line, query, folded_query, case_sensitive);
                if match_count > 0 {
                    total_matches = total_matches.saturating_add(match_count);
                    matched_lines = matched_lines.saturating_add(1);

                    if hits.len() < hit_budget {
                        if let Some((m_start, m_end)) = first_span {
                            let (snippet_before, snippet_match, snippet_after) =
                                build_snippet_parts(line, m_start, m_end);
                            let snippet = format!("{snippet_before}{snippet_match}{snippet_after}");
                            let context_before: Vec<String> =
                                prev_non_empty.iter().cloned().collect();
                            let hit_idx = hits.len();
                            hits.push(SearchHit {
                                path: path.to_string(),
                                file_name: file_name.to_string(),
                                title: doc.title.clone(),
                                format,
                                line: line_no,
                                section_index: section.section_index,
                                section_title: section.section_title.clone(),
                                page: section.page,
                                context_before,
                                context_after: Vec::with_capacity(CONTEXT_LINES_COUNT),
                                snippet,
                                snippet_before,
                                snippet_match,
                                snippet_after,
                            });
                            pending_after.push((hit_idx, CONTEXT_LINES_COUNT));
                        }
                    }
                }
            }
            if trimmed_non_empty {
                if prev_non_empty.len() == CONTEXT_LINES_COUNT {
                    prev_non_empty.pop_front();
                }
                prev_non_empty.push_back(truncate_context_line(line));
            }
        }
    }

    Ok((hits, total_matches, matched_lines))
}

fn truncate_context_line(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= CONTEXT_LINE_MAX_CHARS {
        return trimmed.to_string();
    }
    let mut out = String::new();
    for ch in trimmed.chars().take(CONTEXT_LINE_MAX_CHARS) {
        out.push(ch);
    }
    out.push('…');
    out
}

fn fold_char_for_search(ch: char) -> impl Iterator<Item = char> {
    let normalized = if ch == 'ς' { 'σ' } else { ch };
    normalized
        .to_lowercase()
        .map(|c| if c == 'ς' { 'σ' } else { c })
}

fn fold_for_search(input: &str) -> String {
    if input.is_ascii() {
        return input.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        for lc in fold_char_for_search(ch) {
            out.push(lc);
        }
    }
    out
}

/// Find non-overlapping `(orig_start_byte, orig_end_byte)` spans in `line` without ever slicing
/// `line` with byte offsets from a lowercased copy (safe for Unicode length-changing folds like `İ`/`ß`).
/// The public-to-tests wrapper collects spans; production search uses the bounded summary below.
#[cfg(test)]
fn find_match_byte_spans(
    line: &str,
    query: &str,
    folded_query: Option<&str>,
    case_sensitive: bool,
) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    scan_match_byte_spans(line, query, folded_query, case_sensitive, |span| {
        spans.push(span)
    });
    spans
}

fn find_match_count_and_first(
    line: &str,
    query: &str,
    folded_query: Option<&str>,
    case_sensitive: bool,
) -> (usize, Option<(usize, usize)>) {
    let mut first = None;
    let count = scan_match_byte_spans(line, query, folded_query, case_sensitive, |span| {
        if first.is_none() {
            first = Some(span);
        }
    });
    (count, first)
}

fn scan_match_byte_spans<F>(
    line: &str,
    query: &str,
    folded_query: Option<&str>,
    case_sensitive: bool,
    mut visit: F,
) -> usize
where
    F: FnMut((usize, usize)),
{
    let mut count = 0usize;
    let mut record = |span| {
        count = count.saturating_add(1);
        visit(span);
    };
    if query.is_empty() || line.is_empty() {
        return 0;
    }

    if case_sensitive || folded_query.is_none() {
        let mut from = 0usize;
        while let Some(rel) = line[from..].find(query) {
            let start = from + rel;
            let end = start + query.len();
            record((start, end));
            from = end;
        }
        return count;
    }

    let needle = folded_query.expect("checked above");
    if needle.is_empty() {
        return 0;
    }

    // Fast ASCII path avoids allocating `byte_to_orig`.
    if line.is_ascii() && needle.is_ascii() {
        let folded = line.to_ascii_lowercase();
        let mut from = 0usize;
        while let Some(rel) = folded[from..].find(needle) {
            let start = from + rel;
            let end = start + needle.len();
            record((start, end));
            from = end;
        }
        return count;
    }

    let folded = fold_for_search(line);
    if !folded.contains(needle) {
        return 0;
    }

    // Streaming O(1)-memory char-boundary cursor for non-ASCII case folding.
    #[derive(Clone)]
    struct FoldCursor<'a> {
        iter: std::str::CharIndices<'a>,
        f_start: usize,
        f_end: usize,
        o_start: usize,
        o_end: usize,
        done: bool,
    }

    impl<'a> FoldCursor<'a> {
        fn new(line: &'a str) -> Self {
            let mut cur = Self {
                iter: line.char_indices(),
                f_start: 0,
                f_end: 0,
                o_start: 0,
                o_end: 0,
                done: false,
            };
            cur.step();
            cur
        }

        fn step(&mut self) {
            if let Some((orig_start, ch)) = self.iter.next() {
                let mut folded_len = 0usize;
                for lc in fold_char_for_search(ch) {
                    folded_len += lc.len_utf8();
                }
                self.f_start = self.f_end;
                self.f_end = self.f_start + folded_len;
                self.o_start = orig_start;
                self.o_end = orig_start + ch.len_utf8();
            } else {
                self.done = true;
            }
        }

        fn advance_to_start(&mut self, target_f: usize) {
            while !self.done && self.f_end <= target_f {
                self.step();
            }
        }
    }

    let mut start_cur = FoldCursor::new(line);
    let mut from = 0usize;
    while let Some(rel) = folded[from..].find(needle) {
        let f_start = from + rel;
        let f_end = f_start + needle.len();
        start_cur.advance_to_start(f_start);
        if start_cur.done || start_cur.f_start != f_start {
            let step_bytes = folded[f_start..].chars().next().map_or(1, char::len_utf8);
            from = f_start + step_bytes;
            continue;
        }
        let mut end_cur = start_cur.clone();
        while !end_cur.done && end_cur.f_end < f_end {
            end_cur.step();
        }
        if !end_cur.done && end_cur.f_end == f_end {
            let o_start = start_cur.o_start;
            let o_end = end_cur.o_end;
            if line.is_char_boundary(o_start) && line.is_char_boundary(o_end) && o_start < o_end {
                record((o_start, o_end));
            }
            from = f_end;
        } else {
            let step_bytes = folded[f_start..].chars().next().map_or(1, char::len_utf8);
            from = f_start + step_bytes;
        }
    }

    count
}

fn build_snippet_parts(line: &str, m_start: usize, m_end: usize) -> (String, String, String) {
    let raw_before = &line[..m_start];
    let raw_match = &line[m_start..m_end];
    let raw_after = &line[m_end..];

    let snippet_before = match raw_before.char_indices().rev().nth(SNIPPET_BEFORE_CHARS) {
        Some((cut_idx, ch)) => {
            let start = cut_idx + ch.len_utf8();
            format!("…{}", raw_before[start..].trim_start())
        }
        None => raw_before.trim_start().to_string(),
    };

    let snippet_after = match raw_after.char_indices().nth(SNIPPET_AFTER_CHARS) {
        Some((cut_idx, _)) => format!("{}…", raw_after[..cut_idx].trim_end()),
        None => raw_after.trim_end().to_string(),
    };

    (snippet_before, raw_match.to_string(), snippet_after)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    use super::*;
    use crate::plaintext::TXT_SECTION_THRESHOLD_BYTES;

    fn make_epub(path: &Path) {
        let file = fs::File::create(path).unwrap();
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default();

        zip.start_file("META-INF/container.xml", opts).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#,
        )
        .unwrap();

        zip.start_file("OEBPS/content.opf", opts).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<package version="2.0" xmlns="http://www.idpf.org/2007/opf">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Test Novel</dc:title>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
  </manifest>
  <spine toc="ncx">
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>"#,
        )
        .unwrap();

        zip.start_file("OEBPS/toc.ncx", opts).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <navMap>
    <navPoint id="n1" playOrder="1"><navLabel><text>Intro</text></navLabel><content src="ch1.xhtml"/></navPoint>
    <navPoint id="n2" playOrder="2"><navLabel><text>Climax</text></navLabel><content src="ch2.xhtml"/></navPoint>
  </navMap>
</ncx>"#,
        )
        .unwrap();

        zip.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        zip.write_all(
            br#"<html><head><title>Ch1</title></head><body><script src="x.js" /><p title="a > leakedAttr">The quick
brown fox.</p><table><tr><td>Alice</td><td>Smith</td></tr></table><script>var secretToken = 'hidden';</script></body></html>"#,
        )
        .unwrap();

        zip.start_file("OEBPS/ch2.xhtml", opts).unwrap();
        zip.write_all(
            br#"<html><body><style>.x{content:'hidden'}</style><p>Here lies the Constellation clue &amp; secret.</p></body></html>"#,
        )
        .unwrap();

        zip.finish().unwrap();
    }

    fn ws_pair(path: &Path) -> (WorkspaceScope, WorkspaceSnapshot) {
        let snapshot = open_target(path).unwrap();
        let scope = WorkspaceScope::from_snapshot(&snapshot).unwrap();
        (scope, snapshot)
    }

    #[test]
    fn parallel_checks_preserve_order_limits_retry_filters_and_cancel() {
        let temp = TempDir::new().unwrap();
        for i in 0..50 {
            fs::write(temp.path().join(format!("{i:02}.md")), "needle").unwrap();
        }
        let pairs = [ws_pair(temp.path())];
        let options = SearchOptions {
            query: "needle".into(),
            limit: 3,
            ..Default::default()
        };
        let engine = WorkspaceSearchEngine::new();
        let hits = engine
            .search_workspaces(&pairs, &options, || false)
            .unwrap();
        let names: Vec<_> = hits.groups.iter().map(|g| g.file_name.as_str()).collect();
        assert_eq!(names, ["00.md", "01.md", "02.md"]);
        assert!(hits
            .truncation_reasons
            .contains(&SearchTruncation::HitLimit));
        let keys = pairs[0].1.visible_file_keys();
        let retry: HashSet<_> = keys.into_iter().filter(|p| p.ends_with("49.md")).collect();
        let one = engine
            .search_selected(&pairs, &options, Some(&retry), || false)
            .unwrap();
        assert_eq!(one.searched_files, 1);
        assert_eq!(one.groups[0].file_name, "49.md");
        let checks = std::cell::Cell::new(0usize);
        let result = engine.search_workspaces(&pairs, &options, || {
            checks.set(checks.get() + 1);
            checks.get() > 52
        });
        assert!(matches!(result, Err(CoreError::Cancelled)));
        let again = engine
            .search_workspaces(&pairs, &options, || false)
            .unwrap();
        assert_eq!(again.total_hits, 3);
    }

    #[test]
    fn searches_markdown_cjk_and_case_sensitivity() {
        let temp = TempDir::new().unwrap();
        let md = temp.path().join("guide.md");
        fs::write(
            &md,
            "```bash\n# not a title\n```\n\n# 阅读指南\n\n第一行包含 ReedCore 引擎。\n第二行包含 reedcore 说明。\n",
        )
        .unwrap();

        let engine = WorkspaceSearchEngine::new();
        let workspaces = vec![ws_pair(temp.path())];

        let ci = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "reedcore".into(),
                    case_sensitive: false,
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(ci.total_hits, 2);
        assert_eq!(ci.groups[0].title, "阅读指南");
        assert_eq!(ci.groups[0].hits[0].line, 7);
        assert_eq!(ci.groups[0].hits[0].snippet_match, "ReedCore");

        let cs = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "ReedCore".into(),
                    case_sensitive: true,
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(cs.total_hits, 1);
        assert_eq!(cs.groups[0].hits[0].line, 7);
    }

    #[test]
    fn handles_unicode_case_folding_greek_sigma_and_expansion_boundaries() {
        let line = "Prefix İstanbul xİ middle ΧΑΟΣ Straße suffix";
        let needle_istanbul = fold_for_search("istanbul");
        assert!(find_match_byte_spans(line, "istanbul", Some(&needle_istanbul), false).is_empty());

        // Partial match ending mid-expansion of 'İ' -> "i\u{307}" must NOT match.
        let needle_xi = fold_for_search("xi");
        assert!(find_match_byte_spans(line, "xi", Some(&needle_xi), false).is_empty());

        // Greek final sigma must fold identically in both query and line.
        let needle_greek = fold_for_search("ΧΑΟΣ");
        let greek_spans = find_match_byte_spans(line, "ΧΑΟΣ", Some(&needle_greek), false);
        assert_eq!(greek_spans.len(), 1);
        assert_eq!(&line[greek_spans[0].0..greek_spans[0].1], "ΧΑΟΣ");

        let needle_end = fold_for_search("suffix");
        let spans_end = find_match_byte_spans(line, "suffix", Some(&needle_end), false);
        assert_eq!(spans_end.len(), 1);
        assert_eq!(&line[spans_end[0].0..spans_end[0].1], "suffix");
    }

    #[test]
    fn searches_sectioned_txt_and_epub_xhtml_edge_cases() {
        let temp = TempDir::new().unwrap();
        let big_txt = temp.path().join("novel.txt");
        let mut content = String::from("第一章 开始\n");
        for _ in 0..((TXT_SECTION_THRESHOLD_BYTES / 60) + 100) {
            content.push_str("这是一段很长的普通正文用来触发章节分段处理。\n");
        }
        content.push_str("第二章 终局\n神秘的星辰碎片在这里被找到。\n");
        fs::write(&big_txt, content).unwrap();

        let epub_path = temp.path().join("book.epub");
        make_epub(&epub_path);
        let pdf_path = temp.path().join("paper.pdf");
        fs::write(&pdf_path, b"%PDF-1.4\n%%EOF\n").unwrap();

        let engine = WorkspaceSearchEngine::new();
        let workspaces = vec![ws_pair(temp.path())];

        let txt_res = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "星辰碎片".into(),
                    format_filter: Some(DocumentFormat::PlainText),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(txt_res.total_hits, 1);
        assert!(txt_res.groups[0].hits[0].section_index.unwrap() >= 1);

        // Self-closing <script /> must NOT swallow chapter 1, pretty-printed wraps join for phrases,
        // table cells separate with space, and title="a > leakedAttr" does NOT leak.
        let phrase_res = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "quick brown".into(),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(phrase_res.total_hits, 1);

        let table_res = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "Alice Smith".into(),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(table_res.total_hits, 1);

        let attr_res = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "leakedAttr".into(),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(attr_res.total_hits, 0);

        let epub_res = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "constellation".into(),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(epub_res.skipped_pdf_files, 1);
        assert_eq!(epub_res.total_hits, 1);
        assert_eq!(epub_res.groups[0].hits[0].section_index, Some(1));
        assert_eq!(
            epub_res.groups[0].hits[0].section_title.as_deref(),
            Some("Climax")
        );
        assert!(epub_res.groups[0].hits[0].snippet.contains('&'));

        let hidden_res = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "secretToken".into(),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(hidden_res.total_hits, 0);
    }

    #[test]
    fn supports_subfolder_root_filter_exact_limit_cache_and_cancelled_error() {
        let temp_a = TempDir::new().unwrap();
        let sub_a = temp_a.path().join("sub");
        fs::create_dir_all(&sub_a).unwrap();
        let file_top = temp_a.path().join("top.md");
        let file_sub = sub_a.join("inside.md");
        fs::write(&file_top, "alpha token\n").unwrap();
        fs::write(&file_sub, "alpha token\n").unwrap();

        let engine = WorkspaceSearchEngine::new();
        let workspaces = vec![ws_pair(temp_a.path())];

        // Exact limit == total matches must NOT falsely report truncated.
        let exact = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "alpha".into(),
                    limit: 2,
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(exact.total_hits, 2);
        assert!(!exact.truncated);
        assert!(exact.truncation_reasons.is_empty());
        let partial = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "alpha".into(),
                    limit: 1,
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert!(partial.truncated);
        assert_eq!(
            serde_json::to_value(&partial).unwrap()["truncationReasons"],
            serde_json::json!(["hitLimit"])
        );

        // Subfolder root_filter matches only files under that subfolder.
        let sub_filtered = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "alpha".into(),
                    root_filter: Some(normalize_display_path(&sub_a)),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(sub_filtered.matched_files, 1);
        assert_eq!(sub_filtered.groups[0].file_name, "inside.md");

        // Zero limit in SearchEngine trait returns empty list cleanly.
        engine.index_workspace(temp_a.path()).unwrap();
        assert!(engine.search("alpha", 0).unwrap().is_empty());
        assert_eq!(engine.search("alpha", 10).unwrap().len(), 2);

        // Cancellation returns CoreError::Cancelled.
        let cancelled = engine.search_workspaces(
            &workspaces,
            &SearchOptions {
                query: "token".into(),
                ..Default::default()
            },
            || true,
        );
        assert!(matches!(cancelled, Err(CoreError::Cancelled)));

        // Single matching line filling limit=1 with >=2 occurrences must NOT falsely report truncated.
        let multi_dir = TempDir::new().unwrap();
        fs::write(multi_dir.path().join("dup.md"), "beta beta beta\n").unwrap();
        let single_line_multi = engine
            .search_workspaces(
                &[ws_pair(multi_dir.path())],
                &SearchOptions {
                    query: "beta".into(),
                    limit: 1,
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(single_line_multi.total_hits, 1);
        assert!(!single_line_multi.truncated);

        // Streaming Unicode case-folding handles length-expanding characters (İ -> i\u{307}) safely.
        let line = "İzmir ß ς";
        let spans = find_match_byte_spans(line, "İZMIR", Some(&fold_for_search("İZMIR")), false);
        assert_eq!(spans.len(), 1);
        assert_eq!(&line[spans[0].0..spans[0].1], "İzmir");
        let greek = find_match_byte_spans(line, "σ", Some(&fold_for_search("σ")), false);
        assert_eq!(greek.len(), 1);
        assert_eq!(&line[greek[0].0..greek[0].1], "ς");
        let bad_sub = find_match_byte_spans("aİb", "i", Some("i"), false);
        assert!(bad_sub.is_empty());
        let overlap = find_match_byte_spans("İ\u{0307}", "i\u{0307}", Some("i\u{0307}"), false);
        assert_eq!(overlap.len(), 1);
    }

    #[test]
    fn searches_phase1_formats_and_respects_format_filter() {
        let temp = TempDir::new().unwrap();
        fs::write(
            temp.path().join("notes.mdx"),
            "import X from 'x'\n\n# MDX\nphaseone_token mdx\n",
        )
        .unwrap();
        fs::write(
            temp.path().join("app.log"),
            "2026-12-21 [INFO] phaseone_token log\n",
        )
        .unwrap();
        fs::write(
            temp.path().join("data.csv"),
            "k,v\nrow1,phaseone_token csv\n",
        )
        .unwrap();
        fs::write(
            temp.path().join("data.tsv"),
            "k\tv\nrow1\tphaseone_token tsv\n",
        )
        .unwrap();
        fs::write(
            temp.path().join("page.html"),
            "<html><head><title>HTML Doc</title><script>var s='phaseone_token_script';</script></head><body><p>phaseone_token html</p></body></html>",
        )
        .unwrap();

        let engine = WorkspaceSearchEngine::new();
        let workspaces = vec![ws_pair(temp.path())];

        let all = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "phaseone_token".into(),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(all.matched_files, 5);
        assert_eq!(all.total_hits, 5);
        assert!(all
            .groups
            .iter()
            .flat_map(|g| &g.hits)
            .all(|h| !h.snippet.contains("phaseone_token_script")));

        let only_tabular = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "phaseone_token".into(),
                    format_filter: Some(DocumentFormat::Tabular),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(only_tabular.matched_files, 2);

        let only_html = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "phaseone_token".into(),
                    format_filter: Some(DocumentFormat::Html),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(only_html.matched_files, 1);
    }

    #[test]
    fn searches_docx_and_respects_docx_format_filter() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let temp = TempDir::new().unwrap();
        let docx_path = temp.path().join("report.docx");
        let file = fs::File::create(&docx_path).unwrap();
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file("word/document.xml", opts).unwrap();
        writer
            .write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>Hello phasetwo_docx_needle world</w:t></w:r></w:p></w:body>
</w:document>"#,
            )
            .unwrap();
        writer.finish().unwrap();

        let engine = WorkspaceSearchEngine::new();
        let workspaces = vec![ws_pair(temp.path())];
        let res = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "phasetwo_docx_needle".into(),
                    format_filter: Some(DocumentFormat::Docx),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(res.matched_files, 1);
        assert_eq!(res.total_hits, 1);
    }

    #[test]
    fn searches_mobi_and_respects_mobi_format_filter() {
        let temp = TempDir::new().unwrap();
        let mobi_path = temp.path().join("novel.mobi");
        let body =
            b"<html><body><h1>Ch1</h1><p>Hello phasethree_mobi_needle text</p></body></html>";
        let mut rec0 = vec![0u8; 248];
        rec0[0..2].copy_from_slice(&1u16.to_be_bytes()); // uncompressed
        rec0[4..8].copy_from_slice(&(body.len() as u32).to_be_bytes());
        rec0[8..10].copy_from_slice(&1u16.to_be_bytes());
        rec0[16..20].copy_from_slice(b"MOBI");
        rec0[20..24].copy_from_slice(&232u32.to_be_bytes());
        rec0[28..32].copy_from_slice(&65001u32.to_be_bytes());
        rec0[36..40].copy_from_slice(&6u32.to_be_bytes());
        rec0[108..112].copy_from_slice(&u32::MAX.to_be_bytes());
        rec0[192..196].copy_from_slice(&u32::MAX.to_be_bytes());

        let mut hdr = vec![0u8; 78];
        hdr[0..5].copy_from_slice(b"novel");
        hdr[60..64].copy_from_slice(b"BOOK");
        hdr[64..68].copy_from_slice(b"MOBI");
        hdr[76..78].copy_from_slice(&2u16.to_be_bytes());

        let off0 = (78 + 16) as u32;
        let off1 = off0 + rec0.len() as u32;
        let mut out = hdr;
        out.extend_from_slice(&off0.to_be_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&off1.to_be_bytes());
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&rec0);
        out.extend_from_slice(body);
        fs::write(&mobi_path, out).unwrap();

        let engine = WorkspaceSearchEngine::new();
        let workspaces = vec![ws_pair(temp.path())];
        let res = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "phasethree_mobi_needle".into(),
                    format_filter: Some(DocumentFormat::Mobi),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(res.matched_files, 1);
        assert_eq!(res.total_hits, 1);
    }

    #[test]
    fn searches_xlsx_and_pptx_and_respects_format_filters() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let temp = TempDir::new().unwrap();
        let write_zip = |p: &Path, entries: &[(&str, &[u8])]| {
            let f = File::create(p).unwrap();
            let mut w = ZipWriter::new(f);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for (k, v) in entries {
                w.start_file(*k, opts).unwrap();
                w.write_all(v).unwrap();
            }
            w.finish().unwrap();
        };

        let xlsx_path = temp.path().join("metrics.xlsx");
        write_zip(
            &xlsx_path,
            &[
                (
                    "xl/workbook.xml",
                    br#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
                ),
                (
                    "xl/_rels/workbook.xml.rels",
                    br#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
                ),
                (
                    "xl/worksheets/sheet1.xml",
                    br#"<worksheet><sheetData><row r="1"><c r="A1" t="str"><v>Key</v></c></row><row r="2"><c r="A2" t="str"><v>batchtwo_xlsx_needle</v></c></row></sheetData></worksheet>"#,
                ),
            ],
        );

        let pptx_path = temp.path().join("talk.pptx");
        write_zip(
            &pptx_path,
            &[
                (
                    "ppt/presentation.xml",
                    br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="1" r:id="rId1"/></p:sldIdLst></p:presentation>"#,
                ),
                (
                    "ppt/_rels/presentation.xml.rels",
                    br#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#,
                ),
                (
                    "ppt/slides/slide1.xml",
                    br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>batchtwo_pptx_needle</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#,
                ),
            ],
        );

        let engine = WorkspaceSearchEngine::new();
        let workspaces = vec![ws_pair(temp.path())];

        let rx = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "batchtwo_xlsx_needle".into(),
                    format_filter: Some(DocumentFormat::Xlsx),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(rx.matched_files, 1);
        assert_eq!(rx.total_hits, 1);

        let rp = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "batchtwo_pptx_needle".into(),
                    format_filter: Some(DocumentFormat::Pptx),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(rp.matched_files, 1);
        assert_eq!(rp.total_hits, 1);
    }

    #[test]
    fn searches_pdf_pages_with_context_and_counts_unsearchable_pdfs() {
        let temp = TempDir::new().unwrap();
        let md_path = temp.path().join("notes.md");
        fs::write(
            &md_path,
            "# Context Demo\n\nline one\nline two\nneedle_context_target\nline four\nline five\n",
        )
        .unwrap();

        let searchable_pdf = b"%PDF-1.4\n\
1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>\nendobj\n\
3 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>\nendobj\n\
4 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>\nendobj\n\
5 0 obj\n<< /Length 42 >>\nstream\nBT /F1 12 Tf (First page intro) Tj ET\nendstream\nendobj\n\
6 0 obj\n<< /Length 79 >>\nstream\nBT /F1 12 Tf (Before pdf hit) Tj T* (pdf_cross_doc_needle) Tj T* (After pdf hit) Tj ET\nendstream\nendobj\n\
trailer\n<< /Size 7 /Root 1 0 R >>\n%%EOF\n";
        fs::write(temp.path().join("searchable.pdf"), searchable_pdf).unwrap();
        fs::write(temp.path().join("broken.pdf"), b"not a valid pdf").unwrap();

        let engine = WorkspaceSearchEngine::new();
        let workspaces = vec![ws_pair(temp.path())];

        let md_res = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "needle_context_target".into(),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(md_res.matched_files, 1);
        let md_hit = &md_res.groups[0].hits[0];
        assert_eq!(md_hit.context_before, vec!["line one", "line two"]);
        assert_eq!(md_hit.context_after, vec!["line four", "line five"]);
        assert_eq!(md_res.skipped_pdf_files, 1);

        let pdf_res = engine
            .search_workspaces(
                &workspaces,
                &SearchOptions {
                    query: "pdf_cross_doc_needle".into(),
                    format_filter: Some(DocumentFormat::Pdf),
                    ..Default::default()
                },
                || false,
            )
            .unwrap();
        assert_eq!(pdf_res.matched_files, 1);
        assert_eq!(pdf_res.skipped_pdf_files, 1);
        let pdf_hit = &pdf_res.groups[0].hits[0];
        assert_eq!(pdf_hit.page, Some(2));
        assert_eq!(pdf_hit.section_title.as_deref(), Some("第 2 页"));
        assert_eq!(pdf_hit.context_before, vec!["Before pdf hit"]);
        assert_eq!(pdf_hit.context_after, vec!["After pdf hit"]);
    }
}
