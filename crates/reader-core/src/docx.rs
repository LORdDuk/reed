use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use ammonia::{Builder, UrlRelative};
use comrak::Anchorizer;
use roxmltree::{Document, Node, ParsingOptions};
use zip::result::ZipError;
use zip::ZipArchive;

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::epub::book_asset_url;
use crate::error::CoreError;
use crate::format::{is_docx_file, DocumentFormat};
use crate::markdown::{compute_stats, DocumentSectionInfo, RenderedDocument, TocItem};
use crate::plaintext::{decode_text_bytes, escape_html};
use crate::workspace::{
    compute_relative_hex, contains_control_or_url_ws, has_url_scheme, image_mime_for_path,
    is_internal_protocol_url, is_protocol_relative_or_backslash_url, normalize_display_path,
    percent_decode_str, ScopedAsset,
};

pub const MAX_DOCX_BYTES: u64 = 50 * 1024 * 1024;
pub(crate) const MAX_DOCX_SEARCH_BYTES: u64 = 30 * 1024 * 1024;
const MAX_DOCX_SEARCH_RAW_BYTES: u64 = 24 * 1024 * 1024;
pub const MAX_DOCX_XML_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_DOCX_ENTRIES: usize = 4_096;
const MAX_DOCX_XML_NODES: u32 = 300_000;
const MAX_DOCX_XML_DEPTH: usize = 128;
const DOCX_SECTION_THRESHOLD_BYTES: usize = 128 * 1024;
const DOCX_FALLBACK_CHUNK_BYTES: usize = 64 * 1024;
const MAX_STYLE_INHERIT_DEPTH: usize = 16;
const MAX_TABLE_SPAN: usize = 64;
const MAX_DOCX_NESTING_DEPTH: usize = 48;

#[derive(Debug, Clone)]
pub(crate) struct DocxSearchSection {
    pub section_index: Option<usize>,
    pub title: Option<String>,
    pub start_line: usize,
    pub text: String,
}

struct DocxArchiveIndex {
    exact: HashMap<String, String>,
    lower_to_actual: HashMap<String, (String, String)>,
}

impl DocxArchiveIndex {
    fn from_archive<R: Read + std::io::Seek>(archive: &ZipArchive<R>) -> Self {
        let mut exact = HashMap::with_capacity(archive.len());
        let mut lower_to_actual = HashMap::with_capacity(archive.len());
        for raw_name in archive.file_names() {
            let normalized = normalize_docx_zip_path(raw_name);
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

    fn resolve_actual(&self, candidate: &str) -> Option<(String, String)> {
        let norm = normalize_docx_zip_path(candidate);
        if norm.is_empty() {
            return None;
        }
        if let Some(actual) = self.exact.get(&norm) {
            return Some((norm, actual.clone()));
        }
        self.lower_to_actual
            .get(&norm.to_ascii_lowercase())
            .cloned()
    }
}

#[derive(Debug, Clone, Default)]
struct DocxRelationships {
    links: HashMap<String, String>,
    images: HashMap<String, String>,
}

#[derive(Debug, Clone, Default)]
struct DocxParagraphStyle {
    name: Option<String>,
    based_on: Option<String>,
    outline_level: Option<u8>,
    num_id: Option<String>,
    ilvl: Option<usize>,
}

#[derive(Debug, Clone, Default)]
struct DocxStyles {
    paragraphs: HashMap<String, DocxParagraphStyle>,
}

impl DocxStyles {
    fn heading_level(&self, style_id: &str) -> Option<u8> {
        let mut current = Some(style_id);
        let mut depth = 0usize;
        while let Some(id) = current {
            if depth >= MAX_STYLE_INHERIT_DEPTH {
                break;
            }
            depth += 1;
            let Some(style) = self.paragraphs.get(id) else {
                return match_heading_name(id);
            };
            if let Some(lvl) = style.outline_level {
                return (lvl <= 5).then_some(lvl + 1);
            }
            if let Some(lvl) = match_heading_name(id) {
                return Some(lvl);
            }
            if let Some(name) = style.name.as_deref() {
                if let Some(lvl) = match_heading_name(name) {
                    return Some(lvl);
                }
            }
            current = style.based_on.as_deref();
        }
        None
    }

    fn numbering(&self, style_id: &str) -> Option<(String, usize)> {
        let mut current = Some(style_id);
        let mut depth = 0usize;
        while let Some(id) = current {
            if depth >= MAX_STYLE_INHERIT_DEPTH {
                break;
            }
            depth += 1;
            let style = self.paragraphs.get(id)?;
            if let Some(num_id) = style.num_id.as_ref() {
                return Some((num_id.clone(), style.ilvl.unwrap_or(0)));
            }
            current = style.based_on.as_deref();
        }
        None
    }
}

#[derive(Debug, Clone, Default)]
struct DocxNumbering {
    num_to_abstract: HashMap<String, String>,
    level_ordered: HashMap<(String, usize), bool>,
}

impl DocxNumbering {
    fn is_ordered(&self, num_id: &str, ilvl: usize) -> bool {
        let Some(abstract_id) = self.num_to_abstract.get(num_id) else {
            return false;
        };
        if let Some(&ordered) = self.level_ordered.get(&(abstract_id.clone(), ilvl)) {
            return ordered;
        }
        self.level_ordered
            .get(&(abstract_id.clone(), 0))
            .copied()
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone)]
struct RenderedBlock {
    html: String,
    plain_text: String,
    heading: Option<(u8, String, String, usize)>,
    footnote_ids: Vec<String>,
    bookmark_ids: Vec<String>,
    start_line: usize,
}

#[derive(Debug, Clone)]
struct ListEntry {
    ordered: bool,
    level: usize,
    html: String,
    plain_text: String,
    footnote_ids: Vec<String>,
    bookmark_ids: Vec<String>,
    start_line: usize,
}

struct RenderContext {
    book_hex: Option<String>,
    search_mode: bool,
    rels: Arc<DocxRelationships>,
    styles: Arc<DocxStyles>,
    numbering: DocxNumbering,
    anchorizer: Anchorizer,
    allowed_asset_urls: HashSet<String>,
    seen_bookmarks: HashSet<String>,
    footnote_order: HashMap<String, usize>,
    next_footnote_num: usize,
    next_block_line: usize,
    blocks: Vec<RenderedBlock>,
    pending_list: Vec<ListEntry>,
}

impl RenderContext {
    fn new(
        book_hex: Option<String>,
        search_mode: bool,
        rels: Arc<DocxRelationships>,
        styles: Arc<DocxStyles>,
        numbering: DocxNumbering,
    ) -> Self {
        Self {
            book_hex,
            search_mode,
            rels,
            styles,
            numbering,
            anchorizer: Anchorizer::new(),
            allowed_asset_urls: HashSet::new(),
            seen_bookmarks: HashSet::new(),
            footnote_order: HashMap::new(),
            next_footnote_num: 1,
            next_block_line: 1,
            blocks: Vec::new(),
            pending_list: Vec::new(),
        }
    }

    fn alloc_line(&mut self) -> usize {
        let line = self.next_block_line;
        self.next_block_line += 1;
        line
    }

    fn register_footnote(&mut self, id: &str) -> usize {
        if let Some(&num) = self.footnote_order.get(id) {
            return num;
        }
        let num = self.next_footnote_num;
        self.next_footnote_num += 1;
        self.footnote_order.insert(id.to_string(), num);
        num
    }

    fn flush_list(&mut self) {
        if self.pending_list.is_empty() {
            return;
        }
        let items = std::mem::take(&mut self.pending_list);
        let start_line = items.first().map_or(1, |e| e.start_line);
        let mut html = String::new();
        let mut plain_text = String::new();
        let mut footnote_ids = Vec::new();
        let mut bookmark_ids = Vec::new();
        let mut stack: Vec<(usize, bool)> = Vec::new();

        for item in items {
            let tag = if item.ordered { "ol" } else { "ul" };
            while let Some(&(top_lvl, top_ord)) = stack.last() {
                if item.level < top_lvl {
                    let close = if top_ord { "</ol>" } else { "</ul>" };
                    html.push_str(close);
                    stack.pop();
                } else if item.level == top_lvl && item.ordered != top_ord {
                    let close = if top_ord { "</ol>" } else { "</ul>" };
                    html.push_str(close);
                    stack.pop();
                    break;
                } else {
                    break;
                }
            }

            if stack
                .last()
                .is_none_or(|&(top_lvl, _)| item.level > top_lvl)
            {
                let _ = write!(html, "<{tag}>");
                stack.push((item.level, item.ordered));
            }

            let _ = writeln!(
                html,
                "<li data-sourcepos=\"{}:1-{}:1\">{}</li>",
                item.start_line, item.start_line, item.html
            );
            let flat = flatten_single_line(&item.plain_text);
            plain_text.push_str(flat.trim());
            plain_text.push('\n');
            footnote_ids.extend(item.footnote_ids);
            bookmark_ids.extend(item.bookmark_ids);
        }

        while let Some((_, top_ord)) = stack.pop() {
            html.push_str(if top_ord { "</ol>" } else { "</ul>" });
        }
        html.push('\n');

        self.blocks.push(RenderedBlock {
            html,
            plain_text,
            heading: None,
            footnote_ids,
            bookmark_ids,
            start_line,
        });
    }
}

/// Parse a `.docx` file into a sanitized, optionally paginated `RenderedDocument`.
pub fn parse_docx_file(
    docx_path: &Path,
    requested_section: Option<usize>,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    parse_docx_file_with_threshold(
        docx_path,
        requested_section,
        asset_root,
        DOCX_SECTION_THRESHOLD_BYTES,
        DOCX_FALLBACK_CHUNK_BYTES,
    )
}

pub(crate) fn parse_docx_file_with_threshold(
    docx_path: &Path,
    requested_section: Option<usize>,
    asset_root: Option<&Path>,
    section_threshold_bytes: usize,
    chunk_bytes: usize,
) -> Result<RenderedDocument, CoreError> {
    let file = fs::File::open(docx_path)?;
    parse_docx_from_file_with_threshold(
        file,
        docx_path,
        requested_section,
        asset_root,
        section_threshold_bytes,
        chunk_bytes,
    )
}

pub(crate) fn parse_docx_from_file(
    file: fs::File,
    docx_path: &Path,
    requested_section: Option<usize>,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    parse_docx_from_file_with_threshold(
        file,
        docx_path,
        requested_section,
        asset_root,
        DOCX_SECTION_THRESHOLD_BYTES,
        DOCX_FALLBACK_CHUNK_BYTES,
    )
}

fn parse_docx_from_file_with_threshold(
    file: fs::File,
    docx_path: &Path,
    requested_section: Option<usize>,
    asset_root: Option<&Path>,
    section_threshold_bytes: usize,
    chunk_bytes: usize,
) -> Result<RenderedDocument, CoreError> {
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    if size_bytes > MAX_DOCX_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(docx_path),
            size_bytes,
            limit_bytes: MAX_DOCX_BYTES,
        });
    }

    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("无效的 DOCX 文档压缩包：{err}")))?;
    if archive.len() > MAX_DOCX_ENTRIES {
        return Err(CoreError::Render(format!(
            "DOCX 内部条目数量超出安全上限（{} > {MAX_DOCX_ENTRIES}）。",
            archive.len()
        )));
    }
    let index = DocxArchiveIndex::from_archive(&archive);

    let (core_title, core_author) = read_core_metadata(&mut archive, &index);
    let rels = Arc::new(read_relationships(
        &mut archive,
        &index,
        "word/_rels/document.xml.rels",
    ));
    let fn_rels = Arc::new(read_relationships(
        &mut archive,
        &index,
        "word/_rels/footnotes.xml.rels",
    ));
    let styles = Arc::new(read_styles(&mut archive, &index));
    let numbering = read_numbering(&mut archive, &index);

    let book_hex = asset_root
        .and_then(|root| compute_relative_hex(docx_path, Some(root)))
        .or_else(|| {
            docx_path
                .parent()
                .and_then(|root| compute_relative_hex(docx_path, Some(root)))
        });

    let doc_bytes = read_zip_entry_bounded(
        &mut archive,
        &index,
        "word/document.xml",
        MAX_DOCX_XML_BYTES,
    )?;
    let (doc_xml, _) = decode_text_bytes(&doc_bytes);
    let xml_doc = parse_xml_strict(&doc_xml, "word/document.xml")?;

    let mut ctx = RenderContext::new(book_hex.clone(), false, rels, styles, numbering);
    if let Some(body) = xml_doc.descendants().find(|n| tag_is(*n, "body")) {
        render_container_blocks(body, &mut ctx, 0);
        ctx.flush_list();
    }

    let footnotes = read_footnotes(
        &mut archive,
        &index,
        &fn_rels,
        &ctx.styles,
        book_hex.as_deref(),
        &mut ctx.allowed_asset_urls,
    );

    let total_plain_bytes: usize = ctx.blocks.iter().map(|b| b.plain_text.len()).sum();
    let mut full_plain = String::with_capacity(total_plain_bytes);
    for b in &ctx.blocks {
        full_plain.push_str(&b.plain_text);
    }
    let mut stats = compute_stats(&full_plain);
    stats.lines = ctx.next_block_line.saturating_sub(1);

    let first_h1 = ctx.blocks.iter().find_map(|b| {
        b.heading
            .as_ref()
            .filter(|(lvl, _, _, _)| *lvl == 1)
            .map(|(_, t, _, _)| t.clone())
    });
    let title = core_title
        .or(first_h1)
        .or_else(|| {
            docx_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "Untitled DOCX".to_string());

    let sections = split_blocks_into_sections(&ctx.blocks, section_threshold_bytes, chunk_bytes);
    let paginated = sections.len() > 1;
    let active_idx = requested_section
        .unwrap_or(0)
        .min(sections.len().saturating_sub(1));

    let mut toc = Vec::new();
    for (sec_idx, (sec_title, range)) in sections.iter().enumerate() {
        let mut has_heading = false;
        for block in &ctx.blocks[range.clone()] {
            if let Some((level, h_title, h_id, line)) = &block.heading {
                has_heading = true;
                toc.push(TocItem {
                    id: h_id.clone(),
                    level: *level,
                    title: h_title.clone(),
                    line: *line,
                    section_index: paginated.then_some(sec_idx),
                });
            }
        }
        if paginated && !has_heading {
            let line = ctx.blocks.get(range.start).map_or(1, |b| b.start_line);
            toc.push(TocItem {
                id: format!("docx-sec-{sec_idx}"),
                level: 1,
                title: sec_title.clone(),
                line,
                section_index: Some(sec_idx),
            });
        }
    }

    let (_, active_range) = &sections[active_idx];
    let mut raw_html = String::new();
    if paginated {
        let _ = writeln!(
            raw_html,
            "<div id=\"docx-sec-{active_idx}\" class=\"docx-section-anchor\"></div>"
        );
    }
    if active_idx == 0 {
        if let Some(author) = core_author
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let _ = writeln!(
                raw_html,
                "<p class=\"docx-book-meta\">作者：{}</p>",
                escape_html(author)
            );
        }
    }

    let mut active_fn_ids: Vec<String> = Vec::new();
    let mut seen_fn = HashSet::new();
    for block in &ctx.blocks[active_range.clone()] {
        raw_html.push_str(&block.html);
        for fid in &block.footnote_ids {
            if seen_fn.insert(fid.clone()) && footnotes.contains_key(fid) {
                active_fn_ids.push(fid.clone());
            }
        }
    }

    if !active_fn_ids.is_empty() {
        raw_html.push_str("<section class=\"docx-footnotes\"><hr><ol>\n");
        for fid in &active_fn_ids {
            let num = ctx.footnote_order.get(fid).copied().unwrap_or(1);
            let fn_html = footnotes.get(fid).map(String::as_str).unwrap_or("");
            let fn_key = make_docx_safe_id("", fid).unwrap_or_else(|| num.to_string());
            let _ = writeln!(
                raw_html,
                "<li id=\"docx-fn-{fn_key}\" value=\"{num}\">{fn_html} <a class=\"footnote-backref\" href=\"#docx-fnref-{fn_key}\" aria-label=\"返回正文\">↩</a></li>"
            );
        }
        raw_html.push_str("</ol></section>\n");
    }

    if paginated {
        let mut bookmark_to_section = HashMap::new();
        for (sec_idx, (_, range)) in sections.iter().enumerate() {
            for block in &ctx.blocks[range.clone()] {
                for bm_id in &block.bookmark_ids {
                    bookmark_to_section.entry(bm_id.as_str()).or_insert(sec_idx);
                }
            }
        }
        if !bookmark_to_section.is_empty() {
            raw_html =
                rewrite_cross_section_bookmark_hrefs(&raw_html, active_idx, &bookmark_to_section);
        }
    }

    let clean_html = sanitize_docx_html(&raw_html, &ctx.allowed_asset_urls);

    let section = paginated.then(|| DocumentSectionInfo {
        section_ids: Vec::new(),
        index: active_idx,
        total: sections.len(),
        title: sections[active_idx].0.clone(),
        has_prev: active_idx > 0,
        has_next: active_idx + 1 < sections.len(),
    });

    Ok(RenderedDocument {
        path: Some(normalize_display_path(docx_path)),
        file_name: docx_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned()),
        title,
        format: DocumentFormat::Docx,
        encoding: Some("UTF-8".to_string()),
        dialect: DialectInfo {
            id: "docx".to_string(),
            name: "DOCX · Word 文档".to_string(),
            raw_html_policy: RawHtmlPolicy::Sanitized,
            extensions: vec!["docx".to_string()],
        },
        html: clean_html,
        toc,
        stats,
        section,
        resource_url: None,
        file_size_bytes: Some(size_bytes),
        front_matter: None,
    })
}

