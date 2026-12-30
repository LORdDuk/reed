//! Reject scripts outside the one supported transform field. This scanner only
//! grants a literal URL. Actual access is checked a second time by the runtime.
use crate::{Result, SourceError};
use std::sync::LazyLock;

pub(crate) fn script_marker(raw: &str) -> bool {
    let s = raw.to_ascii_lowercase();
    ["@js:", "<js>", "javascript:", "{{java.", "java.ajax"]
        .iter()
        .any(|m| s.contains(m))
}

pub(crate) fn validate_transform(s: &str) -> Result<()> {
    if s.is_empty() {
        return Ok(());
    }
    if s.len() > 4096 || s.trim().is_empty() || s.contains('\0') {
        return Err(SourceError::Rule);
    }
    literal(s).map(|_| ())
}

pub(super) fn literal(expr: &str) -> Result<Option<&str>> {
    static TOKENS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r#"(?s)//[^\r\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`|\bjava\s*\.\s*ajax\s*\(\s*(?:"([^"\\]+)"|'([^'\\]+)')\s*\)|\bjava\s*[\[.]"#
    ).unwrap()
    });
    let mut target = None;
    for cap in TOKENS.captures_iter(expr) {
        if !cap[0].starts_with("java") {
            continue;
        }
        let raw = cap
            .get(1)
            .or_else(|| cap.get(2))
            .ok_or(SourceError::Rule)?
            .as_str();
        if target.is_some()
            || raw.len() > 2048
            || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(SourceError::Rule);
        }
        let parsed = url::Url::parse("https://example.invalid/")
            .unwrap()
            .join(raw)
            .map_err(|_| SourceError::Rule)?;
        if !matches!(parsed.scheme(), "http" | "https")
            || parsed.fragment().is_some()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(SourceError::Rule);
        }
        target = Some(raw);
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_literal_call_can_authorize_a_request() {
        for source in [
            "result // java.ajax('x')",
            "/* java.ajax('x') */ result",
            r#""java.ajax('x')""#,
        ] {
            assert_eq!(literal(source).unwrap(), None);
        }
        assert_eq!(
            literal("java.ajax ( '/正文' ) //ok").unwrap(),
            Some("/正文")
        );
        for source in [
            "java.ajax(result)",
            "java.ajax('x')+java.ajax('y')",
            "java.ajax('x'+result)",
            "java.ajax('file:///tmp')",
            "java.ajax('https://u:p@example.test/')",
            "java['ajax']('a')",
            "java.post('x')",
        ] {
            assert!(literal(source).is_err(), "{source}");
        }
    }
}
