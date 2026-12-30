use super::{schema::Source, transpiler::convert_source};
use crate::{Result, SourceConfig, SourceError, SourceKind};
use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
pub struct Preview {
    pub name: String,
    pub status: &'static str,
    pub reason: &'static str,
    pub config: Option<SourceConfig>,
}
fn classify(v: Value) -> Preview {
    let mut row = Preview {
        name: crate::opds::label(v["bookSourceName"].as_str().unwrap_or("未命名")),
        status: "unsupported",
        reason: "缺少字段或使用了暂不支持的规则",
        config: None,
    };
    // Empty optional fields are common in exported lists and do not imply a login requirement.
    let mut inspected = v.clone();
    if let Some(fields) = inspected.as_object_mut() {
        fields.retain(|_, v| {
            !(v.is_null()
                || v.as_str().is_some_and(|s| s.trim().is_empty())
                || v.as_bool() == Some(false))
        });
    }
    let raw = inspected.to_string().to_ascii_lowercase();
    if [
        "webview",
        "captcha",
        "验证码",
        "loginurl",
        "loginui",
        "cookie",
        "authorization",
        "password",
        "java.get",
        "java.post",
        "java.put",
        "webviewjs",
    ]
    .iter()
    .any(|s| raw.contains(s))
    {
        row.reason = "依赖交互登录、WebView、凭据或不支持的接口";
        return row;
    }
    let script = super::script_marker(&raw) || raw.contains("jslib");
    if script {
        row.status = "needs_js";
        row.reason = "需要脚本，默认不导入";
        if !cfg!(feature = "legado-js") {
            return row;
        }
        row.status = "unsupported";
        row.reason = "仅支持正文末尾的一段受限脚本表达式";
        let Some(content) = inspected.pointer_mut("/ruleContent/content") else {
            return row;
        };
        let Some((field, expression)) = content.as_str().and_then(|s| s.split_once("@js:")) else {
            return row;
        };
        if expression.trim().is_empty() || expression.to_ascii_lowercase().contains("@js:") {
            return row;
        }
        *content = Value::String(field.into());
        let remaining = inspected.to_string().to_ascii_lowercase();
        if super::script_marker(&remaining) || remaining.contains("jslib") {
            return row;
        }
    }
    let Ok(source) = serde_json::from_value::<Source>(v) else {
        return row;
    };
    if source.search_url.contains(",{")
        || source
            .search_url
            .replace("{{page}}", "")
            .replace("{{key}}", "")
            .contains("{{")
    {
        return row;
    }
    let mut config = SourceConfig {
        id: "preview".into(),
        name: source.book_source_name.clone(),
        kind: SourceKind::Legado,
        base_url: source.book_source_url.clone(),
        allow_lan: false,
        rule: None,
    };
    let Ok(rule) = convert_source(source) else {
        return row;
    };
    config.rule = Some(Box::new(rule));
    if config.validate().is_err() {
        return row;
    }
    row.config = Some(config);
    if script {
        row.status = "needs_js";
        row.reason = "可选沙箱支持的正文表达式，需明确启用";
        return row;
    }
    row.status = "supported";
    row.reason = "支持静态导入";
    row
}
pub fn preview(input: &str) -> Result<Vec<Preview>> {
    preview_with_cancel(input, &crate::CancellationToken::new())
}

pub fn preview_with_cancel(input: &str, cancel: &crate::CancellationToken) -> Result<Vec<Preview>> {
    let v = crate::parse::json(input.trim_start_matches('\u{feff}'), cancel).map_err(|e| {
        if e == SourceError::InvalidCatalog {
            SourceError::Rule
        } else {
            e
        }
    })?;
    let entries = match v {
        Value::Array(a) => a,
        Value::Object(_) => vec![v],
        _ => return Err(SourceError::Rule),
    };
    if entries.is_empty() || entries.len() > 500 {
        return Err(SourceError::Rule);
    }
    entries
        .into_iter()
        .map(|item| {
            crate::parse::check(cancel)?;
            Ok(classify(item))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_an_explicit_body_expression_is_supported() {
        let mut config = serde_json::json!({
            "bookSourceName":"书","bookSourceUrl":"https://example.test/","searchUrl":"?q={{key}}",
            "ruleSearch":{"bookList":"class.item.0","name":"tag.a.0@text","bookUrl":"@css:a@href"},
            "ruleToc":{"chapterList":"@json:$.list[*]","chapterName":"$.name","chapterUrl":"$.url"},
            "ruleContent":{"content":"article@html@js:result.trim() // ok"}
        });
        let check =
            |v: &serde_json::Value| preview(&format!("\u{feff}{v}")).unwrap().pop().unwrap();
        let row = check(&config);
        assert_eq!(row.status, "needs_js");
        assert_eq!(row.config.is_some(), cfg!(feature = "legado-js"));
        for key in ["jsLib", "extra"] {
            let mut unsupported = config.clone();
            unsupported[key] = "@js:result".into();
            assert!(check(&unsupported).config.is_none());
        }
        for tail in ["", " ", "result@js:result", "java.ajax(result)", "result +"] {
            config["ruleContent"]["content"] = format!("article@html@js:{tail}").into();
            assert!(check(&config).config.is_none(), "{tail}");
        }
        config["ruleContent"]["content"] = "article@html".into();
        assert_eq!(check(&config).status, "supported");
        config["ruleSearch"]["name"] = "tag.a@text##".into();
        assert!(check(&config).config.is_none());
    }
}
