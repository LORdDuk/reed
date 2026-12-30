//! Bounded validation of a staged text file before it is admitted to the library.
use super::fallback_encoding;
use crate::{html::detect_html_meta_charset, DocumentFormat};
use encoding_rs::{DecoderResult, Encoding, UTF_8};
use std::io::{self, ErrorKind, Read, Seek};

const CHUNK: usize = 64 * 1024;

/// Validate the entire stream, returning just its first 32 characters after
/// leading whitespace. A malformed sequence or non-text control rejects the
/// file. Partial multibyte sequences are carried across buffer boundaries.
pub fn inspect_text_stream(
    reader: &mut (impl Read + Seek),
    length: u64,
    format: DocumentFormat,
    cancelled: impl Fn() -> bool,
) -> io::Result<String> {
    if length == 0
        || length > format.max_bytes()
        || !matches!(
            format,
            DocumentFormat::Markdown
                | DocumentFormat::PlainText
                | DocumentFormat::Tabular
                | DocumentFormat::Html
        )
    {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut input = vec![0; CHUNK.min(length as usize)];
    let mut output = "\0".repeat(CHUNK);
    // A late UTF-8 error may change how the start of the file should be
    // interpreted. Rewind once, keeping neither pass in memory.
    'attempt: for retry in [false, true] {
        if cancelled() {
            return Err(ErrorKind::Interrupted.into());
        }
        reader.rewind()?;
        reader.read_exact(&mut input)?;
        let bom = Encoding::for_bom(&input).map(|(encoding, _)| encoding);
        let encoding = if format == DocumentFormat::Markdown {
            UTF_8
        } else if retry {
            let meta = (format == DocumentFormat::Html)
                .then(|| detect_html_meta_charset(&input))
                .flatten();
            meta.unwrap_or_else(|| fallback_encoding(&input, length))
        } else {
            bom.unwrap_or(UTF_8)
        };
        let mut decoder = encoding.new_decoder_with_bom_removal();
        let mut prefix = String::new();
        let mut controls = false;
        let mut remaining = length as usize;
        loop {
            let n = remaining.min(input.len());
            remaining -= n;
            let mut bytes = &input[..n];
            loop {
                if cancelled() {
                    return Err(ErrorKind::Interrupted.into());
                }
                let (status, used, written) =
                    decoder.decode_to_str_without_replacement(bytes, &mut output, remaining == 0);
                bytes = &bytes[used..];
                let text = &output[..written];
                controls |= text.chars().any(|c| c.is_control() && !c.is_whitespace());
                let kept = prefix.chars().count();
                if kept < 32 {
                    let text = if prefix.is_empty() {
                        text.trim_start()
                    } else {
                        text
                    };
                    prefix.extend(text.chars().take(32 - kept));
                }
                match status {
                    DecoderResult::InputEmpty => break,
                    DecoderResult::OutputFull => continue,
                    DecoderResult::Malformed(..)
                        if !retry && bom.is_none() && format != DocumentFormat::Markdown =>
                    {
                        continue 'attempt
                    }
                    DecoderResult::Malformed(..) => return Err(ErrorKind::InvalidData.into()),
                }
            }
            if remaining == 0 {
                if controls || prefix.is_empty() || reader.read(&mut [0])? != 0 {
                    return Err(ErrorKind::InvalidData.into());
                }
                return Ok(prefix);
            }
            let n = remaining.min(input.len());
            reader.read_exact(&mut input[..n])?;
        }
    }
    Err(ErrorKind::InvalidData.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io::Cursor};

    fn prefix(bytes: &[u8], format: DocumentFormat) -> io::Result<String> {
        inspect_text_stream(&mut Cursor::new(bytes), bytes.len() as u64, format, || {
            false
        })
    }

    #[test]
    fn carries_split_characters_and_reads_the_last_byte() {
        let mut text = vec![b' '; CHUNK - 1];
        text.extend_from_slice("中文 📖".as_bytes());
        assert_eq!(prefix(&text, DocumentFormat::Markdown).unwrap(), "中文 📖");
        text.push(0xff);
        assert_eq!(
            prefix(&text, DocumentFormat::Markdown).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        text.pop();
        text.push(0);
        assert!(prefix(&text, DocumentFormat::PlainText).is_err());
    }

    #[test]
    fn preserves_bom_and_declared_encoding_rules_for_imports() {
        let utf16 = b"\xff\xfe\x2d\x4e\x87\x65";
        assert_eq!(prefix(utf16, DocumentFormat::PlainText).unwrap(), "中文");
        assert!(prefix(utf16, DocumentFormat::Markdown).is_err());
        let gbk = b"<meta charset=gbk>\xd6\xd0\xce\xc4";
        assert_eq!(
            prefix(gbk, DocumentFormat::Html).unwrap(),
            "<meta charset=gbk>中文"
        );
        assert_eq!(
            prefix(b"\xd6\xd0\xce\xc4", DocumentFormat::Tabular).unwrap(),
            crate::decode_text_bytes(b"\xd6\xd0\xce\xc4").0
        );
        assert!(prefix(b"\xef\xbb\xbf \n\t", DocumentFormat::PlainText).is_err());
    }

    #[test]
    fn checks_exact_length_and_cancels_before_processing_the_next_chunk() {
        let mut cursor = Cursor::new(vec![b'a'; CHUNK * 3]);
        let calls = Cell::new(0usize);
        let scan = inspect_text_stream(
            &mut cursor,
            (CHUNK * 3) as u64,
            DocumentFormat::PlainText,
            || {
                calls.set(calls.get() + 1);
                calls.get() >= 3
            },
        );
        assert_eq!(scan.unwrap_err().kind(), ErrorKind::Interrupted);
        assert!(cursor.position() < (CHUNK * 3) as u64);
        for len in [4, 6] {
            assert!(inspect_text_stream(
                &mut Cursor::new(b"hello"),
                len,
                DocumentFormat::PlainText,
                || false
            )
            .is_err());
        }
    }
}