/// Extract searchable text sections from a `.docx` file respecting size limits and cancellation.
#[cfg(test)]
pub(crate) fn extract_docx_searchable_sections<F>(
    docx_path: &Path,
    is_cancelled: &F,
) -> Result<(String, Vec<DocxSearchSection>, u64), CoreError>
where
    F: Fn() -> bool,
{
    let file = fs::File::open(docx_path)?;
    extract_docx_searchable_sections_from_file(file, docx_path, is_cancelled)
}

pub(crate) fn extract_docx_searchable_sections_from_file<F>(
    file: fs::File,
    docx_path: &Path,
    is_cancelled: &F,
) -> Result<(String, Vec<DocxSearchSection>, u64), CoreError>
where
    F: Fn() -> bool,
{
    if is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    if size_bytes > MAX_DOCX_SEARCH_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(docx_path),
            size_bytes,
            limit_bytes: MAX_DOCX_SEARCH_BYTES,
        });
    }

    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("Invalid DOCX archive: {err}")))?;
    if archive.len() > MAX_DOCX_ENTRIES {
        return Err(CoreError::Render(format!(
            "DOCX archive exceeds entry limit ({} > {MAX_DOCX_ENTRIES})",
            archive.len()
        )));
    }
    let index = DocxArchiveIndex::from_archive(&archive);
    let (core_title, _) = read_core_metadata(&mut archive, &index);
    let rels = Arc::new(read_relationships(
        &mut archive,
        &index,
        "word/_rels/document.xml.rels",
    ));
    let styles = Arc::new(read_styles(&mut archive, &index));
    let numbering = read_numbering(&mut archive, &index);

    let (doc_bytes, raw_bytes) = read_zip_entry_counted(
        &mut archive,
        &index,
        "word/document.xml",
        MAX_DOCX_SEARCH_RAW_BYTES,
    )?;
    if is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    let (doc_xml, _) = decode_text_bytes(&doc_bytes);
    let xml_doc = parse_xml_strict(&doc_xml, "word/document.xml")?;

    let mut ctx = RenderContext::new(None, true, rels, styles, numbering);
    if let Some(body) = xml_doc.descendants().find(|n| tag_is(*n, "body")) {
        render_container_blocks(body, &mut ctx, 0);
        ctx.flush_list();
    }

    let title = core_title
        .or_else(|| {
            ctx.blocks.iter().find_map(|b| {
                b.heading
                    .as_ref()
                    .filter(|(lvl, _, _, _)| *lvl == 1)
                    .map(|(_, t, _, _)| t.clone())
            })
        })
        .or_else(|| {
            docx_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "Untitled DOCX".to_string());

    let sections = split_blocks_into_sections(
        &ctx.blocks,
        DOCX_SECTION_THRESHOLD_BYTES,
        DOCX_FALLBACK_CHUNK_BYTES,
    );
    let paginated = sections.len() > 1;
    let mut out = Vec::with_capacity(sections.len());

    for (sec_idx, (sec_title, range)) in sections.into_iter().enumerate() {
        if is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        if range.is_empty() {
            continue;
        }
        let mut text = String::new();
        for block in &ctx.blocks[range.clone()] {
            text.push_str(&block.plain_text);
        }
        let start_line = ctx.blocks.get(range.start).map_or(1, |b| b.start_line);
        out.push(DocxSearchSection {
            section_index: paginated.then_some(sec_idx),
            title: paginated.then_some(sec_title),
            start_line,
            text,
        });
    }

    Ok((title, out, raw_bytes))
}

/// Read an embedded image strictly from `word/media/*` inside a validated `.docx` archive.
pub(crate) fn read_docx_archive_asset_with_limit(
    canonical_docx: &Path,
    normalized_entry: &str,
    max_bytes: u64,
) -> Result<ScopedAsset, CoreError> {
    if !is_docx_file(canonical_docx) {
        return Err(CoreError::OutOfScope(normalize_display_path(
            canonical_docx,
        )));
    }
    let clean_entry = normalize_docx_zip_path(normalized_entry);
    if !is_safe_docx_media_path(&clean_entry) {
        return Err(CoreError::OutOfScope(format!(
            "Disallowed DOCX asset entry: {clean_entry}"
        )));
    }
    let Some(mime_type) = image_mime_for_path(Path::new(&clean_entry)) else {
        return Err(CoreError::OutOfScope(format!(
            "Unsupported DOCX asset extension: {clean_entry}"
        )));
    };

    let file = crate::workspace::open_verified_canonical_file(canonical_docx)?;
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    if size_bytes > MAX_DOCX_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(canonical_docx),
            size_bytes,
            limit_bytes: MAX_DOCX_BYTES,
        });
    }

    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("Invalid DOCX archive: {err}")))?;
    if archive.len() > MAX_DOCX_ENTRIES {
        return Err(CoreError::Render(format!(
            "DOCX archive exceeds entry limit ({} > {MAX_DOCX_ENTRIES})",
            archive.len()
        )));
    }

    let direct_bytes = match archive.by_name(&clean_entry) {
        Ok(entry) => Some(read_zip_file_counted(entry, &clean_entry, max_bytes)?.0),
        Err(ZipError::FileNotFound) => None,
        Err(err) => {
            return Err(CoreError::Render(format!(
                "Failed to read DOCX media `{clean_entry}`: {err}"
            )));
        }
    };
    let bytes = match direct_bytes {
        Some(bytes) => bytes,
        None => {
            let index = DocxArchiveIndex::from_archive(&archive);
            read_zip_entry_bounded(&mut archive, &index, &clean_entry, max_bytes)?
        }
    };
    Ok(ScopedAsset { bytes, mime_type })
}

/// Extract the best raster cover/thumbnail image strictly from `word/media/*` inside a `.docx`.
pub fn extract_docx_cover_image(
    path: &Path,
    max_bytes: u64,
) -> Result<Option<ScopedAsset>, CoreError> {
    if !is_docx_file(path) {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    let file = crate::workspace::open_verified_canonical_file(path)?;
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    if size_bytes > MAX_DOCX_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(path),
            size_bytes,
            limit_bytes: MAX_DOCX_BYTES,
        });
    }

    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("Invalid DOCX archive: {err}")))?;
    if archive.len() > MAX_DOCX_ENTRIES {
        return Err(CoreError::Render(format!(
            "DOCX archive exceeds entry limit ({} > {MAX_DOCX_ENTRIES})",
            archive.len()
        )));
    }

    struct CoverCandidate {
        raw_name: String,
        clean_name: String,
        mime_type: &'static str,
        size: u64,
        is_named_cover: bool,
    }

    let mut candidates: Vec<CoverCandidate> = Vec::new();
    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index_raw(i) else {
            continue;
        };
        if !entry.is_file() {
            continue;
        }
        let raw_name = entry.name().to_string();
        let clean_name = normalize_docx_zip_path(&raw_name);
        if !is_safe_docx_media_path(&clean_name) {
            continue;
        }
        let Some(mime_type) = image_mime_for_path(Path::new(&clean_name)) else {
            continue;
        };
        if !matches!(
            mime_type,
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        ) {
            continue;
        }
        let sz = entry.size();
        if sz == 0 || sz > max_bytes {
            continue;
        }
        let file_name_lower = clean_name
            .rsplit('/')
            .next()
            .unwrap_or(&clean_name)
            .to_ascii_lowercase();
        candidates.push(CoverCandidate {
            raw_name,
            clean_name,
            mime_type,
            size: sz,
            is_named_cover: file_name_lower.contains("cover"),
        });
    }

    if candidates.is_empty() {
        return Ok(None);
    }

    candidates.sort_by(|a, b| a.clean_name.cmp(&b.clean_name));
    let best = candidates
        .iter()
        .find(|c| c.is_named_cover)
        .or_else(|| candidates.iter().find(|c| c.size >= 4096))
        .unwrap_or(&candidates[0]);

    let entry = archive
        .by_name(&best.raw_name)
        .map_err(|err| CoreError::Render(format!("Failed to read DOCX cover: {err}")))?;
    let (bytes, _) = read_zip_file_counted(entry, &best.clean_name, max_bytes)?;
    Ok(Some(ScopedAsset {
        bytes,
        mime_type: best.mime_type,
    }))
}

