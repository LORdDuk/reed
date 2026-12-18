use std::fmt::Write as _;
use std::path::Path;

use chardetng::EncodingDetector;
use encoding_rs::{Encoding, GB18030, UTF_16BE, UTF_16LE, UTF_8};

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::format::DocumentFormat;
use crate::markdown::{compute_stats, DocumentSectionInfo, RenderedDocument, TocItem};
use crate::workspace::normalize_display_path;

pub const MAX_TXT_BYTES: u64 = 50 * 1024 * 1024;
pub const TXT_SECTION_THRESHOLD_BYTES: usize = 256 * 1024;
pub const TXT_FALLBACK_CHUNK_BYTES: usize = 48 * 1024;

struct TextLine<'a> {
    line_num: usize,
    trimmed: &'a str,
    byte_len: usize,
    heading: Option<(u8, String)>,
}

struct PlannedSection<'a> {
    title: String,
    lines: Vec<&'a TextLine<'a>>,
    start_line: usize,
}

/// Detect encoding (BOM, strict UTF-8, BOM-less UTF-16 heuristic, or `chardetng` with GB18030 upgrade)
/// and normalize line endings to `\n`.
pub fn decode_text_bytes(bytes: &[u8]) -> (String, String) {
    if bytes.is_empty() {
        return (String::new(), "UTF-8".to_string());
    }

    if let Some((encoding, bom_len)) = Encoding::for_bom(bytes) {
        let slice = &bytes[bom_len..];
        let (decoded, _, _) = encoding.decode(slice);
        let label = if encoding == UTF_8 {
            "UTF-8"
        } else if encoding == UTF_16LE {
            "UTF-16LE"
        } else if encoding == UTF_16BE {
            "UTF-16BE"
        } else {
            encoding.name()
        };
        return (normalize_line_endings(&decoded), label.to_string());
    }

    if let Ok(utf8) = std::str::from_utf8(bytes) {
        let clean = utf8.strip_prefix('\u{feff}').unwrap_or(utf8);
        return (normalize_line_endings(clean), "UTF-8".to_string());
    }

    if let Some(utf16_enc) = detect_bomless_utf16(bytes) {
        let (decoded, _) = utf16_enc.decode_without_bom_handling(bytes);
        let label = if utf16_enc == UTF_16LE {
            "UTF-16LE"
        } else {
            "UTF-16BE"
        };
        return (normalize_line_endings(&decoded), label.to_string());
    }

    let sample_len = bytes.len().min(64 * 1024);
    let mut detector = EncodingDetector::new();
    detector.feed(&bytes[..sample_len], bytes.len() == sample_len);
    let guessed = detector.guess(None, true);
    let actual = if guessed == encoding_rs::GBK {
        GB18030
    } else {
        guessed
    };
    let label = if actual == GB18030 {
        "GB18030".to_string()
    } else {
        actual.name().to_string()
    };

    let (decoded, _) = actual.decode_without_bom_handling(bytes);
    (normalize_line_endings(&decoded), label)
}

fn detect_bomless_utf16(bytes: &[u8]) -> Option<&'static Encoding> {
    if bytes.len() < 4 || bytes.len() % 2 != 0 {
        return None;
    }
    let sample = &bytes[..bytes.len().min(4096)];
    let pairs = sample.len() / 2;
    let mut even_nul = 0usize;
    let mut odd_nul = 0usize;
    for chunk in sample.chunks_exact(2) {
        if chunk[0] == 0 {
            even_nul += 1;
        }
        if chunk[1] == 0 {
            odd_nul += 1;
        }
    }
    if odd_nul * 4 >= pairs && even_nul * 10 <= pairs {
        Some(UTF_16LE)
    } else if even_nul * 4 >= pairs && odd_nul * 10 <= pairs {
        Some(UTF_16BE)
    } else {
        None
    }
}

fn normalize_line_endings(input: &str) -> String {
    let clean = input.strip_prefix('\u{feff}').unwrap_or(input);
    if !clean.contains('\r') {
        return clean.to_string();
    }
    clean.replace("\r\n", "\n").replace('\r', "\n")
}

/// Parse plain-text bytes using default section threshold (`256 KiB`).
pub fn parse_plain_text_bytes(
    bytes: &[u8],
    path: Option<&Path>,
    requested_section: Option<usize>,
) -> RenderedDocument {
    parse_plain_text_bytes_with_threshold(
        bytes,
        path,
        requested_section,
        TXT_SECTION_THRESHOLD_BYTES,
        TXT_FALLBACK_CHUNK_BYTES,
    )
}

