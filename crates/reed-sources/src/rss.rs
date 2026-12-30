//! Feed text is only exposed via the sanitized offline EPUB builder.
use crate::{
    opds::{label, next_link, xml_base, Acquisition, Format},
    *,
};
use sha2::{Digest, Sha256};
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(&mut out, "{b:02x}").unwrap();
    }
    out
}
pub struct Rss;
impl SourceProvider for Rss {
    fn kind(&self) -> SourceKind {
        SourceKind::Rss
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
        let (url, data) = session.page(page.unwrap_or(""), cancel).await?;
        parse::bounded(cancel, move |cancel| {
            parse_feed(&url, &data.text()?, cancel)
        })
        .await
    }
}

fn parse_feed(url: &url::Url, data: &str, cancel: &CancellationToken) -> Result<SourcePage> {
    let doc = parse::xml(data.trim_start(), cancel)?;
    let root = doc.root_element();
    let channel = if root.has_tag_name("feed") {
        root
    } else if root.has_tag_name("rss") {
        root.children()
            .find(|n| n.has_tag_name("channel"))
            .ok_or(SourceError::InvalidCatalog)?
    } else {
        return Err(SourceError::InvalidCatalog);
    };
    let base = xml_base(url, root)?;
    let base = if channel == root {
        base
    } else {
        xml_base(&base, channel)?
    };
    let mut page = SourcePage::default();
    for e in channel.children().filter(|n| n.is_element()) {
        parse::check(cancel)?;
        if e.has_tag_name("title") {
            page.title = label(e.text().unwrap_or(""))
        }
        if e.has_tag_name("link") && e.attribute("rel") == Some("next") {
            let base = xml_base(&base, e)?;
            if let Some(link) = e.attribute("href").and_then(|s| next_link(&base, s)) {
                page.next = Some(link);
            }
        }
        if !e.has_tag_name("entry") && !e.has_tag_name("item") {
            continue;
        }
        let value = |key: &str| {
            e.children().find(|n| n.has_tag_name(key)).map(|n| {
                n.descendants()
                    .filter(|c| c.is_text())
                    .filter_map(|c| c.text())
                    .collect::<String>()
            })
        };
        let mut item = SourceItem {
            title: label(&value("title").unwrap_or_default()),
            author: label(
                &value("author")
                    .or_else(|| value("creator"))
                    .unwrap_or_default(),
            ),
            ..Default::default()
        };
        if item.title.is_empty() {
            item.title = format!("文章 {}", page.items.len() + 1)
        }
        if let Some(article) = ["encoded", "content", "description", "summary"]
            .into_iter()
            .filter_map(value)
            .find(|s| !s.trim().is_empty())
        {
            // Keep a private, non-dereferenceable key for stable EPUB paths.
            // Neither the article nor a possibly private GUID goes over IPC.
            let guid = ["id", "guid", "link"]
                .into_iter()
                .filter_map(value)
                .find(|s| !s.trim().is_empty())
                .or_else(|| {
                    e.children()
                        .find(|n| {
                            n.has_tag_name("link")
                                && matches!(n.attribute("rel"), None | Some("alternate"))
                        })
                        .and_then(|n| n.attribute("href"))
                        .map(str::to_owned)
                });
            let key = guid
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| format!("urn:reed:article:{}", hex(&Sha256::digest(s))))
                .unwrap_or_default();
            item.downloads.push(Acquisition {
                href: key,
                format: Format::Epub,
                ticket: String::new(),
                article: Some(article),
            });
        }
        page.add(item)?;
    }
    Ok(page)
}

pub fn bundle(
    title: &str,
    entries: &[(String, String)],
    cancel: &CancellationToken,
) -> Result<Vec<u8>> {
    bundle_by_key(
        title,
        entries
            .iter()
            .map(|(name, body)| (name.as_str(), body.as_str(), "")),
        cancel,
    )
}

pub fn bundle_by_key<'a>(
    title: &str,
    entries: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
    cancel: &CancellationToken,
) -> Result<Vec<u8>> {
    let mut builder = epub_builder::EpubBuilder::new(
        &format!(
            "urn:reed:feed:{}",
            time::OffsetDateTime::now_utc().unix_timestamp_nanos()
        ),
        title,
        None,
    )?;
    let mut seen = std::collections::HashMap::new();
    for (name, body, key) in entries {
        parse::check(cancel)?;
        let mut hash = Sha256::new();
        if key.is_empty() {
            hash.update(name);
            hash.update([0]);
            hash.update(body);
        } else {
            hash.update(key);
        }
        let index = seen.entry(hash.clone().finalize()).or_insert(0u32);
        hash.update(index.to_le_bytes());
        *index += 1;
        builder.add_stable_chapter(&hex(&hash.finalize()), name, body, cancel)?;
    }
    builder.finish(None, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_survive_reordering_and_content_updates_with_a_guid() {
        let token = CancellationToken::new();
        let paths = |items: Vec<(&str, &str, &str)>| {
            let data = bundle_by_key("test", items, &token).unwrap();
            zip::ZipArchive::new(std::io::Cursor::new(data))
                .unwrap()
                .file_names()
                .filter(|name| name.starts_with("EPUB/ch"))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let a = paths(vec![("a", "one", "id"), ("b", "two", ""), ("b", "two", "")]);
        let b = paths(vec![
            ("b", "two", ""),
            ("c", "three", ""),
            ("a", "updated", "id"),
        ]);
        assert_eq!(a[0], b[2]);
        assert_eq!(a[1], b[0]);
        assert_ne!(a[1], a[2]);
    }
}