/// Sniff an extensionless ZIP archive on disk to distinguish `.docx` / `.xlsx` / `.pptx` / `.epub`.
pub fn sniff_zip_book_extension(path: &Path) -> &'static str {
    let Ok(file) = fs::File::open(path) else {
        return "epub";
    };
    if let Ok(meta) = file.metadata() {
        if meta.len() > crate::cbz::MAX_CBZ_BYTES {
            return "epub";
        }
    }
    let Ok(archive) = ZipArchive::new(file) else {
        return "epub";
    };
    if archive.len() > MAX_DOCX_ENTRIES {
        return "epub";
    }
    let mut has_xlsx = false;
    let mut has_pptx = false;
    let mut has_epub_marker = false;
    let mut has_raster_image = false;
    for name in archive.file_names() {
        let norm = normalize_docx_zip_path(name);
        if norm.eq_ignore_ascii_case("word/document.xml") {
            return "docx";
        }
        if norm.eq_ignore_ascii_case("xl/workbook.xml") {
            has_xlsx = true;
        }
        if norm.eq_ignore_ascii_case("ppt/presentation.xml") {
            has_pptx = true;
        }
        if norm.eq_ignore_ascii_case("mimetype")
            || norm.eq_ignore_ascii_case("META-INF/container.xml")
        {
            has_epub_marker = true;
        }
        if crate::cbz::is_cbz_raster_image_name(&norm) {
            has_raster_image = true;
        }
    }
    if has_xlsx {
        "xlsx"
    } else if has_pptx {
        "pptx"
    } else if !has_epub_marker && has_raster_image {
        "cbz"
    } else {
        "epub"
    }
}

fn split_blocks_into_sections(
    blocks: &[RenderedBlock],
    threshold_bytes: usize,
    chunk_bytes: usize,
) -> Vec<(String, std::ops::Range<usize>)> {
    if blocks.is_empty() {
        return vec![("正文".to_string(), 0..0)];
    }
    let total_bytes: usize = blocks.iter().map(|b| b.plain_text.len()).sum();
    if total_bytes <= threshold_bytes {
        return vec![("正文".to_string(), 0..blocks.len())];
    }

    let h1_positions: Vec<usize> = blocks
        .iter()
        .enumerate()
        .filter_map(|(idx, b)| {
            b.heading
                .as_ref()
                .filter(|(lvl, _, _, _)| *lvl == 1)
                .map(|_| idx)
        })
        .collect();

    if h1_positions.len() >= 2 {
        let mut out = Vec::new();
        if h1_positions[0] > 0 {
            out.push(("正文开头".to_string(), 0..h1_positions[0]));
        }
        for (i, &start) in h1_positions.iter().enumerate() {
            let end = h1_positions.get(i + 1).copied().unwrap_or(blocks.len());
            let title = blocks[start]
                .heading
                .as_ref()
                .map(|(_, t, _, _)| t.clone())
                .unwrap_or_else(|| format!("第 {} 节", i + 1));
            out.push((title, start..end));
        }
        return out;
    }

    let mut out = Vec::new();
    let mut start = 0usize;
    let mut acc = 0usize;
    let mut part = 1usize;
    let cap = chunk_bytes.max(1024);
    for (idx, block) in blocks.iter().enumerate() {
        if idx > start && acc >= cap {
            out.push((format!("第 {part} 部分"), start..idx));
            part += 1;
            start = idx;
            acc = 0;
        }
        acc = acc.saturating_add(block.plain_text.len());
    }
    if start < blocks.len() {
        out.push((format!("第 {part} 部分"), start..blocks.len()));
    }
    out
}

fn render_container_blocks(container: Node<'_, '_>, ctx: &mut RenderContext, depth: usize) {
    if depth >= MAX_DOCX_NESTING_DEPTH {
        return;
    }
    for child in container.children().filter(Node::is_element) {
        if tag_is(child, "p") {
            render_paragraph(child, ctx, depth + 1);
        } else if tag_is(child, "tbl") {
            ctx.flush_list();
            render_table(child, ctx, depth + 1);
        } else if tag_is(child, "sdt") {
            if let Some(content) = child.children().find(|n| tag_is(*n, "sdtContent")) {
                render_container_blocks(content, ctx, depth + 1);
            }
        } else if tag_is(child, "AlternateContent") {
            let before = ctx.blocks.len() + ctx.pending_list.len();
            if let Some(choice) = child.children().find(|n| tag_is(*n, "Choice")) {
                render_container_blocks(choice, ctx, depth + 1);
            }
            if ctx.blocks.len() + ctx.pending_list.len() == before {
                if let Some(fallback) = child.children().find(|n| tag_is(*n, "Fallback")) {
                    render_container_blocks(fallback, ctx, depth + 1);
                }
            }
        }
    }
}

fn render_paragraph(p: Node<'_, '_>, ctx: &mut RenderContext, depth: usize) {
    let p_pr = p.children().find(|n| tag_is(*n, "pPr"));
    let style_id = p_pr
        .and_then(|pr| pr.children().find(|n| tag_is(*n, "pStyle")))
        .and_then(|n| attr_local(n, "val"));
    let direct_outline = p_pr
        .and_then(|pr| pr.children().find(|n| tag_is(*n, "outlineLvl")))
        .and_then(|n| attr_local(n, "val"))
        .and_then(|v| v.parse::<u8>().ok());

    let heading_level = match direct_outline {
        Some(lvl) if lvl <= 5 => Some(lvl + 1),
        Some(_) => None,
        None => style_id.and_then(|id| ctx.styles.heading_level(id)),
    };

    let direct_num = p_pr.and_then(|pr| pr.children().find(|n| tag_is(*n, "numPr")));
    let num_info = if let Some(np) = direct_num {
        let num_id = np
            .children()
            .find(|n| tag_is(*n, "numId"))
            .and_then(|n| attr_local(n, "val"))
            .filter(|v| *v != "0");
        let ilvl = np
            .children()
            .find(|n| tag_is(*n, "ilvl"))
            .and_then(|n| attr_local(n, "val"))
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        num_id.map(|id| (id.to_string(), ilvl.min(8)))
    } else {
        style_id.and_then(|id| ctx.styles.numbering(id))
    };

    let mut html = String::new();
    let mut plain = String::new();
    let mut fn_ids = Vec::new();
    let mut bm_ids = Vec::new();
    let mut page_break = false;
    render_inline_children(
        p,
        ctx,
        &mut html,
        &mut plain,
        &mut fn_ids,
        &mut bm_ids,
        &mut page_break,
        depth,
        false,
    );

    if html.trim().is_empty() && !page_break {
        return;
    }

    if let Some((num_id, ilvl)) = num_info {
        if heading_level.is_none() {
            let line = ctx.alloc_line();
            let ordered = ctx.numbering.is_ordered(&num_id, ilvl);
            ctx.pending_list.push(ListEntry {
                ordered,
                level: ilvl,
                html,
                plain_text: plain,
                footnote_ids: fn_ids,
                bookmark_ids: bm_ids,
                start_line: line,
            });
            return;
        }
    }

    ctx.flush_list();
    let line = ctx.alloc_line();

    if let Some(level) = heading_level {
        let title_text = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        if !title_text.is_empty() {
            let slug = ctx.anchorizer.anchorize(&title_text);
            let id = format!("user-content-{slug}");
            let mut block_html = format!(
                "<h{level} id=\"{}\" data-sourcepos=\"{line}:1-{line}:1\">{html}</h{level}>\n",
                escape_html(&id)
            );
            if page_break {
                block_html.push_str("<hr class=\"docx-page-break\">\n");
            }
            ctx.blocks.push(RenderedBlock {
                html: block_html,
                plain_text: format!("{title_text}\n"),
                heading: Some((level, title_text, id, line)),
                footnote_ids: fn_ids,
                bookmark_ids: bm_ids,
                start_line: line,
            });
            return;
        }
    }

    let mut block_html = String::new();
    if !html.trim().is_empty() {
        let _ = writeln!(
            block_html,
            "<p data-sourcepos=\"{line}:1-{line}:1\">{html}</p>"
        );
    }
    if page_break {
        block_html.push_str("<hr class=\"docx-page-break\">\n");
    }
    let flat_plain = flatten_single_line(&plain);
    let plain_text = format!("{}\n", flat_plain.trim());
    ctx.blocks.push(RenderedBlock {
        html: block_html,
        plain_text,
        heading: None,
        footnote_ids: fn_ids,
        bookmark_ids: bm_ids,
        start_line: line,
    });
}

#[allow(clippy::too_many_arguments)]
fn extract_docx_field_hyperlink(instr: &str) -> Option<String> {
    let trimmed =
        instr.trim_matches(|c: char| c.is_whitespace() || c.is_control() || c == '\u{feff}');
    if !trimmed
        .as_bytes()
        .get(..9)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"HYPERLINK"))
    {
        return None;
    }
    let after = trimmed.get(9..)?;
    if !after
        .chars()
        .next()
        .is_some_and(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let mut rest = after.trim_start_matches(|c: char| c.is_whitespace() || c.is_control());
    let is_local_anchor = if rest.starts_with(r"\l") || rest.starts_with(r"\L") {
        let next = rest.get(2..);
        if next
            .and_then(|s| s.chars().next())
            .is_some_and(|c| c.is_whitespace() || c.is_control())
        {
            rest = next
                .unwrap_or("")
                .trim_start_matches(|c: char| c.is_whitespace() || c.is_control());
            true
        } else {
            false
        }
    } else {
        false
    };

    let raw_target = if let Some(inner) = rest.strip_prefix('"') {
        inner
            .split_once('"')
            .map(|(t, _)| t.trim_matches(|c: char| c.is_whitespace() || c.is_control()))?
    } else {
        rest.split_whitespace()
            .next()?
            .trim_matches(|c: char| c.is_whitespace() || c.is_control())
    };
    if raw_target.is_empty() {
        return None;
    }
    if is_local_anchor {
        return make_docx_bookmark_id(raw_target).map(|id| format!("#{id}"));
    }
    is_allowed_external_href(raw_target).then(|| raw_target.to_string())
}

fn inspect_run_fld_char(run: Node<'_, '_>) -> (Vec<&'static str>, Option<String>) {
    let mut fld_types: Vec<&'static str> = Vec::new();
    let mut instr = String::new();
    for ch in run.children().filter(Node::is_element) {
        if tag_is(ch, "fldChar") {
            match attr_local(ch, "fldCharType") {
                Some("begin") => fld_types.push("begin"),
                Some("separate") => fld_types.push("separate"),
                Some("end") => fld_types.push("end"),
                _ => {}
            }
        } else if tag_is(ch, "instrText") {
            if let Some(txt) = ch.text() {
                instr.push_str(txt);
            }
        }
    }
    (fld_types, (!instr.is_empty()).then_some(instr))
}

#[derive(Default)]
struct ComplexFieldFrame {
    phase: u8,
    instr: String,
    disp_html: String,
    disp_plain: String,
}

#[derive(Default)]
struct ComplexFieldState {
    stack: Vec<ComplexFieldFrame>,
}

impl ComplexFieldState {
    fn finish_frame(
        &mut self,
        frame: ComplexFieldFrame,
        in_hyperlink: bool,
        html: &mut String,
        plain: &mut String,
    ) {
        if self.stack.is_empty() {
            flush_complex_field(frame, in_hyperlink, html, plain);
            return;
        }
        if let Some(parent) = self.stack.last_mut() {
            if parent.phase == 2 {
                parent.disp_html.push_str(&frame.disp_html);
                parent.disp_plain.push_str(&frame.disp_plain);
            } else if parent.phase == 1 {
                parent.instr.push_str(&frame.disp_plain);
            }
        }
    }

    fn drain(&mut self, in_hyperlink: bool, html: &mut String, plain: &mut String) {
        while let Some(frame) = self.stack.pop() {
            self.finish_frame(frame, in_hyperlink, html, plain);
        }
    }
}

