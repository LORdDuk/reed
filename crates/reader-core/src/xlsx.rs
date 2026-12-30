use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use roxmltree::{Document, Node, ParsingOptions};
use zip::ZipArchive;

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::error::CoreError;
use crate::format::{is_xlsx_file, DocumentFormat};
use crate::markdown::{
    compute_reading_minutes, compute_stats, DocumentSectionInfo, DocumentStats, RenderedDocument,
    TocItem,
};
use crate::plaintext::{decode_text_bytes, escape_html, escape_html_with_links};
use crate::workspace::{
    contains_control_or_url_ws, has_url_scheme, is_internal_protocol_url,
    is_protocol_relative_or_backslash_url, normalize_display_path,
};

pub const MAX_XLSX_BYTES: u64 = 50 * 1024 * 1024;
pub(crate) const MAX_XLSX_SEARCH_BYTES: u64 = 30 * 1024 * 1024;
const MAX_XLSX_SEARCH_RAW_BYTES: u64 = 24 * 1024 * 1024;
pub const MAX_XLSX_ENTRIES: usize = 4_096;
pub const MAX_XLSX_XML_BYTES: u64 = 24 * 1024 * 1024;
const MAX_XLSX_TOTAL_XML_BYTES: u64 = 48 * 1024 * 1024;
const MAX_XLSX_XML_NODES: u32 = 500_000;
const MAX_XLSX_XML_DEPTH: usize = 64;
pub const MAX_XLSX_SHEETS: usize = 100;
pub const MAX_XLSX_ROWS_PER_SHEET: usize = 50_000;
pub const MAX_XLSX_COLUMNS: usize = 256;
pub const XLSX_ROWS_PER_SECTION: usize = 500;
const MAX_HYPERLINK_CELLS_PER_REF: usize = 256;
const MAX_STYLES_XML_BYTES: u64 = 4 * 1024 * 1024;
const MAX_XLSX_EXCEL_ROWS: usize = 1_048_576;
const MAX_XLSX_MERGES_PER_SHEET: usize = 4_096;
const MAX_XLSX_HYPERLINKS_PER_SHEET: usize = 16_384;
const MAX_XLSX_MERGE_LOOKUP_CELLS: usize = 100_000;
const MAX_XLSX_MERGES_TOTAL: usize = 16_384;
const MAX_XLSX_HYPERLINK_CELLS_TOTAL: usize = 65_536;
const MAX_XLSX_VMERGE_TARGETS_TOTAL: usize = 100_000;
const MAX_XLSX_CELL_TEXT_BYTES: usize = 32 * 1024;
const MAX_XLSX_SHARED_TEXT_BYTES: usize = 32 * 1024 * 1024;
const MAX_XLSX_TOTAL_TEXT_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct XlsxSearchSection {
    pub section_index: Option<usize>,
    pub title: Option<String>,
    pub start_line: usize,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellNumberKind {
    General,
    Date,
    Time,
    DateTime,
    Percent,
}

#[derive(Debug, Clone)]
struct SheetMeta {
    name: String,
    zip_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CellRange {
    r0: usize, // 0-based inclusive Excel row
    c0: usize, // 0-based inclusive Excel col
    r1: usize,
    c1: usize,
}

#[derive(Debug, Clone)]
struct XlsxRow {
    excel_row_num: usize, // 1-based Excel row number
    cells: HashMap<usize, Arc<str>>,
}

#[derive(Debug, Clone)]
struct ParsedSheet {
    name: String,
    header: Vec<String>,
    promoted_header: bool,
    rows: Vec<XlsxRow>,
    col_count: usize,
    merges: Vec<CellRange>,
    hyperlinks: HashMap<(usize, usize), String>,
    truncated_rows: bool,
    truncated_cols: bool,
    truncated_text: bool,
}

#[derive(Debug, Clone)]
struct SheetSectionSlice {
    sheet_idx: usize,
    section_index: usize,
    is_first_of_sheet: bool,
    sheet_multi_page: bool,
    row_start: usize,
    row_end: usize,
}

struct XlsxArchiveIndex {
    exact: HashMap<String, String>,
    lower_to_actual: HashMap<String, (String, String)>,
}

impl XlsxArchiveIndex {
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

struct XmlBudget {
    used: u64,
    limit: u64,
}

impl XmlBudget {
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

/// Bounds the total amount of cell text materialised for one workbook parse/search pass, so
/// repeated references to large shared strings cannot amplify into unbounded allocations.
struct TextBudget {
    used: usize,
    limit: usize,
    truncated: bool,
}

/// Workbook-wide limits for structures whose per-sheet caps could otherwise multiply by 100.
struct XlsxStructureBudget {
    merges_remaining: usize,
    hyperlink_cells_remaining: usize,
    vmerge_targets_remaining: usize,
}

impl XlsxStructureBudget {
    fn new() -> Self {
        Self {
            merges_remaining: MAX_XLSX_MERGES_TOTAL,
            hyperlink_cells_remaining: MAX_XLSX_HYPERLINK_CELLS_TOTAL,
            vmerge_targets_remaining: MAX_XLSX_VMERGE_TARGETS_TOTAL,
        }
    }
}

impl TextBudget {
    fn new(limit: usize) -> Self {
        Self {
            used: 0,
            limit,
            truncated: false,
        }
    }

    /// Charge `text`, returning the prefix that fits in both the per-cell cap and the global
    /// budget (always on a UTF-8 char boundary).
    fn take<'a>(&mut self, text: &'a str, max_cell: usize) -> &'a str {
        if text.is_empty() {
            return text;
        }
        let remaining = self.limit.saturating_sub(self.used);
        let cap = max_cell.min(remaining);
        if text.len() <= cap {
            self.used += text.len();
            return text;
        }
        self.truncated = true;
        let mut end = cap;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        self.used += end;
        &text[..end]
    }
}

fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Parse an `.xlsx` file into a sanitized, multi-sheet paginated `RenderedDocument`.
pub fn parse_xlsx_file(
    xlsx_path: &Path,
    requested_section: Option<usize>,
) -> Result<RenderedDocument, CoreError> {
    if !is_xlsx_file(xlsx_path) {
        return Err(CoreError::InvalidPath(format!(
            "Not an XLSX file: {}",
            normalize_display_path(xlsx_path)
        )));
    }
    let file = fs::File::open(xlsx_path)?;
    parse_xlsx_from_file(file, xlsx_path, requested_section)
}

pub(crate) fn parse_xlsx_from_file(
    file: fs::File,
    xlsx_path: &Path,
    requested_section: Option<usize>,
) -> Result<RenderedDocument, CoreError> {
    if !is_xlsx_file(xlsx_path) {
        return Err(CoreError::InvalidPath(format!(
            "Not an XLSX file: {}",
            normalize_display_path(xlsx_path)
        )));
    }
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    if size_bytes > MAX_XLSX_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(xlsx_path),
            size_bytes,
            limit_bytes: MAX_XLSX_BYTES,
        });
    }

    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("无效的 XLSX 压缩包：{err}")))?;
    if archive.len() > MAX_XLSX_ENTRIES {
        return Err(CoreError::Render(format!(
            "XLSX 压缩包条目数超过上限（{} > {MAX_XLSX_ENTRIES}）",
            archive.len()
        )));
    }

    let index = XlsxArchiveIndex::from_archive(&archive);
    let mut budget = XmlBudget::new(MAX_XLSX_TOTAL_XML_BYTES);
    let mut text_budget = TextBudget::new(MAX_XLSX_TOTAL_TEXT_BYTES);

    let core_title = read_core_title(&mut archive, &index, &mut budget);
    let (sheet_metas, date1904) = read_workbook_sheets(&mut archive, &index, &mut budget)?;
    if sheet_metas.is_empty() {
        return Err(CoreError::Render(
            "XLSX 工作簿中未找到可读取的工作表。".to_string(),
        ));
    }

    let shared_strings = read_shared_strings(&mut archive, &index, &mut budget)?;
    let cell_styles = read_cell_styles(&mut archive, &index, &mut budget);

    // Lightweight row counts per sheet are needed to build section plan; parse sheets cleanly.
    let mut sheets: Vec<ParsedSheet> = Vec::with_capacity(sheet_metas.len());
    let mut structure_budget = XlsxStructureBudget::new();
    for sheet_meta in &sheet_metas {
        let parsed = parse_worksheet(
            &mut archive,
            &index,
            sheet_meta,
            &shared_strings,
            &cell_styles,
            date1904,
            &mut budget,
            &mut text_budget,
            &mut structure_budget,
            &|| false,
        )?;
        sheets.push(parsed);
    }

    let plan = build_section_plan(&sheets);
    let total_sections = plan.len().max(1);
    let paginated = total_sections > 1;
    let active_sec_idx = requested_section
        .unwrap_or(0)
        .min(total_sections.saturating_sub(1));
    let active_slice = &plan[active_sec_idx];
    let active_sheet = &sheets[active_slice.sheet_idx];

    // Map each sheet index to its first section index for sheet tabs.
    let mut first_section_for_sheet = vec![0usize; sheets.len()];
    for s in &plan {
        if s.is_first_of_sheet {
            first_section_for_sheet[s.sheet_idx] = s.section_index;
        }
    }

    let mut html = String::with_capacity(4096);
    if paginated {
        let _ = writeln!(
            html,
            "<div id=\"xlsx-sec-{active_sec_idx}\" class=\"tabular-section-anchor\"></div>"
        );
    }

    if sheets.len() > 1 {
        html.push_str("<nav class=\"reed-xlsx-sheets\" aria-label=\"工作表切换\">");
        for (idx, sh) in sheets.iter().enumerate() {
            let target_sec = first_section_for_sheet[idx];
            if idx == active_slice.sheet_idx {
                let _ = write!(
                    html,
                    "<a class=\"reed-xlsx-sheet-tab is-active\" href=\"#xlsx-sec-{active_sec_idx}\" aria-current=\"page\">{}</a>",
                    escape_html(&sh.name)
                );
            } else {
                let _ = write!(
                    html,
                    "<a class=\"reed-xlsx-sheet-tab\" href=\"#reed-epub-sec:{target_sec}:xlsx-sec-{target_sec}\">{}</a>",
                    escape_html(&sh.name)
                );
            }
        }
        html.push_str("</nav>\n");
    }

    render_sheet_html(&mut html, active_sheet, active_slice);

    let stats = compute_workbook_stats(&sheets);

    let (section, toc) = if paginated {
        let mut items = Vec::with_capacity(plan.len());
        for s in &plan {
            let sh = &sheets[s.sheet_idx];
            let (level, label, start_line) = if s.is_first_of_sheet {
                let title = if s.sheet_multi_page {
                    format!(
                        "{} (第 {}–{} 行)",
                        sh.name,
                        s.row_start + 1,
                        s.row_end.max(s.row_start + 1)
                    )
                } else {
                    sh.name.clone()
                };
                (1u8, title, 1usize)
            } else {
                let offset = if sh.promoted_header { 2usize } else { 1usize };
                (
                    2u8,
                    format!("第 {}–{} 行", s.row_start + 1, s.row_end),
                    s.row_start + offset,
                )
            };
            items.push(TocItem {
                id: format!("xlsx-sec-{}", s.section_index),
                level,
                title: label,
                line: start_line,
                section_index: Some(s.section_index),
            });
        }
        let sec_title = items[active_sec_idx].title.clone();
        (
            Some(DocumentSectionInfo {
                section_ids: Vec::new(),
                index: active_sec_idx,
                total: total_sections,
                title: sec_title,
                has_prev: active_sec_idx > 0,
                has_next: active_sec_idx + 1 < total_sections,
            }),
            items,
        )
    } else {
        (None, Vec::new())
    };

    let normalized_path = normalize_display_path(xlsx_path);
    let file_name = xlsx_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    let title = core_title
        .or_else(|| {
            xlsx_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Untitled XLSX".to_string());

    Ok(RenderedDocument {
        path: Some(normalized_path),
        file_name,
        title,
        format: DocumentFormat::Xlsx,
        encoding: Some("UTF-8".to_string()),
        dialect: DialectInfo {
            id: "xlsx".to_string(),
            name: "Excel · XLSX".to_string(),
            raw_html_policy: RawHtmlPolicy::Omit,
            extensions: vec!["xlsx".to_string()],
        },
        html,
        toc,
        stats,
        section,
        resource_url: None,
        file_size_bytes: Some(size_bytes),
        front_matter: None,
    })
}

/// Extract searchable text sections aligned with paginated `.xlsx` sheet slices.
#[cfg(test)]
pub(crate) fn extract_xlsx_searchable_sections<F>(
    xlsx_path: &Path,
    is_cancelled: &F,
) -> Result<(String, Vec<XlsxSearchSection>, u64), CoreError>
where
    F: Fn() -> bool,
{
    let file = fs::File::open(xlsx_path)?;
    extract_xlsx_searchable_sections_from_file(file, xlsx_path, is_cancelled)
}

pub(crate) fn extract_xlsx_searchable_sections_from_file<F>(
    file: fs::File,
    xlsx_path: &Path,
    is_cancelled: &F,
) -> Result<(String, Vec<XlsxSearchSection>, u64), CoreError>
where
    F: Fn() -> bool,
{
    if !is_xlsx_file(xlsx_path) {
        return Err(CoreError::InvalidPath(normalize_display_path(xlsx_path)));
    }
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    if size_bytes > MAX_XLSX_SEARCH_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(xlsx_path),
            size_bytes,
            limit_bytes: MAX_XLSX_SEARCH_BYTES,
        });
    }

    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("无效的 XLSX 压缩包：{err}")))?;
    if archive.len() > MAX_XLSX_ENTRIES {
        return Err(CoreError::Render(format!(
            "XLSX 压缩包条目数超过上限（{} > {MAX_XLSX_ENTRIES}）",
            archive.len()
        )));
    }

    let index = XlsxArchiveIndex::from_archive(&archive);
    let mut budget = XmlBudget::new(MAX_XLSX_SEARCH_RAW_BYTES);
    let mut text_budget = TextBudget::new(MAX_XLSX_TOTAL_TEXT_BYTES);
    let core_title = read_core_title(&mut archive, &index, &mut budget);
    let (sheet_metas, date1904) = read_workbook_sheets(&mut archive, &index, &mut budget)?;
    if sheet_metas.is_empty() {
        return Ok((
            core_title.unwrap_or_else(|| "Untitled XLSX".to_string()),
            Vec::new(),
            budget.used,
        ));
    }

    let shared_strings = read_shared_strings(&mut archive, &index, &mut budget)?;
    let cell_styles = read_cell_styles(&mut archive, &index, &mut budget);

    let mut sheets = Vec::with_capacity(sheet_metas.len());
    let mut structure_budget = XlsxStructureBudget::new();
    for sm in &sheet_metas {
        if is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        sheets.push(parse_worksheet(
            &mut archive,
            &index,
            sm,
            &shared_strings,
            &cell_styles,
            date1904,
            &mut budget,
            &mut text_budget,
            &mut structure_budget,
            is_cancelled,
        )?);
    }

    let plan = build_section_plan(&sheets);
    let paginated = plan.len() > 1;
    let mut out = Vec::with_capacity(plan.len());

    for s in &plan {
        if is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let sh = &sheets[s.sheet_idx];
        let mut buf = String::new();
        if s.is_first_of_sheet && sh.promoted_header && sh.col_count > 0 {
            let line = sh
                .header
                .iter()
                .map(|c| c.replace('\n', " "))
                .collect::<Vec<_>>()
                .join("\t");
            buf.push_str(&line);
            buf.push('\n');
        }
        for row in &sh.rows[s.row_start..s.row_end] {
            let mut line_cells = Vec::with_capacity(sh.col_count);
            for col_idx in 0..sh.col_count {
                let text = row
                    .cells
                    .get(&col_idx)
                    .map(|c| c.as_ref().replace('\n', " "))
                    .unwrap_or_default();
                line_cells.push(text);
            }
            buf.push_str(&line_cells.join("\t"));
            buf.push('\n');
        }
        let title = if paginated {
            let label = if s.is_first_of_sheet {
                if s.sheet_multi_page {
                    format!(
                        "{} (第 {}–{} 行)",
                        sh.name,
                        s.row_start + 1,
                        s.row_end.max(s.row_start + 1)
                    )
                } else {
                    sh.name.clone()
                }
            } else {
                format!("{} (第 {}–{} 行)", sh.name, s.row_start + 1, s.row_end)
            };
            Some(label)
        } else {
            None
        };
        let start_line = if s.is_first_of_sheet {
            1
        } else {
            let offset = if sh.promoted_header { 2 } else { 1 };
            s.row_start + offset
        };
        out.push(XlsxSearchSection {
            section_index: paginated.then_some(s.section_index),
            title,
            start_line,
            text: buf,
        });
    }

    let title = core_title
        .or_else(|| {
            xlsx_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Untitled XLSX".to_string());

    Ok((title, out, budget.used))
}

fn build_section_plan(sheets: &[ParsedSheet]) -> Vec<SheetSectionSlice> {
    let mut plan = Vec::new();
    let mut next_sec = 0usize;
    for (sheet_idx, sh) in sheets.iter().enumerate() {
        let total_rows = sh.rows.len();
        let sheet_pages = if total_rows == 0 {
            1
        } else {
            total_rows.div_ceil(XLSX_ROWS_PER_SECTION)
        };
        for p in 0..sheet_pages {
            let row_start = p * XLSX_ROWS_PER_SECTION;
            let row_end = (row_start + XLSX_ROWS_PER_SECTION).min(total_rows);
            plan.push(SheetSectionSlice {
                sheet_idx,
                section_index: next_sec,
                is_first_of_sheet: p == 0,
                sheet_multi_page: sheet_pages > 1,
                row_start,
                row_end,
            });
            next_sec += 1;
        }
    }
    plan
}

fn render_sheet_html(html: &mut String, sh: &ParsedSheet, slice: &SheetSectionSlice) {
    if sh.col_count == 0 {
        let _ = writeln!(
            html,
            "<div class=\"reed-tabular-meta\">XLSX · {} · 空工作表</div>",
            escape_html(&sh.name)
        );
        html.push_str("<p class=\"reed-tabular-empty\">当前工作表暂无数据行。</p>\n");
        return;
    }

    let _ = write!(
        html,
        "<div class=\"reed-tabular-meta\">XLSX · {} · 共 {} 行数据 · {} 列",
        escape_html(&sh.name),
        sh.rows.len(),
        sh.col_count
    );
    if sh.truncated_rows {
        let _ = write!(html, " · 超过 {MAX_XLSX_ROWS_PER_SHEET} 行上限已截断");
    }
    if sh.truncated_cols {
        let _ = write!(html, " · 超过 {MAX_XLSX_COLUMNS} 列上限已截断");
    }
    if sh.truncated_text {
        html.push_str(" · 文本内容超过安全上限已截断");
    }
    html.push_str("</div>\n");

    // Promoted headers are real first-row content (search line 1); generated column-letter
    // headers are synthetic and get line 0 so they do not collide with the first data row.
    let header_sourcepos = if sh.promoted_header {
        "1:1-1:1"
    } else {
        "0:1-0:1"
    };
    let _ = write!(
        html,
        "<div class=\"reed-tabular-wrap\">\n<table class=\"reed-tabular-table\">\n<thead><tr data-sourcepos=\"{header_sourcepos}\">"
    );
    html.push_str("<th class=\"reed-row-num\" scope=\"col\" aria-hidden=\"true\">#</th>");
    for (col_idx, col) in sh.header.iter().enumerate() {
        let _ = write!(
            html,
            "<th scope=\"col\" data-col-index=\"{col_idx}\">{}</th>",
            escape_html(col)
        );
    }
    html.push_str("</tr></thead>\n<tbody>\n");

    let slice_rows = &sh.rows[slice.row_start..slice.row_end];
    let row_min_0 = slice_rows
        .first()
        .map(|r| r.excel_row_num.saturating_sub(1))
        .unwrap_or(0);
    let row_max_0 = slice_rows
        .last()
        .map(|r| r.excel_row_num.saturating_sub(1))
        .unwrap_or(0);
    let merge_lookup = build_merge_lookup(&sh.merges, row_min_0, row_max_0);

    for (offset, row) in slice_rows.iter().enumerate() {
        let excel_row_0 = row.excel_row_num.saturating_sub(1);
        let logical_line = if sh.promoted_header {
            slice.row_start + offset + 2
        } else {
            slice.row_start + offset + 1
        };
        let _ = write!(
            html,
            "<tr data-sourcepos=\"{logical_line}:1-{logical_line}:1\" data-row-index=\"{offset}\"><td class=\"reed-row-num\" aria-hidden=\"true\">{}</td>",
            row.excel_row_num
        );

        let mut col_idx = 0usize;
        while col_idx < sh.col_count {
            let merge_info = merge_lookup.get(&(excel_row_0, col_idx)).copied();
            if let Some(MergeCellRole::SkipHorizontal) = merge_info {
                col_idx += 1;
                continue;
            }
            let (colspan, is_vcont) = match merge_info {
                Some(MergeCellRole::Origin { colspan }) => (colspan, false),
                Some(MergeCellRole::VerticalContinuation { colspan }) => (colspan, true),
                _ => (1, false),
            };
            let clamped_span = colspan.min(sh.col_count - col_idx).max(1);

            let _ = write!(html, "<td data-col-index=\"{col_idx}\"");
            if clamped_span > 1 {
                let _ = write!(
                    html,
                    " colspan=\"{clamped_span}\" data-col-span=\"{clamped_span}\""
                );
            }
            if is_vcont {
                html.push_str(" class=\"reed-merged-vcont\"></td>");
            } else {
                let cell_text = row.cells.get(&col_idx).map(|s| &**s).unwrap_or("");
                let link_url = sh
                    .hyperlinks
                    .get(&(excel_row_0, col_idx))
                    .map(String::as_str);
                html.push('>');
                render_cell_content(html, cell_text, link_url);
                html.push_str("</td>");
            }
            col_idx += clamped_span;
        }
        html.push_str("</tr>\n");
    }

    html.push_str("</tbody>\n</table>\n</div>\n");
}

#[derive(Debug, Clone, Copy)]
enum MergeCellRole {
    Origin { colspan: usize },
    SkipHorizontal,
    VerticalContinuation { colspan: usize },
}

fn build_merge_lookup(
    merges: &[CellRange],
    row_min_0: usize,
    row_max_0: usize,
) -> HashMap<(usize, usize), MergeCellRole> {
    let mut map = HashMap::new();
    let mut inserted = 0usize;
    for m in merges {
        if m.r1 < m.r0 || m.c1 < m.c0 {
            continue;
        }
        if m.r1 < row_min_0 || m.r0 > row_max_0 {
            continue;
        }
        let colspan = m.c1 - m.c0 + 1;
        // Skip absurdly huge merge rectangles defensively.
        let height = m.r1 - m.r0 + 1;
        if colspan.saturating_mul(height) > 10_000 {
            continue;
        }
        let start_r = m.r0.max(row_min_0);
        let end_r = m.r1.min(row_max_0);
        for r in start_r..=end_r {
            if inserted >= MAX_XLSX_MERGE_LOOKUP_CELLS {
                return map;
            }
            if r == m.r0 {
                map.insert((r, m.c0), MergeCellRole::Origin { colspan });
            } else {
                map.insert((r, m.c0), MergeCellRole::VerticalContinuation { colspan });
            }
            inserted += 1;
            for c in (m.c0 + 1)..=m.c1 {
                if inserted >= MAX_XLSX_MERGE_LOOKUP_CELLS {
                    return map;
                }
                map.insert((r, c), MergeCellRole::SkipHorizontal);
                inserted += 1;
            }
        }
    }
    map
}

fn render_cell_content(out: &mut String, cell_text: &str, link_url: Option<&str>) {
    if let Some(url) = link_url {
        let _ = write!(out, "<a href=\"{}\">", escape_html(url));
        let display = if cell_text.is_empty() { url } else { cell_text };
        append_escaped_multiline(out, display);
        out.push_str("</a>");
        return;
    }
    if cell_text.contains('\n') {
        let joined = cell_text
            .split('\n')
            .map(escape_html_with_links)
            .collect::<Vec<_>>()
            .join("<br>");
        out.push_str(&joined);
    } else {
        out.push_str(&escape_html_with_links(cell_text));
    }
}

fn append_escaped_multiline(out: &mut String, input: &str) {
    for (idx, part) in input.split('\n').enumerate() {
        if idx > 0 {
            out.push_str("<br>");
        }
        out.push_str(&escape_html(part));
    }
}

fn compute_workbook_stats(sheets: &[ParsedSheet]) -> DocumentStats {
    let mut lines = 0usize;
    let mut cjk_chars = 0usize;
    let mut latin_words = 0usize;
    let mut chars = 0usize;
    for sh in sheets {
        if sh.col_count == 0 {
            continue;
        }
        lines = lines.saturating_add(sh.rows.len() + usize::from(sh.promoted_header));
        for cell in sh.header.iter() {
            if !cell.is_empty() {
                let s = compute_stats(cell);
                cjk_chars = cjk_chars.saturating_add(s.cjk_chars);
                latin_words = latin_words.saturating_add(s.latin_words);
                chars = chars.saturating_add(s.chars);
            }
        }
        for row in &sh.rows {
            for cell in row.cells.values() {
                if !cell.is_empty() {
                    let s = compute_stats(cell);
                    cjk_chars = cjk_chars.saturating_add(s.cjk_chars);
                    latin_words = latin_words.saturating_add(s.latin_words);
                    chars = chars.saturating_add(s.chars);
                }
            }
        }
    }
    let words = cjk_chars.saturating_add(latin_words);
    DocumentStats {
        lines,
        words,
        chars,
        cjk_chars,
        latin_words,
        reading_minutes: compute_reading_minutes(cjk_chars, latin_words),
    }
}

fn read_core_title<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &XlsxArchiveIndex,
    budget: &mut XmlBudget,
) -> Option<String> {
    let bytes =
        read_zip_entry_optional(archive, index, "docProps/core.xml", 512 * 1024, budget).ok()??;
    let (xml, _) = decode_text_bytes(&bytes);
    let doc = parse_xml_strict(&xml, "docProps/core.xml").ok()?;
    doc.descendants()
        .find(|n| tag_is(*n, "title"))
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn read_workbook_sheets<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &XlsxArchiveIndex,
    budget: &mut XmlBudget,
) -> Result<(Vec<SheetMeta>, bool), CoreError> {
    let Some(wb_bytes) = read_zip_entry_optional(
        archive,
        index,
        "xl/workbook.xml",
        MAX_XLSX_XML_BYTES,
        budget,
    )?
    else {
        return Ok((fallback_sheet_list(archive), false));
    };
    let (wb_xml, _) = decode_text_bytes(&wb_bytes);
    let wb_doc = parse_xml_strict(&wb_xml, "xl/workbook.xml")?;

    let date1904 = wb_doc
        .descendants()
        .find(|n| tag_is(*n, "workbookPr"))
        .and_then(|n| attr_local(n, "date1904"))
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    let rels = read_relationships(archive, index, "xl/_rels/workbook.xml.rels", "xl", budget);

    let mut all_sheets: Vec<(SheetMeta, String)> = Vec::new();
    if let Some(sheets_el) = wb_doc.descendants().find(|n| tag_is(*n, "sheets")) {
        for sheet_el in sheets_el.children().filter(|n| tag_is(*n, "sheet")) {
            let Some(name) = attr_local(sheet_el, "name")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(rid) = attr_rel_id(sheet_el).map(str::trim) else {
                continue;
            };
            let Some(rel) = rels.get(rid) else {
                continue;
            };
            if rel.is_external
                || rel.rel_type.ends_with("/chartsheet")
                || rel.rel_type.ends_with("/dialogsheet")
                || rel.target.to_ascii_lowercase().contains("chartsheets/")
            {
                continue;
            }
            if index.resolve_actual(&rel.target).is_none() {
                continue;
            }
            let state = attr_local(sheet_el, "state").unwrap_or("visible");
            all_sheets.push((
                SheetMeta {
                    name: name.to_string(),
                    zip_path: rel.target.clone(),
                },
                state.to_ascii_lowercase(),
            ));
        }
    }

    if all_sheets.is_empty() {
        return Ok((fallback_sheet_list(archive), date1904));
    }

    let visible: Vec<SheetMeta> = all_sheets
        .iter()
        .filter(|(_, state)| state == "visible")
        .map(|(m, _)| m.clone())
        .collect();
    let mut chosen = if !visible.is_empty() {
        visible
    } else {
        let non_very_hidden: Vec<SheetMeta> = all_sheets
            .iter()
            .filter(|(_, state)| state != "veryhidden")
            .map(|(m, _)| m.clone())
            .collect();
        if !non_very_hidden.is_empty() {
            non_very_hidden
        } else {
            all_sheets.into_iter().map(|(m, _)| m).collect()
        }
    };
    chosen.truncate(MAX_XLSX_SHEETS);
    Ok((chosen, date1904))
}

