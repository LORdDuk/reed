use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ammonia::{Builder, UrlRelative};
use comrak::Anchorizer;
use encoding_rs::Encoding;

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::error::CoreError;
use crate::format::DocumentFormat;
use crate::markdown::{compute_stats, RenderedDocument, TocItem};
use crate::plaintext::decode_text_bytes;
use crate::workspace::{
    contains_control_or_url_ws, has_url_scheme, is_disallowed_markdown_image_protocol,
    is_internal_protocol_url, is_protocol_relative_or_backslash_url, normalize_display_path,
    rewrite_relative_image, ImageRewrite,
};

pub const MAX_HTML_BYTES: u64 = 15 * 1024 * 1024;
pub const MAX_HTML_DATA_IMAGE_LEN: usize = 4 * 1024 * 1024;

const ALLOWED_DATA_IMAGE_PREFIXES: &[&str] = &[
    "data:image/png;base64,",
    "data:image/jpeg;base64,",
    "data:image/jpg;base64,",
    "data:image/webp;base64,",
    "data:image/gif;base64,",
];

/// Decode HTML bytes honoring `<meta charset>` hints before falling back to `decode_text_bytes`.
pub fn decode_html_bytes(bytes: &[u8]) -> (String, String) {
    if bytes.is_empty() {
        return (String::new(), "UTF-8".to_string());
    }
    if Encoding::for_bom(bytes).is_some() {
        return decode_text_bytes(bytes);
    }
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return (
            utf8.strip_prefix('\u{feff}')
                .unwrap_or(utf8)
                .replace("\r\n", "\n")
                .replace('\r', "\n"),
            "UTF-8".to_string(),
        );
    }
    if let Some(meta_enc) = detect_html_meta_charset(bytes) {
        let (decoded, _, _) = meta_enc.decode(bytes);
        let label = if meta_enc == encoding_rs::GBK {
            "GB18030".to_string()
        } else {
            meta_enc.name().to_string()
        };
        return (decoded.replace("\r\n", "\n").replace('\r', "\n"), label);
    }
    decode_text_bytes(bytes)
}

fn detect_html_meta_charset(bytes: &[u8]) -> Option<&'static Encoding> {
    let head_len = bytes.len().min(4096);
    let head_ascii: String = bytes[..head_len]
        .iter()
        .map(|&b| {
            if b.is_ascii() {
                b.to_ascii_lowercase() as char
            } else {
                ' '
            }
        })
        .collect();

    let mut pos = 0usize;
    while let Some(rel) = head_ascii[pos..].find("<meta") {
        let tag_start = pos + rel;
        let Some(tag_end_rel) = head_ascii[tag_start..].find('>') else {
            break;
        };
        let tag = &head_ascii[tag_start..tag_start + tag_end_rel + 1];
        if let Some(label) = extract_charset_label(tag) {
            if let Some(enc) = Encoding::for_label(label.as_bytes()) {
                return Some(enc);
            }
        }
        pos = tag_start + tag_end_rel + 1;
    }
    None
}