fn flush_complex_field(
    frame: ComplexFieldFrame,
    in_hyperlink: bool,
    html: &mut String,
    plain: &mut String,
) {
    if !frame.disp_html.is_empty() {
        if !in_hyperlink {
            if let Some(target) = extract_docx_field_hyperlink(&frame.instr) {
                let _ = write!(
                    html,
                    "<a href=\"{}\">{}</a>",
                    escape_html(&target),
                    frame.disp_html
                );
            } else {
                html.push_str(&frame.disp_html);
            }
        } else {
            html.push_str(&frame.disp_html);
        }
        plain.push_str(&frame.disp_plain);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_inline_children(
    parent: Node<'_, '_>,
    ctx: &mut RenderContext,
    html: &mut String,
    plain: &mut String,
    fn_ids: &mut Vec<String>,
    bm_ids: &mut Vec<String>,
    page_break: &mut bool,
    depth: usize,
    in_hyperlink: bool,
) {
    if depth >= MAX_DOCX_NESTING_DEPTH {
        return;
    }
    let mut field = ComplexFieldState::default();
    for child in parent.children().filter(Node::is_element) {
        if tag_is(child, "pPr") || tag_is(child, "del") || tag_is(child, "moveFrom") {
            continue;
        }
        if tag_is(child, "r") {
            let (fld_kinds, instr_chunk) = inspect_run_fld_char(child);
            let mut instr_used = false;
            for kind in fld_kinds {
                match kind {
                    "begin" => {
                        let mut frame = ComplexFieldFrame {
                            phase: 1,
                            ..Default::default()
                        };
                        if let Some(chunk) = instr_chunk.as_deref() {
                            frame.instr.push_str(chunk);
                            instr_used = true;
                        }
                        field.stack.push(frame);
                    }
                    "separate" => {
                        if let Some(top) = field.stack.last_mut() {
                            if top.phase == 1 {
                                if !instr_used {
                                    if let Some(chunk) = instr_chunk.as_deref() {
                                        top.instr.push_str(chunk);
                                        instr_used = true;
                                    }
                                }
                                top.phase = 2;
                            }
                        }
                    }
                    "end" => {
                        if let Some(frame) = field.stack.pop() {
                            field.finish_frame(frame, in_hyperlink, html, plain);
                        }
                    }
                    _ => {}
                }
            }
            if field.stack.is_empty() {
                render_run(child, ctx, html, plain, fn_ids, page_break, depth + 1);
                continue;
            }
            let top = field
                .stack
                .last_mut()
                .expect("field stack checked non-empty");
            if top.phase == 1 {
                if !instr_used {
                    if let Some(chunk) = instr_chunk.as_deref() {
                        top.instr.push_str(chunk);
                    }
                }
                continue;
            }
            render_run(
                child,
                ctx,
                &mut top.disp_html,
                &mut top.disp_plain,
                fn_ids,
                page_break,
                depth + 1,
            );
            continue;
        }

        // Non-run children (hyperlinks, tracked insertions, content controls, ...) belong to the
        // active complex field: during the instruction phase they must not leak into the body, and
        // during the display phase their output is captured so it stays in document order with the
        // surrounding field result.
        let field_instr = field.stack.last().is_some_and(|f| f.phase == 1);
        if field_instr {
            continue;
        }
        let field_display = field.stack.last().is_some_and(|f| f.phase == 2);
        let outer_is_hyperlink = field_display
            && !in_hyperlink
            && field
                .stack
                .first()
                .is_some_and(|f| extract_docx_field_hyperlink(&f.instr).is_some());
        let nested_link_blocked = in_hyperlink || outer_is_hyperlink;
        let mut detour_html = String::new();
        let mut detour_plain = String::new();
        let (html, plain): (&mut String, &mut String) = if field_display {
            (&mut detour_html, &mut detour_plain)
        } else {
            (&mut *html, &mut *plain)
        };

        if tag_is(child, "hyperlink") {
            let mut inner_html = String::new();
            let mut inner_plain = String::new();
            render_inline_children(
                child,
                ctx,
                &mut inner_html,
                &mut inner_plain,
                fn_ids,
                bm_ids,
                page_break,
                depth + 1,
                true,
            );
            if nested_link_blocked {
                html.push_str(&inner_html);
            } else {
                let href = attr_rel_id(child)
                    .and_then(|rid| ctx.rels.links.get(rid))
                    .cloned()
                    .or_else(|| {
                        attr_local(child, "anchor")
                            .and_then(make_docx_bookmark_id)
                            .map(|id| format!("#{id}"))
                    });
                if let Some(target) = href {
                    let _ = write!(
                        html,
                        "<a href=\"{}\">{inner_html}</a>",
                        escape_html(&target)
                    );
                } else {
                    html.push_str(&inner_html);
                }
            }
            plain.push_str(&inner_plain);
        } else if tag_is(child, "fldSimple") {
            let mut inner_html = String::new();
            let mut inner_plain = String::new();
            let simple_href = if !nested_link_blocked {
                attr_local(child, "instr").and_then(extract_docx_field_hyperlink)
            } else {
                None
            };
            render_inline_children(
                child,
                ctx,
                &mut inner_html,
                &mut inner_plain,
                fn_ids,
                bm_ids,
                page_break,
                depth + 1,
                nested_link_blocked || simple_href.is_some(),
            );
            if let Some(target) = simple_href {
                let _ = write!(
                    html,
                    "<a href=\"{}\">{inner_html}</a>",
                    escape_html(&target)
                );
            } else {
                html.push_str(&inner_html);
            }
            plain.push_str(&inner_plain);
        } else if tag_is(child, "ins") || tag_is(child, "smartTag") || tag_is(child, "moveTo") {
            render_inline_children(
                child,
                ctx,
                html,
                plain,
                fn_ids,
                bm_ids,
                page_break,
                depth + 1,
                nested_link_blocked,
            );
        } else if tag_is(child, "sdt") {
            if let Some(content) = child.children().find(|n| tag_is(*n, "sdtContent")) {
                render_inline_children(
                    content,
                    ctx,
                    html,
                    plain,
                    fn_ids,
                    bm_ids,
                    page_break,
                    depth + 1,
                    nested_link_blocked,
                );
            }
        } else if tag_is(child, "AlternateContent") {
            let mut c_html = String::new();
            let mut c_plain = String::new();
            let mut c_fn = Vec::new();
            let mut c_bm = Vec::new();
            let mut c_pb = false;
            if let Some(choice) = child.children().find(|n| tag_is(*n, "Choice")) {
                render_inline_children(
                    choice,
                    ctx,
                    &mut c_html,
                    &mut c_plain,
                    &mut c_fn,
                    &mut c_bm,
                    &mut c_pb,
                    depth + 1,
                    nested_link_blocked,
                );
            }
            if !c_html.is_empty() || c_pb || !c_bm.is_empty() {
                html.push_str(&c_html);
                plain.push_str(&c_plain);
                fn_ids.extend(c_fn);
                bm_ids.extend(c_bm);
                *page_break |= c_pb;
            } else {
                for id in c_bm {
                    ctx.seen_bookmarks.remove(&id);
                }
                if let Some(fallback) = child.children().find(|n| tag_is(*n, "Fallback")) {
                    render_inline_children(
                        fallback,
                        ctx,
                        html,
                        plain,
                        fn_ids,
                        bm_ids,
                        page_break,
                        depth + 1,
                        nested_link_blocked,
                    );
                }
            }
        } else if tag_is(child, "bookmarkStart") {
            if let Some(bm_id) = attr_local(child, "name").and_then(make_docx_bookmark_id) {
                if ctx.seen_bookmarks.insert(bm_id.clone()) {
                    bm_ids.push(bm_id.clone());
                    let _ = write!(html, "<span id=\"{bm_id}\"></span>");
                }
            }
        }
        if field_display {
            if let Some(top) = field.stack.last_mut() {
                top.disp_html.push_str(&detour_html);
                top.disp_plain.push_str(&detour_plain);
            }
        }
    }
    field.drain(in_hyperlink, html, plain);
}

fn render_run(
    run: Node<'_, '_>,
    ctx: &mut RenderContext,
    html: &mut String,
    plain: &mut String,
    fn_ids: &mut Vec<String>,
    page_break: &mut bool,
    depth: usize,
) {
    if depth >= MAX_DOCX_NESTING_DEPTH {
        return;
    }
    let r_pr = run.children().find(|n| tag_is(*n, "rPr"));
    let bold = flag_enabled(r_pr, "b");
    let italic = flag_enabled(r_pr, "i");
    let underline = r_pr
        .and_then(|pr| pr.children().find(|n| tag_is(*n, "u")))
        .is_some_and(|n| !matches!(attr_local(n, "val"), Some("none" | "false" | "0")));
    let strike = flag_enabled(r_pr, "strike") || flag_enabled(r_pr, "dstrike");
    let vert = r_pr
        .and_then(|pr| pr.children().find(|n| tag_is(*n, "vertAlign")))
        .and_then(|n| attr_local(n, "val"));
    let is_mono = r_pr
        .and_then(|pr| pr.children().find(|n| tag_is(*n, "rFonts")))
        .and_then(|n| {
            attr_local(n, "ascii")
                .or_else(|| attr_local(n, "hAnsi"))
                .or_else(|| attr_local(n, "cs"))
        })
        .is_some_and(|font| {
            let lower = font.to_ascii_lowercase();
            lower.contains("consolas")
                || lower.contains("courier")
                || lower.contains("menlo")
                || lower.contains("monaco")
                || lower.contains("jetbrains mono")
                || lower.contains("fira code")
        });

    let mut inner_html = String::new();
    let mut inner_plain = String::new();

    render_run_children(
        run,
        ctx,
        &mut inner_html,
        &mut inner_plain,
        fn_ids,
        page_break,
        depth,
    );

    if inner_html.is_empty() {
        return;
    }

    let mut wrapped = inner_html;
    if is_mono {
        wrapped = format!("<code>{wrapped}</code>");
    }
    if bold {
        wrapped = format!("<strong>{wrapped}</strong>");
    }
    if italic {
        wrapped = format!("<em>{wrapped}</em>");
    }
    if underline {
        wrapped = format!("<u>{wrapped}</u>");
    }
    if strike {
        wrapped = format!("<s>{wrapped}</s>");
    }
    if vert == Some("superscript") {
        wrapped = format!("<sup>{wrapped}</sup>");
    } else if vert == Some("subscript") {
        wrapped = format!("<sub>{wrapped}</sub>");
    }

    html.push_str(&wrapped);
    plain.push_str(&inner_plain);
}

fn render_run_children(
    parent: Node<'_, '_>,
    ctx: &mut RenderContext,
    inner_html: &mut String,
    inner_plain: &mut String,
    fn_ids: &mut Vec<String>,
    page_break: &mut bool,
    depth: usize,
) {
    if depth >= MAX_DOCX_NESTING_DEPTH {
        return;
    }
    for child in parent.children().filter(Node::is_element) {
        if tag_is(child, "t") {
            if let Some(txt) = child.text() {
                inner_html.push_str(&escape_html(txt));
                inner_plain.push_str(txt);
            }
        } else if tag_is(child, "tab") {
            inner_html.push('\t');
            inner_plain.push('\t');
        } else if tag_is(child, "br") || tag_is(child, "cr") {
            if attr_local(child, "type") == Some("page") {
                *page_break = true;
            } else {
                inner_html.push_str("<br>");
                inner_plain.push(' ');
            }
        } else if tag_is(child, "drawing") || tag_is(child, "pict") {
            if let Some((img_html, alt)) = render_embedded_image(child, ctx) {
                inner_html.push_str(&img_html);
                if !alt.is_empty() {
                    inner_plain.push_str(&alt);
                }
            }
        } else if tag_is(child, "AlternateContent") {
            let mut c_html = String::new();
            let mut c_plain = String::new();
            let mut c_fn = Vec::new();
            let mut c_pb = false;
            if let Some(choice) = child.children().find(|n| tag_is(*n, "Choice")) {
                render_run_children(
                    choice,
                    ctx,
                    &mut c_html,
                    &mut c_plain,
                    &mut c_fn,
                    &mut c_pb,
                    depth + 1,
                );
            }
            if !c_html.is_empty() || c_pb {
                inner_html.push_str(&c_html);
                inner_plain.push_str(&c_plain);
                fn_ids.extend(c_fn);
                *page_break |= c_pb;
            } else if let Some(fallback) = child.children().find(|n| tag_is(*n, "Fallback")) {
                render_run_children(
                    fallback,
                    ctx,
                    inner_html,
                    inner_plain,
                    fn_ids,
                    page_break,
                    depth + 1,
                );
            }
        } else if tag_is(child, "footnoteReference") {
            if let Some(fid) = attr_local(child, "id").filter(|s| !s.is_empty()) {
                let num = ctx.register_footnote(fid);
                fn_ids.push(fid.to_string());
                let fn_key = make_docx_safe_id("", fid).unwrap_or_else(|| num.to_string());
                let _ = write!(
                    inner_html,
                    "<sup class=\"footnote-ref\"><a id=\"docx-fnref-{fn_key}\" href=\"#docx-fn-{fn_key}\">[{num}]</a></sup>"
                );
            }
        }
    }
}

fn render_embedded_image(node: Node<'_, '_>, ctx: &mut RenderContext) -> Option<(String, String)> {
    let rel_id = node.descendants().find_map(|d| {
        if tag_is(d, "blip") {
            attr_local(d, "embed")
        } else if tag_is(d, "imagedata") {
            attr_rel_id(d)
        } else {
            None
        }
    })?;
    let media_path = ctx.rels.images.get(rel_id)?;
    let alt = node
        .descendants()
        .find(|d| tag_is(*d, "docPr"))
        .and_then(|d| attr_local(d, "descr").or_else(|| attr_local(d, "name")))
        .unwrap_or("")
        .to_string();

    if ctx.search_mode {
        return Some((String::from("<img>"), alt));
    }

    let book_hex = ctx.book_hex.as_deref()?;
    let url = book_asset_url(book_hex, media_path);
    ctx.allowed_asset_urls.insert(url.clone());

    let html = format!(
        "<img src=\"{}\" alt=\"{}\">",
        escape_html(&url),
        escape_html(&alt)
    );
    Some((html, alt))
}

struct TableCellData {
    html: String,
    plain: String,
    colspan: usize,
    rowspan: usize,
    skip: bool,
    vmerge: Option<String>,
    col_start: usize,
}

fn resolve_table_section_vmerge(section_rows: &mut [Vec<TableCellData>]) {
    let mut active_vmerge: HashMap<usize, (usize, usize, usize)> = HashMap::new();
    for row_idx in 0..section_rows.len() {
        let mut next_seen_cols = HashSet::new();
        for cell_idx in 0..section_rows[row_idx].len() {
            let col = section_rows[row_idx][cell_idx].col_start;
            let colspan = section_rows[row_idx][cell_idx].colspan;
            next_seen_cols.insert(col);
            match section_rows[row_idx][cell_idx].vmerge.as_deref() {
                Some("restart") => {
                    active_vmerge.insert(col, (row_idx, cell_idx, colspan));
                }
                Some(_) => {
                    if let Some(&(origin_r, origin_c, origin_colspan)) = active_vmerge.get(&col) {
                        if origin_colspan == colspan {
                            section_rows[origin_r][origin_c].rowspan += 1;
                            section_rows[row_idx][cell_idx].skip = true;
                        } else {
                            active_vmerge.remove(&col);
                        }
                    }
                }
                None => {
                    active_vmerge.remove(&col);
                }
            }
        }
        active_vmerge.retain(|col, _| next_seen_cols.contains(col));
    }
}

fn render_table(tbl: Node<'_, '_>, ctx: &mut RenderContext, depth: usize) {
    let mut rows: Vec<(bool, Vec<TableCellData>)> = Vec::new();
    let mut fn_ids = Vec::new();
    let mut bm_ids = Vec::new();

    for tr in tbl.children().filter(|n| tag_is(*n, "tr")) {
        let is_header = tr
            .children()
            .find(|n| tag_is(*n, "trPr"))
            .is_some_and(|pr| pr.children().any(|n| tag_is(n, "tblHeader")));
        let mut cells = Vec::new();
        let mut col_cursor = 0usize;

        for tc in tr.children().filter(|n| tag_is(*n, "tc")) {
            let tc_pr = tc.children().find(|n| tag_is(*n, "tcPr"));
            let colspan = tc_pr
                .and_then(|pr| pr.children().find(|n| tag_is(*n, "gridSpan")))
                .and_then(|n| attr_local(n, "val"))
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, MAX_TABLE_SPAN);
            let vmerge = tc_pr
                .and_then(|pr| pr.children().find(|n| tag_is(*n, "vMerge")))
                .map(|n| attr_local(n, "val").unwrap_or("continue").to_string());

            let mut cell_html = String::new();
            let mut cell_plain = String::new();
            let mut dummy_pb = false;
            let mut p_count = 0usize;
            for p in tc.children().filter(|n| tag_is(*n, "p")) {
                let mut p_html = String::new();
                let mut p_plain = String::new();
                render_inline_children(
                    p,
                    ctx,
                    &mut p_html,
                    &mut p_plain,
                    &mut fn_ids,
                    &mut bm_ids,
                    &mut dummy_pb,
                    depth + 1,
                    false,
                );
                if p_count > 0 && !p_html.is_empty() {
                    cell_html.push_str("<br>");
                    cell_plain.push(' ');
                }
                if !p_html.is_empty() {
                    cell_html.push_str(&p_html);
                    let flat_p = flatten_single_line(&p_plain);
                    cell_plain.push_str(flat_p.trim());
                    p_count += 1;
                }
            }
            cells.push(TableCellData {
                html: cell_html,
                plain: cell_plain,
                colspan,
                rowspan: 1,
                skip: false,
                vmerge,
                col_start: col_cursor,
            });
            col_cursor += colspan;
        }
        if !cells.is_empty() {
            rows.push((is_header, cells));
        }
    }

    if rows.is_empty() {
        return;
    }

    let leading_header_count = rows.iter().take_while(|(is_header, _)| *is_header).count();
    let split_at = if leading_header_count > 0 && leading_header_count < rows.len() {
        leading_header_count
    } else {
        0
    };

    let mut header_rows = Vec::new();
    let mut body_rows = Vec::new();
    for (idx, (_, cells)) in rows.into_iter().enumerate() {
        if idx < split_at {
            header_rows.push(cells);
        } else {
            body_rows.push(cells);
        }
    }

    resolve_table_section_vmerge(&mut header_rows);
    resolve_table_section_vmerge(&mut body_rows);

    let mut html = String::from("<div class=\"reed-docx-table-wrap\"><table>\n");
    let mut plain_text = String::new();
    let mut start_line: Option<usize> = None;

    if !header_rows.is_empty() {
        html.push_str("<thead>\n");
        for cells in &header_rows {
            let row_line = ctx.alloc_line();
            if start_line.is_none() {
                start_line = Some(row_line);
            }
            write_table_row(&mut html, "th", row_line, cells);
            append_table_row_plain(&mut plain_text, cells);
        }
        html.push_str("</thead>\n");
    }
    if !body_rows.is_empty() {
        html.push_str("<tbody>\n");
        for cells in &body_rows {
            let row_line = ctx.alloc_line();
            if start_line.is_none() {
                start_line = Some(row_line);
            }
            write_table_row(&mut html, "td", row_line, cells);
            append_table_row_plain(&mut plain_text, cells);
        }
        html.push_str("</tbody>\n");
    }
    html.push_str("</table></div>\n");

    ctx.blocks.push(RenderedBlock {
        html,
        plain_text,
        heading: None,
        footnote_ids: fn_ids,
        bookmark_ids: bm_ids,
        start_line: start_line.unwrap_or(1),
    });
}

fn append_table_row_plain(plain_text: &mut String, cells: &[TableCellData]) {
    let mut first = true;
    for cell in cells {
        if cell.skip {
            continue;
        }
        let flat = flatten_single_line(&cell.plain);
        let trimmed = flat.trim();
        if !trimmed.is_empty() {
            if !first {
                plain_text.push('\t');
            }
            plain_text.push_str(trimmed);
            first = false;
        }
    }
    plain_text.push('\n');
}

fn write_table_row(html: &mut String, tag: &str, row_line: usize, cells: &[TableCellData]) {
    let _ = write!(html, "<tr data-sourcepos=\"{row_line}:1-{row_line}:1\">");
    for cell in cells {
        if cell.skip {
            continue;
        }
        let _ = write!(html, "<{tag}");
        if cell.colspan > 1 {
            let _ = write!(html, " colspan=\"{}\"", cell.colspan);
        }
        if cell.rowspan > 1 {
            let _ = write!(html, " rowspan=\"{}\"", cell.rowspan);
        }
        let _ = write!(html, ">{}</{tag}>", cell.html);
    }
    html.push_str("</tr>\n");
}

fn read_core_metadata<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &DocxArchiveIndex,
) -> (Option<String>, Option<String>) {
    let Ok(bytes) = read_zip_entry_bounded(archive, index, "docProps/core.xml", 512 * 1024) else {
        return (None, None);
    };
    let (xml, _) = decode_text_bytes(&bytes);
    let Ok(doc) = parse_xml_strict(&xml, "docProps/core.xml") else {
        return (None, None);
    };
    let title = doc
        .descendants()
        .find(|n| tag_is(*n, "title"))
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let author = doc
        .descendants()
        .find(|n| tag_is(*n, "creator"))
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    (title, author)
}