fn fallback_sheet_list<R: Read + std::io::Seek>(archive: &ZipArchive<R>) -> Vec<SheetMeta> {
    let mut found: Vec<(usize, SheetMeta)> = Vec::new();
    for raw in archive.file_names() {
        let norm = normalize_zip_path(raw);
        let lower = norm.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("xl/worksheets/sheet") {
            if let Some(num_str) = rest.strip_suffix(".xml") {
                if let Ok(num) = num_str.parse::<usize>() {
                    found.push((
                        num,
                        SheetMeta {
                            name: format!("Sheet {num}"),
                            zip_path: norm,
                        },
                    ));
                }
            }
        }
    }
    found.sort_by_key(|(num, _)| *num);
    found
        .into_iter()
        .take(MAX_XLSX_SHEETS)
        .map(|(_, m)| m)
        .collect()
}

fn read_shared_strings<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &XlsxArchiveIndex,
    budget: &mut XmlBudget,
) -> Result<Vec<Arc<str>>, CoreError> {
    let Some(bytes) = read_zip_entry_optional(
        archive,
        index,
        "xl/sharedStrings.xml",
        MAX_XLSX_XML_BYTES,
        budget,
    )?
    else {
        return Ok(Vec::new());
    };
    let (xml, _) = decode_text_bytes(&bytes);
    let doc = parse_xml_strict(&xml, "xl/sharedStrings.xml")?;

    let mut out = Vec::new();
    let mut stored_bytes = 0usize;
    let empty: Arc<str> = Arc::from("");
    if let Some(root) = doc.descendants().find(|n| tag_is(*n, "sst")) {
        for si in root.children().filter(|n| tag_is(*n, "si")) {
            let raw = extract_si_text(si);
            let text = truncate_utf8(&raw, MAX_XLSX_CELL_TEXT_BYTES);
            if text.is_empty()
                || stored_bytes.saturating_add(text.len()) > MAX_XLSX_SHARED_TEXT_BYTES
            {
                out.push(empty.clone());
                continue;
            }
            stored_bytes += text.len();
            out.push(Arc::from(text));
        }
    }
    Ok(out)
}