fn extract_charset_label(lower_meta_tag: &str) -> Option<&str> {
    let idx = lower_meta_tag.find("charset")?;
    let rest = lower_meta_tag[idx + "charset".len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    if let Some(q) = rest.chars().next().filter(|&c| c == '"' || c == '\'') {
        let inner = &rest[q.len_utf8()..];
        let end = inner.find(q)?;
        let label = inner[..end].trim();
        return (!label.is_empty()).then_some(label);
    }
    let end = rest
        .find(|c: char| c.is_ascii_whitespace() || matches!(c, ';' | '>' | '/' | '"' | '\''))
        .unwrap_or(rest.len());
    let label = rest[..end].trim();
    (!label.is_empty()).then_some(label)
}

/// Parse an offline HTML file into a strictly sanitized `RenderedDocument` with auto-generated TOC.
pub fn parse_html_bytes_with_scope(
    bytes: &[u8],
    path: Option<&Path>,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    let (decoded, encoding_label) = decode_html_bytes(bytes);

    // Extract `<title>` from `<head>` (or outside comments/svg/script) before sanitization.
    // `strip_html_to_plain_text` already decodes basic HTML entities exactly once.
    let html_title = extract_document_title(&decoded)
        .map(|s| collapse_whitespace(&s))
        .filter(|s| !s.is_empty());

    // Run html5ever-backed `ammonia` FIRST so comments, `<script>`, `<style>`, `<svg>`, `<head>`,
    // `<title>`, and malformed tags are canonically stripped before extracting/injecting TOC anchors.
    let sanitized = sanitize_offline_html(&decoded, path, asset_root);
    let (clean_html, toc) = inject_heading_anchors_and_toc(&sanitized, "user-content-");

    let plain_text = strip_html_to_plain_text(&clean_html);
    let stats = compute_stats(&plain_text);

    let normalized_path = path.map(normalize_display_path);
    let file_name = path
        .and_then(|p| p.file_name())
        .map(|name| name.to_string_lossy().into_owned());

    let title = html_title
        .or_else(|| {
            toc.iter()
                .find(|item| item.level == 1 && !item.title.trim().is_empty())
                .map(|item| item.title.clone())
        })
        .or_else(|| {
            path.and_then(|p| p.file_stem())
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "Untitled HTML".to_string());

    Ok(RenderedDocument {
        path: normalized_path,
        file_name,
        title,
        format: DocumentFormat::Html,
        encoding: Some(encoding_label.clone()),
        dialect: DialectInfo {
            id: "html".to_string(),
            name: format!("HTML 安全阅读 · {encoding_label}"),
            raw_html_policy: RawHtmlPolicy::Sanitized,
            extensions: vec!["html".to_string(), encoding_label],
        },
        html: clean_html,
        toc,
        stats,
        section: None,
        resource_url: None,
        file_size_bytes: None,
        front_matter: None,
    })
}

/// Extract clean searchable title and plain-text body from an offline HTML file.
pub(crate) fn extract_html_searchable_text(bytes: &[u8], path: Option<&Path>) -> (String, String) {
    let (decoded, _) = decode_html_bytes(bytes);
    let html_title = extract_document_title(&decoded)
        .map(|s| collapse_whitespace(&s))
        .filter(|s| !s.is_empty());
    let sanitized = sanitize_offline_html(&decoded, None, None);
    let plain = strip_html_to_plain_text(&sanitized);

    let title = html_title
        .or_else(|| {
            path.and_then(|p| p.file_stem())
                .map(|s| s.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "Untitled HTML".to_string());
    (title, plain)
}

fn is_safe_raster_data_image(value: &str) -> bool {
    if value.len() > MAX_HTML_DATA_IMAGE_LEN || contains_control_or_url_ws(value) {
        return false;
    }
    ALLOWED_DATA_IMAGE_PREFIXES.iter().any(|prefix| {
        value
            .as_bytes()
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
    })
}

fn sanitize_offline_html(
    raw_html: &str,
    doc_path: Option<&Path>,
    asset_root: Option<&Path>,
) -> String {
    let doc_path_owned: Option<PathBuf> = doc_path.map(Path::to_path_buf);
    let asset_root_owned: Option<PathBuf> = asset_root.map(Path::to_path_buf);

    let mut builder = Builder::default();
    builder
        // Note: intentionally exclude "form" so pages wrapping body content in `<form>` keep their text,
        // while interactive form control tags (`textarea`, `select`, `button`, `input`) remain stripped.
        .add_clean_content_tags([
            "script", "style", "iframe", "object", "embed", "applet", "textarea", "select",
            "button", "noscript", "template", "svg", "head", "title", "meta", "link", "base",
        ])
        .add_tags([
            "details",
            "summary",
            "kbd",
            "mark",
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
        .add_generic_attributes(["id", "title", "lang", "dir", "align"])
        .add_tag_attributes("a", ["href"])
        .add_tag_attributes("code", ["class"])
        .add_tag_attributes("details", ["open"])
        .add_tag_attributes("img", ["src", "alt", "width", "height", "title"])
        .add_tag_attributes("td", ["align", "colspan", "rowspan"])
        .add_tag_attributes("th", ["align", "colspan", "rowspan"])
        .add_tag_attributes("ol", ["start"])
        .url_schemes(HashSet::from(["http", "https", "mailto", "mdasset", "data"]))
        .url_relative(UrlRelative::PassThrough)
        .link_rel(None)
        .attribute_filter(move |element, attribute, value| -> Option<Cow<'_, str>> {
            if attribute == "id" {
                let trimmed = value.trim();
                if trimmed.is_empty()
                    || matches!(
                        trimmed,
                        "app" | "close-dialog-title" | "close-dialog-desc"
                    )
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
                if has_url_scheme(trimmed) {
                    let Ok(parsed) = ammonia::Url::parse(trimmed) else {
                        return None;
                    };
                    if !matches!(parsed.scheme(), "http" | "https" | "mailto") {
                        return None;
                    }
                }
                return Some(Cow::Borrowed(trimmed));
            }

            if element == "code" && attribute == "class" {
                let filtered: Vec<&str> = value
                    .split_whitespace()
                    .filter(|token| {
                        token.strip_prefix("language-").is_some_and(|lang| {
                            !lang.is_empty()
                                && lang.chars().all(|c| {
                                    c.is_ascii_alphanumeric()
                                        || matches!(c, '-' | '_' | '+' | '#')
                                })
                        })
                    })
                    .collect();
                if filtered.is_empty() {
                    return None;
                }
                return Some(Cow::Owned(filtered.join(" ")));
            }

            if element == "img" && attribute == "src" {
                if contains_control_or_url_ws(value) {
                    return None;
                }
                let trimmed = value.trim();
                if trimmed.is_empty() || is_protocol_relative_or_backslash_url(trimmed) {
                    return None;
                }
                if trimmed
                    .as_bytes()
                    .get(..5)
                    .is_some_and(|head| head.eq_ignore_ascii_case(b"data:"))
                {
                    return is_safe_raster_data_image(trimmed).then_some(Cow::Borrowed(trimmed));
                }
                if is_internal_protocol_url(trimmed)
                    || is_disallowed_markdown_image_protocol(trimmed)
                {
                    return None;
                }
                if let (Some(doc_p), Some(root_p)) =
                    (doc_path_owned.as_deref(), asset_root_owned.as_deref())
                {
                    return match rewrite_relative_image(doc_p, trimmed, root_p) {
                        ImageRewrite::Keep => Some(Cow::Borrowed(trimmed)),
                        ImageRewrite::Rewritten(url) => Some(Cow::Owned(url)),
                        ImageRewrite::Blocked => None,
                    };
                }
                if let Ok(parsed) = ammonia::Url::parse(trimmed) {
                    if matches!(parsed.scheme(), "http" | "https") {
                        return Some(Cow::Borrowed(trimmed));
                    }
                }
                return None;
            }

            Some(Cow::Borrowed(value))
        });

    builder.clean(raw_html).to_string()
}

/// Extract the HTML document `<title>`, preferring `<head>` and ignoring comments/`<svg>`/`<script>`.
fn extract_document_title(input: &str) -> Option<String> {
    if let Some(head_inner) = find_first_element_inner_ci(input, "head") {
        if let Some(title_inner) = find_first_element_inner_ci(head_inner, "title") {
            let text = strip_html_to_plain_text(title_inner);
            if !text.trim().is_empty() {
                return Some(text);
            }
        }
        return None;
    }
    let title_inner = find_first_element_inner_ci(input, "title")?;
    Some(strip_html_to_plain_text(title_inner))
}

/// Find the inner slice of the FIRST matching `<tag ...>...</tag>` while skipping HTML comments,
/// `<script>`, `<style>`, `<svg>`, `<noscript>`, and `<template>` blocks (unless `tag` itself matches).
fn find_first_element_inner_ci<'a>(input: &'a str, tag: &str) -> Option<&'a str> {
    let bytes = input.as_bytes();
    let tag_bytes = tag.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes.get(i..i + 4) == Some(b"<!--") {
            if let Some(end_rel) = find_subsequence(&bytes[i + 4..], b"-->") {
                i = i + 4 + end_rel + 3;
                continue;
            }
            return None;
        }
        if let Some((name_start, name_end)) = parse_open_tag_name(bytes, i) {
            let name = &bytes[name_start..name_end];
            let open_end = find_char_outside_quotes(input, name_end, '>')?;
            if name.eq_ignore_ascii_case(tag_bytes) {
                let content_start = open_end + 1;
                let close_end = find_first_close_tag_ci(bytes, content_start, tag_bytes)?;
                return Some(&input[content_start..close_end]);
            }
            if !tag_bytes.eq_ignore_ascii_case(b"script") && name.eq_ignore_ascii_case(b"script")
                || !tag_bytes.eq_ignore_ascii_case(b"style") && name.eq_ignore_ascii_case(b"style")
                || !tag_bytes.eq_ignore_ascii_case(b"svg") && name.eq_ignore_ascii_case(b"svg")
                || !tag_bytes.eq_ignore_ascii_case(b"noscript")
                    && name.eq_ignore_ascii_case(b"noscript")
                || !tag_bytes.eq_ignore_ascii_case(b"template")
                    && name.eq_ignore_ascii_case(b"template")
            {
                let is_self_closing = bytes[open_end.saturating_sub(1)] == b'/';
                if is_self_closing {
                    i = open_end + 1;
                } else {
                    let close_pos = find_first_close_tag_ci(bytes, open_end + 1, name)?;
                    let after_close =
                        find_char_outside_quotes(input, close_pos + 2 + name.len(), '>')
                            .map_or(bytes.len(), |p| p + 1);
                    i = after_close;
                }
                continue;
            }
            i = open_end + 1;
            continue;
        }
        i += 1;
    }
    None
}

fn parse_open_tag_name(bytes: &[u8], lt_pos: usize) -> Option<(usize, usize)> {
    let start = lt_pos + 1;
    let first = *bytes.get(start)?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let mut end = start + 1;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'-') {
        end += 1;
    }
    let after = bytes.get(end).copied();
    if matches!(
        after,
        None | Some(b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r')
    ) {
        Some((start, end))
    } else {
        None
    }
}

fn find_first_close_tag_ci(bytes: &[u8], from: usize, tag_bytes: &[u8]) -> Option<usize> {
    let mut i = from;
    while i + 2 + tag_bytes.len() <= bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && bytes[i + 2..i + 2 + tag_bytes.len()].eq_ignore_ascii_case(tag_bytes)
        {
            let after = bytes.get(i + 2 + tag_bytes.len()).copied();
            if matches!(after, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/')) {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn find_char_outside_quotes(input: &str, from: usize, target: char) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, b) in input.as_bytes().get(from..)?.iter().enumerate() {
        match quote {
            Some(q) if *b == q => quote = None,
            Some(_) => {}
            None if *b == b'"' || *b == b'\'' => quote = Some(*b),
            None if *b as char == target => return Some(from + idx),
            None => {}
        }
    }
    None
}

pub(crate) fn inject_heading_anchors_and_toc(input: &str, prefix: &str) -> (String, Vec<TocItem>) {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len() + 256);
    let mut toc = Vec::new();
    let mut anchorizer = Anchorizer::new();
    let mut cursor = 0usize;
    let mut line_num = 1usize;

    while cursor < input.len() {
        let Some(rel_lt) = input[cursor..].find('<') else {
            out.push_str(&input[cursor..]);
            break;
        };
        let tag_start = cursor + rel_lt;
        line_num += input[cursor..tag_start]
            .bytes()
            .filter(|&b| b == b'\n')
            .count();
        out.push_str(&input[cursor..tag_start]);

        let b1 = bytes.get(tag_start + 1).copied();
        let b2 = bytes.get(tag_start + 2).copied();
        let b3 = bytes.get(tag_start + 3).copied();
        if matches!(b1, Some(b'h' | b'H'))
            && matches!(b2, Some(b'1'..=b'6'))
            && matches!(b3, Some(b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r'))
        {
            let level = b2.unwrap_or(b'1') - b'0';
            let tag_name = [b'h', b'0' + level];
            if let Some(open_end) = find_char_outside_quotes(input, tag_start, '>') {
                if let Some(close_pos) = find_first_close_tag_ci(bytes, open_end + 1, &tag_name) {
                    if let Some(close_end) = find_char_outside_quotes(input, close_pos, '>') {
                        let inner_html = &input[open_end + 1..close_pos];
                        let heading_text =
                            collapse_whitespace(&strip_html_to_plain_text(inner_html));
                        if heading_text.is_empty() {
                            out.push_str(&input[tag_start..=close_end]);
                        } else {
                            let slug = anchorizer.anchorize(&heading_text);
                            let id = format!("{prefix}{slug}");
                            toc.push(TocItem {
                                id: id.clone(),
                                level,
                                title: heading_text,
                                line: line_num,
                                section_index: None,
                            });
                            let raw_attrs = strip_id_attr(&input[tag_start + 3..open_end]);
                            out.push_str(&format!(
                                "<h{level} id=\"{}\"{raw_attrs}>",
                                escape_attr(&id)
                            ));
                            out.push_str(inner_html);
                            out.push_str(&format!("</h{level}>"));
                        }
                        line_num += input[tag_start..=close_end]
                            .bytes()
                            .filter(|&b| b == b'\n')
                            .count();
                        cursor = close_end + 1;
                        continue;
                    }
                }
            }
        }

        out.push('<');
        cursor = tag_start + 1;
    }

    (out, toc)
}

fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn strip_id_attr(attrs: &str) -> String {
    let mut out = String::new();
    let bytes = attrs.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let name = &attrs[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut val_part = "";
        if i < bytes.len() && bytes[i] == b'=' {
            let eq_start = i;
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
            } else {
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
            }
            val_part = &attrs[eq_start..i];
        }
        if !name.eq_ignore_ascii_case("id") {
            out.push(' ');
            out.push_str(name);
            out.push_str(val_part);
        }
    }
    out
}

pub(crate) fn strip_html_to_plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut quote: Option<u8> = None;
    let mut tag_buf = String::new();

    for ch in html.chars() {
        if !in_tag {
            if ch == '<' {
                in_tag = true;
                quote = None;
                tag_buf.clear();
            } else {
                out.push(ch);
            }
        } else {
            let b = ch as u8;
            match quote {
                Some(q) if ch.is_ascii() && b == q => quote = None,
                Some(_) => {}
                None if ch == '"' || ch == '\'' => quote = Some(b),
                None if ch == '>' => {
                    in_tag = false;
                    let name = tag_buf
                        .trim()
                        .trim_start_matches('/')
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if matches!(
                        name.as_str(),
                        "p" | "div"
                            | "br"
                            | "li"
                            | "tr"
                            | "h1"
                            | "h2"
                            | "h3"
                            | "h4"
                            | "h5"
                            | "h6"
                            | "blockquote"
                            | "pre"
                            | "section"
                            | "article"
                    ) && !out.ends_with('\n')
                    {
                        out.push('\n');
                    }
                }
                None => tag_buf.push(ch),
            }
        }
    }

    let decoded = decode_basic_entities(&out);
    let mut cleaned = String::with_capacity(decoded.len());
    for line in decoded.lines() {
        let t = line.trim();
        if !t.is_empty() {
            cleaned.push_str(t);
            cleaned.push('\n');
        }
    }
    cleaned
}

fn decode_basic_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';').filter(|&pos| pos <= 12) else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" | "#39" => out.push('\''),
            "nbsp" => out.push(' '),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                if let Ok(cp) = u32::from_str_radix(&entity[2..], 16) {
                    if let Some(ch) = char::from_u32(cp) {
                        out.push(ch);
                    }
                }
            }
            _ if entity.starts_with('#') => {
                if let Ok(cp) = entity[1..].parse::<u32>() {
                    if let Some(ch) = char::from_u32(cp) {
                        out.push(ch);
                    }
                }
            }
            _ => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::GBK;
    use tempfile::TempDir;

    #[test]
    fn sanitizes_xss_svg_data_uri_and_forged_internal_urls() {
        let html = r#"<!doctype html>
<html>
<head><title>Safe Page &amp; Notes</title><script>evil()</script><style>body{display:none}</style></head>
<body>
  <h1>欢迎阅读</h1>
  <p onclick="alert(1)">Hello <a href="javascript:alert(2)">bad link</a> <a href="http://mdasset.localhost/a.png">internal</a></p>
  <iframe src="https://evil.example"></iframe>
  <img src="data:image/svg+xml;base64,PHN2Zy8+" alt="svg-xss">
  <img src="data:image/png;base64,iVBORw0KGgo=" alt="ok-png">
  <img src="http://bookasset.localhost/abc/cover.png" alt="forged-book">
</body>
</html>"#;
        let doc = parse_html_bytes_with_scope(html.as_bytes(), None, None).expect("parse html");
        assert_eq!(doc.format, DocumentFormat::Html);
        assert_eq!(doc.title, "Safe Page & Notes");
        assert!(!doc.html.contains("<script"));
        assert!(!doc.html.contains("<style"));
        assert!(!doc.html.contains("<iframe"));
        assert!(!doc.html.contains("onclick"));
        assert!(!doc.html.contains("javascript:"));
        assert!(!doc.html.contains("mdasset.localhost"));
        assert!(!doc.html.contains("bookasset.localhost"));
        assert!(!doc.html.contains("image/svg+xml"));
        assert!(doc.html.contains("data:image/png;base64,iVBORw0KGgo="));
        assert_eq!(doc.toc.len(), 1);
        assert_eq!(doc.toc[0].title, "欢迎阅读");
    }

    #[test]
    fn rewrites_in_scope_relative_images_and_blocks_traversal() {
        let temp = TempDir::new().unwrap();
        let page = temp.path().join("article.html");
        let img = temp.path().join("pic.png");
        std::fs::write(&img, b"\x89PNG").unwrap();
        let html = r#"<html><body>
          <img src="./pic.png" alt="local">
          <img src="../outside.png" alt="blocked">
        </body></html>"#;
        let doc = parse_html_bytes_with_scope(html.as_bytes(), Some(&page), Some(temp.path()))
            .expect("parse scoped html");
        assert!(
            doc.html.contains("mdasset.localhost/pic.png")
                || doc.html.contains("mdasset://localhost/pic.png")
        );
        assert!(!doc.html.contains("outside.png"));
    }

    #[test]
    fn handles_non_ascii_image_paths_and_data_uris_without_panicking() {
        let temp = TempDir::new().unwrap();
        let page = temp.path().join("cn.html");
        let cn_img = temp.path().join("图片.png");
        std::fs::write(&cn_img, b"\x89PNG").unwrap();
        let html = r#"<html><body>
          <img src="图片.png" alt="cn">
          <img src="data:image/png;base64,AAAAAAAAA中" alt="bad-data">
        </body></html>"#;
        let doc = parse_html_bytes_with_scope(html.as_bytes(), Some(&page), Some(temp.path()))
            .expect("must not panic on utf-8 boundaries");
        assert!(doc.html.contains("%E5%9B%BE%E7%89%87.png"));
    }

    #[test]
    fn extracts_head_title_once_keeps_form_text_and_ignores_comments_and_svg_titles() {
        let html = r#"<!doctype html>
<html>
<head>
  <title>Real &amp;lt;Title&amp;gt;</title>
  <script>var x="<body>fake</body>";</script>
</head>
<body>
  <!-- <h1>Commented</h1> -->
  <form>
    <h1>Form Heading</h1>
    <svg><title>SVG Tooltip</title></svg>
    <p>Visible</p>
  </form>
  <script>alert(1)</script >
</body>
</html>"#;
        let doc = parse_html_bytes_with_scope(html.as_bytes(), None, None).expect("parse html");
        assert_eq!(doc.title, "Real &lt;Title&gt;");
        assert_eq!(doc.toc.len(), 1);
        assert_eq!(doc.toc[0].title, "Form Heading");
        assert!(doc.html.contains("Form Heading"));
        assert!(doc.html.contains("Visible"));
        assert!(!doc.html.contains("Commented"));
        assert!(!doc.html.contains("SVG Tooltip"));
        assert!(!doc.html.contains("alert(1)"));
        assert!(!doc.html.contains("<form"));
    }

    #[test]
    fn honors_meta_charset_gbk_and_deduplicates_cjk_toc_ids() {
        let raw = r#"<html><head><meta charset="gbk"><title>中文标题</title></head><body><h1>章节</h1><p>内容</p><h2>章节</h2></body></html>"#;
        let (gbk_bytes, _, _) = GBK.encode(raw);
        let doc = parse_html_bytes_with_scope(&gbk_bytes, Some(Path::new("C:/doc/a.html")), None)
            .expect("parse gbk html");
        assert_eq!(doc.title, "中文标题");
        assert_eq!(doc.toc.len(), 2);
        assert_ne!(doc.toc[0].id, doc.toc[1].id);
        assert!(doc.html.contains(&format!("id=\"{}\"", doc.toc[0].id)));
        assert!(doc.html.contains(&format!("id=\"{}\"", doc.toc[1].id)));
    }
}
