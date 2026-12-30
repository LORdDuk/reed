mod inspect;
pub use inspect::inspect_text_stream;

use std::borrow::Cow;
use std::fmt::Write as _;
use std::path::Path;

use chardetng::EncodingDetector;
use encoding_rs::{Encoding, GB18030, UTF_16BE, UTF_16LE, UTF_8};

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::extensions::DocumentHookPipeline;
use crate::format::{is_log_file, DocumentFormat};
use crate::markdown::{compute_stats, DocumentSectionInfo, RenderedDocument, TocItem};
use crate::workspace::{is_internal_protocol_url, normalize_display_path};

pub const MAX_TXT_BYTES: u64 = 50 * 1024 * 1024;
pub const TXT_SECTION_THRESHOLD_BYTES: usize = 256 * 1024;
pub const TXT_FALLBACK_CHUNK_BYTES: usize = 48 * 1024;
pub const MAX_TXT_HEADINGS: usize = 50_000;

struct DetectedHeading {
    byte_offset: usize,
    line_num: usize,
    level: u8,
    title: String,
}

struct SectionSlice {
    title: String,
    start_byte: usize,
    end_byte: usize,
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
        return (normalize_line_endings(decoded), label.to_string());
    }

    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return (
            normalize_line_endings(Cow::Borrowed(utf8)),
            "UTF-8".to_string(),
        );
    }

    let actual = fallback_encoding(bytes, bytes.len() as u64);
    let (decoded, _) = actual.decode_without_bom_handling(bytes);
    let label = if actual == GB18030 {
        "GB18030"
    } else {
        actual.name()
    };
    (normalize_line_endings(decoded), label.to_string())
}

// Both the complete reader and the bounded stream probe use this fallback
// only after a strict UTF-8 pass. The first 64 KiB suffice for detection.
fn fallback_encoding(bytes: &[u8], length: u64) -> &'static Encoding {
    if length.is_multiple_of(2) {
        if let Some(encoding) = detect_bomless_utf16(bytes) {
            return encoding;
        }
    }
    let sample_len = bytes.len().min(64 * 1024);
    let mut detector = EncodingDetector::new();
    detector.feed(&bytes[..sample_len], length == sample_len as u64);
    let guessed = detector.guess(None, true);
    if guessed == encoding_rs::GBK {
        GB18030
    } else {
        guessed
    }
}

fn is_ascii_utf16_text_byte(b: u8) -> bool {
    b == b'\t' || b == b'\n' || b == b'\r' || (0x20..=0x7E).contains(&b)
}

fn detect_bomless_utf16(bytes: &[u8]) -> Option<&'static Encoding> {
    if bytes.len() < 4 || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let sample_len = bytes.len().min(4096) & !1;
    let sample = &bytes[..sample_len];
    let pairs = sample_len / 2;
    let mut even_nul = 0usize;
    let mut odd_nul = 0usize;
    let mut both_nul = 0usize;
    let mut le_ascii_pairs = 0usize;
    let mut be_ascii_pairs = 0usize;

    for chunk in sample.as_chunks::<2>().0 {
        if chunk[0] == 0 && chunk[1] == 0 {
            both_nul += 1;
            continue;
        }
        if chunk[0] == 0 {
            even_nul += 1;
            if is_ascii_utf16_text_byte(chunk[1]) {
                be_ascii_pairs += 1;
            }
        } else if chunk[1] == 0 {
            odd_nul += 1;
            if is_ascii_utf16_text_byte(chunk[0]) {
                le_ascii_pairs += 1;
            }
        }
    }

    if both_nul > 0 {
        return None;
    }

    if le_ascii_pairs >= 2
        && odd_nul * 4 >= pairs
        && even_nul * 10 <= pairs
        && le_ascii_pairs * 2 >= odd_nul
    {
        Some(UTF_16LE)
    } else if be_ascii_pairs >= 2
        && even_nul * 4 >= pairs
        && odd_nul * 10 <= pairs
        && be_ascii_pairs * 2 >= even_nul
    {
        Some(UTF_16BE)
    } else {
        None
    }
}

fn normalize_line_endings(input: Cow<'_, str>) -> String {
    if !input.starts_with('\u{feff}') && !input.contains('\r') {
        return input.into_owned();
    }
    let clean = input.strip_prefix('\u{feff}').unwrap_or(&input);
    let mut out = String::with_capacity(clean.len());
    let bytes = clean.as_bytes();
    let mut last = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            out.push_str(&clean[last..i]);
            out.push('\n');
            if bytes.get(i + 1) == Some(&b'\n') {
                i += 2;
            } else {
                i += 1;
            }
            last = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&clean[last..]);
    out
}

#[derive(Debug, Clone)]
pub(crate) struct TxtSearchSection {
    pub section_index: Option<usize>,
    pub title: Option<String>,
    pub start_line: usize,
    pub text: String,
}

pub(crate) fn extract_txt_searchable_sections(
    bytes: &[u8],
    path: Option<&Path>,
) -> (String, Vec<TxtSearchSection>) {
    let (decoded, _encoding_label) = decode_text_bytes(bytes);
    let log_mode = path.is_some_and(is_log_file);

    let mut headings: Vec<DetectedHeading> = Vec::new();
    let mut total_headings = 0usize;
    let mut first_visible: Option<(usize, usize)> = None;
    let mut scan_offset = 0usize;

    for (idx, raw_line) in decoded.split('\n').enumerate() {
        let trimmed = raw_line.trim();
        if !trimmed.is_empty() {
            if first_visible.is_none() {
                first_visible = Some((scan_offset, idx + 1));
            }
            if !log_mode && raw_line.len() <= 1024 {
                if let Some((level, heading_title)) = detect_txt_heading(trimmed) {
                    total_headings += 1;
                    if headings.len() < MAX_TXT_HEADINGS {
                        headings.push(DetectedHeading {
                            byte_offset: scan_offset,
                            line_num: idx + 1,
                            level,
                            title: heading_title,
                        });
                    }
                }
            }
        }
        scan_offset = scan_offset.saturating_add(raw_line.len() + 1);
    }

    let first_heading_title = headings.first().map(|h| h.title.clone());
    let title = path
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .or(first_heading_title)
        .unwrap_or_else(|| "Untitled".to_string());

    if decoded.len() <= TXT_SECTION_THRESHOLD_BYTES {
        return (
            title,
            vec![TxtSearchSection {
                section_index: None,
                title: None,
                start_line: 1,
                text: decoded,
            }],
        );
    }

    let sections = build_sections_by_bytes(
        &decoded,
        &headings,
        total_headings,
        first_visible,
        TXT_SECTION_THRESHOLD_BYTES,
        TXT_FALLBACK_CHUNK_BYTES.max(1024),
    );
    let out = sections
        .into_iter()
        .enumerate()
        .map(|(idx, sec)| TxtSearchSection {
            section_index: Some(idx),
            title: Some(sec.title),
            start_line: sec.start_line,
            text: decoded[sec.start_byte..sec.end_byte].to_string(),
        })
        .collect();
    (title, out)
}

