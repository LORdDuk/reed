use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ammonia::{Builder, UrlRelative};
use comrak::nodes::{AstNode, NodeValue};
use comrak::{format_html, parse_document, Anchorizer, Arena};
use serde::{Deserialize, Serialize};

use crate::dialect::{DialectInfo, MarkdownDialect};
use crate::error::CoreError;
use crate::format::DocumentFormat;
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
    pub index: usize,
    pub total: usize,
    pub title: String,
    pub has_prev: bool,
    pub has_next: bool,
}

/// Basic reading statistics computed alongside document parsing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentStats {
    pub lines: usize,
    pub words: usize,
    pub chars: usize,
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
}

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
    let clean_source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let options = dialect.to_comrak_options();

    let arena = Arena::new();
    let root = parse_document(&arena, clean_source, &options);

    let toc = extract_toc(root, &dialect.header_id_prefix);

    if let (Some(doc_path), Some(root_dir)) = (path, asset_root) {
        rewrite_image_nodes(root, doc_path, root_dir);
    }

    let mut html = String::with_capacity(clean_source.len().saturating_mul(2));
    format_html(root, &options, &mut html).map_err(|err| CoreError::Render(err.to_string()))?;

    html = sanitize_markdown_html(&html, path, asset_root);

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

    let stats = compute_stats(clean_source);

    Ok(RenderedDocument {
        path: normalized_path,
        file_name,
        title,
        format: DocumentFormat::Markdown,
        encoding: Some("UTF-8".to_string()),
        dialect: dialect.info(),
        html,
        toc,
        stats,
        section: None,
        resource_url: None,
        file_size_bytes: None,
    })
}

fn rewrite_image_nodes<'a>(root: &'a AstNode<'a>, doc_path: &Path, asset_root: &Path) {
    for node in root.descendants() {
        let mut data = node.data.borrow_mut();
        if let NodeValue::Image(ref mut link) = data.value {
            match rewrite_relative_image(doc_path, &link.url, asset_root) {
                ImageRewrite::Keep => {}
                ImageRewrite::Rewritten(url) => link.url = url,
                ImageRewrite::Blocked => link.url.clear(),
            }
        }
    }
}

fn sanitize_markdown_html(
    raw_html: &str,
    doc_path: Option<&Path>,
    asset_root: Option<&Path>,
) -> String {
    let doc_path_owned: Option<PathBuf> = doc_path.map(Path::to_path_buf);
    let asset_root_owned: Option<PathBuf> = asset_root.map(Path::to_path_buf);

    let mut builder = Builder::default();
    builder
        .add_clean_content_tags([
            "script",
            "style",
            "iframe",
            "object",
            "embed",
            "applet",
            "form",
            "textarea",
            "select",
            "button",
            "noscript",
            "template",
            "svg",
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
                "aria-hidden",
                "aria-describedby",
                "data-footnote-ref",
                "data-footnote-backref",
            ],
        )
        .add_allowed_classes("a", ["anchor", "footnote-backref"])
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
        .url_schemes(HashSet::from(["http", "https", "mailto", "mdasset"]))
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

    builder.clean(raw_html).to_string()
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

pub(crate) fn compute_stats(source: &str) -> DocumentStats {
    let lines = if source.is_empty() {
        0
    } else {
        source.lines().count()
    };

    let mut words = 0usize;
    let mut in_latin_word = false;
    let mut chars = 0usize;

    for ch in source.chars() {
        if !ch.is_whitespace() {
            chars += 1;
        }

        if is_cjk(ch) {
            if in_latin_word {
                words += 1;
                in_latin_word = false;
            }
            words += 1;
        } else if ch.is_alphanumeric() || ch == '_' {
            in_latin_word = true;
        } else if in_latin_word {
            words += 1;
            in_latin_word = false;
        }
    }

    if in_latin_word {
        words += 1;
    }

    DocumentStats {
        lines,
        words,
        chars,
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
        assert!(doc.html.contains("<details open=\"\"><summary>More</summary>") || doc.html.contains("<details open><summary>More</summary>"));
        assert!(doc.html.contains("<kbd>Ctrl</kbd><sub>2</sub><mark>hi</mark>"));
        assert!(doc.html.contains("mdasset.localhost/pic.png"));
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
}