/// Extract text from `<si>` or `<is>` element while ignoring phonetic `<rPh>` ruby/pinyin runs.
fn extract_si_text(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    let has_runs = node.children().any(|c| tag_is(c, "r"));
    if has_runs {
        for child in node.children().filter(|c| tag_is(*c, "r")) {
            for t in child.children().filter(|c| tag_is(*c, "t")) {
                if let Some(txt) = t.text() {
                    out.push_str(txt);
                }
            }
        }
    } else {
        for t in node.children().filter(|c| tag_is(*c, "t")) {
            if let Some(txt) = t.text() {
                out.push_str(txt);
            }
        }
    }
    out
}

fn read_cell_styles<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &XlsxArchiveIndex,
    budget: &mut XmlBudget,
) -> Vec<CellNumberKind> {
    let Ok(Some(bytes)) = read_zip_entry_optional(
        archive,
        index,
        "xl/styles.xml",
        MAX_STYLES_XML_BYTES,
        budget,
    ) else {
        return Vec::new();
    };
    let (xml, _) = decode_text_bytes(&bytes);
    let Ok(doc) = parse_xml_strict(&xml, "xl/styles.xml") else {
        return Vec::new();
    };

    let mut custom_fmts: HashMap<u32, String> = HashMap::new();
    if let Some(num_fmts) = doc.descendants().find(|n| tag_is(*n, "numFmts")) {
        for nf in num_fmts.children().filter(|n| tag_is(*n, "numFmt")) {
            if let (Some(id_s), Some(code)) =
                (attr_local(nf, "numFmtId"), attr_local(nf, "formatCode"))
            {
                if let Ok(id) = id_s.parse::<u32>() {
                    custom_fmts.insert(id, code.to_string());
                }
            }
        }
    }

    let mut kinds = Vec::new();
    if let Some(cell_xfs) = doc.descendants().find(|n| tag_is(*n, "cellXfs")) {
        for xf in cell_xfs.children().filter(|n| tag_is(*n, "xf")) {
            let fmt_id = attr_local(xf, "numFmtId")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            kinds.push(classify_num_fmt(
                fmt_id,
                custom_fmts.get(&fmt_id).map(String::as_str),
            ));
        }
    }
    kinds
}

