use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use ammonia::{Builder, UrlRelative};
use roxmltree::{Document, Node, ParsingOptions};
use zip::result::ZipError;
use zip::ZipArchive;

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::error::CoreError;
use crate::extensions::DocumentHookPipeline;
use crate::format::{is_epub_file, DocumentFormat};
use crate::markdown::{compute_stats, DocumentSectionInfo, RenderedDocument, TocItem};
use crate::plaintext::{decode_text_bytes, escape_html};
use crate::workspace::{
    compute_relative_hex, contains_control_or_url_ws, has_url_scheme, hex_decode_utf8,
    image_mime_for_path, is_internal_protocol_url, is_protocol_relative_or_backslash_url,
    normalize_display_path, percent_decode_str, percent_encode_path_segments,
    percent_encode_segment, ScopedAsset, WorkspaceScope, MAX_ASSET_BYTES,
};

pub const MAX_EPUB_BYTES: u64 = 100 * 1024 * 1024;
pub(crate) const MAX_EPUB_SEARCH_BYTES: u64 = 16 * 1024 * 1024;
const MAX_EPUB_SEARCH_RAW_BYTES: u64 = 16 * 1024 * 1024;
const MAX_EPUB_SEARCH_CHAPTERS: usize = 200;
const MAX_EPUB_SEARCH_TEXT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_EPUB_XML_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_EPUB_CHAPTER_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_EPUB_ENTRIES: usize = 50_000;
const MAX_EPUB_XML_NODES: u32 = 200_000;
const MAX_EPUB_XML_DEPTH: usize = 256;
const MAX_EPUB_TOC_DEPTH: usize = 32;
const MAX_EPUB_TOC_ITEMS: usize = 50_000;
const MAX_EPUB_INDEX_CACHE: usize = 4;
pub const BOOK_ASSET_PROTOCOL_SCHEME: &str = "bookasset";

#[derive(Debug, Clone)]
struct ManifestItem {
    href: String,
    media_type: String,
    properties: String,
}

#[derive(Debug, Clone)]
struct ArchiveEntryIndex {
    exact: HashMap<String, String>,
    lower_to_actual: HashMap<String, (String, String)>,
}

impl ArchiveEntryIndex {
    fn from_archive<R: std::io::Read + std::io::Seek>(archive: &ZipArchive<R>) -> Self {
        let mut exact = HashMap::with_capacity(archive.len());
        let mut lower_to_actual = HashMap::with_capacity(archive.len());
        for raw_name in archive.file_names() {
            let normalized = normalize_zip_path(raw_name);
            if normalized.is_empty() {
                continue;
            }
            let raw_owned = raw_name.to_string();
            lower_to_actual
                .entry(normalized.to_ascii_lowercase())
                .or_insert_with(|| (normalized.clone(), raw_owned.clone()));
            exact.entry(normalized).or_insert(raw_owned);
        }
        Self {
            exact,
            lower_to_actual,
        }
    }

    fn resolve_entry(&self, candidate: &str) -> Option<(String, String)> {
        let norm = normalize_zip_path(candidate);
        if norm.is_empty() {
            return None;
        }
        if let Some(raw_name) = self.exact.get(&norm) {
            return Some((norm, raw_name.clone()));
        }
        self.lower_to_actual
            .get(&norm.to_ascii_lowercase())
            .cloned()
    }

    fn resolve(&self, candidate: &str) -> Option<String> {
        self.resolve_entry(candidate).map(|(norm, _)| norm)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EpubIndexCacheKey {
    path: PathBuf,
    file_size: u64,
    modified: Option<SystemTime>,
    entry_count: usize,
    content_fingerprint: u64,
}

fn compute_epub_fingerprint(file: &mut fs::File, size_bytes: u64) -> Result<u64, CoreError> {
    const SAMPLE_BYTES: usize = 4096;
    let mut head = [0u8; SAMPLE_BYTES];
    file.seek(SeekFrom::Start(0))?;
    let head_len = read_up_to(file, &mut head)?;

    let mut tail = [0u8; SAMPLE_BYTES];
    let tail_len = if size_bytes > SAMPLE_BYTES as u64 {
        file.seek(SeekFrom::Start(
            size_bytes.saturating_sub(SAMPLE_BYTES as u64),
        ))?;
        read_up_to(file, &mut tail)?
    } else {
        0
    };
    file.seek(SeekFrom::Start(0))?;

    let mut hasher = DefaultHasher::new();
    size_bytes.hash(&mut hasher);
    head[..head_len].hash(&mut hasher);
    tail[..tail_len].hash(&mut hasher);
    Ok(hasher.finish())
}

fn read_up_to(file: &mut fs::File, buf: &mut [u8]) -> Result<usize, std::io::Error> {
    let mut total = 0;
    while total < buf.len() {
        let n = file.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

type EpubIndexCache = Mutex<VecDeque<(EpubIndexCacheKey, Arc<ArchiveEntryIndex>)>>;

static EPUB_INDEX_CACHE: OnceLock<EpubIndexCache> = OnceLock::new();

fn epub_index_cache() -> &'static EpubIndexCache {
    EPUB_INDEX_CACHE.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_EPUB_INDEX_CACHE)))
}

fn get_or_build_entry_index<R: std::io::Read + std::io::Seek>(
    key: &EpubIndexCacheKey,
    archive: &ZipArchive<R>,
) -> Arc<ArchiveEntryIndex> {
    if let Ok(mut cache) = epub_index_cache().lock() {
        if let Some(pos) = cache.iter().position(|(cached_key, _)| cached_key == key) {
            if let Some(entry) = cache.remove(pos) {
                let index = Arc::clone(&entry.1);
                cache.push_back(entry);
                return index;
            }
        }
    }

    let built = Arc::new(ArchiveEntryIndex::from_archive(archive));
    if let Ok(mut cache) = epub_index_cache().lock() {
        if let Some(pos) = cache.iter().position(|(cached_key, _)| cached_key == key) {
            cache.remove(pos);
        } else if cache.len() >= MAX_EPUB_INDEX_CACHE {
            cache.pop_front();
        }
        cache.push_back((key.clone(), Arc::clone(&built)));
    }
    built
}

/// Build the `bookasset` URL used by WebView2 / custom schemes to load embedded EPUB images.
pub fn book_asset_url(book_hex: &str, entry_posix: &str) -> String {
    let encoded_entry = percent_encode_path_segments(entry_posix);
    #[cfg(any(windows, target_os = "android"))]
    {
        format!("http://{BOOK_ASSET_PROTOCOL_SCHEME}.localhost/{book_hex}/{encoded_entry}")
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        format!("{BOOK_ASSET_PROTOCOL_SCHEME}://localhost/{book_hex}/{encoded_entry}")
    }
}

/// Lightweight searchable chapter text extracted from an EPUB archive.
#[derive(Debug, Clone)]
pub(crate) struct EpubSearchChapter {
    pub section_index: usize,
    pub title: String,
    pub text: String,
}

struct LoadedEpubStructure {
    archive: ZipArchive<fs::File>,
    entry_index: Arc<ArchiveEntryIndex>,
    book_title: String,
    book_author: Option<String>,
    spine_paths: Vec<String>,
    toc: Vec<TocItem>,
}

fn load_epub_structure_from_file(
    mut file: fs::File,
    epub_path: &Path,
    max_bytes: u64,
) -> Result<LoadedEpubStructure, CoreError> {
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    if size_bytes > max_bytes {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(epub_path),
            size_bytes,
            limit_bytes: max_bytes,
        });
    }

    let content_fingerprint = compute_epub_fingerprint(&mut file, size_bytes)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("Invalid EPUB archive: {err}")))?;
    if archive.len() > MAX_EPUB_ENTRIES {
        return Err(CoreError::Render(format!(
            "EPUB archive exceeds entry limit ({} > {MAX_EPUB_ENTRIES})",
            archive.len()
        )));
    }
    let cache_key = EpubIndexCacheKey {
        path: PathBuf::from(normalize_display_path(epub_path)),
        file_size: size_bytes,
        modified: meta.modified().ok(),
        entry_count: archive.len(),
        content_fingerprint,
    };
    let entry_index = get_or_build_entry_index(&cache_key, &archive);

    let container_bytes = read_zip_entry_bounded(
        &mut archive,
        &entry_index,
        "META-INF/container.xml",
        MAX_EPUB_XML_BYTES,
    )?;
    let (container_xml, _) = decode_text_bytes(&container_bytes);
    let container_clean = replace_common_xml_entities(&container_xml);
    let container_doc = parse_xml_doc(&container_clean, "META-INF/container.xml")?;

    let opf_raw_path = container_doc
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name().eq_ignore_ascii_case("rootfile"))
        .and_then(|node| attr_ci(node, "full-path"))
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| {
            CoreError::Render("EPUB container.xml is missing <rootfile full-path>".to_string())
        })?;
    let opf_decoded = percent_decode_str(opf_raw_path).unwrap_or_else(|_| opf_raw_path.to_string());
    let opf_zip_path = normalize_zip_path(&opf_decoded);
    let opf_dir = zip_parent_dir(&opf_zip_path);

    let opf_bytes = read_zip_entry_bounded(
        &mut archive,
        &entry_index,
        &opf_zip_path,
        MAX_EPUB_XML_BYTES,
    )?;
    let (opf_xml, _) = decode_text_bytes(&opf_bytes);
    let opf_clean = replace_common_xml_entities(&opf_xml);
    let opf_doc = parse_xml_doc(&opf_clean, &opf_zip_path)?;

    let metadata_node = opf_doc
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name().eq_ignore_ascii_case("metadata"));

    let book_title = metadata_node
        .and_then(|meta| first_child_text_ci(meta, "title"))
        .or_else(|| {
            epub_path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "Untitled EPUB".to_string());

    let book_author = metadata_node.and_then(|meta| first_child_text_ci(meta, "creator"));

    let mut manifest = HashMap::<String, ManifestItem>::new();
    let mut nav_zip_path: Option<String> = None;
    let mut ncx_zip_path: Option<String> = None;

    if let Some(manifest_node) = opf_doc
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name().eq_ignore_ascii_case("manifest"))
    {
        for item in manifest_node
            .children()
            .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("item"))
        {
            let Some(id) = attr_ci(item, "id").map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(raw_href) = attr_ci(item, "href")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let decoded_href =
                percent_decode_str(raw_href).unwrap_or_else(|_| raw_href.to_string());
            let resolved_href = resolve_zip_relative_path(opf_dir, &decoded_href);
            if resolved_href.is_empty() {
                continue;
            }
            let media_type = attr_ci(item, "media-type")
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let properties = attr_ci(item, "properties").unwrap_or("").trim().to_string();

            if nav_zip_path.is_none()
                && properties
                    .split_whitespace()
                    .any(|token| token.eq_ignore_ascii_case("nav"))
            {
                nav_zip_path = Some(resolved_href.clone());
            }
            if ncx_zip_path.is_none() && media_type == "application/x-dtbncx+xml" {
                ncx_zip_path = Some(resolved_href.clone());
            }

            manifest.insert(
                id.to_string(),
                ManifestItem {
                    href: resolved_href,
                    media_type,
                    properties,
                },
            );
        }
    }

    let spine_node = opf_doc
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name().eq_ignore_ascii_case("spine"))
        .ok_or_else(|| CoreError::Render("EPUB OPF is missing <spine>".to_string()))?;

    if let Some(spine_toc_id) = attr_ci(spine_node, "toc") {
        if let Some(item) = manifest.get(spine_toc_id.trim()) {
            ncx_zip_path = Some(item.href.clone());
        }
    }

    let mut spine_paths = Vec::new();
    let mut spine_index_by_path = HashMap::<String, usize>::new();

    for itemref in spine_node
        .children()
        .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("itemref"))
    {
        let Some(idref) = attr_ci(itemref, "idref").map(str::trim) else {
            continue;
        };
        let Some(item) = manifest.get(idref) else {
            continue;
        };
        let _ = (&item.media_type, &item.properties);
        let key = item.href.to_ascii_lowercase();
        if let std::collections::hash_map::Entry::Vacant(slot) = spine_index_by_path.entry(key) {
            let idx = spine_paths.len();
            slot.insert(idx);
            spine_paths.push(item.href.clone());
        }
    }

    if spine_paths.is_empty() {
        return Err(CoreError::Render(
            "EPUB archive contains no readable spine chapters".to_string(),
        ));
    }

    let mut toc = Vec::new();
    if let Some(nav_path) = nav_zip_path.as_deref() {
        if let Ok(nav_bytes) =
            read_zip_entry_bounded(&mut archive, &entry_index, nav_path, MAX_EPUB_XML_BYTES)
        {
            let (nav_xml, _) = decode_text_bytes(&nav_bytes);
            let nav_clean = replace_common_xml_entities(&nav_xml);
            if let Ok(nav_doc) = parse_xml_doc(&nav_clean, nav_path) {
                toc =
                    extract_epub3_nav_toc(&nav_doc, zip_parent_dir(nav_path), &spine_index_by_path);
            }
        }
    }

    if toc.is_empty() {
        if let Some(ncx_path) = ncx_zip_path.as_deref() {
            if let Ok(ncx_bytes) =
                read_zip_entry_bounded(&mut archive, &entry_index, ncx_path, MAX_EPUB_XML_BYTES)
            {
                let (ncx_xml, _) = decode_text_bytes(&ncx_bytes);
                let ncx_clean = replace_common_xml_entities(&ncx_xml);
                if let Ok(ncx_doc) = parse_xml_doc(&ncx_clean, ncx_path) {
                    toc = extract_epub2_ncx_toc(
                        &ncx_doc,
                        zip_parent_dir(ncx_path),
                        &spine_index_by_path,
                    );
                }
            }
        }
    }

    if toc.is_empty() {
        toc = spine_paths
            .iter()
            .enumerate()
            .map(|(idx, _)| TocItem {
                id: make_epub_anchor_id(idx, None),
                level: 1,
                title: format!("第 {} 章", idx + 1),
                line: idx + 1,
                section_index: Some(idx),
            })
            .collect();
    }

    Ok(LoadedEpubStructure {
        archive,
        entry_index,
        book_title,
        book_author,
        spine_paths,
        toc,
    })
}

