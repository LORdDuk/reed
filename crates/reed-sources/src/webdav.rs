//! Read-only WebDAV. Apply the root boundary to both PROPFIND and GET, including redirects.
use crate::{
    opds::{label, Acquisition, Format},
    *,
};
use url::Url;

fn decode(s: &str) -> Option<String> {
    let decoded = percent_encoding::percent_decode_str(s).decode_utf8().ok()?;
    (!decoded.contains(['\\', '/', '\0', '%']) && !matches!(&*decoded, "." | ".."))
        .then(|| decoded.into_owned())
}
// Compare decoded segments, not byte spellings of percent escapes. Never
// unescape a slash, a second encoding layer or a traversal into a path.
fn relative<'a>(root: &Url, url: &'a Url) -> Option<&'a str> {
    if root.origin() != url.origin()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let mut child = url.path().trim_end_matches('/');
    for component in root.path().trim_end_matches('/').split('/') {
        let (segment, rest) = child.split_once('/').unwrap_or((child, ""));
        if decode(component)? != decode(segment)? {
            return None;
        }
        child = rest;
    }
    child
        .split('/')
        .all(|s| decode(s).is_some())
        .then_some(child)
}

pub(crate) fn within(root: &Url, url: &Url) -> bool {
    relative(root, url).is_some()
}
pub struct WebDav;
impl SourceProvider for WebDav {
    fn kind(&self) -> SourceKind {
        SourceKind::WebDav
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
        let mut data = Vec::new();
        let (mut base, charset) = session
            .transfer(
                page.unwrap_or(""),
                MAX_PAGE_BYTES,
                cancel,
                &mut data,
                |_, _| {},
                crate::http::Transfer::Dav,
            )
            .await?;
        if !base.path().ends_with('/') {
            base.path_segments_mut()
                .map_err(|_| SourceError::Blocked)?
                .push("");
        }
        parse::bounded(cancel, move |cancel| {
            let text = parse::PageBody {
                bytes: data,
                charset,
            };
            parse_listing(&base, &text.text()?, cancel)
        })
        .await
    }
}
fn parse_listing(base: &Url, data: &str, cancel: &CancellationToken) -> Result<SourcePage> {
    let doc = parse::xml(data.trim_start(), cancel)?;
    let root = doc.root_element();
    if !root.has_tag_name("multistatus") {
        return Err(SourceError::InvalidCatalog);
    }
    let mut out = SourcePage {
        title: base
            .path()
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .and_then(decode)
            .unwrap_or_default(),
        ..Default::default()
    };
    for node in root.children().filter(|n| n.has_tag_name("response")) {
        parse::check(cancel)?;
        let Some(href) = node
            .children()
            .find(|n| n.has_tag_name("href"))
            .and_then(|n| n.text())
        else {
            continue;
        };
        if href.len() > 4096
            || href
                .split('/')
                .any(|s| !s.is_empty() && decode(s).is_none())
        {
            continue;
        }
        let Ok(mut url) = base.join(href) else {
            continue;
        };
        let Some(segment) = relative(base, &url) else {
            continue;
        };
        let Some(name) = decode(segment).filter(|s| !s.is_empty() && !s.starts_with('.')) else {
            continue;
        };
        let Some(prop) = node
            .children()
            .filter(|n| n.has_tag_name("propstat"))
            .find(|n| {
                n.children().any(|c| {
                    c.has_tag_name("status")
                        && c.text().unwrap_or("").split_whitespace().nth(1) == Some("200")
                })
            })
        else {
            continue;
        };
        let mut item = SourceItem {
            title: label(&name),
            ..Default::default()
        };
        if prop.descendants().any(|n| n.has_tag_name("collection")) {
            if !url.path().ends_with('/') {
                url.path_segments_mut()
                    .map_err(|_| SourceError::Blocked)?
                    .push("");
            }
            item.href = Some(url.into());
        } else if let Some(format) = Format::identify("", &url) {
            if let Some((title, _)) = name.rsplit_once('.') {
                item.title = label(title)
            }
            item.downloads.push(Acquisition {
                href: url.into(),
                format,
                ticket: String::new(),
                article: None,
            });
        } else {
            continue;
        }
        out.add(item)?;
    }
    out.items.sort_by_key(|i| i.href.is_none());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_root_and_encoded_segments_do_not_confuse_the_boundary() {
        let root = Url::parse("https://books.test/书库/").unwrap();
        for path in ["/%e4%b9%a6%e5%ba%93/分类/书.epub", "/书库/文档.pdf"] {
            assert!(within(&root, &root.join(path).unwrap()));
        }
        for path in [
            "/书库二/书.epub",
            "/书库/a%2Fb",
            "/书库/%252e%252e/file",
            "/书库/../private",
            "//other.test/书库/",
        ] {
            assert!(!within(&root, &root.join(path).unwrap()));
        }
    }
}
