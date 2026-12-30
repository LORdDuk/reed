use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ammonia::{Builder, UrlRelative};
use comrak::nodes::{AstNode, NodeValue};
use comrak::{format_html, parse_document, Anchorizer, Arena};
use serde::{Deserialize, Serialize};

use crate::dialect::{DialectInfo, MarkdownDialect};
use crate::error::CoreError;
use crate::extensions::DocumentHookPipeline;
use crate::format::{is_mdx_file, DocumentFormat};
use crate::workspace::{
    contains_control_or_url_ws, has_url_scheme, is_disallowed_markdown_image_protocol,
    is_internal_protocol_url, is_protocol_relative_or_backslash_url, normalize_display_path,
    rewrite_relative_image, ImageRewrite,
};

/// Single heading item extracted directly from the `comrak` AST or chapter detector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TocItem {
    pub id: String,
    pub level: u8,
    pub title: String,
    pub line: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_index: Option<usize>,
}

/// Section navigation metadata for paginated long documents (e.g. multi-chapter TXT).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSectionInfo {
    /// Ordered stable IDs for remapping annotations without mutating the stored originals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub section_ids: Vec<String>,
    pub index: usize,
    pub total: usize,
    pub title: String,
    pub has_prev: bool,
    pub has_next: bool,
}

/// Arbitrary top-level key/value metadata entry extracted from YAML frontmatter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontMatterField {
    pub key: String,
    pub value: String,
}

/// Structured YAML frontmatter metadata extracted from the head of a Markdown document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DocumentFrontMatter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<FrontMatterField>,
    pub raw: String,
}

/// Basic reading statistics computed alongside document parsing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentStats {
    pub lines: usize,
    pub words: usize,
    pub chars: usize,
    #[serde(default)]
    pub cjk_chars: usize,
    #[serde(default)]
    pub latin_words: usize,
    #[serde(default)]
    pub reading_minutes: usize,
}

/// Authoritative parsed document output returned to Tauri and the WebView UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderedDocument {
    pub path: Option<String>,
    pub file_name: Option<String>,
    pub title: String,
    #[serde(default)]
    pub format: DocumentFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    pub dialect: DialectInfo,
    pub html: String,
    pub toc: Vec<TocItem>,
    pub stats: DocumentStats,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<DocumentSectionInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front_matter: Option<DocumentFrontMatter>,
}

const MAX_FRONT_MATTER_RAW_BYTES: usize = 16 * 1024;
const MAX_FRONT_MATTER_TAGS: usize = 32;
const MAX_FRONT_MATTER_ALIASES: usize = 32;
const MAX_FRONT_MATTER_EXTRA_FIELDS: usize = 32;

/// Parse Markdown into sanitized HTML, TOC items, title, and document stats using `comrak`
/// as the single source of truth.
pub fn parse_markdown(
    source: &str,
    path: Option<&Path>,
    dialect: &MarkdownDialect,
) -> Result<RenderedDocument, CoreError> {
    let asset_root = path.and_then(Path::parent);
    parse_markdown_with_scope(source, path, asset_root, dialect)
}

/// Parse Markdown and rewrite in-scope relative images to the `mdasset` custom protocol.
pub fn parse_markdown_with_scope(
    source: &str,
    path: Option<&Path>,
    asset_root: Option<&Path>,
    dialect: &MarkdownDialect,
) -> Result<RenderedDocument, CoreError> {
    let hooks = DocumentHookPipeline::with_default_hooks();
    parse_markdown_with_hooks(source, path, asset_root, dialect, &hooks)
}

/// Parse Markdown with explicit post-parse `DocumentHookPipeline` execution.
pub fn parse_markdown_with_hooks(
    source: &str,
    path: Option<&Path>,
    asset_root: Option<&Path>,
    dialect: &MarkdownDialect,
    hooks: &DocumentHookPipeline,
) -> Result<RenderedDocument, CoreError> {
    let raw_source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mdx_mode = path.is_some_and(is_mdx_file);
    let preprocessed: Cow<'_, str> = if mdx_mode {
        Cow::Owned(preprocess_mdx_source(raw_source))
    } else {
        Cow::Borrowed(raw_source)
    };
    let clean_source = preprocessed.as_ref();
    let options = dialect.to_comrak_options();

    let arena = Arena::new();
    let root = parse_document(&arena, clean_source, &options);

    let (front_matter, body_for_stats) = extract_front_matter(root, clean_source);
    let toc = extract_toc(root, &dialect.header_id_prefix);

    let rewritten_asset_urls = if let (Some(doc_path), Some(root_dir)) = (path, asset_root) {
        rewrite_image_nodes(root, doc_path, root_dir)
    } else {
        HashSet::new()
    };

    let mut html = String::with_capacity(clean_source.len().saturating_mul(2));
    format_html(root, &options, &mut html).map_err(|err| CoreError::Render(err.to_string()))?;

    html = apply_block_ids(&html);
    html = sanitize_markdown_html(&html, path, asset_root, rewritten_asset_urls);

    let normalized_path = path.map(normalize_display_path);
    let file_name = path
        .and_then(|p| p.file_name())
        .map(|name| name.to_string_lossy().into_owned());

    let title = toc
        .iter()
        .find(|item| item.level == 1 && !item.title.trim().is_empty())
        .map(|item| item.title.clone())
        .or_else(|| {
            path.and_then(|p| p.file_stem())
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "Untitled".to_string());

    let mut stats = compute_stats(body_for_stats);
    stats.lines = if raw_source.is_empty() {
        0
    } else {
        raw_source.lines().count()
    };

    let mut dialect_info = dialect.info();
    if mdx_mode {
        dialect_info.name = format!("{} (MDX 兼容)", dialect_info.name);
    }

    let mut doc = RenderedDocument {
        path: normalized_path,
        file_name,
        title,
        format: DocumentFormat::Markdown,
        encoding: Some("UTF-8".to_string()),
        dialect: dialect_info,
        html,
        toc,
        stats,
        section: None,
        resource_url: None,
        file_size_bytes: None,
        front_matter,
    };

    hooks.run(&mut doc)?;
    Ok(doc)
}

