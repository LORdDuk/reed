use std::cmp::Ordering;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::Path;

use zip::ZipArchive;

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::epub::book_asset_url;
use crate::error::CoreError;
use crate::extensions::DocumentHookPipeline;
use crate::format::{is_cbz_file, DocumentFormat};
use crate::markdown::{DocumentSectionInfo, DocumentStats, RenderedDocument, TocItem};
use crate::plaintext::escape_html;
use crate::workspace::{
    compute_relative_hex, normalize_display_path, open_verified_canonical_file, ScopedAsset,
};

pub const MAX_CBZ_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_CBZ_ENTRIES: usize = 4_096;
pub const MAX_CBZ_PAGES: usize = 2_000;
pub const CBZ_PAGES_PER_SECTION: usize = 20;
const MAX_CBZ_PAGE_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_CBZ_COVER_PROBE_PAGES: usize = 16;

const RASTER_IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp", "avif"];

fn is_windows_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn normalize_safe_cbz_entry_path(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.chars().any(|c| c.is_control()) {
        return None;
    }
    let replaced = raw.replace('\\', "/");
    if replaced.ends_with('/') {
        return None;
    }
    let trimmed = replaced.trim_start_matches('/');
    if trimmed.is_empty() || is_windows_drive_prefix(trimmed) {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || is_windows_drive_prefix(seg) {
            return None;
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return None;
    }
    if parts[0].eq_ignore_ascii_case("__MACOSX") {
        return None;
    }
    let file_name = *parts.last()?;
    if file_name.eq_ignore_ascii_case(".DS_Store")
        || file_name.eq_ignore_ascii_case("Thumbs.db")
        || file_name.starts_with("._")
    {
        return None;
    }
    Some(parts.join("/"))
}

pub(crate) fn is_cbz_raster_image_name(raw_name: &str) -> bool {
    let Some(norm) = normalize_safe_cbz_entry_path(raw_name) else {
        return false;
    };
    let Some((_, ext)) = norm.rsplit_once('.') else {
        return false;
    };
    RASTER_IMAGE_EXTENSIONS
        .iter()
        .any(|allowed| ext.eq_ignore_ascii_case(allowed))
}

fn sniff_cbz_raster_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some("image/png");
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some("image/jpeg");
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        return Some("image/bmp");
    }
    if bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && (&bytes[8..12] == b"avif" || &bytes[8..12] == b"avis")
    {
        return Some("image/avif");
    }
    None
}

/// Natural ASCII case-insensitive order so `page2.jpg` sorts before `page10.jpg`.
pub(crate) fn compare_natural_ascii_ci(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0usize;
    let mut j = 0usize;

    while i < ab.len() && j < bb.len() {
        let a_digit = ab[i].is_ascii_digit();
        let b_digit = bb[j].is_ascii_digit();
        if a_digit && b_digit {
            let a_start = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let b_start = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let a_run = &ab[a_start..i];
            let b_run = &bb[b_start..j];
            let a_nz = a_run
                .iter()
                .position(|&c| c != b'0')
                .map(|p| &a_run[p..])
                .unwrap_or(&[]);
            let b_nz = b_run
                .iter()
                .position(|&c| c != b'0')
                .map(|p| &b_run[p..])
                .unwrap_or(&[]);
            match a_nz.len().cmp(&b_nz.len()).then_with(|| a_nz.cmp(b_nz)) {
                Ordering::Equal => {
                    // Prefer deterministic ordering between e.g. "01" and "1".
                    if a_run.len() != b_run.len() {
                        return a_run.len().cmp(&b_run.len());
                    }
                }
                non_eq => return non_eq,
            }
        } else {
            let ca = ab[i].to_ascii_lowercase();
            let cb = bb[j].to_ascii_lowercase();
            match ca.cmp(&cb) {
                Ordering::Equal => {
                    i += 1;
                    j += 1;
                }
                non_eq => return non_eq,
            }
        }
    }
    ab.len().cmp(&bb.len()).then_with(|| a.cmp(b))
}

