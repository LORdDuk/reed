//! Parsing budgets are separate from network slots. A cancelled worker keeps
//! its permit until it has actually returned, even if the caller goes away.
use crate::{CancellationToken, Result, SourceError, MAX_PAGE_BYTES};
use encoding_rs::{Encoding, UTF_8};
use quick_xml::{events::Event, Reader};
use std::{borrow::Cow, sync::LazyLock};
use tokio::sync::Semaphore;

static PARSERS: Semaphore = Semaphore::const_new(2);

pub(crate) fn check(cancel: &CancellationToken) -> Result<()> {
    if cancel.is_cancelled() {
        Err(SourceError::Cancelled)
    } else {
        Ok(())
    }
}

pub async fn bounded<T: Send + 'static>(
    cancel: &CancellationToken,
    work: impl FnOnce(&CancellationToken) -> Result<T> + Send + 'static,
) -> Result<T> {
    with_slots(&PARSERS, cancel, work).await
}

pub(crate) async fn with_slots<T: Send + 'static>(
    slots: &'static Semaphore,
    cancel: &CancellationToken,
    work: impl FnOnce(&CancellationToken) -> Result<T> + Send + 'static,
) -> Result<T> {
    let permit = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(SourceError::Cancelled),
        p = slots.acquire() => p.map_err(|_| SourceError::Storage)?,
    };
    let worker = cancel.child_token();
    let stop = worker.clone().drop_guard();
    let task = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        check(&worker)?;
        let result = work(&worker);
        check(&worker)?;
        result
    });
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(SourceError::Cancelled),
        result = task => result.map_err(|_| SourceError::Storage)?,
    };
    drop(stop);
    result
}

pub(crate) struct PageBody {
    pub bytes: Vec<u8>,
    pub charset: Option<&'static Encoding>,
}

pub(crate) fn charset(content_type: &str) -> Option<&'static Encoding> {
    content_type.split(';').skip(1).find_map(|p| {
        let (k, v) = p.split_once('=')?;
        if !k.trim().eq_ignore_ascii_case("charset") {
            return None;
        }
        Encoding::for_label_no_replacement(v.trim().trim_matches(['\'', '"']).as_bytes())
    })
}

impl PageBody {
    pub fn text(&self) -> Result<Cow<'_, str>> {
        if self.bytes.len() > MAX_PAGE_BYTES {
            return Err(SourceError::TooLarge);
        }
        static DECLARED: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
            regex::bytes::Regex::new(r#"(?i-u)(?:^\s*<\?xml\s+[^>]*?\bencoding|<meta\s+[^>]*?\bcharset)\s*=\s*["']?\s*([a-z0-9._-]+)"#).unwrap()
        });
        let (enc, skip) = Encoding::for_bom(&self.bytes).unwrap_or_else(|| {
            let enc = self
                .charset
                .or_else(|| {
                    let head = &self.bytes[..self.bytes.len().min(4096)];
                    let label = DECLARED.captures(head)?.get(1)?;
                    Encoding::for_label_no_replacement(label.as_bytes())
                })
                .unwrap_or(UTF_8);
            (enc, 0)
        });
        let text = enc
            .decode_without_bom_handling_and_without_replacement(&self.bytes[skip..])
            .ok_or(SourceError::InvalidCatalog)?;
        if text.len() > MAX_PAGE_BYTES {
            return Err(SourceError::TooLarge);
        }
        Ok(text)
    }
}

// roxmltree sizes its initial vectors by counting raw '<' and '=' bytes,
// including those inside CDATA. nodes_limit alone is applied too late.
pub(crate) fn xml<'a>(
    input: &'a str,
    cancel: &CancellationToken,
) -> Result<roxmltree::Document<'a>> {
    markup_budget(input, cancel)?;
    let mut reader = Reader::from_str(input);
    let (mut depth, mut namespaces) = (0usize, 0usize);
    loop {
        check(cancel)?;
        let event = reader
            .read_event()
            .map_err(|_| SourceError::InvalidCatalog)?;
        match &event {
            Event::Start(tag) | Event::Empty(tag) => {
                if depth >= 96 {
                    return Err(SourceError::TooLarge);
                }
                for (i, attr) in tag.attributes().with_checks(false).enumerate() {
                    if i >= 128 {
                        return Err(SourceError::TooLarge);
                    }
                    let a = attr.map_err(|_| SourceError::InvalidCatalog)?;
                    if a.key.as_ref().starts_with("xmlns") {
                        namespaces += 1;
                        if namespaces > 256 {
                            return Err(SourceError::TooLarge);
                        }
                    }
                }
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or(SourceError::InvalidCatalog)?,
            Event::DocType(_) => return Err(SourceError::InvalidCatalog),
            Event::Eof => break,
            _ => {}
        }
    }
    check(cancel)?;
    let doc = roxmltree::Document::parse_with_options(
        input,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 60_000,
        },
    )
    .map_err(|_| SourceError::InvalidCatalog)?;
    check(cancel)?;
    Ok(doc)
}

