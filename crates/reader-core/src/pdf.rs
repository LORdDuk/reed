use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::error::CoreError;
use crate::format::{is_pdf_file, DocumentFormat};
use crate::markdown::{DocumentStats, RenderedDocument};
use crate::workspace::{compute_relative_hex, hex_decode_utf8, normalize_display_path, WorkspaceScope};

pub const MAX_PDF_BYTES: u64 = 200 * 1024 * 1024;
pub const MAX_PDF_RANGE_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_PDF_FULL_GET_BYTES: u64 = 32 * 1024 * 1024;
pub const PDF_PROTOCOL_SCHEME: &str = "pdfdoc";

/// Parsed HTTP `Range` request or `HEAD` / full-GET mode for streaming scoped PDF bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfRangeRequest {
    Head,
    Full,
    ByteRange { start: u64, end: Option<u64> },
    SuffixRange(u64),
}

/// Strictly scoped byte slice returned by the `pdfdoc://` custom protocol handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedPdfSlice {
    pub bytes: Vec<u8>,
    pub total_size: u64,
    pub range: Option<(u64, u64)>,
}

/// Build the `pdfdoc` URL used by WebView2 / custom schemes to stream scoped PDF files via `Range`.
pub fn pdf_doc_url(pdf_hex: &str) -> String {
    #[cfg(any(windows, target_os = "android"))]
    {
        format!("http://{PDF_PROTOCOL_SCHEME}.localhost/{pdf_hex}")
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        format!("{PDF_PROTOCOL_SCHEME}://localhost/{pdf_hex}")
    }
}

/// Validate PDF header signature & byte cap and build lightweight metadata for lazy `pdf.js` loading.
pub fn parse_pdf_metadata(
    pdf_path: &Path,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    let size_bytes = fs::metadata(pdf_path)?.len();
    if size_bytes > MAX_PDF_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(pdf_path),
            size_bytes,
            limit_bytes: MAX_PDF_BYTES,
        });
    }

    let mut file = fs::File::open(pdf_path)?;
    ensure_pdf_magic(&mut file)?;

    let pdf_hex = compute_relative_hex(pdf_path, asset_root);
    let resource_url = pdf_hex.as_deref().map(pdf_doc_url);

    let title = pdf_path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Untitled PDF".to_string());

    Ok(RenderedDocument {
        path: Some(normalize_display_path(pdf_path)),
        file_name: pdf_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        title,
        format: DocumentFormat::Pdf,
        encoding: None,
        dialect: DialectInfo {
            id: "pdf".to_string(),
            name: "PDF".to_string(),
            raw_html_policy: RawHtmlPolicy::Omit,
            extensions: vec!["pdf".to_string()],
        },
        html: String::new(),
        toc: Vec::new(),
        stats: DocumentStats {
            lines: 0,
            words: 0,
            chars: 0,
        },
        section: None,
        resource_url,
        file_size_bytes: Some(size_bytes),
    })
}

/// Parse an HTTP `Range: bytes=...` header value.
pub fn parse_http_range_header(raw: &str) -> Result<PdfRangeRequest, CoreError> {
    let trimmed = raw.trim();
    if trimmed.len() < 6 || !trimmed[..6].eq_ignore_ascii_case("bytes=") {
        return Err(CoreError::InvalidPath(format!(
            "Unsupported Range unit in `{trimmed}`"
        )));
    }
    let spec = trimmed[6..].trim();
    if spec.is_empty() || spec.contains(',') {
        return Err(CoreError::InvalidPath(format!(
            "Empty or multi-part Range header `{trimmed}`"
        )));
    }

    let Some((start_str, end_str)) = spec.split_once('-') else {
        return Err(CoreError::InvalidPath(format!(
            "Malformed Range header `{trimmed}`"
        )));
    };
    let start_str = start_str.trim();
    let end_str = end_str.trim();

    if start_str.is_empty() {
        if end_str.is_empty() {
            return Err(CoreError::InvalidPath(format!(
                "Empty Range bounds `{trimmed}`"
            )));
        }
        let suffix: u64 = end_str
            .parse()
            .map_err(|_| CoreError::InvalidPath(format!("Invalid suffix length `{trimmed}`")))?;
        return Ok(PdfRangeRequest::SuffixRange(suffix));
    }

    let start: u64 = start_str
        .parse()
        .map_err(|_| CoreError::InvalidPath(format!("Invalid range start `{trimmed}`")))?;

    if end_str.is_empty() {
        return Ok(PdfRangeRequest::ByteRange { start, end: None });
    }

    let end: u64 = end_str
        .parse()
        .map_err(|_| CoreError::InvalidPath(format!("Invalid range end `{trimmed}`")))?;

    if end < start {
        return Err(CoreError::InvalidPath(format!(
            "Inverted byte range `{trimmed}`"
        )));
    }

    Ok(PdfRangeRequest::ByteRange {
        start,
        end: Some(end),
    })
}