fn preprocess_mdx_source(source: &str) -> String {
    const MAX_MULTILINE_ESM_LINES: usize = 32;

    let mut out = String::with_capacity(source.len());
    let mut active_fence: Option<(char, usize)> = None;
    let mut in_frontmatter = false;
    let mut first_line = true;
    let mut in_multiline_esm = false;
    let mut multiline_esm_count = 0usize;

    for raw_line in source.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim_start();

        if first_line {
            first_line = false;
            if trimmed == "---" {
                in_frontmatter = true;
                out.push_str(raw_line);
                out.push('\n');
                continue;
            }
        } else if in_frontmatter {
            if trimmed == "---" || trimmed == "..." {
                in_frontmatter = false;
            }
            out.push_str(raw_line);
            out.push('\n');
            continue;
        }

        if let Some((fence_char, fence_len)) = active_fence {
            let count = trimmed.chars().take_while(|&c| c == fence_char).count();
            if count >= fence_len && trimmed[count * fence_char.len_utf8()..].trim().is_empty() {
                active_fence = None;
            }
            out.push_str(raw_line);
            out.push('\n');
            continue;
        }

        if in_multiline_esm {
            multiline_esm_count += 1;
            let trimmed_end = line.trim_end();
            let ends_esm = trimmed_end.contains('}')
                || trimmed_end.contains("from ")
                || trimmed_end.ends_with(';')
                || multiline_esm_count >= MAX_MULTILINE_ESM_LINES;
            if ends_esm {
                in_multiline_esm = false;
                multiline_esm_count = 0;
            }
            out.push('\n');
            continue;
        }

        if let Some(first_ch) = trimmed.chars().next() {
            if first_ch == '`' || first_ch == '~' {
                let count = trimmed.chars().take_while(|&c| c == first_ch).count();
                if count >= 3 {
                    active_fence = Some((first_ch, count));
                    out.push_str(raw_line);
                    out.push('\n');
                    continue;
                }
            }
        }

        // Strip top-level ESM import/export statements while keeping line numbers aligned.
        let is_top_level_esm = line.starts_with("import ")
            || line.starts_with("export default ")
            || line.starts_with("export const ")
            || line.starts_with("export let ")
            || line.starts_with("export var ")
            || line.starts_with("export function ")
            || line.starts_with("export {")
            || line.starts_with("export * ");
        if is_top_level_esm {
            let starts_multiline_braces = (line.starts_with("import ")
                || line.starts_with("export {"))
                && line.contains('{')
                && !line.contains('}');
            if starts_multiline_braces {
                in_multiline_esm = true;
                multiline_esm_count = 1;
            }
            out.push('\n');
            continue;
        }

        out.push_str(raw_line);
        out.push('\n');
    }

    if !source.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    out
}

fn rewrite_image_nodes<'a>(
    root: &'a AstNode<'a>,
    doc_path: &Path,
    asset_root: &Path,
) -> HashSet<String> {
    let mut rewritten = HashSet::new();
    for node in root.descendants() {
        let mut data = node.data.borrow_mut();
        if let NodeValue::Image(ref mut link) = data.value {
            match rewrite_relative_image(doc_path, &link.url, asset_root) {
                ImageRewrite::Keep => {}
                ImageRewrite::Rewritten(url) => {
                    rewritten.insert(url.clone());
                    link.url = url;
                }
                ImageRewrite::Blocked => link.url.clear(),
            }
        }
    }
    rewritten
}

fn sanitize_markdown_html(
    raw_html: &str,
    doc_path: Option<&Path>,
    asset_root: Option<&Path>,
    rewritten_asset_urls: HashSet<String>,
) -> String {
    let doc_path_owned: Option<PathBuf> = doc_path.map(Path::to_path_buf);
    let asset_root_owned: Option<PathBuf> = asset_root.map(Path::to_path_buf);

    let mut builder = Builder::default();
    builder
        .add_clean_content_tags([
            "script", "style", "iframe", "object", "embed", "applet", "textarea", "select",
            "button", "noscript", "template", "svg",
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
            "input",
        ])
        .add_generic_attributes([
            "id",
            "title",
            "lang",
            "dir",
            "align",
            "data-sourcepos",
            "data-math-style",
        ])
        .add_tag_attributes(
            "a",
            [
                "href",
                "data-wikilink",
                "aria-hidden",
                "aria-describedby",
                "data-footnote-ref",
                "data-footnote-backref",
            ],
        )
        .add_allowed_classes("a", ["anchor", "footnote-backref"])
        .add_allowed_classes(
            "div",
            [
                "markdown-alert",
                "markdown-alert-note",
                "markdown-alert-tip",
                "markdown-alert-important",
                "markdown-alert-warning",
                "markdown-alert-caution",
            ],
        )
        .add_allowed_classes("p", ["markdown-alert-title"])
        .add_allowed_classes("span", ["reed-block-id"])
        .add_tag_attributes("span", ["aria-hidden"])
        .add_tag_attributes("section", ["data-footnotes"])
        .add_allowed_classes("section", ["footnotes"])
        .add_allowed_classes("sup", ["footnote-ref"])
        .add_tag_attributes("code", ["class"])
        .add_tag_attributes("details", ["open"])
        .add_tag_attributes("img", ["src", "alt", "width", "height", "title"])
        .add_tag_attributes("td", ["align", "colspan", "rowspan"])
        .add_tag_attributes("th", ["align", "colspan", "rowspan"])
        .add_tag_attributes("ol", ["start"])
        .add_tag_attributes("input", ["checked"])
        .set_tag_attribute_value("input", "type", "checkbox")
        .set_tag_attribute_value("input", "disabled", "")
        .url_schemes(HashSet::from([
            "http", "https", "mailto", "mdasset", "data",
        ]))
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

            if element == "a" && attribute == "data-wikilink" {
                return if value == "true" {
                    Some(Cow::Borrowed("true"))
                } else {
                    None
                };
            }

            if attribute == "data-block-id" {
                return is_valid_block_id(value).then_some(Cow::Borrowed(value));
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
                                    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '#')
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
                    return crate::html::is_safe_raster_data_image(trimmed)
                        .then_some(Cow::Borrowed(trimmed));
                }
                if rewritten_asset_urls.contains(trimmed) {
                    return Some(Cow::Borrowed(trimmed));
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
                    if matches!(parsed.scheme(), "http" | "https")
                        && !is_internal_protocol_url(trimmed)
                        && !is_disallowed_markdown_image_protocol(trimmed)
                    {
                        return Some(Cow::Borrowed(trimmed));
                    }
                }
                return None;
            }

            Some(Cow::Borrowed(value))
        });

    for tag in ["p", "li", "blockquote", "h1", "h2", "h3", "h4", "h5", "h6"] {
        builder.add_tag_attributes(tag, ["data-block-id"]);
    }

    builder.clean(raw_html).to_string()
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

fn block_tag_name(name: &str) -> Option<&'static str> {
    match name {
        "p" => Some("p"),
        "li" => Some("li"),
        "blockquote" => Some("blockquote"),
        "h1" => Some("h1"),
        "h2" => Some("h2"),
        "h3" => Some("h3"),
        "h4" => Some("h4"),
        "h5" => Some("h5"),
        "h6" => Some("h6"),
        _ => None,
    }
}

fn trailing_block_id(out: &str) -> Option<(usize, &str)> {
    let trimmed = out.trim_end();
    // Headings end with `<a href="#..." ...></a>` anchor tags in Reed's HTML; skip nothing if trailing text directly matches.
    let space = trimmed.rfind(' ')?;
    let id = trimmed[space + 1..].strip_prefix('^')?;
    if !is_valid_block_id(id) {
        return None;
    }
    Some((space, id))
}