/// Extract plain-text chapter contents from an EPUB archive for workspace full-text search.
#[cfg(test)]
pub(crate) fn extract_epub_searchable_chapters<F>(
    epub_path: &Path,
    is_cancelled: F,
) -> Result<(String, Vec<EpubSearchChapter>, u64), CoreError>
where
    F: Fn() -> bool,
{
    let file = fs::File::open(epub_path)?;
    let result = extract_epub_searchable_chapters_from_file(file, epub_path, is_cancelled)?;
    Ok((result.title, result.chapters, result.bytes))
}

pub(crate) struct EpubExtraction {
    pub title: String,
    pub chapters: Vec<EpubSearchChapter>,
    pub bytes: u64,
    pub complete: usize,
    pub total: usize,
}

pub(crate) fn extract_epub_searchable_chapters_from_file<F>(
    file: fs::File,
    epub_path: &Path,
    is_cancelled: F,
) -> Result<EpubExtraction, CoreError>
where
    F: Fn() -> bool,
{
    let mut loaded = load_epub_structure_from_file(file, epub_path, MAX_EPUB_SEARCH_BYTES)?;
    extract_loaded_chapters(&mut loaded, is_cancelled)
}

fn extract_loaded_chapters(
    loaded: &mut LoadedEpubStructure,
    is_cancelled: impl Fn() -> bool,
) -> Result<EpubExtraction, CoreError> {
    let mut cleaner = Builder::default();
    cleaner
        .tags(HashSet::from([
            "p",
            "div",
            "br",
            "li",
            "h1",
            "h2",
            "h3",
            "h4",
            "h5",
            "h6",
            "blockquote",
            "tr",
            "td",
            "th",
            "dt",
            "dd",
            "section",
            "article",
            "figcaption",
            "header",
            "footer",
            "pre",
        ]))
        .generic_attributes(HashSet::new())
        .tag_attributes(HashMap::new())
        .add_clean_content_tags([
            "script", "style", "head", "title", "noscript", "svg", "template", "iframe", "object",
            "embed",
        ]);

    let mut total_bytes = 0usize;
    let mut raw_bytes_read = 0u64;
    let mut chapters = Vec::new();
    let mut complete = 0;
    for (idx, chapter_path) in loaded
        .spine_paths
        .iter()
        .take(MAX_EPUB_SEARCH_CHAPTERS)
        .enumerate()
    {
        if is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        if total_bytes >= MAX_EPUB_SEARCH_TEXT_BYTES || raw_bytes_read >= MAX_EPUB_SEARCH_RAW_BYTES
        {
            break;
        }
        let chapter_limit =
            MAX_EPUB_CHAPTER_BYTES.min(MAX_EPUB_SEARCH_RAW_BYTES.saturating_sub(raw_bytes_read));
        let (chapter_res, decompressed_bytes) = read_zip_entry_counted(
            &mut loaded.archive,
            &loaded.entry_index,
            chapter_path,
            chapter_limit,
        );
        raw_bytes_read = raw_bytes_read.saturating_add(decompressed_bytes);
        let Ok(chapter_bytes) = chapter_res else {
            continue;
        };
        let (raw_html, _) = decode_text_bytes(&chapter_bytes);
        let body = extract_html_body_inner(&raw_html);
        let expanded = expand_xhtml_self_closing_tags(body);
        let cleaned = cleaner.clean(&expanded).to_string();
        let plain = html_blocks_to_plain_text(&cleaned);
        // A fully read image-only chapter contributes to coverage, but
        // there is no text to index. Failed reads above remain incomplete.
        if plain.is_empty() {
            complete += 1;
            continue;
        }
        let remaining = MAX_EPUB_SEARCH_TEXT_BYTES.saturating_sub(total_bytes);
        let bounded = truncate_utf8_prefix(&plain, remaining);
        if bounded.len() == plain.len() {
            complete += 1;
        }
        if bounded.is_empty() {
            break;
        }
        total_bytes = total_bytes.saturating_add(bounded.len());
        let title = loaded
            .toc
            .iter()
            .find(|item| item.section_index == Some(idx) && !item.title.trim().is_empty())
            .map(|item| item.title.clone())
            .unwrap_or_else(|| format!("第 {} 章", idx + 1));
        chapters.push(EpubSearchChapter {
            section_index: idx,
            title,
            text: bounded,
        });
    }

    Ok(EpubExtraction {
        title: loaded.book_title.clone(),
        chapters,
        bytes: raw_bytes_read,
        complete,
        total: loaded.spine_paths.len(),
    })
}

fn truncate_utf8_prefix(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].to_string()
}

fn html_blocks_to_plain_text(html: &str) -> String {
    let mut with_breaks = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut quote: Option<char> = None;
    let mut tag_buf = String::new();
    let mut pre_depth = 0usize;

    for ch in html.chars() {
        if in_tag {
            if let Some(q) = quote {
                if ch == q {
                    quote = None;
                }
            } else if ch == '"' || ch == '\'' {
                quote = Some(ch);
            } else if ch == '>' {
                in_tag = false;
                let trimmed = tag_buf.trim();
                let is_closing = trimmed.starts_with('/');
                let name = trimmed
                    .trim_start_matches('/')
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if name == "pre" {
                    if is_closing {
                        pre_depth = pre_depth.saturating_sub(1);
                    } else {
                        pre_depth += 1;
                    }
                    with_breaks.push('\n');
                } else if matches!(name.as_str(), "td" | "th") {
                    with_breaks.push(' ');
                } else if !name.is_empty() {
                    with_breaks.push('\n');
                }
            } else if tag_buf.len() < 32 {
                tag_buf.push(ch);
            }
            continue;
        }

        if ch == '<' {
            in_tag = true;
            quote = None;
            tag_buf.clear();
        } else if pre_depth == 0 && matches!(ch, '\r' | '\n' | '\t') {
            with_breaks.push(' ');
        } else {
            with_breaks.push(ch);
        }
    }

    let decoded = decode_basic_html_entities(&with_breaks);
    let mut lines = Vec::new();
    for raw_line in decoded.lines() {
        let mut collapsed = String::with_capacity(raw_line.len());
        let mut prev_space = false;
        for ch in raw_line.chars() {
            if ch == ' ' {
                if !prev_space && !collapsed.is_empty() {
                    collapsed.push(' ');
                    prev_space = true;
                }
            } else {
                collapsed.push(ch);
                prev_space = false;
            }
        }
        let trimmed = collapsed.trim();
        if !trimmed.is_empty() {
            lines.push(collapsed.trim().to_string());
        }
    }
    lines.join("\n")
}

