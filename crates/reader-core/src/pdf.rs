use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::error::CoreError;
use crate::format::{is_pdf_file, DocumentFormat};
use crate::markdown::{DocumentStats, RenderedDocument};
use crate::workspace::{
    canonicalize_local_path, compute_relative_hex, hex_decode_utf8, is_unc_path,
    normalize_display_path, WorkspaceScope,
};

pub const MAX_PDF_BYTES: u64 = 200 * 1024 * 1024;
pub const MAX_PDF_RANGE_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_PDF_FULL_GET_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_PDF_EXTRACT_PAGES: usize = 50;
pub const MAX_PDF_EXTRACT_PAGE_JPEG_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_PDF_EXTRACT_TOTAL_BYTES: usize = 64 * 1024 * 1024;
pub const PDF_PROTOCOL_SCHEME: &str = "pdfdoc";

/// Single rasterized JPEG page passed to `build_pdf_from_jpeg_pages`.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfRasterPage {
    pub width_pt: f64,
    pub height_pt: f64,
    pub jpeg_bytes: Vec<u8>,
}

/// Image geometry and colour layout extracted from a JPEG frame header.
#[derive(Debug, Clone, Copy)]
struct JpegInfo {
    width: u32,
    height: u32,
    components: u8,
    adobe_transform: Option<u8>,
}

struct ValidatedRasterPage<'a> {
    px_w: u32,
    px_h: u32,
    w_pt: f64,
    h_pt: f64,
    jpeg: &'a [u8],
    components: u8,
    adobe_transform: Option<u8>,
}

/// Parse a user-supplied page range specification like `"1-3, 5, 8-10"` (supporting ASCII/CJK commas
/// and semicolons) into deduplicated 1-based page numbers preserving first-seen order.
pub fn parse_pdf_page_ranges(spec: &str, total_pages: u32) -> Result<Vec<u32>, CoreError> {
    if total_pages == 0 {
        return Err(CoreError::Render("当前 PDF 没有可提取的页面。".to_string()));
    }
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Render(
            "请输入要提取的页码范围，例如 1-3, 5。".to_string(),
        ));
    }

    let mut seen = std::collections::HashSet::new();
    let mut pages = Vec::new();
    for raw_part in trimmed.split([',', '，', ';', '；']) {
        let part = raw_part.trim();
        if part.is_empty() {
            continue;
        }
        let normalized_part = part.replace(['–', '—', '～', '~'], "-");
        if let Some((a_raw, b_raw)) = normalized_part.split_once('-') {
            if b_raw.contains('-') {
                return Err(CoreError::Render(format!("无效页码范围：{part}")));
            }
            let start: u32 = a_raw
                .trim()
                .parse()
                .map_err(|_| CoreError::Render(format!("无效起始页码：{part}")))?;
            let end: u32 = b_raw
                .trim()
                .parse()
                .map_err(|_| CoreError::Render(format!("无效结束页码：{part}")))?;
            if start == 0 || end == 0 || start > end || end > total_pages {
                return Err(CoreError::Render(format!(
                    "页码范围 {part} 超出有效范围（1–{total_pages}）。"
                )));
            }
            for p in start..=end {
                if seen.insert(p) {
                    if pages.len() >= MAX_PDF_EXTRACT_PAGES {
                        return Err(CoreError::Render(format!(
                            "单次最多提取 {MAX_PDF_EXTRACT_PAGES} 页。"
                        )));
                    }
                    pages.push(p);
                }
            }
        } else {
            let page: u32 = normalized_part
                .parse()
                .map_err(|_| CoreError::Render(format!("无效页码：{part}")))?;
            if page == 0 || page > total_pages {
                return Err(CoreError::Render(format!(
                    "页码 {page} 超出有效范围（1–{total_pages}）。"
                )));
            }
            if seen.insert(page) {
                if pages.len() >= MAX_PDF_EXTRACT_PAGES {
                    return Err(CoreError::Render(format!(
                        "单次最多提取 {MAX_PDF_EXTRACT_PAGES} 页。"
                    )));
                }
                pages.push(page);
            }
        }
    }

    if pages.is_empty() {
        return Err(CoreError::Render("未解析到任何有效页码。".to_string()));
    }
    Ok(pages)
}