fn apply_block_ids(html: &str) -> String {
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len() + 64);
    let mut stack: Vec<(&'static str, usize)> = Vec::new();
    let mut attr_insertions: Vec<(usize, String)> = Vec::new();
    let mut skip_depth = 0usize;
    let mut i = 0usize;

    while i < html.len() {
        if bytes[i] != b'<' {
            let next = html[i..].find('<').map(|p| i + p).unwrap_or(html.len());
            out.push_str(&html[i..next]);
            i = next;
            continue;
        }
        let Some(rel_end) = html[i..].find('>') else {
            out.push_str(&html[i..]);
            break;
        };
        let tag_end = i + rel_end + 1;
        let tag = &html[i..tag_end];
        let lower = tag.to_ascii_lowercase();

        if let Some(rest) = lower.strip_prefix("</") {
            let name = rest.trim_end_matches('>').trim();
            if name == "pre" || name == "code" {
                skip_depth = skip_depth.saturating_sub(1);
                out.push_str(tag);
                i = tag_end;
                continue;
            }
            if let Some(block) = block_tag_name(name) {
                if let Some(pos) = stack.iter().rposition(|(n, _)| *n == block) {
                    let (_, open_pos) = stack.remove(pos);
                    if skip_depth == 0 {
                        // In comrak, `header_ids` injects `<a href="#..." ...></a>` at the end
                        // of headings right before `</hN>`, so inspect before any trailing empty anchor.
                        let mut saved_suffix = String::new();
                        if block.starts_with('h') && block.len() == 2 {
                            let trim_end_ws = out.trim_end().len();
                            let before_ws = &out[..trim_end_ws];
                            if let Some(a_start) = before_ws.rfind("<a ") {
                                if before_ws[a_start..].ends_with("</a>")
                                    && (before_ws[a_start..].contains("aria-hidden=\"true\"")
                                        || before_ws[a_start..].contains("class=\"anchor\""))
                                {
                                    saved_suffix = out[a_start..].to_string();
                                    out.truncate(a_start);
                                }
                            }
                        }
                        if let Some((space, id)) = trailing_block_id(out.as_str()) {
                            let id = id.to_string();
                            let trailing_ws = out[space..].len() - out[space..].trim_end().len();
                            let saved_ws = if trailing_ws > 0 {
                                out[out.len() - trailing_ws..].to_string()
                            } else {
                                String::new()
                            };
                            out.truncate(space);
                            let insert_at = open_pos + 1 + block.len();
                            attr_insertions.push((insert_at, format!(" data-block-id=\"{id}\"")));
                            out.push_str(" <span class=\"reed-block-id\" aria-hidden=\"true\">^");
                            out.push_str(&id);
                            out.push_str("</span>");
                            out.push_str(&saved_ws);
                        }
                        if !saved_suffix.is_empty() {
                            out.push_str(&saved_suffix);
                        }
                    }
                }
            }
            out.push_str(tag);
            i = tag_end;
            continue;
        }

        if lower.starts_with("<!--") || lower.starts_with("<!") || lower.starts_with("<?") {
            out.push_str(tag);
            i = tag_end;
            continue;
        }

        let name_end = lower[1..]
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .map(|p| p + 1)
            .unwrap_or(lower.len());
        let name = lower[1..name_end].trim();
        if name == "pre" || name == "code" {
            if !lower.ends_with("/>") {
                skip_depth += 1;
            }
        } else if let Some(block) = block_tag_name(name) {
            if !lower.ends_with("/>") {
                stack.push((block, out.len()));
            }
        }
        out.push_str(tag);
        i = tag_end;
    }

    if attr_insertions.is_empty() {
        return out;
    }
    // Single O(n) pass to inject recorded `data-block-id` attributes without shifting buffer tail.
    attr_insertions.sort_by_key(|(pos, _)| *pos);
    let extra_len: usize = attr_insertions.iter().map(|(_, s)| s.len()).sum();
    let mut final_out = String::with_capacity(out.len() + extra_len);
    let mut cursor = 0usize;
    for (pos, attr) in attr_insertions {
        let clamped = pos.min(out.len());
        if clamped < cursor {
            continue;
        }
        final_out.push_str(&out[cursor..clamped]);
        final_out.push_str(&attr);
        cursor = clamped;
    }
    final_out.push_str(&out[cursor..]);
    final_out
}

fn extract_toc<'a>(root: &'a AstNode<'a>, header_id_prefix: &str) -> Vec<TocItem> {
    let mut toc = Vec::new();
    let mut anchorizer = Anchorizer::new();

    for node in root.descendants() {
        let data = node.data.borrow();
        if let NodeValue::Heading(heading) = &data.value {
            let text_content = node.collect_text();
            let title = text_content.trim().to_string();
            let slug = anchorizer.anchorize(&text_content);
            let id = format!("{header_id_prefix}{slug}");
            let line = data.sourcepos.start.line;

            toc.push(TocItem {
                id,
                level: heading.level,
                title,
                line,
                section_index: None,
            });
        }
    }

    toc
}

pub(crate) fn compute_reading_minutes(cjk_chars: usize, latin_words: usize) -> usize {
    if cjk_chars == 0 && latin_words == 0 {
        return 0;
    }
    let minutes = (cjk_chars as f64 / 400.0) + (latin_words as f64 / 220.0);
    minutes.ceil().max(1.0) as usize
}

fn truncate_utf8_at_boundary(raw: &str, max_bytes: usize) -> &str {
    if raw.len() <= max_bytes {
        return raw;
    }
    let mut end = max_bytes;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    &raw[..end]
}

fn strip_front_matter_delimiters(raw: &str) -> &str {
    let trimmed = raw.trim_start_matches('\u{feff}');
    let without_open = if let Some(rest) = trimmed.strip_prefix("---") {
        rest.strip_prefix("\r\n")
            .or_else(|| rest.strip_prefix('\n'))
            .unwrap_or(rest)
    } else {
        trimmed
    };
    let mut end = without_open.len();
    let trimmed_end = without_open.trim_end_matches([' ', '\t', '\r', '\n']);
    if let Some(last_nl) = trimmed_end.rfind('\n') {
        if trimmed_end[last_nl + 1..].trim() == "---" {
            end = last_nl;
        }
    } else if trimmed_end.trim() == "---" {
        end = 0;
    }
    without_open[..end].trim_matches(['\r', '\n'])
}