pub(crate) fn parse_plain_text_bytes_with_threshold(
    bytes: &[u8],
    path: Option<&Path>,
    requested_section: Option<usize>,
    section_threshold_bytes: usize,
    chunk_bytes: usize,
) -> RenderedDocument {
    let (decoded, encoding_label) = decode_text_bytes(bytes);
    let stats = compute_stats(&decoded);

    let normalized_path = path.map(normalize_display_path);
    let file_name = path
        .and_then(|p| p.file_name())
        .map(|name| name.to_string_lossy().into_owned());

    let mut parsed_lines: Vec<TextLine<'_>> = Vec::new();
    for (idx, raw_line) in decoded.split('\n').enumerate() {
        let trimmed = raw_line.trim();
        let heading = detect_txt_heading(trimmed);
        parsed_lines.push(TextLine {
            line_num: idx + 1,
            trimmed,
            byte_len: raw_line.len() + 1,
            heading,
        });
    }

    let heading_count = parsed_lines.iter().filter(|l| l.heading.is_some()).count();
    let first_heading_title = parsed_lines
        .iter()
        .find_map(|l| l.heading.as_ref().map(|(_, t)| t.clone()));

    let title = path
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .or(first_heading_title)
        .unwrap_or_else(|| "Untitled".to_string());

    let dialect = DialectInfo {
        id: "plain-text".to_string(),
        name: format!("TXT · {encoding_label}"),
        raw_html_policy: RawHtmlPolicy::Omit,
        extensions: vec!["txt".to_string(), encoding_label.clone()],
    };

    if decoded.len() <= section_threshold_bytes {
        let mut toc = Vec::new();
        let mut html = String::with_capacity(decoded.len().saturating_mul(2));
        let mut h_idx = 0usize;

        for line in &parsed_lines {
            if let Some((level, heading_title)) = &line.heading {
                let id = format!("txt-h-{h_idx}");
                h_idx += 1;
                let tag = if *level <= 1 { "h1" } else { "h2" };
                let _ = write!(
                    html,
                    "<{tag} id=\"{id}\" data-sourcepos=\"{line_num}:1-{line_num}:1\">{}</{tag}>\n",
                    escape_html(heading_title),
                    line_num = line.line_num
                );
                toc.push(TocItem {
                    id,
                    level: *level,
                    title: heading_title.clone(),
                    line: line.line_num,
                    section_index: None,
                });
            } else if !line.trimmed.is_empty() {
                let _ = write!(
                    html,
                    "<p class=\"txt-para\" data-sourcepos=\"{line_num}:1-{line_num}:1\">{}</p>\n",
                    escape_html(line.trimmed),
                    line_num = line.line_num
                );
            }
        }

        return RenderedDocument {
            path: normalized_path,
            file_name,
            title,
            format: DocumentFormat::PlainText,
            encoding: Some(encoding_label),
            dialect,
            html,
            toc,
            stats,
            section: None,
            resource_url: None,
            file_size_bytes: None,
        };
    }

    let sections = build_sections(
        &parsed_lines,
        heading_count,
        section_threshold_bytes,
        chunk_bytes.max(1024),
    );
    let total_sections = sections.len();
    let active_idx = requested_section
        .unwrap_or(0)
        .min(total_sections.saturating_sub(1));

    let mut toc = Vec::new();
    let mut active_html = String::new();
    let mut global_heading_idx = 0usize;

    for (sec_idx, section) in sections.iter().enumerate() {
        let is_active = sec_idx == active_idx;
        let mut sec_had_heading = false;

        if is_active {
            let _ = write!(
                active_html,
                "<div id=\"txt-sec-{sec_idx}\" class=\"txt-section-anchor\"></div>\n"
            );
        }

        for line in &section.lines {
            if let Some((level, heading_title)) = &line.heading {
                let id = format!("txt-h-{global_heading_idx}");
                global_heading_idx += 1;
                sec_had_heading = true;

                toc.push(TocItem {
                    id: id.clone(),
                    level: *level,
                    title: heading_title.clone(),
                    line: line.line_num,
                    section_index: Some(sec_idx),
                });

                if is_active {
                    let tag = if *level <= 1 { "h1" } else { "h2" };
                    let _ = write!(
                        active_html,
                        "<{tag} id=\"{id}\" data-sourcepos=\"{line_num}:1-{line_num}:1\">{}</{tag}>\n",
                        escape_html(heading_title),
                        line_num = line.line_num
                    );
                }
            } else if is_active && !line.trimmed.is_empty() {
                let _ = write!(
                    active_html,
                    "<p class=\"txt-para\" data-sourcepos=\"{line_num}:1-{line_num}:1\">{}</p>\n",
                    escape_html(line.trimmed),
                    line_num = line.line_num
                );
            }
        }

        if !sec_had_heading {
            toc.push(TocItem {
                id: format!("txt-sec-{sec_idx}"),
                level: 1,
                title: section.title.clone(),
                line: section.start_line,
                section_index: Some(sec_idx),
            });
        }
    }

    let active_section = &sections[active_idx];
    RenderedDocument {
        path: normalized_path,
        file_name,
        title,
        format: DocumentFormat::PlainText,
        encoding: Some(encoding_label),
        dialect,
        html: active_html,
        toc,
        stats,
        section: Some(DocumentSectionInfo {
            index: active_idx,
            total: total_sections,
            title: active_section.title.clone(),
            has_prev: active_idx > 0,
            has_next: active_idx + 1 < total_sections,
        }),
        resource_url: None,
        file_size_bytes: None,
    }
}