/// Parse plain-text bytes using default section threshold (`256 KiB`).
pub fn parse_plain_text_bytes(
    bytes: &[u8],
    path: Option<&Path>,
    requested_section: Option<usize>,
) -> RenderedDocument {
    parse_plain_text_at_position(bytes, path, requested_section, None)
}

pub(crate) fn parse_plain_text_at_position(
    bytes: &[u8],
    path: Option<&Path>,
    requested_section: Option<usize>,
    position: Option<&crate::ReadingPosition>,
) -> RenderedDocument {
    parse_plain_text_impl(
        bytes,
        path,
        requested_section,
        TXT_SECTION_THRESHOLD_BYTES,
        TXT_FALLBACK_CHUNK_BYTES,
        position,
    )
}

#[cfg(test)]
pub(crate) fn parse_plain_text_bytes_with_threshold(
    bytes: &[u8],
    path: Option<&Path>,
    requested_section: Option<usize>,
    section_threshold_bytes: usize,
    chunk_bytes: usize,
) -> RenderedDocument {
    parse_plain_text_impl(
        bytes,
        path,
        requested_section,
        section_threshold_bytes,
        chunk_bytes,
        None,
    )
}

fn parse_plain_text_impl(
    bytes: &[u8],
    path: Option<&Path>,
    requested_section: Option<usize>,
    section_threshold_bytes: usize,
    chunk_bytes: usize,
    position: Option<&crate::ReadingPosition>,
) -> RenderedDocument {
    let (decoded, encoding_label) = decode_text_bytes(bytes);
    let log_mode = path.is_some_and(is_log_file);
    let stats = compute_stats(&decoded);

    let normalized_path = path.map(normalize_display_path);
    let file_name = path
        .and_then(|p| p.file_name())
        .map(|name| name.to_string_lossy().into_owned());

    let mut headings: Vec<DetectedHeading> = Vec::new();
    let mut total_headings = 0usize;
    let mut first_visible: Option<(usize, usize)> = None;
    let mut scan_offset = 0usize;

    for (idx, raw_line) in decoded.split('\n').enumerate() {
        let trimmed = raw_line.trim();
        if !trimmed.is_empty() {
            if first_visible.is_none() {
                first_visible = Some((scan_offset, idx + 1));
            }
            if !log_mode && raw_line.len() <= 1024 {
                if let Some((level, heading_title)) = detect_txt_heading(trimmed) {
                    total_headings += 1;
                    if headings.len() < MAX_TXT_HEADINGS {
                        headings.push(DetectedHeading {
                            byte_offset: scan_offset,
                            line_num: idx + 1,
                            level,
                            title: heading_title,
                        });
                    }
                }
            }
        }
        scan_offset = scan_offset.saturating_add(raw_line.len() + 1);
    }

    let first_heading_title = headings.first().map(|h| h.title.clone());

    let title = path
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .or(first_heading_title)
        .unwrap_or_else(|| "Untitled".to_string());

    let dialect = if log_mode {
        DialectInfo {
            id: "log".to_string(),
            name: format!("LOG · {encoding_label}"),
            raw_html_policy: RawHtmlPolicy::Omit,
            extensions: vec!["log".to_string(), encoding_label.clone()],
        }
    } else {
        DialectInfo {
            id: "plain-text".to_string(),
            name: format!("TXT · {encoding_label}"),
            raw_html_policy: RawHtmlPolicy::Omit,
            extensions: vec!["txt".to_string(), encoding_label.clone()],
        }
    };

    if decoded.len() <= section_threshold_bytes {
        let mut toc = Vec::with_capacity(headings.len());
        for (h_idx, heading) in headings.iter().enumerate() {
            toc.push(TocItem {
                id: format!("txt-h-{h_idx}"),
                level: heading.level,
                title: heading.title.clone(),
                line: heading.line_num,
                section_index: None,
            });
        }

        let mut html = String::with_capacity(decoded.len().min(512 * 1024));
        if log_mode {
            render_log_slice_html(&decoded, 1, &mut html);
        } else {
            render_slice_html(&decoded, 0, 1, &headings, 0, &mut html);
        }

        let mut doc = RenderedDocument {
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
            front_matter: None,
        };
        let _ = DocumentHookPipeline::with_default_hooks().run(&mut doc);
        return doc;
    }

    let sections = build_sections_by_bytes(
        &decoded,
        &headings,
        total_headings,
        first_visible,
        section_threshold_bytes,
        chunk_bytes.max(1024),
    );
    let total_sections = sections.len();
    // The first real line survives reordering, unlike generated chunk numbers.
    let section_ids: Vec<_> = sections
        .iter()
        .map(|s| {
            let start = decoded[s.start_byte..s.end_byte].trim_start();
            crate::locator::section_id(
                &start
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(160)
                    .collect::<String>(),
            )
        })
        .collect();
    let active_idx =
        crate::locator::restore_section(&section_ids, requested_section, position, |locator| {
            crate::locator::find_content(
                locator,
                sections
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (i, &decoded[s.start_byte..s.end_byte])),
            )
        });

    let mut headings_by_section: Vec<Vec<(usize, &DetectedHeading)>> =
        vec![Vec::new(); total_sections];
    for (h_idx, h) in headings.iter().enumerate() {
        let sec_idx = sections
            .partition_point(|s| s.end_byte <= h.byte_offset)
            .min(total_sections.saturating_sub(1));
        headings_by_section[sec_idx].push((h_idx, h));
    }

    let mut toc = Vec::new();
    for (sec_idx, section) in sections.iter().enumerate() {
        let sec_headings = &headings_by_section[sec_idx];
        if sec_headings.is_empty() {
            if toc.len() < MAX_TXT_HEADINGS {
                toc.push(TocItem {
                    id: format!("txt-sec-{sec_idx}"),
                    level: 1,
                    title: section.title.clone(),
                    line: section.start_line,
                    section_index: Some(sec_idx),
                });
            }
        } else {
            for &(h_idx, h) in sec_headings {
                toc.push(TocItem {
                    id: format!("txt-h-{h_idx}"),
                    level: h.level,
                    title: h.title.clone(),
                    line: h.line_num,
                    section_index: Some(sec_idx),
                });
            }
        }
    }

    let active_section = &sections[active_idx];
    let active_slice = &decoded[active_section.start_byte..active_section.end_byte];
    let first_heading_in_slice = headings_by_section[active_idx]
        .first()
        .map(|(h_idx, _)| *h_idx)
        .unwrap_or(headings.len());

    let mut active_html = String::with_capacity(active_slice.len().min(512 * 1024));
    let _ = writeln!(
        active_html,
        "<div id=\"txt-sec-{active_idx}\" class=\"txt-section-anchor\"></div>"
    );
    if log_mode {
        render_log_slice_html(active_slice, active_section.start_line, &mut active_html);
    } else {
        render_slice_html(
            active_slice,
            active_section.start_byte,
            active_section.start_line,
            &headings,
            first_heading_in_slice,
            &mut active_html,
        );
    }

    let mut doc = RenderedDocument {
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
            section_ids,
            index: active_idx,
            total: total_sections,
            title: active_section.title.clone(),
            has_prev: active_idx > 0,
            has_next: active_idx + 1 < total_sections,
        }),
        resource_url: None,
        file_size_bytes: None,
        front_matter: None,
    };
    let _ = DocumentHookPipeline::with_default_hooks().run(&mut doc);
    doc
}