fn classify_num_fmt(num_fmt_id: u32, custom_code: Option<&str>) -> CellNumberKind {
    match num_fmt_id {
        9 | 10 => return CellNumberKind::Percent,
        14..=17 | 27..=31 | 36 | 50..=58 => return CellNumberKind::Date,
        18..=21 | 32..=35 | 45..=47 => return CellNumberKind::Time,
        22 => return CellNumberKind::DateTime,
        _ => {}
    }

    let Some(raw) = custom_code else {
        return CellNumberKind::General;
    };
    let cleaned = strip_format_code_noise(raw);
    if cleaned.contains('%') {
        return CellNumberKind::Percent;
    }
    let has_date = cleaned.contains('y')
        || cleaned.contains('d')
        || cleaned.contains('年')
        || cleaned.contains('月')
        || cleaned.contains('日');
    let has_time = cleaned.contains('h')
        || cleaned.contains('s')
        || cleaned.contains('时')
        || cleaned.contains('分')
        || cleaned.contains('秒')
        || cleaned.contains("am/pm")
        || cleaned.contains("a/p");
    match (has_date, has_time) {
        (true, true) => CellNumberKind::DateTime,
        (true, false) => CellNumberKind::Date,
        (false, true) => CellNumberKind::Time,
        (false, false) => CellNumberKind::General,
    }
}

fn strip_format_code_noise(code: &str) -> String {
    // Only inspect the first (positive number) section of a multi-part format string.
    let mut out = String::with_capacity(code.len());
    let mut chars = code.chars().peekable();
    let mut in_quotes = false;
    let mut in_brackets = false;
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                in_quotes = false;
            }
            continue;
        }
        if in_brackets {
            if ch == ']' {
                in_brackets = false;
            }
            continue;
        }
        match ch {
            ';' => break,
            '"' => in_quotes = true,
            '[' => in_brackets = true,
            '\\' => {
                let _ = chars.next();
            }
            _ => {
                for lc in ch.to_lowercase() {
                    out.push(lc);
                }
            }
        }
    }
    out
}

fn normalize_cell_text(raw: &str) -> Cow<'_, str> {
    if !raw.contains('\r') {
        return Cow::Borrowed(raw);
    }
    Cow::Owned(raw.replace("\r\n", "\n").replace('\r', "\n"))
}

