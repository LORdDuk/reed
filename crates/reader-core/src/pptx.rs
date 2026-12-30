use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::Path;

use ammonia::{Builder, UrlRelative};
use roxmltree::{Document, Node, ParsingOptions};
use zip::result::ZipError;
use zip::ZipArchive;

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::epub::book_asset_url;
use crate::error::CoreError;
use crate::format::{is_pptx_file, DocumentFormat};
use crate::markdown::{compute_stats, DocumentSectionInfo, RenderedDocument, TocItem};
use crate::plaintext::{decode_text_bytes, escape_html, escape_html_with_links};
use crate::workspace::{
    compute_relative_hex, contains_control_or_url_ws, has_url_scheme, image_mime_for_path,
    is_internal_protocol_url, is_protocol_relative_or_backslash_url, normalize_display_path,
    ScopedAsset,
};

pub const MAX_PPTX_BYTES: u64 = 80 * 1024 * 1024;
pub(crate) const MAX_PPTX_SEARCH_BYTES: u64 = 40 * 1024 * 1024;
const MAX_PPTX_SEARCH_RAW_BYTES: u64 = 24 * 1024 * 1024;
pub const MAX_PPTX_ENTRIES: usize = 4_096;
pub const MAX_PPTX_XML_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PPTX_XML_NODES: u32 = 300_000;
const MAX_PPTX_XML_DEPTH: usize = 128;
pub const MAX_PPTX_SLIDES: usize = 500;
pub const PPTX_SLIDES_PER_SECTION: usize = 20;
const MAX_PPTX_NESTING_DEPTH: usize = 48;
const MAX_TABLE_SPAN: usize = 64;
const MAX_TOC_TITLE_PROBE_SLIDES: usize = 120;
const MAX_PPTX_TOTAL_XML_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PPTX_DIAGRAMS_PER_SLIDE: usize = 64;
/// Hard cap on the total rendered output (HTML plus plain text) for one PPTX parse/search
/// pass. SmartArt diagram text is cached and re-emitted for every slide that references the
/// same diagram, so it is charged against this budget on every reuse.
pub const MAX_PPTX_TOTAL_OUTPUT_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct PptxSearchSection {
    pub section_index: Option<usize>,
    pub title: Option<String>,
    pub start_line: usize,
    pub text: String,
}

struct PptxArchiveIndex {
    exact: HashMap<String, String>,
    lower_to_actual: HashMap<String, (String, String)>,
}

