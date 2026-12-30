//! EPUB 3 writer for already acquired chapters. No network, external resources or caller-supplied ZIP paths.
use crate::{CancellationToken, Cover, Result, SourceError, MAX_PAGE_BYTES};
use std::{
    fmt::Write as _,
    io::{Cursor, Write},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

pub const MAX_CHAPTERS: usize = 3000;
pub const MAX_BOOK_BYTES: usize = 64 * 1024 * 1024;
const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
<rootfiles><rootfile full-path="EPUB/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;

fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && c != '\u{fffe}' && c != '\u{ffff}')
}

fn escape(text: &str) -> Result<String> {
    if text.trim().is_empty() || text.len() > 1024 || !text.chars().all(xml_char) {
        return Err(SourceError::InvalidBook);
    }
    Ok(text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;"))
}

fn sanitize(html: &str, cancel: &CancellationToken) -> Result<String> {
    crate::parse::markup_budget(html, cancel)?;
    if html.trim().is_empty() {
        return Err(SourceError::InvalidBook);
    }
    let mut cleaner = ammonia::Builder::default();
    cleaner
        .tags(
            [
                "p",
                "br",
                "hr",
                "strong",
                "em",
                "b",
                "i",
                "u",
                "s",
                "code",
                "pre",
                "blockquote",
                "ol",
                "ul",
                "li",
                "h1",
                "h2",
                "h3",
                "h4",
                "h5",
                "h6",
                "div",
                "span",
                "ruby",
                "rt",
                "rp",
                "sup",
                "sub",
            ]
            .into_iter()
            .collect(),
        )
        .clean_content_tags(
            [
                "script", "style", "iframe", "object", "embed", "svg", "math", "template",
                "noscript",
            ]
            .into_iter()
            .collect(),
        )
        .tag_attributes(Default::default())
        .generic_attributes(Default::default())
        .link_rel(None)
        .strip_comments(true);
    // With no allowed attributes, these are the only HTML void elements/entities left.
    let mut body = cleaner
        .clean(html)
        .to_string()
        .replace("<br>", "<br/>")
        .replace("<hr>", "<hr/>")
        .replace("&nbsp;", "&#160;");
    // HTML numeric references can introduce XML-forbidden controls even
    // when no literal control was present in the original chapter.
    body.retain(xml_char);
    if body.trim().is_empty() {
        return Err(SourceError::InvalidBook);
    }
    Ok(body)
}

fn xhtml(title: &str, body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="zh">
<head><title>{title}</title></head><body>{body}</body></html>"#
    )
}

pub struct EpubBuilder {
    archive: ZipWriter<Cursor<Vec<u8>>>,
    metadata: String,
    titles: Vec<String>,
    paths: Vec<String>,
    used: std::collections::HashSet<String>,
    raw_size: usize,
    expanded_size: usize,
}

impl EpubBuilder {
    pub fn new(identifier: &str, title: &str, author: Option<&str>) -> Result<Self> {
        let id = escape(identifier)?;
        let title = escape(title)?;
        let mut metadata = format!(
            r#"<dc:identifier id="book-id">{id}</dc:identifier><dc:title>{title}</dc:title><dc:language>zh</dc:language>"#
        );
        if let Some(author) = author {
            write!(metadata, "<dc:creator>{}</dc:creator>", escape(author)?).unwrap();
        }
        let mut book = Self {
            archive: ZipWriter::new(Cursor::new(Vec::new())),
            metadata,
            titles: Vec::new(),
            paths: Vec::new(),
            used: Default::default(),
            raw_size: 0,
            expanded_size: 0,
        };
        book.entry(
            "mimetype",
            b"application/epub+zip",
            CompressionMethod::Stored,
        )?;
        book.entry(
            "META-INF/container.xml",
            CONTAINER.as_bytes(),
            CompressionMethod::Deflated,
        )?;
        Ok(book)
    }

    fn entry(&mut self, path: &str, bytes: &[u8], method: CompressionMethod) -> Result<()> {
        if bytes.len() > MAX_BOOK_BYTES - self.expanded_size {
            return Err(SourceError::InvalidBook);
        }
        self.archive
            .start_file(
                path,
                SimpleFileOptions::default().compression_method(method),
            )
            .map_err(|_| SourceError::InvalidBook)?;
        self.archive
            .write_all(bytes)
            .map_err(|_| SourceError::InvalidBook)?;
        self.expanded_size += bytes.len();
        Ok(())
    }