fn collect_sorted_cbz_pages<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    display_path: &str,
) -> Result<Vec<(String, String)>, CoreError> {
    if archive.len() > MAX_CBZ_ENTRIES {
        return Err(CoreError::Render(format!(
            "CBZ 归档条目过多（{}），超过安全上限 {MAX_CBZ_ENTRIES}：{display_path}",
            archive.len()
        )));
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut pages: Vec<(String, String)> = Vec::new();
    for raw_name in archive.file_names() {
        let Some(norm) = normalize_safe_cbz_entry_path(raw_name) else {
            continue;
        };
        if !is_cbz_raster_image_name(&norm) {
            continue;
        }
        let dedup = norm.to_ascii_lowercase();
        if !seen.insert(dedup) {
            continue;
        }
        pages.push((norm, raw_name.to_string()));
    }
    pages.sort_by(|(na, _), (nb, _)| compare_natural_ascii_ci(na, nb));
    pages.truncate(MAX_CBZ_PAGES);
    Ok(pages)
}

fn read_cbz_zip_entry_checked<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    raw_name: &str,
    effective_limit: u64,
    display_path: &str,
) -> Result<ScopedAsset, CoreError> {
    let entry = archive
        .by_name(raw_name)
        .map_err(|_| CoreError::NotFound(format!("{display_path}:{raw_name}")))?;
    if entry.is_dir() {
        return Err(CoreError::OutOfScope(raw_name.to_string()));
    }
    if entry.size() > effective_limit {
        return Err(CoreError::FileTooLarge {
            path: format!("{display_path}:{raw_name}"),
            size_bytes: entry.size(),
            limit_bytes: effective_limit,
        });
    }
    let mut bytes = Vec::with_capacity(entry.size().min(1024 * 1024) as usize);
    entry
        .take(effective_limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > effective_limit {
        return Err(CoreError::FileTooLarge {
            path: format!("{display_path}:{raw_name}"),
            size_bytes: bytes.len() as u64,
            limit_bytes: effective_limit,
        });
    }
    let Some(mime_type) = sniff_cbz_raster_mime(&bytes) else {
        return Err(CoreError::OutOfScope(format!(
            "CBZ 图片内容无效或不是受支持的光栅图片：{raw_name}"
        )));
    };
    Ok(ScopedAsset { bytes, mime_type })
}

/// Parse a `.cbz` comic archive into a paginated HTML document referencing `bookasset:` images.
pub fn parse_cbz_file(
    path: &Path,
    section_index: Option<usize>,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    if !is_cbz_file(path) {
        return Err(CoreError::InvalidPath(format!(
            "Expected a .cbz file: {}",
            normalize_display_path(path)
        )));
    }
    let file = open_verified_canonical_file(path)?;
    parse_cbz_from_file(file, path, section_index, asset_root)
}

pub(crate) fn parse_cbz_from_file(
    file: fs::File,
    path: &Path,
    section_index: Option<usize>,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    let display_path = normalize_display_path(path);
    let size_bytes = file.metadata()?.len();
    if size_bytes > MAX_CBZ_BYTES {
        return Err(CoreError::FileTooLarge {
            path: display_path,
            size_bytes,
            limit_bytes: MAX_CBZ_BYTES,
        });
    }

    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("无法解析 CBZ 漫画归档：{err}")))?;
    let pages = collect_sorted_cbz_pages(&mut archive, &display_path)?;
    if pages.is_empty() {
        return Err(CoreError::Render(
            "CBZ 漫画压缩包内未找到受支持的图片页面。".to_string(),
        ));
    }

    let total_pages = pages.len();
    let total_sections = total_pages.div_ceil(CBZ_PAGES_PER_SECTION);
    let current_section = section_index.unwrap_or(0).min(total_sections - 1);
    let start_idx = current_section * CBZ_PAGES_PER_SECTION;
    let end_idx = (start_idx + CBZ_PAGES_PER_SECTION).min(total_pages);

    let book_hex = compute_relative_hex(path, asset_root);
    let title = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "CBZ 漫画".to_string());
    let file_name = path.file_name().map(|s| s.to_string_lossy().into_owned());

    let mut html = String::with_capacity((end_idx - start_idx) * 240 + 160);
    html.push_str("<div class=\"cbz-reader\">");
    let _ = write!(
        html,
        "<div class=\"cbz-meta\">共 {total_pages} 页 · 当前显示第 {}–{} 页</div>",
        start_idx + 1,
        end_idx
    );

    for (offset, (norm_entry, _raw_name)) in pages[start_idx..end_idx].iter().enumerate() {
        let page_no = start_idx + offset + 1;
        let label = norm_entry.rsplit('/').next().unwrap_or(norm_entry.as_str());
        let escaped_label = escape_html(label);
        let _ = write!(
            html,
            "<figure class=\"cbz-page\" id=\"cbz-page-{page_no}\">"
        );
        if let Some(ref hex) = book_hex {
            let url = book_asset_url(hex, norm_entry);
            let _ = write!(
                html,
                "<img src=\"{}\" alt=\"第 {page_no} 页\" loading=\"lazy\" decoding=\"async\" />",
                escape_html(&url)
            );
        } else {
            let _ = write!(
                html,
                "<div class=\"cbz-page-placeholder\">第 {page_no} 页：{escaped_label}</div>"
            );
        }
        let _ = write!(
            html,
            "<figcaption class=\"cbz-page-caption\">第 {page_no} / {total_pages} 页 · {escaped_label}</figcaption></figure>"
        );
    }
    html.push_str("</div>");

    let mut toc = Vec::new();
    if total_sections > 1 {
        for s in 0..total_sections {
            let s_start = s * CBZ_PAGES_PER_SECTION;
            let s_end = (s_start + CBZ_PAGES_PER_SECTION).min(total_pages);
            toc.push(TocItem {
                id: format!("cbz-page-{}", s_start + 1),
                level: 1,
                title: format!("第 {}–{} 页", s_start + 1, s_end),
                line: s_start + 1,
                section_index: Some(s),
            });
        }
    } else {
        for page_no in 1..=total_pages {
            toc.push(TocItem {
                id: format!("cbz-page-{page_no}"),
                level: 1,
                title: format!("第 {page_no} 页"),
                line: page_no,
                section_index: Some(0),
            });
        }
    }

    let section_title = if total_sections > 1 {
        format!("第 {}–{} 页", start_idx + 1, end_idx)
    } else {
        format!("全部 {total_pages} 页")
    };

    let mut doc = RenderedDocument {
        path: Some(display_path),
        file_name,
        title,
        format: DocumentFormat::Cbz,
        encoding: None,
        dialect: DialectInfo {
            id: "cbz".to_string(),
            name: "CBZ 漫画".to_string(),
            raw_html_policy: RawHtmlPolicy::Omit,
            extensions: vec!["cbz".to_string()],
        },
        html,
        toc,
        stats: DocumentStats {
            lines: total_pages,
            words: 0,
            chars: 0,
            cjk_chars: 0,
            latin_words: 0,
            reading_minutes: (total_pages / 4).max(1),
        },
        section: Some(DocumentSectionInfo {
            section_ids: Vec::new(),
            index: current_section,
            total: total_sections,
            title: section_title,
            has_prev: current_section > 0,
            has_next: current_section + 1 < total_sections,
        }),
        resource_url: None,
        file_size_bytes: Some(size_bytes),
        front_matter: None,
    };
    DocumentHookPipeline::with_default_hooks().run(&mut doc)?;
    Ok(doc)
}

