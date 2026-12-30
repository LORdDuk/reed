//! OPDS 1.2 / 2.0 share one navigation model. No HTML or authenticated headers reach the UI.
use crate::parse::{self as parsing, check, xml};
use crate::{CancellationToken, Result, SourceError, SourceKind, SourceProvider, SourceSession};
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

const INVALID: SourceError = SourceError::InvalidCatalog;
const MAX_ITEMS: usize = 500;
const ATOM: &str = "http://www.w3.org/2005/Atom";
const ACQUIRE: &str = "http://opds-spec.org/acquisition";

#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Epub,
    Pdf,
    Cbz,
    Mobi,
    Azw3,
    Txt,
    Md,
    Html,
    Csv,
    Tsv,
    Docx,
    Xlsx,
    Pptx,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Epub => "epub",
            Self::Pdf => "pdf",
            Self::Cbz => "cbz",
            Self::Mobi => "mobi",
            Self::Azw3 => "azw3",
            Self::Txt => "txt",
            Self::Md => "md",
            Self::Html => "html",
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Pptx => "pptx",
        }
    }
    pub(crate) fn identify(mime: &str, url: &Url) -> Option<Self> {
        let ext = url.path().rsplit('.').next()?.to_ascii_lowercase();
        Some(match mime {
            "application/epub+zip" => Self::Epub,
            "application/pdf" => Self::Pdf,
            "application/vnd.comicbook+zip" | "application/x-cbz" | "application/cbz" => Self::Cbz,
            "application/x-mobipocket-ebook" if ext != "azw3" => Self::Mobi,
            "application/vnd.amazon.mobi8-ebook" | "application/x-mobipocket-ebook" => Self::Azw3,
            "text/markdown" | "text/x-markdown" => Self::Md,
            "text/plain" if matches!(ext.as_str(), "md" | "markdown" | "mdown" | "mkd" | "mdx") => {
                Self::Md
            }
            "text/plain" => Self::Txt,
            "" | "application/octet-stream" | "application/zip" => match ext.as_str() {
                "epub" => Self::Epub,
                "pdf" => Self::Pdf,
                "cbz" => Self::Cbz,
                "azw3" => Self::Azw3,
                "mobi" => Self::Mobi,
                "txt" | "log" => Self::Txt,
                "md" | "markdown" | "mdown" | "mkd" | "mdx" => Self::Md,
                "htm" | "html" => Self::Html,
                "csv" => Self::Csv,
                "tsv" => Self::Tsv,
                "docx" => Self::Docx,
                "xlsx" => Self::Xlsx,
                "pptx" => Self::Pptx,
                _ => return None,
            },
            _ => return None,
        })
    }
}