fn is_log_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Byte ranges of `http(s)://...` URL candidates inside `prefix`, using the same termination and
/// boundary rules as [`escape_html_with_links`]. Used to keep severity detection out of URLs.
fn url_spans_in_prefix(prefix: &str) -> Vec<(usize, usize)> {
    let bytes = prefix.as_bytes();
    let mut spans = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let is_h = bytes[pos] == b'h' || bytes[pos] == b'H';
        if is_h && match_http_scheme_at(prefix, pos) {
            let prev_ok = pos == 0
                || prefix[..pos]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_ascii_alphanumeric());
            if prev_ok {
                let mut end = pos;
                while end < bytes.len() {
                    let Some(ch) = prefix[end..].chars().next() else {
                        break;
                    };
                    if is_url_terminator(ch) {
                        break;
                    }
                    end += ch.len_utf8();
                }
                spans.push((pos, end));
                pos = end.max(pos + 1);
                continue;
            }
        }
        let ch_len = prefix[pos..].chars().next().map_or(1, char::len_utf8);
        pos += ch_len;
    }
    spans
}

/// Detect canonical log severity level (`"error" | "warn" | "info" | "debug"`) and the byte range
/// of the matched severity token within the first 180 bytes of a log line.
pub fn detect_log_level(line: &str) -> Option<(&'static str, usize, usize)> {
    const TOKENS: &[(&str, &str)] = &[
        ("CRITICAL", "error"),
        ("SEVERE", "error"),
        ("FATAL", "error"),
        ("PANIC", "error"),
        ("ERROR", "error"),
        ("CRIT", "error"),
        ("ERR", "error"),
        ("WARNING", "warn"),
        ("WARN", "warn"),
        ("WRN", "warn"),
        ("NOTICE", "info"),
        ("INFO", "info"),
        ("INF", "info"),
        ("VERBOSE", "debug"),
        ("DEBUG", "debug"),
        ("TRACE", "debug"),
        ("DBG", "debug"),
        ("TRC", "debug"),
    ];

    let max_bytes = line.len().min(180);
    let mut scan_end = max_bytes;
    while scan_end > 0 && !line.is_char_boundary(scan_end) {
        scan_end -= 1;
    }
    let prefix = &line[..scan_end];
    let bytes = prefix.as_bytes();

    // Support Android logcat single-letter severity prefixes like `E/Tag:` or
    // `12-23 08:00:00.123 E/Tag(123):`. Require a logcat-shaped tag followed by `:` or `(`
    // so prose such as `I/O ...` or `W/O ...` is not mistaken for a severity prefix.
    let mut i = 0usize;
    while i + 2 < bytes.len() {
        let b = bytes[i];
        let level = match b {
            b'E' | b'F' => Some("error"),
            b'W' => Some("warn"),
            b'I' => Some("info"),
            b'D' | b'V' => Some("debug"),
            _ => None,
        };
        let boundary_ok = i == 0 || matches!(bytes[i - 1], b' ' | b'\t' | b'[' | b'(');
        if let Some(lvl) = level.filter(|_| boundary_ok && bytes[i + 1] == b'/') {
            let tag_start = i + 2;
            let mut tag_end = tag_start;
            while tag_end < bytes.len()
                && (bytes[tag_end].is_ascii_alphanumeric()
                    || matches!(bytes[tag_end], b'_' | b'.' | b'-' | b'$'))
            {
                tag_end += 1;
            }
            let tag = &prefix[tag_start..tag_end];
            let followed_ok = matches!(bytes.get(tag_end), Some(&b':') | Some(&b'('));
            // `I/O:` / `W/O:` style abbreviations are not logcat tags.
            let not_io = !tag.eq_ignore_ascii_case("O");
            if !tag.is_empty() && followed_ok && not_io {
                return Some((lvl, i, i + 1));
            }
        }
        i += 1;
    }

    // Scan ASCII identifier runs inside the prefix for canonical severity keywords.
    let url_spans = url_spans_in_prefix(prefix);
    let mut pos = 0usize;
    let mut first_case_insensitive: Option<(&'static str, usize, usize)> = None;
    while pos < bytes.len() {
        if !bytes[pos].is_ascii_alphabetic() {
            pos += 1;
            continue;
        }
        let start = pos;
        while pos < bytes.len() && is_log_ident_char(bytes[pos]) {
            pos += 1;
        }
        let end = pos;
        // Require non-identifier boundary before and after (already ensured by loop).
        let before_ok = start == 0 || !is_log_ident_char(bytes[start - 1]);
        let after_ok = end == bytes.len() || !is_log_ident_char(bytes[end]);
        if !before_ok || !after_ok {
            continue;
        }
        // Skip tokens inside URLs and obvious filesystem/route path segments such as
        // `/api/error/500` or `C:\logs\warn\app.log`.
        if url_spans
            .iter()
            .any(|&(span_start, span_end)| start < span_end && end > span_start)
        {
            continue;
        }
        let touches_path_separator =
            |idx: usize| matches!(bytes.get(idx), Some(b'/') | Some(b'\\'));
        if (start > 0 && touches_path_separator(start - 1)) || touches_path_separator(end) {
            continue;
        }
        let word = &prefix[start..end];
        for &(needle, canonical) in TOKENS {
            if word.eq_ignore_ascii_case(needle) {
                let bracketed = start > 0
                    && end < bytes.len()
                    && matches!(
                        (bytes[start - 1], bytes[end]),
                        (b'[', b']') | (b'(', b')') | (b'{', b'}')
                    );
                // Prefer an uppercase canonical token (e.g. `[ERROR]`, `DEBUG`) or a bracketed
                // token over a lowercase prose word such as "error" appearing earlier.
                if word == needle || bracketed {
                    return Some((canonical, start, end));
                }
                if first_case_insensitive.is_none() {
                    first_case_insensitive = Some((canonical, start, end));
                }
                break;
            }
        }
    }

    first_case_insensitive
}

fn is_stack_trace_continuation(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    if line.starts_with(' ') || line.starts_with('\t') {
        return true;
    }
    trimmed.starts_with("Caused by:")
        || trimmed.starts_with("at ")
        || trimmed.starts_with("Traceback ")
        || trimmed.starts_with("File \"")
        || trimmed.starts_with("... ")
}

fn is_url_terminator(ch: char) -> bool {
    ch.is_ascii_whitespace()
        || ch.is_control()
        || matches!(
            ch,
            '<' | '>'
                | '"'
                | '`'
                | '\\'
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
                | '“'
                | '”'
                | '‘'
                | '’'
                | '、'
        )
}

fn trim_url_trailing_punctuation(raw: &str) -> &str {
    // Count bracket pairs once, then strip the suffix while updating the counts. This keeps the
    // trimming linear in the URL length (the previous implementation rescanned the whole prefix
    // for every trailing bracket, which was quadratic on inputs like `https://x/)))...`).
    let mut opens = [0usize; 3];
    let mut closes = [0usize; 3];
    for &b in raw.as_bytes() {
        match b {
            b'(' => opens[0] = opens[0].saturating_add(1),
            b')' => closes[0] = closes[0].saturating_add(1),
            b'[' => opens[1] = opens[1].saturating_add(1),
            b']' => closes[1] = closes[1].saturating_add(1),
            b'{' => opens[2] = opens[2].saturating_add(1),
            b'}' => closes[2] = closes[2].saturating_add(1),
            _ => {}
        }
    }
    let mut end = raw.len();
    while end > 0 {
        let last = raw.as_bytes()[end - 1];
        if matches!(last, b'.' | b',' | b';' | b':' | b'!' | b'?') {
            end -= 1;
            continue;
        }
        let bracket = match last {
            b')' => Some(0),
            b']' => Some(1),
            b'}' => Some(2),
            _ => None,
        };
        if let Some(kind) = bracket {
            if closes[kind] > opens[kind] {
                closes[kind] -= 1;
                end -= 1;
                continue;
            }
        }
        break;
    }
    &raw[..end]
}

fn match_http_scheme_at(input: &str, pos: usize) -> bool {
    let rest = &input[pos..];
    let bytes = rest.as_bytes();
    (bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://"))
        || (bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"http://"))
}

/// Escape plain text as HTML while turning safe `http://` / `https://` URLs into clickable anchors.
pub(crate) fn escape_html_with_links(input: &str) -> String {
    if !input.contains("://") {
        return escape_html(input);
    }
    let mut out = String::with_capacity(input.len() + 32);
    let mut last = 0usize;
    let mut pos = 0usize;
    let bytes = input.as_bytes();
    while pos < bytes.len() {
        let is_h = bytes[pos] == b'h' || bytes[pos] == b'H';
        if is_h && match_http_scheme_at(input, pos) {
            let prev_ok = pos == 0
                || input[..pos]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_ascii_alphanumeric());
            if prev_ok {
                let mut end = pos;
                while end < bytes.len() {
                    let ch = input[end..].chars().next().unwrap();
                    if is_url_terminator(ch) {
                        break;
                    }
                    end += ch.len_utf8();
                }
                let candidate = trim_url_trailing_punctuation(&input[pos..end]);
                if candidate.len() <= 4096
                    && !is_internal_protocol_url(candidate)
                    && ammonia::Url::parse(candidate).is_ok_and(|u| {
                        matches!(u.scheme(), "http" | "https")
                            && u.host_str().is_some_and(|h| !h.is_empty())
                    })
                {
                    out.push_str(&escape_html(&input[last..pos]));
                    let escaped_url = escape_html(candidate);
                    let _ = write!(out, "<a href=\"{escaped_url}\">{escaped_url}</a>");
                    last = pos + candidate.len();
                    pos = last;
                    continue;
                }
                pos = end;
                continue;
            }
        }
        let ch_len = input[pos..].chars().next().map_or(1, char::len_utf8);
        pos += ch_len;
    }
    out.push_str(&escape_html(&input[last..]));
    out
}