fn unquote_yaml_scalar(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.len() >= 2 {
        let bytes = trimmed.as_bytes();
        if (bytes[0] == b'"' && bytes[trimmed.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[trimmed.len() - 1] == b'\'')
        {
            let inner = &trimmed[1..trimmed.len() - 1];
            if bytes[0] == b'"' {
                return inner
                    .replace(r#"\""#, r#"""#)
                    .replace(r"\\", r"\")
                    .trim()
                    .to_string();
            }
            return inner.replace("''", "'").trim().to_string();
        }
    }
    trimmed.to_string()
}

fn parse_inline_yaml_list(value: &str) -> Option<Vec<String>> {
    let trimmed = value.trim();
    if !(trimmed.starts_with('[') && trimmed.ends_with(']')) {
        return None;
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let mut items = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in inner.chars() {
        if let Some(q) = quote {
            if q == '"' && !escaped && ch == '\\' {
                escaped = true;
                current.push(ch);
                continue;
            }
            if !escaped && ch == q {
                quote = None;
            }
            escaped = false;
            current.push(ch);
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
            current.push(ch);
        } else if ch == ',' {
            let item = unquote_yaml_scalar(&current);
            if !item.is_empty() {
                items.push(item);
            }
            current.clear();
        } else {
            current.push(ch);
        }
    }
    let last = unquote_yaml_scalar(&current);
    if !last.is_empty() {
        items.push(last);
    }
    Some(items)
}

fn push_unique_tag(tags: &mut Vec<String>, raw_tag: &str) {
    if tags.len() >= MAX_FRONT_MATTER_TAGS {
        return;
    }
    let cleaned = raw_tag.trim().trim_start_matches('#').trim();
    if cleaned.is_empty() {
        return;
    }
    if !tags
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(cleaned))
    {
        tags.push(cleaned.to_string());
    }
}

fn push_unique_alias(aliases: &mut Vec<String>, raw_alias: &str) {
    if aliases.len() >= MAX_FRONT_MATTER_ALIASES {
        return;
    }
    let cleaned = raw_alias.trim();
    if cleaned.is_empty() {
        return;
    }
    if !aliases.iter().any(|existing| existing == cleaned) {
        aliases.push(cleaned.to_string());
    }
}

fn apply_front_matter_entry(
    fm: &mut DocumentFrontMatter,
    key: &str,
    scalar: Option<String>,
    list: Vec<String>,
    has_explicit_date: &mut bool,
) {
    let key_trimmed = key.trim();
    if key_trimmed.is_empty() {
        return;
    }
    let lower = key_trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "title" => {
            if let Some(v) = scalar.filter(|s| !s.is_empty()) {
                fm.title = Some(v);
            }
        }
        "author" | "authors" => {
            if !list.is_empty() {
                let joined = list.join(", ");
                if !joined.is_empty() {
                    fm.author = Some(joined);
                }
            } else if let Some(v) = scalar.filter(|s| !s.is_empty()) {
                fm.author = Some(v);
            }
        }
        "date" => {
            if let Some(v) = scalar.filter(|s| !s.is_empty()) {
                fm.date = Some(v);
                *has_explicit_date = true;
            }
        }
        "created" | "updated" => {
            if !*has_explicit_date {
                if let Some(v) = scalar.filter(|s| !s.is_empty()) {
                    fm.date = Some(v);
                }
            }
        }
        "description" | "summary" | "subtitle" => {
            if fm.description.is_none() {
                if let Some(v) = scalar.filter(|s| !s.is_empty()) {
                    fm.description = Some(v);
                }
            }
        }
        "tags" | "tag" | "keywords" | "categories" => {
            if !list.is_empty() {
                for item in list {
                    push_unique_tag(&mut fm.tags, &item);
                }
            } else if let Some(v) = scalar.filter(|s| !s.is_empty()) {
                for part in v.split(',') {
                    push_unique_tag(&mut fm.tags, part);
                }
            }
        }
        "aliases" | "alias" => {
            if !list.is_empty() {
                for item in list {
                    push_unique_alias(&mut fm.aliases, &item);
                }
            } else if let Some(v) = scalar.filter(|s| !s.is_empty()) {
                for part in v.split(',') {
                    push_unique_alias(&mut fm.aliases, part);
                }
            }
        }
        _ => {
            if fm.extra.len() >= MAX_FRONT_MATTER_EXTRA_FIELDS {
                return;
            }
            let combined = if !list.is_empty() {
                list.join(", ")
            } else {
                scalar.unwrap_or_default()
            };
            let val = combined.trim();
            if !val.is_empty() {
                fm.extra.push(FrontMatterField {
                    key: key_trimmed.to_string(),
                    value: val.to_string(),
                });
            }
        }
    }
}

fn strip_yaml_inline_comment(value: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut prev_ws = false;
    for (idx, ch) in value.char_indices() {
        if let Some(q) = quote {
            if q == '"' && !escaped && ch == '\\' {
                escaped = true;
                continue;
            }
            if !escaped && ch == q {
                quote = None;
            }
            escaped = false;
            prev_ws = false;
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
            prev_ws = false;
        } else if ch == '#' && prev_ws {
            return value[..idx].trim_end();
        } else {
            prev_ws = ch.is_whitespace();
        }
    }
    value.trim_end()
}

fn is_yaml_block_scalar_indicator(val: &str) -> Option<bool> {
    match val {
        "|" | "|-" | "|+" => Some(true),  // literal: preserve newlines
        ">" | ">-" | ">+" => Some(false), // folded: join lines with space
        _ => None,
    }
}

fn parse_front_matter_yaml(raw_fm: &str) -> Option<DocumentFrontMatter> {
    let inner = strip_front_matter_delimiters(raw_fm);
    if inner.trim().is_empty() {
        return None;
    }

    const MAX_BLOCK_SCALAR_CHARS: usize = 1024;
    let capped_raw = truncate_utf8_at_boundary(inner, MAX_FRONT_MATTER_RAW_BYTES).to_string();
    let mut fm = DocumentFrontMatter {
        raw: capped_raw.clone(),
        ..DocumentFrontMatter::default()
    };

    let mut pending_key: Option<String> = None;
    let mut pending_list: Vec<String> = Vec::new();
    let mut pending_list_indent: Option<usize> = None;
    let mut pending_is_nested_mapping = false;
    let mut block_key: Option<(String, bool)> = None;
    let mut block_lines: Vec<String> = Vec::new();
    let mut has_explicit_date = false;

    let flush_block = |fm: &mut DocumentFrontMatter,
                       block_key: &mut Option<(String, bool)>,
                       block_lines: &mut Vec<String>,
                       has_explicit_date: &mut bool| {
        if let Some((prev_key, literal)) = block_key.take() {
            let joined = if literal {
                block_lines.join("\n")
            } else {
                block_lines
                    .iter()
                    .map(|l| l.trim())
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            block_lines.clear();
            let capped: String = joined.trim().chars().take(MAX_BLOCK_SCALAR_CHARS).collect();
            if !capped.is_empty() {
                apply_front_matter_entry(
                    fm,
                    &prev_key,
                    Some(capped),
                    Vec::new(),
                    has_explicit_date,
                );
            }
        }
    };

    for raw_line in capped_raw.lines() {
        let indent = raw_line
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        let trimmed_start = &raw_line[indent..];
        let is_indented = indent > 0;

        if block_key.is_some() {
            if is_indented {
                if block_lines.iter().map(|s| s.len() + 1).sum::<usize>()
                    < MAX_BLOCK_SCALAR_CHARS * 4
                {
                    block_lines.push(trimmed_start.trim_end().to_string());
                }
                continue;
            } else if trimmed_start.is_empty() {
                block_lines.push(String::new());
                continue;
            } else {
                flush_block(
                    &mut fm,
                    &mut block_key,
                    &mut block_lines,
                    &mut has_explicit_date,
                );
            }
        }

        if trimmed_start.is_empty() || trimmed_start.starts_with('#') {
            continue;
        }

        if let Some(item_rest) = trimmed_start.strip_prefix("- ") {
            if pending_key.is_some() && !pending_is_nested_mapping {
                let allowed = match pending_list_indent {
                    None => {
                        pending_list_indent = Some(indent);
                        true
                    }
                    Some(expected) => indent == expected,
                };
                if allowed {
                    let cleaned = strip_yaml_inline_comment(item_rest);
                    let item = unquote_yaml_scalar(cleaned);
                    if !item.is_empty() {
                        pending_list.push(item);
                    }
                }
                continue;
            }
        } else if trimmed_start == "-" && pending_key.is_some() && !pending_is_nested_mapping {
            continue;
        }

        if is_indented {
            if pending_key.is_some() && !pending_is_nested_mapping && pending_list_indent.is_none()
            {
                // Nested mapping under `pending_key` (e.g. `author:\n  name: Alice\n  links:\n    - url`).
                pending_is_nested_mapping = true;
            }
            continue;
        }

        if let Some(prev_key) = pending_key.take() {
            let list = std::mem::take(&mut pending_list);
            pending_list_indent = None;
            let was_nested = pending_is_nested_mapping;
            pending_is_nested_mapping = false;
            if !was_nested {
                apply_front_matter_entry(&mut fm, &prev_key, None, list, &mut has_explicit_date);
            }
        }

        let Some((key_raw, val_raw)) = raw_line.split_once(':') else {
            continue;
        };
        let key = key_raw.trim();
        if key.is_empty() || key.contains(' ') {
            continue;
        }
        let val_no_comment = strip_yaml_inline_comment(val_raw.trim());
        let val_trimmed = val_no_comment.trim();
        if val_trimmed.is_empty() {
            pending_key = Some(key.to_string());
            pending_list_indent = None;
            pending_is_nested_mapping = false;
            continue;
        }
        if let Some(literal) = is_yaml_block_scalar_indicator(val_trimmed) {
            block_key = Some((key.to_string(), literal));
            block_lines.clear();
            continue;
        }
        if let Some(inline_items) = parse_inline_yaml_list(val_trimmed) {
            apply_front_matter_entry(&mut fm, key, None, inline_items, &mut has_explicit_date);
        } else {
            let scalar = unquote_yaml_scalar(val_trimmed);
            apply_front_matter_entry(
                &mut fm,
                key,
                Some(scalar),
                Vec::new(),
                &mut has_explicit_date,
            );
        }
    }

    flush_block(
        &mut fm,
        &mut block_key,
        &mut block_lines,
        &mut has_explicit_date,
    );
    if let Some(prev_key) = pending_key.take() {
        if !pending_is_nested_mapping {
            apply_front_matter_entry(
                &mut fm,
                &prev_key,
                None,
                pending_list,
                &mut has_explicit_date,
            );
        }
    }

    Some(fm)
}

fn slice_after_line(source: &str, end_line_1based: usize) -> &str {
    if end_line_1based == 0 {
        return source;
    }
    let mut line_no = 1usize;
    let bytes = source.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            if line_no == end_line_1based {
                return &source[i + 1..];
            }
            line_no += 1;
        }
        i += 1;
    }
    ""
}

fn extract_front_matter<'a>(
    root: &'a AstNode<'a>,
    clean_source: &'a str,
) -> (Option<DocumentFrontMatter>, &'a str) {
    let Some(first) = root.first_child() else {
        return (None, clean_source);
    };
    let data = first.data.borrow();
    if let NodeValue::FrontMatter(ref raw_fm) = data.value {
        let end_line = data.sourcepos.end.line;
        let body = if end_line > 0 {
            slice_after_line(clean_source, end_line)
        } else {
            clean_source
                .strip_prefix(raw_fm.as_str())
                .unwrap_or(clean_source)
        };
        let fm = parse_front_matter_yaml(raw_fm);
        (fm, body)
    } else {
        (None, clean_source)
    }
}

