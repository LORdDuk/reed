use super::schema::Source;
use crate::{rule_engine::Rule, Result, SourceError};
fn convert(raw: &str) -> Result<String> {
    let raw = raw.trim();
    if raw.contains("&&")
        || raw.contains("||")
        || raw.contains("@get:")
        || raw.contains("@put:")
        || raw.contains("@XPath:")
    {
        return Err(SourceError::Rule);
    }
    if raw.starts_with("@json:") || raw.starts_with('$') {
        return Ok(raw.into());
    }
    let (base, re) = raw.split_once("##").unwrap_or((raw, ""));
    if raw.contains("##") && !re.contains("##") {
        return Err(SourceError::Rule);
    }
    let mut parts = base
        .trim_start_matches("@css:")
        .split('@')
        .collect::<Vec<_>>();
    let attr = if parts.last().is_some_and(|s| {
        matches!(
            *s,
            "href" | "src" | "text" | "html" | "data-src" | "content" | "title" | "value"
        )
    }) {
        parts.pop()
    } else {
        None
    };
    let mut out = Vec::new();
    for s in parts {
        if s.is_empty() && !raw.is_empty() && !raw.starts_with('@') {
            return Err(SourceError::Rule);
        }
        let mut piece = s.to_string();
        for (prefix, key) in [("class.", "."), ("id.", "#"), ("tag.", "")] {
            if let Some(t) = s.strip_prefix(prefix) {
                let mut it = t.split('.');
                let name = it.next().ok_or(SourceError::Rule)?;
                if name.is_empty() {
                    return Err(SourceError::Rule);
                }
                piece = format!("{key}{name}");
                if let Some(i) = it.next() {
                    if i != "0" || it.next().is_some() {
                        return Err(SourceError::Rule);
                    }
                }
                break;
            }
        }
        out.push(piece);
    }
    let mut result = out.join(" ");
    if let Some(a) = attr {
        result.push('@');
        result.push_str(a)
    }
    if !re.is_empty() {
        result.push_str("##");
        result.push_str(re)
    }
    Ok(result)
}
pub(super) fn convert_source(s: Source) -> Result<Rule> {
    let a = s.rule_search;
    let t = s.rule_toc;
    let c = s.rule_content;
    let (content, transform) = c.content.split_once("@js:").unwrap_or((&c.content, ""));
    let r = Rule {
        version: 1,
        search_url: s.search_url,
        books: convert(&a.book_list)?,
        title: convert(&a.name)?,
        url: convert(&a.book_url)?,
        author: convert(&a.author)?,
        cover: convert(&a.cover_url)?,
        next: convert(&a.next_search_url)?,
        toc: convert(&s.rule_book_info.toc_url)?,
        chapters: convert(&t.chapter_list)?,
        chapter_title: convert(&t.chapter_name)?,
        chapter_url: convert(&t.chapter_url)?,
        next_toc: convert(&t.next_toc_url)?,
        content: convert(content)?,
        transform: transform.into(),
        next_content: convert(&c.next_content_url)?,
    };
    Ok(r)
}