impl PptxArchiveIndex {
    fn from_archive<R: Read + std::io::Seek>(archive: &ZipArchive<R>) -> Self {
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

    fn resolve_actual(&self, candidate: &str) -> Option<(String, String)> {
        let norm = normalize_zip_path(candidate);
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

/// Shared decompressed-bytes budget for one PPTX parse/search pass (slides, relationships,
/// speaker notes and SmartArt diagrams all draw from the same pool).
struct PptxBudget {
    used: u64,
    limit: u64,
}

impl PptxBudget {
    fn new(limit: u64) -> Self {
        Self { used: 0, limit }
    }

    fn remaining(&self) -> u64 {
        self.limit.saturating_sub(self.used)
    }

    fn charge(&mut self, bytes: u64, path: &str) -> Result<(), CoreError> {
        let next = self.used.saturating_add(bytes);
        if next > self.limit {
            return Err(CoreError::FileTooLarge {
                path: path.to_string(),
                size_bytes: next,
                limit_bytes: self.limit,
            });
        }
        self.used = next;
        Ok(())
    }
}

/// Shared rendered-output budget for one PPTX parse/search pass. Bounds the total HTML and
/// plain text materialised by the pass, including every reuse of a cached SmartArt rendering,
/// so a small archive cannot amplify into unbounded output.
struct PptxOutputBudget {
    used: usize,
    limit: usize,
}

impl PptxOutputBudget {
    fn new(limit: usize) -> Self {
        Self { used: 0, limit }
    }

    fn charge(&mut self, bytes: usize, path: &str) -> Result<(), CoreError> {
        let next = self.used.saturating_add(bytes);
        if next > self.limit {
            return Err(CoreError::FileTooLarge {
                path: path.to_string(),
                size_bytes: next as u64,
                limit_bytes: self.limit as u64,
            });
        }
        self.used = next;
        Ok(())
    }
}

#[derive(Debug, Default)]
struct SlideRelationships {
    links: HashMap<String, String>,
    slide_targets: HashMap<String, String>,
    images: HashMap<String, String>,
    notes_slide: Option<String>,
    diagrams: HashMap<String, String>,
}

struct SlideRenderCtx<'a> {
    book_hex: Option<&'a str>,
    search_mode: bool,
    active_section_idx: usize,
    paginated: bool,
    slide_path_to_num: &'a HashMap<String, usize>,
    rels: SlideRelationships,
    allowed_asset_urls: HashSet<String>,
    title: Option<String>,
    body_html: String,
    body_plain: String,
    pending_list: Vec<SlideListItem>,
    extra_diagrams: HashSet<String>,
    diagram_refs: usize,
}

struct SlideListItem {
    ordered: bool,
    level: usize,
    html: String,
    plain: String,
}

impl<'a> SlideRenderCtx<'a> {
    fn new(
        book_hex: Option<&'a str>,
        search_mode: bool,
        active_section_idx: usize,
        paginated: bool,
        slide_path_to_num: &'a HashMap<String, usize>,
        rels: SlideRelationships,
    ) -> Self {
        Self {
            book_hex,
            search_mode,
            active_section_idx,
            paginated,
            slide_path_to_num,
            rels,
            allowed_asset_urls: HashSet::new(),
            title: None,
            body_html: String::new(),
            body_plain: String::new(),
            pending_list: Vec::new(),
            extra_diagrams: HashSet::new(),
            diagram_refs: 0,
        }
    }

    fn flush_list(&mut self) {
        if self.pending_list.is_empty() {
            return;
        }
        let items = std::mem::take(&mut self.pending_list);
        let mut stack: Vec<(usize, bool)> = Vec::new();
        for item in items {
            let tag = if item.ordered { "ol" } else { "ul" };
            while let Some(&(top_lvl, top_ord)) = stack.last() {
                if item.level < top_lvl {
                    self.body_html
                        .push_str(if top_ord { "</ol>" } else { "</ul>" });
                    stack.pop();
                } else if item.level == top_lvl && item.ordered != top_ord {
                    self.body_html
                        .push_str(if top_ord { "</ol>" } else { "</ul>" });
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
                let _ = write!(self.body_html, "<{tag}>");
                stack.push((item.level, item.ordered));
            }
            let _ = writeln!(self.body_html, "<li>{}</li>", item.html);
            self.body_plain.push_str(item.plain.trim());
            self.body_plain.push('\n');
        }
        while let Some((_, top_ord)) = stack.pop() {
            self.body_html
                .push_str(if top_ord { "</ol>" } else { "</ul>" });
        }
        self.body_html.push('\n');
    }
}

/// Parse a `.pptx` presentation into a sanitized, card-styled, optionally paginated `RenderedDocument`.
pub fn parse_pptx_file(
    pptx_path: &Path,
    requested_section: Option<usize>,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    if !is_pptx_file(pptx_path) {
        return Err(CoreError::InvalidPath(format!(
            "Not a PPTX file: {}",
            normalize_display_path(pptx_path)
        )));
    }
    let file = fs::File::open(pptx_path)?;
    parse_pptx_from_file(file, pptx_path, requested_section, asset_root)
}

pub(crate) fn parse_pptx_from_file(
    file: fs::File,
    pptx_path: &Path,
    requested_section: Option<usize>,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    if !is_pptx_file(pptx_path) {
        return Err(CoreError::InvalidPath(format!(
            "Not a PPTX file: {}",
            normalize_display_path(pptx_path)
        )));
    }
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    if size_bytes > MAX_PPTX_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(pptx_path),
            size_bytes,
            limit_bytes: MAX_PPTX_BYTES,
        });
    }

    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("无效的 PPTX 压缩包：{err}")))?;
    if archive.len() > MAX_PPTX_ENTRIES {
        return Err(CoreError::Render(format!(
            "PPTX 压缩包条目数超过上限（{} > {MAX_PPTX_ENTRIES}）",
            archive.len()
        )));
    }

    let index = PptxArchiveIndex::from_archive(&archive);
    let mut budget = PptxBudget::new(MAX_PPTX_TOTAL_XML_BYTES);
    let (core_title, core_author) = read_core_metadata(&mut archive, &index, &mut budget);
    let slide_paths = read_presentation_slides(&mut archive, &index, &mut budget)?;
    if slide_paths.is_empty() {
        return Err(CoreError::Render(
            "PPTX 演示文稿中未找到可读取的幻灯片。".to_string(),
        ));
    }

    let total_slides = slide_paths.len();
    let total_sections = total_slides.div_ceil(PPTX_SLIDES_PER_SECTION);
    let paginated = total_sections > 1;
    let active_sec_idx = requested_section
        .unwrap_or(0)
        .min(total_sections.saturating_sub(1));
    let start_idx = active_sec_idx * PPTX_SLIDES_PER_SECTION;
    let end_idx = (start_idx + PPTX_SLIDES_PER_SECTION).min(total_slides);

    let slide_path_to_num: HashMap<String, usize> = slide_paths
        .iter()
        .enumerate()
        .map(|(i, p)| (normalize_zip_path(p).to_ascii_lowercase(), i + 1))
        .collect();

    let book_hex = compute_relative_hex(pptx_path, asset_root);
    let mut allowed_asset_urls = HashSet::new();
    let mut raw_html = String::with_capacity(8192);
    let mut plain_total = String::new();
    let mut active_titles: HashMap<usize, String> = HashMap::new();
    let mut diagram_cache: HashMap<String, Option<(String, String)>> = HashMap::new();
    let mut output_budget = PptxOutputBudget::new(MAX_PPTX_TOTAL_OUTPUT_BYTES);

    if paginated {
        let _ = writeln!(
            raw_html,
            "<div id=\"pptx-sec-{active_sec_idx}\" class=\"pptx-section-anchor\"></div>"
        );
    }

    if active_sec_idx == 0 {
        let mut meta_parts = Vec::new();
        if let Some(author) = core_author.as_deref().filter(|s| !s.is_empty()) {
            meta_parts.push(escape_html(author));
        }
        meta_parts.push(format!("共 {total_slides} 页幻灯片"));
        let _ = writeln!(
            raw_html,
            "<p class=\"pptx-book-meta\">{}</p>",
            meta_parts.join(" · ")
        );
    }

    for (slide_0, slide_path) in slide_paths.iter().enumerate().take(end_idx).skip(start_idx) {
        let slide_num = slide_0 + 1;
        let (slide_html, slide_plain, slide_title, slide_assets) = render_slide(
            &mut archive,
            &index,
            slide_path,
            None,
            slide_num,
            total_slides,
            book_hex.as_deref(),
            false,
            active_sec_idx,
            paginated,
            &slide_path_to_num,
            &mut budget,
            &mut output_budget,
            &mut diagram_cache,
        )?;
        allowed_asset_urls.extend(slide_assets);
        if let Some(t) = slide_title {
            active_titles.insert(slide_0, t);
        }
        raw_html.push_str(&slide_html);
        plain_total.push_str(&slide_plain);
    }

    let sanitized_html = sanitize_pptx_html(&raw_html, &allowed_asset_urls);
    let rendered_output_bytes = sanitized_html.len().saturating_add(plain_total.len());
    if rendered_output_bytes > MAX_PPTX_TOTAL_OUTPUT_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(pptx_path),
            size_bytes: rendered_output_bytes as u64,
            limit_bytes: MAX_PPTX_TOTAL_OUTPUT_BYTES as u64,
        });
    }

    let mut toc = Vec::with_capacity(total_slides);
    let probe_other_titles = total_slides <= MAX_TOC_TITLE_PROBE_SLIDES;
    // TOC labels duplicate (possibly probed) slide titles in the serialized document. Charge
    // them against the same output budget; 2x covers worst-case JSON escaping of the label and
    // the fixed allowance covers the remaining TocItem fields.
    let mut toc_output_bytes = 0usize;
    for (slide_0, slide_path) in slide_paths.iter().enumerate() {
        let slide_num = slide_0 + 1;
        let slide_sec = slide_0 / PPTX_SLIDES_PER_SECTION;
        let title_opt = active_titles.get(&slide_0).cloned().or_else(|| {
            if probe_other_titles && !(start_idx..end_idx).contains(&slide_0) {
                probe_slide_title(&mut archive, &index, slide_path, &mut budget)
            } else {
                None
            }
        });
        let label = match title_opt {
            Some(t) if !t.trim().is_empty() => format!("{slide_num}. {}", t.trim()),
            _ => format!("第 {slide_num} 页"),
        };
        let label_bytes = label.len().saturating_mul(2).saturating_add(128);
        toc_output_bytes = toc_output_bytes.saturating_add(label_bytes);
        output_budget.charge(label_bytes, slide_path)?;
        toc.push(TocItem {
            id: format!("pptx-slide-{slide_num}"),
            level: 1,
            title: label,
            line: (slide_0 % PPTX_SLIDES_PER_SECTION) + 1,
            section_index: paginated.then_some(slide_sec),
        });
    }
    let rendered_output_bytes = sanitized_html
        .len()
        .saturating_add(plain_total.len())
        .saturating_add(toc_output_bytes);
    if rendered_output_bytes > MAX_PPTX_TOTAL_OUTPUT_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(pptx_path),
            size_bytes: rendered_output_bytes as u64,
            limit_bytes: MAX_PPTX_TOTAL_OUTPUT_BYTES as u64,
        });
    }

    let section = if paginated {
        Some(DocumentSectionInfo {
            section_ids: Vec::new(),
            index: active_sec_idx,
            total: total_sections,
            title: format!("第 {}–{} 页", start_idx + 1, end_idx),
            has_prev: active_sec_idx > 0,
            has_next: active_sec_idx + 1 < total_sections,
        })
    } else {
        None
    };

    let stats = compute_stats(&plain_total);
    let normalized_path = normalize_display_path(pptx_path);
    let file_name = pptx_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    let title = core_title
        .or_else(|| active_titles.get(&0).cloned())
        .or_else(|| {
            pptx_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Untitled PPTX".to_string());

    Ok(RenderedDocument {
        path: Some(normalized_path),
        file_name,
        title,
        format: DocumentFormat::Pptx,
        encoding: Some("UTF-8".to_string()),
        dialect: DialectInfo {
            id: "pptx".to_string(),
            name: "PowerPoint · PPTX".to_string(),
            raw_html_policy: RawHtmlPolicy::Omit,
            extensions: vec!["pptx".to_string()],
        },
        html: sanitized_html,
        toc,
        stats,
        section,
        resource_url: None,
        file_size_bytes: Some(size_bytes),
        front_matter: None,
    })
}

/// Extract searchable text sections aligned with `.pptx` slide pagination.
#[cfg(test)]
pub(crate) fn extract_pptx_searchable_sections<F>(
    pptx_path: &Path,
    is_cancelled: &F,
) -> Result<(String, Vec<PptxSearchSection>, u64), CoreError>
where
    F: Fn() -> bool,
{
    let file = fs::File::open(pptx_path)?;
    extract_pptx_searchable_sections_from_file(file, pptx_path, is_cancelled)
}

pub(crate) fn extract_pptx_searchable_sections_from_file<F>(
    file: fs::File,
    pptx_path: &Path,
    is_cancelled: &F,
) -> Result<(String, Vec<PptxSearchSection>, u64), CoreError>
where
    F: Fn() -> bool,
{
    if !is_pptx_file(pptx_path) {
        return Err(CoreError::InvalidPath(normalize_display_path(pptx_path)));
    }
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    if size_bytes > MAX_PPTX_SEARCH_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(pptx_path),
            size_bytes,
            limit_bytes: MAX_PPTX_SEARCH_BYTES,
        });
    }

    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("无效的 PPTX 压缩包：{err}")))?;
    if archive.len() > MAX_PPTX_ENTRIES {
        return Err(CoreError::Render(format!(
            "PPTX 压缩包条目数超过上限（{} > {MAX_PPTX_ENTRIES}）",
            archive.len()
        )));
    }

    let index = PptxArchiveIndex::from_archive(&archive);
    let mut budget = PptxBudget::new(MAX_PPTX_SEARCH_RAW_BYTES);
    let (core_title, _) = read_core_metadata(&mut archive, &index, &mut budget);
    let slide_paths = read_presentation_slides(&mut archive, &index, &mut budget)?;
    if slide_paths.is_empty() {
        return Ok((
            core_title.unwrap_or_else(|| "Untitled PPTX".to_string()),
            Vec::new(),
            budget.used,
        ));
    }

    let total_slides = slide_paths.len();
    let total_sections = total_slides.div_ceil(PPTX_SLIDES_PER_SECTION);
    let paginated = total_sections > 1;
    let slide_path_to_num: HashMap<String, usize> = slide_paths
        .iter()
        .enumerate()
        .map(|(i, p)| (normalize_zip_path(p).to_ascii_lowercase(), i + 1))
        .collect();

    let mut sections = Vec::with_capacity(total_sections);
    let mut first_slide_title: Option<String> = None;
    let mut diagram_cache: HashMap<String, Option<(String, String)>> = HashMap::new();
    let mut output_budget = PptxOutputBudget::new(MAX_PPTX_TOTAL_OUTPUT_BYTES);

    for sec_idx in 0..total_sections {
        if is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let start_idx = sec_idx * PPTX_SLIDES_PER_SECTION;
        let end_idx = (start_idx + PPTX_SLIDES_PER_SECTION).min(total_slides);
        let mut text = String::new();
        for (slide_0, slide_path) in slide_paths.iter().enumerate().take(end_idx).skip(start_idx) {
            if is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            let mut slide_plain = String::new();
            let mut slide_title = None;
            if budget.remaining() > 0 {
                if let Ok(bytes) = read_zip_entry_bounded(
                    &mut archive,
                    &index,
                    slide_path,
                    MAX_PPTX_XML_BYTES,
                    &mut budget,
                ) {
                    match render_slide(
                        &mut archive,
                        &index,
                        slide_path,
                        Some(&bytes),
                        slide_0 + 1,
                        total_slides,
                        None,
                        true,
                        sec_idx,
                        paginated,
                        &slide_path_to_num,
                        &mut budget,
                        &mut output_budget,
                        &mut diagram_cache,
                    ) {
                        Ok((_, plain, title, _)) => {
                            slide_plain = plain;
                            slide_title = title;
                        }
                        Err(err @ CoreError::FileTooLarge { .. }) => return Err(err),
                        Err(_) => {}
                    }
                }
            }
            if slide_0 == 0 {
                first_slide_title = slide_title;
            }
            // Exactly one search line per slide so that a hit line (start_line + relative line)
            // matches the slide's rendered `data-sourcepos` line within the section.
            let flat = flatten_single_line(&slide_plain);
            text.push_str(flat.trim());
            text.push('\n');
        }
        let sec_title = if paginated {
            Some(format!("第 {}–{} 页", start_idx + 1, end_idx))
        } else {
            None
        };
        sections.push(PptxSearchSection {
            section_index: paginated.then_some(sec_idx),
            title: sec_title,
            start_line: 1,
            text,
        });
    }

    let title = core_title
        .or(first_slide_title)
        .or_else(|| {
            pptx_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Untitled PPTX".to_string());

    Ok((title, sections, budget.used))
}

/// Serve a strictly scoped raster image from `ppt/media/*` inside a validated `.pptx` archive.
pub(crate) fn read_pptx_archive_asset_with_limit(
    canonical_pptx: &Path,
    normalized_entry: &str,
    max_bytes: u64,
) -> Result<ScopedAsset, CoreError> {
    if !is_pptx_file(canonical_pptx) {
        return Err(CoreError::OutOfScope(normalize_display_path(
            canonical_pptx,
        )));
    }
    let clean_entry = normalize_zip_path(normalized_entry);
    if !is_safe_pptx_media_path(&clean_entry) {
        return Err(CoreError::OutOfScope(format!(
            "Disallowed PPTX asset entry: {clean_entry}"
        )));
    }
    let Some(mime_type) = raster_image_mime(&clean_entry) else {
        return Err(CoreError::OutOfScope(format!(
            "Unsupported PPTX asset extension: {clean_entry}"
        )));
    };

    let file = crate::workspace::open_verified_canonical_file(canonical_pptx)?;
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    if size_bytes > MAX_PPTX_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(canonical_pptx),
            size_bytes,
            limit_bytes: MAX_PPTX_BYTES,
        });
    }

    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("Invalid PPTX archive: {err}")))?;
    if archive.len() > MAX_PPTX_ENTRIES {
        return Err(CoreError::Render(format!(
            "PPTX archive exceeds entry limit ({} > {MAX_PPTX_ENTRIES})",
            archive.len()
        )));
    }

    let direct = match archive.by_name(&clean_entry) {
        Ok(entry) => Some(read_zip_file_counted(entry, &clean_entry, max_bytes)?.0),
        Err(ZipError::FileNotFound) => None,
        Err(err) => {
            return Err(CoreError::Render(format!(
                "Failed to read PPTX media `{clean_entry}`: {err}"
            )));
        }
    };
    let bytes = match direct {
        Some(bytes) => bytes,
        None => {
            let index = PptxArchiveIndex::from_archive(&archive);
            let mut budget = PptxBudget::new(max_bytes);
            read_zip_entry_bounded(&mut archive, &index, &clean_entry, max_bytes, &mut budget)?
        }
    };
    Ok(ScopedAsset { bytes, mime_type })
}