fn build_sections<'a>(
    lines: &'a [TextLine<'a>],
    heading_count: usize,
    max_section_bytes: usize,
    chunk_bytes: usize,
) -> Vec<PlannedSection<'a>> {
    if heading_count >= 2 {
        let mut raw_groups: Vec<(String, Vec<&'a TextLine<'a>>)> = Vec::new();
        let mut cur_title: Option<String> = None;
        let mut cur_lines: Vec<&'a TextLine<'a>> = Vec::new();

        for line in lines {
            if let Some((_, heading_title)) = &line.heading {
                if !cur_lines.is_empty() {
                    let has_visible = cur_lines.iter().any(|l| !l.trimmed.is_empty());
                    if cur_title.is_some() || has_visible {
                        raw_groups.push((
                            cur_title.take().unwrap_or_else(|| "正文开头".to_string()),
                            std::mem::take(&mut cur_lines),
                        ));
                    } else {
                        cur_lines.clear();
                    }
                }
                cur_title = Some(heading_title.clone());
                cur_lines.push(line);
            } else {
                cur_lines.push(line);
            }
        }
        if !cur_lines.is_empty() && (cur_title.is_some() || cur_lines.iter().any(|l| !l.trimmed.is_empty())) {
            raw_groups.push((
                cur_title.unwrap_or_else(|| "正文".to_string()),
                cur_lines,
            ));
        }

        let mut final_sections = Vec::new();
        for (group_title, group_lines) in raw_groups {
            let group_bytes: usize = group_lines.iter().map(|l| l.byte_len).sum();
            if group_bytes <= max_section_bytes {
                let start_line = group_lines.first().map(|l| l.line_num).unwrap_or(1);
                final_sections.push(PlannedSection {
                    title: group_title,
                    lines: group_lines,
                    start_line,
                });
            } else {
                let chunks = split_lines_into_chunks(&group_lines, chunk_bytes);
                let total_parts = chunks.len();
                for (part_idx, part_lines) in chunks.into_iter().enumerate() {
                    let start_line = part_lines.first().map(|l| l.line_num).unwrap_or(1);
                    final_sections.push(PlannedSection {
                        title: format!("{group_title} ({}/{})", part_idx + 1, total_parts),
                        lines: part_lines,
                        start_line,
                    });
                }
            }
        }

        if !final_sections.is_empty() {
            return final_sections;
        }
    }

    let line_refs: Vec<&'a TextLine<'a>> = lines.iter().collect();
    let chunks = split_lines_into_chunks(&line_refs, chunk_bytes);
    chunks
        .into_iter()
        .enumerate()
        .map(|(idx, part_lines)| {
            let start_line = part_lines.first().map(|l| l.line_num).unwrap_or(1);
            PlannedSection {
                title: format!("第 {} 部分", idx + 1),
                lines: part_lines,
                start_line,
            }
        })
        .collect()
}

