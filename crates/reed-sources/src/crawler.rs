use crate::{
    opds::{Acquisition, Format},
    *,
};
use serde::Serialize;
use std::collections::HashSet;
#[derive(Clone, Serialize)]
pub struct Book {
    pub title: String,
    #[serde(skip)]
    pub url: String,
}
pub async fn catalog(
    session: &SourceSession,
    href: &str,
    title: &str,
    cancel: &CancellationToken,
) -> Result<SourcePage> {
    let rule = session.source().rule.as_deref().ok_or(SourceError::Rule)?;
    let mut next = Some(href.to_string());
    let mut pages = HashSet::new();
    let mut chapters = HashSet::new();
    let mut total = 0;
    let mut out = SourcePage {
        title: opds::label(title),
        serial: Some(Book {
            title: opds::label(title),
            url: href.to_owned(),
        }),
        ..Default::default()
    };
    while let Some(link) = next.take() {
        if pages.len() >= 100 || !pages.insert(link.clone()) {
            return Err(SourceError::Rule);
        }
        let (url, bytes) = session.page(&link, cancel).await?;
        let inspect_toc = pages.len() == 1 && !rule.toc.is_empty();
        let rule = rule.clone();
        let page = parse::bounded(cancel, move |cancel| {
            let text = bytes.text()?;
            if inspect_toc {
                let toc = rule.toc_url(&url, &text, cancel)?;
                if toc.as_deref().is_some_and(|s| s != url.as_str()) {
                    return Ok(SourcePage {
                        next: toc,
                        ..Default::default()
                    });
                }
            }
            rule.list_page(&url, &text, true, cancel)
        })
        .await?;
        next = page.next;
        for mut row in page.items {
            parse::check(cancel)?;
            let href = row.href.take().ok_or(SourceError::Rule)?;
            if !chapters.insert(href.clone()) {
                continue;
            }
            total += href.len() + row.title.len();
            if out.items.len() >= epub_builder::MAX_CHAPTERS || total > 4 * MAX_PAGE_BYTES {
                return Err(SourceError::TooLarge);
            }
            row.downloads.push(Acquisition {
                href,
                format: Format::Epub,
                ticket: String::new(),
                article: None,
            });
            out.items.push(row);
        }
    }
    if out.items.is_empty() {
        return Err(SourceError::Rule);
    }
    Ok(out)
}
pub async fn chapter(
    session: &SourceSession,
    link: &Acquisition,
    cancel: &CancellationToken,
) -> Result<String> {
    let rule = session.source().rule.as_deref().ok_or(SourceError::Rule)?;
    #[cfg(not(feature = "legado-js"))]
    if !rule.transform.is_empty() {
        return Err(SourceError::ScriptDisabled);
    }
    let mut next = Some(link.href.clone());
    let mut seen = HashSet::new();
    let mut content = String::new();
    while let Some(url) = next.take() {
        if seen.len() >= 20 || !seen.insert(url.clone()) {
            return Err(SourceError::Rule);
        }
        let mut result = session.page(&url, cancel).await;
        if matches!(
            result,
            Err(SourceError::Network | SourceError::Timeout | SourceError::Status(500..=599))
        ) {
            result = session.page(&url, cancel).await;
        }
        let (base, data) = result?;
        let parser = rule.clone();
        let (body, more) = parse::bounded(cancel, move |cancel| {
            parser.content_page(&base, &data.text()?, cancel)
        })
        .await?;
        #[cfg(feature = "legado-js")]
        let body = if rule.transform.is_empty() {
            body
        } else {
            crate::legado::sandbox::transform(session, body, &rule.transform, cancel).await?
        };
        if content.len() + body.len() > MAX_PAGE_BYTES {
            return Err(SourceError::TooLarge);
        }
        content.push_str(&body);
        next = more;
    }
    Ok(content)
}
impl Acquisition {
    pub fn chapter_key(&self) -> &str {
        &self.href
    }
}