/// Extract the presentation thumbnail (`docProps/thumbnail.*`) or best raster image from `ppt/media/*`.
pub fn extract_pptx_cover_image(
    path: &Path,
    max_bytes: u64,
) -> Result<Option<ScopedAsset>, CoreError> {
    if !is_pptx_file(path) {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    let file = crate::workspace::open_verified_canonical_file(path)?;
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    if size_bytes > MAX_PPTX_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(path),
            size_bytes,
            limit_bytes: MAX_PPTX_BYTES,
        });
    }

    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("Invalid PPTX archive: {err}")))?;
    if archive.len() > MAX_PPTX_ENTRIES {
        return Err(CoreError::Render(format!(
            "PPTX archive exceeds entry limit ({} > {MAX_PPTX_ENTRIES})",
            archive.len()
        )));
    }

    let index = PptxArchiveIndex::from_archive(&archive);
    for thumb in [
        "docProps/thumbnail.jpeg",
        "docProps/thumbnail.jpg",
        "docProps/thumbnail.png",
    ] {
        if let Some((clean, actual)) = index.resolve_actual(thumb) {
            let Some(mime_type) = raster_image_mime(&clean) else {
                continue;
            };
            if let Ok(entry) = archive.by_name(&actual) {
                if let Ok((bytes, _)) = read_zip_file_counted(entry, &clean, max_bytes) {
                    if matches_raster_magic(&bytes, mime_type) {
                        return Ok(Some(ScopedAsset { bytes, mime_type }));
                    }
                }
            }
        }
    }

    struct CoverCandidate {
        raw_name: String,
        clean_name: String,
        mime_type: &'static str,
        size: u64,
    }
    let mut candidates = Vec::new();
    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index_raw(i) else {
            continue;
        };
        if !entry.is_file() {
            continue;
        }
        let raw_name = entry.name().to_string();
        let clean_name = normalize_zip_path(&raw_name);
        if !is_safe_pptx_media_path(&clean_name) {
            continue;
        }
        let Some(mime_type) = raster_image_mime(&clean_name) else {
            continue;
        };
        let sz = entry.size();
        if sz == 0 || sz > max_bytes {
            continue;
        }
        candidates.push(CoverCandidate {
            raw_name,
            clean_name,
            mime_type,
            size: sz,
        });
    }
    if candidates.is_empty() {
        return Ok(None);
    }
    candidates.sort_by(|a, b| a.clean_name.cmp(&b.clean_name));
    let best = candidates
        .iter()
        .find(|c| c.size >= 4096)
        .unwrap_or(&candidates[0]);
    let entry = archive
        .by_name(&best.raw_name)
        .map_err(|err| CoreError::Render(format!("Failed to read PPTX cover: {err}")))?;
    let (bytes, _) = read_zip_file_counted(entry, &best.clean_name, max_bytes)?;
    if !matches_raster_magic(&bytes, best.mime_type) {
        return Ok(None);
    }
    Ok(Some(ScopedAsset {
        bytes,
        mime_type: best.mime_type,
    }))
}

#[allow(clippy::too_many_arguments)]
fn render_slide<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &PptxArchiveIndex,
    slide_path: &str,
    preloaded_bytes: Option<&[u8]>,
    slide_num: usize,
    total_slides: usize,
    book_hex: Option<&str>,
    search_mode: bool,
    active_section_idx: usize,
    paginated: bool,
    slide_path_to_num: &HashMap<String, usize>,
    budget: &mut PptxBudget,
    output_budget: &mut PptxOutputBudget,
    diagram_cache: &mut HashMap<String, Option<(String, String)>>,
) -> Result<(String, String, Option<String>, HashSet<String>), CoreError> {
    let owned_bytes;
    let bytes = match preloaded_bytes {
        Some(b) => b,
        None => {
            owned_bytes =
                read_zip_entry_bounded(archive, index, slide_path, MAX_PPTX_XML_BYTES, budget)?;
            &owned_bytes
        }
    };
    let (xml, _) = decode_text_bytes(bytes);
    let doc = parse_xml_strict(&xml, slide_path)?;

    let (slide_dir, slide_file) = match slide_path.rsplit_once('/') {
        Some((d, f)) => (d, f),
        None => ("ppt/slides", slide_path),
    };
    let rels_path = format!("{slide_dir}/_rels/{slide_file}.rels");
    let rels = read_slide_relationships(archive, index, &rels_path, slide_dir, budget);

    let mut ctx = SlideRenderCtx::new(
        book_hex,
        search_mode,
        active_section_idx,
        paginated,
        slide_path_to_num,
        rels,
    );

    if let Some(sp_tree) = doc.descendants().find(|n| tag_is(*n, "spTree")) {
        render_sp_tree(sp_tree, &mut ctx, 0);
        ctx.flush_list();
    }

    // Extract SmartArt text bullets when diagram relationships were encountered.
    let mut diagram_paths: Vec<String> = std::mem::take(&mut ctx.extra_diagrams)
        .into_iter()
        .collect();
    diagram_paths.sort();
    let mut diagram_output_bytes = 0usize;
    for d_path in diagram_paths {
        let entry = diagram_cache
            .entry(d_path.clone())
            .or_insert_with(|| extract_diagram_bullets(archive, index, &d_path, budget));
        if let Some((items_html, items_plain)) = entry {
            // The rendered items are cached per diagram but re-emitted for every slide that
            // references it, so charge the reused text on every occurrence.
            let bytes = items_html.len().saturating_add(items_plain.len());
            output_budget.charge(bytes, &d_path)?;
            diagram_output_bytes = diagram_output_bytes.saturating_add(bytes);
            ctx.body_html.push_str(items_html);
            ctx.body_plain.push_str(items_plain);
        }
    }

    let notes = ctx
        .rels
        .notes_slide
        .clone()
        .and_then(|notes_path| render_speaker_notes(archive, index, &notes_path, budget));

    let slide_title = ctx.title.clone();
    let heading_display = slide_title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(escape_html)
        .unwrap_or_else(|| format!("第 {slide_num} 页"));

    let line = ((slide_num - 1) % PPTX_SLIDES_PER_SECTION) + 1;
    let mut html = String::with_capacity(1024);
    let _ = write!(
        html,
        "<section id=\"pptx-slide-{slide_num}\" class=\"reed-pptx-slide\" data-sourcepos=\"{line}:1-{line}:1\">\n\
         <header class=\"reed-pptx-slide-header\">\n\
         <span class=\"reed-pptx-slide-num\">SLIDE {slide_num:02} / {total_slides:02}</span>\n\
         <h2 class=\"reed-pptx-slide-title\">{heading_display}</h2>\n\
         </header>\n\
         <div class=\"reed-pptx-slide-body\">\n"
    );
    if ctx.body_html.trim().is_empty() {
        html.push_str("<p class=\"pptx-empty-slide\">（此页无可提取文本或图片）</p>\n");
    } else {
        html.push_str(&ctx.body_html);
    }
    html.push_str("</div>\n");

    let mut plain = String::new();
    if let Some(t) = slide_title.as_deref() {
        plain.push_str(t);
        plain.push('\n');
    }
    plain.push_str(&ctx.body_plain);

    if let Some((notes_html, notes_plain)) = notes {
        let _ = writeln!(
            html,
            "<details class=\"reed-pptx-notes\"><summary>演讲者备注</summary><div class=\"reed-pptx-notes-body\">{notes_html}</div></details>"
        );
        plain.push_str(&notes_plain);
        plain.push('\n');
    }
    html.push_str("</section>\n");

    // Diagram text was charged on each reuse above; charge the rest of this slide's rendered
    // HTML and plain text so the whole pass has a hard output ceiling.
    let rest = html
        .len()
        .saturating_add(plain.len())
        .saturating_sub(diagram_output_bytes);
    output_budget.charge(rest, slide_path)?;

    Ok((html, plain, slide_title, ctx.allowed_asset_urls))
}

fn slide_render_progress(ctx: &SlideRenderCtx<'_>) -> usize {
    ctx.body_html
        .len()
        .saturating_add(ctx.body_plain.len())
        .saturating_add(ctx.pending_list.len())
        .saturating_add(usize::from(ctx.title.is_some()))
        .saturating_add(ctx.extra_diagrams.len())
        .saturating_add(ctx.diagram_refs)
        .saturating_add(ctx.allowed_asset_urls.len())
}

fn render_sp_tree(container: Node<'_, '_>, ctx: &mut SlideRenderCtx<'_>, depth: usize) {
    if depth >= MAX_PPTX_NESTING_DEPTH {
        return;
    }
    for child in container.children().filter(Node::is_element) {
        if tag_is(child, "sp") {
            render_shape(child, ctx);
        } else if tag_is(child, "pic") {
            ctx.flush_list();
            render_picture(child, ctx);
        } else if tag_is(child, "graphicFrame") {
            ctx.flush_list();
            render_graphic_frame(child, ctx);
        } else if tag_is(child, "grpSp") {
            render_sp_tree(child, ctx, depth + 1);
        } else if tag_is(child, "AlternateContent") {
            // Count every observable side effect (HTML, plain text, title, SmartArt refs, assets)
            // so a Choice that only emits search text or queues a diagram is not duplicated by
            // rendering the Fallback as well.
            let before = slide_render_progress(ctx);
            if let Some(choice) = child.children().find(|n| tag_is(*n, "Choice")) {
                render_sp_tree(choice, ctx, depth + 1);
            }
            if slide_render_progress(ctx) == before {
                if let Some(fallback) = child.children().find(|n| tag_is(*n, "Fallback")) {
                    render_sp_tree(fallback, ctx, depth + 1);
                }
            }
        }
    }
}