fn render_log_slice_html(slice: &str, base_line_num: usize, out: &mut String) {
    out.push_str("<div class=\"reed-log-view\">\n");
    let mut prev_level: Option<&'static str> = None;
    for (rel_idx, raw_line) in slice.split('\n').enumerate() {
        let line_num = base_line_num + rel_idx;
        if let Some(inherited) = prev_level.filter(|lvl| matches!(*lvl, "error" | "warn")) {
            if is_stack_trace_continuation(raw_line) {
                let _ = writeln!(
                    out,
                    "<div class=\"reed-log-line is-log-cont\" data-log-level=\"{inherited}\" data-sourcepos=\"{line_num}:1-{line_num}:1\"><span class=\"reed-log-ln\" aria-hidden=\"true\">{line_num}</span><span class=\"reed-log-text\">{}</span></div>",
                    escape_html_with_links(raw_line),
                );
                continue;
            }
        }
        if let Some((level, s, e)) = detect_log_level(raw_line) {
            prev_level = Some(level);
            let before = escape_html_with_links(&raw_line[..s]);
            let token = escape_html(&raw_line[s..e]);
            let after = escape_html_with_links(&raw_line[e..]);
            let _ = writeln!(
                out,
                "<div class=\"reed-log-line\" data-log-level=\"{level}\" data-sourcepos=\"{line_num}:1-{line_num}:1\"><span class=\"reed-log-ln\" aria-hidden=\"true\">{line_num}</span><span class=\"reed-log-text\">{before}<span class=\"reed-log-badge is-{level}\">{token}</span>{after}</span></div>",
            );
        } else {
            prev_level = None;
            let _ = writeln!(
                out,
                "<div class=\"reed-log-line\" data-sourcepos=\"{line_num}:1-{line_num}:1\"><span class=\"reed-log-ln\" aria-hidden=\"true\">{line_num}</span><span class=\"reed-log-text\">{}</span></div>",
                if raw_line.is_empty() {
                    "\u{00a0}".to_string()
                } else {
                    escape_html_with_links(raw_line)
                }
            );
        }
    }
    out.push_str("</div>\n");
}