fn split_lines_into_chunks<'a>(
    lines: &[&'a TextLine<'a>],
    target_bytes: usize,
) -> Vec<Vec<&'a TextLine<'a>>> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut current: Vec<&'a TextLine<'a>> = Vec::new();
    let mut current_bytes = 0usize;

    for &line in lines {
        current.push(line);
        current_bytes += line.byte_len;
        if current_bytes >= target_bytes {
            chunks.push(std::mem::take(&mut current));
            current_bytes = 0;
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

fn detect_txt_heading(trimmed: &str) -> Option<(u8, String)> {
    if trimmed.is_empty() || trimmed.chars().count() > 60 {
        return None;
    }

    if trimmed.ends_with(['。', '！', '？', '；', '，', ',', ';', '.', '”', '’', '"', ')']) {
        // Allow closing parens only if the heading itself is structured, keep punctuation strict for prose.
        let ends_with_prose = trimmed.ends_with(['。', '！', '？', '；', '，', ',', ';', '.']);
        if ends_with_prose {
            return None;
        }
    }

    if let Some(level) = match_chinese_numbered_heading(trimmed) {
        return Some((level, trimmed.to_string()));
    }

    if let Some(level) = match_english_numbered_heading(trimmed) {
        return Some((level, trimmed.to_string()));
    }

    if match_standalone_section_keyword(trimmed) {
        return Some((2, trimmed.to_string()));
    }

    None
}

fn match_chinese_numbered_heading(s: &str) -> Option<u8> {
    let rest = if let Some(after_di) = s.strip_prefix('第') {
        after_di
    } else if let Some(after_juan) = s.strip_prefix('卷') {
        let mut chars = after_juan.chars().peekable();
        let mut count = 0usize;
        while let Some(&c) = chars.peek() {
            if is_cn_or_digit_numeral(c) {
                chars.next();
                count += 1;
            } else {
                break;
            }
        }
        if count == 0 {
            return None;
        }
        return match chars.next() {
            None => Some(1),
            Some(sep) if is_heading_separator(sep) => Some(1),
            _ => None,
        };
    } else {
        return None;
    };

    let mut chars = rest.chars().peekable();
    let mut num_len = 0usize;
    while let Some(&c) = chars.peek() {
        if is_cn_or_digit_numeral(c) {
            chars.next();
            num_len += 1;
        } else {
            break;
        }
    }
    if num_len == 0 {
        return None;
    }

    let unit = chars.next()?;
    let level = match unit {
        '卷' | '部' | '辑' | '篇' => 1,
        '章' | '节' | '回' | '集' | '讲' | '幕' | '折' => 2,
        _ => return None,
    };

    match chars.next() {
        None => Some(level),
        Some(next) if is_heading_separator(next) => Some(level),
        _ => None,
    }
}

fn match_english_numbered_heading(s: &str) -> Option<u8> {
    let lower = s.to_ascii_lowercase();
    let (level, prefix_len) = if lower.starts_with("part ") {
        (1, 5)
    } else if lower.starts_with("book ") {
        (1, 5)
    } else if lower.starts_with("volume ") {
        (1, 7)
    } else if lower.starts_with("chapter ") {
        (2, 8)
    } else if lower.starts_with("section ") {
        (2, 8)
    } else {
        return None;
    };

    let after = s[prefix_len..].trim_start();
    let mut chars = after.chars().peekable();
    let mut num_len = 0usize;
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() || matches!(c, 'I' | 'V' | 'X' | 'L' | 'C' | 'i' | 'v' | 'x' | 'l' | 'c') {
            chars.next();
            num_len += 1;
        } else {
            break;
        }
    }
    if num_len == 0 {
        return None;
    }

    match chars.next() {
        None => Some(level),
        Some(next) if is_heading_separator(next) || next == '.' => Some(level),
        _ => None,
    }
}

fn match_standalone_section_keyword(s: &str) -> bool {
    const CN_KEYWORDS: &[&str] = &[
        "序", "序言", "自序", "前言", "引子", "楔子", "尾声", "后记", "番外", "完本感言",
    ];
    for kw in CN_KEYWORDS {
        if s == *kw {
            return true;
        }
        if let Some(after) = s.strip_prefix(kw) {
            if after.chars().next().is_some_and(is_heading_separator) {
                return true;
            }
        }
    }

    let lower = s.to_ascii_lowercase();
    const EN_KEYWORDS: &[&str] = &["prologue", "epilogue", "preface", "introduction", "appendix"];
    for kw in EN_KEYWORDS {
        if lower == *kw {
            return true;
        }
        if let Some(after) = lower.strip_prefix(kw) {
            if after.chars().next().is_some_and(is_heading_separator) {
                return true;
            }
        }
    }
    false
}

fn is_cn_or_digit_numeral(ch: char) -> bool {
    ch.is_ascii_digit()
        || matches!(
            ch,
            '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九'
                | '十' | '百' | '千' | '万' | '壹' | '贰' | '叁' | '肆' | '伍' | '陆'
                | '柒' | '捌' | '玖' | '拾'
        )
}

fn is_heading_separator(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, ':' | '：' | '·' | '-' | '—' | '–')
}