fn decode_basic_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after = &rest[amp_idx + 1..];
        let limit = after.len().min(12);
        if let Some(semi_rel) = after.as_bytes()[..limit].iter().position(|&b| b == b';') {
            let entity = &after[..semi_rel];
            let decoded = match entity {
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "amp" => Some('&'),
                "nbsp" => Some(' '),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi_rel + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Parse an EPUB 2/3 archive on disk and render the requested spine chapter.
pub fn parse_epub_file(
    epub_path: &Path,
    section_index: Option<usize>,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    let file = fs::File::open(epub_path)?;
    parse_epub_from_file(file, epub_path, section_index, asset_root, None)
}

pub(crate) fn parse_epub_from_file(
    file: fs::File,
    epub_path: &Path,
    section_index: Option<usize>,
    asset_root: Option<&Path>,
    position: Option<&crate::ReadingPosition>,
) -> Result<RenderedDocument, CoreError> {
    let allow_content = file.metadata()?.len() <= MAX_EPUB_SEARCH_BYTES;
    let mut loaded = load_epub_structure_from_file(file, epub_path, MAX_EPUB_BYTES)?;
    let spine_index_by_path: HashMap<String, usize> = loaded
        .spine_paths
        .iter()
        .enumerate()
        .map(|(i, p)| (p.to_ascii_lowercase(), i))
        .collect();

    let section_ids: Vec<_> = loaded
        .spine_paths
        .iter()
        .map(|p| crate::locator::section_id(p))
        .collect();
    let active_idx =
        crate::locator::restore_section(&section_ids, section_index, position, |locator| {
            if !allow_content
                || locator.exact.is_empty()
                || loaded.spine_paths.len() > MAX_EPUB_SEARCH_CHAPTERS
            {
                return None;
            }
            // A sample can never establish uniqueness across the book. Fall
            // back to the saved section or book ratio if any entry was missed.
            let extracted = extract_loaded_chapters(&mut loaded, || false).ok()?;
            if extracted.complete != extracted.total {
                return None;
            }
            crate::locator::find_content(
                locator,
                extracted
                    .chapters
                    .iter()
                    .map(|c| (c.section_index, c.text.as_str())),
            )
        });
    let active_chapter_path = loaded.spine_paths[active_idx].clone();
    let chapter_dir = zip_parent_dir(&active_chapter_path).to_string();

    let chapter_bytes = read_zip_entry_bounded(
        &mut loaded.archive,
        &loaded.entry_index,
        &active_chapter_path,
        MAX_EPUB_CHAPTER_BYTES,
    )?;
    let (chapter_raw_html, encoding_label) = decode_text_bytes(&chapter_bytes);

    let book_hex = compute_relative_hex(epub_path, asset_root);
    let sanitized_body = sanitize_epub_chapter_html(
        &chapter_raw_html,
        active_idx,
        &chapter_dir,
        book_hex.as_deref(),
        &loaded.entry_index,
        &spine_index_by_path,
    );

    let mut html = String::with_capacity(sanitized_body.len() + 256);
    let _ = writeln!(
        html,
        "<div id=\"{}\" class=\"epub-section-anchor\"></div>",
        make_epub_anchor_id(active_idx, None)
    );
    if active_idx == 0 {
        if let Some(author) = loaded.book_author.as_deref().filter(|a| !a.is_empty()) {
            let _ = writeln!(
                html,
                "<p class=\"epub-book-meta\">{} · {}</p>",
                escape_html(&loaded.book_title),
                escape_html(author)
            );
        }
    }
    html.push_str(&sanitized_body);

    let plain_text_for_stats = strip_html_tags_for_stats(&sanitized_body);
    let stats = compute_stats(&plain_text_for_stats);

    let section_title = loaded
        .toc
        .iter()
        .find(|item| item.section_index == Some(active_idx) && !item.title.trim().is_empty())
        .map(|item| item.title.clone())
        .unwrap_or_else(|| format!("第 {} 章", active_idx + 1));

    let dialect_name = match loaded.book_author.as_deref().filter(|a| !a.is_empty()) {
        Some(author) => format!("EPUB · {author}"),
        None => "EPUB".to_string(),
    };

    let mut doc = RenderedDocument {
        path: Some(normalize_display_path(epub_path)),
        file_name: epub_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        title: loaded.book_title,
        format: DocumentFormat::Epub,
        encoding: Some(encoding_label),
        dialect: DialectInfo {
            id: "epub".to_string(),
            name: dialect_name,
            raw_html_policy: RawHtmlPolicy::Omit,
            extensions: vec!["epub".to_string()],
        },
        html,
        toc: loaded.toc,
        stats,
        section: Some(DocumentSectionInfo {
            section_ids,
            index: active_idx,
            total: loaded.spine_paths.len(),
            title: section_title,
            has_prev: active_idx > 0,
            has_next: active_idx + 1 < loaded.spine_paths.len(),
        }),
        resource_url: None,
        file_size_bytes: None,
        front_matter: None,
    };
    DocumentHookPipeline::with_default_hooks().run(&mut doc)?;
    Ok(doc)
}

/// Serve a strictly scoped embedded image from inside an opened container book (EPUB, DOCX, PPTX, or MOBI).
pub fn read_scoped_book_asset(
    scope: &WorkspaceScope,
    request_path: &str,
) -> Result<ScopedAsset, CoreError> {
    read_scoped_book_asset_with_limit(scope, request_path, MAX_ASSET_BYTES)
}

/// Serve a scoped embedded container image (EPUB, DOCX, PPTX, or MOBI) with a custom uncompressed size guard.
pub fn read_scoped_book_asset_with_limit(
    scope: &WorkspaceScope,
    request_path: &str,
    max_bytes: u64,
) -> Result<ScopedAsset, CoreError> {
    let (canonical_book, normalized_entry) = resolve_scoped_book_entry(scope, request_path)?;
    match DocumentFormat::from_path(&canonical_book) {
        Some(DocumentFormat::Epub) => {
            read_epub_archive_asset_with_limit(&canonical_book, &normalized_entry, max_bytes)
        }
        Some(DocumentFormat::Docx) => crate::docx::read_docx_archive_asset_with_limit(
            &canonical_book,
            &normalized_entry,
            max_bytes,
        ),
        Some(DocumentFormat::Pptx) => crate::pptx::read_pptx_archive_asset_with_limit(
            &canonical_book,
            &normalized_entry,
            max_bytes,
        ),
        Some(DocumentFormat::Mobi) => crate::mobi::read_mobi_archive_asset_with_limit(
            &canonical_book,
            &normalized_entry,
            max_bytes,
        ),
        Some(DocumentFormat::Cbz) => crate::cbz::read_cbz_archive_asset_with_limit(
            &canonical_book,
            &normalized_entry,
            max_bytes,
        ),
        _ => Err(CoreError::OutOfScope(normalize_display_path(
            &canonical_book,
        ))),
    }
}

/// Serve a strictly scoped embedded image from inside an opened EPUB archive.
pub fn read_scoped_epub_asset(
    scope: &WorkspaceScope,
    request_path: &str,
) -> Result<ScopedAsset, CoreError> {
    read_scoped_epub_asset_with_limit(scope, request_path, MAX_ASSET_BYTES)
}

/// Extract the cover raster image from an EPUB archive without loading chapters.
/// Resolution order:
/// 1. EPUB 3 manifest item with `properties` containing `cover-image`.
/// 2. EPUB 2 `<meta name="cover" content="<manifest-id>">`.
/// 3. Fallback: raster manifest item whose id or href contains `"cover"`.
///
/// Always verifies actual raster magic bytes (never returns SVG or non-image content).
pub fn extract_epub_cover_image(
    epub_path: &Path,
    max_bytes: u64,
) -> Result<Option<ScopedAsset>, CoreError> {
    if !is_epub_file(epub_path) {
        return Ok(None);
    }
    let mut file = crate::workspace::open_verified_canonical_file(epub_path)?;
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    if size_bytes > MAX_EPUB_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(epub_path),
            size_bytes,
            limit_bytes: MAX_EPUB_BYTES,
        });
    }

    let content_fingerprint = compute_epub_fingerprint(&mut file, size_bytes)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("Invalid EPUB archive: {err}")))?;
    if archive.len() > MAX_EPUB_ENTRIES {
        return Err(CoreError::Render(format!(
            "EPUB archive exceeds entry limit ({} > {MAX_EPUB_ENTRIES})",
            archive.len()
        )));
    }
    let cache_key = EpubIndexCacheKey {
        path: PathBuf::from(normalize_display_path(epub_path)),
        file_size: size_bytes,
        modified: meta.modified().ok(),
        entry_count: archive.len(),
        content_fingerprint,
    };
    let entry_index = get_or_build_entry_index(&cache_key, &archive);

    let container_bytes = read_zip_entry_bounded(
        &mut archive,
        &entry_index,
        "META-INF/container.xml",
        MAX_EPUB_XML_BYTES,
    )?;
    let (container_xml, _) = decode_text_bytes(&container_bytes);
    let container_clean = replace_common_xml_entities(&container_xml);
    let container_doc = parse_xml_doc(&container_clean, "META-INF/container.xml")?;

    let opf_raw_path = container_doc
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name().eq_ignore_ascii_case("rootfile"))
        .and_then(|node| attr_ci(node, "full-path"))
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| {
            CoreError::Render("EPUB container.xml is missing <rootfile full-path>".to_string())
        })?;
    let opf_decoded_path =
        percent_decode_str(opf_raw_path).unwrap_or_else(|_| opf_raw_path.to_string());
    let opf_zip_path = normalize_zip_path(&opf_decoded_path);
    let opf_dir = zip_parent_dir(&opf_zip_path);

    let opf_bytes = read_zip_entry_bounded(
        &mut archive,
        &entry_index,
        &opf_zip_path,
        MAX_EPUB_XML_BYTES,
    )?;
    let (opf_xml, _) = decode_text_bytes(&opf_bytes);
    let opf_clean = replace_common_xml_entities(&opf_xml);
    let opf_doc = parse_xml_doc(&opf_clean, &opf_zip_path)?;

    let epub2_cover_id = opf_doc
        .descendants()
        .filter(|node| {
            node.is_element()
                && node.tag_name().name().eq_ignore_ascii_case("meta")
                && attr_ci(*node, "name")
                    .map(|n| n.trim().eq_ignore_ascii_case("cover"))
                    .unwrap_or(false)
        })
        .find_map(|node| {
            attr_ci(node, "content")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        });
    let epub2_cover_href_normalized = epub2_cover_id.as_deref().map(|raw| {
        let decoded = percent_decode_str(raw).unwrap_or_else(|_| raw.to_string());
        resolve_zip_relative_path(opf_dir, &decoded)
    });

    let mut epub3_cover: Option<String> = None;
    let mut epub2_cover: Option<String> = None;
    let mut exact_cover_fallbacks: Vec<String> = Vec::new();
    let mut substring_cover_fallbacks: Vec<String> = Vec::new();

    if let Some(manifest_node) = opf_doc
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name().eq_ignore_ascii_case("manifest"))
    {
        for item in manifest_node
            .children()
            .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("item"))
        {
            let Some(id) = attr_ci(item, "id").map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(raw_href) = attr_ci(item, "href")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let decoded_href =
                percent_decode_str(raw_href).unwrap_or_else(|_| raw_href.to_string());
            let resolved_href = resolve_zip_relative_path(opf_dir, &decoded_href);
            if resolved_href.is_empty() {
                continue;
            }
            let media_type = attr_ci(item, "media-type")
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let properties = attr_ci(item, "properties").unwrap_or("").trim();

            let is_raster_candidate = matches!(
                media_type.as_str(),
                "image/jpeg" | "image/jpg" | "image/png" | "image/gif" | "image/webp" | "image/bmp"
            ) || matches!(
                Path::new(&resolved_href)
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase())
                    .as_deref(),
                Some("jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp")
            );
            if !is_raster_candidate {
                continue;
            }

            let is_epub3 = properties
                .split_whitespace()
                .any(|token| token.eq_ignore_ascii_case("cover-image"));
            if epub3_cover.is_none() && is_epub3 {
                epub3_cover = Some(resolved_href.clone());
            }
            let is_epub2 = epub2_cover_id
                .as_deref()
                .map(|cid| cid.eq_ignore_ascii_case(id))
                .unwrap_or(false)
                || epub2_cover_href_normalized
                    .as_deref()
                    .map(|norm| !norm.is_empty() && norm.eq_ignore_ascii_case(&resolved_href))
                    .unwrap_or(false);
            if epub2_cover.is_none() && is_epub2 {
                epub2_cover = Some(resolved_href.clone());
            }

            let is_primary = epub3_cover.as_deref() == Some(resolved_href.as_str())
                || epub2_cover.as_deref() == Some(resolved_href.as_str());
            if !is_primary && exact_cover_fallbacks.len() + substring_cover_fallbacks.len() < 16 {
                let stem_is_cover = Path::new(&resolved_href)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("cover"))
                    .unwrap_or(false);
                if stem_is_cover {
                    exact_cover_fallbacks.push(resolved_href);
                } else if id.to_ascii_lowercase().contains("cover")
                    || resolved_href.to_ascii_lowercase().contains("cover")
                {
                    substring_cover_fallbacks.push(resolved_href);
                }
            }
        }
    }

    let mut candidates = Vec::new();
    for cand in [epub3_cover, epub2_cover]
        .into_iter()
        .flatten()
        .chain(exact_cover_fallbacks)
        .chain(substring_cover_fallbacks)
    {
        if !candidates.iter().any(|existing: &String| existing == &cand) {
            candidates.push(cand);
        }
    }

    for entry_path in candidates {
        let bytes = match read_zip_entry_bounded(&mut archive, &entry_index, &entry_path, max_bytes)
        {
            Ok(bytes) => bytes,
            Err(CoreError::FileTooLarge { .. } | CoreError::NotFound(_)) => continue,
            Err(err) => return Err(err),
        };
        if let Some((mime_type, _)) = crate::mobi::sniff_raster_image_mime(&bytes) {
            return Ok(Some(ScopedAsset { bytes, mime_type }));
        }
    }

    Ok(None)
}

/// Serve a scoped embedded EPUB image with a custom uncompressed size guard.
pub fn read_scoped_epub_asset_with_limit(
    scope: &WorkspaceScope,
    request_path: &str,
    max_bytes: u64,
) -> Result<ScopedAsset, CoreError> {
    let (canonical_book, normalized_entry) = resolve_scoped_book_entry(scope, request_path)?;
    if !is_epub_file(&canonical_book) {
        return Err(CoreError::OutOfScope(normalize_display_path(
            &canonical_book,
        )));
    }
    read_epub_archive_asset_with_limit(&canonical_book, &normalized_entry, max_bytes)
}

fn resolve_scoped_book_entry(
    scope: &WorkspaceScope,
    request_path: &str,
) -> Result<(PathBuf, String), CoreError> {
    let trimmed = request_path.trim_start_matches('/');
    let Some((book_hex, raw_entry_path)) = trimmed.split_once('/') else {
        return Err(CoreError::InvalidPath(
            "Malformed book asset URL".to_string(),
        ));
    };
    if book_hex.is_empty() || raw_entry_path.is_empty() {
        return Err(CoreError::InvalidPath(
            "Empty book asset segment".to_string(),
        ));
    }

    let book_rel_posix = hex_decode_utf8(book_hex)?;
    let rel_path = Path::new(&book_rel_posix);
    if book_rel_posix.is_empty()
        || book_rel_posix.starts_with('/')
        || book_rel_posix.starts_with('\\')
        || rel_path.is_absolute()
        || rel_path.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(CoreError::OutOfScope(book_rel_posix));
    }

    let canonical_root = fs::canonicalize(scope.asset_root())
        .map(|p| std::path::PathBuf::from(normalize_display_path(&p)))
        .map_err(|_| CoreError::NotFound(normalize_display_path(scope.asset_root())))?;

    crate::workspace::reject_symlink_components_under(&canonical_root, rel_path)?;

    let candidate = canonical_root.join(rel_path);
    if !candidate.exists() {
        return Err(CoreError::NotFound(normalize_display_path(&candidate)));
    }

    let canonical_book = fs::canonicalize(&candidate)
        .map(|p| std::path::PathBuf::from(normalize_display_path(&p)))
        .map_err(CoreError::Io)?;

    if !canonical_book.is_file() {
        return Err(CoreError::InvalidPath(normalize_display_path(
            &canonical_book,
        )));
    }
    if !scope.allows_document(&canonical_book) {
        return Err(CoreError::OutOfScope(normalize_display_path(
            &canonical_book,
        )));
    }

    let decoded_entry = percent_decode_str(raw_entry_path)?;
    if decoded_entry.is_empty()
        || decoded_entry.starts_with('/')
        || decoded_entry.starts_with('\\')
        || decoded_entry.split(['/', '\\']).any(|seg| seg == "..")
    {
        return Err(CoreError::OutOfScope(decoded_entry));
    }

    let normalized_entry = normalize_zip_path(&decoded_entry);
    Ok((canonical_book, normalized_entry))
}

pub(crate) fn read_epub_archive_asset_with_limit(
    canonical_book: &Path,
    normalized_entry: &str,
    max_bytes: u64,
) -> Result<ScopedAsset, CoreError> {
    let mut file = crate::workspace::open_verified_canonical_file(canonical_book)?;
    let meta = file.metadata()?;
    let epub_size = meta.len();
    if epub_size > MAX_EPUB_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(canonical_book),
            size_bytes: epub_size,
            limit_bytes: MAX_EPUB_BYTES,
        });
    }

    let Some(mime_type) = image_mime_for_path(Path::new(normalized_entry)) else {
        return Err(CoreError::OutOfScope(format!(
            "Unsupported or disallowed EPUB asset extension: {normalized_entry}"
        )));
    };

    let content_fingerprint = compute_epub_fingerprint(&mut file, epub_size)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("Invalid EPUB archive: {err}")))?;
    if archive.len() > MAX_EPUB_ENTRIES {
        return Err(CoreError::Render(format!(
            "EPUB archive exceeds entry limit ({} > {MAX_EPUB_ENTRIES})",
            archive.len()
        )));
    }

    let direct_bytes = match archive.by_name(normalized_entry) {
        Ok(entry) => Some(read_zip_file_bounded(entry, normalized_entry, max_bytes)?),
        Err(ZipError::FileNotFound) => None,
        Err(err) => {
            return Err(CoreError::Render(format!(
                "Failed to read EPUB entry `{normalized_entry}`: {err}"
            )));
        }
    };
    let bytes = match direct_bytes {
        Some(bytes) => bytes,
        None => {
            let cache_key = EpubIndexCacheKey {
                path: canonical_book.to_path_buf(),
                file_size: epub_size,
                modified: meta.modified().ok(),
                entry_count: archive.len(),
                content_fingerprint,
            };
            let entry_index = get_or_build_entry_index(&cache_key, &archive);
            read_zip_entry_bounded(&mut archive, &entry_index, normalized_entry, max_bytes)?
        }
    };
    Ok(ScopedAsset { bytes, mime_type })
}

fn read_zip_file_counted<R: std::io::Read>(
    entry: zip::read::ZipFile<'_, R>,
    display_path: &str,
    max_bytes: u64,
) -> (Result<Vec<u8>, CoreError>, u64) {
    let declared_size = entry.size();
    if declared_size > max_bytes {
        return (
            Err(CoreError::FileTooLarge {
                path: display_path.to_string(),
                size_bytes: declared_size,
                limit_bytes: max_bytes,
            }),
            0,
        );
    }

    let prealloc = usize::try_from(declared_size.min(1024 * 1024)).unwrap_or(4096);
    let mut buf = Vec::with_capacity(prealloc);
    if let Err(err) = entry
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
    {
        let read_bytes = buf.len() as u64;
        return (Err(CoreError::Io(err)), read_bytes);
    }

    let read_bytes = buf.len() as u64;
    if read_bytes > max_bytes {
        return (
            Err(CoreError::FileTooLarge {
                path: display_path.to_string(),
                size_bytes: read_bytes,
                limit_bytes: max_bytes,
            }),
            read_bytes,
        );
    }

    (Ok(buf), read_bytes)
}