/// Lightweight extraction of YAML frontmatter `aliases`/`alias` values without full Markdown parsing.
pub fn extract_frontmatter_aliases(source: &str) -> Vec<String> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut lines = source.lines();
    let Some(first) = lines.next() else {
        return Vec::new();
    };
    if first.trim() != "---" {
        return Vec::new();
    }

    let mut raw_fm = String::new();
    let mut closed = false;
    for line in lines {
        if matches!(line.trim(), "---" | "...") {
            closed = true;
            break;
        }
        raw_fm.push_str(line);
        raw_fm.push('\n');
        if raw_fm.len() > MAX_FRONT_MATTER_RAW_BYTES * 2 {
            break;
        }
    }
    if !closed {
        return Vec::new();
    }

    parse_front_matter_yaml(&raw_fm)
        .map(|fm| fm.aliases)
        .unwrap_or_default()
}

pub(crate) fn compute_stats(source: &str) -> DocumentStats {
    let lines = if source.is_empty() {
        0
    } else {
        source.lines().count()
    };

    let mut cjk_chars = 0usize;
    let mut latin_words = 0usize;
    let mut in_latin_word = false;
    let mut chars = 0usize;

    for ch in source.chars() {
        if !ch.is_whitespace() {
            chars += 1;
        }

        if is_cjk(ch) {
            if in_latin_word {
                latin_words += 1;
                in_latin_word = false;
            }
            cjk_chars += 1;
        } else if ch.is_alphanumeric() || ch == '_' {
            in_latin_word = true;
        } else if in_latin_word {
            latin_words += 1;
            in_latin_word = false;
        }
    }

    if in_latin_word {
        latin_words += 1;
    }

    let words = cjk_chars + latin_words;
    let reading_minutes = compute_reading_minutes(cjk_chars, latin_words);

    DocumentStats {
        lines,
        words,
        chars,
        cjk_chars,
        latin_words,
        reading_minutes,
    }
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0x3040..=0x30FF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialect::RawHtmlPolicy;

    #[test]
    fn renders_gfm_features_and_omits_raw_html_by_default() {
        let md = "\u{feff}# Title\n\n\
                  ~~old~~ https://example.com\n\n\
                  - [x] Done\n- [ ] Todo\n\n\
                  | A | B |\n| --- | --- |\n| 1 | 2 |\n\n\
                  Note[^1].\n\n\
                  <script>alert('xss')</script>\n\n\
                  [^1]: Footnote body.\n";

        let doc = parse_markdown(md, None, &MarkdownDialect::default()).expect("parse succeeds");

        assert_eq!(doc.title, "Title");
        assert_eq!(doc.dialect.id, "gfm-commonmark");
        assert_eq!(doc.dialect.raw_html_policy, RawHtmlPolicy::Omit);
        assert!(doc.html.contains("<del") && doc.html.contains(">old</del>"));
        assert!(doc.html.contains("<table"));
        assert!(doc.html.contains("type=\"checkbox\""));
        assert!(doc.html.contains("href=\"https://example.com\""));
        assert!(doc.html.contains("data-sourcepos=\""));
        assert!(doc.html.contains("Footnote body."));
        assert!(!doc.html.contains("<script>"));
    }

    #[test]
    fn toc_ids_match_rendered_html_ids_including_cjk_and_duplicates() {
        let md = "# 项目概览\n\n\
                  ## 快速开始\n\n\
                  ## 快速开始\n\n\
                  ### `parse_markdown` & *Details*\n\n\
                  ## English Heading!\n";

        let doc = parse_markdown(md, None, &MarkdownDialect::default()).expect("parse succeeds");

        assert_eq!(doc.toc.len(), 5);
        assert_eq!(doc.toc[0].title, "项目概览");
        assert_eq!(doc.toc[1].title, "快速开始");
        assert_eq!(doc.toc[2].title, "快速开始");
        assert_ne!(doc.toc[1].id, doc.toc[2].id);
        assert_eq!(doc.toc[3].title, "parse_markdown & Details");

        for item in &doc.toc {
            let expected_attr = format!("id=\"{}\"", item.id);
            assert!(
                doc.html.contains(&expected_attr),
                "Expected HTML to contain `{expected_attr}` for TOC item `{}`.\nHTML:\n{}",
                item.title,
                doc.html
            );
        }
    }

    #[test]
    fn renders_math_inline_display_and_code_blocks() {
        let md = "Inline $a+b$ and inline code $`x^2`$ math.\n\n\
                  $$\n\\int_0^1 x\\,dx = \\frac{1}{2}\n$$\n\n\
                  ```math\nE = mc^2\n```\n";

        let doc = parse_markdown(md, None, &MarkdownDialect::default()).expect("parse math");
        assert!(doc.dialect.extensions.contains(&"math".to_string()));
        assert!(doc.html.contains("data-math-style=\"inline\""));
        assert!(doc.html.contains("data-math-style=\"display\""));
        assert!(doc.html.contains("language-math"));
        assert!(doc.html.contains("data-sourcepos=\""));
        assert!(doc.html.contains("a+b"));
        assert!(doc.html.contains("x^2"));
        assert!(doc.html.contains("E = mc^2"));
    }

    #[test]
    fn sanitized_raw_html_allows_safe_tags_rewrites_images_and_strips_xss() {
        use std::fs;
        use tempfile::TempDir;

        let temp = TempDir::new().unwrap();
        let workspace = temp.path().join("docs");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let doc_path = workspace.join("note.md");
        fs::write(workspace.join("pic.png"), b"\x89PNG").unwrap();
        fs::write(outside.join("secret.png"), b"\x89PNG").unwrap();

        let md = "# Safe HTML\n\n\
                  - [x] Task done\n\n\
                  Note[^1].\n\n\
                  ```rust\nfn main() {}\n```\n\n\
                  <details open><summary>More</summary><p><kbd>Ctrl</kbd><sub>2</sub><mark>hi</mark></p></details>\n\n\
                  <img src=\"./pic.png\" width=\"200\" onerror=\"alert(1)\" />\n\
                  <img src=\"../outside/secret.png\" />\n\
                  <script>alert('xss')</script>\n\
                  <iframe src=\"https://evil.example\"></iframe>\n\
                  <a href=\"javascript:alert(1)\">bad</a>\n\
                  <input type=\"password\" value=\"secret\" />\n\n\
                  [^1]: Footnote text.\n";

        let dialect = MarkdownDialect {
            raw_html: RawHtmlPolicy::Sanitized,
            ..MarkdownDialect::default()
        };
        let doc = parse_markdown_with_scope(md, Some(&doc_path), Some(&workspace), &dialect)
            .expect("parse sanitized html");

        assert_eq!(doc.dialect.raw_html_policy, RawHtmlPolicy::Sanitized);
        assert!(
            doc.html
                .contains("<details open=\"\"><summary>More</summary>")
                || doc.html.contains("<details open><summary>More</summary>")
        );
        assert!(doc
            .html
            .contains("<kbd>Ctrl</kbd><sub>2</sub><mark>hi</mark>"));
        assert!(
            doc.html.contains("mdasset.localhost/pic.png")
                || doc.html.contains("mdasset://localhost/pic.png")
        );
        assert!(doc.html.contains("width=\"200\""));
        assert!(doc.html.contains("type=\"checkbox\""));
        assert!(doc.html.contains("language-rust"));
        assert!(doc.html.contains("footnote-ref"));

        assert!(!doc.html.contains("secret.png"));
        assert!(!doc.html.contains("<script"));
        assert!(!doc.html.contains("<iframe"));
        assert!(!doc.html.contains("onerror"));
        assert!(!doc.html.contains("javascript:"));
        assert!(!doc.html.contains("type=\"password\""));
        assert!(doc.html.contains("disabled=\"\""));
    }

    #[test]
    fn sanitized_raw_html_blocks_disallowed_schemes_drive_paths_and_reserved_ids() {
        use std::fs;
        use tempfile::TempDir;

        let temp = TempDir::new().unwrap();
        let workspace = temp.path().join("docs");
        fs::create_dir_all(&workspace).unwrap();
        let doc_path = workspace.join("note.md");

        let md = "<div id=\"app\">x</div>\n\
                  <span id=\"reed-mmd-1\">y</span>\n\
                  <a href=\"ftp://files.example/a\">ftp</a>\n\
                  <a href=\"ssh://host\">ssh</a>\n\
                  <a href=\"tel:+123456\">tel</a>\n\
                  <a href=\"magnet:?xt=urn:btih:123\">magnet</a>\n\
                  <a href=\"http://mdasset.localhost/pic.png\">internal</a>\n\
                  <img src=\"//evil.example/pixel.png\" />\n\
                  <img src=\"C:\\secret\\pic.png\" />\n\
                  <a href=\"https://example.com\">safe</a>\n";

        let dialect = MarkdownDialect {
            raw_html: RawHtmlPolicy::Sanitized,
            ..MarkdownDialect::default()
        };
        let doc = parse_markdown_with_scope(md, Some(&doc_path), Some(&workspace), &dialect)
            .expect("parse sanitized html");

        assert!(!doc.html.contains("id=\"app\""));
        assert!(!doc.html.contains("id=\"reed-mmd-1\""));
        assert!(!doc.html.contains("ftp://"));
        assert!(!doc.html.contains("ssh://"));
        assert!(!doc.html.contains("tel:"));
        assert!(!doc.html.contains("magnet:"));
        assert!(!doc.html.contains("mdasset.localhost"));
        assert!(!doc.html.contains("evil.example"));
        assert!(!doc.html.contains("secret"));
        assert!(doc.html.contains("href=\"https://example.com\""));
    }

    #[test]
    fn blocks_whatwg_url_differential_bypasses_in_links_and_images() {
        use std::fs;
        use tempfile::TempDir;

        let temp = TempDir::new().unwrap();
        let workspace = temp.path().join("docs");
        fs::create_dir_all(&workspace).unwrap();
        let doc_path = workspace.join("note.md");

        let md = "![](http://x@bookasset.localhost/abc/cover.png)\n\
                  ![](http:///pdfdoc.localhost/abc)\n\
                  ![](http://bookasset.localhost\\abc/cover.png)\n\
                  <img src=\"http://book&#9;asset.localhost/abc/cover.png\" />\n\
                  <a href=\"&#1;mdasset://localhost/pic.png\">ctrl</a>\n\
                  <a href=\"md&#9;asset://localhost/pic.png\">tab</a>\n\
                  <a href=\"http://x@mdasset.localhost/pic.png\">userinfo</a>\n\
                  <a href=\"http:///pdfdoc.localhost/a\">slash</a>\n\
                  <a href=\"/\\evil.example\">backslash1</a>\n\
                  <a href=\"\\\\evil.example\">backslash2</a>\n\
                  <a href=\"&#1;//evil.example\">ctrl-rel</a>\n";

        let dialect = MarkdownDialect {
            raw_html: RawHtmlPolicy::Sanitized,
            ..MarkdownDialect::default()
        };
        let doc = parse_markdown_with_scope(md, Some(&doc_path), Some(&workspace), &dialect)
            .expect("parse bypass payloads");

        assert!(!doc.html.contains("bookasset"));
        assert!(!doc.html.contains("pdfdoc"));
        assert!(!doc.html.contains("mdasset"));
        assert!(!doc.html.contains("evil.example"));
    }

    #[test]
    fn omit_policy_still_sanitizes_markdown_links_images_and_reserved_ids() {
        let md = "# app\n\n\
                  ## reed-mmd-1\n\n\
                  [internal](http://mdasset.localhost/pic.png)\n\
                  [dot](http://mdasset.localhost./pic.png)\n\
                  [ftp](ftp://files.example/a)\n\
                  [proto-rel](//evil.example/a)\n\
                  [safe](https://example.com/ok)\n\n\
                  ![](http://mdasset.localhost/secret.png)\n";

        let doc = parse_markdown(md, None, &MarkdownDialect::default()).expect("parse omit policy");
        assert_eq!(doc.dialect.raw_html_policy, RawHtmlPolicy::Omit);
        assert!(!doc.html.contains("id=\"app\""));
        assert!(!doc.html.contains("id=\"reed-mmd-1\""));
        assert!(!doc.html.contains("mdasset.localhost"));
        assert!(!doc.html.contains("ftp://"));
        assert!(!doc.html.contains("evil.example"));
        assert!(doc.html.contains("href=\"https://example.com/ok\""));
    }

    #[test]
    fn parses_front_matter_alerts_and_reading_time_excluding_yaml_words() {
        let md = "---\n\
title: \"Frontmatter Title\"\n\
author: 留白\n\
date: 2026-12-21\n\
description: 示例摘要\n\
tags:\n\
  - \"#Rust\"\n\
  - markdown\n\
  - rust\n\
custom_key: hello world\n\
---\n\n\
> [!NOTE]\n\
> 这是一条提示。\n\n\
> [!WARNING]\n\
> 小心操作。\n\n\
正文内容包含 English words。\n";

        let doc = parse_markdown(md, None, &MarkdownDialect::default()).expect("parse succeeds");
        assert_eq!(doc.title, "Frontmatter Title");
        assert!(doc.dialect.extensions.iter().any(|e| e == "front-matter"));
        assert!(doc.dialect.extensions.iter().any(|e| e == "alerts"));

        let fm = doc.front_matter.expect("front matter extracted");
        assert_eq!(fm.title.as_deref(), Some("Frontmatter Title"));
        assert_eq!(fm.author.as_deref(), Some("留白"));
        assert_eq!(fm.date.as_deref(), Some("2026-12-21"));
        assert_eq!(fm.description.as_deref(), Some("示例摘要"));
        assert_eq!(fm.tags, vec!["Rust", "markdown"]);
        assert_eq!(fm.extra.len(), 1);
        assert_eq!(fm.extra[0].key, "custom_key");
        assert_eq!(fm.extra[0].value, "hello world");

        assert!(doc.html.contains("markdown-alert-note"));
        assert!(doc.html.contains("markdown-alert-warning"));
        assert!(doc.html.contains("markdown-alert-title"));
        assert!(!doc.html.contains("custom_key"));

        assert!(doc.stats.cjk_chars > 0);
        assert!(doc.stats.latin_words >= 2);
        assert_eq!(doc.stats.words, doc.stats.cjk_chars + doc.stats.latin_words);
        assert!(doc.stats.reading_minutes >= 1);
        assert!(!doc.html.contains("Frontmatter Title"));
    }

    #[test]
    fn h1_heading_takes_precedence_over_front_matter_title() {
        let md = "---\ntitle: FM Title\n---\n\n# Real Heading\n\nBody.\n";
        let doc = parse_markdown(md, None, &MarkdownDialect::default()).expect("parse");
        assert_eq!(doc.title, "Real Heading");
        assert_eq!(
            doc.front_matter.and_then(|fm| fm.title),
            Some("FM Title".to_string())
        );
    }

    #[test]
    fn blocks_user_authored_mdasset_urls_even_with_scope_and_sanitized_html() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let doc_path = temp.path().join("note.md");
        let img_path = temp.path().join("real.png");
        std::fs::write(&img_path, b"\x89PNG").unwrap();
        let md = "![](http://mdasset.localhost/secret.png?pane=secondary)\n\n\
                  <img src=\"http://mdasset.localhost/secret.png?pane=secondary\" alt=\"x\">\n\n\
                  ![ok](./real.png)\n";
        let dialect = MarkdownDialect {
            raw_html: RawHtmlPolicy::Sanitized,
            ..MarkdownDialect::default()
        };
        let doc = parse_markdown_with_scope(md, Some(&doc_path), Some(temp.path()), &dialect)
            .expect("parse scoped");
        assert!(!doc.html.contains("pane=secondary"));
        assert!(!doc.html.contains("secret.png"));
        assert!(doc.html.contains("real.png"));
    }

    #[test]
    fn front_matter_handles_block_scalars_inline_comments_and_nested_mappings() {
        let md = concat!(
            "---\n",
            "title: \"Quoted Title\" # trailing comment\n",
            "description: >\n",
            "  First line\n",
            "  second line\n",
            "tags: [rust, markdown] # inline comment\n",
            "author:\n",
            "  name: Alice\n",
            "  links:\n",
            "    - https://example.com\n",
            "---\n\nBody text.\n",
        );
        let doc = parse_markdown(md, None, &MarkdownDialect::default()).expect("parse");
        let fm = doc.front_matter.expect("fm");
        assert_eq!(fm.title.as_deref(), Some("Quoted Title"));
        assert_eq!(fm.description.as_deref(), Some("First line second line"));
        assert_eq!(fm.tags, vec!["rust", "markdown"]);
        assert_eq!(fm.author, None);
    }

    #[test]
    fn mdx_strips_top_level_esm_imports_without_altering_code_fences_or_lines() {
        let mdx = concat!(
            "---\n",
            "title: MDX Demo\n",
            "---\n",
            "import Chart from './Chart.jsx'\n",
            "export const meta = { version: 1 }\n",
            "\n",
            "# Heading\n",
            "\n",
            "```js\n",
            "import fs from 'node:fs'\n",
            "```\n",
        );
        let doc = parse_markdown(
            mdx,
            Some(Path::new("C:/docs/demo.mdx")),
            &MarkdownDialect::default(),
        )
        .expect("parse mdx");
        assert_eq!(doc.format, DocumentFormat::Markdown);
        assert!(doc.dialect.name.contains("MDX"));
        assert!(!doc.html.contains("Chart.jsx"));
        assert!(!doc.html.contains("export const meta"));
        assert!(doc.html.contains("import fs from"));
        assert_eq!(doc.toc[0].title, "Heading");
        assert_eq!(doc.toc[0].line, 7);

        let multiline = concat!(
            "import {\n",
            "  Card,\n",
            "  Badge,\n",
            "} from './ui'\n",
            "export { Card, Badge }\n",
            "\n",
            "# Multi Heading\n",
        );
        let doc2 = parse_markdown(
            multiline,
            Some(Path::new("C:/docs/multi.mdx")),
            &MarkdownDialect::default(),
        )
        .expect("parse multiline mdx");
        assert!(!doc2.html.contains("Card"));
        assert!(!doc2.html.contains("Badge"));
        assert_eq!(doc2.toc[0].title, "Multi Heading");
        assert_eq!(doc2.toc[0].line, 7);
    }

    #[test]
    fn parses_and_sanitizes_wikilinks_safely() {
        let md = concat!(
            "See [[02-architecture]] and [[02-architecture#核心架构|架构说明]] and [[#本地标题]].\n\n",
            "Inline `[[not-a-link]]` stays literal.\n\n",
            "```\n[[fenced-not-a-link]]\n```\n\n",
            "Bad: [[javascript:alert(1)]] and [[//evil.com/x]].\n",
        );
        let doc = parse_markdown(md, None, &MarkdownDialect::default()).expect("parse wikilinks");
        assert!(doc.dialect.extensions.contains(&"wikilinks".to_string()));
        assert!(doc.html.contains("href=\"02-architecture\""));
        assert!(doc.html.contains("data-wikilink=\"true\""));
        assert!(doc.html.contains(">架构说明</a>"));
        // comrak percent-encodes non-ASCII characters inside href via escape_href()
        assert!(
            doc.html.contains("href=\"#本地标题\"")
                || doc
                    .html
                    .contains("href=\"#%E6%9C%AC%E5%9C%B0%E6%A0%87%E9%A2%98\"")
        );
        assert!(doc.html.contains("[[not-a-link]]</code>"));
        assert!(doc.html.contains("[[fenced-not-a-link]]"));
        assert!(!doc.html.contains("href=\"javascript:"));
        assert!(!doc.html.contains("href=\"//evil.com"));
    }

    #[test]
    fn sanitized_raw_html_keeps_form_content_while_stripping_form_and_buttons() {
        let md = "<form><p>Kept</p><button>Drop</button></form>\n";
        let dialect = MarkdownDialect {
            raw_html: RawHtmlPolicy::Sanitized,
            ..MarkdownDialect::default()
        };
        let doc =
            parse_markdown_with_scope(md, None, None, &dialect).expect("parse sanitized form html");

        assert!(doc.html.contains("Kept"));
        assert!(!doc.html.contains("<form"));
        assert!(!doc.html.contains("<button"));
        assert!(!doc.html.contains("Drop"));
    }

    #[test]
    fn sanitized_raw_html_allows_safe_raster_data_images_only() {
        let md = "<img src=\"data:image/png;base64,iVBORw0KGgo=\" alt=\"ok\" />\n\
                  <img src=\"data:image/svg+xml;base64,PHN2Zy8+\" alt=\"bad\" />\n\
                  <a href=\"data:text/html,<script>alert(1)</script>\">click</a>\n";
        let dialect = MarkdownDialect {
            raw_html: RawHtmlPolicy::Sanitized,
            ..MarkdownDialect::default()
        };
        let doc =
            parse_markdown_with_scope(md, None, None, &dialect).expect("parse sanitized data urls");

        assert!(doc.html.contains("data:image/png;base64,iVBORw0KGgo="));
        assert!(!doc.html.contains("image/svg+xml"));
        assert!(!doc.html.contains("data:text/html"));
        assert!(!doc.html.contains("alert(1)"));
    }

    #[test]
    fn front_matter_parses_aliases_list_inline_and_singular() {
        let md = concat!(
            "---\n",
            "aliases:\n",
            "  - First Alias\n",
            "  - Second\n",
            "  - First Alias\n",
            "  - \"\"\n",
            "---\n\nBody.\n",
        );
        let doc = parse_markdown(md, None, &MarkdownDialect::default()).expect("parse");
        let fm = doc.front_matter.expect("fm");
        assert_eq!(fm.aliases, vec!["First Alias", "Second"]);

        let inline = concat!("---\n", "aliases: [Alpha, Beta, Alpha]\n", "---\n\nBody.\n",);
        let doc = parse_markdown(inline, None, &MarkdownDialect::default()).expect("parse");
        let fm = doc.front_matter.expect("fm");
        assert_eq!(fm.aliases, vec!["Alpha", "Beta"]);

        let singular = concat!("---\n", "alias: Solo\n", "---\n\nBody.\n");
        let doc = parse_markdown(singular, None, &MarkdownDialect::default()).expect("parse");
        let fm = doc.front_matter.expect("fm");
        assert_eq!(fm.aliases, vec!["Solo"]);

        let csv = concat!("---\n", "aliases: one, two, one\n", "---\n\nBody.\n");
        let doc = parse_markdown(csv, None, &MarkdownDialect::default()).expect("parse");
        let fm = doc.front_matter.expect("fm");
        assert_eq!(fm.aliases, vec!["one", "two"]);
    }

    #[test]
    fn extract_frontmatter_aliases_reads_head_without_body() {
        let md = concat!(
            "---\n",
            "title: Demo\n",
            "aliases:\n",
            "  - Demo One\n",
            "  - Demo Two\n",
            "---\n\n",
            "# Heading\n\n",
            "aliases: not-frontmatter\n",
        );
        assert_eq!(
            extract_frontmatter_aliases(md),
            vec!["Demo One", "Demo Two"]
        );
        assert!(extract_frontmatter_aliases("# No frontmatter\n").is_empty());
    }

    #[test]
    fn block_ids_inject_data_attribute_and_wrap_span() {
        let md = concat!(
            "Paragraph text ^para-1\n\n",
            "- list item ^item_1\n\n",
            "> quote ^quote-1\n\n",
            "## Heading ^head-1\n",
        );
        let doc = parse_markdown(md, None, &MarkdownDialect::default()).expect("parse block ids");
        assert!(doc.html.contains("data-block-id=\"para-1\""));
        assert!(doc.html.contains(
            "Paragraph text <span class=\"reed-block-id\" aria-hidden=\"true\">^para-1</span></p>"
        ));
        assert!(doc.html.contains("data-block-id=\"item_1\""));
        assert!(doc.html.contains("data-block-id=\"quote-1\""));
        assert!(
            doc.html.contains("data-block-id=\"head-1\""),
            "actual html: {}",
            doc.html
        );
        assert_eq!(
            doc.html
                .matches("<span class=\"reed-block-id\" aria-hidden=\"true\">")
                .count(),
            4
        );
    }

    #[test]
    fn block_ids_inside_code_are_not_rewritten() {
        let md = concat!(
            "```\n",
            "code line ^not-a-block\n",
            "```\n\n",
            "Inline `code ^inline` stays.\n",
        );
        let doc = parse_markdown(md, None, &MarkdownDialect::default()).expect("parse code");
        assert!(!doc.html.contains("data-block-id"));
        assert!(!doc.html.contains("reed-block-id"));
        assert!(doc.html.contains("^not-a-block"));
        assert!(doc.html.contains("^inline"));
    }

    #[test]
    fn ammonia_sanitizer_keeps_block_id_attributes_and_span_class() {
        let html = sanitize_markdown_html(
            "<p data-block-id=\"ok-id\">Text <span class=\"reed-block-id\" aria-hidden=\"true\">^ok-id</span></p>\
             <p data-block-id=\"bad id\">Bad</p>",
            None,
            None,
            HashSet::new(),
        );
        assert!(html.contains("data-block-id=\"ok-id\""));
        assert!(html.contains("class=\"reed-block-id\""));
        assert!(html.contains("aria-hidden=\"true\""));
        assert!(!html.contains("bad id"));
    }

    #[test]
    fn apply_block_ids_handles_many_blocks_linearly_and_preserves_nesting() {
        let mut raw = String::new();
        for i in 0..2_000 {
            raw.push_str(&format!("<p>Paragraph {i} ^p-{i}</p>\n"));
        }
        let started = std::time::Instant::now();
        let out = apply_block_ids(&raw);
        assert!(out.contains("<p data-block-id=\"p-0\">Paragraph 0 <span class=\"reed-block-id\" aria-hidden=\"true\">^p-0</span></p>"));
        assert!(out.contains("<p data-block-id=\"p-1999\">Paragraph 1999 <span class=\"reed-block-id\" aria-hidden=\"true\">^p-1999</span></p>"));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));

        let nested = "<blockquote><p>Inner ^in-1</p></blockquote>";
        let nested_out = apply_block_ids(nested);
        assert!(nested_out.contains("<p data-block-id=\"in-1\">Inner"));
    }
}