pub(crate) fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_utf8_gbk_and_utf16le_plain_text_cleanly() {
        let sample = "第一卷 初见\r\n　　清晨的风穿过窗格。\r\n";

        let (utf8_text, utf8_enc) = decode_text_bytes(sample.as_bytes());
        assert_eq!(utf8_enc, "UTF-8");
        assert!(!utf8_text.contains('\r'));
        assert!(utf8_text.contains("清晨的风穿过窗格。"));

        let (gbk_bytes, _, had_unmapped) = GB18030.encode(sample);
        assert!(!had_unmapped);
        let (gbk_text, gbk_enc) = decode_text_bytes(&gbk_bytes);
        assert_eq!(gbk_enc, "GB18030");
        assert!(gbk_text.contains("第一卷 初见"));
        assert!(gbk_text.contains("清晨的风穿过窗格。"));

        let mut utf16_bytes = vec![0xFFu8, 0xFEu8];
        for unit in sample.encode_utf16() {
            utf16_bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let (u16_text, u16_enc) = decode_text_bytes(&utf16_bytes);
        assert_eq!(u16_enc, "UTF-16LE");
        assert!(u16_text.contains("清晨的风穿过窗格。"));
    }

    #[test]
    fn extracts_chinese_and_english_chapter_toc_and_escapes_html() {
        let src = "序\n正文开篇。\n\n\
                   第一卷 山海\n\
                   第一章 起程\n\
                   他想起第一章说过的话，心情久久不能平静。\n\
                   <script>alert('xss')</script>\n\n\
                   Chapter 2 Quiet Paper\n\
                   后记：未完待续\n";

        let doc = parse_plain_text_bytes(src.as_bytes(), Some(Path::new("C:/book/story.txt")), None);
        assert_eq!(doc.format, DocumentFormat::PlainText);
        assert_eq!(doc.title, "story");
        assert_eq!(doc.toc.len(), 5);
        assert_eq!(doc.toc[0].title, "序");
        assert_eq!(doc.toc[1].title, "第一卷 山海");
        assert_eq!(doc.toc[1].level, 1);
        assert_eq!(doc.toc[2].title, "第一章 起程");
        assert_eq!(doc.toc[2].level, 2);
        assert_eq!(doc.toc[3].title, "Chapter 2 Quiet Paper");
        assert_eq!(doc.toc[4].title, "后记：未完待续");

        assert!(!doc.html.contains("<script>"));
        assert!(doc.html.contains("&lt;script&gt;alert(&#39;xss&#39;)&lt;/script&gt;"));
        for item in &doc.toc {
            assert!(doc.html.contains(&format!("id=\"{}\"", item.id)));
        }
    }

    #[test]
    fn paginates_large_txt_into_sections_and_loads_requested_section() {
        let src = "序\n第一段开场文字，用来触发分节阈值计算。\n\n\
                   第一章 留白\n这是第一章正文内容，包含足够多的字符以超过测试阈值。\n\n\
                   第二章 芦苇\n这是第二章正文内容，只有在请求第二节时才会被渲染输出。\n";

        let sec0 = parse_plain_text_bytes_with_threshold(
            src.as_bytes(),
            Some(Path::new("C:/book/novel.txt")),
            Some(0),
            64,
            48,
        );
        let s0_info = sec0.section.as_ref().expect("section metadata present");
        assert_eq!(s0_info.index, 0);
        assert_eq!(s0_info.total, 3);
        assert!(!s0_info.has_prev);
        assert!(s0_info.has_next);
        assert_eq!(sec0.toc.len(), 3);
        assert_eq!(sec0.toc[0].section_index, Some(0));
        assert_eq!(sec0.toc[1].section_index, Some(1));
        assert_eq!(sec0.toc[2].section_index, Some(2));
        assert!(sec0.html.contains("第一段开场文字"));
        assert!(!sec0.html.contains("第二章正文内容"));

        let sec2 = parse_plain_text_bytes_with_threshold(
            src.as_bytes(),
            Some(Path::new("C:/book/novel.txt")),
            Some(99),
            64,
            48,
        );
        let s2_info = sec2.section.as_ref().expect("clamped section metadata");
        assert_eq!(s2_info.index, 2);
        assert!(s2_info.has_prev);
        assert!(!s2_info.has_next);
        assert!(sec2.html.contains("第二章正文内容"));
        assert!(!sec2.html.contains("第一段开场文字"));
    }
}
