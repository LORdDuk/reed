use std::fmt::Write as _;
use std::path::Path;

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::format::{is_tsv_file, DocumentFormat};
use crate::markdown::{
    compute_reading_minutes, compute_stats, DocumentSectionInfo, DocumentStats, RenderedDocument,
    TocItem,
};
use crate::plaintext::{decode_text_bytes, escape_html_with_links, TxtSearchSection};
use crate::workspace::normalize_display_path;

pub const MAX_TABULAR_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_TABULAR_ROWS: usize = 200_000;
pub const MAX_TABULAR_COLUMNS: usize = 256;
pub const TABULAR_ROWS_PER_SECTION: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabularRow {
    pub source_line: usize,
    pub cells: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTable {
    pub delimiter_label: &'static str,
    pub header: Vec<String>,
    pub rows: Vec<TabularRow>,
    pub col_count: usize,
    pub truncated_rows: bool,
    pub truncated_cols: bool,
}

/// Stream-parse RFC 4180 delimited text (`','` for CSV, `'\t'` for TSV) with bounded memory limits.
pub fn parse_delimited_records(text: &str, delimiter: u8) -> ParsedTable {
    let delim_char = delimiter as char;
    let delimiter_label = if delimiter == b'\t' { "TSV" } else { "CSV" };
    let mut raw_rows: Vec<TabularRow> = Vec::new();
    let mut truncated_rows = false;
    let mut truncated_cols = false;
    let mut max_cols = 0usize;

    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut line_num = 1usize;

    while i < bytes.len() {
        // Skip completely empty trailing/blank lines.
        if bytes[i] == b'\n' {
            i += 1;
            line_num += 1;
            continue;
        }
        if bytes[i] == b'\r' {
            i += 1;
            if bytes.get(i) == Some(&b'\n') {
                i += 1;
            }
            line_num += 1;
            continue;
        }

        if raw_rows.len() > MAX_TABULAR_ROWS {
            truncated_rows = true;
            break;
        }

        let row_start_line = line_num;
        let mut cells: Vec<String> = Vec::new();
        let mut row_done = false;

        while !row_done {
            let mut field = String::new();
            let capture_field = cells.len() < MAX_TABULAR_COLUMNS;

            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
                let mut seg_start = i;
                while i < bytes.len() {
                    let b = bytes[i];
                    if b == b'"' {
                        if capture_field {
                            field.push_str(&text[seg_start..i]);
                        }
                        if bytes.get(i + 1) == Some(&b'"') {
                            if capture_field {
                                field.push('"');
                            }
                            i += 2;
                            seg_start = i;
                        } else {
                            i += 1;
                            seg_start = i;
                            break;
                        }
                    } else if b == b'\n' {
                        line_num += 1;
                        i += 1;
                    } else if b == b'\r' {
                        if capture_field {
                            field.push_str(&text[seg_start..i]);
                            field.push('\n');
                        }
                        i += 1;
                        if bytes.get(i) == Some(&b'\n') {
                            i += 1;
                        }
                        line_num += 1;
                        seg_start = i;
                    } else {
                        i += 1;
                    }
                }
                if seg_start < i && capture_field {
                    // Only reached if closing quote was missing (EOF).
                    field.push_str(&text[seg_start..i]);
                }
                // Consume trailing bytes until delimiter or end of record.
                let tail_start = i;
                while i < bytes.len()
                    && bytes[i] != delimiter
                    && bytes[i] != b'\n'
                    && bytes[i] != b'\r'
                {
                    i += 1;
                }
                if capture_field && i > tail_start {
                    let tail = &text[tail_start..i];
                    if !tail.trim().is_empty() {
                        field.push_str(tail);
                    }
                }
            } else {
                let start = i;
                while i < bytes.len()
                    && bytes[i] != delimiter
                    && bytes[i] != b'\n'
                    && bytes[i] != b'\r'
                {
                    i += 1;
                }
                if capture_field {
                    field.push_str(&text[start..i]);
                }
            }

            if capture_field {
                cells.push(field);
            } else {
                truncated_cols = true;
            }

            if i >= bytes.len() {
                row_done = true;
            } else if bytes[i] == delimiter {
                i += 1;
                // Keep looping to capture empty trailing field after delimiter.
            } else if bytes[i] == b'\r' {
                i += 1;
                if bytes.get(i) == Some(&b'\n') {
                    i += 1;
                }
                line_num += 1;
                row_done = true;
            } else if bytes[i] == b'\n' {
                i += 1;
                line_num += 1;
                row_done = true;
            } else {
                // Defensive guard against unexpected state.
                let _ = delim_char;
                i += 1;
            }
        }

        if cells.len() > max_cols {
            max_cols = cells.len();
        }
        raw_rows.push(TabularRow {
            source_line: row_start_line,
            cells,
        });
    }

    let mut raw_iter = raw_rows.into_iter();
    let Some(first) = raw_iter.next() else {
        return ParsedTable {
            delimiter_label,
            header: Vec::new(),
            rows: Vec::new(),
            col_count: 0,
            truncated_rows,
            truncated_cols,
        };
    };
    let rows: Vec<TabularRow> = raw_iter.collect();
    let col_count = max_cols.max(first.cells.len());
    let mut header = first.cells;
    header.resize(col_count, String::new());

    // Fallback readable column headers if every header cell is blank.
    if header.iter().all(|h| h.trim().is_empty()) {
        header = (1..=col_count).map(|idx| format!("列 {idx}")).collect();
    }

    ParsedTable {
        delimiter_label,
        header,
        rows,
        col_count,
        truncated_rows,
        truncated_cols,
    }
}