pub(crate) fn read_cbz_archive_asset_with_limit(
    canonical_book: &Path,
    normalized_entry: &str,
    max_bytes: u64,
) -> Result<ScopedAsset, CoreError> {
    let display_path = normalize_display_path(canonical_book);
    let Some(safe_entry) = normalize_safe_cbz_entry_path(normalized_entry) else {
        return Err(CoreError::OutOfScope(normalized_entry.to_string()));
    };
    if !is_cbz_raster_image_name(&safe_entry) {
        return Err(CoreError::OutOfScope(format!(
            "Unsupported or disallowed CBZ asset extension: {safe_entry}"
        )));
    }
    let file = open_verified_canonical_file(canonical_book)?;
    let archive_size = file.metadata()?.len();
    if archive_size > MAX_CBZ_BYTES {
        return Err(CoreError::FileTooLarge {
            path: display_path,
            size_bytes: archive_size,
            limit_bytes: MAX_CBZ_BYTES,
        });
    }
    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("无法打开 CBZ 漫画归档：{err}")))?;
    if archive.len() > MAX_CBZ_ENTRIES {
        return Err(CoreError::OutOfScope(format!(
            "CBZ archive exceeds entry limit: {display_path}"
        )));
    }
    let mut ci_match: Option<String> = None;
    let mut exact_match: Option<String> = None;
    for raw_name in archive.file_names() {
        let Some(norm) = normalize_safe_cbz_entry_path(raw_name) else {
            continue;
        };
        if norm == safe_entry {
            exact_match = Some(raw_name.to_string());
            break;
        }
        if ci_match.is_none() && norm.eq_ignore_ascii_case(&safe_entry) {
            ci_match = Some(raw_name.to_string());
        }
    }
    let Some(raw_name) = exact_match.or(ci_match) else {
        return Err(CoreError::NotFound(format!("{display_path}:{safe_entry}")));
    };
    let effective_limit = max_bytes.min(MAX_CBZ_PAGE_IMAGE_BYTES);
    read_cbz_zip_entry_checked(&mut archive, &raw_name, effective_limit, &display_path)
}

