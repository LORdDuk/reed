use std::path::Path;

use comrak::nodes::{AstNode, NodeValue};
use comrak::{format_html, parse_document, Anchorizer, Arena};
use serde::{Deserialize, Serialize};

use crate::dialect::{DialectInfo, MarkdownDialect};
use crate::error::CoreError;
use crate::format::DocumentFormat;
use crate::workspace::{normalize_display_path, rewrite_relative_image, ImageRewrite};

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
}