fn read_relationships<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &DocxArchiveIndex,
    rels_path: &str,
) -> DocxRelationships {
    let mut out = DocxRelationships::default();
    let Ok(bytes) = read_zip_entry_bounded(archive, index, rels_path, 2 * 1024 * 1024) else {
        return out;
    };
    let (xml, _) = decode_text_bytes(&bytes);
    let Ok(doc) = parse_xml_strict(&xml, rels_path) else {
        return out;
    };

    for rel in doc.descendants().filter(|n| tag_is(*n, "Relationship")) {
        let Some(id) = attr_local(rel, "Id").filter(|s| !s.is_empty()) else {
            continue;
        };
        let rel_type = attr_local(rel, "Type").unwrap_or("");
        let target = attr_local(rel, "Target").unwrap_or("").trim();
        let target_mode = attr_local(rel, "TargetMode").unwrap_or("");
        if target.is_empty() {
            continue;
        }
        if rel_type.ends_with("/hyperlink") {
            if is_allowed_external_href(target) {
                out.links.insert(id.to_string(), target.to_string());
            }
        } else if rel_type.ends_with("/image") && !target_mode.eq_ignore_ascii_case("External") {
            let decoded = percent_decode_str(target).unwrap_or_else(|_| target.to_string());
            let resolved = resolve_docx_word_path(&decoded);
            if is_safe_docx_media_path(&resolved)
                && image_mime_for_path(Path::new(&resolved)).is_some()
            {
                out.images.insert(id.to_string(), resolved);
            }
        }
    }
    out
}

fn read_styles<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &DocxArchiveIndex,
) -> DocxStyles {
    let mut styles = DocxStyles::default();
    let Ok(bytes) = read_zip_entry_bounded(archive, index, "word/styles.xml", 4 * 1024 * 1024)
    else {
        return styles;
    };
    let (xml, _) = decode_text_bytes(&bytes);
    let Ok(doc) = parse_xml_strict(&xml, "word/styles.xml") else {
        return styles;
    };

    for st in doc.descendants().filter(|n| tag_is(*n, "style")) {
        if attr_local(st, "type") != Some("paragraph") {
            continue;
        }
        let Some(style_id) = attr_local(st, "styleId").filter(|s| !s.is_empty()) else {
            continue;
        };
        let name = st
            .children()
            .find(|n| tag_is(*n, "name"))
            .and_then(|n| attr_local(n, "val"))
            .map(str::to_string);
        let based_on = st
            .children()
            .find(|n| tag_is(*n, "basedOn"))
            .and_then(|n| attr_local(n, "val"))
            .map(str::to_string);
        let p_pr = st.children().find(|n| tag_is(*n, "pPr"));
        let outline_level = p_pr
            .and_then(|pr| pr.children().find(|n| tag_is(*n, "outlineLvl")))
            .and_then(|n| attr_local(n, "val"))
            .and_then(|v| v.parse::<u8>().ok());
        let num_pr = p_pr.and_then(|pr| pr.children().find(|n| tag_is(*n, "numPr")));
        let num_id = num_pr
            .and_then(|np| np.children().find(|n| tag_is(*n, "numId")))
            .and_then(|n| attr_local(n, "val"))
            .filter(|v| *v != "0")
            .map(str::to_string);
        let ilvl = num_pr
            .and_then(|np| np.children().find(|n| tag_is(*n, "ilvl")))
            .and_then(|n| attr_local(n, "val"))
            .and_then(|v| v.parse::<usize>().ok());

        styles.paragraphs.insert(
            style_id.to_string(),
            DocxParagraphStyle {
                name,
                based_on,
                outline_level,
                num_id,
                ilvl,
            },
        );
    }
    styles
}

fn read_numbering<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &DocxArchiveIndex,
) -> DocxNumbering {
    let mut out = DocxNumbering::default();
    let Ok(bytes) = read_zip_entry_bounded(archive, index, "word/numbering.xml", 4 * 1024 * 1024)
    else {
        return out;
    };
    let (xml, _) = decode_text_bytes(&bytes);
    let Ok(doc) = parse_xml_strict(&xml, "word/numbering.xml") else {
        return out;
    };

    for abs in doc.descendants().filter(|n| tag_is(*n, "abstractNum")) {
        let Some(abs_id) = attr_local(abs, "abstractNumId") else {
            continue;
        };
        for lvl in abs.children().filter(|n| tag_is(*n, "lvl")) {
            let ilvl = attr_local(lvl, "ilvl")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0);
            let num_fmt = lvl
                .children()
                .find(|n| tag_is(*n, "numFmt"))
                .and_then(|n| attr_local(n, "val"))
                .unwrap_or("bullet");
            let ordered = !matches!(num_fmt.to_ascii_lowercase().as_str(), "bullet" | "none");
            out.level_ordered
                .insert((abs_id.to_string(), ilvl), ordered);
        }
    }

    for num in doc.descendants().filter(|n| tag_is(*n, "num")) {
        let Some(num_id) = attr_local(num, "numId") else {
            continue;
        };
        if let Some(abs_id) = num
            .children()
            .find(|n| tag_is(*n, "abstractNumId"))
            .and_then(|n| attr_local(n, "val"))
        {
            out.num_to_abstract
                .insert(num_id.to_string(), abs_id.to_string());
        }
    }
    out
}