/// Extract the first valid raster image page from a `.cbz` archive as its shelf cover.
pub fn extract_cbz_cover_image(
    cbz_path: &Path,
    max_bytes: u64,
) -> Result<Option<ScopedAsset>, CoreError> {
    if !is_cbz_file(cbz_path) {
        return Ok(None);
    }
    let display_path = normalize_display_path(cbz_path);
    let file = open_verified_canonical_file(cbz_path)?;
    let size_bytes = file.metadata()?.len();
    if size_bytes > MAX_CBZ_BYTES {
        return Err(CoreError::FileTooLarge {
            path: display_path,
            size_bytes,
            limit_bytes: MAX_CBZ_BYTES,
        });
    }
    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("无法解析 CBZ 漫画归档：{err}")))?;
    let pages = collect_sorted_cbz_pages(&mut archive, &display_path)?;
    let effective_limit = max_bytes.min(MAX_CBZ_PAGE_IMAGE_BYTES);
    for (_, raw_name) in pages.into_iter().take(MAX_CBZ_COVER_PROBE_PAGES) {
        if let Ok(asset) =
            read_cbz_zip_entry_checked(&mut archive, &raw_name, effective_limit, &display_path)
        {
            return Ok(Some(asset));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epub::read_scoped_book_asset_with_limit;
    use crate::workspace::{canonical_display_path, open_target, WorkspaceScope};
    use std::io::Write;
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn sample_png(extra: u8) -> Vec<u8> {
        vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, extra,
        ]
    }

    fn write_cbz(path: &Path, entries: &[(&str, &[u8])]) {
        let file = fs::File::create(path).unwrap();
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default();
        for (name, bytes) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn natural_sorting_filters_unsafe_entries_and_paginates() {
        let temp = TempDir::new().unwrap();
        let cbz = temp.path().join("manga.cbz");
        let p1 = sample_png(1);
        let p2 = sample_png(2);
        let p10 = sample_png(10);
        let mut entries: Vec<(String, Vec<u8>)> = vec![
            ("page10.png".to_string(), p10.clone()),
            ("page2.png".to_string(), p2.clone()),
            ("page1.png".to_string(), p1.clone()),
            ("__MACOSX/._page1.png".to_string(), p1.clone()),
            ("evil.svg".to_string(), b"<svg/>".to_vec()),
            ("../escape.png".to_string(), p1.clone()),
        ];
        for n in 3..=25 {
            if n == 10 {
                continue;
            }
            entries.push((format!("page{n}.png"), sample_png(n as u8)));
        }
        let borrowed: Vec<(&str, &[u8])> = entries
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        write_cbz(&cbz, &borrowed);
        let cbz = canonical_display_path(&cbz);

        let snap = open_target(temp.path()).unwrap();
        let scope = WorkspaceScope::from_snapshot(&snap).unwrap();

        let sec0 = parse_cbz_file(&cbz, Some(0), Some(scope.asset_root())).unwrap();
        assert_eq!(sec0.format, DocumentFormat::Cbz);
        assert_eq!(sec0.stats.lines, 25);
        assert_eq!(sec0.section.as_ref().unwrap().total, 2);
        assert!(sec0.section.as_ref().unwrap().has_next);
        assert_eq!(sec0.toc.len(), 2);
        let pos1 = sec0.html.find("page1.png").unwrap();
        let pos2 = sec0.html.find("page2.png").unwrap();
        let pos10 = sec0.html.find("page10.png").unwrap();
        assert!(pos1 < pos2 && pos2 < pos10);
        assert!(!sec0.html.contains("evil.svg"));
        assert!(!sec0.html.contains("__MACOSX"));
        assert!(!sec0.html.contains("escape.png"));

        let sec1 = parse_cbz_file(&cbz, Some(1), Some(scope.asset_root())).unwrap();
        assert_eq!(sec1.section.as_ref().unwrap().index, 1);
        assert!(!sec1.section.as_ref().unwrap().has_next);
        assert!(sec1.html.contains("page25.png"));
    }

    #[test]
    fn bookasset_serves_valid_images_and_rejects_disguised_svg_and_traversal() {
        let temp = TempDir::new().unwrap();
        let cbz = temp.path().join("vol1.cbz");
        let valid_png = sample_png(7);
        let fake_png = b"<svg xmlns='http://www.w3.org/2000/svg'></svg>";
        write_cbz(
            &cbz,
            &[("01.png", &valid_png), ("02_fake.png", fake_png.as_slice())],
        );
        let cbz = canonical_display_path(&cbz);

        let snap = open_target(temp.path()).unwrap();
        let scope = WorkspaceScope::from_snapshot(&snap).unwrap();
        let hex = compute_relative_hex(&cbz, Some(scope.asset_root())).unwrap();

        let ok = read_scoped_book_asset_with_limit(&scope, &format!("{hex}/01.png"), 1024).unwrap();
        assert_eq!(ok.mime_type, "image/png");
        assert_eq!(ok.bytes, valid_png);

        assert!(
            read_scoped_book_asset_with_limit(&scope, &format!("{hex}/02_fake.png"), 1024).is_err()
        );
        assert!(
            read_scoped_book_asset_with_limit(&scope, &format!("{hex}/../vol1.cbz"), 1024).is_err()
        );
    }

    #[test]
    fn extract_cbz_cover_image_skips_invalid_and_oversized_entries() {
        let temp = TempDir::new().unwrap();
        let cbz = temp.path().join("cover.cbz");
        let mut oversized = sample_png(1);
        oversized.resize(512, 0xAA);
        let valid_cover = sample_png(9);
        write_cbz(
            &cbz,
            &[
                ("01_fake.png", b"not-an-image"),
                ("02_huge.png", &oversized),
                ("03_ok.png", &valid_cover),
            ],
        );
        let cbz = canonical_display_path(&cbz);

        let cover = extract_cbz_cover_image(&cbz, 128)
            .unwrap()
            .expect("should find valid cover");
        assert_eq!(cover.mime_type, "image/png");
        assert_eq!(cover.bytes, valid_cover);
    }
}