fn shape_placeholder_type<'a>(sp: Node<'a, '_>) -> Option<&'a str> {
    sp.children()
        .find(|n| tag_is(*n, "nvSpPr"))
        .and_then(|nv| nv.children().find(|n| tag_is(*n, "nvPr")))
        .and_then(|nv| nv.children().find(|n| tag_is(*n, "ph")))
        .and_then(|ph| attr_local(ph, "type"))
}

fn render_shape(sp: Node<'_, '_>, ctx: &mut SlideRenderCtx<'_>) {
    let ph_type = shape_placeholder_type(sp);
    if matches!(ph_type, Some("sldNum")) {
        return;
    }
    let Some(tx_body) = sp.children().find(|n| tag_is(*n, "txBody")) else {
        return;
    };

    let is_title = matches!(ph_type, Some("title" | "ctrTitle"));
    let is_subtitle = matches!(ph_type, Some("subTitle"));
    let default_bullet = matches!(ph_type, Some("body" | "obj"));

    if is_title && ctx.title.is_none() {
        let title_plain = extract_tx_body_plain(tx_body);
        let cleaned = flatten_single_line(&title_plain).trim().to_string();
        if !cleaned.is_empty() {
            ctx.title = Some(cleaned);
            return;
        }
    }

    for p in tx_body.children().filter(|n| tag_is(*n, "p")) {
        let p_pr = p.children().find(|n| tag_is(*n, "pPr"));
        let lvl = p_pr
            .and_then(|pr| attr_local(pr, "lvl"))
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(8);
        let has_bu_none = p_pr.is_some_and(|pr| pr.children().any(|n| tag_is(n, "buNone")));
        let has_bu_auto = p_pr.is_some_and(|pr| pr.children().any(|n| tag_is(n, "buAutoNum")));
        let has_bu_char = p_pr.is_some_and(|pr| {
            pr.children()
                .any(|n| tag_is(n, "buChar") || tag_is(n, "buBlip"))
        });

        let (para_html, para_plain) = render_paragraph_inlines(p, ctx);
        if para_html.trim().is_empty() {
            continue;
        }

        let is_list =
            !has_bu_none && (has_bu_auto || has_bu_char || (default_bullet && !is_subtitle));
        if is_list && !is_title && !is_subtitle {
            ctx.pending_list.push(SlideListItem {
                ordered: has_bu_auto,
                level: lvl,
                html: para_html,
                plain: para_plain,
            });
        } else {
            ctx.flush_list();
            if is_subtitle {
                let _ = writeln!(ctx.body_html, "<p class=\"pptx-subtitle\">{para_html}</p>");
            } else {
                let _ = writeln!(ctx.body_html, "<p>{para_html}</p>");
            }
            ctx.body_plain.push_str(para_plain.trim());
            ctx.body_plain.push('\n');
        }
    }
    ctx.flush_list();
}

fn render_paragraph_inlines(p: Node<'_, '_>, ctx: &SlideRenderCtx<'_>) -> (String, String) {
    let mut html = String::new();
    let mut plain = String::new();

    for child in p.children().filter(Node::is_element) {
        if tag_is(child, "r") || tag_is(child, "fld") {
            let r_pr = child.children().find(|n| tag_is(*n, "rPr"));
            let text = child
                .children()
                .find(|n| tag_is(*n, "t"))
                .and_then(|n| n.text())
                .unwrap_or("");
            if text.is_empty() {
                continue;
            }
            let bold = flag_enabled(r_pr, "b");
            let italic = flag_enabled(r_pr, "i");
            let underline = r_pr
                .and_then(|pr| attr_local(pr, "u"))
                .is_some_and(|v| !v.eq_ignore_ascii_case("none"));
            let strike = r_pr
                .and_then(|pr| attr_local(pr, "strike"))
                .is_some_and(|v| !v.eq_ignore_ascii_case("noStrike"));
            let baseline = r_pr
                .and_then(|pr| attr_local(pr, "baseline"))
                .and_then(|v| v.parse::<i32>().ok())
                .unwrap_or(0);

            let href = r_pr
                .and_then(|pr| pr.children().find(|n| tag_is(*n, "hlinkClick")))
                .and_then(|hl| attr_rel_id(hl))
                .and_then(|rid| resolve_slide_hyperlink(rid, ctx));

            let mut seg = if href.is_some() {
                escape_html(text)
            } else {
                escape_html_with_links(text)
            };
            if bold {
                seg = format!("<strong>{seg}</strong>");
            }
            if italic {
                seg = format!("<em>{seg}</em>");
            }
            if underline {
                seg = format!("<u>{seg}</u>");
            }
            if strike {
                seg = format!("<s>{seg}</s>");
            }
            if baseline > 0 {
                seg = format!("<sup>{seg}</sup>");
            } else if baseline < 0 {
                seg = format!("<sub>{seg}</sub>");
            }
            if let Some(url) = href {
                seg = format!("<a href=\"{}\">{seg}</a>", escape_html(&url));
            }
            html.push_str(&seg);
            plain.push_str(text);
        } else if tag_is(child, "br") {
            html.push_str("<br>");
            plain.push(' ');
        }
    }

    (html, plain)
}

fn resolve_slide_hyperlink(rid: &str, ctx: &SlideRenderCtx<'_>) -> Option<String> {
    if let Some(url) = ctx.rels.links.get(rid) {
        return Some(url.clone());
    }
    if let Some(target_slide) = ctx.rels.slide_targets.get(rid) {
        let key = normalize_zip_path(target_slide).to_ascii_lowercase();
        if let Some(&target_num) = ctx.slide_path_to_num.get(&key) {
            let target_sec = (target_num - 1) / PPTX_SLIDES_PER_SECTION;
            if ctx.paginated && target_sec != ctx.active_section_idx {
                return Some(format!(
                    "#reed-epub-sec:{target_sec}:pptx-slide-{target_num}"
                ));
            }
            return Some(format!("#pptx-slide-{target_num}"));
        }
    }
    None
}

fn render_picture(pic: Node<'_, '_>, ctx: &mut SlideRenderCtx<'_>) {
    let rel_id = pic
        .descendants()
        .find(|n| tag_is(*n, "blip"))
        .and_then(|n| attr_local(n, "embed"));
    let Some(rid) = rel_id else {
        return;
    };
    let Some(media_path) = ctx.rels.images.get(rid) else {
        return;
    };
    let alt = pic
        .descendants()
        .find(|n| tag_is(*n, "cNvPr"))
        .and_then(|n| attr_local(n, "descr").or_else(|| attr_local(n, "name")))
        .unwrap_or("")
        .to_string();

    if ctx.search_mode {
        if !alt.is_empty() {
            ctx.body_plain.push_str(&alt);
            ctx.body_plain.push('\n');
        }
        return;
    }

    let Some(book_hex) = ctx.book_hex else {
        return;
    };
    let url = book_asset_url(book_hex, media_path);
    ctx.allowed_asset_urls.insert(url.clone());
    let _ = writeln!(
        ctx.body_html,
        "<figure class=\"pptx-figure\"><img src=\"{}\" alt=\"{}\"></figure>",
        escape_html(&url),
        escape_html(&alt)
    );
    if !alt.is_empty() {
        ctx.body_plain.push_str(&alt);
        ctx.body_plain.push('\n');
    }
}

fn render_graphic_frame(frame: Node<'_, '_>, ctx: &mut SlideRenderCtx<'_>) {
    if let Some(tbl) = frame.descendants().find(|n| tag_is(*n, "tbl")) {
        render_table(tbl, ctx);
        return;
    }
    if let Some(rel_ids) = frame.descendants().find(|n| tag_is(*n, "relIds")) {
        if let Some(dm_rid) = attr_local(rel_ids, "dm") {
            if let Some(diag_path) = ctx.rels.diagrams.get(dm_rid) {
                ctx.diagram_refs = ctx.diagram_refs.saturating_add(1);
                if ctx.extra_diagrams.contains(diag_path)
                    || ctx.extra_diagrams.len() < MAX_PPTX_DIAGRAMS_PER_SLIDE
                {
                    ctx.extra_diagrams.insert(diag_path.clone());
                }
            }
        }
    }
}

fn render_table(tbl: Node<'_, '_>, ctx: &mut SlideRenderCtx<'_>) {
    let first_row_is_header = tbl
        .children()
        .find(|n| tag_is(*n, "tblPr"))
        .and_then(|pr| attr_local(pr, "firstRow"))
        .is_none_or(|v| v != "0" && !v.eq_ignore_ascii_case("false"));

    struct CellInfo {
        html: String,
        plain: String,
        colspan: usize,
        rowspan: usize,
        skip: bool,
    }

    let mut rows: Vec<Vec<CellInfo>> = Vec::new();
    for tr in tbl.children().filter(|n| tag_is(*n, "tr")) {
        let mut cells = Vec::new();
        for tc in tr.children().filter(|n| tag_is(*n, "tc")) {
            let h_merge = attr_local(tc, "hMerge")
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            let v_merge = attr_local(tc, "vMerge")
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            let colspan = attr_local(tc, "gridSpan")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, MAX_TABLE_SPAN);
            let rowspan = attr_local(tc, "rowSpan")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, MAX_TABLE_SPAN);

            let mut c_html = String::new();
            let mut c_plain = String::new();
            if let Some(tx_body) = tc.children().find(|n| tag_is(*n, "txBody")) {
                let mut p_idx = 0usize;
                for p in tx_body.children().filter(|n| tag_is(*n, "p")) {
                    let (ph, pp) = render_paragraph_inlines(p, ctx);
                    if ph.trim().is_empty() {
                        continue;
                    }
                    if p_idx > 0 {
                        c_html.push_str("<br>");
                        c_plain.push(' ');
                    }
                    c_html.push_str(&ph);
                    c_plain.push_str(pp.trim());
                    p_idx += 1;
                }
            }
            cells.push(CellInfo {
                html: c_html,
                plain: c_plain,
                colspan,
                rowspan,
                skip: h_merge || v_merge,
            });
        }
        if !cells.is_empty() {
            rows.push(cells);
        }
    }

    if rows.is_empty() {
        return;
    }

    // A rowspan on the first row would have to span across the thead/tbody boundary, which HTML
    // tables do not allow; keep the whole table in one tbody in that case.
    let first_row_spans_down = rows[0].iter().any(|c| !c.skip && c.rowspan > 1);
    let use_thead = first_row_is_header && rows.len() > 1 && !first_row_spans_down;
    ctx.body_html
        .push_str("<div class=\"reed-pptx-table-wrap\"><table>\n");
    for (r_idx, cells) in rows.iter().enumerate() {
        let in_head = use_thead && r_idx == 0;
        if in_head {
            ctx.body_html.push_str("<thead>\n");
        } else if (use_thead && r_idx == 1) || (!use_thead && r_idx == 0) {
            ctx.body_html.push_str("<tbody>\n");
        }
        let tag = if in_head { "th" } else { "td" };
        ctx.body_html.push_str("<tr>");
        let mut first_plain = true;
        for cell in cells {
            if cell.skip {
                continue;
            }
            let _ = write!(ctx.body_html, "<{tag}");
            if cell.colspan > 1 {
                let _ = write!(ctx.body_html, " colspan=\"{}\"", cell.colspan);
            }
            if cell.rowspan > 1 {
                let _ = write!(ctx.body_html, " rowspan=\"{}\"", cell.rowspan);
            }
            let _ = write!(ctx.body_html, ">{}</{tag}>", cell.html);
            if !cell.plain.is_empty() {
                if !first_plain {
                    ctx.body_plain.push('\t');
                }
                ctx.body_plain.push_str(&cell.plain);
                first_plain = false;
            }
        }
        ctx.body_html.push_str("</tr>\n");
        ctx.body_plain.push('\n');
        if in_head {
            ctx.body_html.push_str("</thead>\n");
        }
    }
    ctx.body_html.push_str("</tbody>\n</table></div>\n");
}