fn read_footnotes<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &DocxArchiveIndex,
    fn_rels: &Arc<DocxRelationships>,
    styles: &Arc<DocxStyles>,
    book_hex: Option<&str>,
    allowed_asset_urls: &mut HashSet<String>,
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(bytes) = read_zip_entry_bounded(archive, index, "word/footnotes.xml", 4 * 1024 * 1024)
    else {
        return map;
    };
    let (xml, _) = decode_text_bytes(&bytes);
    let Ok(doc) = parse_xml_strict(&xml, "word/footnotes.xml") else {
        return map;
    };

    const MAX_DOCX_FOOTNOTES_BYTES: usize = 2 * 1024 * 1024;
    let mut total_footnote_bytes: usize = 0;

    for fn_node in doc.descendants().filter(|n| tag_is(*n, "footnote")) {
        if total_footnote_bytes >= MAX_DOCX_FOOTNOTES_BYTES {
            break;
        }
        let fn_type = attr_local(fn_node, "type").unwrap_or("");
        if matches!(fn_type, "separator" | "continuationSeparator") {
            continue;
        }
        let Some(id) = attr_local(fn_node, "id").filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut fn_ctx = RenderContext::new(
            book_hex.map(str::to_string),
            false,
            Arc::clone(fn_rels),
            Arc::clone(styles),
            DocxNumbering::default(),
        );
        let mut parts = Vec::new();
        for p in fn_node.children().filter(|n| tag_is(*n, "p")) {
            let mut h = String::new();
            let mut pl = String::new();
            let mut dummy_fn = Vec::new();
            let mut dummy_bm = Vec::new();
            let mut dummy_pb = false;
            render_inline_children(
                p,
                &mut fn_ctx,
                &mut h,
                &mut pl,
                &mut dummy_fn,
                &mut dummy_bm,
                &mut dummy_pb,
                0,
                false,
            );
            let t = h.trim();
            if !t.is_empty() {
                parts.push(t.to_string());
            }
        }
        if !parts.is_empty() {
            let joined = parts.join("<br>");
            let next_total = total_footnote_bytes.saturating_add(joined.len());
            if next_total > MAX_DOCX_FOOTNOTES_BYTES {
                break;
            }
            total_footnote_bytes = next_total;
            allowed_asset_urls.extend(fn_ctx.allowed_asset_urls);
            map.insert(id.to_string(), joined);
        }
    }
    map
}

fn flatten_single_line(input: &str) -> Cow<'_, str> {
    if !input.contains(['\n', '\r']) {
        return Cow::Borrowed(input);
    }
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    for ch in input.chars() {
        if ch == '\n' || ch == '\r' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = ch == ' ';
        }
    }
    Cow::Owned(out)
}

fn make_docx_safe_id(prefix: &str, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(prefix.len() + trimmed.len());
    out.push_str(prefix);
    for &b in trimmed.as_bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
            out.push(b as char);
        } else {
            let _ = write!(out, "_x{b:02x}_");
        }
    }
    Some(out)
}

fn make_docx_bookmark_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("_GoBack") {
        return None;
    }
    make_docx_safe_id("docx-bm-", trimmed)
}

fn rewrite_cross_section_bookmark_hrefs(
    raw_html: &str,
    active_idx: usize,
    bookmark_to_section: &HashMap<&str, usize>,
) -> String {
    let needle = "href=\"#docx-bm-";
    if !raw_html.contains(needle) {
        return raw_html.to_string();
    }
    let mut out = String::with_capacity(raw_html.len() + 32);
    let mut rest = raw_html;
    while let Some(pos) = rest.find(needle) {
        out.push_str(&rest[..pos]);
        let frag_start = pos + "href=\"#".len();
        let after_hash = &rest[frag_start..];
        let Some(end_quote) = after_hash.find('"') else {
            out.push_str(&rest[pos..]);
            return out;
        };
        let bm_id = &after_hash[..end_quote];
        if let Some(&target_sec) = bookmark_to_section.get(bm_id) {
            if target_sec != active_idx {
                let _ = write!(out, "href=\"#reed-epub-sec:{target_sec}:{bm_id}\"");
            } else {
                let _ = write!(out, "href=\"#{bm_id}\"");
            }
        } else {
            let _ = write!(out, "href=\"#{bm_id}\"");
        }
        rest = &after_hash[end_quote + 1..];
    }
    out.push_str(rest);
    out
}

fn sanitize_docx_html(raw_html: &str, allowed_asset_urls: &HashSet<String>) -> String {
    let allowed_imgs = allowed_asset_urls.clone();
    let mut builder = Builder::default();
    builder
        .add_tags([
            "section",
            "div",
            "span",
            "u",
            "s",
            "sub",
            "sup",
            "figure",
            "figcaption",
            "hr",
            "br",
        ])
        .add_generic_attributes(["id", "data-sourcepos"])
        .add_tag_attributes("a", ["href", "aria-label"])
        .add_tag_attributes("img", ["src", "alt", "width", "height"])
        .add_tag_attributes("ol", ["start"])
        .add_tag_attributes("li", ["value"])
        .add_tag_attributes("td", ["colspan", "rowspan"])
        .add_tag_attributes("th", ["colspan", "rowspan"])
        .add_allowed_classes("div", ["docx-section-anchor", "reed-docx-table-wrap"])
        .add_allowed_classes("p", ["docx-book-meta"])
        .add_allowed_classes("section", ["docx-footnotes"])
        .add_allowed_classes("hr", ["docx-page-break"])
        .add_allowed_classes("sup", ["footnote-ref"])
        .add_allowed_classes("a", ["footnote-backref"])
        .url_schemes(HashSet::from(["http", "https", "mailto", "bookasset"]))
        .url_relative(UrlRelative::PassThrough)
        .link_rel(None)
        .attribute_filter(move |element, attribute, value| -> Option<Cow<'_, str>> {
            if attribute == "id" {
                let trimmed = value.trim();
                if trimmed.is_empty()
                    || matches!(trimmed, "app" | "close-dialog-title" | "close-dialog-desc")
                    || trimmed.starts_with("reed-mmd-")
                    || trimmed.starts_with("dreed-mmd-")
                {
                    return None;
                }
                return Some(Cow::Borrowed(trimmed));
            }
            if element == "a" && attribute == "href" {
                if contains_control_or_url_ws(value) {
                    return None;
                }
                let trimmed = value.trim();
                if trimmed.is_empty()
                    || is_protocol_relative_or_backslash_url(trimmed)
                    || is_internal_protocol_url(trimmed)
                {
                    return None;
                }
                if trimmed.starts_with('#') {
                    return Some(Cow::Borrowed(trimmed));
                }
                return is_allowed_external_href(trimmed).then_some(Cow::Borrowed(trimmed));
            }
            if element == "img" && attribute == "src" {
                return allowed_imgs
                    .contains(value.trim())
                    .then_some(Cow::Borrowed(value.trim()));
            }
            Some(Cow::Borrowed(value))
        });

    builder.clean(raw_html).to_string()
}

fn is_allowed_external_href(raw: &str) -> bool {
    if contains_control_or_url_ws(raw)
        || is_protocol_relative_or_backslash_url(raw)
        || is_internal_protocol_url(raw)
        || !has_url_scheme(raw)
    {
        return false;
    }
    ammonia::Url::parse(raw).is_ok_and(|u| matches!(u.scheme(), "http" | "https" | "mailto"))
}

fn flag_enabled(r_pr: Option<Node<'_, '_>>, name: &str) -> bool {
    r_pr.and_then(|pr| pr.children().find(|n| tag_is(*n, name)))
        .is_some_and(|n| !matches!(attr_local(n, "val"), Some("0" | "false" | "off" | "none")))
}

fn match_heading_name(raw: &str) -> Option<u8> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower == "title" {
        return Some(1);
    }
    if lower == "subtitle" {
        return Some(2);
    }
    for lvl in 1u8..=6 {
        if lower == format!("heading {lvl}")
            || lower == format!("heading{lvl}")
            || lower == format!("标题 {lvl}")
            || lower == format!("标题{lvl}")
        {
            return Some(lvl);
        }
    }
    None
}

fn tag_is(node: Node<'_, '_>, local_name: &str) -> bool {
    node.is_element() && node.tag_name().name().eq_ignore_ascii_case(local_name)
}

fn attr_local<'a>(node: Node<'a, '_>, local_name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attr| attr.name().eq_ignore_ascii_case(local_name))
        .map(|attr| attr.value())
}

/// Read an OOXML relationship id (`r:id`), preferring attributes in a relationships namespace
/// (transitional or strict) over any unqualified attribute with the same local name.
fn attr_rel_id<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let mut fallback = None;
    for attr in node.attributes() {
        if !attr.name().eq_ignore_ascii_case("id") {
            continue;
        }
        if let Some(ns) = attr.namespace() {
            if ns.to_ascii_lowercase().ends_with("/relationships") {
                return Some(attr.value());
            }
        }
        if fallback.is_none() {
            fallback = Some(attr.value());
        }
    }
    fallback
}

fn parse_xml_strict<'a>(xml: &'a str, label: &str) -> Result<Document<'a>, CoreError> {
    let clean = xml.strip_prefix('\u{feff}').unwrap_or(xml).trim_start();
    crate::epub::check_xml_nesting_depth(clean, MAX_DOCX_XML_DEPTH, MAX_DOCX_XML_NODES, label)?;
    Document::parse_with_options(
        clean,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_DOCX_XML_NODES,
        },
    )
    .map_err(|err| CoreError::Render(format!("解析 DOCX XML（{label}）失败：{err}")))
}

fn normalize_docx_zip_path(raw: &str) -> String {
    let replaced = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            parts.pop();
        } else {
            parts.push(seg);
        }
    }
    parts.join("/")
}

fn resolve_docx_word_path(raw_target: &str) -> String {
    let replaced = raw_target.replace('\\', "/");
    if replaced.starts_with('/') {
        return normalize_docx_zip_path(replaced.trim_start_matches('/'));
    }
    let combined = format!("word/{replaced}");
    normalize_docx_zip_path(&combined)
}

fn is_safe_docx_media_path(normalized: &str) -> bool {
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.starts_with('\\')
        || normalized.split('/').any(|s| s == ".." || s.is_empty())
    {
        return false;
    }
    normalized
        .as_bytes()
        .get(..11)
        .is_some_and(|head| head.eq_ignore_ascii_case(b"word/media/"))
}

fn read_zip_entry_bounded<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &DocxArchiveIndex,
    entry_path: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, CoreError> {
    read_zip_entry_counted(archive, index, entry_path, max_bytes).map(|(b, _)| b)
}

fn read_zip_entry_counted<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &DocxArchiveIndex,
    entry_path: &str,
    max_bytes: u64,
) -> Result<(Vec<u8>, u64), CoreError> {
    let Some((norm, actual)) = index.resolve_actual(entry_path) else {
        return Err(CoreError::NotFound(entry_path.to_string()));
    };
    let entry = archive
        .by_name(&actual)
        .map_err(|err| CoreError::Render(format!("Failed to open DOCX entry `{norm}`: {err}")))?;
    read_zip_file_counted(entry, &norm, max_bytes)
}