    pub fn add_chapter(
        &mut self,
        title: &str,
        html: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        self.add_stable_chapter(&format!("{}", self.titles.len() + 1), title, html, cancel)
    }
    pub fn add_stable_chapter(
        &mut self,
        id: &str,
        title: &str,
        html: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        if id.is_empty()
            || id.len() > 64
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || self.used.contains(&id.to_ascii_lowercase())
        {
            return Err(SourceError::InvalidBook);
        }
        if cancel.is_cancelled() {
            return Err(SourceError::Cancelled);
        }
        if self.titles.len() >= MAX_CHAPTERS || html.len() > MAX_BOOK_BYTES - self.raw_size {
            return Err(SourceError::InvalidBook);
        }
        let title = escape(title)?;
        let body = sanitize(html, cancel)?;
        let page = xhtml(&title, &format!("<h1>{title}</h1>{body}"));
        if page.len() > 8 * 1024 * 1024 {
            return Err(SourceError::InvalidBook);
        }
        if cancel.is_cancelled() {
            return Err(SourceError::Cancelled);
        }
        let path = format!("EPUB/ch{id}.xhtml");
        self.entry(&path, page.as_bytes(), CompressionMethod::Deflated)?;
        self.raw_size += html.len();
        self.titles.push(title);
        self.used.insert(id.to_ascii_lowercase());
        self.paths.push(id.to_owned());
        Ok(())
    }

    pub fn finish(mut self, cover: Option<&Cover>, cancel: &CancellationToken) -> Result<Vec<u8>> {
        if cancel.is_cancelled() {
            return Err(SourceError::Cancelled);
        }
        if self.titles.is_empty() {
            return Err(SourceError::InvalidBook);
        }
        let mut manifest = String::from(
            r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#,
        );
        let mut spine = String::new();
        let mut nav = String::from(r#"<nav epub:type="toc"><h1>目录</h1><ol>"#);
        for (i, title) in self.titles.iter().enumerate() {
            crate::parse::check(cancel)?;
            let n = &self.paths[i];
            write!(
                manifest,
                r#"<item id="c{n}" href="ch{n}.xhtml" media-type="application/xhtml+xml"/>"#
            )
            .unwrap();
            write!(spine, r#"<itemref idref="c{n}"/>"#).unwrap();
            write!(nav, r#"<li><a href="ch{n}.xhtml">{title}</a></li>"#).unwrap();
            if nav.len() > MAX_PAGE_BYTES {
                return Err(SourceError::InvalidBook);
            }
        }
        nav.push_str("</ol></nav>");
        let nav = xhtml("目录", &nav);
        if nav.len() > MAX_PAGE_BYTES {
            return Err(SourceError::InvalidBook);
        }
        self.entry(
            "EPUB/nav.xhtml",
            nav.as_bytes(),
            CompressionMethod::Deflated,
        )?;
        if let Some(cover) = cover {
            let name = format!("cover.{}", cover.extension());
            write!(
                manifest,
                r#"<item id="cover" href="{name}" media-type="{}" properties="cover-image"/>"#,
                cover.mime_type()
            )
            .unwrap();
            self.entry(
                &format!("EPUB/{name}"),
                cover.bytes(),
                CompressionMethod::Stored,
            )?;
        }
        let now = time::OffsetDateTime::now_utc();
        let modified = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            now.year(),
            now.month() as u8,
            now.day(),
            now.hour(),
            now.minute(),
            now.second()
        );
        let package = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">{}
<meta property="dcterms:modified">{modified}</meta></metadata>
<manifest>{manifest}</manifest><spine>{spine}</spine></package>"#,
            self.metadata
        );
        self.entry(
            "EPUB/book.opf",
            package.as_bytes(),
            CompressionMethod::Deflated,
        )?;
        let output = self
            .archive
            .finish()
            .map_err(|_| SourceError::InvalidBook)?
            .into_inner();
        if cancel.is_cancelled() {
            return Err(SourceError::Cancelled);
        }
        if output.len() > MAX_BOOK_BYTES {
            return Err(SourceError::InvalidBook);
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_body_controls_and_disallows_duplicate_paths_on_windows() {
        let cancel = CancellationToken::new();
        let text = sanitize("<p>a\u{1f}b&#3;中\u{ffff}文</p>", &cancel).unwrap();
        assert!(text.chars().all(xml_char));
        assert!(text.contains("中文"));
        roxmltree::Document::parse(&xhtml("书", &text)).unwrap();
        let mut book = EpubBuilder::new("id", "title", None).unwrap();
        book.add_stable_chapter("Ab1", "title", "body", &cancel)
            .unwrap();
        for id in ["ab1", "Ab1", "../1", ""] {
            assert_eq!(
                book.add_stable_chapter(id, "title", "body", &cancel),
                Err(SourceError::InvalidBook)
            );
        }
    }

    #[test]
    fn quota_rejection_precedes_compression_and_checks_both_size_counters() {
        let token = CancellationToken::new();
        let mut book = EpubBuilder::new("id", "书", None).unwrap();
        book.raw_size = MAX_BOOK_BYTES - 1;
        assert_eq!(
            book.add_chapter("末章", "hi", &token),
            Err(SourceError::InvalidBook)
        );
        book.raw_size = 0;
        book.expanded_size = MAX_BOOK_BYTES - 2;
        assert_eq!(
            book.add_chapter("末章", "hi", &token),
            Err(SourceError::InvalidBook)
        );
        book.expanded_size = 0;
        book.titles.resize(MAX_CHAPTERS, String::new());
        assert_eq!(
            book.add_chapter("末章", "hi", &token),
            Err(SourceError::InvalidBook)
        );
    }
}