fn extract_diagram_bullets<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &PptxArchiveIndex,
    diagram_path: &str,
    budget: &mut PptxBudget,
) -> Option<(String, String)> {
    let bytes =
        read_zip_entry_bounded(archive, index, diagram_path, 4 * 1024 * 1024, budget).ok()?;
    let (xml, _) = decode_text_bytes(&bytes);
    let doc = parse_xml_strict(&xml, diagram_path).ok()?;
    let mut items = Vec::new();
    for p in doc.descendants().filter(|n| tag_is(*n, "p")) {
        let mut txt = String::new();
        for t in p.descendants().filter(|n| tag_is(*n, "t")) {
            if let Some(s) = t.text() {
                txt.push_str(s);
            }
        }
        let cleaned = flatten_single_line(&txt).trim().to_string();
        if !cleaned.is_empty() {
            items.push(cleaned);
        }
    }
    if items.is_empty() {
        return None;
    }
    let mut html = String::from("<ul class=\"pptx-diagram-list\">\n");
    let mut plain = String::new();
    for item in items {
        let _ = writeln!(html, "<li>{}</li>", escape_html_with_links(&item));
        plain.push_str(&item);
        plain.push('\n');
    }
    html.push_str("</ul>\n");
    Some((html, plain))
}

fn render_speaker_notes<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &PptxArchiveIndex,
    notes_path: &str,
    budget: &mut PptxBudget,
) -> Option<(String, String)> {
    let bytes = read_zip_entry_bounded(archive, index, notes_path, 2 * 1024 * 1024, budget).ok()?;
    let (xml, _) = decode_text_bytes(&bytes);
    let doc = parse_xml_strict(&xml, notes_path).ok()?;

    let mut html = String::new();
    let mut plain = String::new();
    for sp in doc.descendants().filter(|n| tag_is(*n, "sp")) {
        let ph = shape_placeholder_type(sp);
        if matches!(ph, Some("sldImg" | "sldNum" | "dt" | "ftr" | "hdr")) {
            continue;
        }
        let Some(tx_body) = sp.children().find(|n| tag_is(*n, "txBody")) else {
            continue;
        };
        for p in tx_body.children().filter(|n| tag_is(*n, "p")) {
            let mut txt = String::new();
            for r in p
                .children()
                .filter(|n| tag_is(*n, "r") || tag_is(*n, "fld"))
            {
                if let Some(t) = r
                    .children()
                    .find(|n| tag_is(*n, "t"))
                    .and_then(|n| n.text())
                {
                    txt.push_str(t);
                }
            }
            let cleaned = flatten_single_line(&txt).trim().to_string();
            if cleaned.is_empty() {
                continue;
            }
            let _ = writeln!(html, "<p>{}</p>", escape_html_with_links(&cleaned));
            plain.push_str(&cleaned);
            plain.push('\n');
        }
    }
    if html.is_empty() {
        None
    } else {
        Some((html, plain))
    }
}

fn probe_slide_title<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &PptxArchiveIndex,
    slide_path: &str,
    budget: &mut PptxBudget,
) -> Option<String> {
    let bytes =
        read_zip_entry_bounded(archive, index, slide_path, MAX_PPTX_XML_BYTES, budget).ok()?;
    let (xml, _) = decode_text_bytes(&bytes);
    let doc = parse_xml_strict(&xml, slide_path).ok()?;
    for sp in doc.descendants().filter(|n| tag_is(*n, "sp")) {
        if matches!(shape_placeholder_type(sp), Some("title" | "ctrTitle")) {
            if let Some(tx_body) = sp.children().find(|n| tag_is(*n, "txBody")) {
                let raw = extract_tx_body_plain(tx_body);
                let cleaned = flatten_single_line(&raw).trim().to_string();
                if !cleaned.is_empty() {
                    return Some(cleaned);
                }
            }
        }
    }
    None
}

fn extract_tx_body_plain(tx_body: Node<'_, '_>) -> String {
    let mut out = String::new();
    for (p_idx, p) in tx_body.children().filter(|n| tag_is(*n, "p")).enumerate() {
        if p_idx > 0 {
            out.push(' ');
        }
        for child in p.children().filter(Node::is_element) {
            if tag_is(child, "r") || tag_is(child, "fld") {
                if let Some(t) = child
                    .children()
                    .find(|n| tag_is(*n, "t"))
                    .and_then(|n| n.text())
                {
                    out.push_str(t);
                }
            } else if tag_is(child, "br") {
                out.push(' ');
            }
        }
    }
    out
}

fn read_core_metadata<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &PptxArchiveIndex,
    budget: &mut PptxBudget,
) -> (Option<String>, Option<String>) {
    let Ok(bytes) = read_zip_entry_bounded(archive, index, "docProps/core.xml", 512 * 1024, budget)
    else {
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

fn read_presentation_slides<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &PptxArchiveIndex,
    budget: &mut PptxBudget,
) -> Result<Vec<String>, CoreError> {
    let pres_bytes = match read_zip_entry_bounded(
        archive,
        index,
        "ppt/presentation.xml",
        MAX_PPTX_XML_BYTES,
        budget,
    ) {
        Ok(bytes) => bytes,
        Err(CoreError::NotFound(_)) => return Ok(fallback_slide_list(archive)),
        Err(err) => return Err(err),
    };
    let (pres_xml, _) = decode_text_bytes(&pres_bytes);
    let pres_doc = parse_xml_strict(&pres_xml, "ppt/presentation.xml")?;

    let mut rel_targets: HashMap<String, String> = HashMap::new();
    if let Ok(rels_bytes) = read_zip_entry_bounded(
        archive,
        index,
        "ppt/_rels/presentation.xml.rels",
        2 * 1024 * 1024,
        budget,
    ) {
        let (rels_xml, _) = decode_text_bytes(&rels_bytes);
        if let Ok(rels_doc) = parse_xml_strict(&rels_xml, "ppt/_rels/presentation.xml.rels") {
            for rel in rels_doc
                .descendants()
                .filter(|n| tag_is(*n, "Relationship"))
            {
                let Some(id) = attr_local(rel, "Id").filter(|s| !s.is_empty()) else {
                    continue;
                };
                let Some(raw_target) = attr_local(rel, "Target").filter(|s| !s.is_empty()) else {
                    continue;
                };
                let rel_type = attr_local(rel, "Type").unwrap_or("").to_ascii_lowercase();
                if !rel_type.ends_with("/slide") {
                    continue;
                }
                let is_external = attr_local(rel, "TargetMode")
                    .is_some_and(|m| m.eq_ignore_ascii_case("external"));
                if is_external {
                    continue;
                }
                let resolved = resolve_zip_relative("ppt", raw_target);
                rel_targets.insert(id.to_string(), resolved);
            }
        }
    }

    let Some(sld_list) = pres_doc.descendants().find(|n| tag_is(*n, "sldIdLst")) else {
        return Ok(fallback_slide_list(archive));
    };
    let mut slides = Vec::new();
    for sld_id in sld_list.children().filter(|n| tag_is(*n, "sldId")) {
        let Some(rid) = attr_rel_id(sld_id) else {
            continue;
        };
        if let Some(target) = rel_targets.get(rid) {
            let clean_target = normalize_zip_path(target);
            if clean_target.to_ascii_lowercase().starts_with("ppt/slides/") {
                if let Some((actual_target, _)) = index.resolve_actual(&clean_target) {
                    slides.push(actual_target);
                }
            }
        }
        if slides.len() >= MAX_PPTX_SLIDES {
            break;
        }
    }
    Ok(slides)
}

fn fallback_slide_list<R: Read + std::io::Seek>(archive: &ZipArchive<R>) -> Vec<String> {
    let mut found: Vec<(usize, String)> = Vec::new();
    for raw in archive.file_names() {
        let norm = normalize_zip_path(raw);
        let lower = norm.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("ppt/slides/slide") {
            if let Some(num_str) = rest.strip_suffix(".xml") {
                if let Ok(num) = num_str.parse::<usize>() {
                    found.push((num, norm));
                }
            }
        }
    }
    found.sort_by_key(|(num, _)| *num);
    found
        .into_iter()
        .take(MAX_PPTX_SLIDES)
        .map(|(_, p)| p)
        .collect()
}

fn read_slide_relationships<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &PptxArchiveIndex,
    rels_path: &str,
    slide_dir: &str,
    budget: &mut PptxBudget,
) -> SlideRelationships {
    let mut out = SlideRelationships::default();
    let Ok(bytes) = read_zip_entry_bounded(archive, index, rels_path, 2 * 1024 * 1024, budget)
    else {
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
        let Some(raw_target) = attr_local(rel, "Target").filter(|s| !s.is_empty()) else {
            continue;
        };
        let rel_type = attr_local(rel, "Type").unwrap_or("").to_ascii_lowercase();
        let is_external =
            attr_local(rel, "TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("external"));

        if is_external {
            let trimmed = raw_target.trim();
            if is_allowed_external_href(trimmed) {
                out.links.insert(id.to_string(), trimmed.to_string());
            }
            continue;
        }

        let resolved = resolve_zip_relative(slide_dir, raw_target);
        if rel_type.ends_with("/image") {
            if is_safe_pptx_media_path(&resolved) && raster_image_mime(&resolved).is_some() {
                out.images.insert(id.to_string(), resolved);
            }
        } else if rel_type.ends_with("/notesslide") {
            if out.notes_slide.is_none() {
                out.notes_slide = Some(resolved);
            }
        } else if rel_type.ends_with("/slide") {
            out.slide_targets.insert(id.to_string(), resolved);
        } else if rel_type.ends_with("/diagramdata") {
            out.diagrams.insert(id.to_string(), resolved);
        }
    }
    out
}

fn sanitize_pptx_html(raw_html: &str, allowed_asset_urls: &HashSet<String>) -> String {
    let allowed_imgs = allowed_asset_urls.clone();
    let mut builder = Builder::default();
    builder
        .add_tags([
            "section",
            "header",
            "div",
            "span",
            "u",
            "s",
            "sub",
            "sup",
            "figure",
            "figcaption",
            "details",
            "summary",
            "hr",
            "br",
        ])
        .add_generic_attributes(["id", "data-sourcepos"])
        .add_tag_attributes("a", ["href", "aria-label"])
        .add_tag_attributes("img", ["src", "alt", "width", "height"])
        .add_tag_attributes("td", ["colspan", "rowspan"])
        .add_tag_attributes("th", ["colspan", "rowspan"])
        .add_allowed_classes(
            "div",
            [
                "pptx-section-anchor",
                "reed-pptx-slide-body",
                "reed-pptx-table-wrap",
                "reed-pptx-notes-body",
            ],
        )
        .add_allowed_classes("section", ["reed-pptx-slide"])
        .add_allowed_classes("header", ["reed-pptx-slide-header"])
        .add_allowed_classes("span", ["reed-pptx-slide-num"])
        .add_allowed_classes("h2", ["reed-pptx-slide-title"])
        .add_allowed_classes("p", ["pptx-book-meta", "pptx-subtitle", "pptx-empty-slide"])
        .add_allowed_classes("figure", ["pptx-figure"])
        .add_allowed_classes("ul", ["pptx-diagram-list"])
        .add_allowed_classes("details", ["reed-pptx-notes"])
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

fn raster_image_mime(path: &str) -> Option<&'static str> {
    let mime = image_mime_for_path(Path::new(path))?;
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp" | "image/avif"
    )
    .then_some(mime)
}