#[allow(clippy::too_many_arguments)]
fn parse_worksheet<R: Read + std::io::Seek, F: Fn() -> bool>(
    archive: &mut ZipArchive<R>,
    index: &XlsxArchiveIndex,
    sheet_meta: &SheetMeta,
    shared_strings: &[Arc<str>],
    cell_styles: &[CellNumberKind],
    date1904: bool,
    budget: &mut XmlBudget,
    text_budget: &mut TextBudget,
    structure_budget: &mut XlsxStructureBudget,
    is_cancelled: &F,
) -> Result<ParsedSheet, CoreError> {
    let bytes = read_zip_entry_bounded(
        archive,
        index,
        &sheet_meta.zip_path,
        MAX_XLSX_XML_BYTES,
        budget,
    )?;
    let (xml, _) = decode_text_bytes(&bytes);
    let doc = parse_xml_strict(&xml, &sheet_meta.zip_path)?;

    let (sheet_dir, sheet_file) = match sheet_meta.zip_path.rsplit_once('/') {
        Some((d, f)) => (d, f),
        None => ("xl/worksheets", sheet_meta.zip_path.as_str()),
    };
    let rels_path = format!("{sheet_dir}/_rels/{sheet_file}.rels");
    let rels = read_relationships(archive, index, &rels_path, sheet_dir, budget);

    let mut merges: Vec<CellRange> = Vec::new();
    if let Some(mc) = doc.descendants().find(|n| tag_is(*n, "mergeCells")) {
        for el in mc.children().filter(|n| tag_is(*n, "mergeCell")) {
            if merges.len() >= MAX_XLSX_MERGES_PER_SHEET || structure_budget.merges_remaining == 0 {
                break;
            }
            if let Some(r_str) = attr_local(el, "ref") {
                if let Some(range) = parse_cell_range(r_str) {
                    if range.c0 < MAX_XLSX_COLUMNS && range.r0 < MAX_XLSX_EXCEL_ROWS {
                        merges.push(CellRange {
                            r0: range.r0,
                            c0: range.c0,
                            r1: range.r1.min(MAX_XLSX_EXCEL_ROWS - 1),
                            c1: range.c1.min(MAX_XLSX_COLUMNS - 1),
                        });
                        structure_budget.merges_remaining -= 1;
                    }
                }
            }
        }
    }

    let mut hyperlinks: HashMap<(usize, usize), String> = HashMap::new();
    if let Some(hl_root) = doc.descendants().find(|n| tag_is(*n, "hyperlinks")) {
        for hl in hl_root.children().filter(|n| tag_is(*n, "hyperlink")) {
            let Some(ref_str) = attr_local(hl, "ref") else {
                continue;
            };
            let Some(rid) = attr_rel_id(hl) else {
                continue;
            };
            let Some(rel) = rels.get(rid) else {
                continue;
            };
            if !rel.is_external || !is_allowed_external_href(&rel.target) {
                continue;
            }
            let Some(range) = parse_cell_range(ref_str) else {
                continue;
            };
            if range.c0 >= MAX_XLSX_COLUMNS || range.r0 >= MAX_XLSX_EXCEL_ROWS {
                continue;
            }
            if hyperlinks.len() >= MAX_XLSX_HYPERLINKS_PER_SHEET
                || structure_budget.hyperlink_cells_remaining == 0
            {
                break;
            }
            let row_end = range.r1.min(MAX_XLSX_EXCEL_ROWS - 1);
            let col_end = range.c1.min(MAX_XLSX_COLUMNS - 1);
            let mut count = 0usize;
            'hl: for r in range.r0..=row_end {
                for c in range.c0..=col_end {
                    if count >= MAX_HYPERLINK_CELLS_PER_REF
                        || hyperlinks.len() >= MAX_XLSX_HYPERLINKS_PER_SHEET
                        || structure_budget.hyperlink_cells_remaining == 0
                    {
                        break 'hl;
                    }
                    hyperlinks.insert((r, c), rel.target.clone());
                    count += 1;
                    structure_budget.hyperlink_cells_remaining -= 1;
                }
            }
            if hyperlinks.len() >= MAX_XLSX_HYPERLINKS_PER_SHEET
                || structure_budget.hyperlink_cells_remaining == 0
            {
                break;
            }
        }
    }

    // Track rows covered by vertical merges whose origin row exists so continuation borders stay intact.
    let mut vmerge_targets: HashMap<usize, Vec<usize>> = HashMap::new();
    'merge_targets: for m in &merges {
        if m.r1 > m.r0 && m.r1 - m.r0 <= 1000 {
            for r in (m.r0 + 1)..=m.r1 {
                if structure_budget.vmerge_targets_remaining == 0 {
                    break 'merge_targets;
                }
                vmerge_targets.entry(r).or_default().push(m.r0);
                structure_budget.vmerge_targets_remaining -= 1;
            }
        }
    }

    let mut rows: Vec<XlsxRow> = Vec::new();
    let mut seen_non_empty_rows: HashSet<usize> = HashSet::new();
    let mut max_col_seen = 0usize;
    let mut has_any_cell = false;
    let mut truncated_rows = false;
    let mut truncated_cols = false;

    if let Some(sheet_data) = doc.descendants().find(|n| tag_is(*n, "sheetData")) {
        let mut prev_row_num = 0usize;
        for (idx, row_el) in sheet_data
            .children()
            .filter(|n| tag_is(*n, "row"))
            .enumerate()
        {
            if idx % 256 == 0 && is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            let parsed_row_num = attr_local(row_el, "r").and_then(|s| s.parse::<usize>().ok());
            let excel_row_num = match parsed_row_num {
                Some(n) if (1..=MAX_XLSX_EXCEL_ROWS).contains(&n) => n,
                Some(n) if n > MAX_XLSX_EXCEL_ROWS => {
                    truncated_rows = true;
                    break;
                }
                _ => match prev_row_num.checked_add(1) {
                    Some(n) if n <= MAX_XLSX_EXCEL_ROWS => n,
                    _ => {
                        truncated_rows = true;
                        break;
                    }
                },
            };
            prev_row_num = excel_row_num;
            let row_0 = excel_row_num - 1;

            let mut cells: HashMap<usize, Arc<str>> = HashMap::new();
            let mut next_col = 0usize;
            for c_el in row_el.children().filter(|n| tag_is(*n, "c")) {
                let col = attr_local(c_el, "r")
                    .and_then(parse_cell_col)
                    .unwrap_or(next_col);
                next_col = col.saturating_add(1);
                if col >= MAX_XLSX_COLUMNS {
                    truncated_cols = true;
                    continue;
                }
                let val = extract_cell_value(c_el, shared_strings, cell_styles, date1904);
                let normalized = normalize_cell_text(&val);
                if normalized.is_empty() {
                    continue;
                }
                let limited = text_budget.take(&normalized, MAX_XLSX_CELL_TEXT_BYTES);
                if limited.is_empty() {
                    continue;
                }
                let text: Arc<str> = match &normalized {
                    Cow::Borrowed(_) if limited.len() == val.len() => val.clone(),
                    _ => Arc::from(limited),
                };
                if col >= max_col_seen {
                    max_col_seen = col + 1;
                }
                has_any_cell = true;
                cells.insert(col, text);
            }

            let keep_for_vmerge = vmerge_targets
                .get(&row_0)
                .is_some_and(|origins| origins.iter().any(|o| seen_non_empty_rows.contains(o)));
            if cells.is_empty() && !keep_for_vmerge {
                continue;
            }
            if !cells.is_empty() {
                seen_non_empty_rows.insert(row_0);
            }

            if rows.len() >= MAX_XLSX_ROWS_PER_SHEET {
                truncated_rows = true;
                break;
            }
            rows.push(XlsxRow {
                excel_row_num,
                cells,
            });
        }
    }

    let col_count = if has_any_cell {
        // Expand col_count to cover any horizontal merge attached to visible columns.
        let mut c_max = max_col_seen;
        for m in &merges {
            if seen_non_empty_rows.contains(&m.r0) && m.c1 + 1 > c_max {
                c_max = (m.c1 + 1).min(MAX_XLSX_COLUMNS);
            }
        }
        c_max.min(MAX_XLSX_COLUMNS)
    } else {
        0
    };

    if col_count == 0 {
        return Ok(ParsedSheet {
            name: sheet_meta.name.clone(),
            header: Vec::new(),
            promoted_header: false,
            rows: Vec::new(),
            col_count: 0,
            merges: Vec::new(),
            hyperlinks,
            truncated_rows,
            truncated_cols,
            truncated_text: text_budget.truncated,
        });
    }

    let first_row_0 = rows[0].excel_row_num.saturating_sub(1);
    let first_row_has_merge = merges
        .iter()
        .any(|m| m.r0 <= first_row_0 && first_row_0 <= m.r1 && (m.c1 > m.c0 || m.r1 > m.r0));

    let (header, promoted_header) = if rows.len() >= 2 && !first_row_has_merge {
        let first = rows.remove(0);
        let hdr = (0..col_count)
            .map(|c| {
                first
                    .cells
                    .get(&c)
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| excel_col_label(c))
            })
            .collect();
        (hdr, true)
    } else {
        let hdr = (0..col_count).map(excel_col_label).collect();
        (hdr, false)
    };

    Ok(ParsedSheet {
        name: sheet_meta.name.clone(),
        header,
        promoted_header,
        rows,
        col_count,
        merges,
        hyperlinks,
        truncated_rows,
        truncated_cols,
        truncated_text: text_budget.truncated,
    })
}

fn extract_cell_value(
    cell: Node<'_, '_>,
    shared_strings: &[Arc<str>],
    cell_styles: &[CellNumberKind],
    date1904: bool,
) -> Arc<str> {
    let cell_type = attr_local(cell, "t").unwrap_or("n");
    match cell_type {
        "s" => cell
            .children()
            .find(|n| tag_is(*n, "v"))
            .and_then(|n| n.text())
            .and_then(|s| s.trim().parse::<usize>().ok())
            .and_then(|idx| shared_strings.get(idx))
            .cloned()
            .unwrap_or_else(|| Arc::from("")),
        "inlineStr" => Arc::from(
            cell.children()
                .find(|n| tag_is(*n, "is"))
                .map(extract_si_text)
                .unwrap_or_default(),
        ),
        "str" | "e" => Arc::from(
            cell.children()
                .find(|n| tag_is(*n, "v"))
                .and_then(|n| n.text())
                .unwrap_or(""),
        ),
        "b" => match cell
            .children()
            .find(|n| tag_is(*n, "v"))
            .and_then(|n| n.text())
            .map(str::trim)
        {
            Some("1") | Some("true") => Arc::from("TRUE"),
            Some("0") | Some("false") => Arc::from("FALSE"),
            Some(other) => Arc::from(other),
            None => Arc::from(""),
        },
        _ => {
            let v_opt = cell
                .children()
                .find(|n| tag_is(*n, "v"))
                .and_then(|n| n.text())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(raw_v) = v_opt {
                let style_idx = attr_local(cell, "s")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                let kind = cell_styles
                    .get(style_idx)
                    .copied()
                    .unwrap_or(CellNumberKind::General);
                Arc::from(format_numeric_cell(raw_v, kind, date1904))
            } else if let Some(formula) = cell
                .children()
                .find(|n| tag_is(*n, "f"))
                .and_then(|n| n.text())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Arc::from(format!("={formula}"))
            } else {
                Arc::from("")
            }
        }
    }
}