fn read_zip_file_bounded<R: std::io::Read>(
    entry: zip::read::ZipFile<'_, R>,
    display_path: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, CoreError> {
    read_zip_file_counted(entry, display_path, max_bytes).0
}

fn read_zip_entry_counted<R: std::io::Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    entry_index: &ArchiveEntryIndex,
    candidate_path: &str,
    max_bytes: u64,
) -> (Result<Vec<u8>, CoreError>, u64) {
    let Some((resolved, raw_name)) = entry_index.resolve_entry(candidate_path) else {
        return (
            Err(CoreError::NotFound(format!(
                "EPUB entry not found: {candidate_path}"
            ))),
            0,
        );
    };

    let entry = match archive.by_name(&raw_name) {
        Ok(entry) => entry,
        Err(ZipError::FileNotFound) => {
            return (
                Err(CoreError::NotFound(format!(
                    "EPUB entry not found: {resolved}"
                ))),
                0,
            );
        }
        Err(err) => {
            return (
                Err(CoreError::Render(format!(
                    "Failed to read EPUB entry `{resolved}`: {err}"
                ))),
                0,
            );
        }
    };

    read_zip_file_counted(entry, &resolved, max_bytes)
}

fn read_zip_entry_bounded<R: std::io::Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    entry_index: &ArchiveEntryIndex,
    candidate_path: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, CoreError> {
    read_zip_entry_counted(archive, entry_index, candidate_path, max_bytes).0
}

fn parse_xml_doc<'a>(input: &'a str, label: &str) -> Result<Document<'a>, CoreError> {
    let clean = input.strip_prefix('\u{feff}').unwrap_or(input).trim_start();
    check_xml_nesting_depth(clean, MAX_EPUB_XML_DEPTH, MAX_EPUB_XML_NODES, label)?;
    Document::parse_with_options(
        clean,
        ParsingOptions {
            allow_dtd: true,
            nodes_limit: MAX_EPUB_XML_NODES,
        },
    )
    .map_err(|err| CoreError::Render(format!("Failed to parse XML `{label}`: {err}")))
}

pub(crate) fn check_xml_nesting_depth(
    input: &str,
    max_depth: usize,
    max_nodes: u32,
    label: &str,
) -> Result<(), CoreError> {
    let bytes = input.as_bytes();
    // Guard against roxmltree 0.20 upfront Vec::with_capacity preallocations driven by raw `<` / `=` counts.
    let mut lt_count = 0usize;
    let mut eq_count = 0usize;
    for &b in bytes {
        if b == b'<' {
            lt_count += 1;
        } else if b == b'=' {
            eq_count += 1;
        }
    }
    let max_lt = (max_nodes as usize).saturating_mul(2).min(600_000);
    let max_eq = (max_nodes as usize).saturating_mul(4).min(800_000);
    if lt_count > max_lt || eq_count > max_eq {
        return Err(CoreError::Render(format!(
            "XML `{label}` contains excessive markup tokens (lt={lt_count}, eq={eq_count})"
        )));
    }
    let mut i = 0usize;
    let mut depth = 0usize;

    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            if let Some(rel_end) = input[i + 4..].find("-->") {
                i = i + 4 + rel_end + 3;
                continue;
            }
            break;
        }
        if bytes[i..].starts_with(b"<![CDATA[") {
            if let Some(rel_end) = input[i + 9..].find("]]>") {
                i = i + 9 + rel_end + 3;
                continue;
            }
            break;
        }
        if bytes[i..].starts_with(b"<?") {
            if let Some(rel_end) = input[i + 2..].find("?>") {
                i = i + 2 + rel_end + 2;
                continue;
            }
            break;
        }
        if bytes[i..].starts_with(b"<!") {
            if bytes[i..].len() >= 8 && bytes[i..i + 8].eq_ignore_ascii_case(b"<!entity") {
                return Err(CoreError::Render(format!(
                    "XML `{label}` contains disallowed internal DTD or entity declarations"
                )));
            }
            let mut j = i + 2;
            let mut quote: Option<u8> = None;
            let mut closed = false;
            while j < bytes.len() {
                let b = bytes[j];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                    j += 1;
                    continue;
                }
                if bytes[j..].starts_with(b"<!--") {
                    if let Some(rel_end) = input[j + 4..].find("-->") {
                        j = j + 4 + rel_end + 3;
                        continue;
                    }
                    return Err(CoreError::Render(format!(
                        "XML `{label}` contains unterminated comment in DTD declaration"
                    )));
                }
                if bytes[j..].starts_with(b"<?") {
                    if let Some(rel_end) = input[j + 2..].find("?>") {
                        j = j + 2 + rel_end + 2;
                        continue;
                    }
                    return Err(CoreError::Render(format!(
                        "XML `{label}` contains unterminated processing instruction in DTD declaration"
                    )));
                }
                if bytes[j..].len() >= 8 && bytes[j..j + 8].eq_ignore_ascii_case(b"<!entity") {
                    return Err(CoreError::Render(format!(
                        "XML `{label}` contains disallowed internal DTD or entity declarations"
                    )));
                }
                if b == b'[' {
                    return Err(CoreError::Render(format!(
                        "XML `{label}` contains disallowed internal DTD or entity declarations"
                    )));
                }
                if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    j += 1;
                    closed = true;
                    break;
                }
                j += 1;
            }
            if !closed {
                return Err(CoreError::Render(format!(
                    "XML `{label}` contains unterminated DTD declaration"
                )));
            }
            i = j;
            continue;
        }

        let is_closing = bytes.get(i + 1) == Some(&b'/');
        let mut j = i + 1;
        let mut quote: Option<u8> = None;
        let mut last_non_ws: Option<u8> = None;
        let mut found_gt = false;
        while j < bytes.len() {
            let b = bytes[j];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
                last_non_ws = Some(b);
            } else if b == b'"' || b == b'\'' {
                quote = Some(b);
                last_non_ws = Some(b);
            } else if b == b'>' {
                found_gt = true;
                break;
            } else if !b.is_ascii_whitespace() {
                last_non_ws = Some(b);
            }
            j += 1;
        }

        if !found_gt {
            break;
        }

        if is_closing {
            depth = depth.saturating_sub(1);
        } else if last_non_ws != Some(b'/') {
            depth += 1;
            if depth > max_depth {
                return Err(CoreError::Render(format!(
                    "XML `{label}` exceeds maximum nesting depth ({max_depth})"
                )));
            }
        }
        i = j + 1;
    }

    Ok(())
}

fn replace_common_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after_amp = &rest[amp_idx + 1..];
        let scan_len = after_amp.len().min(16);
        if let Some(semi_rel) = after_amp.as_bytes()[..scan_len]
            .iter()
            .position(|&b| b == b';')
        {
            let name = &after_amp[..semi_rel];
            if let Some(replacement) = map_html_named_entity(name) {
                out.push_str(replacement);
                rest = &after_amp[semi_rel + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

fn map_html_named_entity(name: &str) -> Option<&'static str> {
    match name {
        "nbsp" => Some("&#160;"),
        "ensp" => Some("&#8194;"),
        "emsp" => Some("&#8195;"),
        "thinsp" => Some("&#8201;"),
        "mdash" => Some("&#8212;"),
        "ndash" => Some("&#8211;"),
        "hellip" => Some("&#8230;"),
        "ldquo" => Some("&#8220;"),
        "rdquo" => Some("&#8221;"),
        "lsquo" => Some("&#8216;"),
        "rsquo" => Some("&#8217;"),
        "laquo" => Some("&#171;"),
        "raquo" => Some("&#187;"),
        "middot" => Some("&#183;"),
        "bull" => Some("&#8226;"),
        "copy" => Some("&#169;"),
        "reg" => Some("&#174;"),
        "trade" => Some("&#8482;"),
        "times" => Some("&#215;"),
        "divide" => Some("&#247;"),
        _ => None,
    }
}

fn attr_ci<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attr| attr.name().eq_ignore_ascii_case(name))
        .map(|attr| attr.value())
}

fn first_child_text_ci(parent: Node<'_, '_>, local_name: &str) -> Option<String> {
    for child in parent.children() {
        if child.is_element() && child.tag_name().name().eq_ignore_ascii_case(local_name) {
            let text = collect_node_text(child);
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

fn collect_node_text(node: Node<'_, '_>) -> String {
    let mut raw = String::new();
    for desc in node.descendants() {
        if desc.is_text() {
            if let Some(t) = desc.text() {
                raw.push_str(t);
            }
        }
    }
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn make_epub_anchor_id(section_index: usize, fragment: Option<&str>) -> String {
    if let Some(frag) = fragment.map(str::trim).filter(|f| !f.is_empty()) {
        format!("epub-s{section_index}-{frag}")
    } else {
        format!("epub-s{section_index}")
    }
}

fn extract_epub3_nav_toc(
    nav_doc: &Document<'_>,
    nav_dir: &str,
    spine_index_by_path: &HashMap<String, usize>,
) -> Vec<TocItem> {
    let nav_node = nav_doc
        .descendants()
        .find(|node| {
            node.is_element()
                && node.tag_name().name().eq_ignore_ascii_case("nav")
                && attr_ci(*node, "type").is_some_and(|val| {
                    val.split_whitespace()
                        .any(|t| t.eq_ignore_ascii_case("toc"))
                })
        })
        .or_else(|| {
            nav_doc.descendants().find(|node| {
                node.is_element()
                    && node.tag_name().name().eq_ignore_ascii_case("nav")
                    && node
                        .children()
                        .any(|c| c.is_element() && c.tag_name().name().eq_ignore_ascii_case("ol"))
            })
        });

    let Some(nav) = nav_node else {
        return Vec::new();
    };

    let mut toc = Vec::new();
    for child in nav.children() {
        if child.is_element() && child.tag_name().name().eq_ignore_ascii_case("ol") {
            walk_epub3_ol(child, 1, nav_dir, spine_index_by_path, &mut toc);
        }
    }
    toc
}

fn walk_epub3_ol(
    ol: Node<'_, '_>,
    level: u8,
    nav_dir: &str,
    spine_index_by_path: &HashMap<String, usize>,
    toc: &mut Vec<TocItem>,
) {
    enum Epub3Work<'a, 'input> {
        Ol(Node<'a, 'input>, usize),
        Li(Node<'a, 'input>, usize),
    }

    let mut stack = vec![Epub3Work::Ol(ol, usize::from(level))];
    while let Some(work) = stack.pop() {
        if toc.len() >= MAX_EPUB_TOC_ITEMS {
            break;
        }
        match work {
            Epub3Work::Ol(ol_node, lvl) => {
                if lvl > MAX_EPUB_TOC_DEPTH {
                    continue;
                }
                let lis: Vec<Node<'_, '_>> = ol_node
                    .children()
                    .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("li"))
                    .collect();
                for li in lis.into_iter().rev() {
                    stack.push(Epub3Work::Li(li, lvl));
                }
            }
            Epub3Work::Li(li_node, lvl) => {
                if let Some(link) = li_node
                    .children()
                    .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("a"))
                {
                    let title = collect_node_text(link);
                    if let Some(href) = attr_ci(link, "href") {
                        if let Some((sec_idx, fragment)) =
                            resolve_href_to_spine(nav_dir, href, spine_index_by_path)
                        {
                            let display_title = if title.is_empty() {
                                format!("第 {} 章", sec_idx + 1)
                            } else {
                                title
                            };
                            toc.push(TocItem {
                                id: make_epub_anchor_id(sec_idx, fragment.as_deref()),
                                level: u8::try_from(lvl).unwrap_or(6).clamp(1, 6),
                                title: display_title,
                                line: sec_idx + 1,
                                section_index: Some(sec_idx),
                            });
                            if toc.len() >= MAX_EPUB_TOC_ITEMS {
                                break;
                            }
                        }
                    }
                }

                if lvl < MAX_EPUB_TOC_DEPTH {
                    let sub_ols: Vec<Node<'_, '_>> = li_node
                        .children()
                        .filter(|n| {
                            n.is_element() && n.tag_name().name().eq_ignore_ascii_case("ol")
                        })
                        .collect();
                    for sub_ol in sub_ols.into_iter().rev() {
                        stack.push(Epub3Work::Ol(sub_ol, lvl + 1));
                    }
                }
            }
        }
    }
}

fn extract_epub2_ncx_toc(
    ncx_doc: &Document<'_>,
    ncx_dir: &str,
    spine_index_by_path: &HashMap<String, usize>,
) -> Vec<TocItem> {
    let Some(nav_map) = ncx_doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("navMap"))
    else {
        return Vec::new();
    };

    let mut toc = Vec::new();
    walk_ncx_nav_points(nav_map, 1, ncx_dir, spine_index_by_path, &mut toc);
    toc
}

fn walk_ncx_nav_points(
    parent: Node<'_, '_>,
    level: u8,
    ncx_dir: &str,
    spine_index_by_path: &HashMap<String, usize>,
    toc: &mut Vec<TocItem>,
) {
    let mut stack: Vec<(Node<'_, '_>, usize)> = Vec::new();
    let initial_points: Vec<Node<'_, '_>> = parent
        .children()
        .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("navPoint"))
        .collect();
    for point in initial_points.into_iter().rev() {
        stack.push((point, usize::from(level)));
    }

    while let Some((point, lvl)) = stack.pop() {
        if toc.len() >= MAX_EPUB_TOC_ITEMS {
            break;
        }
        if lvl > MAX_EPUB_TOC_DEPTH {
            continue;
        }

        let label = point
            .children()
            .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("navLabel"))
            .and_then(|lbl| first_child_text_ci(lbl, "text"))
            .unwrap_or_default();

        if let Some(src) = point
            .children()
            .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("content"))
            .and_then(|c| attr_ci(c, "src"))
        {
            if let Some((sec_idx, fragment)) =
                resolve_href_to_spine(ncx_dir, src, spine_index_by_path)
            {
                let display_title = if label.is_empty() {
                    format!("第 {} 章", sec_idx + 1)
                } else {
                    label
                };
                toc.push(TocItem {
                    id: make_epub_anchor_id(sec_idx, fragment.as_deref()),
                    level: u8::try_from(lvl).unwrap_or(6).clamp(1, 6),
                    title: display_title,
                    line: sec_idx + 1,
                    section_index: Some(sec_idx),
                });
                if toc.len() >= MAX_EPUB_TOC_ITEMS {
                    break;
                }
            }
        }

        if lvl < MAX_EPUB_TOC_DEPTH {
            let children: Vec<Node<'_, '_>> = point
                .children()
                .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("navPoint"))
                .collect();
            for child in children.into_iter().rev() {
                stack.push((child, lvl + 1));
            }
        }
    }
}