/// Parse CSV/TSV bytes into a paginated `RenderedDocument`.
pub fn parse_tabular_bytes(
    bytes: &[u8],
    path: Option<&Path>,
    requested_section: Option<usize>,
) -> RenderedDocument {
    let delimiter = if path.is_some_and(is_tsv_file) {
        b'\t'
    } else {
        b','
    };
    let (decoded, encoding_label) = decode_text_bytes(bytes);
    let table = parse_delimited_records(&decoded, delimiter);

    let normalized_path = path.map(normalize_display_path);
    let file_name = path
        .and_then(|p| p.file_name())
        .map(|name| name.to_string_lossy().into_owned());
    let title = path
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("Untitled {}", table.delimiter_label));

    let total_data_rows = table.rows.len();
    let total_sections = if total_data_rows == 0 {
        1
    } else {
        total_data_rows.div_ceil(TABULAR_ROWS_PER_SECTION)
    };
    let active_idx = requested_section
        .unwrap_or(0)
        .min(total_sections.saturating_sub(1));

    let mut cjk_chars = 0usize;
    let mut latin_words = 0usize;
    let mut chars = 0usize;
    for cell in table
        .header
        .iter()
        .chain(table.rows.iter().flat_map(|r| r.cells.iter()))
    {
        if cell.is_empty() {
            continue;
        }
        let s = compute_stats(cell);
        cjk_chars = cjk_chars.saturating_add(s.cjk_chars);
        latin_words = latin_words.saturating_add(s.latin_words);
        chars = chars.saturating_add(s.chars);
    }
    let words = cjk_chars.saturating_add(latin_words);
    let stats = DocumentStats {
        lines: if table.col_count == 0 {
            0
        } else {
            total_data_rows + 1
        },
        words,
        chars,
        cjk_chars,
        latin_words,
        reading_minutes: compute_reading_minutes(cjk_chars, latin_words),
    };

    let start_row = active_idx * TABULAR_ROWS_PER_SECTION;
    let end_row = (start_row + TABULAR_ROWS_PER_SECTION).min(total_data_rows);

    let mut html = String::with_capacity(4096);
    if total_sections > 1 {
        let _ = writeln!(
            html,
            "<div id=\"tabular-page-{active_idx}\" class=\"tabular-section-anchor\"></div>"
        );
    }
    if table.col_count == 0 {
        html.push_str("<p class=\"reed-tabular-empty\">空表格文件，暂无数据行。</p>\n");
    } else {
        let _ = write!(
            html,
            "<div class=\"reed-tabular-meta\">{} · 共 {} 行数据 · {} 列",
            table.delimiter_label, total_data_rows, table.col_count
        );
        if table.truncated_rows {
            let _ = write!(html, " · 超过 {MAX_TABULAR_ROWS} 行上限已截断");
        }
        if table.truncated_cols {
            let _ = write!(html, " · 超过 {MAX_TABULAR_COLUMNS} 列上限已截断");
        }
        html.push_str("</div>\n");

        html.push_str("<div class=\"reed-tabular-wrap\">\n<table class=\"reed-tabular-table\">\n<thead><tr data-sourcepos=\"1:1-1:1\">");
        html.push_str("<th class=\"reed-row-num\" scope=\"col\" aria-hidden=\"true\">#</th>");
        for (col_idx, col) in table.header.iter().enumerate() {
            let _ = write!(
                html,
                "<th scope=\"col\" data-col-index=\"{col_idx}\">{}</th>",
                escape_html_text(col)
            );
        }
        html.push_str("</tr></thead>\n<tbody>\n");

        for (offset, row) in table.rows[start_row..end_row].iter().enumerate() {
            let display_row_num = start_row + offset + 1;
            let logical_line = display_row_num + 1;
            let _ = write!(
                html,
                "<tr data-sourcepos=\"{logical_line}:1-{logical_line}:1\" data-row-index=\"{offset}\"><td class=\"reed-row-num\" aria-hidden=\"true\">{display_row_num}</td>",
            );
            for col_idx in 0..table.col_count {
                let cell = row.cells.get(col_idx).map(String::as_str).unwrap_or("");
                if cell.contains('\n') {
                    let _ = write!(
                        html,
                        "<td data-col-index=\"{col_idx}\">{}</td>",
                        escape_html_multiline_with_links(cell)
                    );
                } else {
                    let _ = write!(
                        html,
                        "<td data-col-index=\"{col_idx}\">{}</td>",
                        escape_html_with_links(cell)
                    );
                }
            }
            html.push_str("</tr>\n");
        }
        html.push_str("</tbody>\n</table>\n</div>\n");
    }

    let (section, toc) = if total_sections > 1 {
        let mut items = Vec::with_capacity(total_sections);
        for sec_idx in 0..total_sections {
            let s = sec_idx * TABULAR_ROWS_PER_SECTION + 1;
            let e = ((sec_idx + 1) * TABULAR_ROWS_PER_SECTION).min(total_data_rows);
            items.push(TocItem {
                id: format!("tabular-page-{sec_idx}"),
                level: 1,
                title: format!("第 {s}–{e} 行"),
                line: s + 1,
                section_index: Some(sec_idx),
            });
        }
        let sec_title = items[active_idx].title.clone();
        (
            Some(DocumentSectionInfo {
                section_ids: Vec::new(),
                index: active_idx,
                total: total_sections,
                title: sec_title,
                has_prev: active_idx > 0,
                has_next: active_idx + 1 < total_sections,
            }),
            items,
        )
    } else {
        (None, Vec::new())
    };

    RenderedDocument {
        path: normalized_path,
        file_name,
        title,
        format: DocumentFormat::Tabular,
        encoding: Some(encoding_label.clone()),
        dialect: DialectInfo {
            id: "tabular".to_string(),
            name: format!("{} · {encoding_label}", table.delimiter_label),
            raw_html_policy: RawHtmlPolicy::Omit,
            extensions: vec![table.delimiter_label.to_ascii_lowercase(), encoding_label],
        },
        html,
        toc,
        stats,
        section,
        resource_url: None,
        file_size_bytes: None,
        front_matter: None,
    }
}