/// Serve a strictly workspace-scoped PDF byte slice (`HEAD`, full `GET`, or HTTP `Range`).
pub fn read_scoped_pdf_slice(
    scope: &WorkspaceScope,
    request_path: &str,
    range: PdfRangeRequest,
) -> Result<ScopedPdfSlice, CoreError> {
    let hex_token = request_path.trim_matches('/');
    if hex_token.is_empty() || hex_token.contains('/') {
        return Err(CoreError::InvalidPath("Malformed PDF resource path".to_string()));
    }

    let pdf_rel_posix = hex_decode_utf8(hex_token)?;
    let rel_path = Path::new(&pdf_rel_posix);
    if pdf_rel_posix.is_empty()
        || pdf_rel_posix.starts_with('/')
        || pdf_rel_posix.starts_with('\\')
        || rel_path.is_absolute()
        || rel_path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(CoreError::OutOfScope(pdf_rel_posix));
    }

    let canonical_root = fs::canonicalize(scope.asset_root())
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .map_err(|_| CoreError::NotFound(normalize_display_path(scope.asset_root())))?;

    let candidate = canonical_root.join(rel_path);
    if !candidate.exists() {
        return Err(CoreError::NotFound(normalize_display_path(&candidate)));
    }

    let canonical_pdf = fs::canonicalize(&candidate)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .map_err(CoreError::Io)?;

    if !canonical_pdf.is_file() {
        return Err(CoreError::InvalidPath(normalize_display_path(&canonical_pdf)));
    }
    if !scope.allows_document(&canonical_pdf) || !is_pdf_file(&canonical_pdf) {
        return Err(CoreError::OutOfScope(normalize_display_path(&canonical_pdf)));
    }

    let total_size = fs::metadata(&canonical_pdf)?.len();
    if total_size > MAX_PDF_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(&canonical_pdf),
            size_bytes: total_size,
            limit_bytes: MAX_PDF_BYTES,
        });
    }

    let mut file = fs::File::open(&canonical_pdf)?;
    ensure_pdf_magic(&mut file)?;

    match range {
        PdfRangeRequest::Head => Ok(ScopedPdfSlice {
            bytes: Vec::new(),
            total_size,
            range: None,
        }),
        PdfRangeRequest::Full => {
            if total_size > MAX_PDF_FULL_GET_BYTES {
                return Err(CoreError::FileTooLarge {
                    path: normalize_display_path(&canonical_pdf),
                    size_bytes: total_size,
                    limit_bytes: MAX_PDF_FULL_GET_BYTES,
                });
            }
            file.seek(SeekFrom::Start(0))?;
            let mut bytes = Vec::with_capacity(usize::try_from(total_size).unwrap_or(0));
            file.take(MAX_PDF_FULL_GET_BYTES.saturating_add(1))
                .read_to_end(&mut bytes)?;
            Ok(ScopedPdfSlice {
                bytes,
                total_size,
                range: None,
            })
        }
        PdfRangeRequest::ByteRange { start, end } => {
            if total_size == 0 || start >= total_size {
                return Err(CoreError::InvalidRange { total_size });
            }
            let max_end = total_size - 1;
            let cap_end = start.saturating_add(MAX_PDF_RANGE_BYTES - 1);
            let actual_end = end.unwrap_or(max_end).min(max_end).min(cap_end);
            let slice_len = usize::try_from(actual_end - start + 1)
                .map_err(|_| CoreError::InvalidRange { total_size })?;

            file.seek(SeekFrom::Start(start))?;
            let mut bytes = Vec::with_capacity(slice_len);
            file.take(slice_len as u64).read_to_end(&mut bytes)?;
            Ok(ScopedPdfSlice {
                bytes,
                total_size,
                range: Some((start, actual_end)),
            })
        }
        PdfRangeRequest::SuffixRange(suffix) => {
            if suffix == 0 || total_size == 0 {
                return Err(CoreError::InvalidRange { total_size });
            }
            let start = total_size.saturating_sub(suffix);
            let max_end = total_size - 1;
            let actual_end = max_end.min(start.saturating_add(MAX_PDF_RANGE_BYTES - 1));
            let slice_len = usize::try_from(actual_end - start + 1)
                .map_err(|_| CoreError::InvalidRange { total_size })?;

            file.seek(SeekFrom::Start(start))?;
            let mut bytes = Vec::with_capacity(slice_len);
            file.take(slice_len as u64).read_to_end(&mut bytes)?;
            Ok(ScopedPdfSlice {
                bytes,
                total_size,
                range: Some((start, actual_end)),
            })
        }
    }
}