fn resolve_href_to_spine(
    base_dir: &str,
    raw_href: &str,
    spine_index_by_path: &HashMap<String, usize>,
) -> Option<(usize, Option<String>)> {
    let trimmed = raw_href.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || has_url_scheme(trimmed) {
        return None;
    }

    let (before_hash, fragment) = match trimmed.split_once('#') {
        Some((path_part, frag)) => {
            let decoded_frag = percent_decode_str(frag).unwrap_or_else(|_| frag.to_string());
            let clean = decoded_frag.trim();
            let frag_opt = if clean.is_empty() {
                None
            } else {
                Some(clean.to_string())
            };
            (path_part, frag_opt)
        }
        None => (trimmed, None),
    };

    let path_only = before_hash
        .split_once('?')
        .map(|(p, _)| p)
        .unwrap_or(before_hash);
    if path_only.is_empty() {
        return None;
    }

    let decoded_path = percent_decode_str(path_only).unwrap_or_else(|_| path_only.to_string());
    let resolved_zip = resolve_zip_relative_path(base_dir, &decoded_path);
    let idx = spine_index_by_path.get(&resolved_zip.to_ascii_lowercase())?;
    Some((*idx, fragment))
}

fn sanitize_epub_chapter_html(
    raw_xhtml: &str,
    active_idx: usize,
    chapter_dir: &str,
    book_hex: Option<&str>,
    entry_index: &ArchiveEntryIndex,
    spine_index_by_path: &HashMap<String, usize>,
) -> String {
    let body_slice = extract_html_body_inner(raw_xhtml);
    let with_covers = replace_cover_svg_images(body_slice);
    let html_ready = expand_xhtml_self_closing_tags(&with_covers);

    let chapter_dir_owned = chapter_dir.to_string();
    let book_hex_owned = book_hex.map(str::to_string);
    let entry_index_owned = entry_index.clone();
    let spine_index_owned = spine_index_by_path.clone();

    let mut builder = Builder::default();
    builder
        .add_clean_content_tags([
            "head", "title", "noscript", "template", "script", "style", "svg", "iframe", "object",
            "embed",
        ])
        .add_tags([
            "section",
            "article",
            "header",
            "footer",
            "aside",
            "nav",
            "main",
            "figure",
            "figcaption",
            "ruby",
            "rt",
            "rp",
            "rb",
            "rtc",
            "bdi",
            "bdo",
            "mark",
            "small",
            "s",
            "u",
            "cite",
            "q",
            "dfn",
            "abbr",
            "time",
            "wbr",
            "div",
            "span",
        ])
        .add_generic_attributes(["id", "title", "lang", "dir"])
        .add_allowed_classes("figure", ["epub-cover"])
        .url_schemes(HashSet::from(["bookasset", "http", "https", "mailto"]))
        .url_relative(UrlRelative::PassThrough)
        .link_rel(None)
        .attribute_filter(move |element, attribute, value| -> Option<Cow<'_, str>> {
            if attribute == "id" {
                let clean_id = value.trim();
                if clean_id.is_empty() {
                    return None;
                }
                return Some(Cow::Owned(make_epub_anchor_id(active_idx, Some(clean_id))));
            }

            if element == "img" && attribute == "src" {
                return rewrite_epub_image_src(
                    value,
                    &chapter_dir_owned,
                    book_hex_owned.as_deref(),
                    &entry_index_owned,
                )
                .map(Cow::Owned);
            }

            if element == "a" && attribute == "href" {
                return rewrite_epub_anchor_href(
                    value,
                    active_idx,
                    &chapter_dir_owned,
                    &spine_index_owned,
                );
            }

            Some(Cow::Borrowed(value))
        });

    add_noopener_to_external_links(&builder.clean(&html_ready).to_string())
}

fn add_noopener_to_external_links(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(idx) = rest.find("<a ") {
        out.push_str(&rest[..idx]);
        let after = &rest[idx..];
        let Some(end) = after.find('>') else {
            out.push_str(after);
            return out;
        };
        let tag = &after[..end];
        let tag_lower = tag.to_ascii_lowercase();
        let is_external =
            tag_lower.contains(" href=\"http://") || tag_lower.contains(" href=\"https://");
        if is_external && !tag_lower.contains(" rel=") {
            out.push_str(tag);
            out.push_str(" rel=\"noopener noreferrer\">");
        } else {
            out.push_str(tag);
            out.push('>');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn rewrite_epub_image_src(
    raw_src: &str,
    chapter_dir: &str,
    book_hex: Option<&str>,
    entry_index: &ArchiveEntryIndex,
) -> Option<String> {
    let trimmed = raw_src.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("//")
        || has_url_scheme(trimmed)
    {
        return None;
    }

    let before_hash = trimmed.split('#').next().unwrap_or(trimmed);
    let path_part = before_hash.split('?').next().unwrap_or(before_hash);
    let decoded = percent_decode_str(path_part).ok()?;
    if decoded.is_empty() || decoded.starts_with('/') || decoded.starts_with('\\') {
        return None;
    }

    let candidate_zip = resolve_zip_relative_path(chapter_dir, &decoded);
    let actual_zip = entry_index.resolve(&candidate_zip)?;
    image_mime_for_path(Path::new(&actual_zip))?;
    let hex = book_hex?;
    Some(book_asset_url(hex, &actual_zip))
}

fn rewrite_epub_anchor_href<'u>(
    raw_href: &'u str,
    active_idx: usize,
    chapter_dir: &str,
    spine_index_by_path: &HashMap<String, usize>,
) -> Option<Cow<'u, str>> {
    if contains_control_or_url_ws(raw_href) {
        return None;
    }
    let trimmed = raw_href.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(frag_raw) = trimmed.strip_prefix('#') {
        let decoded = percent_decode_str(frag_raw).unwrap_or_else(|_| frag_raw.to_string());
        let clean = decoded.trim();
        let target_id = if clean.is_empty() {
            make_epub_anchor_id(active_idx, None)
        } else {
            make_epub_anchor_id(active_idx, Some(clean))
        };
        return Some(Cow::Owned(format!(
            "#{}",
            percent_encode_segment(&target_id)
        )));
    }

    if has_url_scheme(trimmed) || is_protocol_relative_or_backslash_url(trimmed) {
        if is_protocol_relative_or_backslash_url(trimmed) || is_internal_protocol_url(trimmed) {
            return None;
        }
        if let Ok(parsed) = ammonia::Url::parse(trimmed) {
            if matches!(parsed.scheme(), "http" | "https" | "mailto") {
                return Some(Cow::Borrowed(trimmed));
            }
        }
        return None;
    }

    if let Some((target_idx, fragment)) =
        resolve_href_to_spine(chapter_dir, trimmed, spine_index_by_path)
    {
        if let Some(frag) = fragment {
            let scoped_id = make_epub_anchor_id(target_idx, Some(&frag));
            return Some(Cow::Owned(format!(
                "#reed-epub-sec:{target_idx}:{}",
                percent_encode_segment(&scoped_id)
            )));
        }
        return Some(Cow::Owned(format!("#reed-epub-sec:{target_idx}")));
    }

    None
}

fn is_tag_name_boundary(byte: Option<u8>) -> bool {
    matches!(
        byte,
        None | Some(b'>') | Some(b'/') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r')
    )
}

fn find_tag_end(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_closing_tag(lower: &str, start: usize, tag_name: &str) -> Option<(usize, usize)> {
    let needle = format!("</{tag_name}");
    let bytes = lower.as_bytes();
    let mut search = start;
    while let Some(rel) = lower[search..].find(&needle) {
        let abs = search + rel;
        let mut cur = abs + needle.len();
        while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
            cur += 1;
        }
        if bytes.get(cur) == Some(&b'>') {
            return Some((abs, cur + 1));
        }
        search = abs + needle.len();
    }
    None
}

fn find_last_closing_tag(lower: &str, start: usize, tag_name: &str) -> Option<usize> {
    let needle = format!("</{tag_name}");
    let bytes = lower.as_bytes();
    let mut last_match: Option<usize> = None;
    let mut search = start;
    while let Some(rel) = lower[search..].find(&needle) {
        let abs = search + rel;
        let mut cur = abs + needle.len();
        while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
            cur += 1;
        }
        if bytes.get(cur) == Some(&b'>') {
            last_match = Some(abs);
        }
        search = abs + needle.len();
    }
    last_match
}

fn extract_html_body_inner(raw: &str) -> &str {
    let clean = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let lower = clean.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    let mut body_open_start: Option<usize> = None;
    // A failed `</head>` search means no closing head tag exists anywhere in the
    // remaining suffix. Since `i` only moves forward, remember that negative result
    // instead of rescanning the whole suffix for every repeated unclosed `<head>`.
    let mut no_closing_head = false;

    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            if let Some(rel_end) = lower[i + 4..].find("-->") {
                i = i + 4 + rel_end + 3;
            } else {
                break;
            }
            continue;
        }
        if bytes[i..].starts_with(b"<head")
            && is_tag_name_boundary(bytes.get(i + 5).copied())
            && !no_closing_head
        {
            if let Some((_, close_end)) = find_closing_tag(&lower, i + 5, "head") {
                i = close_end;
                continue;
            }
            no_closing_head = true;
        }
        if bytes[i..].starts_with(b"<body") && is_tag_name_boundary(bytes.get(i + 5).copied()) {
            body_open_start = Some(i);
            break;
        }
        i += 1;
    }

    let Some(open_start) = body_open_start else {
        return clean;
    };
    let Some(gt_idx) = find_tag_end(clean, open_start + 5) else {
        return clean;
    };
    if clean[open_start..gt_idx].trim_end().ends_with('/') {
        return "";
    }
    let content_start = gt_idx + 1;
    if let Some(close_start) = find_last_closing_tag(&lower, content_start, "body") {
        &clean[content_start..close_start]
    } else {
        &clean[content_start..]
    }
}

/// Convert SVG cover wrappers (`<svg><image href="cover.jpg"/></svg>`) into clean `<figure>` images
/// before `ammonia` strips `<svg>`.
fn replace_cover_svg_images(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    if !lower.contains("<svg") {
        return input.to_string();
    }

    let bytes = lower.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut copied_until = 0usize;
    let mut i = 0usize;

    'outer: while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            if let Some(rel_end) = lower[i + 4..].find("-->") {
                i = i + 4 + rel_end + 3;
            } else {
                break;
            }
            continue;
        }
        for raw_tag in ["script", "style"] {
            let prefix_len = 1 + raw_tag.len();
            if bytes[i + 1..].starts_with(raw_tag.as_bytes())
                && is_tag_name_boundary(bytes.get(i + prefix_len).copied())
            {
                if let Some(open_gt) = find_tag_end(input, i + prefix_len) {
                    if input[i..open_gt].trim_end().ends_with('/') {
                        i = open_gt + 1;
                    } else if let Some((_, close_end)) =
                        find_closing_tag(&lower, open_gt + 1, raw_tag)
                    {
                        i = close_end;
                    } else {
                        i = bytes.len();
                    }
                    continue 'outer;
                }
            }
        }
        if bytes[i..].starts_with(b"<svg") && is_tag_name_boundary(bytes.get(i + 4).copied()) {
            let Some(open_gt) = find_tag_end(input, i + 4) else {
                break;
            };
            if input[i..open_gt].trim_end().ends_with('/') {
                i = open_gt + 1;
                continue;
            }

            // Track nested <svg> tags inside this SVG wrapper to find its matching </svg>.
            let mut depth = 1usize;
            let mut scan = open_gt + 1;
            let mut matched_end: Option<usize> = None;
            while scan < bytes.len() {
                if bytes[scan] != b'<' {
                    scan += 1;
                    continue;
                }
                if bytes[scan..].starts_with(b"<!--") {
                    if let Some(rel_end) = lower[scan + 4..].find("-->") {
                        scan = scan + 4 + rel_end + 3;
                        continue;
                    }
                    break;
                }
                if bytes[scan..].starts_with(b"<svg")
                    && is_tag_name_boundary(bytes.get(scan + 4).copied())
                {
                    let Some(nested_gt) = find_tag_end(input, scan + 4) else {
                        break;
                    };
                    if !input[scan..nested_gt].trim_end().ends_with('/') {
                        depth += 1;
                    }
                    scan = nested_gt + 1;
                    continue;
                }
                if bytes[scan..].starts_with(b"</svg") {
                    let mut close_cur = scan + 5;
                    while close_cur < bytes.len() && bytes[close_cur].is_ascii_whitespace() {
                        close_cur += 1;
                    }
                    if bytes.get(close_cur) == Some(&b'>') {
                        depth = depth.saturating_sub(1);
                        scan = close_cur + 1;
                        if depth == 0 {
                            matched_end = Some(scan);
                            break;
                        }
                        continue;
                    }
                }
                scan += 1;
            }

            if let Some(abs_end) = matched_end {
                let block = &input[i..abs_end];
                if let Some(src) = extract_svg_image_href(block) {
                    let decoded_src = decode_basic_xml_entities(&src);
                    out.push_str(&input[copied_until..i]);
                    let _ = write!(
                        out,
                        "<figure class=\"epub-cover\"><img src=\"{}\" alt=\"Cover\" /></figure>",
                        escape_html(&decoded_src)
                    );
                    copied_until = abs_end;
                }
                i = abs_end;
                continue;
            }
            break;
        }
        i += 1;
    }

    out.push_str(&input[copied_until..]);
    out
}