/// Extract searchable text sections aligned with paginated CSV/TSV row slices.
pub(crate) fn extract_tabular_searchable_sections(
    bytes: &[u8],
    path: Option<&Path>,
) -> (String, Vec<TxtSearchSection>) {
    let delimiter = if path.is_some_and(is_tsv_file) {
        b'\t'
    } else {
        b','
    };
    let (decoded, _) = decode_text_bytes(bytes);
    let table = parse_delimited_records(&decoded, delimiter);
    let title = path
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("Untitled {}", table.delimiter_label));

    if table.col_count == 0 {
        return (title, Vec::new());
    }

    let total_data_rows = table.rows.len();
    let total_sections = if total_data_rows == 0 {
        1
    } else {
        total_data_rows.div_ceil(TABULAR_ROWS_PER_SECTION)
    };
    let paginated = total_sections > 1;
    let mut sections = Vec::with_capacity(total_sections);

    for sec_idx in 0..total_sections {
        let start = sec_idx * TABULAR_ROWS_PER_SECTION;
        let end = (start + TABULAR_ROWS_PER_SECTION).min(total_data_rows);
        let mut buf = String::new();
        if sec_idx == 0 {
            let header_line = table
                .header
                .iter()
                .map(|c| c.replace('\n', " "))
                .collect::<Vec<_>>()
                .join("\t");
            buf.push_str(&header_line);
            buf.push('\n');
        }
        for row in &table.rows[start..end] {
            let line = row
                .cells
                .iter()
                .map(|c| c.replace('\n', " "))
                .collect::<Vec<_>>()
                .join("\t");
            buf.push_str(&line);
            buf.push('\n');
        }
        let sec_title = if paginated {
            Some(format!("第 {}–{} 行", start + 1, end))
        } else {
            None
        };
        let start_line = if sec_idx == 0 { 1 } else { start + 2 };
        sections.push(TxtSearchSection {
            section_index: paginated.then_some(sec_idx),
            title: sec_title,
            start_line,
            text: buf,
        });
    }

    (title, sections)
}