/// Walk JPEG markers, accepting only DCTDecode-compatible frames (SOF0/SOF1/SOF2) with 1, 3, or
/// 4 components, and collect the Adobe APP14 transform code when present.
fn parse_jpeg_info(jpeg: &[u8]) -> Result<JpegInfo, CoreError> {
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return Err(CoreError::Render(
            "无效的 JPEG 图像数据（缺少 SOI 文件头）。".to_string(),
        ));
    }
    let mut pos = 2usize;
    let mut adobe_transform: Option<u8> = None;
    let mut frame: Option<(u32, u32, u8)> = None;
    while pos + 1 < jpeg.len() {
        if jpeg[pos] != 0xFF {
            return Err(CoreError::Render("无效的 JPEG 标记结构。".to_string()));
        }
        while pos < jpeg.len() && jpeg[pos] == 0xFF {
            pos += 1;
        }
        if pos >= jpeg.len() {
            break;
        }
        let marker = jpeg[pos];
        pos += 1;
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if marker == 0x00 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if pos + 2 > jpeg.len() {
            return Err(CoreError::Render("JPEG 标记长度截断。".to_string()));
        }
        let seg_len = u16::from_be_bytes([jpeg[pos], jpeg[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > jpeg.len() {
            return Err(CoreError::Render("JPEG 段长度越界。".to_string()));
        }
        // Adobe APP14 marker: "Adobe" + version(2) + flags0(2) + flags1(2) + transform(1).
        if marker == 0xEE && seg_len >= 14 && jpeg[pos + 2..pos + 7].eq_ignore_ascii_case(b"Adobe")
        {
            adobe_transform = Some(jpeg[pos + 13]);
        }
        match marker {
            // Baseline DCT, extended sequential DCT, progressive DCT.
            0xC0..=0xC2 => {
                if seg_len < 8 {
                    return Err(CoreError::Render("JPEG SOF 段长度不足。".to_string()));
                }
                let height = u16::from_be_bytes([jpeg[pos + 3], jpeg[pos + 4]]) as u32;
                let width = u16::from_be_bytes([jpeg[pos + 5], jpeg[pos + 6]]) as u32;
                let components = jpeg[pos + 7];
                if !matches!(components, 1 | 3 | 4) {
                    return Err(CoreError::Render(format!(
                        "不支持的 JPEG 分量数：{components}（仅支持灰度、RGB、CMYK）"
                    )));
                }
                // SOF payload is 6 fixed bytes after the length field + 3 bytes per component.
                let required_len = 8 + 3 * components as usize;
                if seg_len < required_len {
                    return Err(CoreError::Render("JPEG SOF 段长度不足。".to_string()));
                }
                if width == 0 || height == 0 || width > 16_384 || height > 16_384 {
                    return Err(CoreError::Render(format!(
                        "JPEG 尺寸超出安全范围：{width}x{height}"
                    )));
                }
                if frame.is_none() {
                    frame = Some((width, height, components));
                }
            }
            // Lossless, hierarchical, arithmetic and differential SOF variants cannot be decoded
            // by PDF DCTDecode.
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                return Err(CoreError::Render(format!(
                    "不支持的 JPEG SOF 标记 0xFF{marker:02X}（DCTDecode 仅支持 SOF0/SOF1/SOF2）"
                )));
            }
            _ => {}
        }
        pos += seg_len;
    }
    match frame {
        Some((width, height, components)) => Ok(JpegInfo {
            width,
            height,
            components,
            adobe_transform,
        }),
        None => Err(CoreError::Render(
            "JPEG 图像中未找到有效尺寸信息。".to_string(),
        )),
    }
}

/// Extract `(width, height)` in pixels from a JPEG byte stream by walking SOF markers safely.
/// Only DCTDecode-compatible SOF0/SOF1/SOF2 streams with 1, 3, or 4 components are accepted.
pub fn parse_jpeg_dimensions(jpeg: &[u8]) -> Result<(u32, u32), CoreError> {
    parse_jpeg_info(jpeg).map(|info| (info.width, info.height))
}

/// Build a standards-compliant PDF 1.4 document embedding each raster JPEG page as a DCTDecode XObject.
pub fn build_pdf_from_jpeg_pages(pages: &[PdfRasterPage]) -> Result<Vec<u8>, CoreError> {
    use std::fmt::Write as _;

    if pages.is_empty() {
        return Err(CoreError::Render("请至少选择一页进行提取。".to_string()));
    }
    if pages.len() > MAX_PDF_EXTRACT_PAGES {
        return Err(CoreError::Render(format!(
            "单次最多提取 {MAX_PDF_EXTRACT_PAGES} 页。"
        )));
    }

    let mut total_jpeg_bytes = 0usize;
    let mut validated: Vec<ValidatedRasterPage<'_>> = Vec::with_capacity(pages.len());
    for page in pages {
        if !page.width_pt.is_finite()
            || !page.height_pt.is_finite()
            || page.width_pt < 10.0
            || page.height_pt < 10.0
            || page.width_pt > 14_400.0
            || page.height_pt > 14_400.0
        {
            return Err(CoreError::Render("PDF 页面尺寸无效。".to_string()));
        }
        if page.jpeg_bytes.is_empty() || page.jpeg_bytes.len() > MAX_PDF_EXTRACT_PAGE_JPEG_BYTES {
            return Err(CoreError::Render("单页图像大小超出限制。".to_string()));
        }
        total_jpeg_bytes = total_jpeg_bytes.saturating_add(page.jpeg_bytes.len());
        if total_jpeg_bytes > MAX_PDF_EXTRACT_TOTAL_BYTES {
            return Err(CoreError::Render(
                "提取页面总数据量超出 64 MiB 上限。".to_string(),
            ));
        }
        let info = parse_jpeg_info(&page.jpeg_bytes)?;
        validated.push(ValidatedRasterPage {
            px_w: info.width,
            px_h: info.height,
            w_pt: page.width_pt,
            h_pt: page.height_pt,
            jpeg: &page.jpeg_bytes,
            components: info.components,
            adobe_transform: info.adobe_transform,
        });
    }

    let total_objs = 2 + validated.len() * 3;
    let mut offsets: Vec<usize> = vec![0; total_objs + 1];
    let mut out: Vec<u8> = Vec::with_capacity(total_jpeg_bytes + validated.len() * 512 + 256);
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut kids = String::new();
    for i in 0..validated.len() {
        let page_obj = 3 + i * 3;
        if i > 0 {
            kids.push(' ');
        }
        let _ = write!(kids, "{page_obj} 0 R");
    }

    // Object 1: Catalog
    offsets[1] = out.len();
    out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    // Object 2: Pages
    offsets[2] = out.len();
    let pages_obj = format!(
        "2 0 obj\n<< /Type /Pages /Kids [{kids}] /Count {} >>\nendobj\n",
        validated.len()
    );
    out.extend_from_slice(pages_obj.as_bytes());

    for (i, page) in validated.iter().enumerate() {
        let (px_w, px_h, w_pt, h_pt, jpeg) =
            (page.px_w, page.px_h, page.w_pt, page.h_pt, page.jpeg);
        // Map JPEG component count to the matching PDF Device colour space. Adobe CMYK JPEGs
        // store inverted samples (transform 0 = CMYK, 2 = YCCK); PDF DCTDecode passes the
        // decoded components through unchanged, so undo the inversion with a Decode array.
        let (color_space, invert_cmyk) = match page.components {
            1 => ("/DeviceGray", false),
            3 => ("/DeviceRGB", false),
            4 => (
                "/DeviceCMYK",
                matches!(page.adobe_transform, Some(0) | Some(2)),
            ),
            other => {
                return Err(CoreError::Render(format!(
                    "不支持的 JPEG 分量数：{other}（仅支持灰度、RGB、CMYK）"
                )));
            }
        };
        let decode = if invert_cmyk {
            " /Decode [1 0 1 0 1 0 1 0]"
        } else {
            ""
        };
        let base = 3 + i * 3;
        let img_obj = base + 1;
        let content_obj = base + 2;

        // Page object
        offsets[base] = out.len();
        let page_str = format!(
            "{base} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w_pt:.2} {h_pt:.2}] /Resources << /XObject << /Im0 {img_obj} 0 R >> >> /Contents {content_obj} 0 R >>\nendobj\n"
        );
        out.extend_from_slice(page_str.as_bytes());

        // Image XObject
        offsets[img_obj] = out.len();
        let img_hdr = format!(
            "{img_obj} 0 obj\n<< /Type /XObject /Subtype /Image /Width {px_w} /Height {px_h} /ColorSpace {color_space}{decode} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            jpeg.len()
        );
        out.extend_from_slice(img_hdr.as_bytes());
        out.extend_from_slice(jpeg);
        out.extend_from_slice(b"\nendstream\nendobj\n");

        // Content stream
        let content_stream = format!("q {w_pt:.2} 0 0 {h_pt:.2} 0 0 cm /Im0 Do Q\n");
        offsets[content_obj] = out.len();
        let content_str = format!(
            "{content_obj} 0 obj\n<< /Length {} >>\nstream\n{content_stream}endstream\nendobj\n",
            content_stream.len()
        );
        out.extend_from_slice(content_str.as_bytes());
    }

    let xref_offset = out.len();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", total_objs + 1);
    for off in offsets.iter().skip(1) {
        let _ = writeln!(xref, "{off:010} 00000 n ");
    }
    let _ = write!(
        xref,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
        total_objs + 1
    );
    out.extend_from_slice(xref.as_bytes());
    Ok(out)
}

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
    let file = fs::File::open(pdf_path)?;
    parse_pdf_metadata_from_file(file, pdf_path, asset_root)
}