fn render_slice_html(
    slice: &str,
    base_byte_offset: usize,
    base_line_num: usize,
    headings: &[DetectedHeading],
    mut heading_cursor: usize,
    out: &mut String,
) {
    let mut offset = base_byte_offset;
    for (rel_idx, raw_line) in slice.split('\n').enumerate() {
        let line_num = base_line_num + rel_idx;
        let trimmed = raw_line.trim();
        if !trimmed.is_empty() {
            while heading_cursor < headings.len() && headings[heading_cursor].byte_offset < offset {
                heading_cursor += 1;
            }
            if heading_cursor < headings.len() && headings[heading_cursor].byte_offset == offset {
                let heading = &headings[heading_cursor];
                let id = format!("txt-h-{heading_cursor}");
                let tag = if heading.level <= 1 { "h1" } else { "h2" };
                let _ = writeln!(
                    out,
                    "<{tag} id=\"{id}\" data-sourcepos=\"{line_num}:1-{line_num}:1\">{}</{tag}>",
                    escape_html(&heading.title)
                );
                heading_cursor += 1;
            } else {
                let _ = writeln!(
                    out,
                    "<p class=\"txt-para\" data-sourcepos=\"{line_num}:1-{line_num}:1\">{}</p>",
                    escape_html_with_links(trimmed)
                );
            }
        }
        offset = offset.saturating_add(raw_line.len() + 1);
    }
}

fn build_sections_by_bytes(
    decoded: &str,
    headings: &[DetectedHeading],
    total_headings: usize,
    first_visible: Option<(usize, usize)>,
    max_section_bytes: usize,
    chunk_bytes: usize,
) -> Vec<SectionSlice> {
    if total_headings >= 2 && headings.len() >= 2 {
        let mut raw_groups: Vec<(String, usize, usize, usize)> = Vec::new();
        if let Some((fv_byte, fv_line)) = first_visible {
            if fv_byte < headings[0].byte_offset {
                raw_groups.push((
                    "正文开头".to_string(),
                    fv_byte,
                    headings[0].byte_offset,
                    fv_line,
                ));
            }
        }

        for (i, heading) in headings.iter().enumerate() {
            let start = heading.byte_offset;
            let end = if i + 1 < headings.len() {
                headings[i + 1].byte_offset
            } else {
                decoded.len()
            };
            if start < end {
                raw_groups.push((heading.title.clone(), start, end, heading.line_num));
            }
        }

        let mut final_sections = Vec::new();
        for (group_title, start, end, start_line) in raw_groups {
            if end.saturating_sub(start) <= max_section_bytes {
                final_sections.push(SectionSlice {
                    title: group_title,
                    start_byte: start,
                    end_byte: end,
                    start_line,
                });
            } else {
                let sub_ranges =
                    split_byte_range_on_newlines(decoded, start, end, start_line, chunk_bytes);
                let total_parts = sub_ranges.len();
                for (part_idx, (s_byte, e_byte, s_line)) in sub_ranges.into_iter().enumerate() {
                    final_sections.push(SectionSlice {
                        title: format!("{group_title} ({}/{})", part_idx + 1, total_parts),
                        start_byte: s_byte,
                        end_byte: e_byte,
                        start_line: s_line,
                    });
                }
            }
        }

        if !final_sections.is_empty() {
            return final_sections;
        }
    }

    let chunks = split_byte_range_on_newlines(decoded, 0, decoded.len(), 1, chunk_bytes);
    if chunks.is_empty() {
        return vec![SectionSlice {
            title: "第 1 部分".to_string(),
            start_byte: 0,
            end_byte: decoded.len(),
            start_line: 1,
        }];
    }

    chunks
        .into_iter()
        .enumerate()
        .map(|(idx, (start_byte, end_byte, start_line))| SectionSlice {
            title: format!("第 {} 部分", idx + 1),
            start_byte,
            end_byte,
            start_line,
        })
        .collect()
}

fn floor_utf8_boundary(s: &str, max_bytes: usize) -> usize {
    if s.is_empty() {
        return 0;
    }
    let mut idx = max_bytes.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    if idx == 0 {
        s.chars().next().map_or(0, char::len_utf8)
    } else {
        idx
    }
}

fn pick_long_line_split(slice: &str, target_bytes: usize) -> usize {
    let cap = floor_utf8_boundary(slice, target_bytes);
    if cap == 0 || cap >= slice.len() {
        return cap;
    }
    let window_start = floor_utf8_boundary(slice, cap.saturating_sub(128));
    if let Some((rel_idx, ch)) = slice[window_start..cap]
        .char_indices()
        .rev()
        .find(|&(_, ch)| matches!(ch, '。' | '！' | '？' | '；' | '，' | '、' | ' ' | '\t'))
    {
        let split_at = window_start + rel_idx + ch.len_utf8();
        if split_at > 0 {
            return split_at;
        }
    }
    cap
}