fn read_zip_file_counted<R: Read>(
    entry: zip::read::ZipFile<'_, R>,
    display_path: &str,
    max_bytes: u64,
) -> Result<(Vec<u8>, u64), CoreError> {
    let declared_size = entry.size();
    if declared_size > max_bytes {
        return Err(CoreError::FileTooLarge {
            path: display_path.to_string(),
            size_bytes: declared_size,
            limit_bytes: max_bytes,
        });
    }
    let prealloc = usize::try_from(declared_size.min(1024 * 1024)).unwrap_or(4096);
    let mut buf = Vec::with_capacity(prealloc);
    entry
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)?;
    let read_bytes = buf.len() as u64;
    if read_bytes > max_bytes {
        return Err(CoreError::FileTooLarge {
            path: display_path.to_string(),
            size_bytes: read_bytes,
            limit_bytes: max_bytes,
        });
    }
    Ok((buf, read_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn write_zip_entries(path: &Path, entries: &[(&str, &[u8])]) {
        let file = fs::File::create(path).unwrap();
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in entries {
            writer.start_file(*name, opts).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    fn sample_docx_entries() -> Vec<(&'static str, Vec<u8>)> {
        let core = br#"<?xml version="1.0" encoding="UTF-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:title>Reed DOCX Demo</dc:title>
  <dc:creator>Alice</dc:creator>
</cp:coreProperties>"#;
        let styles = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>
  <w:style w:type="paragraph" w:styleId="H2CN"><w:name w:val="标题 2"/></w:style>
</w:styles>"#;
        let numbering = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum>
  <w:abstractNum w:abstractNumId="2"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum>
  <w:num w:numId="10"><w:abstractNumId w:val="1"/></w:num>
  <w:num w:numId="20"><w:abstractNumId w:val="2"/></w:num>
</w:numbering>"#;
        let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rLinkOk" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com" TargetMode="External"/>
  <Relationship Id="rLinkBad" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="javascript:alert(1)" TargetMode="External"/>
  <Relationship Id="rImg1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/chart.png"/>
</Relationships>"#;
        let footnotes = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:t>---</w:t></w:r></w:p></w:footnote>
  <w:footnote w:id="1"><w:p><w:r><w:t>This is a footnote detail.</w:t></w:r></w:p></w:footnote>
</w:footnotes>"#;
        let document = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>第一章 概览</w:t></w:r></w:p>
    <w:p>
      <w:r><w:rPr><w:b/><w:u w:val="single"/></w:rPr><w:t>BoldText</w:t></w:r>
      <w:r><w:t> </w:t></w:r>
      <w:hyperlink r:id="rLinkOk"><w:r><w:t>GoodLink</w:t></w:r></w:hyperlink>
      <w:hyperlink r:id="rLinkBad"><w:r><w:t>BadLink</w:t></w:r></w:hyperlink>
      <w:r><w:footnoteReference w:id="1"/></w:r>
    </w:p>
    <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="10"/></w:numPr></w:pPr><w:r><w:t>Bullet item</w:t></w:r></w:p>
    <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="20"/></w:numPr></w:pPr><w:r><w:t>Ordered item</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="H2CN"/></w:pPr><w:r><w:t>表格与插图</w:t></w:r></w:p>
    <w:tbl>
      <w:tr>
        <w:trPr><w:tblHeader/></w:trPr>
        <w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>HeaderSpan</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>MergedCell</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>R1C2</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
        <w:tc><w:p><w:r><w:t>R2C2</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
    <w:p><w:r><w:drawing><wp:docPr name="Chart" descr="Sales Chart"/><a:blip r:embed="rImg1"/></w:drawing></w:r></w:p>
  </w:body>
</w:document>"#;

        vec![
            ("docProps/core.xml", core.to_vec()),
            ("word/styles.xml", styles.as_bytes().to_vec()),
            ("word/numbering.xml", numbering.to_vec()),
            ("word/_rels/document.xml.rels", rels.to_vec()),
            ("word/footnotes.xml", footnotes.to_vec()),
            ("word/document.xml", document.as_bytes().to_vec()),
            ("word/media/chart.png", b"\x89PNG\r\n\x1a\nTEST".to_vec()),
        ]
    }

    #[test]
    fn parses_docx_structure_styles_lists_tables_footnotes_and_images() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("demo.docx");
        let entries = sample_docx_entries();
        let refs: Vec<(&str, &[u8])> = entries.iter().map(|(k, v)| (*k, v.as_slice())).collect();
        write_zip_entries(&path, &refs);

        let doc = parse_docx_file(&path, None, Some(temp.path())).expect("parse docx");
        assert_eq!(doc.format, DocumentFormat::Docx);
        assert_eq!(doc.title, "Reed DOCX Demo");
        assert!(doc.html.contains("作者：Alice"));
        assert_eq!(doc.toc.len(), 2);
        assert_eq!(doc.toc[0].title, "第一章 概览");
        assert_eq!(doc.toc[1].title, "表格与插图");
        assert!(doc.html.contains("<u><strong>BoldText</strong></u>"));
        assert!(doc.html.contains("href=\"https://example.com\""));
        assert!(!doc.html.contains("javascript:"));
        assert!(doc.html.contains("<ul><li"));
        assert!(doc.html.contains("<ol><li"));
        assert!(doc.html.contains("colspan=\"2\""));
        assert!(doc.html.contains("rowspan=\"2\""));
        assert!(doc.html.contains("docx-footnotes"));
        assert!(doc.html.contains("This is a footnote detail."));
        assert!(
            doc.html.contains("bookasset.localhost/")
                || doc.html.contains("bookasset://localhost/")
        );
        assert!(doc.html.contains("word/media/chart.png"));
        assert!(doc.html.contains("alt=\"Sales Chart\""));
    }

    #[test]
    fn docx_parser_uses_the_verified_handle_after_path_replacement() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("verified.docx");
        let entries = sample_docx_entries();
        let refs: Vec<(&str, &[u8])> = entries.iter().map(|(k, v)| (*k, v.as_slice())).collect();
        write_zip_entries(&path, &refs);
        let path = crate::workspace::canonical_display_path(&path);
        let asset_root = crate::workspace::canonical_display_path(temp.path());

        let file = crate::workspace::open_verified_canonical_file(&path)
            .expect("open verified DOCX file handle");
        fs::remove_file(&path).expect("remove original DOCX pathname");
        fs::write(&path, b"not a DOCX archive").expect("replace DOCX pathname");

        let doc = parse_docx_from_file(file, &path, None, Some(&asset_root))
            .expect("parse the verified archive handle");
        assert_eq!(doc.title, "Reed DOCX Demo");
    }

    #[test]
    fn docx_media_reader_allows_only_word_media_images() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("demo.docx");
        let entries = sample_docx_entries();
        let refs: Vec<(&str, &[u8])> = entries.iter().map(|(k, v)| (*k, v.as_slice())).collect();
        write_zip_entries(&path, &refs);
        let path = crate::workspace::canonical_display_path(&path);

        let ok = read_docx_archive_asset_with_limit(&path, "word/media/chart.png", 1024 * 1024)
            .expect("media allowed");
        assert_eq!(ok.mime_type, "image/png");
        assert!(ok.bytes.starts_with(b"\x89PNG"));

        assert!(
            read_docx_archive_asset_with_limit(&path, "word/document.xml", 1024 * 1024).is_err()
        );
        assert!(read_docx_archive_asset_with_limit(
            &path,
            "word/media/../document.xml",
            1024 * 1024
        )
        .is_err());
    }

    #[test]
    fn paginates_large_docx_by_h1_and_extracts_matching_search_sections() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("long.docx");
        let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Sec One</w:t></w:r></w:p>
    <w:p><w:r><w:t>Alpha section body text content.</w:t></w:r></w:p>
    <w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Sec Two</w:t></w:r></w:p>
    <w:p><w:r><w:t>Beta needle_docx_token text content.</w:t></w:r></w:p>
  </w:body>
</w:document>"#;
        write_zip_entries(&path, &[("word/document.xml", body.as_bytes())]);

        let doc = parse_docx_file_with_threshold(&path, Some(1), Some(temp.path()), 20, 20)
            .expect("parse paginated docx");
        let sec = doc.section.expect("should paginate");
        assert_eq!(sec.total, 2);
        assert_eq!(sec.index, 1);
        assert_eq!(sec.title, "Sec Two");
        assert!(doc.html.contains("docx-sec-1"));
        assert!(doc.html.contains("needle_docx_token"));

        let (_, search_secs, _) = extract_docx_searchable_sections(&path, &|| false).unwrap();
        assert_eq!(search_secs.len(), 1);
        assert!(search_secs[0].text.contains("needle_docx_token"));
    }

    #[test]
    fn empty_docx_parses_and_searches_without_panicking() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("empty.docx");
        let body = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>   </w:t></w:r></w:p></w:body>
</w:document>"#;
        write_zip_entries(&path, &[("word/document.xml", body)]);

        let doc = parse_docx_file(&path, None, Some(temp.path())).expect("empty docx parse");
        assert_eq!(doc.stats.lines, 0);
        let (_, search_secs, _) = extract_docx_searchable_sections(&path, &|| false).unwrap();
        assert!(search_secs.is_empty());
    }

    #[test]
    fn deeply_nested_xml_does_not_stack_overflow() {
        let temp = TempDir::new().unwrap();

        // 1) Beyond MAX_DOCX_XML_DEPTH (128): rejected before roxmltree recursion.
        let sdt_path = temp.path().join("deep_sdt.docx");
        let mut sdt_xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
        );
        for _ in 0..200 {
            sdt_xml.push_str("<w:sdt><w:sdtContent>");
        }
        sdt_xml.push_str("<w:p><w:r><w:t>DeepSdt</w:t></w:r></w:p>");
        for _ in 0..200 {
            sdt_xml.push_str("</w:sdtContent></w:sdt>");
        }
        sdt_xml.push_str("</w:body></w:document>");
        write_zip_entries(&sdt_path, &[("word/document.xml", sdt_xml.as_bytes())]);
        assert!(parse_docx_file(&sdt_path, None, Some(temp.path())).is_err());
        assert!(extract_docx_searchable_sections(&sdt_path, &|| false).is_err());

        let ins_path = temp.path().join("deep_ins.docx");
        let mut ins_xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>"#,
        );
        for _ in 0..200 {
            ins_xml.push_str("<w:ins>");
        }
        ins_xml.push_str("<w:r><w:t>DeepIns</w:t></w:r>");
        for _ in 0..200 {
            ins_xml.push_str("</w:ins>");
        }
        ins_xml.push_str("</w:p></w:body></w:document>");
        write_zip_entries(&ins_path, &[("word/document.xml", ins_xml.as_bytes())]);
        assert!(parse_docx_file(&ins_path, None, Some(temp.path())).is_err());
        assert!(extract_docx_searchable_sections(&ins_path, &|| false).is_err());

        // 2) Between MAX_DOCX_NESTING_DEPTH (48) and MAX_DOCX_XML_DEPTH (128):
        // parses cleanly and stops renderer recursion safely without overflowing.
        let mid_path = temp.path().join("mid_ins.docx");
        let mut mid_xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>"#,
        );
        for _ in 0..60 {
            mid_xml.push_str("<w:ins>");
        }
        mid_xml.push_str("<w:r><w:t>MidIns</w:t></w:r>");
        for _ in 0..60 {
            mid_xml.push_str("</w:ins>");
        }
        mid_xml.push_str("</w:p></w:body></w:document>");
        write_zip_entries(&mid_path, &[("word/document.xml", mid_xml.as_bytes())]);
        assert!(parse_docx_file(&mid_path, None, Some(temp.path())).is_ok());
        assert!(extract_docx_searchable_sections(&mid_path, &|| false).is_ok());
    }

    #[test]
    fn internal_bookmarks_match_hyperlinks_including_toc_and_cross_section() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("bm.docx");
        let body = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>
    <w:p>
      <w:hyperlink w:anchor="_Toc123"><w:r><w:t>JumpToSec2</w:t></w:r></w:hyperlink>
      <w:bookmarkStart w:id="0" w:name="_GoBack"/>
      <w:hyperlink w:anchor="_GoBack"><w:r><w:t>Ignored</w:t></w:r></w:hyperlink>
      <w:bookmarkStart w:id="1" w:name="here"/>
      <w:hyperlink w:anchor="here"><w:r><w:t>SameSec</w:t></w:r></w:hyperlink>
    </w:p>
    <w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:bookmarkStart w:id="2" w:name="_Toc123"/><w:r><w:t>Chapter Two</w:t></w:r></w:p>
    <w:p><w:r><w:t>Second section body text.</w:t></w:r></w:p>
  </w:body>
</w:document>"#;
        write_zip_entries(&path, &[("word/document.xml", body)]);

        // Unpaginated: same-document match with `docx-bm-` prefix, `_GoBack` skipped.
        let full = parse_docx_file(&path, None, Some(temp.path())).expect("full parse");
        assert!(full.html.contains("id=\"docx-bm-_Toc123\""));
        assert!(full.html.contains("href=\"#docx-bm-_Toc123\""));
        assert!(full.html.contains("id=\"docx-bm-here\""));
        assert!(full.html.contains("href=\"#docx-bm-here\""));
        assert!(!full.html.contains("_GoBack"));

        // Paginated: cross-section bookmark href rewritten to `#reed-epub-sec:1:docx-bm-_Toc123`.
        let sec0 =
            parse_docx_file_with_threshold(&path, Some(0), Some(temp.path()), 10, 10).unwrap();
        assert!(sec0
            .html
            .contains("href=\"#reed-epub-sec:1:docx-bm-_Toc123\""));
        assert!(sec0.html.contains("href=\"#docx-bm-here\""));
    }

    #[test]
    fn parses_fld_simple_and_complex_field_hyperlinks_safely() {
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:fldSimple w:instr=' HYPERLINK "https://example.com/simple" '>
        <w:r><w:t>SimpleLink</w:t></w:r>
      </w:fldSimple>
    </w:p>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve"> HYPERLINK "https://github.com/LORdDuk/reed" </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>ComplexLink</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
    <w:p>
      <w:fldSimple w:instr='HYPERLINK "javascript:alert(1)"'>
        <w:r><w:t>BadFieldLink</w:t></w:r>
      </w:fldSimple>
    </w:p>
  </w:body>
</w:document>"#;
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("fields.docx");
        write_zip_entries(&path, &[("word/document.xml", doc_xml.as_bytes())]);
        let doc = parse_docx_file(&path, None, None).unwrap();
        assert!(doc.html.contains("href=\"https://example.com/simple\""));
        assert!(doc.html.contains("SimpleLink"));
        assert!(doc
            .html
            .contains("href=\"https://github.com/LORdDuk/reed\""));
        assert!(doc.html.contains("ComplexLink"));
        assert!(!doc.html.contains("javascript:alert(1)"));
        assert!(doc.html.contains("BadFieldLink"));
    }

    #[test]
    fn alternate_content_prefers_choice_without_duplicating_and_falls_back() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("alt.docx");
        let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rChoice" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/choice.png"/>
  <Relationship Id="rFallback" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/fallback.png"/>