pub(crate) fn markup_budget(input: &str, cancel: &CancellationToken) -> Result<()> {
    if input.len() > MAX_PAGE_BYTES {
        return Err(SourceError::TooLarge);
    }
    let (mut nodes, mut attributes) = (0, 0);
    for part in input.as_bytes().chunks(8192) {
        check(cancel)?;
        nodes += part.iter().filter(|&&c| c == b'<').count();
        attributes += part.iter().filter(|&&c| c == b'=').count();
        if nodes > 60_000 || attributes > 65_536 {
            return Err(SourceError::TooLarge);
        }
    }
    Ok(())
}

pub(crate) fn json(input: &str, cancel: &CancellationToken) -> Result<serde_json::Value> {
    if input.len() > MAX_PAGE_BYTES {
        return Err(SourceError::TooLarge);
    }
    let (mut quoted, mut escape, mut tokens) = (false, false, 0);
    for part in input.as_bytes().chunks(8192) {
        check(cancel)?;
        for b in part {
            match b {
                _ if escape => escape = false,
                b'\\' if quoted => escape = true,
                b'"' => quoted = !quoted,
                b'[' | b'{' | b',' | b':' if !quoted => tokens += 1,
                _ => {}
            }
        }
        if tokens > 100_000 {
            return Err(SourceError::TooLarge);
        }
    }
    serde_json::from_str(input).map_err(|_| SourceError::InvalidCatalog)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_unbounded_tree_preallocation_on_text_or_attributes() {
        let cancel = CancellationToken::new();
        for xml_text in [
            format!("<feed><![CDATA[{}]]></feed>", "<".repeat(62_000)),
            format!("<feed>{}</feed>", "=".repeat(70_000)),
            format!(
                "<x {} />",
                (0..150).map(|i| format!("a{i}='x' ")).collect::<String>()
            ),
            format!("{}{}", "<a>".repeat(110), "</a>".repeat(110)),
        ] {
            assert!(matches!(
                xml(&xml_text, &cancel),
                Err(SourceError::TooLarge)
            ));
        }
        assert!(json(&format!("[{}0]", "0,".repeat(110_000)), &cancel).is_err());
        assert!(json(&format!(r#"["{}"]"#, ",".repeat(110_000)), &cancel).is_ok());
        cancel.cancel();
        assert!(matches!(
            xml("<feed/>", &cancel),
            Err(SourceError::Cancelled)
        ));
    }

    #[test]
    fn bom_precedes_http_and_document_encoding() {
        let body = PageBody {
            bytes: b"\xff\xfe\x2d\x4e\x87\x65".to_vec(),
            charset: Some(UTF_8),
        };
        assert_eq!(body.text().unwrap(), "中文");
        for prefix in [
            "<?xml version='1.0' encoding='GBK'?>",
            "<meta charset=GB18030>",
        ] {
            let body = PageBody {
                bytes: [prefix.as_bytes(), b"\xd6\xd0\xce\xc4"].concat(),
                charset: None,
            };
            assert!(body.text().unwrap().ends_with("中文"));
        }
    }

    #[tokio::test]
    async fn dropping_the_caller_signals_a_running_worker_without_recycling_its_permit() {
        static SLOTS: Semaphore = Semaphore::const_new(1);
        let (started, ready) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let caller = tokio::spawn(async move {
            with_slots(&SLOTS, &CancellationToken::new(), move |worker| {
                started.send(worker.clone()).unwrap();
                wait.recv_timeout(std::time::Duration::from_secs(10))
                    .unwrap();
                Ok(())
            })
            .await
        });
        let worker = ready.await.unwrap();
        caller.abort();
        assert!(caller.await.unwrap_err().is_cancelled());
        assert!(worker.is_cancelled());
        assert_eq!(SLOTS.available_permits(), 0);
        release.send(()).unwrap();
        with_slots(&SLOTS, &CancellationToken::new(), |_| Ok(()))
            .await
            .unwrap();
        assert_eq!(SLOTS.available_permits(), 1);
    }

    #[tokio::test]
    async fn waiting_parser_cancels_without_starting_work() {
        static SLOTS: Semaphore = Semaphore::const_new(1);
        let permit = SLOTS.acquire().await.unwrap();
        let token = CancellationToken::new();
        let (r, ()) = tokio::join!(
            with_slots(&SLOTS, &token, |_| -> Result<()> {
                panic!("worker must not run")
            }),
            async {
                tokio::task::yield_now().await;
                token.cancel()
            }
        );
        assert_eq!(r, Err(SourceError::Cancelled));
        drop(permit);
        assert_eq!(
            with_slots(&SLOTS, &CancellationToken::new(), |_| Ok(1))
                .await
                .unwrap(),
            1
        );
    }
}