#[derive(Clone, Serialize)]
pub struct Acquisition {
    #[serde(skip)]
    pub(crate) href: String,
    #[serde(skip)]
    pub article: Option<String>,
    pub format: Format,
    // Filled by the host when authorizing a link from an actual catalog response.
    pub ticket: String,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SourceItem {
    pub title: String,
    pub author: String,
    pub href: Option<String>,
    pub cover_href: Option<String>,
    pub downloads: Vec<Acquisition>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct SearchEndpoint {
    base: String,
    template: String,
    description: bool,
}

#[derive(Serialize, Default)]
pub struct SourcePage {
    pub title: String,
    pub items: Vec<SourceItem>,
    pub next: Option<String>,
    pub search: Option<SearchEndpoint>,
    pub serial: Option<crate::crawler::Book>,
    #[serde(skip)]
    pub(crate) item_bytes: usize,
}

pub struct Opds;
impl SourceProvider for Opds {
    fn kind(&self) -> SourceKind {
        SourceKind::Opds
    }
    async fn browse(
        &self,
        session: &SourceSession,
        page: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<SourcePage> {
        if session.source().kind != self.kind() {
            return Err(SourceError::InvalidConfig);
        }
        let (base, bytes) = session.page(page.unwrap_or(""), cancel).await?;
        parsing::bounded(cancel, move |cancel| {
            parse_feed(&base, &bytes.text()?, cancel)
        })
        .await
    }
}

impl Opds {
    pub async fn search(
        session: &SourceSession,
        endpoint: &SearchEndpoint,
        query: &str,
        cancel: &CancellationToken,
    ) -> Result<SourcePage> {
        if session.source().kind != SourceKind::Opds {
            return Err(SourceError::InvalidConfig);
        }
        let query = query.trim();
        if query.is_empty()
            || query.len() > 512
            || endpoint.template.len() > 4096
            || endpoint.base.len() > 8192
        {
            return Err(SourceError::Search);
        }
        let base = Url::parse(&endpoint.base).map_err(|_| SourceError::Search)?;
        let url = if endpoint.description {
            let desc = resolve(&base, &endpoint.template).ok_or(SourceError::Search)?;
            let (url, data) = session.page(desc.as_str(), cancel).await?;
            let query = query.to_owned();
            parsing::bounded(cancel, move |cancel| {
                let text = data.text()?;
                let doc = xml(text.trim_start(), cancel)?;
                let root = doc.root_element();
                if !root.has_tag_name("OpenSearchDescription") {
                    return Err(SourceError::Search);
                }
                let url = xml_base(&url, root)?;
                root.children()
                    .filter(|n| {
                        n.has_tag_name("Url")
                            && is_catalog(&mime(n.attribute("type").unwrap_or("")))
                            && n.attribute("method")
                                .unwrap_or("GET")
                                .eq_ignore_ascii_case("get")
                    })
                    .find_map(|node| {
                        expand(
                            &xml_base(&url, node).ok()?,
                            node.attribute("template")?,
                            &query,
                        )
                    })
                    .ok_or(SourceError::Search)
            })
            .await?
        } else {
            expand(&base, &endpoint.template, query).ok_or(SourceError::Search)?
        };
        Self.browse(session, Some(url.as_str()), cancel).await
    }

    pub async fn download(
        session: &SourceSession,
        link: &Acquisition,
        file: std::fs::File,
        limit: usize,
        cancel: &CancellationToken,
        progress: impl FnMut(usize, Option<u64>),
    ) -> Result<()> {
        if !matches!(session.source().kind, SourceKind::Opds | SourceKind::WebDav)
            || link.article.is_some()
        {
            return Err(SourceError::InvalidConfig);
        }
        let mut sink = tokio::io::BufWriter::new(tokio::fs::File::from_std(file));
        session
            .transfer(
                &link.href,
                limit,
                cancel,
                &mut sink,
                progress,
                crate::http::Transfer::Book,
            )
            .await?;
        sink.into_inner()
            .sync_all()
            .await
            .map_err(|_| SourceError::Download)
    }
}

// Only keyword GET templates. Unsupported required parameters make the template unusable.
fn expand(base: &Url, template: &str, query: &str) -> Option<Url> {
    if template.len() > 4096 {
        return None;
    }
    let encoded = percent_encoding::utf8_percent_encode(query, percent_encoding::NON_ALPHANUMERIC)
        .to_string();
    let mut rest = template;
    let mut out = String::new();
    let mut used = false;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let (expr, tail) = after.split_once('}')?;
        rest = tail;
        match expr {
            "searchTerms" | "searchTerms?" | "query" => {
                out.push_str(&encoded);
                used = true
            }
            "startIndex" | "startPage" => out.push('1'),
            "count" => out.push_str("50"),
            "inputEncoding" | "outputEncoding" => out.push_str("UTF-8"),
            s if s.starts_with(['?', '&']) => {
                if let Some(key) = s[1..]
                    .split(',')
                    .find(|v| matches!(*v, "query" | "searchTerms"))
                {
                    out.push(if out.contains('?') { '&' } else { '?' });
                    out.push_str(key);
                    out.push('=');
                    out.push_str(&encoded);
                    used = true;
                }
            }
            s if s.ends_with('?') => {}
            _ => return None,
        }
        if out.len() > 8192 {
            return None;
        }
    }
    out.push_str(rest);
    if !used || out.contains('}') {
        return None;
    }
    resolve(base, &out)
}

pub(crate) fn resolve(base: &Url, href: &str) -> Option<Url> {
    if href.trim().is_empty() || href.len() > 8192 || href.chars().any(char::is_control) {
        return None;
    }
    let mut url = base.join(href.trim()).ok()?;
    url.set_fragment(None);
    (url.as_str().len() <= 8192
        && matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}
fn mime(value: &str) -> String {
    value
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}
fn is_catalog(m: &str) -> bool {
    matches!(
        m,
        "application/atom+xml"
            | "application/opds+json"
            | "application/opds-publication+json"
            | "application/json"
    )
}
pub(crate) fn label(s: &str) -> String {
    s.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(240)
        .collect()
}

impl SourcePage {
    pub fn with_title(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Default::default()
        }
    }

    fn link(&mut self, base: &Url, rel: &str, kind: &str, href: &str) {
        match rel {
            "next" => {
                if let Some(next) = next_link(base, href) {
                    self.next = Some(next);
                }
            }
            "search"
                if href.len() <= 4096
                    && (kind == "application/opensearchdescription+xml" || href.contains('{')) =>
            {
                self.search = Some(SearchEndpoint {
                    base: base.to_string(),
                    template: href.into(),
                    description: kind == "application/opensearchdescription+xml",
                });
            }
            _ => {}
        }
    }
    pub(crate) fn add(&mut self, item: SourceItem) -> Result<()> {
        if self.items.len() >= MAX_ITEMS {
            return Err(INVALID);
        }
        // Repeated relative links can expand a long base many times.
        let expanded = item
            .downloads
            .iter()
            .map(|link| link.href.len())
            .sum::<usize>();
        let retained = expanded
            + item
                .downloads
                .iter()
                .filter_map(|link| link.article.as_ref())
                .map(String::len)
                .sum::<usize>()
            + item.title.len()
            + item.author.len()
            + item.href.as_ref().map_or(0, String::len)
            + item.cover_href.as_ref().map_or(0, String::len);
        if expanded > 32 * 1024 || self.item_bytes + retained > 2 * crate::MAX_PAGE_BYTES {
            return Err(SourceError::TooLarge);
        }
        self.item_bytes += retained;
        self.items.push(item);
        Ok(())
    }
}
impl SourceItem {
    fn link(&mut self, base: &Url, rel: &str, kind: &str, href: &str) {
        let Some(url) = resolve(base, href) else {
            return;
        };
        match rel {
            ACQUIRE | "http://opds-spec.org/acquisition/open-access" => {
                if let Some(format) = Format::identify(kind, &url) {
                    if !self.downloads.iter().any(|d| d.format == format) {
                        self.downloads.push(Acquisition {
                            href: url.into(),
                            article: None,
                            format,
                            ticket: String::new(),
                        });
                    }
                }
            }
            "http://opds-spec.org/image/thumbnail" | "http://opds-spec.org/thumbnail" => {
                self.cover_href = Some(url.into())
            }
            "http://opds-spec.org/image" | "http://opds-spec.org/cover"
                if self.cover_href.is_none() =>
            {
                self.cover_href = Some(url.into())
            }
            "subsection" | "collection" | "alternate" | "related" | ""
                if (is_catalog(kind) || (rel == "subsection" && kind.is_empty()))
                    && (self.href.is_none() || rel == "subsection") =>
            {
                self.href = Some(url.into());
            }
            _ => {}
        }
    }
}
pub(crate) fn next_link(base: &Url, href: &str) -> Option<String> {
    let next = resolve(base, href)?;
    (next != *base && !href.trim().starts_with('#')).then(|| next.into())
}

#[cfg(test)]
fn parse(base: &Url, data: &[u8]) -> Result<SourcePage> {
    parse_feed(
        base,
        std::str::from_utf8(data).map_err(|_| INVALID)?,
        &CancellationToken::new(),
    )
}

fn parse_feed(base: &Url, input: &str, cancel: &CancellationToken) -> Result<SourcePage> {
    let input = input.trim_start_matches('\u{feff}').trim_start();
    if input.starts_with('<') {
        atom(base, &xml(input, cancel)?, cancel)
    } else {
        json(base, &parsing::json(input, cancel)?, cancel)
    }
}

pub(crate) fn xml_base(url: &Url, node: Node<'_, '_>) -> Result<Url> {
    match node.attribute(("http://www.w3.org/XML/1998/namespace", "base")) {
        Some(base) => resolve(url, base).ok_or(INVALID),
        None => Ok(url.clone()),
    }
}
fn field(node: Node<'_, '_>, name: &str) -> String {
    node.children()
        .find(|n| n.has_tag_name(name))
        .map(|child| {
            label(
                &child
                    .descendants()
                    .filter(|n| n.is_text())
                    .filter_map(|n| n.text())
                    .collect::<String>(),
            )
        })
        .unwrap_or_default()
}
fn atom(url: &Url, doc: &Document<'_>, cancel: &CancellationToken) -> Result<SourcePage> {
    let root = doc.root_element();
    if !matches!(root.tag_name().name(), "feed" | "entry")
        || !matches!(root.tag_name().namespace(), None | Some(ATOM))
    {
        return Err(INVALID);
    }
    let base = xml_base(url, root)?;
    let mut page = SourcePage {
        title: field(root, "title"),
        ..Default::default()
    };
    for link in root.children().filter(|n| n.has_tag_name("link")) {
        check(cancel)?;
        page.link(
            &xml_base(&base, link)?,
            link.attribute("rel").unwrap_or(""),
            &mime(link.attribute("type").unwrap_or("")),
            link.attribute("href").unwrap_or(""),
        );
    }
    for entry in std::iter::once(root)
        .chain(root.children())
        .filter(|n| n.has_tag_name("entry"))
    {
        check(cancel)?;
        let entry_base = if entry == root {
            base.clone()
        } else {
            xml_base(&base, entry)?
        };
        let mut item = SourceItem {
            title: field(entry, "title"),
            author: label(
                &entry
                    .children()
                    .filter(|n| n.has_tag_name("author"))
                    .map(|n| field(n, "name"))
                    .collect::<Vec<_>>()
                    .join("、"),
            ),
            ..Default::default()
        };
        for link in entry.children().filter(|n| n.has_tag_name("link")) {
            check(cancel)?;
            item.link(
                &xml_base(&entry_base, link)?,
                link.attribute("rel").unwrap_or("alternate"),
                &mime(link.attribute("type").unwrap_or("")),
                link.attribute("href").unwrap_or(""),
            );
        }
        page.add(item)?;
    }
    Ok(page)
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn name(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return label(s);
    }
    if let Some(obj) = v.as_object() {
        return ["name", "zh", "zh-CN", "en"]
            .into_iter()
            .find_map(|k| obj.get(k))
            .or_else(|| obj.values().find(|x| x.is_string()))
            .map(name)
            .unwrap_or_default();
    }
    label(&array(v).iter().map(name).collect::<Vec<_>>().join("、"))
}
fn relations(v: &Value) -> impl Iterator<Item = &str> {
    v.as_str()
        .into_iter()
        .chain(array(v).iter().filter_map(Value::as_str))
}
fn group(
    page: &mut SourcePage,
    base: &Url,
    root: &Value,
    cancel: &CancellationToken,
) -> Result<()> {
    for nav in array(&root["navigation"]) {
        check(cancel)?;
        if let Some(url) = nav["href"].as_str().and_then(|s| resolve(base, s)) {
            page.add(SourceItem {
                title: name(&nav["title"]),
                href: Some(url.into()),
                ..Default::default()
            })?;
        }
    }
    let single = root["readingOrder"].is_array()
        || (root["publications"].is_null()
            && root["navigation"].is_null()
            && array(&root["links"])
                .iter()
                .any(|l| relations(&l["rel"]).any(|r| r.starts_with(ACQUIRE))));
    for book in array(&root["publications"])
        .iter()
        .chain(single.then_some(root))
    {
        check(cancel)?;
        let mut item = SourceItem {
            title: name(&book["metadata"]["title"]),
            author: name(&book["metadata"]["author"]),
            ..Default::default()
        };
        for link in array(&book["links"]) {
            check(cancel)?;
            if link["properties"]["indirectAcquisition"].is_array() {
                continue;
            }
            let kind = mime(link["type"].as_str().unwrap_or(""));
            for rel in relations(&link["rel"]) {
                item.link(base, rel, &kind, link["href"].as_str().unwrap_or(""));
            }
        }
        if let Some(cover) = array(&book["images"])
            .iter()
            .filter(|i| i["href"].is_string())
            .min_by_key(|i| i["width"].as_u64().unwrap_or(u64::MAX))
        {
            item.cover_href = resolve(base, cover["href"].as_str().unwrap_or("")).map(Into::into);
        }
        page.add(item)?;
    }
    Ok(())
}
fn json(base: &Url, root: &Value, cancel: &CancellationToken) -> Result<SourcePage> {
    if !root.is_object() {
        return Err(INVALID);
    }
    let mut page = SourcePage {
        title: name(&root["metadata"]["title"]),
        ..Default::default()
    };
    for link in array(&root["links"]) {
        check(cancel)?;
        let kind = mime(link["type"].as_str().unwrap_or(""));
        for rel in relations(&link["rel"]) {
            page.link(base, rel, &kind, link["href"].as_str().unwrap_or(""));
        }
    }
    group(&mut page, base, root, cancel)?;
    for g in array(&root["groups"]) {
        check(cancel)?;
        group(&mut page, base, g, cancel)?;
    }
    if page.items.is_empty()
        && !["navigation", "publications", "groups"]
            .iter()
            .any(|k| root[*k].is_array())
    {
        return Err(INVALID);
    }
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_unrelated_and_oversized_feeds_are_rejected() {
        let url = Url::parse("https://books.test/").unwrap();
        for raw in [
            "<html/>",
            "<feed>",
            "{}",
            "null",
            "<!DOCTYPE feed [<!ENTITY e 'x'>]><feed><title>&e;</title></feed>",
        ] {
            assert!(parse(&url, raw.as_bytes()).is_err());
        }
        let xml = format!("<feed>{}</feed>", "<entry/>".repeat(MAX_ITEMS + 1));
        assert!(parse(&url, xml.as_bytes()).is_err());
    }

    #[test]
    fn short_relative_links_cannot_amplify_a_long_catalog_base_without_limit() {
        let url = Url::parse(&format!("https://books.test/{}/", "z".repeat(6000))).unwrap();
        let entry = r#"<entry><link rel="subsection" href="s"/><link rel="http://opds-spec.org/image" href="a.jpg"/></entry>"#;
        let xml = format!("<feed>{}</feed>", entry.repeat(400));
        assert!(matches!(
            parse(&url, xml.as_bytes()),
            Err(SourceError::TooLarge)
        ));
        let normal = parse(&Url::parse("https://books.test/").unwrap(), xml.as_bytes()).unwrap();
        assert_eq!(normal.items.len(), 400);
    }

    #[test]
    fn unsupported_acquisitions_are_not_authorized() {
        let url = Url::parse("https://books.test/").unwrap();
        let page=parse(&url,br#"<entry><title>Test</title>
        <link rel="http://opds-spec.org/acquisition" type="application/epub+zip" href="file:///test.epub"/>
        <link rel="http://opds-spec.org/acquisition" href="https://u:p@example.test/test.epub"/>
        <link rel="http://opds-spec.org/acquisition/sample" href="sample.pdf"/>
        <link rel="http://opds-spec.org/acquisition" type="text/html" href="login.epub"/></entry>"#).unwrap();
        assert!(page.items[0].downloads.is_empty());
        assert!(expand(&url, "search?x={required}&q={searchTerms}", "word").is_none());
    }
}