fn split_byte_range_on_newlines(
    decoded: &str,
    range_start: usize,
    range_end: usize,
    start_line_num: usize,
    target_bytes: usize,
) -> Vec<(usize, usize, usize)> {
    let clamped_end = range_end.min(decoded.len());
    if range_start >= clamped_end {
        return Vec::new();
    }

    let mut chunks = Vec::new();
    let mut chunk_start = range_start;
    let mut chunk_line = start_line_num;
    let mut pos = range_start;
    let mut line_num = start_line_num;

    for raw_line in decoded[range_start..clamped_end].split('\n') {
        let line_end = pos.saturating_add(raw_line.len()).min(clamped_end);
        let next_pos = pos.saturating_add(raw_line.len() + 1).min(clamped_end);
        let next_line = line_num + 1;

        if raw_line.len() > target_bytes {
            if pos > chunk_start {
                chunks.push((chunk_start, pos, chunk_line));
            }
            let mut sub_start = pos;
            while sub_start < line_end {
                if line_end - sub_start <= target_bytes {
                    chunks.push((sub_start, next_pos, line_num));
                    break;
                }
                let step = pick_long_line_split(&decoded[sub_start..line_end], target_bytes);
                let sub_end = sub_start + step.max(1);
                chunks.push((sub_start, sub_end, line_num));
                sub_start = sub_end;
            }
            chunk_start = next_pos;
            chunk_line = next_line;
        } else if next_pos.saturating_sub(chunk_start) >= target_bytes && next_pos > chunk_start {
            chunks.push((chunk_start, next_pos, chunk_line));
            chunk_start = next_pos;
            chunk_line = next_line;
        }

        pos = next_pos;
        line_num = next_line;
        if pos >= clamped_end {
            break;
        }
    }

    if chunk_start < clamped_end {
        chunks.push((chunk_start, clamped_end, chunk_line));
    }

    chunks
}