pub(crate) fn parse_pdf_metadata_from_file(
    mut file: fs::File,
    pdf_path: &Path,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    let size_bytes = file.metadata()?.len();
    if size_bytes > MAX_PDF_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(pdf_path),
            size_bytes,
            limit_bytes: MAX_PDF_BYTES,
        });
    }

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
            cjk_chars: 0,
            latin_words: 0,
            reading_minutes: 0,
        },
        section: None,
        resource_url,
        file_size_bytes: Some(size_bytes),
        front_matter: None,
    })
}

/// Parse an HTTP `Range: bytes=...` header value.
pub fn parse_http_range_header(raw: &str) -> Result<PdfRangeRequest, CoreError> {
    let trimmed = raw.trim();
    if !trimmed
        .as_bytes()
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"bytes="))
    {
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
    read_scoped_pdf_slice_with_full_limit(scope, request_path, range, MAX_PDF_FULL_GET_BYTES)
}

pub(crate) fn read_scoped_pdf_slice_with_full_limit(
    scope: &WorkspaceScope,
    request_path: &str,
    range: PdfRangeRequest,
    max_full_get_bytes: u64,
) -> Result<ScopedPdfSlice, CoreError> {
    let hex_token = request_path.trim_matches('/');
    if hex_token.is_empty() || hex_token.contains('/') {
        return Err(CoreError::InvalidPath(
            "Malformed PDF resource path".to_string(),
        ));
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

    crate::workspace::reject_symlink_components_under(&canonical_root, rel_path)?;

    let candidate = canonical_root.join(rel_path);
    if !candidate.exists() {
        return Err(CoreError::NotFound(normalize_display_path(&candidate)));
    }

    let canonical_pdf = fs::canonicalize(&candidate)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .map_err(CoreError::Io)?;

    if !canonical_pdf.is_file() {
        return Err(CoreError::InvalidPath(normalize_display_path(
            &canonical_pdf,
        )));
    }
    if !scope.allows_document(&canonical_pdf) || !is_pdf_file(&canonical_pdf) {
        return Err(CoreError::OutOfScope(normalize_display_path(
            &canonical_pdf,
        )));
    }

    let mut file = crate::workspace::open_verified_canonical_file(&canonical_pdf)?;
    let total_size = file.metadata()?.len();
    if total_size > MAX_PDF_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(&canonical_pdf),
            size_bytes: total_size,
            limit_bytes: MAX_PDF_BYTES,
        });
    }

    ensure_pdf_magic(&mut file)?;

    match range {
        PdfRangeRequest::Head => Ok(ScopedPdfSlice {
            bytes: Vec::new(),
            total_size,
            range: None,
        }),
        PdfRangeRequest::Full => {
            if total_size > max_full_get_bytes {
                return Err(CoreError::FileTooLarge {
                    path: normalize_display_path(&canonical_pdf),
                    size_bytes: total_size,
                    limit_bytes: max_full_get_bytes,
                });
            }
            file.seek(SeekFrom::Start(0))?;
            let mut bytes = Vec::with_capacity(usize::try_from(total_size).unwrap_or(0));
            file.take(max_full_get_bytes.saturating_add(1))
                .read_to_end(&mut bytes)?;
            if (bytes.len() as u64) > max_full_get_bytes {
                return Err(CoreError::FileTooLarge {
                    path: normalize_display_path(&canonical_pdf),
                    size_bytes: bytes.len() as u64,
                    limit_bytes: max_full_get_bytes,
                });
            }
            Ok(ScopedPdfSlice {
                total_size: bytes.len() as u64,
                bytes,
                range: None,
            })
        }
        PdfRangeRequest::ByteRange { start, end } => {
            if let Some(e) = end {
                if e < start {
                    return Err(CoreError::InvalidRange { total_size });
                }
            }
            if total_size == 0 || start >= total_size {
                return Err(CoreError::InvalidRange { total_size });
            }
            let max_end = total_size - 1;
            let cap_end = start.saturating_add(MAX_PDF_RANGE_BYTES - 1);
            let actual_end = end.unwrap_or(max_end).min(max_end).min(cap_end);
            let slice_len = actual_end
                .checked_sub(start)
                .and_then(|d| d.checked_add(1))
                .and_then(|len| usize::try_from(len).ok())
                .ok_or(CoreError::InvalidRange { total_size })?;

            file.seek(SeekFrom::Start(start))?;
            let mut bytes = Vec::with_capacity(slice_len);
            file.take(slice_len as u64).read_to_end(&mut bytes)?;
            if bytes.is_empty() {
                return Err(CoreError::InvalidRange { total_size });
            }
            let served_end = start + (bytes.len() as u64) - 1;
            Ok(ScopedPdfSlice {
                bytes,
                total_size,
                range: Some((start, served_end)),
            })
        }
        PdfRangeRequest::SuffixRange(suffix) => {
            if suffix == 0 || total_size == 0 {
                return Err(CoreError::InvalidRange { total_size });
            }
            let start = total_size.saturating_sub(suffix);
            let max_end = total_size - 1;
            let actual_end = max_end.min(start.saturating_add(MAX_PDF_RANGE_BYTES - 1));
            let slice_len = actual_end
                .checked_sub(start)
                .and_then(|d| d.checked_add(1))
                .and_then(|len| usize::try_from(len).ok())
                .ok_or(CoreError::InvalidRange { total_size })?;

            file.seek(SeekFrom::Start(start))?;
            let mut bytes = Vec::with_capacity(slice_len);
            file.take(slice_len as u64).read_to_end(&mut bytes)?;
            if bytes.is_empty() {
                return Err(CoreError::InvalidRange { total_size });
            }
            let served_end = start + (bytes.len() as u64) - 1;
            Ok(ScopedPdfSlice {
                bytes,
                total_size,
                range: Some((start, served_end)),
            })
        }
    }
}