fn ensure_pdf_magic(file: &mut fs::File) -> Result<(), CoreError> {
    let mut header = [0u8; 1024];
    let n = file.read(&mut header)?;
    let has_magic = header[..n].windows(5).any(|w| w == b"%PDF-");
    if !has_magic {
        return Err(CoreError::Render(
            "Invalid PDF file (missing %PDF- signature)".to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::workspace::hex_encode;

    #[test]
    fn parses_pdf_metadata_and_rejects_invalid_header() {
        let temp = TempDir::new().unwrap();
        let valid_pdf = temp.path().join("paper.pdf");
        let sample = b"%PDF-1.4\n%sample body bytes\n%%EOF\n";
        fs::write(&valid_pdf, sample).unwrap();

        let rendered = parse_pdf_metadata(&valid_pdf, Some(temp.path())).expect("valid pdf");
        assert_eq!(rendered.format, DocumentFormat::Pdf);
        assert_eq!(rendered.title, "paper");
        assert_eq!(rendered.dialect.id, "pdf");
        assert!(rendered
            .resource_url
            .as_deref()
            .is_some_and(|u| u.contains("pdfdoc")));
        assert_eq!(rendered.file_size_bytes, Some(sample.len() as u64));

        let invalid_pdf = temp.path().join("fake.pdf");
        fs::write(&invalid_pdf, b"NOT A REAL PDF FILE").unwrap();
        assert!(matches!(
            parse_pdf_metadata(&invalid_pdf, Some(temp.path())),
            Err(CoreError::Render(_))
        ));
    }

    #[test]
    fn parses_http_range_headers_and_rejects_invalid_ranges() {
        assert_eq!(
            parse_http_range_header("bytes=0-1023").unwrap(),
            PdfRangeRequest::ByteRange {
                start: 0,
                end: Some(1023)
            }
        );
        assert_eq!(
            parse_http_range_header("BYTES=512-").unwrap(),
            PdfRangeRequest::ByteRange {
                start: 512,
                end: None
            }
        );
        assert_eq!(
            parse_http_range_header("bytes=-256").unwrap(),
            PdfRangeRequest::SuffixRange(256)
        );

        assert!(parse_http_range_header("items=0-5").is_err());
        assert!(parse_http_range_header("bytes=0-5, 10-15").is_err());
        assert!(parse_http_range_header("bytes=50-10").is_err());
        assert!(parse_http_range_header("bytes=-").is_err());
    }

    #[test]
    fn read_scoped_pdf_slice_supports_head_full_range_suffix_and_enforces_scope() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("docs");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let content = b"%PDF-1.4\n0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ\n%%EOF\n";
        let in_pdf = docs.join("guide.pdf");
        let other_pdf = docs.join("other.pdf");
        let out_pdf = outside.join("secret.pdf");
        let non_pdf = docs.join("notes.md");
        fs::write(&in_pdf, content).unwrap();
        fs::write(&other_pdf, content).unwrap();
        fs::write(&out_pdf, content).unwrap();
        fs::write(&non_pdf, b"# Markdown").unwrap();

        let scope = WorkspaceScope::Folder {
            root: PathBuf::from(normalize_display_path(&fs::canonicalize(&docs).unwrap())),
        };
        let guide_hex = hex_encode(b"guide.pdf");

        let head = read_scoped_pdf_slice(&scope, &format!("/{guide_hex}"), PdfRangeRequest::Head)
            .expect("HEAD");
        assert!(head.bytes.is_empty());
        assert_eq!(head.total_size, content.len() as u64);
        assert_eq!(head.range, None);

        let partial = read_scoped_pdf_slice(
            &scope,
            &format!("/{guide_hex}"),
            PdfRangeRequest::ByteRange {
                start: 9,
                end: Some(18),
            },
        )
        .expect("byte range");
        assert_eq!(partial.bytes, b"0123456789");
        assert_eq!(partial.range, Some((9, 18)));

        let suffix = read_scoped_pdf_slice(
            &scope,
            &format!("/{guide_hex}"),
            PdfRangeRequest::SuffixRange(6),
        )
        .expect("suffix range");
        assert_eq!(suffix.bytes, b"%%EOF\n");
        assert_eq!(
            suffix.range,
            Some((content.len() as u64 - 6, content.len() as u64 - 1))
        );

        assert!(matches!(
            read_scoped_pdf_slice(
                &scope,
                &format!("/{guide_hex}"),
                PdfRangeRequest::ByteRange {
                    start: 9999,
                    end: None
                }
            ),
            Err(CoreError::InvalidRange { .. })
        ));

        let outside_hex = hex_encode(b"../outside/secret.pdf");
        assert!(matches!(
            read_scoped_pdf_slice(&scope, &format!("/{outside_hex}"), PdfRangeRequest::Head),
            Err(CoreError::OutOfScope(_))
        ));

        let md_hex = hex_encode(b"notes.md");
        assert!(matches!(
            read_scoped_pdf_slice(&scope, &format!("/{md_hex}"), PdfRangeRequest::Head),
            Err(CoreError::OutOfScope(_))
        ));

        // SingleFile scope restricts to that single PDF only
        let single_scope = WorkspaceScope::from_single_file(&in_pdf).unwrap();
        let other_hex = hex_encode(b"other.pdf");
        assert!(read_scoped_pdf_slice(&single_scope, &format!("/{guide_hex}"), PdfRangeRequest::Head).is_ok());
        assert!(matches!(
            read_scoped_pdf_slice(&single_scope, &format!("/{other_hex}"), PdfRangeRequest::Head),
            Err(CoreError::OutOfScope(_))
        ));
    }
}