fn decode_basic_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let scan_len = after.len().min(8);
        if let Some(semi) = after.as_bytes()[..scan_len].iter().position(|&b| b == b';') {
            let decoded = match &after[..semi] {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" | "#34" => Some('"'),
                "apos" | "#39" => Some('\''),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn extract_svg_image_href(svg_block: &str) -> Option<String> {
    let lower = svg_block.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut search = 0usize;
    while let Some(rel) = lower[search..].find("<image") {
        let img_start = search + rel;
        if is_tag_name_boundary(bytes.get(img_start + 6).copied()) {
            let tag_gt = find_tag_end(svg_block, img_start + 6)?;
            let tag = &svg_block[img_start..=tag_gt];
            if let Some(href) = extract_attr_value(tag, "xlink:href")
                .or_else(|| extract_attr_value(tag, "href"))
                .filter(|v| !v.is_empty())
            {
                return Some(href);
            }
            search = tag_gt + 1;
        } else {
            search = img_start + 6;
        }
    }
    None
}

fn extract_attr_value(tag: &str, attr_name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let attr_lower = attr_name.to_ascii_lowercase();
    let mut search_from = 0usize;
    while let Some(pos) = lower[search_from..].find(&attr_lower) {
        let abs_pos = search_from + pos;
        let prev_ok = abs_pos == 0
            || lower[..abs_pos]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_whitespace());
        let after_attr = abs_pos + attr_lower.len();
        if prev_ok {
            let rest = tag[after_attr..].trim_start();
            if let Some(after_eq) = rest.strip_prefix('=') {
                let after_eq = after_eq.trim_start();
                if let Some(quote) = after_eq.chars().next().filter(|c| *c == '"' || *c == '\'') {
                    if let Some(end_quote) = after_eq[1..].find(quote) {
                        return Some(after_eq[1..1 + end_quote].trim().to_string());
                    }
                }
            }
        }
        search_from = after_attr;
    }
    None
}

/// Expand XHTML non-void self-closing tags (`<a id="x" />`, `<div/>`) into `<tag ...></tag>`
/// before feeding to HTML5 `html5ever`/`ammonia`, preventing anchors from swallowing following paragraphs.
fn expand_xhtml_self_closing_tags(input: &str) -> String {
    if !input.contains("/>") {
        return input.to_string();
    }

    const VOID_TAGS: &[&str] = &[
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
        "source", "track", "wbr",
    ];
    const MAX_TAG_SCAN_BYTES: usize = 8192;

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len() + 64);
    let mut i = 0usize;
    let mut no_gt_from: Option<usize> = None;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            if bytes[i..].starts_with(b"<!--") {
                if let Some(rel_end) = input[i + 4..].find("-->") {
                    let end_idx = i + 4 + rel_end + 3;
                    out.push_str(&input[i..end_idx]);
                    i = end_idx;
                } else {
                    out.push_str(&input[i..]);
                    break;
                }
                continue;
            }
            if bytes[i..].starts_with(b"<![CDATA[") {
                if let Some(rel_end) = input[i + 9..].find("]]>") {
                    let end_idx = i + 9 + rel_end + 3;
                    out.push_str(&input[i..end_idx]);
                    i = end_idx;
                } else {
                    out.push_str(&input[i..]);
                    break;
                }
                continue;
            }

            if no_gt_from.is_none() && bytes.get(i + 1).is_some_and(|b| b.is_ascii_alphabetic()) {
                // Find matching closing `>` outside quotes in bounded O(1) window
                let scan_limit = bytes.len().min(i + MAX_TAG_SCAN_BYTES);
                let mut j = i + 1;
                let mut quote: Option<u8> = None;
                let mut hit_unquoted_lt = false;
                while j < scan_limit {
                    let b = bytes[j];
                    if let Some(q) = quote {
                        if b == q {
                            quote = None;
                        }
                    } else if b == b'"' || b == b'\'' {
                        quote = Some(b);
                    } else if b == b'<' {
                        hit_unquoted_lt = true;
                        break;
                    } else if b == b'>' {
                        break;
                    }
                    j += 1;
                }

                if !hit_unquoted_lt && j == bytes.len() {
                    no_gt_from = Some(i);
                } else if !hit_unquoted_lt && j < scan_limit && bytes[j] == b'>' {
                    let tag_slice = &input[i..=j];
                    let inner = &input[i + 1..j];
                    let trimmed_end = inner.trim_end();
                    if let Some(without_slash) = trimmed_end.strip_suffix('/') {
                        let trimmed = without_slash.trim_start();
                        let tag_name: String = trimmed
                            .chars()
                            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == ':')
                            .collect();
                        let tag_lower = tag_name.to_ascii_lowercase();
                        let safe_slash_boundary = trimmed.len() == tag_name.len()
                            || without_slash.as_bytes().last().is_some_and(|b| {
                                b.is_ascii_whitespace() || matches!(b, b'"' | b'\'')
                            });
                        if !tag_name.is_empty()
                            && safe_slash_boundary
                            && !VOID_TAGS.contains(&tag_lower.as_str())
                        {
                            out.push('<');
                            out.push_str(without_slash.trim_end());
                            out.push_str("></");
                            out.push_str(&tag_name);
                            out.push('>');
                            i = j + 1;
                            continue;
                        }
                    }
                    out.push_str(tag_slice);
                    i = j + 1;
                    continue;
                }
            }
        }

        let ch = input[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn strip_html_tags_for_stats(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn normalize_zip_path(raw: &str) -> String {
    let replaced = raw.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn zip_parent_dir(zip_path: &str) -> &str {
    zip_path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("")
}

fn resolve_zip_relative_path(base_dir: &str, rel: &str) -> String {
    let trimmed = rel.trim().replace('\\', "/");
    if trimmed.starts_with('/') || base_dir.is_empty() {
        normalize_zip_path(&trimmed)
    } else {
        normalize_zip_path(&format!("{base_dir}/{trimmed}"))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    use super::*;

    fn write_test_epub3(path: &Path) {
        let file = fs::File::create(path).unwrap();
        let mut zip = ZipWriter::new(file);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.start_file("mimetype", stored).unwrap();
        zip.write_all(b"application/epub+zip").unwrap();

        zip.start_file("META-INF/container.xml", deflated).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#,
        )
        .unwrap();

        zip.start_file("OEBPS/content.opf", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>测试电子书</dc:title>
    <dc:creator>林间作者</dc:creator>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="cover-img" href="images/cover.png" media-type="image/png"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("OEBPS/nav.xhtml", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <nav epub:type="toc">
    <ol>
      <li><a href="text/ch1.xhtml">第一章 起步</a></li>
      <li><a href="text/ch2.xhtml#sec-a">第二章 深入</a></li>
    </ol>
  </nav>
</body>
</html>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("OEBPS/text/ch1.xhtml", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:xlink="http://www.w3.org/1999/xlink">
<head><title>不应该出现在正文中的标题</title><style>body{color:red}</style></head>
<body>
  <svg xmlns="http://www.w3.org/2000/svg"><image xlink:href="../images/cover.png" width="400" height="600"/></svg>
  <h1 id="intro">第一章 起步&nbsp;篇</h1>
  <a id="selfclosing" />
  <p onclick="evil()">正文段落 <a href="ch2.xhtml#sec-a">跳转到第二章</a></p>
  <img src="../images/cover.png" alt="插图" />
  <script>alert('xss')</script>
</body>
</html>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("OEBPS/text/ch2.xhtml", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body>
  <h2 id="sec-a">第二章 深入</h2>
  <p>第二章正文内容。</p>
</body>
</html>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("OEBPS/images/cover.png", deflated).unwrap();
        zip.write_all(b"\x89PNG\r\n\x1a\nFAKEPNG").unwrap();
        zip.finish().unwrap();
    }

    fn write_test_epub2_ncx(path: &Path) {
        let file = fs::File::create(path).unwrap();
        let mut zip = ZipWriter::new(file);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.start_file("META-INF/container.xml", deflated).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#,
        )
        .unwrap();

        zip.start_file("content.opf", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>EPUB2 书籍</dc:title>
    <dc:creator>古籍整理</dc:creator>
  </metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="p1" href="part1.html" media-type="application/xhtml+xml"/>
    <item id="p2" href="part2.html" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx">
    <itemref idref="p1"/>
    <itemref idref="p2"/>
  </spine>
</package>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("toc.ncx", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <navMap>
    <navPoint id="n1" playOrder="1">
      <navLabel><text>第一卷</text></navLabel>
      <content src="part1.html"/>
      <navPoint id="n2" playOrder="2">
        <navLabel><text>第一回 序曲</text></navLabel>
        <content src="part2.html#start"/>
      </navPoint>
    </navPoint>
  </navMap>
</ncx>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("part1.html", deflated).unwrap();
        zip.write_all(b"<html><body><h1>Part 1</h1><p>One</p></body></html>")
            .unwrap();
        zip.start_file("part2.html", deflated).unwrap();
        zip.write_all(b"<html><body><h2 id=\"start\">Part 2</h2><p>Two</p></body></html>")
            .unwrap();
        zip.finish().unwrap();
    }

    fn write_locator_book(path: &Path, chapters: &[Option<&str>]) {
        let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("META-INF/container.xml", options).unwrap();
        zip.write_all(
            br#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#,
        )
        .unwrap();
        let (mut items, mut spine) = (String::new(), String::new());
        for (i, body) in chapters.iter().enumerate() {
            items.push_str(&format!(
                r#"<item id="s{i}" href="s{i}.xhtml" media-type="application/xhtml+xml"/>"#
            ));
            spine.push_str(&format!(r#"<itemref idref="s{i}"/>"#));
            if let Some(body) = body {
                zip.start_file(format!("s{i}.xhtml"), options).unwrap();
                write!(zip, "<html><body>{body}</body></html>").unwrap();
            }
        }
        zip.start_file("book.opf", options).unwrap();
        write!(zip, "<package><metadata><title>测试</title></metadata><manifest>{items}</manifest><spine>{spine}</spine></package>").unwrap();
        zip.finish().unwrap();
    }

    fn resume(path: &Path, index: Option<usize>, id: &str, quote: &str) -> usize {
        let pos: crate::ReadingPosition = serde_json::from_value(serde_json::json!({
            "sectionIndex": index, "scrollTop": 0, "scrollRatio": 0.2, "updatedAt": 1,
            "locator": {"sectionId": id, "exact": quote, "bookRatio": 0.9999 }
        }))
        .unwrap();
        crate::read_document_in_scope_at_position(
            path,
            Some(&pos),
            &crate::WorkspaceScope::from_single_file(path).unwrap(),
            &crate::MarkdownDialect::default(),
        )
        .unwrap()
        .section
        .unwrap()
        .index
    }

    #[test]
    fn resume_epub_never_infers_uniqueness_from_the_first_200_chapters() {
        let temp = TempDir::new().unwrap();
        let path = crate::canonical_display_path(temp.path()).join("long.epub");
        let mut chapters = vec![Some("中间"); 201];
        chapters[0] = Some("<p>重复段落</p>");
        chapters[200] = chapters[0];
        write_locator_book(&path, &chapters);
        assert_eq!(resume(&path, Some(200), "removed", "重复段落"), 200);
        assert_eq!(resume(&path, None, "removed", "重复段落"), 200);
        assert_eq!(resume(&path, Some(400), "removed", "重复段落"), 200);
        assert_eq!(resume(&path, Some(91), "removed", "重复段落"), 91);
        let stable = crate::locator::section_id("s173.xhtml");
        assert_eq!(resume(&path, Some(200), &stable, "重复段落"), 173);
    }

    #[test]
    fn resume_epub_counts_image_pages_but_not_missing_or_truncated_chapters() {
        let temp = TempDir::new().unwrap();
        let root = crate::canonical_display_path(temp.path());
        let image = Some(r#"<img src="cover.png" alt="封面"/>"#);
        let long = "A".repeat(MAX_EPUB_SEARCH_TEXT_BYTES + 1);
        for (name, chapter, count, expected) in [
            ("image", image, 3, 0),
            ("missing", None, 2, 1),
            ("truncated", Some(long.as_str()), 2, 1),
        ] {
            let path = root.join(format!("{name}.epub"));
            write_locator_book(&path, &[Some("<p>唯一目标</p>"), Some("中间"), chapter]);
            let result = extract_epub_searchable_chapters_from_file(
                fs::File::open(&path).unwrap(),
                &path,
                || false,
            )
            .unwrap();
            assert_eq!((result.complete, result.total), (count, 3), "{name}");
            assert_eq!(
                resume(&path, Some(1), "old", "唯一目标"),
                expected,
                "{name}"
            );
        }
    }

    #[test]
    fn resume_epub_sanitizes_live_refresh_locators_like_saved_positions() {
        let temp = TempDir::new().unwrap();
        let path = crate::canonical_display_path(temp.path()).join("live.epub");
        write_locator_book(&path, &[Some("<p>其他</p>"), Some("恢复 目标")]);
        assert_eq!(resume(&path, Some(0), "old", "  恢复\n 目标  "), 1);
    }

    #[test]
    fn resume_epub_prefers_spine_identity_then_verified_book_content() {
        let temp = TempDir::new().unwrap();
        let root = crate::canonical_display_path(temp.path());
        let path = root.join("book.epub");
        write_test_epub3(&path);
        let scope = crate::WorkspaceScope::from_single_file(&path).unwrap();
        for id in [
            crate::locator::section_id("OEBPS/text/ch2.xhtml"),
            "old-path".to_owned(),
        ] {
            let pos: crate::ReadingPosition = serde_json::from_value(serde_json::json!({
                "sectionIndex": 0, "scrollTop": 1.0, "scrollRatio": 0.2, "updatedAt": 1,
                "locator": {"sectionId": id, "exact": if id == "old-path" { "第二章正文内容。" } else { "正文段落" }}
            })).unwrap();
            let doc = crate::read_document_in_scope_at_position(
                &path,
                Some(&pos),
                &scope,
                &crate::MarkdownDialect::default(),
            )
            .unwrap();
            assert_eq!(doc.section.unwrap().index, 1);
            assert!(doc.html.contains("第二章正文内容"));
        }
    }

    #[test]
    fn parses_epub3_nav_chapters_images_links_and_sanitizes_html() {
        let temp = TempDir::new().unwrap();
        let epub_path = temp.path().join("book.epub");
        write_test_epub3(&epub_path);

        let doc = parse_epub_file(&epub_path, Some(0), Some(temp.path())).expect("parse epub3");

        assert_eq!(doc.format, DocumentFormat::Epub);
        assert_eq!(doc.title, "测试电子书");
        assert_eq!(doc.dialect.name, "EPUB · 林间作者");
        assert_eq!(doc.toc.len(), 2);
        assert_eq!(doc.toc[0].section_index, Some(0));
        assert_eq!(doc.toc[1].section_index, Some(1));
        assert_eq!(doc.toc[1].id, "epub-s1-sec-a");

        let sec = doc.section.expect("section metadata");
        assert_eq!(sec.index, 0);
        assert_eq!(sec.total, 2);
        assert!(!sec.has_prev);
        assert!(sec.has_next);

        assert!(!doc.html.contains("不应该出现在正文中的标题"));
        assert!(!doc.html.contains("<script"));
        assert!(!doc.html.contains("onclick="));
        assert!(doc.html.contains("id=\"epub-s0-intro\""));
        assert!(doc.html.contains("href=\"#reed-epub-sec:1:epub-s1-sec-a\""));
        assert!(doc.html.contains("bookasset.localhost") || doc.html.contains("bookasset://"));
        assert!(doc.html.contains("OEBPS/images/cover.png"));
        // Self-closing <a id="selfclosing" /> must not wrap following <p> inside <a>
        assert!(doc.html.contains("<a id=\"epub-s0-selfclosing\"></a>"));
        assert!(doc.html.contains(
            "<p>正文段落 <a href=\"#reed-epub-sec:1:epub-s1-sec-a\">跳转到第二章</a></p>"
        ));

        let ch2 = parse_epub_file(&epub_path, Some(1), Some(temp.path())).expect("parse ch2");
        assert_eq!(ch2.section.as_ref().unwrap().index, 1);
        assert!(ch2.html.contains("id=\"epub-s1-sec-a\""));
        assert!(ch2.html.contains("第二章正文内容。"));
    }

    #[test]
    fn parses_epub2_ncx_fallback_and_clamps_section_index() {
        let temp = TempDir::new().unwrap();
        let epub_path = temp.path().join("legacy.epub");
        write_test_epub2_ncx(&epub_path);

        let doc = parse_epub_file(&epub_path, Some(99), Some(temp.path())).expect("parse epub2");
        assert_eq!(doc.title, "EPUB2 书籍");
        assert_eq!(doc.dialect.name, "EPUB · 古籍整理");
        assert_eq!(doc.toc.len(), 2);
        assert_eq!(doc.toc[0].level, 1);
        assert_eq!(doc.toc[1].level, 2);
        assert_eq!(doc.toc[1].section_index, Some(1));
        assert_eq!(doc.toc[1].id, "epub-s1-start");

        let sec = doc.section.unwrap();
        assert_eq!(sec.index, 1);
        assert_eq!(sec.total, 2);
        assert!(sec.has_prev);
        assert!(!sec.has_next);
        assert!(doc.html.contains("id=\"epub-s1-start\""));
    }

    #[test]
    fn read_scoped_epub_asset_enforces_scope_mime_traversal_and_size() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("library");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let in_book = docs.join("novel.epub");
        let out_book = outside.join("secret.epub");
        write_test_epub3(&in_book);
        write_test_epub3(&out_book);

        let scope = WorkspaceScope::Folder {
            root: std::path::PathBuf::from(normalize_display_path(
                &fs::canonicalize(&docs).unwrap(),
            )),
        };
        let book_hex = crate::workspace::hex_encode(b"novel.epub");

        let ok = read_scoped_epub_asset(&scope, &format!("/{book_hex}/OEBPS/images/cover.png"))
            .expect("serves valid embedded png");
        assert_eq!(ok.mime_type, "image/png");
        assert_eq!(ok.bytes, b"\x89PNG\r\n\x1a\nFAKEPNG");

        // Disallows reading XHTML or OPF via asset protocol
        assert!(matches!(
            read_scoped_epub_asset(&scope, &format!("/{book_hex}/OEBPS/text/ch1.xhtml")),
            Err(CoreError::OutOfScope(_))
        ));

        // Disallows .. traversal in ZIP entry or book path
        assert!(matches!(
            read_scoped_epub_asset(
                &scope,
                &format!("/{book_hex}/OEBPS/../OEBPS/images/cover.png")
            ),
            Err(CoreError::OutOfScope(_))
        ));
        let outside_hex = crate::workspace::hex_encode(b"../outside/secret.epub");
        assert!(matches!(
            read_scoped_epub_asset(&scope, &format!("/{outside_hex}/OEBPS/images/cover.png")),
            Err(CoreError::OutOfScope(_))
        ));

        // Enforces uncompressed size cap (ZIP bomb guard)
        assert!(matches!(
            read_scoped_epub_asset_with_limit(
                &scope,
                &format!("/{book_hex}/OEBPS/images/cover.png"),
                4
            ),
            Err(CoreError::FileTooLarge { .. })
        ));
    }

    #[test]
    fn replace_common_xml_entities_handles_multibyte_utf8_at_scan_boundary() {
        let input = "<!-- &123456789012345中 -->&nbsp;A&mdash;B &1234567890123456中;";
        let cleaned = replace_common_xml_entities(input);
        assert_eq!(
            cleaned,
            "<!-- &123456789012345中 -->&#160;A&#8212;B &1234567890123456中;"
        );
    }

    #[test]
    fn expand_xhtml_self_closing_tags_ignores_quotes_inside_comments() {
        let input = "<!-- don't break <a /> --> <a id=\"x\" /> <p>ok</p>";
        let expanded = expand_xhtml_self_closing_tags(input);
        assert_eq!(
            expanded,
            "<!-- don't break <a /> --> <a id=\"x\"></a> <p>ok</p>"
        );
    }

    #[test]
    fn expand_xhtml_self_closing_tags_stays_linear_and_preserves_cdata_and_unquoted_urls() {
        let mut pathological = String::from("/>");
        pathological.push_str(&"<a".repeat(50_000));
        let out = expand_xhtml_self_closing_tags(&pathological);
        assert_eq!(out, pathological);

        let mixed = "<![CDATA[<a id=\"x\" />]]><a href=https://example.com/><div/>";
        assert_eq!(
            expand_xhtml_self_closing_tags(mixed),
            "<![CDATA[<a id=\"x\" />]]><a href=https://example.com/><div></div>"
        );
    }

    #[test]
    fn handles_deeply_nested_ncx_toc_and_backslash_zip_entries_and_blocks_internal_links() {
        let temp = TempDir::new().unwrap();
        let epub_path = temp.path().join("edge-cases.epub");

        let mut ncx = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
             <ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\"><navMap>",
        );
        for i in 0..100 {
            let _ = write!(
                ncx,
                "<navPoint id=\"n{i}\" playOrder=\"{}\"><navLabel><text>L{i}</text></navLabel><content src=\"ch1.xhtml\"/>",
                i + 1
            );
        }
        for _ in 0..100 {
            ncx.push_str("</navPoint>");
        }
        ncx.push_str("</navMap></ncx>");

        let mut extreme_ncx = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
             <ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\"><navMap>",
        );
        for i in 0..2_000 {
            let _ = write!(
                extreme_ncx,
                "<navPoint id=\"x{i}\" playOrder=\"{}\"><navLabel><text>X{i}</text></navLabel><content src=\"ch1.xhtml\"/>",
                i + 1
            );
        }
        for _ in 0..2_000 {
            extreme_ncx.push_str("</navPoint>");
        }
        extreme_ncx.push_str("</navMap></ncx>");
        assert!(parse_xml_doc(&extreme_ncx, "extreme.ncx").is_err());

        {
            let file = fs::File::create(&epub_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let deflated =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

            zip.start_file("META-INF\\container.xml", deflated).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS\content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#,
            )
            .unwrap();

            zip.start_file("OEBPS\\content.opf", deflated).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Deep Book</dc:title></metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="img1" href="images/cover.png" media-type="image/png"/>
  </manifest>
  <spine toc="ncx"><itemref idref="c1"/></spine>
</package>"#,
            )
            .unwrap();

            zip.start_file("OEBPS\\toc.ncx", deflated).unwrap();
            zip.write_all(ncx.as_bytes()).unwrap();

            zip.start_file("OEBPS\\ch1.xhtml", deflated).unwrap();
            zip.write_all(
                br#"<html><body>
<img src="images/cover.png" alt="Cover"/>
<a href="ftp://files.example/a">ftp</a>
<a href="ssh://host">ssh</a>
<a href="http://mdasset.localhost/pic.png">internal</a>
<a href="https://example.com">ok</a>
</body></html>"#,
            )
            .unwrap();

            zip.start_file("OEBPS\\images\\cover.png", deflated)
                .unwrap();
            zip.write_all(b"\x89PNG\r\n\x1a\nOK").unwrap();
            zip.finish().unwrap();
        }

        let doc = parse_epub_file(&epub_path, Some(0), Some(temp.path())).expect("parse epub");
        assert_eq!(doc.toc.len(), MAX_EPUB_TOC_DEPTH);
        assert!(!doc.html.contains("ftp://"));
        assert!(!doc.html.contains("ssh://"));
        assert!(!doc.html.contains("mdasset.localhost"));
        assert!(doc.html.contains("href=\"https://example.com\""));
        assert!(doc.html.contains("OEBPS/images/cover.png"));

        let book_hex = crate::workspace::hex_encode(b"edge-cases.epub");
        let scope = WorkspaceScope::Folder {
            root: std::path::PathBuf::from(normalize_display_path(
                &fs::canonicalize(temp.path()).unwrap(),
            )),
        };
        let asset = read_scoped_epub_asset(&scope, &format!("/{book_hex}/OEBPS/images/cover.png"))
            .expect("backslash zip entry readable via normalized path");
        assert_eq!(asset.bytes, b"\x89PNG\r\n\x1a\nOK");
    }

    #[test]
    fn reads_epub_asset_via_direct_fast_path_and_case_insensitive_fallback() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let temp = TempDir::new().unwrap();
        let epub_path = temp.path().join("asset-fastpath.epub");

        {
            let file = fs::File::create(&epub_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zip.start_file("OEBPS/images/fig.png", opts).unwrap();
            zip.write_all(b"\x89PNG-EXACT").unwrap();
            zip.start_file("OEBPS/IMAGES/FIG2.PNG", opts).unwrap();
            zip.write_all(b"\x89PNG-UPPER").unwrap();
            zip.finish().unwrap();
        }

        let book_hex = crate::workspace::hex_encode(b"asset-fastpath.epub");
        let scope = WorkspaceScope::Folder {
            root: PathBuf::from(normalize_display_path(
                &fs::canonicalize(temp.path()).unwrap(),
            )),
        };

        let exact = read_scoped_epub_asset(&scope, &format!("/{book_hex}/OEBPS/images/fig.png"))
            .expect("exact case fast path");
        assert_eq!(exact.bytes, b"\x89PNG-EXACT");

        let fallback =
            read_scoped_epub_asset(&scope, &format!("/{book_hex}/oebps/images/fig2.png"))
                .expect("case-insensitive fallback");
        assert_eq!(fallback.bytes, b"\x89PNG-UPPER");
    }

    #[test]
    fn extracts_body_and_cover_svg_ignoring_comments_and_quoted_brackets() {
        let xhtml = r#"<html><head><title>Ignored</title></head>
<!-- <body>decoy comment</body> -->
<body data-cond="x>y">
  <!-- <svg><image xlink:href="fake.png"/></svg> -->
  <svgicon data-x="1"></svgicon>
  <svg viewBox="0 0 100 100"><image title="a>b" xlink:href="images/cover.jpg"/></svg >
  <bodytext>Kept</bodytext>
</body></html>"#;

        let inner = extract_html_body_inner(xhtml);
        assert!(inner.contains("<bodytext>Kept</bodytext>"));
        assert!(!inner.contains("Ignored"));
        assert!(!inner.contains("decoy comment"));

        let converted = replace_cover_svg_images(inner);
        assert!(converted.contains(
            r#"<figure class="epub-cover"><img src="images/cover.jpg" alt="Cover" /></figure>"#
        ));
        assert!(!converted.contains(r#"src="fake.png""#));
        assert!(converted.contains("<svgicon data-x=\"1\"></svgicon>"));
    }

    #[test]
    fn rejects_internal_dtd_entities_and_dtd_comment_quote_bypass() {
        let dtd_quote_bypass = format!("<!DOCTYPE r [ <!-- ' --> ]>{}<r/>", "<a>".repeat(300));
        assert!(parse_xml_doc(&dtd_quote_bypass, "dtd-quote.xml").is_err());

        let dtd_entity = r#"<!DOCTYPE r [ <!ENTITY a "payload"> ]><r>&a;</r>"#;
        assert!(parse_xml_doc(dtd_entity, "dtd-entity.xml").is_err());

        // Valid EPUB 2 external DOCTYPE without internal `[` subset remains accepted.
        let external_doctype = r#"<?xml version="1.0"?><!DOCTYPE ncx PUBLIC "-//NISO//DTD ncx 2005-1//EN" "ncx.dtd"><ncx/>"#;
        assert!(parse_xml_doc(external_doctype, "toc.ncx").is_ok());
    }

    #[test]
    fn replace_cover_svg_images_handles_unclosed_nested_svg_and_decodes_xml_entities() {
        let cover_with_amp = r#"<svg><image xlink:href="images/Tom&amp;Jerry.jpg"/></svg>"#;
        let out = replace_cover_svg_images(cover_with_amp);
        assert_eq!(
            out,
            r#"<figure class="epub-cover"><img src="images/Tom&amp;Jerry.jpg" alt="Cover" /></figure>"#
        );

        let unclosed_flood = format!("<svg>{}", "<svg ".repeat(20_000));
        let flooded_out = replace_cover_svg_images(&unclosed_flood);
        assert_eq!(flooded_out.len(), unclosed_flood.len());
    }

    #[test]
    fn read_zip_file_counted_reports_decompressed_bytes_past_limit_and_epub_search_accounts_for_it()
    {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let temp = TempDir::new().unwrap();
        let epub_path = temp.path().join("counted.epub");
        let chapter_html = format!("<html><body><p>{}</p></body></html>", "A".repeat(4096));

        {
            let file = fs::File::create(&epub_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
            zip.start_file("content.opf", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Counted Book</dc:title></metadata><manifest><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/></spine></package>"#,
            )
            .unwrap();
            zip.start_file("ch1.xhtml", opts).unwrap();
            zip.write_all(chapter_html.as_bytes()).unwrap();
            zip.finish().unwrap();
        }

        // Verify counted extraction returns actual decompressed byte count > compressed file size.
        let file = fs::File::open(&epub_path).unwrap();
        let file_len = file.metadata().unwrap().len();
        let (_title, _chapters, raw_bytes_read) =
            extract_epub_searchable_chapters(&epub_path, || false).unwrap();
        assert!(raw_bytes_read >= chapter_html.len() as u64);
        assert!(raw_bytes_read > file_len);

        // Verify bounded read reports 0 bytes read when rejected by declared header size.
        let mut archive = ZipArchive::new(file).unwrap();
        let entry = archive.by_name("ch1.xhtml").unwrap();
        let (res, counted) = read_zip_file_counted(entry, "ch1.xhtml", 64);
        assert!(matches!(res, Err(CoreError::FileTooLarge { .. })));
        assert_eq!(counted, 0);

        // Verify when entry passes declared limit (exact match) we read bytes; small limit counts actual read.
        let mut archive2 = ZipArchive::new(fs::File::open(&epub_path).unwrap()).unwrap();
        let entry2 = archive2.by_name("ch1.xhtml").unwrap();
        let (res2, counted2) =
            read_zip_file_counted(entry2, "ch1.xhtml", chapter_html.len() as u64);
        assert!(res2.is_ok());
        assert_eq!(counted2, chapter_html.len() as u64);
    }

    #[test]
    fn extract_epub_cover_image_handles_epub3_epub2_and_rejects_svg() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let png_bytes: &[u8] = &[
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R',
        ];
        let temp = TempDir::new().unwrap();

        let epub3_path = temp.path().join("epub3.epub");
        {
            let file = fs::File::create(&epub3_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
            zip.start_file("OEBPS/content.opf", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><package version="3.0"><metadata/><manifest><item id="c" href="images/c.png" media-type="image/png" properties="cover-image"/><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/></spine></package>"#).unwrap();
            zip.start_file("OEBPS/images/c.png", opts).unwrap();
            zip.write_all(png_bytes).unwrap();
            zip.finish().unwrap();
        }
        let epub3_path = crate::workspace::canonical_display_path(&epub3_path);
        let cover3 = extract_epub_cover_image(&epub3_path, 1024 * 1024)
            .unwrap()
            .expect("epub3 cover");
        assert_eq!(cover3.mime_type, "image/png");
        assert_eq!(cover3.bytes, png_bytes);

        let epub2_path = temp.path().join("epub2.epub");
        {
            let file = fs::File::create(&epub2_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
            zip.start_file("content.opf", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><package version="2.0"><metadata><meta name="cover" content="cov-img"/></metadata><manifest><item id="cov-img" href="art.png" media-type="image/png"/><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/></spine></package>"#).unwrap();
            zip.start_file("art.png", opts).unwrap();
            zip.write_all(png_bytes).unwrap();
            zip.finish().unwrap();
        }
        let epub2_path = crate::workspace::canonical_display_path(&epub2_path);
        let cover2 = extract_epub_cover_image(&epub2_path, 1024 * 1024)
            .unwrap()
            .expect("epub2 cover");
        assert_eq!(cover2.mime_type, "image/png");

        let svg_only_path = temp.path().join("svg-cover.epub");
        {
            let file = fs::File::create(&svg_only_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
            zip.start_file("content.opf", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><package version="3.0"><metadata/><manifest><item id="cov" href="cover.svg" media-type="image/svg+xml" properties="cover-image"/><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/></spine></package>"#).unwrap();
            zip.start_file("cover.svg", opts).unwrap();
            zip.write_all(b"<svg></svg>").unwrap();
            zip.finish().unwrap();
        }
        let svg_only_path = crate::workspace::canonical_display_path(&svg_only_path);
        assert!(extract_epub_cover_image(&svg_only_path, 1024 * 1024)
            .unwrap()
            .is_none());

        // Oversized primary cover-image should fall back to smaller cover-thumb.png.
        let fallback_path = temp.path().join("fallback.epub");
        {
            let file = fs::File::create(&fallback_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content%20opf.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
            zip.start_file("OEBPS/content opf.opf", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><package version="3.0"><metadata/><manifest><item id="cover-hd" href="cover-hd.png" media-type="image/png" properties="cover-image"/><item id="cover-thumb" href="cover-thumb.png" media-type="image/png"/><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/></spine></package>"#).unwrap();
            let mut big_png = png_bytes.to_vec();
            big_png.extend(vec![0u8; 4096]);
            zip.start_file("OEBPS/cover-hd.png", opts).unwrap();
            zip.write_all(&big_png).unwrap();
            zip.start_file("OEBPS/cover-thumb.png", opts).unwrap();
            zip.write_all(png_bytes).unwrap();
            zip.finish().unwrap();
        }
        let fallback_path = crate::workspace::canonical_display_path(&fallback_path);
        let fb_cover = extract_epub_cover_image(&fallback_path, 1024)
            .unwrap()
            .expect("should fall back to cover-thumb.png");
        assert_eq!(fb_cover.bytes, png_bytes);

        // EPUB 2 meta cover referencing href instead of manifest id, after an empty meta tag.
        let href_meta_path = temp.path().join("epub2-href.epub");
        {
            let file = fs::File::create(&href_meta_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
            zip.start_file("content.opf", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><package version="2.0"><metadata><meta name="cover" content=""/><meta name="cover" content="images/art.png"/></metadata><manifest><item id="img01" href="images/art.png" media-type="image/png"/><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/></spine></package>"#).unwrap();
            zip.start_file("images/art.png", opts).unwrap();
            zip.write_all(png_bytes).unwrap();
            zip.finish().unwrap();
        }
        let href_meta_path = crate::workspace::canonical_display_path(&href_meta_path);
        let href_cover = extract_epub_cover_image(&href_meta_path, 1024 * 1024)
            .unwrap()
            .expect("should match epub2 href meta");
        assert_eq!(href_cover.bytes, png_bytes);
    }

    #[test]
    fn check_xml_nesting_depth_rejects_excessive_cdata_markup_tokens() {
        let mut xml = String::from("<root><![CDATA[");
        xml.push_str(&"<".repeat(200_005));
        xml.push_str("]]></root>");
        let err = check_xml_nesting_depth(&xml, 64, 100_000, "test.xml").unwrap_err();
        assert!(err.to_string().contains("excessive markup tokens"));

        let mut eq_xml = String::from("<root><![CDATA[");
        eq_xml.push_str(&"=".repeat(400_005));
        eq_xml.push_str("]]></root>");
        let eq_err = check_xml_nesting_depth(&eq_xml, 64, 100_000, "eq.xml").unwrap_err();
        assert!(eq_err.to_string().contains("excessive markup tokens"));
    }

    #[test]
    fn parse_epub_decodes_percent_encoded_opf_path_and_ignores_script_svg() {
        let temp = TempDir::new().unwrap();
        let epub_path = temp.path().join("encoded-opf.epub");
        {
            let file = fs::File::create(&epub_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content%20opf.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
            zip.start_file("OEBPS/content opf.opf", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><package version="3.0"><metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">Encoded OPF</dc:title></metadata><manifest><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/></spine></package>"#).unwrap();
            zip.start_file("OEBPS/ch1.xhtml", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><html><body><script>const x = '<svg><image href="fake.png"/></svg>';</script><p>Real body text</p></body></html>"#).unwrap();
            zip.finish().unwrap();
        }
        let doc = parse_epub_file(&epub_path, None, Some(temp.path()))
            .expect("percent-encoded OPF should parse");
        assert_eq!(doc.title, "Encoded OPF");
        assert!(doc.html.contains("Real body text"));
        assert!(!doc.html.contains("fake.png"));
    }

    #[test]
    fn epub_index_cache_distinguishes_same_size_and_mtime_archives() {
        let temp = TempDir::new().unwrap();
        let epub_path = temp.path().join("swap.epub");

        let write_epub = |entry_name: &str, body: &[u8]| {
            let file = fs::File::create(&epub_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file(entry_name, opts).unwrap();
            zip.write_all(body).unwrap();
            zip.finish().unwrap();
        };

        write_epub("OEBPS/ch_a.xhtml", b"<p>alpha</p>");
        let mut file_a = fs::File::open(&epub_path).unwrap();
        let size_a = file_a.metadata().unwrap().len();
        let mtime = file_a.metadata().unwrap().modified().ok();
        let fp_a = compute_epub_fingerprint(&mut file_a, size_a).unwrap();
        let archive_a = ZipArchive::new(file_a).unwrap();
        let key_a = EpubIndexCacheKey {
            path: epub_path.clone(),
            file_size: size_a,
            modified: mtime,
            entry_count: archive_a.len(),
            content_fingerprint: fp_a,
        };
        let idx_a = get_or_build_entry_index(&key_a, &archive_a);
        assert!(idx_a.resolve("OEBPS/ch_a.xhtml").is_some());
        drop(archive_a);

        write_epub("OEBPS/ch_b.xhtml", b"<p>bravo</p>");
        let mut file_b = fs::File::open(&epub_path).unwrap();
        let size_b = file_b.metadata().unwrap().len();
        assert_eq!(size_a, size_b);
        let fp_b = compute_epub_fingerprint(&mut file_b, size_b).unwrap();
        assert_ne!(fp_a, fp_b);
        let archive_b = ZipArchive::new(file_b).unwrap();
        let key_b = EpubIndexCacheKey {
            path: epub_path.clone(),
            file_size: size_b,
            modified: mtime,
            entry_count: archive_b.len(),
            content_fingerprint: fp_b,
        };
        let idx_b = get_or_build_entry_index(&key_b, &archive_b);
        assert!(idx_b.resolve("OEBPS/ch_b.xhtml").is_some());
        assert!(idx_b.resolve("OEBPS/ch_a.xhtml").is_none());
    }

    #[test]
    fn epub_adds_noopener_only_to_external_http_links() {
        let html = r##"<p><a id="a1"></a><a href="#reed-epub-sec:1:x">ch2</a><a href="https://example.com">ext</a></p>"##;
        let out = add_noopener_to_external_links(html);
        assert!(out.contains(r#"<a id="a1"></a>"#));
        assert!(out.contains(r##"<a href="#reed-epub-sec:1:x">ch2</a>"##));
        assert!(out.contains(r#"<a href="https://example.com" rel="noopener noreferrer">ext</a>"#));
    }
}