fn detect_txt_heading(trimmed: &str) -> Option<(u8, String)> {
    if trimmed.is_empty() || trimmed.chars().count() > 60 {
        return None;
    }

    if trimmed.ends_with([
        '。', '！', '？', '；', '，', ',', ';', '.', '”', '’', '"', ')',
    ]) {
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
    } else {
        let after_juan = s.strip_prefix('卷')?;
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
    let (level, prefix_len) = if lower.starts_with("part ") || lower.starts_with("book ") {
        (1, 5)
    } else if lower.starts_with("volume ") {
        (1, 7)
    } else if lower.starts_with("chapter ") || lower.starts_with("section ") {
        (2, 8)
    } else {
        return None;
    };

    let after = s[prefix_len..].trim_start();
    let mut chars = after.chars().peekable();
    let mut num_len = 0usize;
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit()
            || matches!(c, 'I' | 'V' | 'X' | 'L' | 'C' | 'i' | 'v' | 'x' | 'l' | 'c')
        {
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
        "序",
        "序言",
        "自序",
        "前言",
        "引子",
        "楔子",
        "尾声",
        "后记",
        "番外",
        "完本感言",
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
    const EN_KEYWORDS: &[&str] = &[
        "prologue",
        "epilogue",
        "preface",
        "introduction",
        "appendix",
    ];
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
            '零' | '〇'
                | '一'
                | '二'
                | '两'
                | '三'
                | '四'
                | '五'
                | '六'
                | '七'
                | '八'
                | '九'
                | '十'
                | '百'
                | '千'
                | '万'
                | '壹'
                | '贰'
                | '叁'
                | '肆'
                | '伍'
                | '陆'
                | '柒'
                | '捌'
                | '玖'
                | '拾'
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

        let doc =
            parse_plain_text_bytes(src.as_bytes(), Some(Path::new("C:/book/story.txt")), None);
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
        assert!(doc
            .html
            .contains("&lt;script&gt;alert(&#39;xss&#39;)&lt;/script&gt;"));
        for item in &doc.toc {
            assert!(doc.html.contains(&format!("id=\"{}\"", item.id)));
        }
    }

    #[test]
    fn saved_txt_position_survives_insertion_renaming_and_reordering() {
        let section = |title: &str, body: &str| format!("{title}\n{}\n\n", body.repeat(40));
        let a = section("第一章 开端", "春日");
        let b = section("第二章 行旅", "芦苇与飞鸟");
        let c = section("第三章 再会", "秋风");
        let parse =
            |book: &str, pos| parse_plain_text_impl(book.as_bytes(), None, Some(1), 64, 1024, pos);
        let old = parse(&format!("{a}{b}{c}"), None).section.unwrap();
        let pos: crate::ReadingPosition = serde_json::from_value(serde_json::json!({
            "sectionIndex": 1, "scrollTop": 0, "scrollRatio": 0.3, "updatedAt": 1,
            "locator": {"sectionId": old.section_ids[1], "exact": "芦苇与飞鸟"}
        }))
        .unwrap();
        for (book, expected) in [
            (format!("{b}{a}{c}"), 0),
            (format!("{a}{c}{b}"), 2),
            (
                format!("{a}{c}{b}").replace("第二章 行旅", "第四章 改题"),
                2,
            ),
        ] {
            let doc = parse(&book, Some(&pos));
            assert_eq!(doc.section.unwrap().index, expected);
            assert!(doc.html.contains("芦苇与飞鸟"));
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

    #[test]
    fn handles_newline_flood_without_per_line_allocation() {
        let mut src = String::from("第一章 开始\n");
        src.push_str(&"\n".repeat(2_000_000));
        src.push_str("第二章 结尾\n正文。\n");

        let doc = parse_plain_text_bytes(
            src.as_bytes(),
            Some(Path::new("C:/book/newlines.txt")),
            None,
        );
        assert!(doc.toc.len() < 64);
        assert!(doc.toc[0].title.starts_with("第一章 开始"));
        assert_eq!(doc.toc.last().unwrap().title, "第二章 结尾");
        assert!(doc.section.is_some());
    }

    #[test]
    fn paginates_huge_single_line_txt_along_utf8_boundaries() {
        let single_line = "清晨的风穿过窗格，纸页在桌角轻轻翻动。".repeat(300);
        let sec0 = parse_plain_text_bytes_with_threshold(
            single_line.as_bytes(),
            Some(Path::new("C:/book/single-line.txt")),
            Some(0),
            2048,
            1024,
        );
        let info = sec0
            .section
            .as_ref()
            .expect("single huge line must paginate");
        assert!(info.total >= 4);
        assert!(!sec0.html.is_empty());

        let sec_last = parse_plain_text_bytes_with_threshold(
            single_line.as_bytes(),
            Some(Path::new("C:/book/single-line.txt")),
            Some(info.total - 1),
            2048,
            1024,
        );
        assert!(sec_last.html.contains("清晨的风穿过窗格"));
    }

    #[test]
    fn does_not_misdetect_binary_nul_bytes_as_utf16() {
        let binary_with_nul = [0x00u8, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0x00, 0x04];
        assert_eq!(detect_bomless_utf16(&binary_with_nul), None);

        let mut utf16le_no_bom = Vec::new();
        for ch in "Hello World".encode_utf16() {
            utf16le_no_bom.extend_from_slice(&ch.to_le_bytes());
        }
        assert_eq!(detect_bomless_utf16(&utf16le_no_bom), Some(UTF_16LE));

        let mut utf16be_no_bom = Vec::new();
        for ch in "Hello World".encode_utf16() {
            utf16be_no_bom.extend_from_slice(&ch.to_be_bytes());
        }
        assert_eq!(detect_bomless_utf16(&utf16be_no_bom), Some(UTF_16BE));
    }

    #[test]
    fn ignores_oversized_whitespace_padded_heading_line() {
        let padded_heading = format!("{}第一章 开始\n正文内容。\n", " ".repeat(2048));
        let doc = parse_plain_text_bytes_with_threshold(
            padded_heading.as_bytes(),
            Some(Path::new("C:/book/padded.txt")),
            Some(0),
            1024,
            512,
        );
        assert!(
            doc.toc.iter().all(|item| item.title != "第一章 开始"),
            "oversized whitespace-padded heading must not create mismatched TOC anchor"
        );
    }

    #[test]
    fn log_files_skip_chapter_detection_and_render_line_numbers() {
        let log = "2026-12-21 [INFO] 第 1 章\nChapter 2\n2026-12-21 [WARN] retry ok\n";
        let doc = parse_plain_text_bytes(log.as_bytes(), Some(Path::new("C:/logs/app.log")), None);
        assert_eq!(doc.format, DocumentFormat::PlainText);
        assert!(doc.dialect.name.starts_with("LOG"));
        assert!(doc.toc.is_empty());
        assert!(doc.html.contains("reed-log-view"));
        assert!(doc.html.contains("data-sourcepos=\"3:1-3:1\""));
        assert!(doc.html.contains("data-log-level=\"info\""));
        assert!(doc.html.contains("data-log-level=\"warn\""));
        assert!(doc.html.contains("reed-log-badge is-warn"));
        assert!(doc.html.contains("retry ok"));
    }

    #[test]
    fn detects_log_levels_with_strict_boundaries_and_stack_trace_inheritance() {
        assert_eq!(
            detect_log_level("2026-12-23 [ERROR] boom").map(|x| x.0),
            Some("error")
        );
        assert_eq!(
            detect_log_level("level=warn msg=slow").map(|x| x.0),
            Some("warn")
        );
        assert_eq!(
            detect_log_level("{\"level\":\"info\",\"msg\":\"ok\"}").map(|x| x.0),
            Some("info")
        );
        assert_eq!(
            detect_log_level("E/AndroidRuntime: crash").map(|x| x.0),
            Some("error")
        );
        assert_eq!(
            detect_log_level("2026-12-23 DEBUG trace id").map(|x| x.0),
            Some("debug")
        );
        // Boundary non-matches
        assert_eq!(
            detect_log_level("information error_count warningLabel debugged"),
            None
        );
        // UTF-8 safety around multibyte characters (60 CJK chars = 180 bytes -> boundary falls on char boundary)
        let zh = format!("{} [ERROR] 故障", "中文".repeat(25));
        let hit = detect_log_level(&zh).expect("detect level after multibyte chars");
        assert_eq!(hit.0, "error");
        assert_eq!(&zh[hit.1..hit.2], "ERROR");
        // Verify truncation inside a 3-byte UTF-8 character never panics
        let mid_utf8 = format!("a{} [ERROR] 故障", "中文".repeat(40));
        assert_eq!(detect_log_level(&mid_utf8), None);

        // Stack trace inherits error level for filtering
        let log = "2026-12-23 [ERROR] failed\n  at worker::run (main.rs:42)\nCaused by: io error\nplain line\n";
        let doc = parse_plain_text_bytes(log.as_bytes(), Some(Path::new("C:/logs/err.log")), None);
        assert!(doc.html.contains("class=\"reed-log-line is-log-cont\" data-log-level=\"error\" data-sourcepos=\"2:1-2:1\""));
        assert!(doc.html.contains("class=\"reed-log-line is-log-cont\" data-log-level=\"error\" data-sourcepos=\"3:1-3:1\""));
        assert!(doc
            .html
            .contains("<div class=\"reed-log-line\" data-sourcepos=\"4:1-4:1\">"));
    }

    #[test]
    fn auto_linkifies_safe_urls_in_txt_and_log_without_xss_or_internal_hosts() {
        let txt = concat!(
            "详见 https://en.wikipedia.org/wiki/Rust_(programming_language)，",
            "以及 (https://example.com/a?x=1&y=2)。\n",
            "拦截 http://mdasset.localhost/secret.png 与 <script>alert(1)</script>\n",
        );
        let doc = parse_plain_text_bytes(txt.as_bytes(), Some(Path::new("C:/doc/links.txt")), None);
        assert!(doc
            .html
            .contains("<a href=\"https://en.wikipedia.org/wiki/Rust_(programming_language)\">"));
        assert!(doc
            .html
            .contains("<a href=\"https://example.com/a?x=1&amp;y=2\">"));
        assert!(!doc.html.contains("href=\"http://mdasset.localhost"));
        assert!(!doc.html.contains("<script>"));
        assert!(doc.html.contains("&lt;script&gt;"));

        let log = "2026-12-23 [INFO] callback https://github.com/LORdDuk/reed ok\n";
        let log_doc =
            parse_plain_text_bytes(log.as_bytes(), Some(Path::new("C:/logs/url.log")), None);
        assert!(log_doc
            .html
            .contains("<a href=\"https://github.com/LORdDuk/reed\">"));
    }

    #[test]
    fn trims_long_url_punctuation_linearly_and_bounds_link_length() {
        // Regression for the O(n^2) bracket rescan: a huge run of trailing `)` must be trimmed
        // in linear time and still produce the base link.
        let mut line = String::from("see https://example.com/");
        line.push_str(&")".repeat(200_000));
        line.push_str(" tail\n");
        let doc = parse_plain_text_bytes(line.as_bytes(), Some(Path::new("C:/doc/long.txt")), None);
        assert!(doc
            .html
            .contains("<a href=\"https://example.com/\">https://example.com/</a>"));
        assert!(doc.html.contains("tail"));

        // Trailing punctuation rules match the original semantics.
        assert_eq!(
            trim_url_trailing_punctuation("https://example.com/x)."),
            "https://example.com/x"
        );
        assert_eq!(
            trim_url_trailing_punctuation("https://example.com/(x)"),
            "https://example.com/(x)"
        );
        assert_eq!(
            trim_url_trailing_punctuation("https://example.com/x))"),
            "https://example.com/x"
        );
        assert_eq!(
            trim_url_trailing_punctuation("https://example.com/a(b)c]"),
            "https://example.com/a(b)c"
        );

        // Balanced parentheses inside the URL survive while excess trailing brackets are dropped.
        let mut balanced = String::from("(https://example.com/a(b)c)");
        balanced.push_str(&"]".repeat(4096));
        let html = escape_html_with_links(&balanced);
        assert!(
            html.contains("<a href=\"https://example.com/a(b)c\">https://example.com/a(b)c</a>")
        );

        // URLs above the 4096-byte cap are not linkified.
        let long = format!("https://example.com/{}", "a".repeat(5000));
        assert!(!escape_html_with_links(&long).contains("<a href="));
    }

    #[test]
    fn log_level_detection_ignores_io_prefix_and_tokens_inside_urls_or_paths() {
        // `I/O` is not an Android logcat prefix; `[ERROR]` must win.
        let io_err = "2026-12-23 I/O error while reading [ERROR] disk";
        let hit = detect_log_level(io_err).expect("detect error");
        assert_eq!(hit.0, "error");
        assert_eq!(&io_err[hit.1..hit.2], "ERROR");

        let io_warn = "I/O [WARN] slow storage";
        let hit = detect_log_level(io_warn).expect("detect warn");
        assert_eq!(hit.0, "warn");
        assert_eq!(&io_warn[hit.1..hit.2], "WARN");

        // `I/O` / `I/O:` abbreviations and plain prose must not be classified.
        assert_eq!(detect_log_level("I/O: retry scheduled"), None);
        assert_eq!(detect_log_level("W/O any issues at all"), None);
        // Real logcat prefixes still work.
        assert_eq!(
            detect_log_level("I/ActivityManager: start proc").map(|x| x.0),
            Some("info")
        );
        assert_eq!(
            detect_log_level("12-23 08:00:00.123 E/AndroidRuntime(1234): crash").map(|x| x.0),
            Some("error")
        );

        // Severity words inside URLs or path segments are ignored.
        assert_eq!(
            detect_log_level("GET https://example.com/error/500 ok"),
            None
        );
        assert_eq!(detect_log_level("GET /api/error/500 done"), None);
        assert_eq!(detect_log_level("open C:\\logs\\warn\\app.log ok"), None);
        // A URL before the real token does not shadow it.
        let url_first = "see https://example.com/error/500 [ERROR] failed";
        let hit = detect_log_level(url_first).expect("detect error after url");
        assert_eq!(hit.0, "error");
        assert_eq!(&url_first[hit.1..hit.2], "ERROR");
        // Lowercase field values still work as a fallback when no uppercase token exists.
        assert_eq!(
            detect_log_level("warn https://example.com/error/500").map(|x| x.0),
            Some("warn")
        );
    }

    #[test]
    fn log_rendering_keeps_urls_containing_level_words_intact() {
        let log = concat!(
            "2026-12-23 [ERROR] GET https://example.com/error/500 failed\n",
            "2026-12-23 [INFO] fetch https://example.com/info/warn/debug ok\n",
            "I/O [ERROR] disk timeout\n",
            "GET https://example.com/error/only\n",
        );
        let doc = parse_plain_text_bytes(log.as_bytes(), Some(Path::new("C:/logs/err.log")), None);
        assert!(doc.html.contains(
            "<a href=\"https://example.com/error/500\">https://example.com/error/500</a>"
        ));
        assert!(doc.html.contains(
            "<a href=\"https://example.com/info/warn/debug\">https://example.com/info/warn/debug</a>"
        ));
        assert!(doc.html.contains("reed-log-badge is-error\">ERROR</span>"));
        assert!(doc
            .html
            .contains("data-log-level=\"error\" data-sourcepos=\"1:1-1:1\""));
        assert!(doc
            .html
            .contains("data-log-level=\"info\" data-sourcepos=\"2:1-2:1\""));
        assert!(doc
            .html
            .contains("data-log-level=\"error\" data-sourcepos=\"3:1-3:1\""));
        // `I/O [ERROR]` is an error line, never an info line.
        assert!(!doc
            .html
            .contains("data-log-level=\"info\" data-sourcepos=\"3:1-3:1\""));
        assert!(!doc
            .html
            .contains("data-log-level=\"info\" data-sourcepos=\"1:1-1:1\""));
        // The URL-only line has no badge and stays a complete link.
        assert!(!doc
            .html
            .contains("data-log-level=\"info\" data-sourcepos=\"4:1-4:1\""));
        assert!(doc.html.contains(
            "<a href=\"https://example.com/error/only\">https://example.com/error/only</a>"
        ));
    }
}