</Relationships>"#;
        let body = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:v="urn:schemas-microsoft-com:vml">
  <w:body>
    <w:p><w:r>
      <mc:AlternateContent>
        <mc:Choice Requires="wps"><w:drawing><wp:docPr name="ChoiceImg"/><a:blip r:embed="rChoice"/></w:drawing></mc:Choice>
        <mc:Fallback><w:pict><v:shape><v:imagedata r:id="rFallback"/></v:shape></w:pict></mc:Fallback>
      </mc:AlternateContent>
    </w:r></w:p>
    <w:p><w:r>
      <mc:AlternateContent>
        <mc:Choice Requires="unsupported"></mc:Choice>
        <mc:Fallback><w:pict><v:shape><v:imagedata r:id="rFallback"/></v:shape></w:pict></mc:Fallback>
      </mc:AlternateContent>
    </w:r></w:p>
  </w:body>
</w:document>"#;
        write_zip_entries(
            &path,
            &[
                ("word/_rels/document.xml.rels", rels),
                ("word/document.xml", body),
                ("word/media/choice.png", b"\x89PNG\r\n\x1a\nC"),
                ("word/media/fallback.png", b"\x89PNG\r\n\x1a\nF"),
            ],
        );

        let doc = parse_docx_file(&path, None, Some(temp.path())).expect("alt content parse");
        assert_eq!(doc.html.matches("word/media/choice.png").count(), 1);
        assert_eq!(doc.html.matches("word/media/fallback.png").count(), 1);
    }

    #[test]
    fn table_multirow_header_and_vmerge_stay_isolated_and_check_colspan() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("tbl.docx");
        let body = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:tbl>
      <w:tr>
        <w:trPr><w:tblHeader/></w:trPr>
        <w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>HGroup</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>H1B</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:trPr><w:tblHeader/></w:trPr>
        <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
        <w:tc><w:p><w:r><w:t>H2B</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p><w:r><w:t>BodyShouldKeep</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>B1B</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>Wide</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p><w:r><w:t>MismatchKeep</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>B3B</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;
        write_zip_entries(&path, &[("word/document.xml", body)]);

        let doc = parse_docx_file(&path, None, Some(temp.path())).expect("table parse");
        let (thead, tbody) = doc.html.split_once("<tbody>").expect("thead and tbody");
        assert!(thead.contains("<th rowspan=\"2\">HGroup</th>"));
        assert!(thead.contains("<th>H2B</th>"));
        assert!(tbody.contains("<td>BodyShouldKeep</td>"));
        assert!(tbody.contains("<td>MismatchKeep</td>"));
        assert!(!tbody.contains("rowspan="));
    }

    #[test]
    fn footnotes_escape_special_ids_and_render_embedded_images() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("fn.docx");
        let fn_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rFnImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/fn_pic.png"/>
</Relationships>"#;
        let footnotes = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
             xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
             xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
             xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
  <w:footnote w:id="1&quot;&gt;&lt;x">
    <w:p>
      <w:r><w:t>Note body</w:t></w:r>
      <w:r><w:drawing><wp:docPr name="FnPic"/><a:blip r:embed="rFnImg"/></w:drawing></w:r>
    </w:p>
  </w:footnote>
</w:footnotes>"#;
        let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>Ref</w:t></w:r><w:r><w:footnoteReference w:id="1&quot;&gt;&lt;x"/></w:r></w:p>
  </w:body>
</w:document>"#;
        write_zip_entries(
            &path,
            &[
                ("word/_rels/footnotes.xml.rels", fn_rels),
                ("word/footnotes.xml", footnotes.as_bytes()),
                ("word/document.xml", body.as_bytes()),
                ("word/media/fn_pic.png", b"\x89PNG\r\n\x1a\nFN"),
            ],
        );

        let doc = parse_docx_file(&path, None, Some(temp.path())).expect("footnote parse");
        let expected_key = make_docx_safe_id("", "1\"><x").unwrap();
        assert!(doc
            .html
            .contains(&format!("id=\"docx-fnref-{expected_key}\"")));
        assert!(doc.html.contains(&format!("id=\"docx-fn-{expected_key}\"")));
        assert!(doc
            .html
            .contains(&format!("href=\"#docx-fnref-{expected_key}\"")));
        assert!(doc.html.contains("word/media/fn_pic.png"));
        assert!(!doc.html.contains("<x"));
    }

    #[test]
    fn search_line_numbers_align_with_sourcepos_across_images_breaks_and_tables() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("align.docx");
        let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rImg1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/only.png"/>
</Relationships>"#;
        let body = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
  <w:body>
    <w:p><w:r><w:drawing><wp:docPr name="OnlyImg"/><a:blip r:embed="rImg1"/></w:drawing></w:r></w:p>
    <w:p><w:r><w:t>LineA</w:t><w:br/><w:t>LineB</w:t></w:r></w:p>
    <w:tbl>
      <w:tr><w:tc><w:p><w:r><w:t>CellRow1</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:p><w:r><w:t>CellRow2</w:t></w:r></w:p></w:tc></w:tr>
    </w:tbl>
    <w:p><w:r><w:t>TargetNeedleFinal</w:t></w:r></w:p>
  </w:body>
</w:document>"#;
        write_zip_entries(
            &path,
            &[
                ("word/_rels/document.xml.rels", rels),
                ("word/document.xml", body),
                ("word/media/only.png", b"\x89PNG\r\n\x1a\nO"),
            ],
        );

        let doc = parse_docx_file(&path, None, Some(temp.path())).expect("align parse");
        // 1: image-only p, 2: soft-break p, 3: row1, 4: row2, 5: final p
        assert!(doc
            .html
            .contains("<p data-sourcepos=\"5:1-5:1\">TargetNeedleFinal</p>"));
        let (_, search_secs, _) = extract_docx_searchable_sections(&path, &|| false).unwrap();
        let needle_line = search_secs[0]
            .text
            .split('\n')
            .enumerate()
            .find(|(_, line)| line.contains("TargetNeedleFinal"))
            .map(|(idx, _)| search_secs[0].start_line + idx)
            .expect("needle found");
        assert_eq!(needle_line, 5);
    }

    #[test]
    fn sniff_zip_book_extension_distinguishes_docx_and_epub() {
        let temp = TempDir::new().unwrap();
        let docx_path = temp.path().join("book_a.bin");
        let epub_path = temp.path().join("book_b.bin");
        write_zip_entries(&docx_path, &[("word/document.xml", b"<w:document/>")]);
        write_zip_entries(&epub_path, &[("META-INF/container.xml", b"<container/>")]);

        assert_eq!(sniff_zip_book_extension(&docx_path), "docx");
        assert_eq!(sniff_zip_book_extension(&epub_path), "epub");
    }

    #[test]
    fn parse_xml_strict_rejects_roxmltree_prealloc_bomb() {
        let mut xml = String::from("<w:document><![CDATA[");
        xml.push_str(&"<".repeat(600_005));
        xml.push_str("]]></w:document>");
        let err = parse_xml_strict(&xml, "word/document.xml").unwrap_err();
        assert!(err.to_string().contains("excessive markup tokens"));
    }

    #[test]
    fn extract_docx_cover_image_prefers_cover_skips_svg_and_oversized() {
        let temp = TempDir::new().unwrap();
        let with_cover = temp.path().join("with_cover.docx");
        let small_icon = vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4];
        let mut cover_bytes = vec![0x89, b'P', b'N', b'G', 9, 8, 7, 6];
        cover_bytes.resize(128, 0xAA);
        write_zip_entries(
            &with_cover,
            &[
                ("word/media/01_icon.png", &small_icon),
                ("word/media/02_vector.svg", b"<svg/>"),
                ("word/media/03_cover.png", &cover_bytes),
            ],
        );
        let with_cover = crate::workspace::canonical_display_path(&with_cover);
        let got = extract_docx_cover_image(&with_cover, 1024)
            .unwrap()
            .expect("cover extracted");
        assert_eq!(got.mime_type, "image/png");
        assert_eq!(got.bytes, cover_bytes);

        let too_small_limit = extract_docx_cover_image(&with_cover, 32).unwrap().unwrap();
        assert_eq!(too_small_limit.bytes, small_icon);

        let no_raster = temp.path().join("no_raster.docx");
        write_zip_entries(&no_raster, &[("word/media/only.svg", b"<svg/>")]);
        let no_raster = crate::workspace::canonical_display_path(&no_raster);
        assert!(extract_docx_cover_image(&no_raster, 1024)
            .unwrap()
            .is_none());
    }

    #[test]
    fn field_hyperlink_rejects_non_ascii_without_byte_slice_panic_and_trims_controls() {
        // `trimmed[..9]` used to split the 4th CJK character (bytes 9..12) and panic.
        assert_eq!(
            extract_docx_field_hyperlink("标题标题 HYPERLINK \"https://example.com\""),
            None
        );
        assert_eq!(
            extract_docx_field_hyperlink("\0\t HYPERLINK \"https://example.com/ctrl\" "),
            Some("https://example.com/ctrl".to_string())
        );
        assert_eq!(
            extract_docx_field_hyperlink(" HYPERLINK \"javascript:alert(1)\""),
            None
        );

        let temp = TempDir::new().unwrap();
        let path = temp.path().join("cjk_field.docx");
        let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve"> REF 标题标题标题 </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>标题文本</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
  </w:body>
</w:document>"#;
        write_zip_entries(&path, &[("word/document.xml", body.as_bytes())]);
        let doc = parse_docx_file(&path, None, Some(temp.path())).expect("CJK field docx parses");
        assert!(doc.html.contains("标题文本"));
        assert!(extract_docx_searchable_sections(&path, &|| false).is_ok());
    }

    #[test]
    fn complex_fields_handle_nested_instructions_tracked_display_and_control_prefixes() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("nested_fields.docx");
        let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve"> HYPERLINK "https://example.com/nested" </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>
      <w:r><w:t>PAGELEAK</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>1</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>NestedDisplay</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve"> HYPERLINK "https://example.com/ins" </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:ins><w:r><w:t>InsDisplay</w:t></w:r></w:ins>
      <w:sdt><w:sdtContent><w:r><w:t>SdtDisplay</w:t></w:r></w:sdtContent></w:sdt>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve">&#9; HYPERLINK "https://example.com/tab" </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>TabDisplay</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
  </w:body>
</w:document>"#;
        write_zip_entries(&path, &[("word/document.xml", body.as_bytes())]);

        let doc = parse_docx_file(&path, None, Some(temp.path())).expect("nested fields parse");
        assert!(
            doc.html
                .contains("<a href=\"https://example.com/nested\">NestedDisplay</a>"),
            "nested field display should stay inside the outer hyperlink: {}",
            doc.html
        );
        assert!(
            !doc.html.contains("PAGELEAK"),
            "instruction text must not leak"
        );
        assert!(
            doc.html
                .contains("<a href=\"https://example.com/ins\">InsDisplaySdtDisplay</a>"),
            "ins/sdt display must render inside the field hyperlink: {}",
            doc.html
        );
        assert!(doc
            .html
            .contains("<a href=\"https://example.com/tab\">TabDisplay</a>"));
    }

    #[test]
    fn attr_rel_id_prefers_relationships_namespace_over_plain_id() {
        let doc = Document::parse(
            r#"<w:hyperlink xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships" w:id="plain" r:id="rIdStrict"/>"#,
        )
        .unwrap();
        let node = doc.root_element();
        assert_eq!(attr_rel_id(node), Some("rIdStrict"));

        let doc_fallback = Document::parse(r#"<w:hyperlink xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" w:id="plain"/>"#).unwrap();
        assert_eq!(attr_rel_id(doc_fallback.root_element()), Some("plain"));
    }
}
