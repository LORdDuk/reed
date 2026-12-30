//! ReedRule v1. Parse into a bounded list of plain values, never into executable WebView content.
use crate::{
    opds::{label, next_link, resolve},
    *,
};
use dom_query::{Document, Matcher, Selection};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

const BAD: SourceError = SourceError::Rule;
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Default)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Rule {
    pub version: u8,
    pub search_url: String,
    pub books: String,
    pub title: String,
    pub url: String,
    pub author: String,
    pub cover: String,
    pub next: String,
    pub toc: String,
    pub chapters: String,
    pub chapter_title: String,
    pub chapter_url: String,
    pub next_toc: String,
    pub content: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transform: String,
    pub next_content: String,
}
struct Extract {
    path: String,
    matcher: Option<Matcher>,
    attr: String,
    replace: Option<(regex::Regex, String)>,
}

fn json_path(s: &str) -> Option<&str> {
    s.strip_prefix("@json:")
        .or_else(|| s.starts_with('$').then_some(s))
}
fn validate_path(raw: &str, list: bool) -> Result<()> {
    // Supported JSON paths use property names, numeric indexes and a single
    // final [*] on list expressions. Never silently turn a malformed path into $.
    let raw = if list {
        raw.strip_suffix("[*]").unwrap_or(raw)
    } else {
        raw
    };
    if raw == "$" {
        return Ok(());
    }
    let raw = raw
        .strip_prefix("$.")
        .or_else(|| raw.strip_prefix('$').filter(|s| s.starts_with('[')))
        .unwrap_or(raw);
    for (i, part) in raw.split('.').enumerate() {
        let mut tokens = part.split('[');
        let field = tokens.next().ok_or(BAD)?;
        if field.is_empty() && !(i == 0 && part.starts_with('['))
            || field.chars().any(|c| {
                matches!(c, '$' | ']' | '*' | '@' | '?' | ':' | '(' | ')')
                    || c.is_control()
                    || c.is_whitespace()
            })
        {
            return Err(BAD);
        }
        for token in tokens {
            let index = token.strip_suffix(']').ok_or(BAD)?;
            if !index.bytes().all(|c| c.is_ascii_digit()) || index.parse::<usize>().is_err() {
                return Err(BAD);
            }
        }
    }
    Ok(())
}

fn path<'a>(v: &'a Value, raw: &str) -> Option<&'a Value> {
    let mut value = v;
    for part in raw
        .trim_start_matches('$')
        .trim_start_matches('.')
        .split('.')
        .filter(|s| !s.is_empty())
    {
        let mut parts = part.split('[');
        let prop = parts.next()?;
        if !prop.is_empty() {
            value = value.get(prop)?
        }
        for index in parts {
            let index = index.strip_suffix(']')?;
            if index != "*" {
                value = value.get(index.parse::<usize>().ok()?)?;
            }
        }
    }
    Some(value)
}
// Use the same tokenizer as dom_query. Escaped identifiers and comments have
// CSS semantics, whereas strings and attribute values are plain data.
fn check_selector(
    input: &mut cssparser::Parser<'_>,
    remaining: &mut usize,
) -> std::result::Result<(), cssparser::ParseError<()>> {
    use cssparser::{ParseError, Token};
    let mut pseudo = false;
    while !input.is_exhausted() {
        match input.next()? {
            Token::Colon => {
                pseudo = true;
                continue;
            }
            Token::Ident(name) if pseudo && name.eq_ignore_ascii_case("only-text") => {
                return Err(ParseError::custom(()));
            }
            Token::Function(name) => {
                // Don't admit relational selectors or extensions which scan
                // a candidate's subtree for every match. Inspect nested lists
                // too, including forgiving :is() and :where() arguments.
                if !pseudo
                    || !matches!(
                        name.to_ascii_lowercase().as_str(),
                        "is" | "where"
                            | "not"
                            | "nth-child"
                            | "nth-last-child"
                            | "nth-of-type"
                            | "nth-last-of-type"
                    )
                    || *remaining == 0
                {
                    return Err(ParseError::custom(()));
                }
                *remaining -= 1;
                input.parse_nested_block(|inner| check_selector(inner, remaining))?;
            }
            Token::ParenthesisBlock | Token::CurlyBracketBlock => {
                return Err(ParseError::custom(()));
            }
            _ => {}
        }
        pseudo = false;
    }
    Ok(())
}