fn ensure_pdf_magic(file: &mut fs::File) -> Result<(), CoreError> {
    let mut header = [0u8; 1024];
    let mut total_read = 0usize;
    while total_read < header.len() {
        match file.read(&mut header[total_read..]) {
            Ok(0) => break,
            Ok(n) => total_read += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(CoreError::Io(err)),
        }
    }
    let has_magic = header[..total_read].windows(5).any(|w| w == b"%PDF-");
    if !has_magic {
        return Err(CoreError::Render(
            "Invalid PDF file (missing %PDF- signature)".to_string(),
        ));
    }
    Ok(())
}

fn is_windows_reserved_name(stem: &str) -> bool {
    let cleaned = stem.trim_end_matches([' ', '.']);
    let upper = cleaned.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return true;
    }
    if let Some(rest) = upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"))
    {
        let mut chars = rest.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            return ch.is_ascii_digit() || matches!(ch, '¹' | '²' | '³');
        }
    }
    false
}

fn validate_pdf_export_file_name(file_name: &str) -> Result<(), CoreError> {
    if file_name.is_empty()
        || file_name.trim().is_empty()
        || file_name == "."
        || file_name == ".."
        || file_name.starts_with(' ')
        || file_name.ends_with('.')
        || file_name.ends_with(' ')
        || file_name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
    {
        return Err(CoreError::InvalidPath(format!(
            "Invalid PDF export file name: {file_name}"
        )));
    }
    let stem = file_name
        .split_once('.')
        .map(|(s, _)| s)
        .unwrap_or(file_name)
        .trim_end_matches([' ', '.']);
    if stem.is_empty() || is_windows_reserved_name(stem) {
        return Err(CoreError::InvalidPath(format!(
            "Reserved PDF export file name: {file_name}"
        )));
    }
    if !is_pdf_file(Path::new(file_name)) {
        return Err(CoreError::InvalidPath(format!(
            "Export file must use a .pdf extension: {file_name}"
        )));
    }
    Ok(())
}