fn format_numeric_cell(raw: &str, kind: CellNumberKind, date1904: bool) -> String {
    let Ok(val) = raw.parse::<f64>() else {
        return raw.to_string();
    };
    if !val.is_finite() {
        return raw.to_string();
    }
    match kind {
        CellNumberKind::Date => {
            format_excel_serial(val, date1904, true, false).unwrap_or_else(|| raw.to_string())
        }
        CellNumberKind::Time => {
            format_excel_serial(val, date1904, false, true).unwrap_or_else(|| raw.to_string())
        }
        CellNumberKind::DateTime => {
            format_excel_serial(val, date1904, true, true).unwrap_or_else(|| raw.to_string())
        }
        CellNumberKind::Percent => {
            let scaled = val * 100.0;
            let trimmed = trim_decimal_zeros(&format!("{scaled:.6}"));
            format!("{trimmed}%")
        }
        CellNumberKind::General => {
            let needs_cleanup = raw.contains(['e', 'E'])
                || raw
                    .split_once('.')
                    .is_some_and(|(_, frac)| frac.len() >= 10);
            if needs_cleanup && val.abs() < 1e15 && val.abs() >= 1e-6 {
                trim_decimal_zeros(&format!("{val:.10}"))
            } else {
                raw.to_string()
            }
        }
    }
}

fn trim_decimal_zeros(formatted: &str) -> String {
    if !formatted.contains('.') {
        return formatted.to_string();
    }
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Convert Excel serial number into `YYYY-MM-DD`, `HH:MM(:SS)`, or `YYYY-MM-DD HH:MM(:SS)`.
fn format_excel_serial(
    serial: f64,
    date1904: bool,
    show_date: bool,
    show_time: bool,
) -> Option<String> {
    if serial < 0.0 || serial > 2_958_465.999 {
        return None;
    }
    let whole_days = serial.floor() as i64;
    let frac = serial - whole_days as f64;
    let mut total_secs = (frac * 86_400.0).round() as i64;
    let mut day_offset = whole_days;
    if total_secs >= 86_400 {
        total_secs -= 86_400;
        day_offset += 1;
    }

    let hh = total_secs / 3600;
    let mm = (total_secs % 3600) / 60;
    let ss = total_secs % 60;

    let time_str = if ss > 0 {
        format!("{hh:02}:{mm:02}:{ss:02}")
    } else {
        format!("{hh:02}:{mm:02}")
    };

    if !show_date && show_time {
        return Some(time_str);
    }

    let date_str = if !date1904 && day_offset == 60 {
        // Lotus 1-2-3 leap year bug preserved by Excel 1900 date system.
        "1900-02-29".to_string()
    } else {
        // Unix epoch (1970-01-01) offsets:
        // 1899-12-30 -> -25569, 1899-12-31 -> -25568, 1904-01-01 -> -24107
        let epoch_days = if date1904 {
            day_offset - 24_107
        } else if day_offset < 60 {
            day_offset - 25_568
        } else {
            day_offset - 25_569
        };
        let (y, m, d) = civil_from_days(epoch_days);
        format!("{y:04}-{m:02}-{d:02}")
    };

    if show_date && show_time {
        Some(format!("{date_str} {time_str}"))
    } else {
        Some(date_str)
    }
}

/// Howard Hinnant's Gregorian calendar conversion from days since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (y + i64::from(m <= 2), m as u32, d as u32)
}

fn excel_col_label(mut col_0based: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (col_0based % 26) as u8) as char);
        if col_0based < 26 {
            break;
        }
        col_0based = col_0based / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

fn parse_cell_col(reference: &str) -> Option<usize> {
    let mut col = 0usize;
    let mut seen = false;
    for b in reference.bytes() {
        if b.is_ascii_alphabetic() {
            let val = (b.to_ascii_uppercase() - b'A') as usize + 1;
            col = col.checked_mul(26)?.checked_add(val)?;
            seen = true;
        } else {
            break;
        }
    }
    seen.then(|| col.saturating_sub(1))
}

fn parse_cell_ref(reference: &str) -> Option<(usize, usize)> {
    let trimmed = reference.trim().trim_start_matches('$');
    let mut col_part = String::new();
    let mut row_part = String::new();
    let mut in_row = false;
    for ch in trimmed.chars() {
        if ch == '$' {
            continue;
        }
        if !in_row && ch.is_ascii_alphabetic() {
            col_part.push(ch);
        } else if ch.is_ascii_digit() {
            in_row = true;
            row_part.push(ch);
        } else {
            return None;
        }
    }
    let col = parse_cell_col(&col_part)?;
    let row_1 = row_part.parse::<usize>().ok()?;
    if row_1 == 0 {
        return None;
    }
    Some((row_1 - 1, col))
}

fn parse_cell_range(raw: &str) -> Option<CellRange> {
    let trimmed = raw.trim();
    if let Some((a, b)) = trimmed.split_once(':') {
        let (ra, ca) = parse_cell_ref(a)?;
        let (rb, cb) = parse_cell_ref(b)?;
        Some(CellRange {
            r0: ra.min(rb),
            c0: ca.min(cb),
            r1: ra.max(rb),
            c1: ca.max(cb),
        })
    } else {
        let (r, c) = parse_cell_ref(trimmed)?;
        Some(CellRange {
            r0: r,
            c0: c,
            r1: r,
            c1: c,
        })
    }
}

struct RelTarget {
    target: String,
    rel_type: String,
    is_external: bool,
}

fn read_relationships<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &XlsxArchiveIndex,
    rels_path: &str,
    base_dir: &str,
    budget: &mut XmlBudget,
) -> HashMap<String, RelTarget> {
    let mut map = HashMap::new();
    let Ok(Some(bytes)) =
        read_zip_entry_optional(archive, index, rels_path, 2 * 1024 * 1024, budget)
    else {
        return map;
    };
    let (xml, _) = decode_text_bytes(&bytes);
    let Ok(doc) = parse_xml_strict(&xml, rels_path) else {
        return map;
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
        let target = if is_external {
            raw_target.trim().to_string()
        } else {
            resolve_zip_relative(base_dir, raw_target)
        };
        map.insert(
            id.to_string(),
            RelTarget {
                target,
                rel_type,
                is_external,
            },
        );
    }
    map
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
    crate::epub::check_xml_nesting_depth(clean, MAX_XLSX_XML_DEPTH, MAX_XLSX_XML_NODES, label)?;
    Document::parse_with_options(
        clean,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_XLSX_XML_NODES,
        },
    )
    .map_err(|err| CoreError::Render(format!("解析 XLSX XML（{label}）失败：{err}")))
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

fn read_zip_entry_optional<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &XlsxArchiveIndex,
    entry_path: &str,
    entry_cap: u64,
    budget: &mut XmlBudget,
) -> Result<Option<Vec<u8>>, CoreError> {
    let Some((norm, actual)) = index.resolve_actual(entry_path) else {
        return Ok(None);
    };
    let effective_cap = entry_cap.min(budget.remaining());
    let entry = archive
        .by_name(&actual)
        .map_err(|err| CoreError::Render(format!("无法打开 XLSX 条目 `{norm}`：{err}")))?;
    let bytes = read_zip_file_bounded(entry, &norm, effective_cap)?;
    budget.charge(bytes.len() as u64, &norm)?;
    Ok(Some(bytes))
}

fn read_zip_entry_bounded<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: &XlsxArchiveIndex,
    entry_path: &str,
    entry_cap: u64,
    budget: &mut XmlBudget,
) -> Result<Vec<u8>, CoreError> {
    read_zip_entry_optional(archive, index, entry_path, entry_cap, budget)?
        .ok_or_else(|| CoreError::NotFound(entry_path.to_string()))
}