fn selector(s: &str) -> Result<Matcher> {
    if s.len() > 512 {
        return Err(BAD);
    }
    check_selector(&mut cssparser::Parser::new(s), &mut 6).map_err(|_| BAD)?;
    Matcher::new(s).map_err(|_| BAD)
}
impl Extract {
    fn new(s: &str) -> Result<Self> {
        if s.len() > 1024 {
            return Err(BAD);
        }
        let parts = s.split("##").collect::<Vec<_>>();
        let raw = parts[0].trim().trim_start_matches("@css:");
        let (key, attr) = if json_path(raw).is_some() {
            (raw, "")
        } else {
            raw.rsplit_once('@').unwrap_or((raw, "text"))
        };
        let matcher = if let Some(path) = json_path(key) {
            validate_path(path, false)?;
            None
        } else {
            if !s.is_empty()
                && (attr.is_empty()
                    || !attr
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':')))
            {
                return Err(BAD);
            }
            (!key.is_empty()).then(|| selector(key)).transpose()?
        };
        let replace = match parts.as_slice() {
            [_] => None,
            [_, from, to] if !from.is_empty() => Some((
                regex::RegexBuilder::new(from)
                    .size_limit(256 * 1024)
                    .dfa_size_limit(512 * 1024)
                    .build()
                    .map_err(|_| BAD)?,
                to.to_string(),
            )),
            _ => return Err(BAD),
        };
        Ok(Self {
            path: key.into(),
            matcher,
            attr: if s.is_empty() {
                String::new()
            } else {
                attr.into()
            },
            replace,
        })
    }
    fn read(&self, row: &Row<'_>, cancel: &CancellationToken) -> Result<String> {
        parse::check(cancel)?;
        let text = match row {
            Row::Json(v) => match json_path(&self.path).and_then(|p| path(v, p)) {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => String::new(),
            },
            Row::Html(parent) => {
                if self.attr.is_empty() {
                    return Ok(String::new());
                }
                let nodes = match &self.matcher {
                    Some(matcher) => parent.select_matcher(matcher),
                    None => parent.clone(),
                };
                if nodes.length() > 4096 {
                    return Err(BAD);
                }
                let mut text = String::new();
                for node in nodes.iter() {
                    parse::check(cancel)?;
                    let part = match self.attr.as_str() {
                        "text" => node.text(),
                        "html" => node.inner_html(),
                        other => node.attr(other).unwrap_or_default(),
                    };
                    if !text.is_empty() {
                        text.push('\n')
                    }
                    text.push_str(&part);
                    if text.len() > MAX_PAGE_BYTES {
                        return Err(BAD);
                    }
                    if !matches!(self.attr.as_str(), "text" | "html") {
                        break;
                    }
                }
                text
            }
        };
        if let Some((re, repl)) = &self.replace {
            let mut out = String::new();
            let mut last = 0;
            for (i, caps) in re.captures_iter(&text).enumerate() {
                parse::check(cancel)?;
                if i >= 4096 {
                    return Err(BAD);
                }
                let m = caps.get(0).ok_or(BAD)?;
                out.push_str(&text[last..m.start()]);
                if repl.contains('$')
                    && m.len().saturating_mul(repl.matches('$').count()) > MAX_PAGE_BYTES
                {
                    return Err(BAD);
                }
                caps.expand(repl, &mut out);
                if out.len() > MAX_PAGE_BYTES {
                    return Err(BAD);
                }
                last = m.end();
            }
            out.push_str(&text[last..]);
            if out.len() > MAX_PAGE_BYTES {
                return Err(BAD);
            }
            return Ok(out.trim().to_string());
        }
        Ok(text.trim().to_string())
    }
}
enum Row<'a> {
    Json(&'a Value),
    Html(Selection<'a>),
}
fn rows<T>(
    input: &str,
    list: &str,
    base: &Url,
    next: &str,
    cancel: &CancellationToken,
    mut read: impl FnMut(&Row<'_>) -> Result<T>,
) -> Result<(Vec<T>, Option<String>)> {
    parse::check(cancel)?;
    if input.len() > MAX_PAGE_BYTES {
        return Err(BAD);
    }
    let input = input.trim_start_matches('\u{feff}');
    let pagination = Extract::new(next)?;
    let more = |row: &Row<'_>| -> Result<Option<String>> {
        Ok(next_link(base, &pagination.read(row, cancel)?))
    };
    if let Some(p) = json_path(list) {
        validate_path(p, true)?;
        let doc = parse::json(input, cancel).map_err(|e| {
            if e == SourceError::InvalidCatalog {
                BAD
            } else {
                e
            }
        })?;
        let value = path(&doc, p).ok_or(BAD)?;
        let next = more(&Row::Json(&doc))?;
        if let Some(items) = value.as_array() {
            if items.len() > 3000 {
                return Err(BAD);
            }
            let items = items
                .iter()
                .map(|v| read(&Row::Json(v)))
                .collect::<Result<_>>()?;
            return Ok((items, next));
        }
        return Ok((vec![read(&Row::Json(value))?], next));
    }
    parse::markup_budget(input, cancel)?;
    let doc = Document::from(input);
    parse::check(cancel)?;
    let root = Row::Html(doc.root().into());
    let next = more(&root)?;
    if list.is_empty() {
        return Ok((vec![read(&root)?], next));
    }
    let selection = doc.select_matcher(&selector(list.trim_start_matches("@css:"))?);
    if selection.length() > 3000 {
        return Err(BAD);
    }
    let items = selection
        .iter()
        .map(|r| read(&Row::Html(r)))
        .collect::<Result<_>>()?;
    Ok((items, next))
}

fn field(
    input: &str,
    base: &Url,
    expr: &str,
    next: &str,
    cancel: &CancellationToken,
) -> Result<(String, Option<String>)> {
    let extract = Extract::new(expr)?;
    let root = if json_path(&extract.path).is_some() {
        "$"
    } else {
        ""
    };
    let (mut values, next) = rows(input, root, base, next, cancel, |r| extract.read(r, cancel))?;
    Ok((values.pop().ok_or(BAD)?, next))
}
impl Rule {
    pub fn validate(&self) -> Result<()> {
        self.validate_stored()?;
        legado::check_enabled(&self.transform)
    }
    pub(crate) fn validate_stored(&self) -> Result<()> {
        if [
            &self.search_url,
            &self.books,
            &self.title,
            &self.url,
            &self.author,
            &self.cover,
            &self.next,
            &self.toc,
            &self.chapters,
            &self.chapter_title,
            &self.chapter_url,
            &self.next_toc,
            &self.content,
            &self.next_content,
        ]
        .iter()
        .any(|s| legado::script_marker(s))
        {
            return Err(if cfg!(feature = "legado-js") {
                BAD
            } else {
                SourceError::ScriptDisabled
            });
        }
        legado::validate_transform(&self.transform)?;
        let template = self
            .search_url
            .replace("{{key}}", "term")
            .replace("{{page}}", "1");
        if template.contains(['{', '}', '#'])
            || template.chars().any(char::is_control)
            || !Url::parse("https://example.invalid/")
                .unwrap()
                .join(&template)
                .ok()
                .is_some_and(|u| {
                    matches!(u.scheme(), "http" | "https")
                        && u.username().is_empty()
                        && u.password().is_none()
                })
        {
            return Err(BAD);
        }
        if self.version != 1
            || self.search_url.len() > 4096
            || !self.search_url.contains("{{key}}")
            || [
                &self.books,
                &self.title,
                &self.url,
                &self.chapters,
                &self.chapter_title,
                &self.chapter_url,
                &self.content,
            ]
            .iter()
            .any(|s| s.trim().is_empty())
        {
            return Err(BAD);
        }
        for s in [&self.books, &self.chapters] {
            if s.len() > 512 {
                return Err(BAD);
            }
            if let Some(p) = json_path(s) {
                validate_path(p, true)?;
            } else {
                selector(s.trim_start_matches("@css:"))?;
            }
        }
        for field in [
            &self.title,
            &self.url,
            &self.author,
            &self.cover,
            &self.next,
            &self.toc,
            &self.chapter_title,
            &self.chapter_url,
            &self.next_toc,
            &self.content,
            &self.next_content,
        ] {
            Extract::new(field)?;
        }
        Ok(())
    }
    pub fn parse_list(&self, base: &Url, input: &str, chapters: bool) -> Result<SourcePage> {
        self.validate()?;
        self.list_page(base, input, chapters, &CancellationToken::new())
    }

    pub fn list_page(
        &self,
        base: &Url,
        input: &str,
        chapters: bool,
        cancel: &CancellationToken,
    ) -> Result<SourcePage> {
        #[cfg(not(feature = "legado-js"))]
        legado::check_enabled(&self.transform)?;
        let (list, title, url, next) = if chapters {
            (
                &self.chapters,
                &self.chapter_title,
                &self.chapter_url,
                &self.next_toc,
            )
        } else {
            (&self.books, &self.title, &self.url, &self.next)
        };
        let (name, url, author, cover) = (
            Extract::new(title)?,
            Extract::new(url)?,
            Extract::new(&self.author)?,
            Extract::new(&self.cover)?,
        );
        let mut total = 0;
        let (items, next) = rows(input, list, base, next, cancel, |row| {
            let title = label(&name.read(row, cancel)?);
            let h = url.read(row, cancel)?;
            if h.len() > 4096 {
                return Err(BAD);
            }
            let href: String = resolve(base, &h).ok_or(BAD)?.into();
            if title.is_empty() {
                return Err(BAD);
            }
            let (author, cover_href) = if chapters {
                (String::new(), None)
            } else {
                (
                    label(&author.read(row, cancel)?),
                    resolve(base, &cover.read(row, cancel)?).map(String::from),
                )
            };
            total += href.len()
                + title.len()
                + author.len()
                + cover_href.as_ref().map_or(0, String::len);
            if total > MAX_PAGE_BYTES {
                return Err(BAD);
            }
            Ok(SourceItem {
                title,
                href: Some(href),
                author,
                cover_href,
                ..Default::default()
            })
        })?;
        Ok(SourcePage {
            items,
            next,
            ..Default::default()
        })
    }
    pub fn parse_content(&self, base: &Url, input: &str) -> Result<(String, Option<String>)> {
        self.content_page(base, input, &CancellationToken::new())
    }

    pub fn content_page(
        &self,
        base: &Url,
        input: &str,
        cancel: &CancellationToken,
    ) -> Result<(String, Option<String>)> {
        #[cfg(not(feature = "legado-js"))]
        legado::check_enabled(&self.transform)?;
        let (body, next) = field(input, base, &self.content, &self.next_content, cancel)?;
        if body.is_empty() {
            return Err(BAD);
        }
        Ok((body, next))
    }

    pub(crate) fn toc_url(
        &self,
        base: &Url,
        input: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        let (raw, _) = field(input, base, &self.toc, "", cancel)?;
        Ok(resolve(base, &raw).map(Into::into))
    }
}
pub async fn search(
    s: &SourceSession,
    q: &str,
    page: u32,
    cancel: &CancellationToken,
) -> Result<SourcePage> {
    let r = s.source().rule.as_deref().ok_or(BAD)?;
    if q.trim().is_empty() || q.len() > 512 || !(1..=100).contains(&page) {
        return Err(BAD);
    }
    let template = |i: u32| {
        r.search_url
            .replace(
                "{{key}}",
                &percent_encoding::utf8_percent_encode(q, percent_encoding::NON_ALPHANUMERIC)
                    .to_string(),
            )
            .replace("{{page}}", &i.to_string())
    };
    let (url, data) = s.page(&template(page), cancel).await?;
    let rule = r.clone();
    let mut out = parse::bounded(cancel, move |cancel| {
        rule.list_page(&url, &data.text()?, false, cancel)
    })
    .await?;
    if out.next.is_none()
        && r.search_url.contains("{{page}}")
        && !out.items.is_empty()
        && page < 100
    {
        out.next = Some(format!("page:{}", page + 1))
    }
    Ok(out)
}

pub async fn next_page(
    s: &SourceSession,
    href: &str,
    cancel: &CancellationToken,
) -> Result<SourcePage> {
    let rule = s.source().rule.as_deref().ok_or(BAD)?;
    let (url, data) = s.page(href, cancel).await?;
    let rule = rule.clone();
    parse::bounded(cancel, move |cancel| {
        rule.list_page(&url, &data.text()?, false, cancel)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(feature = "legado-js"))]
    #[test]
    fn direct_page_parsing_rejects_disabled_scripts_before_extraction() {
        let rule = Rule {
            transform: "result.trim()".into(),
            ..Default::default()
        };
        let url = Url::parse("https://test.example/").unwrap();
        let token = CancellationToken::new();
        assert!(matches!(
            rule.list_page(&url, "", false, &token),
            Err(SourceError::ScriptDisabled)
        ));
        assert!(matches!(
            rule.content_page(&url, "", &token),
            Err(SourceError::ScriptDisabled)
        ));
    }

    #[test]
    fn bounded_json_selectors_rewrite_and_invalid_regex() {
        let mut rule = Rule {
            version: 1,
            search_url: "/q={{key}}".into(),
            books: "@json:$.books[*]".into(),
            title: "$.title##^Book:##".into(),
            url: "$.link".into(),
            chapters: "li".into(),
            chapter_title: "@text".into(),
            chapter_url: "a@href".into(),
            content: "@json:$.data.text".into(),
            ..Default::default()
        };
        let url = Url::parse("https://test.example/").unwrap();
        let page = rule
            .parse_list(
                &url,
                r#"{"books":[{"title":"Book:Test","link":"read/1"}]}"#,
                false,
            )
            .unwrap();
        assert_eq!(page.items[0].title, "Test");
        assert_eq!(
            page.items[0].href.as_deref(),
            Some("https://test.example/read/1")
        );
        assert_eq!(
            rule.parse_content(&url, r#"{"data":{"text":"OK"}}"#)
                .unwrap()
                .0,
            "OK"
        );
        rule.content = "p##(##bad".into();
        assert!(rule.validate().is_err());
        rule.content = "p".into();
        rule.books = "[".into();
        assert!(rule.validate().is_err());
    }
}

#[cfg(test)]
mod syntax_tests {
    use super::*;
    #[test]
    fn checks_decoded_css_pseudo_classes_and_nested_lists_before_matching() {
        for restricted in [
            "a:HAS(i)",
            r"div:\has(a)",
            r"div:\68 as(a)",
            r"div:ha\s(a)",
            "div/*comment*/:has(a)",
            "li:has-text(\"x\")",
            "p:contains('x')",
            "p:only-text",
            "div:not(:has(a))",
            "p:is(.ok, :contains('x'))",
            r"p:where(:\6F nly-text)",
        ] {
            // A syntax error would make this a vacuous policy test.
            assert!(Matcher::new(restricted).is_ok(), "{restricted}");
            assert!(selector(restricted).is_err(), "{restricted}");
            assert!(Extract::new(restricted).is_err(), "{restricted}");
        }
        for allowed in [
            r".chapter\:title",
            "div/*note*/.card > a, li:nth-child(2n+1)",
            "[aria-label=':has(']",
            "a[title='(((((((']:not(.hidden)",
            "p:is(.first, :where(.second)):not([hidden])",
        ] {
            assert!(selector(allowed).is_ok(), "{allowed}");
        }
        assert!(selector(&":not(.x)".repeat(6)).is_ok());
        assert!(selector(&":not(.x)".repeat(7)).is_err());
        assert!(selector(&"a".repeat(513)).is_err());
    }

    #[test]
    fn malformed_paths_and_selectors_fail_early() {
        for bad in [
            "$.bad..key",
            "$..recursive",
            "$.a[0",
            "$.a[no]",
            "$.a[*].next",
            "$.a.",
            "$.items[-1]",
            "$.a[*]",
        ] {
            assert!(Extract::new(bad).is_err(), "{bad}");
        }
        for ok in [
            "$[2].标题",
            "@json:$.a.b[0].c",
            "$",
            "a@href",
            "@text",
            ".figure@data-src",
        ] {
            assert!(Extract::new(ok).is_ok(), "{ok}");
        }
        assert!(Extract::new("a@").is_err());
        assert!(Extract::new("a:HAS(i)").is_err());
        assert!(validate_path("$.groups[0].items[*]", true).is_ok());
    }
}