/// Validate an absolute destination path for native PDF export without creating directories.
/// Rejects relative paths, UNC paths, symlink ancestors/leaves, directories, reserved Windows
/// names, non-UTF-8 filenames, and non-`.pdf` extensions.
pub fn validate_pdf_export_path(dest: &Path) -> Result<PathBuf, CoreError> {
    if is_unc_path(dest) {
        return Err(CoreError::OutOfScope(normalize_display_path(dest)));
    }
    if !dest.is_absolute() {
        return Err(CoreError::InvalidPath(
            "PDF export path must be absolute".to_string(),
        ));
    }

    let file_name_os = dest
        .file_name()
        .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(dest)))?;
    let file_name = file_name_os.to_str().ok_or_else(|| {
        CoreError::InvalidPath("PDF export file name is not valid UTF-8".to_string())
    })?;
    validate_pdf_export_file_name(file_name)?;

    let raw_parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(dest)))?;
    if is_unc_path(raw_parent) {
        return Err(CoreError::OutOfScope(normalize_display_path(raw_parent)));
    }
    if dest.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(CoreError::OutOfScope(normalize_display_path(dest)));
    }

    // Reject any existing symlink along ancestor prefixes before touching the destination or canonicalizing.
    let mut prefix = PathBuf::new();
    for comp in raw_parent.components() {
        prefix.push(comp);
        if matches!(comp, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        match fs::symlink_metadata(&prefix) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(CoreError::OutOfScope(normalize_display_path(&prefix)));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(CoreError::NotFound(normalize_display_path(&prefix)));
            }
            Err(err) => return Err(CoreError::Io(err)),
        }
    }

    let canon_parent = canonicalize_local_path(raw_parent)?;
    if !canon_parent.is_dir() {
        return Err(CoreError::InvalidPath(normalize_display_path(
            &canon_parent,
        )));
    }

    let safe_dest = canon_parent.join(file_name);
    match fs::symlink_metadata(&safe_dest) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || meta.is_dir() {
                return Err(CoreError::InvalidPath(
                    "Refusing to overwrite a symbolic link or directory".to_string(),
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(CoreError::Io(err)),
    }

    Ok(safe_dest)
}

/// Atomic staging handle for native PDF exports.
/// WebView2 writes directly to `temp_path()` while the OS handle is closed; `commit()` verifies
/// non-symlink file type, size, and `%PDF-` signature before atomically replacing `final_path()`.
pub struct PdfExportStage {
    temp_path: tempfile::TempPath,
    final_path: PathBuf,
}

impl PdfExportStage {
    pub fn prepare(dest: &Path) -> Result<Self, CoreError> {
        let safe_dest = validate_pdf_export_path(dest)?;
        let parent = safe_dest
            .parent()
            .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(&safe_dest)))?;
        let temp_file = tempfile::Builder::new()
            .prefix(".reed-pdf-")
            .suffix(".tmp.pdf")
            .tempfile_in(parent)?;
        Ok(Self {
            temp_path: temp_file.into_temp_path(),
            final_path: safe_dest,
        })
    }

    pub fn temp_path(&self) -> &Path {
        &self.temp_path
    }

    pub fn final_path(&self) -> &Path {
        &self.final_path
    }

    pub fn commit(self) -> Result<PathBuf, CoreError> {
        let sym_meta = fs::symlink_metadata(&self.temp_path)?;
        if sym_meta.file_type().is_symlink() || !sym_meta.is_file() {
            return Err(CoreError::InvalidPath(
                "Refusing to commit a non-regular or symlinked temporary PDF file".to_string(),
            ));
        }
        let size_bytes = sym_meta.len();
        if size_bytes == 0 {
            return Err(CoreError::Render("Generated PDF file is empty".to_string()));
        }
        if size_bytes > MAX_PDF_BYTES {
            return Err(CoreError::FileTooLarge {
                path: normalize_display_path(&self.final_path),
                size_bytes,
                limit_bytes: MAX_PDF_BYTES,
            });
        }

        let mut open_opts = fs::OpenOptions::new();
        open_opts.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open_opts.custom_flags(libc_o_nofollow());
        }
        let mut file = open_opts.open(&self.temp_path)?;
        ensure_pdf_magic(&mut file)?;
        let _ = file.sync_all();
        drop(file);

        // Final parent & leaf checks right before atomic replace to narrow TOCTOU window.
        if let Some(parent) = self.final_path.parent() {
            let parent_meta = fs::symlink_metadata(parent)?;
            if parent_meta.file_type().is_symlink() || !parent_meta.is_dir() {
                return Err(CoreError::OutOfScope(normalize_display_path(parent)));
            }
        }
        match fs::symlink_metadata(&self.final_path) {
            Ok(dest_meta) => {
                if dest_meta.file_type().is_symlink() || dest_meta.is_dir() {
                    return Err(CoreError::InvalidPath(
                        "Refusing to overwrite a symbolic link or directory".to_string(),
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(CoreError::Io(err)),
        }

        // First try a no-clobber persist so a brand-new export has no overwrite TOCTOU window.
        match self.temp_path.persist_noclobber(&self.final_path) {
            Ok(_) => {}
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                // Only fall back to replacing an existing destination after re-verifying the
                // parent and leaf right before the persist call.
                if let Some(parent) = self.final_path.parent() {
                    let parent_meta = fs::symlink_metadata(parent)?;
                    if parent_meta.file_type().is_symlink() || !parent_meta.is_dir() {
                        return Err(CoreError::OutOfScope(normalize_display_path(parent)));
                    }
                }
                match fs::symlink_metadata(&self.final_path) {
                    Ok(dest_meta) => {
                        if dest_meta.file_type().is_symlink() || dest_meta.is_dir() {
                            return Err(CoreError::InvalidPath(
                                "Refusing to overwrite a symbolic link or directory".to_string(),
                            ));
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => return Err(CoreError::Io(err)),
                }
                e.path
                    .persist(&self.final_path)
                    .map_err(|err| CoreError::Io(err.error))?;
            }
            Err(err) => return Err(CoreError::Io(err.error)),
        }
        #[cfg(unix)]
        if let Some(parent) = self.final_path.parent() {
            if let Ok(dir) = fs::File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(self.final_path)
    }
}

#[cfg(unix)]
const fn libc_o_nofollow() -> i32 {
    // Architecture-specific O_NOFOLLOW constants on Unix/Android (avoid extra `libc` dependency).
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        0x0100
    }
    #[cfg(all(
        not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )),
        any(target_arch = "arm", target_arch = "aarch64")
    ))]
    {
        0x8000
    }
    #[cfg(all(
        not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )),
        any(target_arch = "powerpc", target_arch = "powerpc64")
    ))]
    {
        0x10000
    }
    #[cfg(all(
        not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )),
        not(any(
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "powerpc",
            target_arch = "powerpc64"
        ))
    ))]
    {
        0x20000
    }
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
        assert!(read_scoped_pdf_slice(
            &single_scope,
            &format!("/{guide_hex}"),
            PdfRangeRequest::Head
        )
        .is_ok());
        assert!(matches!(
            read_scoped_pdf_slice(
                &single_scope,
                &format!("/{other_hex}"),
                PdfRangeRequest::Head
            ),
            Err(CoreError::OutOfScope(_))
        ));
    }

    #[test]
    fn range_header_rejects_multibyte_utf8_without_panicking_and_rejects_inverted_byte_range() {
        assert!(parse_http_range_header("a中文=0-1").is_err());
        assert!(parse_http_range_header("aééé").is_err());

        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let pdf_path = docs.join("doc.pdf");
        fs::write(&pdf_path, b"%PDF-1.4\n0123456789\n%%EOF\n").unwrap();

        let scope = WorkspaceScope::Folder {
            root: PathBuf::from(normalize_display_path(&fs::canonicalize(&docs).unwrap())),
        };
        let doc_hex = hex_encode(b"doc.pdf");

        assert!(matches!(
            read_scoped_pdf_slice(
                &scope,
                &format!("/{doc_hex}"),
                PdfRangeRequest::ByteRange {
                    start: 10,
                    end: Some(5)
                }
            ),
            Err(CoreError::InvalidRange { .. })
        ));

        assert!(matches!(
            read_scoped_pdf_slice_with_full_limit(
                &scope,
                &format!("/{doc_hex}"),
                PdfRangeRequest::Full,
                8
            ),
            Err(CoreError::FileTooLarge { .. })
        ));
    }

    #[test]
    fn validate_pdf_export_path_enforces_extension_reserved_names_and_existing_parent() {
        let temp = TempDir::new().unwrap();
        let valid = temp.path().join("book.pdf");
        assert!(validate_pdf_export_path(&valid).is_ok());

        let upper_ext = temp.path().join("BOOK.PDF");
        assert!(validate_pdf_export_path(&upper_ext).is_ok());

        assert!(matches!(
            validate_pdf_export_path(&temp.path().join("notes.md")),
            Err(CoreError::InvalidPath(_))
        ));
        assert!(matches!(
            validate_pdf_export_path(&temp.path().join("CON.pdf")),
            Err(CoreError::InvalidPath(_))
        ));
        assert!(matches!(
            validate_pdf_export_path(&temp.path().join("NUL.a.pdf")),
            Err(CoreError::InvalidPath(_))
        ));
        assert!(matches!(
            validate_pdf_export_path(&temp.path().join("CON .pdf")),
            Err(CoreError::InvalidPath(_))
        ));
        assert!(matches!(
            validate_pdf_export_path(&temp.path().join("COM0.pdf")),
            Err(CoreError::InvalidPath(_))
        ));
        assert!(matches!(
            validate_pdf_export_path(&temp.path().join("LPT0.pdf")),
            Err(CoreError::InvalidPath(_))
        ));
        assert!(matches!(
            validate_pdf_export_path(&temp.path().join("CONIN$.pdf")),
            Err(CoreError::InvalidPath(_))
        ));
        assert!(matches!(
            validate_pdf_export_path(&temp.path().join("report.pdf:stream")),
            Err(CoreError::InvalidPath(_))
        ));
        assert!(matches!(
            validate_pdf_export_path(&temp.path().join("bad..pdf ")),
            Err(CoreError::InvalidPath(_))
        ));
        assert!(matches!(
            validate_pdf_export_path(Path::new("relative.pdf")),
            Err(CoreError::InvalidPath(_))
        ));
        assert!(matches!(
            validate_pdf_export_path(Path::new(r"\\server\share\out.pdf")),
            Err(CoreError::OutOfScope(_))
        ));

        let dir_target = temp.path().join("folder.pdf");
        fs::create_dir(&dir_target).unwrap();
        assert!(matches!(
            validate_pdf_export_path(&dir_target),
            Err(CoreError::InvalidPath(_))
        ));

        let missing_parent = temp.path().join("does-not-exist").join("out.pdf");
        assert!(validate_pdf_export_path(&missing_parent).is_err());

        let parent_dir_traversal = temp
            .path()
            .join("does-not-exist")
            .join("..")
            .join("out.pdf");
        assert!(matches!(
            validate_pdf_export_path(&parent_dir_traversal),
            Err(CoreError::OutOfScope(_))
        ));
    }

    #[test]
    fn pdf_export_stage_commits_valid_pdf_and_cleans_up_invalid_or_dropped_temp() {
        let temp = TempDir::new().unwrap();
        let dest = temp.path().join("export.pdf");

        // Dropping uncommitted stage removes temp file and never creates final file.
        let temp_dropped_path = {
            let stage = PdfExportStage::prepare(&dest).unwrap();
            let p = stage.temp_path().to_path_buf();
            assert!(p.exists());
            p
        };
        assert!(!temp_dropped_path.exists());
        assert!(!dest.exists());

        // Valid commit writes PDF atomically.
        let stage = PdfExportStage::prepare(&dest).unwrap();
        fs::write(stage.temp_path(), b"%PDF-1.7\n%hello\n%%EOF\n").unwrap();
        let committed = stage.commit().unwrap();
        assert_eq!(committed, validate_pdf_export_path(&dest).unwrap());
        assert_eq!(fs::read(&dest).unwrap(), b"%PDF-1.7\n%hello\n%%EOF\n");

        // Invalid magic fails commit, leaves existing destination untouched, and removes temp file.
        let bad_stage = PdfExportStage::prepare(&dest).unwrap();
        let bad_tmp = bad_stage.temp_path().to_path_buf();
        fs::write(&bad_tmp, b"NOT A PDF").unwrap();
        assert!(matches!(bad_stage.commit(), Err(CoreError::Render(_))));
        assert!(!bad_tmp.exists());
        assert_eq!(fs::read(&dest).unwrap(), b"%PDF-1.7\n%hello\n%%EOF\n");

        // Empty temp file fails commit and leaves destination intact.
        let empty_stage = PdfExportStage::prepare(&dest).unwrap();
        let empty_tmp = empty_stage.temp_path().to_path_buf();
        assert!(matches!(empty_stage.commit(), Err(CoreError::Render(_))));
        assert!(!empty_tmp.exists());
        assert_eq!(fs::read(&dest).unwrap(), b"%PDF-1.7\n%hello\n%%EOF\n");
    }

    #[test]
    fn pdf_export_stage_overwrites_existing_regular_file_and_rejects_directory_or_symlink() {
        let temp = TempDir::new().unwrap();
        let dest = temp.path().join("overwrite.pdf");
        fs::write(&dest, b"%PDF-1.4\n%old\n%%EOF\n").unwrap();

        // Existing regular-file destination is still replaced by a valid export.
        let stage = PdfExportStage::prepare(&dest).unwrap();
        fs::write(stage.temp_path(), b"%PDF-1.7\n%new\n%%EOF\n").unwrap();
        assert_eq!(
            stage.commit().unwrap(),
            validate_pdf_export_path(&dest).unwrap()
        );
        assert_eq!(fs::read(&dest).unwrap(), b"%PDF-1.7\n%new\n%%EOF\n");

        // A directory that appears at the destination after prepare is rejected at commit.
        let dir_dest = temp.path().join("folder.pdf");
        let dir_stage = PdfExportStage::prepare(&dir_dest).unwrap();
        fs::write(dir_stage.temp_path(), b"%PDF-1.7\n%dir\n%%EOF\n").unwrap();
        fs::create_dir(&dir_dest).unwrap();
        assert!(matches!(dir_stage.commit(), Err(CoreError::InvalidPath(_))));
        assert!(dir_dest.is_dir());
        assert!(!fs::symlink_metadata(&dir_dest).unwrap().is_file());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let target = temp.path().join("real-target.pdf");
            fs::write(&target, b"%PDF-1.4\n%target\n%%EOF\n").unwrap();
            let link_dest = temp.path().join("link.pdf");
            let link_stage = PdfExportStage::prepare(&link_dest).unwrap();
            fs::write(link_stage.temp_path(), b"%PDF-1.7\n%link\n%%EOF\n").unwrap();
            symlink(&target, &link_dest).unwrap();
            assert!(matches!(
                link_stage.commit(),
                Err(CoreError::InvalidPath(_))
            ));
            assert!(fs::symlink_metadata(&link_dest)
                .unwrap()
                .file_type()
                .is_symlink());
            assert_eq!(fs::read(&target).unwrap(), b"%PDF-1.4\n%target\n%%EOF\n");
        }
    }

    #[test]
    fn parses_pdf_page_ranges_with_dedupe_and_bounds() {
        assert_eq!(
            parse_pdf_page_ranges("1-3, 5, 2-4，8", 10).unwrap(),
            vec![1, 2, 3, 5, 4, 8]
        );
        assert_eq!(parse_pdf_page_ranges("2～3; 6", 6).unwrap(), vec![2, 3, 6]);
        assert!(parse_pdf_page_ranges("", 10).is_err());
        assert!(parse_pdf_page_ranges("0", 10).is_err());
        assert!(parse_pdf_page_ranges("11", 10).is_err());
        assert!(parse_pdf_page_ranges("5-2", 10).is_err());
        assert!(parse_pdf_page_ranges("1-51", 100).is_err());
        assert!(parse_pdf_page_ranges("abc", 10).is_err());
    }

    #[test]
    fn builds_valid_pdf_from_jpeg_pages_with_exact_xref_offsets() {
        // Minimal valid JPEG SOI + SOF0 (width=2, height=1) + EOI
        let mini_jpeg: Vec<u8> = vec![
            0xFF, 0xD8, // SOI
            0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x01, 0x00, 0x02, 0x03, 0x01, 0x11, 0x00, 0x02,
            0x11, 0x00, 0x03, 0x11, 0x00, // SOF0
            0xFF, 0xD9, // EOI
        ];
        assert_eq!(parse_jpeg_dimensions(&mini_jpeg).unwrap(), (2, 1));
        assert!(parse_jpeg_dimensions(b"not-a-jpeg").is_err());

        let pdf = build_pdf_from_jpeg_pages(&[
            PdfRasterPage {
                width_pt: 595.28,
                height_pt: 841.89,
                jpeg_bytes: mini_jpeg.clone(),
            },
            PdfRasterPage {
                width_pt: 612.0,
                height_pt: 792.0,
                jpeg_bytes: mini_jpeg,
            },
        ])
        .unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Count 2"));
        assert!(text.contains("/Width 2 /Height 1"));

        // Verify every object offset in xref points to `<id> 0 obj`
        let xref_pos = text.rfind("xref\n").unwrap();
        let xref_lines: Vec<&str> = text[xref_pos..].lines().collect();
        for (obj_id, line) in xref_lines.iter().skip(3).take(8).enumerate() {
            let offset_str = &line[..10];
            let off: usize = offset_str.parse().unwrap();
            let expected = format!("{} 0 obj", obj_id + 1);
            assert_eq!(
                std::str::from_utf8(&pdf[off..off + expected.len()]).unwrap(),
                expected
            );
        }
    }

    fn build_test_jpeg(
        sof_marker: u8,
        width: u16,
        height: u16,
        components: u8,
        adobe_transform: Option<u8>,
    ) -> Vec<u8> {
        let mut jpeg = vec![0xFF, 0xD8];
        if let Some(transform) = adobe_transform {
            let mut payload = b"Adobe".to_vec();
            payload.extend_from_slice(&[0x00, 0x64]);
            payload.extend_from_slice(&[0x00, 0x00]);
            payload.extend_from_slice(&[0x00, 0x00]);
            payload.push(transform);
            let seg_len = (payload.len() + 2) as u16;
            jpeg.extend_from_slice(&[0xFF, 0xEE]);
            jpeg.extend_from_slice(&seg_len.to_be_bytes());
            jpeg.extend_from_slice(&payload);
        }
        let mut sof = vec![0x08];
        sof.extend_from_slice(&height.to_be_bytes());
        sof.extend_from_slice(&width.to_be_bytes());
        sof.push(components);
        for c in 0..components {
            sof.extend_from_slice(&[c + 1, 0x11, 0x00]);
        }
        let seg_len = (sof.len() + 2) as u16;
        jpeg.extend_from_slice(&[0xFF, sof_marker]);
        jpeg.extend_from_slice(&seg_len.to_be_bytes());
        jpeg.extend_from_slice(&sof);
        jpeg.extend_from_slice(&[0xFF, 0xD9]);
        jpeg
    }

    fn raster_page(jpeg_bytes: Vec<u8>) -> PdfRasterPage {
        PdfRasterPage {
            width_pt: 100.0,
            height_pt: 50.0,
            jpeg_bytes,
        }
    }

    #[test]
    fn jpeg_sof_validation_and_color_spaces_for_gray_rgb_cmyk() {
        // Grayscale SOF0 -> DeviceGray, no Decode array.
        let gray = build_test_jpeg(0xC0, 4, 2, 1, None);
        assert_eq!(parse_jpeg_dimensions(&gray).unwrap(), (4, 2));
        let pdf = build_pdf_from_jpeg_pages(&[raster_page(gray)]).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/ColorSpace /DeviceGray /BitsPerComponent 8"));
        assert!(!text.contains("/DeviceRGB"));
        assert!(!text.contains("/Decode"));

        // RGB SOF1 (extended sequential) / SOF2 (progressive) -> DeviceRGB, no Decode array.
        for marker in [0xC1u8, 0xC2u8] {
            let rgb = build_test_jpeg(marker, 3, 2, 3, None);
            assert_eq!(parse_jpeg_dimensions(&rgb).unwrap(), (3, 2));
            let pdf = build_pdf_from_jpeg_pages(&[raster_page(rgb)]).unwrap();
            let text = String::from_utf8_lossy(&pdf);
            assert!(text.contains("/ColorSpace /DeviceRGB /BitsPerComponent 8"));
            assert!(!text.contains("/Decode"));
            assert!(!text.contains("/DeviceCMYK"));
        }

        // Adobe CMYK (SOF0 + APP14 transform 0) -> DeviceCMYK + inverted Decode array.
        let cmyk = build_test_jpeg(0xC0, 2, 2, 4, Some(0));
        assert_eq!(parse_jpeg_dimensions(&cmyk).unwrap(), (2, 2));
        let pdf = build_pdf_from_jpeg_pages(&[raster_page(cmyk)]).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("/ColorSpace /DeviceCMYK /Decode [1 0 1 0 1 0 1 0] /BitsPerComponent 8")
        );
        assert!(!text.contains("/DeviceRGB"));
        assert!(!text.contains("/DeviceGray"));

        // Non-Adobe CMYK stays DeviceCMYK without forcing inversion.
        let raw_cmyk = build_test_jpeg(0xC1, 2, 2, 4, None);
        let pdf = build_pdf_from_jpeg_pages(&[raster_page(raw_cmyk)]).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/ColorSpace /DeviceCMYK /BitsPerComponent 8"));
        assert!(!text.contains("/Decode"));

        // APP14 after SOF is still honoured (marker walk continues until SOS/EOI).
        let mut late_adobe = build_test_jpeg(0xC0, 2, 2, 4, None);
        let eoi_at = late_adobe.len() - 2;
        let mut app14 = vec![0xFF, 0xEE, 0x00, 0x0E];
        app14.extend_from_slice(b"Adobe");
        app14.extend_from_slice(&[0x00, 0x64, 0x00, 0x00, 0x00, 0x00, 0x00]);
        late_adobe.splice(eoi_at..eoi_at, app14);
        let pdf = build_pdf_from_jpeg_pages(&[raster_page(late_adobe)]).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("/ColorSpace /DeviceCMYK /Decode [1 0 1 0 1 0 1 0] /BitsPerComponent 8")
        );

        // Lossless / hierarchical / arithmetic SOF variants are rejected outright.
        for marker in [0xC3u8, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF] {
            let bad = build_test_jpeg(marker, 2, 2, 3, None);
            assert!(
                parse_jpeg_dimensions(&bad).is_err(),
                "SOF 0x{marker:02X} must be rejected"
            );
            assert!(build_pdf_from_jpeg_pages(&[raster_page(bad)]).is_err());
        }

        // Unsupported component counts are rejected.
        for nf in [0u8, 2, 5] {
            let bad = build_test_jpeg(0xC0, 2, 2, nf, None);
            assert!(
                parse_jpeg_dimensions(&bad).is_err(),
                "Nf={nf} must be rejected"
            );
        }

        // SOF segment length must cover 8 + 3*Nf bytes.
        let mut truncated = build_test_jpeg(0xC0, 2, 2, 3, None);
        truncated[4] = 0;
        truncated[5] = 8;
        truncated.drain(6 + 8..6 + 17);
        assert!(parse_jpeg_dimensions(&truncated).is_err());
        assert!(build_pdf_from_jpeg_pages(&[raster_page(truncated)]).is_err());
    }
}