fn escape_html_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_html_multiline_with_links(input: &str) -> String {
    input
        .split('\n')
        .map(escape_html_with_links)
        .collect::<Vec<_>>()
        .join("<br>")
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::GBK;

    #[test]
    fn parses_rfc4180_quotes_escaped_quotes_and_multiline_cells() {
        let csv = "Name,Note,Score\r\n\"Zhang, San\",\"Says \"\"Hi\"\"\",98\r\n\"Li\nSi\",\"Line 1\r\nLine 2\",85\r\n";
        let doc = parse_tabular_bytes(csv.as_bytes(), Some(Path::new("C:/data/grades.csv")), None);
        assert_eq!(doc.format, DocumentFormat::Tabular);
        assert_eq!(doc.title, "grades");
        assert_eq!(doc.stats.lines, 3);
        assert!(doc.html.contains("Zhang, San"));
        assert!(doc.html.contains("Says &quot;Hi&quot;"));
        assert!(doc.html.contains("Li<br>Si"));
        assert!(doc.html.contains("Line 1<br>Line 2"));
        assert!(doc.section.is_none());
    }

    #[test]
    fn parses_tsv_and_gbk_encoding_cleanly() {
        let raw = "姓名\t城市\n王五\t杭州\n";
        let (gbk_bytes, _, _) = GBK.encode(raw);
        let doc = parse_tabular_bytes(&gbk_bytes, Some(Path::new("C:/data/people.tsv")), None);
        assert_eq!(doc.encoding.as_deref(), Some("GB18030"));
        assert!(doc.html.contains("姓名"));
        assert!(doc.html.contains("杭州"));
        assert!(doc.dialect.name.starts_with("TSV"));
    }

    #[test]
    fn paginates_rows_over_section_limit_and_aligns_search_sections() {
        let mut csv = String::from("id,name\n");
        for i in 1..=620 {
            let _ = writeln!(csv, "{i},item-{i}");
        }
        let doc = parse_tabular_bytes(csv.as_bytes(), Some(Path::new("C:/data/big.csv")), Some(1));
        let sec = doc.section.expect("should paginate");
        assert_eq!(sec.total, 2);
        assert_eq!(sec.index, 1);
        assert_eq!(sec.title, "第 501–620 行");
        assert!(doc.html.contains("id=\"tabular-page-1\""));
        assert!(doc.html.contains("aria-hidden=\"true\">501</td>"));
        assert!(doc.html.contains("data-sourcepos=\"502:1-502:1\""));
        assert!(doc.html.contains("item-501"));
        assert!(!doc.html.contains("item-100<"));

        let (_, search_sections) =
            extract_tabular_searchable_sections(csv.as_bytes(), Some(Path::new("C:/data/big.csv")));
        assert_eq!(search_sections.len(), 2);
        assert_eq!(search_sections[1].section_index, Some(1));
        assert_eq!(search_sections[1].start_line, 502);
        assert!(search_sections[1].text.contains("item-605"));
    }

    #[test]
    fn flattens_multiline_headers_aligns_logical_lines_and_counts_cjk() {
        let csv = "\"姓名\n全称\",备注\n\"张\n三\",你好世界\n\n李四,再见\n";
        let doc = parse_tabular_bytes(csv.as_bytes(), Some(Path::new("C:/data/cn.csv")), None);
        assert!(doc.stats.cjk_chars >= 8);
        assert!(doc.html.contains("data-sourcepos=\"2:1-2:1\""));
        assert!(doc.html.contains("data-sourcepos=\"3:1-3:1\""));
        assert!(doc.html.contains("aria-hidden=\"true\">#</th>"));

        let (_, search_sections) =
            extract_tabular_searchable_sections(csv.as_bytes(), Some(Path::new("C:/data/cn.csv")));
        let lines: Vec<&str> = search_sections[0].text.lines().collect();
        assert_eq!(lines[0], "姓名 全称\t备注");
        assert_eq!(lines[1], "张 三\t你好世界");
        assert_eq!(lines[2], "李四\t再见");
    }

    #[test]
    fn escapes_html_injection_in_cells() {
        let csv = "col\n\"<script>alert(1)</script>\"\n";
        let doc = parse_tabular_bytes(csv.as_bytes(), Some(Path::new("C:/data/xss.csv")), None);
        assert!(!doc.html.contains("<script>"));
        assert!(doc.html.contains("&lt;script&gt;"));
    }

    #[test]
    fn emits_col_and_row_indices_for_interactive_sorting_and_filtering() {
        let csv = "name,score\nAlice,95\nBob,80\n";
        let doc = parse_tabular_bytes(csv.as_bytes(), Some(Path::new("C:/data/s.csv")), None);
        assert!(doc
            .html
            .contains("<th scope=\"col\" data-col-index=\"0\">name</th>"));
        assert!(doc
            .html
            .contains("<th scope=\"col\" data-col-index=\"1\">score</th>"));
        assert!(doc.html.contains("data-row-index=\"0\""));
        assert!(doc.html.contains("data-row-index=\"1\""));
        assert!(doc.html.contains("<td data-col-index=\"1\">95</td>"));
    }

    #[test]
    fn auto_linkifies_urls_in_cells_and_escapes_html() {
        let csv = "name,url\nReed,https://github.com/LORdDuk/reed\nXSS,\"<script>x</script> https://example.com\"\n";
        let doc = parse_tabular_bytes(csv.as_bytes(), Some(Path::new("C:/data/links.csv")), None);
        assert!(doc
            .html
            .contains("<a href=\"https://github.com/LORdDuk/reed\">"));
        assert!(doc.html.contains("<a href=\"https://example.com\">"));
        assert!(!doc.html.contains("<script>"));
        assert!(doc.html.contains("&lt;script&gt;"));
    }
}