fn matches_raster_magic(bytes: &[u8], mime: &str) -> bool {
    match mime {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        "image/gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "image/webp" => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        "image/bmp" => bytes.starts_with(b"BM"),
        "image/avif" => is_avif_ftyp(bytes),
        _ => false,
    }
}

/// Validate an AVIF/AVIS ISO BMFF `ftyp` box instead of trusting the file extension.
fn is_avif_ftyp(bytes: &[u8]) -> bool {
    if bytes.len() < 16 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    let declared = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let (box_len, payload_start) = match declared {
        0 => (bytes.len(), 8usize),
        1 => {
            if bytes.len() < 24 {
                return false;
            }
            let size = u64::from_be_bytes([
                bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14],
                bytes[15],
            ]);
            let Ok(size) = usize::try_from(size) else {
                return false;
            };
            (size, 16usize)
        }
        size => (size as usize, 8usize),
    };
    let brands_start = payload_start + 8; // major brand + minor version precede compatible brands
    if box_len < brands_start || box_len > bytes.len() || (box_len - brands_start) % 4 != 0 {
        return false;
    }
    let brand_is_avif = |brand: &[u8]| brand == b"avif" || brand == b"avis";
    if brand_is_avif(&bytes[payload_start..payload_start + 4]) {
        return true;
    }
    let mut offset = brands_start;
    while offset + 4 <= box_len {
        if brand_is_avif(&bytes[offset..offset + 4]) {
            return true;
        }
        offset += 4;
    }
    false
}

fn flag_enabled(r_pr: Option<Node<'_, '_>>, name: &str) -> bool {
    r_pr.and_then(|pr| attr_local(pr, name))
        .is_some_and(|v| !matches!(v, "0" | "false" | "off" | "none"))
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

fn tag_is(node: Node<'_, '_>, local_name: &str) -> bool {
    node.is_element() && node.tag_name().name().eq_ignore_ascii_case(local_name)
}

fn attr_local<'a>(node: Node<'a, '_>, local_name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attr| attr.name().eq_ignore_ascii_case(local_name))
        .map(|attr| attr.value())
}

/// Read an OOXML relationship id (`r:id`), preferring attributes in a relationships namespace
/// (transitional or strict) over an unqualified `id` such as `<p:sldId id="256" r:id="rId1"/>`.
fn attr_rel_id<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    for attr in node.attributes() {
        if !attr.name().eq_ignore_ascii_case("id") {
            continue;
        }
        if let Some(ns) = attr.namespace() {
            if ns.to_ascii_lowercase().ends_with("/relationships") {
                return Some(attr.value());
            }
        }
    }
    None
}

fn parse_xml_strict<'a>(xml: &'a str, label: &str) -> Result<Document<'a>, CoreError> {
    let clean = xml.strip_prefix('\u{feff}').unwrap_or(xml).trim_start();
    crate::epub::check_xml_nesting_depth(clean, MAX_PPTX_XML_DEPTH, MAX_PPTX_XML_NODES, label)?;
    Document::parse_with_options(
        clean,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_PPTX_XML_NODES,
        },
    )
    .map_err(|err| CoreError::Render(format!("解析 PPTX XML（{label}）失败：{err}")))
}

fn normalize_zip_path(raw: &str) -> String {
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

fn resolve_zip_relative(base_dir: &str, raw_target: &str) -> String {
    let replaced = raw_target.replace('\\', "/");
    if replaced.starts_with('/') {
        return normalize_zip_path(replaced.trim_start_matches('/'));
    }
    if base_dir.is_empty() {
        normalize_zip_path(&replaced)
    } else {
        normalize_zip_path(&format!("{base_dir}/{replaced}"))
    }
}

fn is_safe_pptx_media_path(normalized: &str) -> bool {
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.starts_with('\\')
        || normalized.split('/').any(|s| s == ".." || s.is_empty())
    {
        return false;
    }
    normalized
        .as_bytes()
        .get(..10)
        .is_some_and(|head| head.eq_ignore_ascii_case(b"ppt/media/"))
}

fn read_zip_entry_bounded<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &PptxArchiveIndex,
    entry_path: &str,
    max_bytes: u64,
    budget: &mut PptxBudget,
) -> Result<Vec<u8>, CoreError> {
    let effective_cap = max_bytes.min(budget.remaining());
    let (bytes, read_n) = read_zip_entry_counted(archive, index, entry_path, effective_cap)?;
    budget.charge(read_n, entry_path)?;
    Ok(bytes)
}