fn read_zip_file_bounded<R: Read>(
    entry: zip::read::ZipFile<'_, R>,
    display_path: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, CoreError> {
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
    Ok(buf)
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
    fn parses_multi_sheet_shared_strings_dates_merges_and_hyperlinks() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("report.xlsx");

        let workbook = r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <sheets>
                <sheet name="Q1 销售" sheetId="1" r:id="rId1"/>
                <sheet name="隐藏表" sheetId="2" state="hidden" r:id="rId2"/>
                <sheet name="Links" sheetId="3" r:id="rId3"/>
            </sheets>
        </workbook>"#.as_bytes();
        let wb_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
            <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
            <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet3.xml"/>
        </Relationships>"#;
        let shared = r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
            <si><t>项目</t></si>
            <si><t>日期</t></si>
            <si><t>占比</t></si>
            <si><r><t>留白</t></r><r><t> Reed</t></r><rPh sb="0" eb="2"><t>liubai</t></rPh></si>
            <si><t>官网</t></si>
        </sst>"#
            .as_bytes();
        let styles =
            br#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
            <cellXfs>
                <xf numFmtId="0"/>
                <xf numFmtId="14"/>
                <xf numFmtId="10"/>
            </cellXfs>
        </styleSheet>"#;
        // 45292 -> 2024-01-01
        let sheet1 = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
            <sheetData>
                <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c></row>
                <row r="2"><c r="A2" t="s"><v>3</v></c><c r="B2" s="1"><v>45292</v></c><c r="C2" s="2"><v>0.255</v></c></row>
                <row r="3"><c r="A3" t="inlineStr"><is><t>汇总备注</t></is></c><c r="C3"><v>42</v></c></row>
            </sheetData>
            <mergeCells><mergeCell ref="A3:B3"/></mergeCells>
        </worksheet>"#.as_bytes();
        let sheet2 = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="str"><v>secret</v></c></row></sheetData></worksheet>"#;
        let sheet3 = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <sheetData>
                <row r="1"><c r="A1" t="s"><v>4</v></c></row>
                <row r="2"><c r="A2" t="str"><v>GitHub</v></c></row>
            </sheetData>
            <hyperlinks>
                <hyperlink ref="A2" r:id="h1"/>
            </hyperlinks>
        </worksheet>"#;
        let sheet3_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="h1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://github.com/LORdDuk/reed" TargetMode="External"/>
        </Relationships>"#;

        write_zip(
            &path,
            &[
                ("xl/workbook.xml", workbook),
                ("xl/_rels/workbook.xml.rels", wb_rels),
                ("xl/sharedStrings.xml", shared),
                ("xl/styles.xml", styles),
                ("xl/worksheets/sheet1.xml", sheet1),
                ("xl/worksheets/sheet2.xml", sheet2),
                ("xl/worksheets/sheet3.xml", sheet3),
                ("xl/worksheets/_rels/sheet3.xml.rels", sheet3_rels),
            ],
        );

        let doc = parse_xlsx_file(&path, Some(0)).unwrap();
        assert_eq!(doc.format, DocumentFormat::Xlsx);
        assert!(doc.html.contains("reed-xlsx-sheets"));
        assert!(doc.html.contains("Q1 销售"));
        assert!(!doc.html.contains("隐藏表"));
        assert!(doc.html.contains("留白 Reed"));
        assert!(!doc.html.contains("liubai"), "phonetic rPh must be ignored");
        assert!(doc.html.contains("2024-01-01"));
        assert!(doc.html.contains("25.5%"));
        assert!(doc.html.contains("colspan=\"2\" data-col-span=\"2\""));
        let sec = doc.section.expect("multi-sheet must paginate");
        assert_eq!(sec.total, 2);

        let doc_links = parse_xlsx_file(&path, Some(1)).unwrap();
        assert!(doc_links
            .html
            .contains("<a href=\"https://github.com/LORdDuk/reed\">GitHub</a>"));

        let (_, search_sections, _) = extract_xlsx_searchable_sections(&path, &|| false).unwrap();
        assert_eq!(search_sections.len(), 2);
        assert!(search_sections[0].text.contains("留白 Reed"));
        assert!(search_sections[0].text.contains("2024-01-01"));
        assert!(search_sections[1].text.contains("GitHub"));
    }

    #[test]
    fn handles_sparse_rows_vertical_merges_and_blocks_unsafe_links() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("sparse.xlsx");

        let workbook = br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <sheets><sheet name="S1" sheetId="1" r:id="rId1"/></sheets>
        </workbook>"#;
        let wb_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
        </Relationships>"#;
        let sheet1 = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <sheetData>
                <row r="1"><c r="A1" t="str"><v>Group</v></c><c r="B1" t="str"><v>Val</v></c></row>
                <row r="2"><c r="A2" t="str"><v>Alpha</v></c><c r="B2"><v>1</v></c></row>
                <row r="3"><c r="B3"><v>2</v></c></row>
                <row r="1048576"><c r="A1048576" t="str"><v>Last</v></c><c r="B1048576" t="str"><v>&lt;script&gt;x&lt;/script&gt;</v></c></row>
            </sheetData>
            <mergeCells><mergeCell ref="A2:A3"/></mergeCells>
            <hyperlinks>
                <hyperlink ref="B2" r:id="bad"/>
            </hyperlinks>
        </worksheet>"#;
        let sheet1_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="bad" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="javascript:alert(1)" TargetMode="External"/>
        </Relationships>"#;

        write_zip(
            &path,
            &[
                ("xl/workbook.xml", workbook),
                ("xl/_rels/workbook.xml.rels", wb_rels),
                ("xl/worksheets/sheet1.xml", sheet1),
                ("xl/worksheets/_rels/sheet1.xml.rels", sheet1_rels),
            ],
        );

        let doc = parse_xlsx_file(&path, None).unwrap();
        assert!(doc.section.is_none());
        assert_eq!(doc.stats.lines, 4);
        assert!(doc.html.contains("reed-merged-vcont"));
        assert!(
            !doc.html.contains("rowspan="),
            "must not emit rowspan in sortable table"
        );
        assert!(doc.html.contains(">1048576</td>"));
        assert!(doc.html.contains("&lt;script&gt;x&lt;/script&gt;"));
        assert!(!doc.html.contains("javascript:"));
    }

    #[test]
    fn rejects_dtd_xml_bombs_and_supports_1904_dates() {
        assert_eq!(
            format_excel_serial(0.0, true, true, false).as_deref(),
            Some("1904-01-01")
        );
        assert_eq!(
            format_excel_serial(60.0, false, true, false).as_deref(),
            Some("1900-02-29")
        );
        assert_eq!(
            format_excel_serial(45292.5, false, true, true).as_deref(),
            Some("2024-01-01 12:00")
        );

        let temp = TempDir::new().unwrap();
        let path = temp.path().join("dtd.xlsx");
        let evil = br#"<!DOCTYPE foo [<!ENTITY x "boom">]><workbook/>"#;
        write_zip(&path, &[("xl/workbook.xml", evil)]);
        assert!(parse_xlsx_file(&path, None).is_err());
    }

    fn minimal_workbook(sheets: &[(&str, &str)]) -> (String, String) {
        let mut sheet_entries = String::new();
        let mut rel_entries = String::new();
        for (i, (name, _)) in sheets.iter().enumerate() {
            let n = i + 1;
            sheet_entries.push_str(&format!(
                r#"<sheet name="{name}" sheetId="{n}" r:id="rId{n}"/>"#
            ));
            rel_entries.push_str(&format!(
                r#"<Relationship Id="rId{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{n}.xml"/>"#
            ));
        }
        (
            format!(
                r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{sheet_entries}</sheets></workbook>"#
            ),
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rel_entries}</Relationships>"#
            ),
        )
    }

    #[test]
    fn hyperlink_ranges_and_row_numbers_never_loop_or_overflow() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("bounded.xlsx");
        let workbook = br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
        let wb_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
        // ZZ is beyond MAX_XLSX_COLUMNS (256); the old nested loop spun to usize::MAX on this.
        let sheet = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <sheetData>
                <row r="1"><c r="A1" t="str"><v>LinkCell</v></c></row>
                <row r="18446744073709551615"><c r="A18446744073709551615" t="str"><v>FarRow</v></c></row>
                <row><c r="A2" t="str"><v>AfterOverflow</v></c></row>
            </sheetData>
            <hyperlinks>
                <hyperlink ref="ZZ1:ZZ18446744073709551615" r:id="h1"/>
                <hyperlink ref="A1:A18446744073709551615" r:id="h1"/>
            </hyperlinks>
        </worksheet>"#;
        let sheet_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="h1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com" TargetMode="External"/></Relationships>"#;
        write_zip(
            &path,
            &[
                ("xl/workbook.xml", workbook),
                ("xl/_rels/workbook.xml.rels", wb_rels),
                ("xl/worksheets/sheet1.xml", sheet),
                ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels),
            ],
        );
        let doc = parse_xlsx_file(&path, None).expect("bounded workbook parses");
        assert!(doc.html.contains("LinkCell"));
        assert!(!doc.html.contains("FarRow"));
        assert!(doc.html.contains("href=\"https://example.com\""));
        assert!(extract_xlsx_searchable_sections(&path, &|| false).is_ok());
    }

    #[test]
    fn text_budget_and_shared_string_amplification_are_bounded() {
        let mut budget = TextBudget::new(100);
        assert_eq!(budget.take(&"x".repeat(80), 1000).len(), 80);
        assert!(!budget.truncated);
        assert_eq!(budget.take(&"y".repeat(80), 1000).len(), 20);
        assert!(budget.truncated);
        assert_eq!(budget.take("zzz", 1000), "");

        // Never cut a multi-byte UTF-8 character in half.
        let mut utf8_budget = TextBudget::new(4);
        assert_eq!(utf8_budget.take("中文中文", 32 * 1024), "中");
        assert!(utf8_budget.truncated);
        assert_eq!(truncate_utf8("中文中文", 4), "中");

        let temp = TempDir::new().unwrap();
        let path = temp.path().join("amplify.xlsx");
        let huge = "A".repeat(200_000);
        let shared = format!(
            r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>{huge}</t></si></sst>"#
        );
        let (wb, wb_rels) = minimal_workbook(&[("S", "sheet1.xml")]);
        let mut rows = String::new();
        for r in 1..=8 {
            rows.push_str(&format!(
                r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c><c r="B{r}" t="s"><v>0</v></c></row>"#
            ));
        }
        let sheet = format!(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#
        );
        write_zip(
            &path,
            &[
                ("xl/workbook.xml", wb.as_bytes()),
                ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
                ("xl/sharedStrings.xml", shared.as_bytes()),
                ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
            ],
        );
        let doc = parse_xlsx_file(&path, None).expect("amplified workbook parses");
        // 16 cells × 32 KiB cap, not 16 × 200 KB.
        assert!(doc.html.len() < 2 * 1024 * 1024);
        assert!(doc.html.contains(&"A".repeat(MAX_XLSX_CELL_TEXT_BYTES)));
        assert!(!doc.html.contains(&"A".repeat(MAX_XLSX_CELL_TEXT_BYTES + 1)));
        assert!(doc.stats.chars <= MAX_XLSX_TOTAL_TEXT_BYTES);

        let (_, sections, _) = extract_xlsx_searchable_sections(&path, &|| false).unwrap();
        assert_eq!(sections.len(), 1);
        assert!(sections[0].text.len() < 2 * 1024 * 1024);
        assert!(sections[0]
            .text
            .contains(&"A".repeat(MAX_XLSX_CELL_TEXT_BYTES)));
    }

    #[test]
    fn shared_string_references_hit_global_text_budget() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("global_cap.xlsx");
        let huge = "B".repeat(40_000);
        let shared = format!(
            r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>{huge}</t></si></sst>"#
        );
        let (wb, wb_rels) = minimal_workbook(&[("S", "sheet1.xml")]);
        // 30 rows × 40 cols = 1200 cells × 32 KiB logical = 38.4 MiB > 32 MiB budget.
        let mut rows = String::new();
        for r in 1..=30 {
            rows.push_str(&format!(r#"<row r="{r}">"#));
            for c in 0..40 {
                let label = excel_col_label(c);
                rows.push_str(&format!(r#"<c r="{label}{r}" t="s"><v>0</v></c>"#));
            }
            rows.push_str("</row>");
        }
        let sheet = format!(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#
        );
        write_zip(
            &path,
            &[
                ("xl/workbook.xml", wb.as_bytes()),
                ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
                ("xl/sharedStrings.xml", shared.as_bytes()),
                ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
            ],
        );
        let doc = parse_xlsx_file(&path, None).expect("globally capped workbook parses");
        assert!(doc.stats.chars <= MAX_XLSX_TOTAL_TEXT_BYTES);
        assert!(doc.html.contains("文本内容超过安全上限已截断"));
        assert!(doc.html.len() < 40 * 1024 * 1024);
    }

    #[test]
    fn merge_and_hyperlink_collections_have_global_limits() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("many_merges.xlsx");
        let (wb, wb_rels) = minimal_workbook(&[("S", "sheet1.xml")]);
        let mut merges = String::new();
        for r in 1..=5_000 {
            merges.push_str(&format!(r#"<mergeCell ref="A{r}:B{r}"/>"#));
        }
        let mut links = String::new();
        for r in 1..=17_000 {
            links.push_str(&format!(r#"<hyperlink ref="A{r}" r:id="h1"/>"#));
        }
        let sheet = format!(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
                <sheetData><row r="1"><c r="A1" t="str"><v>Data</v></c></row></sheetData>
                <mergeCells>{merges}</mergeCells>
                <hyperlinks>{links}</hyperlinks>
            </worksheet>"#
        );
        let sheet_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="h1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com" TargetMode="External"/></Relationships>"#;
        write_zip(
            &path,
            &[
                ("xl/workbook.xml", wb.as_bytes()),
                ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
                ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
                ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels),
            ],
        );
        let doc = parse_xlsx_file(&path, None).expect("large merge/hyperlink collections parse");
        assert!(doc.html.contains("Data"));

        let single_cell = [CellRange {
            r0: 0,
            c0: 0,
            r1: 1,
            c1: 2,
        }];
        let lookup0 = build_merge_lookup(&single_cell, 0, 0);
        assert!(lookup0.contains_key(&(0, 0)));
        assert!(
            !lookup0.contains_key(&(1, 0)),
            "rows outside slice are omitted"
        );
        let lookup1 = build_merge_lookup(&single_cell, 1, 1);
        assert!(lookup1.contains_key(&(1, 0)));
        assert!(!lookup1.contains_key(&(0, 0)));

        let many: Vec<CellRange> = (0..40)
            .map(|i| CellRange {
                r0: i * 100,
                c0: 0,
                r1: i * 100 + 99,
                c1: 49,
            })
            .collect();
        let capped = build_merge_lookup(&many, 0, 100_000);
        assert!(capped.len() <= MAX_XLSX_MERGE_LOOKUP_CELLS);
    }

    #[test]
    fn attr_rel_id_prefers_strict_relationships_namespace_for_sheets() {
        let doc = Document::parse(
            r#"<sheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships" name="S" id="plain" r:id="rId9"/>"#,
        )
        .unwrap();
        assert_eq!(attr_rel_id(doc.root_element()), Some("rId9"));

        let temp = TempDir::new().unwrap();
        let path = temp.path().join("strict.xlsx");
        let workbook = br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships"><sheets><sheet name="StrictSheet" sheetId="1" id="256" r:id="rId9"/></sheets></workbook>"#;
        let wb_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
        let sheet = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="str"><v>StrictData</v></c></row></sheetData></worksheet>"#;
        write_zip(
            &path,
            &[
                ("xl/workbook.xml", workbook),
                ("xl/_rels/workbook.xml.rels", wb_rels),
                ("xl/worksheets/sheet1.xml", sheet),
            ],
        );
        let doc = parse_xlsx_file(&path, None).expect("strict workbook parses");
        assert!(doc.html.contains("StrictSheet"));
        assert!(doc.html.contains("StrictData"));
    }

    #[test]
    fn synthetic_header_sourcepos_and_horizontal_merge_col_count_align_with_search() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("headers.xlsx");
        let workbook = br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>
            <sheet name="Merged" sheetId="1" r:id="rId1"/>
            <sheet name="Promoted" sheetId="2" r:id="rId2"/>
        </sheets></workbook>"#;
        let wb_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
            <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
        </Relationships>"#;
        // Horizontal-only merge A1:C1: must expand col_count to 3.
        let sheet1 = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
            <row r="1"><c r="A1" t="str"><v>MergedHead</v></c></row>
            <row r="2"><c r="A2" t="str"><v>row2a</v></c><c r="B2" t="str"><v>row2b</v></c></row>
        </sheetData><mergeCells><mergeCell ref="A1:C1"/></mergeCells></worksheet>"#;
        let sheet2 = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
            <row r="1"><c r="A1" t="str"><v>H1</v></c><c r="B1" t="str"><v>H2</v></c></row>
            <row r="2"><c r="A2" t="str"><v>D1</v></c><c r="B2" t="str"><v>D2</v></c></row>
        </sheetData></worksheet>"#;
        write_zip(
            &path,
            &[
                ("xl/workbook.xml", workbook),
                ("xl/_rels/workbook.xml.rels", wb_rels),
                ("xl/worksheets/sheet1.xml", sheet1),
                ("xl/worksheets/sheet2.xml", sheet2),
            ],
        );

        let doc = parse_xlsx_file(&path, Some(0)).expect("merged sheet parses");
        assert!(
            doc.html.contains("colspan=\"3\" data-col-span=\"3\""),
            "horizontal merge must count toward col_count: {}",
            doc.html
        );
        assert!(doc.html.contains("data-col-index=\"2\">C</th>"));
        assert!(doc.html.contains("<thead><tr data-sourcepos=\"0:1-0:1\">"));
        assert!(doc
            .html
            .contains("<tr data-sourcepos=\"1:1-1:1\" data-row-index=\"0\">"));
        assert!(doc
            .html
            .contains("<tr data-sourcepos=\"2:1-2:1\" data-row-index=\"1\">"));

        let doc2 = parse_xlsx_file(&path, Some(1)).expect("promoted sheet parses");
        assert!(doc2.html.contains("<thead><tr data-sourcepos=\"1:1-1:1\">"));
        assert!(doc2
            .html
            .contains("<tr data-sourcepos=\"2:1-2:1\" data-row-index=\"0\">"));

        let (_, sections, _) = extract_xlsx_searchable_sections(&path, &|| false).unwrap();
        assert_eq!(sections.len(), 2);
        let merged_lines: Vec<&str> = sections[0].text.lines().collect();
        assert_eq!(merged_lines[0], "MergedHead\t\t");
        assert_eq!(merged_lines[1], "row2a\trow2b\t");
        let promoted_lines: Vec<&str> = sections[1].text.lines().collect();
        assert_eq!(promoted_lines[0], "H1\tH2");
        assert_eq!(promoted_lines[1], "D1\tD2");
        let hit_line = sections[1].start_line + 1;
        assert_eq!(hit_line, 2);
    }
}