fn read_zip_entry_counted<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &PptxArchiveIndex,
    entry_path: &str,
    max_bytes: u64,
) -> Result<(Vec<u8>, u64), CoreError> {
    let Some((norm, actual)) = index.resolve_actual(entry_path) else {
        return Err(CoreError::NotFound(entry_path.to_string()));
    };
    let entry = archive
        .by_name(&actual)
        .map_err(|err| CoreError::Render(format!("Failed to open PPTX entry `{norm}`: {err}")))?;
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

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = fs::File::create(path).unwrap();
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in entries {
            writer.start_file(*name, opts).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn parses_slides_titles_bullets_tables_images_links_and_notes() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("deck.pptx");

        let pres = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:sldIdLst>
                <p:sldId id="256" r:id="rId1"/>
                <p:sldId id="257" r:id="rId2"/>
            </p:sldIdLst>
        </p:presentation>"#;
        let pres_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
            <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
        </Relationships>"#;
        let slide1 = r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:cSld><p:spTree>
                <p:sp>
                    <p:nvSpPr><p:cNvPr id="1" name="Title"/><p:nvPr><p:ph type="ctrTitle"/></p:nvPr></p:nvSpPr>
                    <p:txBody><a:p><a:r><a:t>留白 Reed 演示</a:t></a:r></a:p></p:txBody>
                </p:sp>
                <p:sp>
                    <p:nvSpPr><p:cNvPr id="2" name="Body"/><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr>
                    <p:txBody>
                        <a:p><a:pPr lvl="0"/><a:r><a:rPr b="1"/><a:t>核心亮点</a:t></a:r></a:p>
                        <a:p><a:pPr lvl="1"/><a:r><a:rPr><a:hlinkClick r:id="hl1"/></a:rPr><a:t>GitHub 仓库</a:t></a:r></a:p>
                        <a:p><a:pPr lvl="1"/><a:r><a:rPr><a:hlinkClick r:id="sl2"/></a:rPr><a:t>跳转第二页</a:t></a:r></a:p>
                        <a:p><a:pPr lvl="1"/><a:r><a:rPr><a:hlinkClick r:id="bad"/></a:rPr><a:t>危险链接</a:t></a:r></a:p>
                    </p:txBody>
                </p:sp>
                <p:pic>
                    <p:nvPicPr><p:cNvPr id="3" name="Logo" descr="封面图"/></p:nvPicPr>
                    <p:blipFill><a:blip r:embed="img1"/></p:blipFill>
                </p:pic>
            </p:spTree></p:cSld>
        </p:sld>"#.as_bytes();
        let slide1_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="hl1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://github.com/LORdDuk/reed" TargetMode="External"/>
            <Relationship Id="sl2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slide2.xml"/>
            <Relationship Id="bad" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="javascript:alert(1)" TargetMode="External"/>
            <Relationship Id="img1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/cover.png"/>
            <Relationship Id="n1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide1.xml"/>
        </Relationships>"#;
        let notes1 = r#"<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
            <p:cSld><p:spTree>
                <p:sp>
                    <p:nvSpPr><p:cNvPr id="1" name="Notes"/><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr>
                    <p:txBody><a:p><a:r><a:t>记得介绍离线词典</a:t></a:r></a:p></p:txBody>
                </p:sp>
            </p:spTree></p:cSld>
        </p:notes>"#.as_bytes();
        let slide2 = r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
            <p:cSld><p:spTree>
                <p:sp>
                    <p:nvSpPr><p:cNvPr id="1" name="Title"/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
                    <p:txBody><a:p><a:r><a:t>版本对比</a:t></a:r></a:p></p:txBody>
                </p:sp>
                <p:graphicFrame><a:graphic><a:graphicData>
                    <a:tbl>
                        <a:tblPr firstRow="1"/>
                        <a:tr><a:tc><a:txBody><a:p><a:r><a:t>格式</a:t></a:r></a:p></a:txBody></a:tc><a:tc><a:txBody><a:p><a:r><a:t>状态</a:t></a:r></a:p></a:txBody></a:tc></a:tr>
                        <a:tr><a:tc><a:txBody><a:p><a:r><a:t>XLSX</a:t></a:r></a:p></a:txBody></a:tc><a:tc><a:txBody><a:p><a:r><a:t>已支持</a:t></a:r></a:p></a:txBody></a:tc></a:tr>
                    </a:tbl>
                </a:graphicData></a:graphic></p:graphicFrame>
            </p:spTree></p:cSld>
        </p:sld>"#.as_bytes();
        let png = b"\x89PNG\r\n\x1a\nPPTXTESTDATA";

        write_zip(
            &path,
            &[
                ("ppt/presentation.xml", pres),
                ("ppt/_rels/presentation.xml.rels", pres_rels),
                ("ppt/slides/slide1.xml", slide1),
                ("ppt/slides/_rels/slide1.xml.rels", slide1_rels),
                ("ppt/notesSlides/notesSlide1.xml", notes1),
                ("ppt/slides/slide2.xml", slide2),
                ("ppt/media/cover.png", png),
            ],
        );
        let path = crate::workspace::canonical_display_path(&path);
        let asset_root = crate::workspace::canonical_display_path(temp.path());

        let doc = parse_pptx_file(&path, None, Some(&asset_root)).unwrap();
        assert_eq!(doc.format, DocumentFormat::Pptx);
        assert_eq!(doc.toc.len(), 2);
        assert_eq!(doc.toc[0].title, "1. 留白 Reed 演示");
        assert!(doc.html.contains("SLIDE 01 / 02"));
        assert!(doc.html.contains("<strong>核心亮点</strong>"));
        assert!(doc
            .html
            .contains("<a href=\"https://github.com/LORdDuk/reed\">GitHub 仓库</a>"));
        assert!(doc
            .html
            .contains("<a href=\"#pptx-slide-2\">跳转第二页</a>"));
        assert!(!doc.html.contains("javascript:"));
        assert!(doc.html.contains("bookasset"));
        assert!(doc.html.contains("ppt/media/cover.png"));
        assert!(doc.html.contains("reed-pptx-notes"));
        assert!(doc.html.contains("记得介绍离线词典"));
        assert!(doc.html.contains("<th>格式</th><th>状态</th>"));

        let cover = extract_pptx_cover_image(&path, 1024).unwrap().unwrap();
        assert_eq!(cover.mime_type, "image/png");
        assert!(cover.bytes.starts_with(b"\x89PNG"));

        let (_, search_sections, _) = extract_pptx_searchable_sections(&path, &|| false).unwrap();
        assert_eq!(search_sections.len(), 1);
        assert!(search_sections[0].text.contains("离线词典"));
        assert!(search_sections[0].text.contains("XLSX"));
    }

    #[test]
    fn blocks_svg_and_path_traversal_on_pptx_media_and_rejects_dtd() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("sec.pptx");
        write_zip(
            &path,
            &[
                ("ppt/media/evil.svg", b"<svg/>"),
                ("ppt/media/ok.png", b"\x89PNG\r\n\x1a\nOK"),
                ("ppt/slides/slide1.xml", b"<!DOCTYPE x><p:sld/>"),
            ],
        );
        let path = crate::workspace::canonical_display_path(&path);

        assert!(read_pptx_archive_asset_with_limit(&path, "ppt/media/evil.svg", 1024).is_err());
        assert!(read_pptx_archive_asset_with_limit(&path, "ppt/slides/slide1.xml", 1024).is_err());
        assert!(read_pptx_archive_asset_with_limit(&path, "../secret.png", 1024).is_err());
        let ok = read_pptx_archive_asset_with_limit(&path, "ppt/media/ok.png", 1024).unwrap();
        assert_eq!(ok.mime_type, "image/png");

        assert!(parse_pptx_file(&path, None, None).is_err());
    }

    #[test]
    fn slide_order_follows_relationship_ids_not_numeric_ids() {
        let doc = Document::parse(
            r#"<p:sldId xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships" id="256" r:id="rId2"/>"#,
        )
        .unwrap();
        assert_eq!(attr_rel_id(doc.root_element()), Some("rId2"));

        let temp = TempDir::new().unwrap();
        let path = temp.path().join("order.pptx");
        let pres = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:sldIdLst>
                <p:sldId id="256" r:id="rId2"/>
                <p:sldId id="257" r:id="rId1"/>
            </p:sldIdLst>
        </p:presentation>"#;
        let pres_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
            <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
        </Relationships>"#;
        let make_slide = |title: &str| {
            format!(
                r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id="1" name="Title"/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
            )
        };
        let slide1 = make_slide("FileOne");
        let slide2 = make_slide("FileTwo");
        write_zip(
            &path,
            &[
                ("ppt/presentation.xml", pres),
                ("ppt/_rels/presentation.xml.rels", pres_rels),
                ("ppt/slides/slide1.xml", slide1.as_bytes()),
                ("ppt/slides/slide2.xml", slide2.as_bytes()),
            ],
        );
        let doc = parse_pptx_file(&path, None, None).expect("reordered deck parses");
        assert_eq!(doc.toc.len(), 2);
        assert_eq!(doc.toc[0].title, "1. FileTwo");
        assert_eq!(doc.toc[1].title, "2. FileOne");
        let two = doc
            .html
            .find("FileTwo")
            .expect("second slide title rendered");
        let one = doc
            .html
            .find("FileOne")
            .expect("first slide title rendered");
        assert!(
            two < one,
            "presentation.xml.rels order must win: {}",
            doc.html
        );
        assert!(doc.html.contains("SLIDE 01 / 02"));
    }

    #[test]
    fn pptx_search_lines_match_rendered_slide_sourcepos_across_sections() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("aligned.pptx");
        let mut pres = String::from(
            r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst>"#,
        );
        let mut rels = String::from(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        );
        let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
        for i in 1..=22 {
            pres.push_str(&format!(r#"<p:sldId id="{}" r:id="rId{i}"/>"#, 255 + i));
            rels.push_str(&format!(
                r#"<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{i}.xml"/>"#
            ));
            let slide = format!(
                r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree>
                <p:sp><p:nvSpPr><p:cNvPr id="1" name="Title"/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>SlideTitle{i:02}</a:t></a:r></a:p></p:txBody></p:sp>
                <p:sp><p:nvSpPr><p:cNvPr id="2" name="Body"/><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>BodyLine{i:02}</a:t></a:r></a:p><a:p><a:r><a:t>SecondLine{i:02}</a:t></a:r></a:p></p:txBody></p:sp>
                </p:spTree></p:cSld></p:sld>"#
            );
            entries.push((format!("ppt/slides/slide{i}.xml"), slide.into_bytes()));
        }
        pres.push_str("</p:sldIdLst></p:presentation>");
        rels.push_str("</Relationships>");
        entries.push(("ppt/presentation.xml".to_string(), pres.into_bytes()));
        entries.push((
            "ppt/_rels/presentation.xml.rels".to_string(),
            rels.into_bytes(),
        ));
        let refs: Vec<(&str, &[u8])> = entries
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        write_zip(&path, &refs);

        let doc0 = parse_pptx_file(&path, Some(0), None).expect("deck section 0 parses");
        let doc1 = parse_pptx_file(&path, Some(1), None).expect("deck section 1 parses");
        let (_, search_sections, _) = extract_pptx_searchable_sections(&path, &|| false).unwrap();
        assert_eq!(search_sections.len(), 2);
        for i in 1..=22usize {
            let sec_idx = (i - 1) / PPTX_SLIDES_PER_SECTION;
            let expected_line = (i - 1) % PPTX_SLIDES_PER_SECTION + 1;
            let sec = &search_sections[sec_idx];
            let rel_idx = sec
                .text
                .split('\n')
                .position(|line| line.contains(&format!("BodyLine{i:02}")))
                .unwrap_or_else(|| panic!("BodyLine{i:02} missing from search text"));
            let search_line = sec.start_line + rel_idx;
            assert_eq!(search_line, expected_line, "search line for slide {i}");

            let html = if sec_idx == 0 { &doc0.html } else { &doc1.html };
            let marker = format!("id=\"pptx-slide-{i}\"");
            let pos = html
                .find(&marker)
                .unwrap_or_else(|| panic!("slide {i} missing"));
            let tag_end = html[pos..].find('>').unwrap();
            let tag = &html[pos..pos + tag_end];
            assert!(
                tag.contains(&format!(
                    "data-sourcepos=\"{expected_line}:1-{expected_line}:1\""
                )),
                "slide {i} rendered tag should match search line: {tag}"
            );
        }
        // Every slide keeps its own line even when it has no text, so later slides do not shift.
        assert!(doc0.html.contains("SlideTitle20"));
        assert!(doc1.html.contains("SlideTitle21"));
        assert!(doc1.html.contains("data-sourcepos=\"1:1-1:1\""));
        assert!(doc1.html.contains("data-sourcepos=\"2:1-2:1\""));
    }

    #[test]
    fn smartart_references_are_deduped_capped_and_budgeted() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("diagrams.pptx");
        let pres = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>"#;
        let pres_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
        let mut slide = String::from(
            r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram"><p:cSld><p:spTree>"#,
        );
        // 120 references to the same diagram plus 80 distinct ones (cap is 64 per slide).
        for _ in 0..120 {
            slide.push_str(r#"<p:graphicFrame><a:graphic><a:graphicData><dgm:relIds r:dm="d0"/></a:graphicData></a:graphic></p:graphicFrame>"#);
        }
        for i in 1..=80 {
            slide.push_str(&format!(
                r#"<p:graphicFrame><a:graphic><a:graphicData><dgm:relIds r:dm="d{i}"/></a:graphicData></a:graphic></p:graphicFrame>"#
            ));
        }
        slide.push_str("</p:spTree></p:cSld></p:sld>");
        let mut slide_rels = String::from(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        );
        let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
        for i in 0..=80 {
            slide_rels.push_str(&format!(
                r#"<Relationship Id="d{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData" Target="../diagrams/data{i}.xml"/>"#
            ));
            let diagram = format!(
                r#"<dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:p><a:r><a:t>DiagMark{i:02}</a:t></a:r></a:p></dgm:dataModel>"#
            );
            entries.push((format!("ppt/diagrams/data{i}.xml"), diagram.into_bytes()));
        }
        slide_rels.push_str("</Relationships>");
        entries.push(("ppt/presentation.xml".to_string(), pres.to_vec()));
        entries.push((
            "ppt/_rels/presentation.xml.rels".to_string(),
            pres_rels.to_vec(),
        ));
        entries.push(("ppt/slides/slide1.xml".to_string(), slide.into_bytes()));
        entries.push((
            "ppt/slides/_rels/slide1.xml.rels".to_string(),
            slide_rels.into_bytes(),
        ));
        let refs: Vec<(&str, &[u8])> = entries
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        write_zip(&path, &refs);

        let doc = parse_pptx_file(&path, None, None).expect("diagram-heavy deck parses");
        assert_eq!(
            doc.html.matches("DiagMark00").count(),
            1,
            "the same SmartArt diagram must only be emitted once"
        );
        assert_eq!(
            doc.html.matches("DiagMark").count(),
            MAX_PPTX_DIAGRAMS_PER_SLIDE,
            "SmartArt references per slide are capped"
        );
        assert!(
            !doc.html.contains("DiagMark64"),
            "references beyond the cap are skipped"
        );
        let (_, sections, _) = extract_pptx_searchable_sections(&path, &|| false).unwrap();
        assert_eq!(
            sections[0].text.matches("DiagMark").count(),
            MAX_PPTX_DIAGRAMS_PER_SLIDE
        );
        assert_eq!(sections[0].text.matches("DiagMark00").count(), 1);

        // Direct budget test: reads are capped and failed reads leave the budget untouched.
        let budget_path = temp.path().join("budget.pptx");
        let payload = b"<p:sld>01234567890123456789</p:sld>";
        write_zip(&budget_path, &[("ppt/slides/slide1.xml", payload)]);
        let file = fs::File::open(&budget_path).unwrap();
        let mut archive = ZipArchive::new(file).unwrap();
        let index = PptxArchiveIndex::from_archive(&archive);
        let mut tiny = PptxBudget::new(8);
        assert!(read_zip_entry_bounded(
            &mut archive,
            &index,
            "ppt/slides/slide1.xml",
            1024,
            &mut tiny
        )
        .is_err());
        assert_eq!(tiny.used, 0);
        let mut exact = PptxBudget::new(payload.len() as u64);
        let bytes = read_zip_entry_bounded(
            &mut archive,
            &index,
            "ppt/slides/slide1.xml",
            1024,
            &mut exact,
        )
        .unwrap();
        assert_eq!(bytes, payload);
        assert_eq!(exact.remaining(), 0);
        assert!(read_zip_entry_bounded(
            &mut archive,
            &index,
            "ppt/slides/slide1.xml",
            1024,
            &mut exact
        )
        .is_err());
    }

    #[test]
    fn alternate_content_choice_with_smartart_and_search_text_is_not_duplicated() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("alt.pptx");
        let pres = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>"#;
        let pres_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
        let slide = r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><p:cSld><p:spTree>
            <mc:AlternateContent>
                <mc:Choice Requires="p14">
                    <p:graphicFrame><a:graphic><a:graphicData><dgm:relIds r:dm="d1"/></a:graphicData></a:graphic></p:graphicFrame>
                </mc:Choice>
                <mc:Fallback>
                    <p:sp><p:nvSpPr><p:cNvPr id="9" name="FallbackShape"/><p:nvPr/></p:nvSpPr><p:txBody><a:p><a:r><a:t>FallbackOnlyText</a:t></a:r></a:p></p:txBody></p:sp>
                </mc:Fallback>
            </mc:AlternateContent>
            <mc:AlternateContent>
                <mc:Choice Requires="p14">
                    <p:pic><p:nvPicPr><p:cNvPr id="10" name="AltPic" descr="ChoiceAltText"/></p:nvPicPr><p:blipFill><a:blip r:embed="img1"/></p:blipFill></p:pic>
                </mc:Choice>
                <mc:Fallback>
                    <p:sp><p:nvSpPr><p:cNvPr id="11" name="FallbackPic"/><p:nvPr/></p:nvSpPr><p:txBody><a:p><a:r><a:t>FallbackPicText</a:t></a:r></a:p></p:txBody></p:sp>
                </mc:Fallback>
            </mc:AlternateContent>
        </p:spTree></p:cSld></p:sld>"#;
        let slide_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="d1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData" Target="../diagrams/data1.xml"/>
            <Relationship Id="img1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/pic.png"/>
        </Relationships>"#;
        let diagram = br#"<dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:p><a:r><a:t>SmartArtOnce</a:t></a:r></a:p></dgm:dataModel>"#;
        write_zip(
            &path,
            &[
                ("ppt/presentation.xml", pres),
                ("ppt/_rels/presentation.xml.rels", pres_rels),
                ("ppt/slides/slide1.xml", slide.as_bytes()),
                ("ppt/slides/_rels/slide1.xml.rels", slide_rels),
                ("ppt/diagrams/data1.xml", diagram),
                ("ppt/media/pic.png", b"\x89PNG\r\n\x1a\nALT"),
            ],
        );

        let doc = parse_pptx_file(&path, None, Some(temp.path())).expect("alt deck parses");
        assert_eq!(doc.html.matches("SmartArtOnce").count(), 1);
        assert!(!doc.html.contains("FallbackOnlyText"));
        assert!(!doc.html.contains("FallbackPicText"));
        assert!(doc.html.contains("ChoiceAltText"));

        let (_, sections, _) = extract_pptx_searchable_sections(&path, &|| false).unwrap();
        let text = &sections[0].text;
        assert_eq!(
            text.matches("SmartArtOnce").count(),
            1,
            "search text: {text}"
        );
        assert!(text.contains("ChoiceAltText"), "search text: {text}");
        assert!(!text.contains("FallbackOnlyText"), "search text: {text}");
        assert!(!text.contains("FallbackPicText"), "search text: {text}");
    }

    #[test]
    fn avif_cover_requires_valid_ftyp_box() {
        let mut avif = Vec::new();
        avif.extend_from_slice(&24u32.to_be_bytes());
        avif.extend_from_slice(b"ftyp");
        avif.extend_from_slice(b"avif");
        avif.extend_from_slice(&0u32.to_be_bytes());
        avif.extend_from_slice(b"mif1avif");
        assert_eq!(avif.len(), 24);
        assert!(matches_raster_magic(&avif, "image/avif"));
        assert!(!matches_raster_magic(&avif, "image/png"));

        let mut compatible_only = Vec::new();
        compatible_only.extend_from_slice(&20u32.to_be_bytes());
        compatible_only.extend_from_slice(b"ftyp");
        compatible_only.extend_from_slice(b"mif1");
        compatible_only.extend_from_slice(&0u32.to_be_bytes());
        compatible_only.extend_from_slice(b"avif");
        assert!(matches_raster_magic(&compatible_only, "image/avif"));

        let mut avis = avif.clone();
        avis[8..12].copy_from_slice(b"avis");
        assert!(matches_raster_magic(&avis, "image/avif"));

        assert!(!matches_raster_magic(
            b"not-an-avif-image-payload-at-all",
            "image/avif"
        ));
        let mut wrong_box = avif.clone();
        wrong_box[4..8].copy_from_slice(b"mdat");
        assert!(!matches_raster_magic(&wrong_box, "image/avif"));
        let mut oversized = avif.clone();
        oversized[0..4].copy_from_slice(&999u32.to_be_bytes());
        assert!(!matches_raster_magic(&oversized, "image/avif"));
        let mut heic = avif.clone();
        heic[8..12].copy_from_slice(b"heic");
        heic[16..20].copy_from_slice(b"heic");
        heic[20..24].copy_from_slice(b"mif1");
        assert!(!matches_raster_magic(&heic, "image/avif"));

        let temp = TempDir::new().unwrap();
        let fake = temp.path().join("fake_cover.pptx");
        write_zip(
            &fake,
            &[("ppt/media/cover.avif", b"not-an-avif-image-payload-at-all")],
        );
        let fake = crate::workspace::canonical_display_path(&fake);
        assert!(
            extract_pptx_cover_image(&fake, 1024).unwrap().is_none(),
            "fake AVIF cover must be rejected"
        );

        let real = temp.path().join("real_cover.pptx");
        write_zip(&real, &[("ppt/media/cover.avif", &avif)]);
        let real = crate::workspace::canonical_display_path(&real);
        let cover = extract_pptx_cover_image(&real, 1024)
            .unwrap()
            .expect("valid AVIF cover accepted");
        assert_eq!(cover.mime_type, "image/avif");
        assert_eq!(cover.bytes, avif);
    }

    #[test]
    fn table_first_row_rowspan_does_not_cross_thead_tbody_boundary() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("rowspan_table.pptx");
        let pres = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>"#;
        let pres_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
        let slide = r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree>
            <p:graphicFrame><a:graphic><a:graphicData><a:tbl>
                <a:tblPr firstRow="1"/>
                <a:tr>
                    <a:tc rowSpan="2"><a:txBody><a:p><a:r><a:t>Group</a:t></a:r></a:p></a:txBody></a:tc>
                    <a:tc><a:txBody><a:p><a:r><a:t>HeadB</a:t></a:r></a:p></a:txBody></a:tc>
                </a:tr>
                <a:tr>
                    <a:tc><a:txBody><a:p><a:r><a:t>Row2B</a:t></a:r></a:p></a:txBody></a:tc>
                </a:tr>
                <a:tr>
                    <a:tc><a:txBody><a:p><a:r><a:t>Row3A</a:t></a:r></a:p></a:txBody></a:tc>
                    <a:tc><a:txBody><a:p><a:r><a:t>Row3B</a:t></a:r></a:p></a:txBody></a:tc>
                </a:tr>
            </a:tbl></a:graphicData></a:graphic></p:graphicFrame>
        </p:spTree></p:cSld></p:sld>"#;
        write_zip(
            &path,
            &[
                ("ppt/presentation.xml", pres),
                ("ppt/_rels/presentation.xml.rels", pres_rels),
                ("ppt/slides/slide1.xml", slide.as_bytes()),
            ],
        );
        let doc = parse_pptx_file(&path, None, None).expect("rowspan table parses");
        assert!(
            !doc.html.contains("<thead>"),
            "rowspan > 1 in the first row must not be split across thead/tbody: {}",
            doc.html
        );
        assert_eq!(doc.html.matches("<tbody>").count(), 1);
        assert!(doc.html.contains("<td rowspan=\"2\">Group</td>"));
        assert!(doc.html.contains("<td>HeadB</td>"));
        assert!(doc.html.contains("<td>Row2B</td>"));
        assert!(doc.html.contains("<td>Row3A</td>"));
    }
}
