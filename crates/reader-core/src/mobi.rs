use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use ammonia::{Builder, UrlRelative};

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::epub::book_asset_url;
use crate::error::CoreError;
use crate::extensions::DocumentHookPipeline;
use crate::format::{is_azw3_file, is_mobi_file, DocumentFormat};
use crate::html::{inject_heading_anchors_and_toc, strip_html_to_plain_text};
use crate::markdown::{compute_stats, DocumentSectionInfo, RenderedDocument, TocItem};
use crate::plaintext::{decode_text_bytes, escape_html};
use crate::workspace::{
    compute_relative_hex, contains_control_or_url_ws, has_url_scheme, is_internal_protocol_url,
    is_protocol_relative_or_backslash_url, normalize_display_path, ScopedAsset,
};

pub const MAX_MOBI_BYTES: u64 = 80 * 1024 * 1024;
pub(crate) const MAX_MOBI_SEARCH_BYTES: u64 = 24 * 1024 * 1024;
pub const MAX_MOBI_TEXT_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const MAX_MOBI_SEARCH_TEXT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_MOBI_RECORDS: usize = 65_535;
const MAX_HEADER_RECORD_BYTES: u64 = 4 * 1024 * 1024;
const MAX_HUFF_RECORD_BYTES: u64 = 4 * 1024 * 1024;
const MAX_HUFF_TOTAL_CDIC_BYTES: usize = 16 * 1024 * 1024;
const MAX_HUFF_PHRASES: usize = 262_144;
const MAX_HUFF_DECODE_DEPTH: usize = 32;
const MAX_HUFF_RECORDS: u32 = 256;
const MOBI_SECTION_THRESHOLD_BYTES: usize = 96 * 1024;
const MOBI_CHUNK_TARGET_BYTES: usize = 64 * 1024;
const IMAGE_SNIFF_PREFIX_BYTES: u64 = 32;
const DRM_PROTECTED_ERR: &str =
    "该 MOBI/AZW3 电子书受 DRM 加密保护，留白仅支持阅读无 DRM 保护的本地电子书。";

#[derive(Debug, Clone)]
pub(crate) struct MobiSearchSection {
    pub section_index: usize,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone)]
struct PalmDbInfo {
    db_name: String,
    records: Vec<(u64, u64)>, // (offset, length)
}

#[derive(Debug, Clone, Default)]
struct ExthMetadata {
    authors: Vec<String>,
    title: Option<String>,
    cover_offset: Option<u32>,
    thumbnail_offset: Option<u32>,
    kf8_boundary: Option<u32>,
}

#[derive(Debug, Clone)]
struct MobiHeaderInfo {
    compression: u16,
    text_length: u32,
    text_record_count: u16,
    encryption: u16,
    file_version: u32,
    text_encoding: u32,
    full_name: Option<String>,
    first_image_index: u32,
    huff_record_offset: u32,
    huff_record_count: u32,
    fdst_index: Option<u32>,
    extra_record_data_flags: u32,
    exth: ExthMetadata,
}

#[derive(Debug, Clone)]
struct ResolvedBookHeader {
    db_name: String,
    base_record: usize,
    active: MobiHeaderInfo,
    title: String,
    author: Option<String>,
    cover_offset: Option<u32>,
    thumbnail_offset: Option<u32>,
    rec0_first_image_index: u32,
    rec0_cover_offset: Option<u32>,
    rec0_thumbnail_offset: Option<u32>,
    effective_first_image: Option<usize>,
}

/// Parse a `.mobi` or `.azw3` (KF8) ebook into a sanitized, chapter-paginated `RenderedDocument`.
pub fn parse_mobi_file(
    mobi_path: &Path,
    requested_section: Option<usize>,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    parse_mobi_file_with_threshold(
        mobi_path,
        requested_section,
        asset_root,
        MOBI_SECTION_THRESHOLD_BYTES,
        MOBI_CHUNK_TARGET_BYTES,
    )
}

pub(crate) fn parse_mobi_file_with_threshold(
    mobi_path: &Path,
    requested_section: Option<usize>,
    asset_root: Option<&Path>,
    section_threshold_bytes: usize,
    chunk_target_bytes: usize,
) -> Result<RenderedDocument, CoreError> {
    let file = fs::File::open(mobi_path)?;
    parse_mobi_from_file_with_threshold(
        file,
        mobi_path,
        requested_section,
        asset_root,
        section_threshold_bytes,
        chunk_target_bytes,
    )
}

pub(crate) fn parse_mobi_from_file(
    file: fs::File,
    mobi_path: &Path,
    requested_section: Option<usize>,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    parse_mobi_from_file_with_threshold(
        file,
        mobi_path,
        requested_section,
        asset_root,
        MOBI_SECTION_THRESHOLD_BYTES,
        MOBI_CHUNK_TARGET_BYTES,
    )
}

fn parse_mobi_from_file_with_threshold(
    mut file: fs::File,
    mobi_path: &Path,
    requested_section: Option<usize>,
    asset_root: Option<&Path>,
    section_threshold_bytes: usize,
    chunk_target_bytes: usize,
) -> Result<RenderedDocument, CoreError> {
    let size_bytes = file.metadata()?.len();
    if size_bytes > MAX_MOBI_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(mobi_path),
            size_bytes,
            limit_bytes: MAX_MOBI_BYTES,
        });
    }

    let palm = parse_palmdb(&mut file, size_bytes)?;
    let resolved = resolve_book_header(&mut file, &palm, mobi_path)?;
    let raw_html_bytes = decompress_book_text(
        &mut file,
        &palm.records,
        &resolved,
        MAX_MOBI_TEXT_BYTES,
        &|| false,
    )?;
    let trimmed_bytes = slice_kf8_fdst_flow0(&mut file, &palm.records, &resolved, &raw_html_bytes);
    let (decoded_html, encoding_label) =
        decode_mobi_text(trimmed_bytes, resolved.active.text_encoding);

    let (body_offset, body_html) = extract_body_slice(&decoded_html);
    let raw_chapters = split_mobi_chapters(
        body_html,
        body_offset,
        section_threshold_bytes,
        chunk_target_bytes,
    );
    let total_chapters = raw_chapters.len();
    let active_idx = requested_section
        .unwrap_or(0)
        .min(total_chapters.saturating_sub(1));

    let book_hex = asset_root
        .and_then(|root| compute_relative_hex(mobi_path, Some(root)))
        .or_else(|| {
            mobi_path
                .parent()
                .and_then(|root| compute_relative_hex(mobi_path, Some(root)))
        });

    let mut image_ext_cache: HashMap<usize, Option<&'static str>> = HashMap::new();
    let mut allowed_asset_urls: HashSet<String> = HashSet::new();

    // Build cross-chapter TOC & whole-book reading stats.
    let mut toc: Vec<TocItem> = Vec::new();
    let mut chapter_titles: Vec<String> = Vec::with_capacity(total_chapters);
    let mut all_plain_text = String::new();

    for (sec_idx, (_, ch_html)) in raw_chapters.iter().enumerate() {
        let content_html = strip_non_content_html_blocks(ch_html);
        let plain = strip_html_to_plain_text(&content_html);
        if !plain.trim().is_empty() {
            all_plain_text.push_str(&plain);
            all_plain_text.push('\n');
        }
        if sec_idx != active_idx {
            let headings = extract_lightweight_headings(&content_html, sec_idx);
            if let Some(first) = headings.first() {
                chapter_titles.push(first.title.clone());
                toc.extend(headings);
            } else {
                let fallback_title = format!("第 {} 章", sec_idx + 1);
                chapter_titles.push(fallback_title.clone());
                toc.push(TocItem {
                    id: format!("mobi-sec-{sec_idx}"),
                    level: 1,
                    title: fallback_title,
                    line: 1,
                    section_index: Some(sec_idx),
                });
            }
        } else {
            chapter_titles.push(format!("第 {} 章", sec_idx + 1));
        }
    }

    let (_, active_raw_html) = &raw_chapters[active_idx];
    let rewritten = rewrite_mobi_chapter_html(
        active_raw_html,
        active_idx,
        &raw_chapters,
        &mut file,
        &palm.records,
        resolved.effective_first_image,
        book_hex.as_deref(),
        &mut image_ext_cache,
        &mut allowed_asset_urls,
    );

    let mut cover_url: Option<String> = None;
    if active_idx == 0 {
        if let Some(hex) = book_hex.as_deref() {
            if let Some(cov_rec) =
                resolve_cover_record_index(&mut file, &palm.records, &resolved, false)
            {
                if let Ok(head) =
                    read_record_prefix(&mut file, &palm.records, cov_rec, IMAGE_SNIFF_PREFIX_BYTES)
                {
                    if let Some((_, ext)) = sniff_raster_image_mime(&head) {
                        let entry = match resolved.effective_first_image {
                            Some(first_img) if cov_rec >= first_img => {
                                let one_based = (cov_rec - first_img).saturating_add(1);
                                format!("res/{one_based}.{ext}")
                            }
                            _ => format!("rec/{cov_rec}.{ext}"),
                        };
                        let url = book_asset_url(hex, &entry);
                        if !rewritten.contains(&url) {
                            allowed_asset_urls.insert(url.clone());
                            cover_url = Some(url);
                        }
                    }
                }
            }
        }
    }

    let sanitized_body = sanitize_mobi_html(&rewritten, &allowed_asset_urls);
    let (anchored_body, active_headings) =
        inject_heading_anchors_and_toc(&sanitized_body, "user-content-");

    // Replace active section placeholder in TOC preserving chapter order.
    let active_toc_items: Vec<TocItem> = if active_headings.is_empty() {
        vec![TocItem {
            id: format!("mobi-sec-{active_idx}"),
            level: 1,
            title: format!("第 {} 章", active_idx + 1),
            line: 1,
            section_index: Some(active_idx),
        }]
    } else {
        chapter_titles[active_idx] = active_headings[0].title.clone();
        active_headings
            .into_iter()
            .map(|mut item| {
                item.section_index = Some(active_idx);
                item
            })
            .collect()
    };

    let mut final_toc = Vec::with_capacity(toc.len() + active_toc_items.len());
    let mut inserted_active = false;
    for item in toc {
        if !inserted_active && item.section_index.unwrap_or(0) > active_idx {
            final_toc.extend(active_toc_items.clone());
            inserted_active = true;
        }
        final_toc.push(item);
    }
    if !inserted_active {
        final_toc.extend(active_toc_items);
    }

    let mut final_html = String::with_capacity(anchored_body.len() + 256);
    let _ = writeln!(
        final_html,
        "<div id=\"mobi-sec-{active_idx}\" class=\"mobi-section-anchor\"></div>"
    );
    if active_idx == 0 {
        if let Some(author) = resolved
            .author
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let _ = writeln!(
                final_html,
                "<p class=\"mobi-book-meta\">作者：{}</p>",
                escape_html(author)
            );
        }
        if let Some(url) = cover_url {
            let _ = writeln!(
                final_html,
                "<figure class=\"mobi-cover\"><img src=\"{}\" alt=\"封面\"></figure>",
                escape_html(&url)
            );
        }
    }
    final_html.push_str(&anchored_body);

    let stats = compute_stats(&all_plain_text);
    let paginated = total_chapters > 1;
    let section = paginated.then(|| DocumentSectionInfo {
        section_ids: Vec::new(),
        index: active_idx,
        total: total_chapters,
        title: chapter_titles[active_idx].clone(),
        has_prev: active_idx > 0,
        has_next: active_idx + 1 < total_chapters,
    });

    let is_kf8 = resolved.active.file_version >= 8;
    let is_azw3 = is_azw3_file(mobi_path);
    let mut doc = RenderedDocument {
        path: Some(normalize_display_path(mobi_path)),
        file_name: mobi_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned()),
        title: resolved.title,
        format: DocumentFormat::Mobi,
        encoding: Some(encoding_label),
        dialect: DialectInfo {
            id: if is_azw3 { "azw3" } else { "mobi" }.to_string(),
            name: if is_kf8 {
                "AZW3 · KF8 电子书".to_string()
            } else {
                "MOBI · 电子书".to_string()
            },
            raw_html_policy: RawHtmlPolicy::Sanitized,
            extensions: vec![if is_azw3 { "azw3" } else { "mobi" }.to_string()],
        },
        html: final_html,
        toc: final_toc,
        stats,
        section,
        resource_url: None,
        file_size_bytes: Some(size_bytes),
        front_matter: None,
    };
    DocumentHookPipeline::with_default_hooks().run(&mut doc)?;
    Ok(doc)
}

/// Extract searchable chapter plain text from a `.mobi` / `.azw3` ebook with bounded memory and cancellation.
#[cfg(test)]
pub(crate) fn extract_mobi_searchable_sections<F>(
    mobi_path: &Path,
    is_cancelled: &F,
) -> Result<(String, Vec<MobiSearchSection>, u64), CoreError>
where
    F: Fn() -> bool,
{
    let file = fs::File::open(mobi_path)?;
    extract_mobi_searchable_sections_from_file(file, mobi_path, is_cancelled)
}

pub(crate) fn extract_mobi_searchable_sections_from_file<F>(
    mut file: fs::File,
    mobi_path: &Path,
    is_cancelled: &F,
) -> Result<(String, Vec<MobiSearchSection>, u64), CoreError>
where
    F: Fn() -> bool,
{
    if is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    let size_bytes = file.metadata()?.len();
    if size_bytes > MAX_MOBI_SEARCH_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(mobi_path),
            size_bytes,
            limit_bytes: MAX_MOBI_SEARCH_BYTES,
        });
    }

    let palm = parse_palmdb(&mut file, size_bytes)?;
    let resolved = resolve_book_header(&mut file, &palm, mobi_path)?;
    let raw_html_bytes = decompress_book_text(
        &mut file,
        &palm.records,
        &resolved,
        MAX_MOBI_SEARCH_TEXT_BYTES,
        is_cancelled,
    )?;
    if is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    let decompressed_bytes = raw_html_bytes.len() as u64;
    let trimmed_bytes = slice_kf8_fdst_flow0(&mut file, &palm.records, &resolved, &raw_html_bytes);
    let (decoded_html, _) = decode_mobi_text(trimmed_bytes, resolved.active.text_encoding);

    let (body_offset, body_html) = extract_body_slice(&decoded_html);
    let raw_chapters = split_mobi_chapters(
        body_html,
        body_offset,
        MOBI_SECTION_THRESHOLD_BYTES,
        MOBI_CHUNK_TARGET_BYTES,
    );

    let mut sections = Vec::with_capacity(raw_chapters.len());
    for (sec_idx, (_, ch_html)) in raw_chapters.iter().enumerate() {
        if is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let content_html = strip_non_content_html_blocks(ch_html);
        let headings = extract_lightweight_headings(&content_html, sec_idx);
        let title = headings
            .first()
            .map(|h| h.title.clone())
            .unwrap_or_else(|| format!("第 {} 章", sec_idx + 1));
        let text = strip_html_to_plain_text(&content_html);
        sections.push(MobiSearchSection {
            section_index: sec_idx,
            title,
            text,
        });
    }

    Ok((resolved.title, sections, decompressed_bytes))
}

/// Extract the cover image (or EXTH 202 thumbnail fallback) from a `.mobi` / `.azw3` file.
/// Returns `Ok(None)` when the book has no cover record or the record is not a supported raster image.
pub fn extract_mobi_cover_image(
    mobi_path: &Path,
    max_bytes: u64,
) -> Result<Option<ScopedAsset>, CoreError> {
    if !is_mobi_file(mobi_path) {
        return Ok(None);
    }
    let mut file = crate::workspace::open_verified_canonical_file(mobi_path)?;
    let size_bytes = file.metadata()?.len();
    if size_bytes > MAX_MOBI_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(mobi_path),
            size_bytes,
            limit_bytes: MAX_MOBI_BYTES,
        });
    }

    let palm = parse_palmdb(&mut file, size_bytes)?;
    let resolved = resolve_book_header(&mut file, &palm, mobi_path)?;

    let candidates = collect_cover_record_candidates(&resolved, palm.records.len(), true);

    for rec_idx in candidates {
        let bytes = match read_record(&mut file, &palm.records, rec_idx, max_bytes) {
            Ok(bytes) => bytes,
            Err(CoreError::FileTooLarge { .. }) => continue,
            Err(err) => return Err(err),
        };
        if let Some((mime_type, _)) = sniff_raster_image_mime(&bytes) {
            return Ok(Some(ScopedAsset { bytes, mime_type }));
        }
    }

    Ok(None)
}

fn collect_cover_record_candidates(
    resolved: &ResolvedBookHeader,
    record_count: usize,
    include_thumbnail: bool,
) -> Vec<usize> {
    let mut candidates: Vec<usize> = Vec::with_capacity(8);
    let mut push_pair = |base_opt: Option<usize>, offset_opt: Option<u32>| {
        if let (Some(base), Some(offset)) = (base_opt, offset_opt) {
            if let Some(rec_idx) = base
                .checked_add(offset as usize)
                .filter(|&idx| idx > 0 && idx < record_count)
            {
                if !candidates.contains(&rec_idx) {
                    candidates.push(rec_idx);
                }
            }
        }
    };

    // 1. Preserve combo KF8 provenance: pair `active` offsets strictly with `active` bases first.
    if resolved.base_record > 0 && resolved.active.first_image_index != u32::MAX {
        let rel_base = resolved
            .base_record
            .checked_add(resolved.active.first_image_index as usize);
        let abs_base = Some(resolved.active.first_image_index as usize);
        for base in [rel_base, abs_base] {
            push_pair(base, resolved.active.exth.cover_offset);
            if include_thumbnail {
                push_pair(base, resolved.active.exth.thumbnail_offset);
            }
        }
    }

    // 2. Pair `rec0` offsets strictly with `rec0.first_image_index`.
    if resolved.rec0_first_image_index != u32::MAX {
        let rec0_base = Some(resolved.rec0_first_image_index as usize);
        push_pair(rec0_base, resolved.rec0_cover_offset);
        if include_thumbnail {
            push_pair(rec0_base, resolved.rec0_thumbnail_offset);
        }
    }

    // 3. Final deduped fallback using `effective_first_image`.
    push_pair(resolved.effective_first_image, resolved.cover_offset);
    if include_thumbnail {
        push_pair(resolved.effective_first_image, resolved.thumbnail_offset);
    }

    candidates
}

fn resolve_cover_record_index(
    file: &mut fs::File,
    records: &[(u64, u64)],
    resolved: &ResolvedBookHeader,
    include_thumbnail: bool,
) -> Option<usize> {
    for rec_idx in collect_cover_record_candidates(resolved, records.len(), include_thumbnail) {
        if let Ok(head) = read_record_prefix(file, records, rec_idx, IMAGE_SNIFF_PREFIX_BYTES) {
            if sniff_raster_image_mime(&head).is_some() {
                return Some(rec_idx);
            }
        }
    }
    None
}

enum MobiAssetRef {
    Resource(usize),
    Record(usize, String),
}

/// Serve a single raster image strictly from a validated `.mobi` / `.azw3` record
/// (`res/<1-based>.<ext>` or `rec/<abs_rec>.<ext>`).
pub(crate) fn read_mobi_archive_asset_with_limit(
    canonical_mobi: &Path,
    normalized_entry: &str,
    max_bytes: u64,
) -> Result<ScopedAsset, CoreError> {
    if !is_mobi_file(canonical_mobi) {
        return Err(CoreError::OutOfScope(normalize_display_path(
            canonical_mobi,
        )));
    }
    let asset_ref = parse_mobi_asset_ref(normalized_entry).ok_or_else(|| {
        CoreError::OutOfScope(format!("Disallowed MOBI asset entry: {normalized_entry}"))
    })?;

    let mut file = crate::workspace::open_verified_canonical_file(canonical_mobi)?;
    let size_bytes = file.metadata()?.len();
    if size_bytes > MAX_MOBI_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(canonical_mobi),
            size_bytes,
            limit_bytes: MAX_MOBI_BYTES,
        });
    }

    let palm = parse_palmdb(&mut file, size_bytes)?;
    let resolved = resolve_book_header(&mut file, &palm, canonical_mobi)?;
    let (rec_idx, expected_ext) = match asset_ref {
        MobiAssetRef::Resource(one_based) => {
            let Some(first_img) = resolved.effective_first_image else {
                return Err(CoreError::NotFound(normalized_entry.to_string()));
            };
            let idx = first_img
                .checked_add(one_based - 1)
                .filter(|&idx| idx < palm.records.len())
                .ok_or_else(|| CoreError::NotFound(normalized_entry.to_string()))?;
            (idx, None)
        }
        MobiAssetRef::Record(abs_rec, ext) => {
            if abs_rec == 0 || abs_rec >= palm.records.len() || abs_rec == resolved.base_record {
                return Err(CoreError::OutOfScope(format!(
                    "Disallowed MOBI record asset entry: {normalized_entry}"
                )));
            }
            (abs_rec, Some(ext))
        }
    };

    let bytes = read_record(&mut file, &palm.records, rec_idx, max_bytes)?;
    let Some((mime_type, sniffed_ext)) = sniff_raster_image_mime(&bytes) else {
        return Err(CoreError::OutOfScope(format!(
            "MOBI record is not a supported raster image: {normalized_entry}"
        )));
    };
    if let Some(req_ext) = expected_ext {
        let eq = req_ext == sniffed_ext || (req_ext == "jpeg" && sniffed_ext == "jpg");
        if !eq {
            return Err(CoreError::OutOfScope(format!(
                "MOBI record image extension mismatch: {normalized_entry}"
            )));
        }
    }
    Ok(ScopedAsset { bytes, mime_type })
}

fn parse_mobi_asset_ref(entry: &str) -> Option<MobiAssetRef> {
    if entry.is_empty() || entry.starts_with('/') || entry.starts_with('\\') || entry.contains("..")
    {
        return None;
    }
    let (is_rec, rest) = if let Some(r) = entry.strip_prefix("res/") {
        (false, r)
    } else {
        let r = entry.strip_prefix("rec/")?;
        (true, r)
    };
    let (digits, ext) = rest.split_once('.')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let ext_lower = ext.to_ascii_lowercase();
    if !matches!(
        ext_lower.as_str(),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp"
    ) {
        return None;
    }
    let idx = digits.parse::<usize>().ok()?;
    if is_rec {
        (idx >= 1).then_some(MobiAssetRef::Record(idx, ext_lower))
    } else {
        (idx >= 1).then_some(MobiAssetRef::Resource(idx))
    }
}

pub(crate) fn sniff_raster_image_mime(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(("image/jpeg", "jpg"));
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(("image/png", "png"));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(("image/gif", "gif"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", "webp"));
    }
    if bytes.len() >= 26 && bytes.starts_with(b"BM") {
        let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
        if matches!(dib_size, 12 | 40 | 52 | 56 | 108 | 124) {
            return Some(("image/bmp", "bmp"));
        }
    }
    None
}

fn parse_palmdb(file: &mut fs::File, file_len: u64) -> Result<PalmDbInfo, CoreError> {
    if file_len < 78 {
        return Err(CoreError::Render(
            "无效的 MOBI/AZW3 文件（文件头过短）。".to_string(),
        ));
    }
    file.seek(SeekFrom::Start(0))?;
    let mut hdr = [0u8; 78];
    file.read_exact(&mut hdr)?;

    if &hdr[60..64] != b"BOOK" || &hdr[64..68] != b"MOBI" {
        return Err(CoreError::Render(
            "不支持的电子书容器（未检测到 BOOKMOBI 文件头）。".to_string(),
        ));
    }

    let raw_name_end = hdr[0..32].iter().position(|&b| b == 0).unwrap_or(32);
    let db_name = String::from_utf8_lossy(&hdr[0..raw_name_end])
        .trim()
        .replace('_', " ");

    let num_records = read_u16_be(&hdr, 76)? as usize;
    if num_records == 0 || num_records > MAX_MOBI_RECORDS {
        return Err(CoreError::Render(format!(
            "MOBI/AZW3 记录数量异常（{num_records}）。"
        )));
    }

    let table_len = (num_records as u64).saturating_mul(8);
    if 78u64.saturating_add(table_len) > file_len {
        return Err(CoreError::Render(
            "无效的 MOBI/AZW3 记录索引表。".to_string(),
        ));
    }

    let mut table = vec![0u8; table_len as usize];
    file.read_exact(&mut table)?;

    let mut offsets = Vec::with_capacity(num_records);
    let mut prev = 0u64;
    for i in 0..num_records {
        let off = read_u32_be(&table, i * 8)? as u64;
        if off > file_len || (i > 0 && off < prev) {
            return Err(CoreError::Render(
                "MOBI/AZW3 记录偏移量无效或乱序。".to_string(),
            ));
        }
        offsets.push(off);
        prev = off;
    }

    let mut records = Vec::with_capacity(num_records);
    for i in 0..num_records {
        let start = offsets[i];
        let end = offsets.get(i + 1).copied().unwrap_or(file_len);
        records.push((start, end.saturating_sub(start)));
    }

    Ok(PalmDbInfo { db_name, records })
}

fn read_record(
    file: &mut fs::File,
    records: &[(u64, u64)],
    idx: usize,
    max_bytes: u64,
) -> Result<Vec<u8>, CoreError> {
    let &(offset, len) = records
        .get(idx)
        .ok_or_else(|| CoreError::Render(format!("MOBI 记录索引越界：{idx}")))?;
    if len > max_bytes {
        return Err(CoreError::FileTooLarge {
            path: format!("MOBI record #{idx}"),
            size_bytes: len,
            limit_bytes: max_bytes,
        });
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::with_capacity(usize::try_from(len.min(256 * 1024)).unwrap_or(1024));
    file.take(len).read_to_end(&mut buf)?;
    Ok(buf)
}

fn parse_mobi_header_record(rec: &[u8]) -> Result<MobiHeaderInfo, CoreError> {
    if rec.len() < 16 {
        return Err(CoreError::Render("MOBI 头部记录过短。".to_string()));
    }
    let compression = read_u16_be(rec, 0)?;
    let text_length = read_u32_be(rec, 4)?;
    let text_record_count = read_u16_be(rec, 8)?;
    let encryption = read_u16_be(rec, 12)?;
    if encryption != 0 {
        return Err(CoreError::Render(DRM_PROTECTED_ERR.to_string()));
    }

    if rec.len() < 24 || &rec[16..20] != b"MOBI" {
        return Err(CoreError::Render("未找到有效的 MOBI 头标识。".to_string()));
    }
    let header_length = read_u32_be(rec, 20)? as usize;
    let text_encoding = if rec.len() >= 32 {
        read_u32_be(rec, 28)?
    } else {
        65001
    };
    let file_version = if rec.len() >= 40 {
        read_u32_be(rec, 36)?
    } else {
        6
    };

    let full_name = if rec.len() >= 92 {
        let off = read_u32_be(rec, 84)? as usize;
        let len = read_u32_be(rec, 88)? as usize;
        off.checked_add(len)
            .filter(|&end| len > 0 && end <= rec.len())
            .map(|end| decode_mobi_text(&rec[off..end], text_encoding).0)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    let first_image_index = if rec.len() >= 112 {
        read_u32_be(rec, 108)?
    } else {
        u32::MAX
    };
    let huff_record_offset = if rec.len() >= 116 {
        read_u32_be(rec, 112)?
    } else {
        0
    };
    let huff_record_count = if rec.len() >= 120 {
        read_u32_be(rec, 116)?
    } else {
        0
    };
    let exth_flags = if rec.len() >= 132 {
        read_u32_be(rec, 128)?
    } else {
        0
    };

    let fdst_index = if file_version >= 8 && header_length >= 180 && rec.len() >= 196 {
        let raw = read_u32_be(rec, 192)?;
        (raw != u32::MAX).then_some(raw)
    } else {
        None
    };

    let extra_record_data_flags = if header_length >= 228 && rec.len() >= 244 {
        read_u32_be(rec, 240)?
    } else {
        0
    };

    let exth = if (exth_flags & 0x40) != 0 {
        let exth_start = 16usize.saturating_add(header_length);
        if exth_start < rec.len() {
            parse_exth(&rec[exth_start..], text_encoding)
        } else {
            ExthMetadata::default()
        }
    } else {
        ExthMetadata::default()
    };

    Ok(MobiHeaderInfo {
        compression,
        text_length,
        text_record_count,
        encryption,
        file_version,
        text_encoding,
        full_name,
        first_image_index,
        huff_record_offset,
        huff_record_count,
        fdst_index,
        extra_record_data_flags,
        exth,
    })
}

fn parse_exth(slice: &[u8], text_encoding: u32) -> ExthMetadata {
    let mut meta = ExthMetadata::default();
    if slice.len() < 12 || &slice[0..4] != b"EXTH" {
        return meta;
    }
    let Ok(record_count) = read_u32_be(slice, 8) else {
        return meta;
    };
    let mut pos = 12usize;
    let capped = record_count.min(4096);
    for _ in 0..capped {
        if pos.saturating_add(8) > slice.len() {
            break;
        }
        let Ok(rec_type) = read_u32_be(slice, pos) else {
            break;
        };
        let Ok(rec_len) = read_u32_be(slice, pos + 4) else {
            break;
        };
        let rec_len = rec_len as usize;
        if rec_len < 8 || pos.saturating_add(rec_len) > slice.len() {
            break;
        }
        let data = &slice[pos + 8..pos + rec_len];
        match rec_type {
            100 => {
                let s = decode_mobi_text(data, text_encoding).0;
                let trimmed = s.trim();
                if !trimmed.is_empty() && !meta.authors.iter().any(|a| a == trimmed) {
                    meta.authors.push(trimmed.to_string());
                }
            }
            121 if data.len() == 4 => {
                if let Ok(val) = read_u32_be(data, 0) {
                    if val != u32::MAX {
                        meta.kf8_boundary = Some(val);
                    }
                }
            }
            201 if data.len() == 4 => {
                if let Ok(val) = read_u32_be(data, 0) {
                    if val != u32::MAX {
                        meta.cover_offset = Some(val);
                    }
                }
            }
            202 if data.len() == 4 => {
                if let Ok(val) = read_u32_be(data, 0) {
                    if val != u32::MAX {
                        meta.thumbnail_offset = Some(val);
                    }
                }
            }
            503 => {
                let s = decode_mobi_text(data, text_encoding).0;
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    meta.title = Some(trimmed.to_string());
                }
            }
            _ => {}
        }
        pos += rec_len;
    }
    meta
}

fn resolve_book_header(
    file: &mut fs::File,
    palm: &PalmDbInfo,
    mobi_path: &Path,
) -> Result<ResolvedBookHeader, CoreError> {
    let rec0_bytes = read_record(file, &palm.records, 0, MAX_HEADER_RECORD_BYTES)?;
    let rec0 = parse_mobi_header_record(&rec0_bytes)?;
    if rec0.encryption != 0 {
        return Err(CoreError::Render(DRM_PROTECTED_ERR.to_string()));
    }

    let mut base_record = 0usize;
    let mut active = rec0.clone();

    if let Some(boundary) = rec0.exth.kf8_boundary {
        let b_idx = boundary as usize;
        if b_idx > 0 && b_idx < palm.records.len() {
            if let Ok(kf8_bytes) = read_record(file, &palm.records, b_idx, MAX_HEADER_RECORD_BYTES)
            {
                match parse_mobi_header_record(&kf8_bytes) {
                    Ok(kf8) if kf8.file_version >= 8 => {
                        base_record = b_idx;
                        active = kf8;
                    }
                    Err(CoreError::Render(msg)) if msg == DRM_PROTECTED_ERR => {
                        return Err(CoreError::Render(msg));
                    }
                    _ => {}
                }
            }
        }
    }

    let title = active
        .exth
        .title
        .clone()
        .or_else(|| rec0.exth.title.clone())
        .or_else(|| active.full_name.clone())
        .or_else(|| rec0.full_name.clone())
        .or_else(|| (!palm.db_name.is_empty()).then(|| palm.db_name.clone()))
        .or_else(|| {
            mobi_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "Untitled MOBI".to_string());

    let author_list = if !active.exth.authors.is_empty() {
        &active.exth.authors
    } else {
        &rec0.exth.authors
    };
    let author = (!author_list.is_empty()).then(|| author_list.join("、"));

    let cover_offset = active.exth.cover_offset.or(rec0.exth.cover_offset);
    let thumbnail_offset = active.exth.thumbnail_offset.or(rec0.exth.thumbnail_offset);
    let rec0_first_image_index = rec0.first_image_index;
    let rec0_cover_offset = rec0.exth.cover_offset;
    let rec0_thumbnail_offset = rec0.exth.thumbnail_offset;

    let effective_first_image =
        resolve_first_image_index(file, &palm.records, base_record, &active, &rec0);

    Ok(ResolvedBookHeader {
        db_name: palm.db_name.clone(),
        base_record,
        active,
        title,
        author,
        cover_offset,
        thumbnail_offset,
        rec0_first_image_index,
        rec0_cover_offset,
        rec0_thumbnail_offset,
        effective_first_image,
    })
}

fn resolve_first_image_index(
    file: &mut fs::File,
    records: &[(u64, u64)],
    base_record: usize,
    active: &MobiHeaderInfo,
    rec0: &MobiHeaderInfo,
) -> Option<usize> {
    let mut candidates: Vec<usize> = Vec::with_capacity(3);
    if active.first_image_index != u32::MAX {
        if base_record > 0 {
            if let Some(idx) = base_record.checked_add(active.first_image_index as usize) {
                if idx < records.len() {
                    candidates.push(idx);
                }
            }
        }
        let abs = active.first_image_index as usize;
        if abs < records.len() && !candidates.contains(&abs) {
            candidates.push(abs);
        }
    }
    if rec0.first_image_index != u32::MAX {
        let abs = rec0.first_image_index as usize;
        if abs < records.len() && !candidates.contains(&abs) {
            candidates.push(abs);
        }
    }

    for &cand in &candidates {
        if let Ok(head) = read_record_prefix(file, records, cand, IMAGE_SNIFF_PREFIX_BYTES) {
            if sniff_raster_image_mime(&head).is_some() {
                return Some(cand);
            }
        }
    }
    candidates.into_iter().next()
}

fn read_record_prefix(
    file: &mut fs::File,
    records: &[(u64, u64)],
    idx: usize,
    max_prefix: u64,
) -> Result<Vec<u8>, CoreError> {
    let &(offset, len) = records
        .get(idx)
        .ok_or_else(|| CoreError::NotFound(format!("MOBI record #{idx}")))?;
    let take_len = len.min(max_prefix);
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::with_capacity(take_len as usize);
    file.take(take_len).read_to_end(&mut buf)?;
    Ok(buf)
}

fn strip_extra_record_data(slice: &[u8], flags: u32) -> &[u8] {
    let mut end = slice.len();
    if flags == 0 || end == 0 {
        return slice;
    }

    // Strip bits 15..=1 in descending order via backward variable-width integer decoding.
    for bit in (1..=15).rev() {
        if (flags & (1 << bit)) != 0 {
            if end == 0 {
                return &[];
            }
            let mut size = 0usize;
            let mut shift = 0u32;
            let mut pos = end;
            let mut consumed = 0usize;
            while pos > 0 && consumed < 4 {
                pos -= 1;
                consumed += 1;
                let b = slice[pos];
                size |= ((b & 0x7F) as usize) << shift;
                shift += 7;
                if (b & 0x80) != 0 {
                    break;
                }
            }
            let clamped = size.min(end);
            end = end.saturating_sub(clamped);
        }
    }

    // Bit 0: multibyte overlap indicator stored in the trailing byte `(last & 3) + 1`.
    if (flags & 1) != 0 && end > 0 {
        let extra = ((slice[end - 1] & 3) as usize) + 1;
        end = end.saturating_sub(extra.min(end));
    }

    &slice[..end]
}

fn decompress_book_text<F>(
    file: &mut fs::File,
    records: &[(u64, u64)],
    resolved: &ResolvedBookHeader,
    max_text_bytes: usize,
    is_cancelled: &F,
) -> Result<Vec<u8>, CoreError>
where
    F: Fn() -> bool,
{
    let count = resolved.active.text_record_count as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    let start_idx = resolved.base_record.saturating_add(1);
    let end_idx = start_idx.saturating_add(count).min(records.len());

    let capacity = (resolved.active.text_length as usize).min(max_text_bytes.min(4 * 1024 * 1024));
    let mut out = Vec::with_capacity(capacity);

    match resolved.active.compression {
        1 => {
            for idx in start_idx..end_idx {
                if is_cancelled() {
                    return Err(CoreError::Cancelled);
                }
                let raw = read_record(file, records, idx, MAX_HEADER_RECORD_BYTES)?;
                let stripped =
                    strip_extra_record_data(&raw, resolved.active.extra_record_data_flags);
                if out.len().saturating_add(stripped.len()) > max_text_bytes {
                    return Err(CoreError::FileTooLarge {
                        path: resolved.db_name.clone(),
                        size_bytes: out.len().saturating_add(stripped.len()) as u64,
                        limit_bytes: max_text_bytes as u64,
                    });
                }
                out.extend_from_slice(stripped);
            }
        }
        2 => {
            for idx in start_idx..end_idx {
                if is_cancelled() {
                    return Err(CoreError::Cancelled);
                }
                let raw = read_record(file, records, idx, MAX_HEADER_RECORD_BYTES)?;
                let stripped =
                    strip_extra_record_data(&raw, resolved.active.extra_record_data_flags);
                decompress_palmdoc(stripped, &mut out, max_text_bytes)?;
            }
        }
        17480 => {
            let huff = load_huff_cdic(file, records, resolved)?;
            let mut steps_remaining = max_text_bytes.saturating_mul(4).max(1_000_000);
            for idx in start_idx..end_idx {
                if is_cancelled() {
                    return Err(CoreError::Cancelled);
                }
                let raw = read_record(file, records, idx, MAX_HEADER_RECORD_BYTES)?;
                let stripped =
                    strip_extra_record_data(&raw, resolved.active.extra_record_data_flags);
                huff.decompress_record(
                    stripped,
                    &mut out,
                    max_text_bytes,
                    0,
                    &mut steps_remaining,
                    is_cancelled,
                )?;
            }
        }
        other => {
            return Err(CoreError::Render(format!(
                "不支持的 MOBI/AZW3 压缩算法（compression={other}）。"
            )));
        }
    }

    Ok(out)
}

fn decompress_palmdoc(input: &[u8], out: &mut Vec<u8>, max_bytes: usize) -> Result<(), CoreError> {
    let mut i = 0usize;
    while i < input.len() {
        let b = input[i];
        i += 1;
        match b {
            0x00 | 0x09..=0x7F => {
                if out.len() >= max_bytes {
                    return Err(text_limit_err(out.len() + 1, max_bytes));
                }
                out.push(b);
            }
            0x01..=0x08 => {
                let n = b as usize;
                let end = i.saturating_add(n).min(input.len());
                let slice = &input[i..end];
                if out.len().saturating_add(slice.len()) > max_bytes {
                    return Err(text_limit_err(out.len() + slice.len(), max_bytes));
                }
                out.extend_from_slice(slice);
                i = end;
            }
            0x80..=0xBF => {
                if i >= input.len() {
                    break;
                }
                let next = input[i];
                i += 1;
                let pair = (((b as usize) << 8) | (next as usize)) & 0x3FFF;
                let dist = pair >> 3;
                let len = (pair & 0x07) + 3;
                if dist == 0 || dist > out.len() {
                    continue;
                }
                if out.len().saturating_add(len) > max_bytes {
                    return Err(text_limit_err(out.len() + len, max_bytes));
                }
                for _ in 0..len {
                    let src_idx = out.len() - dist;
                    let byte = out[src_idx];
                    out.push(byte);
                }
            }
            0xC0..=0xFF => {
                if out.len().saturating_add(2) > max_bytes {
                    return Err(text_limit_err(out.len() + 2, max_bytes));
                }
                out.push(b' ');
                out.push(b ^ 0x80);
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct HuffPhraseRef {
    cdic_idx: u16,
    start: u32,
    len: u16,
    is_terminal: bool,
}

struct HuffCdicDecoder {
    dict1: [u32; 256],
    dict2: [(u32, u32); 32], // (mincode, maxcode)
    cdics: Vec<Vec<u8>>,
    phrases: Vec<HuffPhraseRef>,
}

fn load_huff_cdic(
    file: &mut fs::File,
    records: &[(u64, u64)],
    resolved: &ResolvedBookHeader,
) -> Result<HuffCdicDecoder, CoreError> {
    let huff_count = resolved.active.huff_record_count;
    if !(2..=MAX_HUFF_RECORDS).contains(&huff_count) {
        return Err(CoreError::Render("HUFF/CDIC 记录数量无效。".to_string()));
    }
    let start_idx = resolved
        .base_record
        .checked_add(resolved.active.huff_record_offset as usize)
        .filter(|&i| i < records.len())
        .unwrap_or(resolved.active.huff_record_offset as usize);

    let huff_rec = read_record(file, records, start_idx, MAX_HUFF_RECORD_BYTES)?;
    if huff_rec.len() < 24 || &huff_rec[0..4] != b"HUFF" {
        return Err(CoreError::Render("无效的 HUFF 字典记录头。".to_string()));
    }
    let off1 = read_u32_be(&huff_rec, 16)? as usize;
    let off2 = read_u32_be(&huff_rec, 20)? as usize;
    if off1.saturating_add(256 * 4) > huff_rec.len() || off2.saturating_add(64 * 4) > huff_rec.len()
    {
        return Err(CoreError::Render("HUFF 字典表越界。".to_string()));
    }

    let mut dict1 = [0u32; 256];
    for (i, slot) in dict1.iter_mut().enumerate() {
        *slot = read_u32_le(&huff_rec, off1 + i * 4)?;
    }

    let mut dict2 = [(0u32, 0u32); 32];
    for (i, slot) in dict2.iter_mut().enumerate() {
        let mincode = read_u32_le(&huff_rec, off2 + i * 8)?;
        let maxcode = read_u32_le(&huff_rec, off2 + i * 8 + 4)?;
        *slot = (mincode, maxcode);
    }

    let mut cdics: Vec<Vec<u8>> = Vec::new();
    let mut total_cdic_bytes = 0usize;
    let mut phrases: Vec<HuffPhraseRef> = Vec::new();
    for offset in 1..(huff_count as usize) {
        let cdic_idx = start_idx.saturating_add(offset);
        if cdic_idx >= records.len() {
            break;
        }
        let cdic = read_record(file, records, cdic_idx, MAX_HUFF_RECORD_BYTES)?;
        if cdic.len() < 16 || &cdic[0..4] != b"CDIC" {
            return Err(CoreError::Render("无效的 CDIC 字典记录头。".to_string()));
        }
        total_cdic_bytes = total_cdic_bytes.saturating_add(cdic.len());
        if total_cdic_bytes > MAX_HUFF_TOTAL_CDIC_BYTES {
            return Err(CoreError::Render(
                "CDIC 字典总大小超出安全上限。".to_string(),
            ));
        }
        let hdr_len = read_u32_be(&cdic, 4)? as usize;
        let num_entries = read_u32_be(&cdic, 8)? as usize;
        let code_len = read_u32_be(&cdic, 12)?;
        if code_len >= 32 || hdr_len > cdic.len() {
            return Err(CoreError::Render("CDIC 头部参数无效。".to_string()));
        }
        let max_per_cdic = 1usize << code_len;
        let remaining = num_entries.saturating_sub(phrases.len()).min(max_per_cdic);
        if phrases.len().saturating_add(remaining) > MAX_HUFF_PHRASES {
            return Err(CoreError::Render("CDIC 词条总数超出安全上限。".to_string()));
        }
        if hdr_len.saturating_add(remaining.saturating_mul(2)) > cdic.len() {
            return Err(CoreError::Render("CDIC 偏移表越界。".to_string()));
        }
        let Ok(stored_cdic_idx) = u16::try_from(cdics.len()) else {
            return Err(CoreError::Render(
                "CDIC 字典记录数超出安全上限。".to_string(),
            ));
        };
        for i in 0..remaining {
            let entry_off = read_u16_be(&cdic, hdr_len + i * 2)? as usize;
            let abs = hdr_len.saturating_add(entry_off);
            if abs.saturating_add(2) > cdic.len() {
                return Err(CoreError::Render("CDIC 词条偏移越界。".to_string()));
            }
            let blen = read_u16_be(&cdic, abs)?;
            let is_terminal = (blen & 0x8000) != 0;
            let len = (blen & 0x7FFF) as usize;
            if !is_terminal && len == 0 {
                return Err(CoreError::Render("CDIC 非终结词条长度无效。".to_string()));
            }
            let data_start = abs + 2;
            let data_end = data_start.saturating_add(len);
            if data_end > cdic.len() {
                return Err(CoreError::Render("CDIC 词条长度越界。".to_string()));
            }
            let (Ok(start_u32), Ok(len_u16)) = (u32::try_from(data_start), u16::try_from(len))
            else {
                return Err(CoreError::Render("CDIC 词条范围越界。".to_string()));
            };
            phrases.push(HuffPhraseRef {
                cdic_idx: stored_cdic_idx,
                start: start_u32,
                len: len_u16,
                is_terminal,
            });
        }
        cdics.push(cdic);
    }

    Ok(HuffCdicDecoder {
        dict1,
        dict2,
        cdics,
        phrases,
    })
}

impl HuffCdicDecoder {
    fn phrase_bytes(&self, phrase_ref: HuffPhraseRef) -> &[u8] {
        let buf = &self.cdics[phrase_ref.cdic_idx as usize];
        let start = phrase_ref.start as usize;
        let end = start + phrase_ref.len as usize;
        &buf[start..end]
    }

    fn decompress_record(
        &self,
        data: &[u8],
        out: &mut Vec<u8>,
        max_bytes: usize,
        depth: usize,
        steps_remaining: &mut usize,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<(), CoreError> {
        if depth >= MAX_HUFF_DECODE_DEPTH {
            return Err(CoreError::Render(
                "HUFF/CDIC 解压嵌套深度超出安全上限。".to_string(),
            ));
        }
        let bits_left_total = data.len().saturating_mul(8);
        let mut bit_pos = 0usize;

        while bit_pos < bits_left_total {
            if *steps_remaining == 0 {
                return Err(CoreError::Render(
                    "HUFF/CDIC 解压步骤超出安全上限。".to_string(),
                ));
            }
            *steps_remaining -= 1;
            if (*steps_remaining & 0x0FFF) == 0 && is_cancelled() {
                return Err(CoreError::Cancelled);
            }

            let x = read_be_u64_at_bit(data, bit_pos);
            let top32 = (x >> 32) as u32;
            let top8 = (top32 >> 24) as usize;
            let entry = self.dict1[top8];
            let mut codelen = (entry & 0x1F) as usize;
            let term = (entry & 0x80) != 0;
            let mut maxcode = entry >> 8;

            if !term {
                if codelen == 0 || codelen > 32 {
                    return Err(CoreError::Render("HUFF 码长无效。".to_string()));
                }
                while codelen <= 32 {
                    let shift = 32 - codelen;
                    let prefix = top32 >> shift;
                    let (d2_min, _) = self.dict2[codelen - 1];
                    if prefix >= d2_min {
                        break;
                    }
                    codelen += 1;
                }
                if codelen > 32 {
                    return Err(CoreError::Render("HUFF 码字查表越界。".to_string()));
                }
                maxcode = self.dict2[codelen - 1].1;
            }

            if codelen == 0 || codelen > 32 {
                return Err(CoreError::Render("HUFF 码长无效。".to_string()));
            }
            if bit_pos.saturating_add(codelen) > bits_left_total {
                break;
            }
            let r = (top32 >> (32 - codelen)) as i64;
            let idx_i64 = (maxcode as i64).saturating_sub(r);
            if idx_i64 < 0 {
                return Err(CoreError::Render("HUFF 字典索引为负数。".to_string()));
            }
            let phrase_idx = idx_i64 as usize;
            let Some(&phrase_ref) = self.phrases.get(phrase_idx) else {
                return Err(CoreError::Render("HUFF/CDIC 词条索引越界。".to_string()));
            };
            let phrase_bytes = self.phrase_bytes(phrase_ref);

            if phrase_ref.is_terminal {
                if out.len().saturating_add(phrase_bytes.len()) > max_bytes {
                    return Err(text_limit_err(out.len() + phrase_bytes.len(), max_bytes));
                }
                out.extend_from_slice(phrase_bytes);
            } else {
                self.decompress_record(
                    phrase_bytes,
                    out,
                    max_bytes,
                    depth + 1,
                    steps_remaining,
                    is_cancelled,
                )?;
            }

            bit_pos = bit_pos.saturating_add(codelen);
        }

        Ok(())
    }
}

fn read_be_u64_at_bit(data: &[u8], bit_pos: usize) -> u64 {
    let byte_idx = bit_pos / 8;
    let bit_off = (bit_pos % 8) as u32;
    let mut window = 0u64;
    for i in 0..8 {
        let b = data.get(byte_idx + i).copied().unwrap_or(0);
        window = (window << 8) | (b as u64);
    }
    if bit_off == 0 {
        window
    } else {
        let extra = data.get(byte_idx + 8).copied().unwrap_or(0) as u64;
        (window << bit_off) | (extra >> (8 - bit_off))
    }
}

fn slice_kf8_fdst_flow0<'a>(
    file: &mut fs::File,
    records: &[(u64, u64)],
    resolved: &ResolvedBookHeader,
    full_bytes: &'a [u8],
) -> &'a [u8] {
    if resolved.active.file_version < 8 {
        return full_bytes;
    }
    let Some(fdst_idx) = resolved.active.fdst_index else {
        return full_bytes;
    };
    let abs_idx = resolved
        .base_record
        .checked_add(fdst_idx as usize)
        .filter(|&i| i < records.len())
        .unwrap_or(fdst_idx as usize);
    let Ok(fdst) = read_record(file, records, abs_idx, MAX_HEADER_RECORD_BYTES) else {
        return full_bytes;
    };
    if fdst.len() < 20 || &fdst[0..4] != b"FDST" {
        return full_bytes;
    }
    let Ok(start_off) = read_u32_be(&fdst, 4) else {
        return full_bytes;
    };
    let Ok(count) = read_u32_be(&fdst, 8) else {
        return full_bytes;
    };
    let table_off = start_off as usize;
    if count == 0 || table_off.saturating_add(8) > fdst.len() {
        return full_bytes;
    }
    let Ok(flow0_start) = read_u32_be(&fdst, table_off) else {
        return full_bytes;
    };
    let Ok(flow0_end) = read_u32_be(&fdst, table_off + 4) else {
        return full_bytes;
    };
    let s = flow0_start as usize;
    let e = flow0_end as usize;
    if e > 0 && s <= e && e <= full_bytes.len() {
        &full_bytes[s..e]
    } else {
        full_bytes
    }
}

fn decode_mobi_text(bytes: &[u8], text_encoding: u32) -> (String, String) {
    match text_encoding {
        65001 => {
            let s = String::from_utf8_lossy(bytes);
            (
                s.strip_prefix('\u{feff}')
                    .unwrap_or(&s)
                    .replace("\r\n", "\n")
                    .replace('\r', "\n"),
                "UTF-8".to_string(),
            )
        }
        1252 => {
            let (decoded, _, _) = encoding_rs::WINDOWS_1252.decode(bytes);
            (
                decoded.replace("\r\n", "\n").replace('\r', "\n"),
                "windows-1252".to_string(),
            )
        }
        _ => decode_text_bytes(bytes),
    }
}

fn extract_body_slice(html: &str) -> (usize, &str) {
    let bytes = html.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes.get(i..i + 4) == Some(b"<!--") {
            if let Some(rel) = find_subseq(&bytes[i + 4..], b"-->") {
                i = i + 4 + rel + 3;
                continue;
            }
            break;
        }
        if bytes
            .get(i + 1..i + 5)
            .is_some_and(|h| h.eq_ignore_ascii_case(b"body"))
        {
            let after = bytes.get(i + 5).copied();
            if matches!(after, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/')) {
                if let Some(open_end) = find_gt_outside_quotes(bytes, i + 5) {
                    let content_start = open_end + 1;
                    let content_end =
                        find_close_body_ci(bytes, content_start).unwrap_or(bytes.len());
                    if html.is_char_boundary(content_start) && html.is_char_boundary(content_end) {
                        return (content_start, &html[content_start..content_end]);
                    }
                }
            }
        }
        i += 1;
    }
    (0, html)
}

fn find_close_body_ci(bytes: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i + 6 < bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && bytes[i + 2..i + 6].eq_ignore_ascii_case(b"body")
        {
            let after = bytes.get(i + 6).copied();
            if matches!(after, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r')) {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn split_mobi_chapters<'a>(
    body_html: &'a str,
    base_offset: usize,
    threshold_bytes: usize,
    chunk_target_bytes: usize,
) -> Vec<(usize, &'a str)> {
    let bytes = body_html.as_bytes();
    let mut primary: Vec<(usize, &'a str)> = Vec::new();
    let mut seg_start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'<'
            && bytes
                .get(i..i + 14)
                .is_some_and(|h| h.eq_ignore_ascii_case(b"<mbp:pagebreak"))
        {
            let after = bytes.get(i + 14).copied();
            if matches!(after, Some(b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r')) {
                let slice = &body_html[seg_start..i];
                if !slice.trim().is_empty() {
                    primary.push((base_offset + seg_start, slice));
                }
                let tag_end = find_gt_outside_quotes(bytes, i + 14).map_or(bytes.len(), |p| p + 1);
                seg_start = tag_end;
                i = tag_end;
                continue;
            }
        }
        i += 1;
    }

    let tail = &body_html[seg_start..];
    if !tail.trim().is_empty() {
        primary.push((base_offset + seg_start, tail));
    }

    if primary.is_empty() {
        return vec![(base_offset, "")];
    }

    let total_len = body_html.len();
    let max_single = chunk_target_bytes.max(4096).saturating_mul(3);
    let mut out = Vec::new();
    for (start_off, chunk) in primary {
        if total_len > threshold_bytes && chunk.len() > max_single {
            split_oversized_chapter(chunk, start_off, chunk_target_bytes.max(2048), &mut out);
        } else {
            out.push((start_off, chunk));
        }
    }
    if out.is_empty() {
        vec![(base_offset, "")]
    } else {
        out
    }
}

fn split_oversized_chapter<'a>(
    html: &'a str,
    base_offset: usize,
    target_bytes: usize,
    out: &mut Vec<(usize, &'a str)>,
) {
    let bytes = html.as_bytes();
    let mut seg_start = 0usize;
    let mut last_soft_break: Option<usize> = None;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            let chunk_len = i.saturating_sub(seg_start);
            if chunk_len >= target_bytes {
                let is_heading = bytes
                    .get(i + 1..i + 3)
                    .is_some_and(|h| matches!(h, [b'h' | b'H', b'1' | b'2']))
                    && matches!(bytes.get(i + 3), Some(b'>' | b' ' | b'\t' | b'\n' | b'\r'));
                if is_heading && html.is_char_boundary(i) {
                    let piece = &html[seg_start..i];
                    if !piece.trim().is_empty() {
                        out.push((base_offset + seg_start, piece));
                    }
                    seg_start = i;
                    last_soft_break = None;
                    i += 1;
                    continue;
                }
                if chunk_len >= target_bytes.saturating_mul(2) {
                    if let Some(bp) =
                        last_soft_break.filter(|&p| p > seg_start && html.is_char_boundary(p))
                    {
                        let piece = &html[seg_start..bp];
                        if !piece.trim().is_empty() {
                            out.push((base_offset + seg_start, piece));
                        }
                        seg_start = bp;
                        last_soft_break = None;
                    }
                }
            }
            if bytes
                .get(i..i + 4)
                .is_some_and(|h| h.eq_ignore_ascii_case(b"</p>"))
            {
                last_soft_break = Some(i + 4);
                i += 4;
                continue;
            }
            if bytes
                .get(i..i + 6)
                .is_some_and(|h| h.eq_ignore_ascii_case(b"</div>"))
            {
                last_soft_break = Some(i + 6);
                i += 6;
                continue;
            }
        }
        i += 1;
    }

    let tail = &html[seg_start..];
    if !tail.trim().is_empty() {
        out.push((base_offset + seg_start, tail));
    }
}

#[allow(clippy::too_many_arguments)]
fn rewrite_mobi_chapter_html(
    chapter_html: &str,
    active_idx: usize,
    all_chapters: &[(usize, &str)],
    file: &mut fs::File,
    records: &[(u64, u64)],
    first_image_index: Option<usize>,
    book_hex: Option<&str>,
    image_ext_cache: &mut HashMap<usize, Option<&'static str>>,
    allowed_asset_urls: &mut HashSet<String>,
) -> String {
    let bytes = chapter_html.as_bytes();
    let mut out = String::with_capacity(chapter_html.len() + 128);
    let mut cursor = 0usize;

    while cursor < bytes.len() {
        let Some(rel_lt) = find_byte(&bytes[cursor..], b'<') else {
            out.push_str(&chapter_html[cursor..]);
            break;
        };
        let lt = cursor + rel_lt;
        out.push_str(&chapter_html[cursor..lt]);

        if bytes.get(lt..lt + 4) == Some(b"<!--") {
            if let Some(end_rel) = find_subseq(&bytes[lt + 4..], b"-->") {
                let end = lt + 4 + end_rel + 3;
                out.push_str(&chapter_html[lt..end]);
                cursor = end;
                continue;
            }
            out.push_str(&chapter_html[lt..]);
            break;
        }

        let Some(gt) = find_gt_outside_quotes(bytes, lt + 1) else {
            out.push_str(&chapter_html[lt..]);
            break;
        };
        let tag_str = &chapter_html[lt..=gt];

        if is_tag_named(tag_str, "img") {
            if let Some(rewritten) = try_rewrite_img_tag(
                tag_str,
                file,
                records,
                first_image_index,
                book_hex,
                image_ext_cache,
                allowed_asset_urls,
            ) {
                out.push_str(&rewritten);
                cursor = gt + 1;
                continue;
            }
        } else if is_tag_named(tag_str, "a") {
            if let Some(rewritten) = try_rewrite_filepos_anchor(tag_str, active_idx, all_chapters) {
                out.push_str(&rewritten);
                cursor = gt + 1;
                continue;
            }
        }

        out.push_str(tag_str);
        cursor = gt + 1;
    }

    out
}

fn is_tag_named(tag: &str, name: &str) -> bool {
    let bytes = tag.as_bytes();
    let n = name.as_bytes();
    if bytes.len() < n.len() + 2 || bytes[0] != b'<' {
        return false;
    }
    if !bytes[1..1 + n.len()].eq_ignore_ascii_case(n) {
        return false;
    }
    matches!(
        bytes.get(1 + n.len()).copied(),
        Some(b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r')
    )
}

#[allow(clippy::too_many_arguments)]
fn try_rewrite_img_tag(
    tag: &str,
    file: &mut fs::File,
    records: &[(u64, u64)],
    first_image_index: Option<usize>,
    book_hex: Option<&str>,
    image_ext_cache: &mut HashMap<usize, Option<&'static str>>,
    allowed_asset_urls: &mut HashSet<String>,
) -> Option<String> {
    let (first_img, hex) = (first_image_index?, book_hex?);
    let one_based = extract_attr_ci(tag, "recindex")
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .or_else(|| {
            let src = extract_attr_ci(tag, "src")?.trim();
            let prefix = "kindle:embed:";
            let head = src.as_bytes().get(..prefix.len())?;
            if !head.eq_ignore_ascii_case(prefix.as_bytes()) {
                return None;
            }
            let rest = &src[prefix.len()..];
            let token = rest
                .split(['?', '#', '&', '/'])
                .next()
                .unwrap_or(rest)
                .trim();
            if token.is_empty() || !token.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return None;
            }
            usize::from_str_radix(token, 32).ok().filter(|&n| n >= 1)
        })?;

    let ext = probe_image_record_ext(file, records, first_img, one_based, image_ext_cache)?;
    let url = book_asset_url(hex, &format!("res/{one_based}.{ext}"));
    allowed_asset_urls.insert(url.clone());

    let alt = extract_attr_ci(tag, "alt").unwrap_or("");
    Some(format!(
        "<img src=\"{}\" alt=\"{}\">",
        escape_html(&url),
        escape_html(alt)
    ))
}

fn try_rewrite_filepos_anchor(
    tag: &str,
    active_idx: usize,
    all_chapters: &[(usize, &str)],
) -> Option<String> {
    let filepos_str = extract_attr_ci(tag, "filepos")?;
    let target_pos = filepos_str.trim().parse::<usize>().ok()?;
    let target_sec = all_chapters
        .iter()
        .rposition(|(start_off, _)| *start_off <= target_pos)
        .unwrap_or(0);
    let href = if target_sec == active_idx {
        format!("#mobi-sec-{target_sec}")
    } else {
        format!("#reed-epub-sec:{target_sec}:mobi-sec-{target_sec}")
    };
    Some(format!("<a href=\"{}\">", escape_html(&href)))
}

fn extract_attr_ci<'a>(tag: &'a str, target_name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let target = target_name.as_bytes();
    let mut i = 1usize;
    // Skip tag name.
    while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/') {
        i += 1;
    }
    while i < bytes.len() {
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'>' || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !matches!(bytes[i], b'=' | b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/')
        {
            i += 1;
        }
        let name_end = i;
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        let mut val_slice: Option<&str> = None;
        if bytes.get(i) == Some(&b'=') {
            i += 1;
            while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
                i += 1;
            }
            if let Some(&q @ (b'"' | b'\'')) = bytes.get(i) {
                i += 1;
                let vs = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let ve = i;
                if i < bytes.len() {
                    i += 1;
                }
                if tag.is_char_boundary(vs) && tag.is_char_boundary(ve) {
                    val_slice = Some(&tag[vs..ve]);
                }
            } else {
                let vs = i;
                while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | b'>') {
                    i += 1;
                }
                if tag.is_char_boundary(vs) && tag.is_char_boundary(i) {
                    val_slice = Some(&tag[vs..i]);
                }
            }
        }
        if bytes[name_start..name_end].eq_ignore_ascii_case(target) {
            return val_slice;
        }
    }
    None
}

fn probe_image_record_ext(
    file: &mut fs::File,
    records: &[(u64, u64)],
    first_img: usize,
    one_based: usize,
    cache: &mut HashMap<usize, Option<&'static str>>,
) -> Option<&'static str> {
    let rec_idx = first_img.checked_add(one_based.checked_sub(1)?)?;
    if let Some(&cached) = cache.get(&rec_idx) {
        return cached;
    }
    let ext = read_record_prefix(file, records, rec_idx, IMAGE_SNIFF_PREFIX_BYTES)
        .ok()
        .and_then(|head| sniff_raster_image_mime(&head).map(|(_, ext)| ext));
    cache.insert(rec_idx, ext);
    ext
}

fn is_html_tag_boundary(b: Option<u8>) -> bool {
    matches!(b, Some(b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r'))
}

fn find_closing_tag_ci(lower: &str, start: usize, tag_name: &str) -> Option<usize> {
    let needle = format!("</{tag_name}");
    let bytes = lower.as_bytes();
    let mut search = start;
    while let Some(rel) = lower[search..].find(&needle) {
        let pos = search + rel;
        let mut cur = pos + needle.len();
        while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
            cur += 1;
        }
        if bytes.get(cur) == Some(&b'>') {
            return Some(cur + 1);
        }
        search = pos + needle.len();
    }
    None
}

fn strip_non_content_html_blocks(html: &str) -> Cow<'_, str> {
    let lower = html.to_ascii_lowercase();
    if !lower.contains("<!--")
        && !lower.contains("<script")
        && !lower.contains("<style")
        && !lower.contains("<svg")
    {
        return Cow::Borrowed(html);
    }
    let bytes = lower.as_bytes();
    let mut out = String::with_capacity(html.len());
    let mut copied_until = 0usize;
    let mut i = 0usize;
    'scan: while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            out.push_str(&html[copied_until..i]);
            if let Some(rel_end) = lower[i + 4..].find("-->") {
                i = i + 4 + rel_end + 3;
            } else {
                i = bytes.len();
            }
            copied_until = i;
            out.push(' ');
            continue;
        }
        for raw_tag in ["script", "style"] {
            let plen = 1 + raw_tag.len();
            if bytes[i + 1..].starts_with(raw_tag.as_bytes())
                && is_html_tag_boundary(bytes.get(i + plen).copied())
            {
                if let Some(open_gt) = find_gt_outside_quotes(bytes, i + plen) {
                    out.push_str(&html[copied_until..i]);
                    if html[i..open_gt].trim_end().ends_with('/') {
                        i = open_gt + 1;
                    } else if let Some(close_end) =
                        find_closing_tag_ci(&lower, open_gt + 1, raw_tag)
                    {
                        i = close_end;
                    } else {
                        i = bytes.len();
                    }
                    copied_until = i;
                    out.push(' ');
                    continue 'scan;
                }
            }
        }
        if bytes[i..].starts_with(b"<svg") && is_html_tag_boundary(bytes.get(i + 4).copied()) {
            if let Some(open_gt) = find_gt_outside_quotes(bytes, i + 4) {
                out.push_str(&html[copied_until..i]);
                if html[i..open_gt].trim_end().ends_with('/') {
                    i = open_gt + 1;
                } else {
                    let mut depth = 1usize;
                    let mut scan = open_gt + 1;
                    let mut end_pos = bytes.len();
                    while scan < bytes.len() {
                        if bytes[scan] != b'<' {
                            scan += 1;
                            continue;
                        }
                        if bytes[scan..].starts_with(b"<!--") {
                            if let Some(rel_end) = lower[scan + 4..].find("-->") {
                                scan = scan + 4 + rel_end + 3;
                                continue;
                            }
                            break;
                        }
                        if bytes[scan..].starts_with(b"<svg")
                            && is_html_tag_boundary(bytes.get(scan + 4).copied())
                        {
                            if let Some(nested_gt) = find_gt_outside_quotes(bytes, scan + 4) {
                                if !html[scan..nested_gt].trim_end().ends_with('/') {
                                    depth += 1;
                                }
                                scan = nested_gt + 1;
                                continue;
                            }
                            break;
                        }
                        if bytes[scan..].starts_with(b"</svg") {
                            let mut cur = scan + 5;
                            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                                cur += 1;
                            }
                            if bytes.get(cur) == Some(&b'>') {
                                depth = depth.saturating_sub(1);
                                scan = cur + 1;
                                if depth == 0 {
                                    end_pos = scan;
                                    break;
                                }
                                continue;
                            }
                        }
                        scan += 1;
                    }
                    i = end_pos;
                }
                copied_until = i;
                out.push(' ');
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&html[copied_until..]);
    Cow::Owned(out)
}

fn extract_lightweight_headings(html: &str, section_index: usize) -> Vec<TocItem> {
    let mut items = Vec::new();
    let mut anchorizer = comrak::Anchorizer::new();
    let bytes = html.as_bytes();
    let mut i = 0usize;
    let mut line_num = 1usize;

    while i < bytes.len() {
        let Some(rel_lt) = find_byte(&bytes[i..], b'<') else {
            break;
        };
        let lt = i + rel_lt;
        line_num += bytes[i..lt].iter().filter(|&&b| b == b'\n').count();
        if let (Some(b'h' | b'H'), Some(lvl_b @ b'1'..=b'6')) =
            (bytes.get(lt + 1).copied(), bytes.get(lt + 2).copied())
        {
            let after = bytes.get(lt + 3).copied();
            if matches!(after, Some(b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r')) {
                if let Some(open_end) = find_gt_outside_quotes(bytes, lt + 3) {
                    let close_tag = [b'<', b'/', b'h', lvl_b];
                    if let Some(close_pos) = find_close_heading_ci(bytes, open_end + 1, &close_tag)
                    {
                        if html.is_char_boundary(open_end + 1) && html.is_char_boundary(close_pos) {
                            let text = strip_html_to_plain_text(&html[open_end + 1..close_pos]);
                            let title = text.split_whitespace().collect::<Vec<_>>().join(" ");
                            if !title.is_empty() {
                                let slug = anchorizer.anchorize(&title);
                                items.push(TocItem {
                                    id: format!("user-content-{slug}"),
                                    level: lvl_b - b'0',
                                    title,
                                    line: line_num,
                                    section_index: Some(section_index),
                                });
                            }
                        }
                        i = find_gt_outside_quotes(bytes, close_pos + 4)
                            .map_or(bytes.len(), |p| p + 1);
                        continue;
                    }
                }
            }
        }
        i = lt + 1;
    }
    items
}

fn find_close_heading_ci(bytes: &[u8], from: usize, close_prefix: &[u8; 4]) -> Option<usize> {
    let mut i = from;
    while i + 4 < bytes.len() {
        if bytes[i..i + 4].eq_ignore_ascii_case(close_prefix)
            && matches!(bytes.get(i + 4), Some(b'>' | b' ' | b'\t' | b'\n' | b'\r'))
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn sanitize_mobi_html(raw_html: &str, allowed_asset_urls: &HashSet<String>) -> String {
    let allowed_imgs = allowed_asset_urls.clone();
    let mut builder = Builder::default();
    builder
        .add_clean_content_tags([
            "script", "style", "iframe", "object", "embed", "applet", "textarea", "select",
            "button", "noscript", "template", "svg", "head", "title", "meta", "link", "base",
        ])
        .add_tags([
            "section",
            "div",
            "span",
            "u",
            "s",
            "sub",
            "sup",
            "figure",
            "figcaption",
            "ruby",
            "rt",
            "rp",
            "hr",
            "br",
        ])
        .add_generic_attributes(["id"])
        .add_tag_attributes("a", ["href"])
        .add_tag_attributes("img", ["src", "alt", "width", "height"])
        .add_tag_attributes("ol", ["start"])
        .add_tag_attributes("td", ["colspan", "rowspan"])
        .add_tag_attributes("th", ["colspan", "rowspan"])
        .add_allowed_classes("div", ["mobi-section-anchor"])
        .add_allowed_classes("p", ["mobi-book-meta"])
        .add_allowed_classes("figure", ["mobi-cover"])
        .url_schemes(HashSet::from(["http", "https", "mailto", "bookasset"]))
        .url_relative(UrlRelative::PassThrough)
        .link_rel(None)
        .attribute_filter(move |element, attribute, value| -> Option<Cow<'_, str>> {
            if attribute == "id" {
                let trimmed = value.trim();
                if trimmed.is_empty()
                    || matches!(trimmed, "app" | "close-dialog-title" | "close-dialog-desc")
                    || trimmed.starts_with("reed-mmd-")
                    || trimmed.starts_with("dreed-mmd-")
                {
                    return None;
                }
                return Some(Cow::Borrowed(trimmed));
            }
            if element == "a" && attribute == "href" {
                if contains_control_or_url_ws(value) {
                    return None;
                }
                let trimmed = value.trim();
                if trimmed.is_empty()
                    || is_protocol_relative_or_backslash_url(trimmed)
                    || is_internal_protocol_url(trimmed)
                {
                    return None;
                }
                if trimmed.starts_with('#') {
                    return Some(Cow::Borrowed(trimmed));
                }
                if has_url_scheme(trimmed) {
                    let parsed = ammonia::Url::parse(trimmed).ok()?;
                    return matches!(parsed.scheme(), "http" | "https" | "mailto")
                        .then_some(Cow::Borrowed(trimmed));
                }
                return None;
            }
            if element == "img" && attribute == "src" {
                let trimmed = value.trim();
                return allowed_imgs
                    .contains(trimmed)
                    .then_some(Cow::Borrowed(trimmed));
            }
            Some(Cow::Borrowed(value))
        });

    builder.clean(raw_html).to_string()
}

fn find_byte(haystack: &[u8], needle: u8) -> Option<usize> {
    haystack.iter().position(|&b| b == needle)
}

fn find_subseq(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn find_gt_outside_quotes(bytes: &[u8], from: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, &b) in bytes.get(from..)?.iter().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(from + idx),
            None => {}
        }
    }
    None
}

fn read_u16_be(bytes: &[u8], off: usize) -> Result<u16, CoreError> {
    let s = bytes
        .get(off..off + 2)
        .ok_or_else(|| CoreError::Render("MOBI 数据截断（u16）。".to_string()))?;
    Ok(u16::from_be_bytes([s[0], s[1]]))
}

fn read_u32_be(bytes: &[u8], off: usize) -> Result<u32, CoreError> {
    let s = bytes
        .get(off..off + 4)
        .ok_or_else(|| CoreError::Render("MOBI 数据截断（u32）。".to_string()))?;
    Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Result<u32, CoreError> {
    let s = bytes
        .get(off..off + 4)
        .ok_or_else(|| CoreError::Render("MOBI 数据截断（u32 le）。".to_string()))?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn text_limit_err(size_bytes: usize, max_bytes: usize) -> CoreError {
    CoreError::FileTooLarge {
        path: "MOBI decompressed text".to_string(),
        size_bytes: size_bytes as u64,
        limit_bytes: max_bytes as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;

    fn build_exth(entries: &[(u32, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (t, data) in entries {
            body.extend_from_slice(&t.to_be_bytes());
            body.extend_from_slice(&((8 + data.len()) as u32).to_be_bytes());
            body.extend_from_slice(data);
        }
        let mut out = Vec::with_capacity(12 + body.len());
        out.extend_from_slice(b"EXTH");
        out.extend_from_slice(&((12 + body.len()) as u32).to_be_bytes());
        out.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        out.extend_from_slice(&body);
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn build_mobi_record0(
        compression: u16,
        text_length: u32,
        text_record_count: u16,
        encryption: u16,
        version: u32,
        first_image_index: u32,
        huff_off: u32,
        huff_count: u32,
        fdst_index: Option<u32>,
        extra_flags: u32,
        full_name: &str,
        exth_entries: &[(u32, &[u8])],
    ) -> Vec<u8> {
        let header_len = 232usize;
        let mut rec = vec![0u8; 16 + header_len];
        rec[0..2].copy_from_slice(&compression.to_be_bytes());
        rec[4..8].copy_from_slice(&text_length.to_be_bytes());
        rec[8..10].copy_from_slice(&text_record_count.to_be_bytes());
        rec[12..14].copy_from_slice(&encryption.to_be_bytes());

        rec[16..20].copy_from_slice(b"MOBI");
        rec[20..24].copy_from_slice(&(header_len as u32).to_be_bytes());
        rec[28..32].copy_from_slice(&65001u32.to_be_bytes()); // UTF-8
        rec[36..40].copy_from_slice(&version.to_be_bytes());
        rec[108..112].copy_from_slice(&first_image_index.to_be_bytes());
        rec[112..116].copy_from_slice(&huff_off.to_be_bytes());
        rec[116..120].copy_from_slice(&huff_count.to_be_bytes());
        if !exth_entries.is_empty() {
            rec[128..132].copy_from_slice(&0x40u32.to_be_bytes());
        }
        rec[192..196].copy_from_slice(&fdst_index.unwrap_or(u32::MAX).to_be_bytes());
        rec[240..244].copy_from_slice(&extra_flags.to_be_bytes());

        if !exth_entries.is_empty() {
            rec.extend_from_slice(&build_exth(exth_entries));
        }

        let name_off = rec.len() as u32;
        let name_bytes = full_name.as_bytes();
        rec.extend_from_slice(name_bytes);
        rec[84..88].copy_from_slice(&name_off.to_be_bytes());
        rec[88..92].copy_from_slice(&(name_bytes.len() as u32).to_be_bytes());
        rec
    }

    fn write_palmdb(path: &Path, db_name: &str, records: &[Vec<u8>]) {
        let mut hdr = vec![0u8; 78];
        let name_b = db_name.as_bytes();
        let copy_n = name_b.len().min(31);
        hdr[..copy_n].copy_from_slice(&name_b[..copy_n]);
        hdr[60..64].copy_from_slice(b"BOOK");
        hdr[64..68].copy_from_slice(b"MOBI");
        hdr[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());

        let mut offset = (78 + records.len() * 8) as u32;
        let mut table = Vec::with_capacity(records.len() * 8);
        for (idx, rec) in records.iter().enumerate() {
            table.extend_from_slice(&offset.to_be_bytes());
            table.push(0);
            table.extend_from_slice(&(idx as u32).to_be_bytes()[1..4]);
            offset += rec.len() as u32;
        }

        let mut file = fs::File::create(path).unwrap();
        file.write_all(&hdr).unwrap();
        file.write_all(&table).unwrap();
        for rec in records {
            file.write_all(rec).unwrap();
        }
    }

    fn encode_palmdoc_literal_only(input: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(input.len() + input.len() / 8 + 4);
        let mut i = 0;
        while i < input.len() {
            let chunk = (input.len() - i).min(8);
            out.push(chunk as u8);
            out.extend_from_slice(&input[i..i + chunk]);
            i += chunk;
        }
        out
    }

    #[test]
    fn parses_mobi6_lz77_metadata_chapters_images_filepos_and_xss() {
        let ch2_marker = "<h2>第二章 结尾</h2><p>SecretNeedleMobi 章节内容</p>";
        let raw_prefix =
            "<html><body><h1>第一章 开始</h1><p>正文内容 <img recindex=\"00001\" alt=\"插图\"> <script>alert(1)</script> ";
        let link_placeholder = "<a filepos=\"0000000000\">跳到第二章</a></p><mbp:pagebreak/>";
        let target_offset = raw_prefix.len() + link_placeholder.len();
        let link_real =
            format!("<a filepos=\"{target_offset:010}\">跳到第二章</a></p><mbp:pagebreak/>");
        let full_html = format!("{raw_prefix}{link_real}{ch2_marker}</body></html>");
        let full_bytes = full_html.as_bytes();
        let compressed = encode_palmdoc_literal_only(full_bytes);

        let png = b"\x89PNG\r\n\x1a\nMOBI_PNG_DATA".to_vec();
        let title_utf8 = "留白测试电子书";
        let author_utf8 = "林间作者";
        let rec0 = build_mobi_record0(
            2, // PalmDOC LZ77
            full_bytes.len() as u32,
            1,
            0,
            6,
            2, // record 2 is first image
            0,
            0,
            None,
            0,
            "FallbackName",
            &[
                (503, title_utf8.as_bytes()),
                (100, author_utf8.as_bytes()),
                (201, &0u32.to_be_bytes()),
            ],
        );

        let temp = TempDir::new().unwrap();
        let path = temp.path().join("demo.mobi");
        write_palmdb(&path, "demo", &[rec0, compressed, png]);
        let path = crate::workspace::canonical_display_path(&path);
        let asset_root = crate::workspace::canonical_display_path(temp.path());

        let doc0 = parse_mobi_file(&path, Some(0), Some(&asset_root)).expect("parse mobi ch0");
        assert_eq!(doc0.format, DocumentFormat::Mobi);
        assert_eq!(doc0.title, title_utf8);
        assert!(doc0.html.contains("作者：林间作者"));
        assert!(!doc0.html.contains("<script"));
        assert!(!doc0.html.contains("alert(1)"));
        assert!(doc0.html.contains("res/1.png"));
        assert!(doc0.html.contains("href=\"#reed-epub-sec:1:mobi-sec-1\""));
        let sec0 = doc0.section.expect("should paginate");
        assert_eq!(sec0.total, 2);
        assert_eq!(sec0.index, 0);

        let doc1 = parse_mobi_file(&path, Some(1), Some(&asset_root)).expect("parse mobi ch1");
        assert!(doc1.html.contains("SecretNeedleMobi"));

        // Verify direct asset extraction.
        let asset = read_mobi_archive_asset_with_limit(&path, "res/1.png", 1024 * 1024)
            .expect("mobi png asset");
        assert_eq!(asset.mime_type, "image/png");
        assert!(asset.bytes.starts_with(b"\x89PNG"));
        let cover = extract_mobi_cover_image(&path, 1024 * 1024)
            .expect("extract cover")
            .expect("should have cover");
        assert_eq!(cover.mime_type, "image/png");
        assert!(cover.bytes.starts_with(b"\x89PNG"));
        assert!(read_mobi_archive_asset_with_limit(&path, "res/0.png", 1024).is_err());
        assert!(read_mobi_archive_asset_with_limit(&path, "../secret.png", 1024).is_err());
        assert!(read_mobi_archive_asset_with_limit(&path, "res/1.svg", 1024).is_err());

        // Search extraction alignment.
        let (s_title, sections, _) = extract_mobi_searchable_sections(&path, &|| false).unwrap();
        assert_eq!(s_title, title_utf8);
        assert_eq!(sections.len(), 2);
        assert!(sections[1].text.contains("SecretNeedleMobi"));
    }

    #[test]
    fn parses_combo_kf8_with_fdst_trim_and_kindle_embed_image() {
        let html_flow = "<html><body><h1>KF8 Heading</h1><p><img src=\"kindle:embed:0001?mime=image/png\" alt=\"KImg\"></p></body></html>";
        let css_flow = "body { color: red; SECRET_CSS_MARKER }";
        let combined = format!("{html_flow}{css_flow}");
        let mut fdst = Vec::new();
        fdst.extend_from_slice(b"FDST");
        fdst.extend_from_slice(&12u32.to_be_bytes());
        fdst.extend_from_slice(&2u32.to_be_bytes());
        fdst.extend_from_slice(&0u32.to_be_bytes());
        fdst.extend_from_slice(&(html_flow.len() as u32).to_be_bytes());
        fdst.extend_from_slice(&(html_flow.len() as u32).to_be_bytes());
        fdst.extend_from_slice(&(combined.len() as u32).to_be_bytes());

        let rec0 = build_mobi_record0(
            1,
            0,
            0,
            0,
            6,
            u32::MAX,
            0,
            0,
            None,
            0,
            "LegacyMOBI6",
            &[(121, &1u32.to_be_bytes()), (503, b"Combo KF8 Book")],
        );
        let kf8_hdr = build_mobi_record0(
            1,
            combined.len() as u32,
            1,
            0,
            8,
            3, // relative to base_record=1 -> record 4
            0,
            0,
            Some(2), // relative to base_record=1 -> record 3
            0,
            "KF8Book",
            &[],
        );
        let png = b"\x89PNG\r\n\x1a\nKF8".to_vec();

        let temp = TempDir::new().unwrap();
        let path = temp.path().join("combo.azw3");
        write_palmdb(
            &path,
            "combo",
            &[rec0, kf8_hdr, combined.into_bytes(), fdst, png],
        );

        let doc = parse_mobi_file(&path, Some(0), Some(temp.path())).expect("parse combo azw3");
        assert_eq!(doc.title, "Combo KF8 Book");
        assert_eq!(doc.dialect.id, "azw3");
        assert!(doc.html.contains("KF8 Heading"));
        assert!(doc.html.contains("res/1.png"));
        assert!(!doc.html.contains("SECRET_CSS_MARKER"));
    }

    #[test]
    fn strips_extra_record_data_flags_safely_across_utf8_records() {
        // Multi-byte Chinese text split across two records with trailing overlap & bit-1 entry.
        let part1 = "你好世界".as_bytes();
        let mut r1 = part1.to_vec();
        // Bit 0 multibyte overlap (innermost trailing section): last byte `0x01` -> `(1 & 3) + 1 = 2` bytes.
        r1.extend_from_slice(&[0xEE, 0x01]);
        // Bit 1 extra data (outermost trailing section, stripped first): 3 bytes ending with VWI `0x83` (size=3).
        r1.extend_from_slice(&[0xAA, 0xBB, 0x83]);

        let rec0 = build_mobi_record0(
            1,
            part1.len() as u32,
            1,
            0,
            6,
            u32::MAX,
            0,
            0,
            None,
            0b11, // bits 0 and 1
            "FlagsTest",
            &[],
        );

        let temp = TempDir::new().unwrap();
        let path = temp.path().join("flags.mobi");
        write_palmdb(&path, "flags", &[rec0, r1]);

        let doc = parse_mobi_file(&path, None, Some(temp.path())).expect("parse flags mobi");
        assert!(doc.html.contains("你好世界"));
    }

    #[test]
    fn huff_cdic_decompresses_and_guards_depth_cycles() {
        // Build minimal HUFF + CDIC where every 1-bit code `0` maps to phrase 0 ("OK").
        let mut huff = vec![0u8; 24 + 256 * 4 + 32 * 8];
        huff[0..4].copy_from_slice(b"HUFF");
        huff[16..20].copy_from_slice(&24u32.to_be_bytes());
        huff[20..24].copy_from_slice(&((24 + 256 * 4) as u32).to_be_bytes());
        // dict1 entries: codelen=1, term=1 (0x80), maxcode=0 -> ((0 << 8) | 0x81)
        for i in 0..256 {
            let off = 24 + i * 4;
            huff[off..off + 4].copy_from_slice(&0x81u32.to_le_bytes());
        }

        let mut cdic = vec![0u8; 16 + 2 + 4];
        cdic[0..4].copy_from_slice(b"CDIC");
        cdic[4..8].copy_from_slice(&16u32.to_be_bytes());
        cdic[8..12].copy_from_slice(&1u32.to_be_bytes());
        cdic[12..16].copy_from_slice(&1u32.to_be_bytes());
        cdic[16..18].copy_from_slice(&2u16.to_be_bytes()); // offset relative to 16
        cdic[18..20].copy_from_slice(&0x8002u16.to_be_bytes()); // terminal, len=2
        cdic[20..22].copy_from_slice(b"OK");

        let rec0 = build_mobi_record0(
            17480,
            16,
            1,
            0,
            6,
            u32::MAX,
            2, // HUFF starts at record 2
            2, // HUFF + 1 CDIC
            None,
            0,
            "HuffTest",
            &[],
        );

        let temp = TempDir::new().unwrap();
        let ok_path = temp.path().join("huff_ok.mobi");
        write_palmdb(
            &ok_path,
            "huff",
            &[rec0.clone(), vec![0x00u8], huff.clone(), cdic],
        );
        let doc = parse_mobi_file(&ok_path, None, Some(temp.path())).expect("huff ok");
        assert!(doc.html.contains("OKOKOKOKOKOKOKOK"));

        // Non-terminal self-referential phrase -> must fail cleanly with depth guard error.
        let mut bad_cdic = vec![0u8; 16 + 2 + 3];
        bad_cdic[0..4].copy_from_slice(b"CDIC");
        bad_cdic[4..8].copy_from_slice(&16u32.to_be_bytes());
        bad_cdic[8..12].copy_from_slice(&1u32.to_be_bytes());
        bad_cdic[12..16].copy_from_slice(&1u32.to_be_bytes());
        bad_cdic[16..18].copy_from_slice(&2u16.to_be_bytes());
        bad_cdic[18..20].copy_from_slice(&0x0001u16.to_be_bytes()); // non-terminal, len=1
        bad_cdic[20] = 0x00;

        let bad_path = temp.path().join("huff_cycle.mobi");
        write_palmdb(&bad_path, "huff", &[rec0, vec![0x00u8], huff, bad_cdic]);
        let err = parse_mobi_file(&bad_path, None, Some(temp.path())).unwrap_err();
        assert!(err.to_string().contains("深度"));
    }

    #[test]
    fn rejects_drm_encrypted_mobi_and_non_image_assets() {
        let drm_rec0 = build_mobi_record0(2, 10, 1, 2, 6, u32::MAX, 0, 0, None, 0, "DRMBook", &[]);
        let temp = TempDir::new().unwrap();
        let drm_path = temp.path().join("drm.mobi");
        write_palmdb(&drm_path, "drm", &[drm_rec0, b"secret".to_vec()]);
        let err = parse_mobi_file(&drm_path, None, Some(temp.path())).unwrap_err();
        assert!(err.to_string().contains("DRM"));

        let rec0 = build_mobi_record0(1, 5, 1, 0, 6, 2, 0, 0, None, 0, "NoImg", &[]);
        let not_img_path = temp.path().join("noimg.mobi");
        write_palmdb(
            &not_img_path,
            "noimg",
            &[rec0, b"hello".to_vec(), b"<svg></svg>".to_vec()],
        );
        assert!(read_mobi_archive_asset_with_limit(&not_img_path, "res/1.svg", 1024).is_err());
        assert!(read_mobi_archive_asset_with_limit(&not_img_path, "res/1.png", 1024).is_err());
    }

    #[test]
    fn tight_bmp_sniffing_and_combo_kf8_cover_provenance() {
        // Short ASCII starting with "BM" must NOT be misclassified as BMP.
        assert!(sniff_raster_image_mime(b"BMhello").is_none());
        let mut fake_bmp = vec![0u8; 26];
        fake_bmp[0..2].copy_from_slice(b"BM");
        fake_bmp[14..18].copy_from_slice(&999u32.to_le_bytes());
        assert!(sniff_raster_image_mime(&fake_bmp).is_none());
        let mut valid_bmp = vec![0u8; 26];
        valid_bmp[0..2].copy_from_slice(b"BM");
        valid_bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        assert_eq!(
            sniff_raster_image_mime(&valid_bmp),
            Some(("image/bmp", "bmp"))
        );

        // Combo MOBI6 + KF8 where KF8 has no EXTH 201 and rec0 points to its own PNG at record 2.
        let png_bytes: &[u8] = &[
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R',
        ];
        let boundary = 3u32;
        let kf8_text = b"<html><body><p>KF8</p></body></html>";
        let mobi6_text = b"<html><body><p>M6</p></body></html>";
        let rec0 = build_mobi_record0(
            1,
            mobi6_text.len() as u32,
            1,
            0,
            6,
            2, // rec0 image base = 2 (png_bytes)
            0,
            0,
            None,
            0,
            "Combo",
            &[
                (121, &boundary.to_be_bytes()),
                (201, &0u32.to_be_bytes()), // rec0 cover offset = 0 -> record 2
            ],
        );
        // KF8 header at record 3 with its own image base pointing to a non-raster record (record 5)
        // and NO EXTH 201 cover offset.
        let kf8_rec = build_mobi_record0(
            1,
            kf8_text.len() as u32,
            1,
            0,
            8,
            5, // KF8 image base = 5 (non-raster bytes)
            0,
            0,
            None,
            0,
            "ComboKF8",
            &[],
        );
        let temp = TempDir::new().unwrap();
        let combo_path = temp.path().join("combo.mobi");
        write_palmdb(
            &combo_path,
            "combo",
            &[
                rec0,
                mobi6_text.to_vec(),
                png_bytes.to_vec(),
                kf8_rec,
                kf8_text.to_vec(),
                b"NOT_AN_IMAGE".to_vec(),
            ],
        );
        let combo_path = crate::workspace::canonical_display_path(&combo_path);
        let cover = extract_mobi_cover_image(&combo_path, 1024 * 1024)
            .unwrap()
            .expect("combo should fall back cleanly to rec0 image base + offset");
        assert_eq!(cover.mime_type, "image/png");
        assert_eq!(cover.bytes, png_bytes);
    }

    #[test]
    fn huff_cdic_dict2_non_terminal_and_dag_step_budget_guards() {
        // Build HUFF where top8 0x00..0x7F -> 1-bit terminal code 0 -> phrase 0 ("A").
        // top8 0x80..0xFF -> non-terminal lookup into dict2:
        //   codelen=9,  prefix=0x100 (binary 1_0000_0000) -> dict2[8] = (0x100, 0x100) -> idx 0? no, use phrase 1!
        //   So dict2[8] = (0x100, 0x101) => idx = 0x101 - 0x100 = 1 ("LONG9").
        //   codelen=12, prefix=0xFFF? Make 1_0000_0001_... wait: keep prefixes disjoint:
        //     top8 >= 0x80 and top8 <= 0xBF -> 9-bit prefix in [0x100, 0x17F], test 0x100 => phrase 1 ("LONG9").
        //     top8 >= 0xC0 -> 12-bit prefix in [0xC00, 0xFFF], test 0xC00 => phrase 2 ("LONG12").
        //     Let's put codelen=9 mincode=0x100, maxcode=0x101 (so top8=0x80 matches 9-bit, top8=0xFF has prefix < 0x100? No!).
        // Remember MOBI canonical order: shorter codes occupy HIGH range, longer codes occupy LOW range.
        // So:
        //   1-bit term: 1 -> prefix 1 (top8 >= 0x80), idx = 0 ("A").
        //   9-bit !term: 0_1000_0000 (0x080) -> dict2[8] = (0x080, 0x081) => idx = 1 ("NINE").
        //   12-bit !term: 0_0100_0000_000 (0x0200) -> dict2[11] = (0x0200, 0x0202) => idx = 2 ("TWELVE").
        //   32-bit !term: 0x0000_0001 -> dict2[31] = (0x0000_0001, 0x0000_0004) => idx = 3 ("THIRTYTWO").
        let mut huff = vec![0u8; 24 + 256 * 4 + 32 * 8];
        huff[0..4].copy_from_slice(b"HUFF");
        huff[16..20].copy_from_slice(&24u32.to_be_bytes());
        let off2 = 24 + 256 * 4;
        huff[20..24].copy_from_slice(&(off2 as u32).to_be_bytes());
        for i in 0..256 {
            let off = 24 + i * 4;
            let entry = if i >= 0x80 {
                // 1-bit terminal code `1`, maxcode=1 -> idx = 1 - 1 = 0
                (1u32 << 8) | 0x81u32
            } else {
                // non-terminal, start searching dict2 at codelen = 9
                9u32
            };
            huff[off..off + 4].copy_from_slice(&entry.to_le_bytes());
        }
        // dict2[0..8] unused (mincode = u32::MAX so codelen=9 is hit immediately)
        for i in 0..32 {
            let (min_c, max_c) = match i + 1 {
                9 => (0x0080u32, 0x0081u32),
                12 => (0x0200u32, 0x0202u32),
                32 => (0x0000_0001u32, 0x0000_0004u32),
                _ => (u32::MAX, u32::MAX),
            };
            let o = off2 + i * 8;
            huff[o..o + 4].copy_from_slice(&min_c.to_le_bytes());
            huff[o + 4..o + 8].copy_from_slice(&max_c.to_le_bytes());
        }

        // Build CDIC with 4 terminal phrases: 0="A", 1="NINE", 2="TWELVE", 3="THIRTYTWO".
        let phrases_data: &[&[u8]] = &[b"A", b"NINE", b"TWELVE", b"THIRTYTWO"];
        let mut cdic = Vec::new();
        cdic.extend_from_slice(b"CDIC");
        cdic.extend_from_slice(&16u32.to_be_bytes());
        cdic.extend_from_slice(&(phrases_data.len() as u32).to_be_bytes());
        cdic.extend_from_slice(&4u32.to_be_bytes());
        let table_len = phrases_data.len() * 2;
        let mut body = Vec::new();
        let mut offsets = Vec::new();
        for p in phrases_data {
            offsets.push((table_len + body.len()) as u16);
            body.extend_from_slice(&(0x8000u16 | p.len() as u16).to_be_bytes());
            body.extend_from_slice(p);
        }
        for o in offsets {
            cdic.extend_from_slice(&o.to_be_bytes());
        }
        cdic.extend_from_slice(&body);

        // Bitstream:
        //   9-bit  0_1000_0000 (0x080) -> "NINE"
        //   12-bit 0_0100_0000_000 (0x0200) -> "TWELVE"
        //   32-bit 0x0000_0001 -> "THIRTYTWO"
        //   1-bit  1 -> "A"
        // Total = 54 bits (pad remaining 2 bits with 0s, which are incomplete).
        let bits: u64 = (0x080u64 << (64 - 9))
            | (0x0200u64 << (64 - 21))
            | (0x0000_0001u64 << (64 - 53))
            | (1u64 << (64 - 54));
        let stream = bits.to_be_bytes()[..7].to_vec(); // 56 bits

        let rec0 = build_mobi_record0(
            17480,
            64,
            1,
            0,
            6,
            u32::MAX,
            2,
            2,
            None,
            0,
            "Dict2Test",
            &[],
        );
        let temp = TempDir::new().unwrap();
        let ok_path = temp.path().join("dict2.mobi");
        // For the 12-bit prefix 0x0200, its 9-bit prefix is 0x040 < 0x080 (so codelen=9 doesn't match)
        // and its 12-bit prefix is 0x200 >= 0x200 (so codelen=12 matches!).
        // For the 32-bit prefix 0x0000_0001, its 9-bit and 12-bit prefixes are 0 < mincode, so it
        // advances cleanly to codelen=32.
        // Trailing 2 padding bits (00) have top32=0x0000_0000 < 0x0000_0001, so stop cleanly before
        // trailing partial bits by appending one more 1-bit code OR setting stream to 56 bits with trailing 1s.
        let mut padded_stream = stream;
        padded_stream[6] |= 0x03; // trailing 2 bits = `11` (two valid 1-bit `1` codes -> "AA")
        write_palmdb(
            &ok_path,
            "dict2",
            &[rec0.clone(), padded_stream, huff.clone(), cdic],
        );
        let doc = parse_mobi_file(&ok_path, None, Some(temp.path())).expect("dict2 decode");
        assert!(
            doc.html.contains("NINETWELVETHIRTYTWOAAA"),
            "unexpected html: {}",
            doc.html
        );

        // Verify zero-length terminal DAG recursion bomb is stopped by step budget.
        let mut dag_huff = vec![0u8; 24 + 256 * 4 + 32 * 8];
        dag_huff[0..4].copy_from_slice(b"HUFF");
        dag_huff[16..20].copy_from_slice(&24u32.to_be_bytes());
        dag_huff[20..24].copy_from_slice(&(off2 as u32).to_be_bytes());
        for i in 0..256 {
            let off = 24 + i * 4;
            // 5-bit terminal code; set maxcode = 2 * code5 so idx = maxcode - r = code5 (0..31).
            let code5 = (i >> 3) as u32;
            let entry = ((code5 * 2) << 8) | 0x85u32;
            dag_huff[off..off + 4].copy_from_slice(&entry.to_le_bytes());
        }
        // Build 30-level DAG where phrase 0 is 0-byte terminal, phrase k>0 expands to 4 copies of phrase k-1.
        let levels = 30usize;
        let mut dag_cdic = Vec::new();
        dag_cdic.extend_from_slice(b"CDIC");
        dag_cdic.extend_from_slice(&16u32.to_be_bytes());
        dag_cdic.extend_from_slice(&(levels as u32).to_be_bytes());
        dag_cdic.extend_from_slice(&5u32.to_be_bytes());
        let tbl_len = levels * 2;
        let mut d_body = Vec::new();
        let mut d_offs = Vec::new();
        for k in 0..levels {
            d_offs.push((tbl_len + d_body.len()) as u16);
            if k == 0 {
                d_body.extend_from_slice(&0x8000u16.to_be_bytes()); // 0-byte terminal
            } else {
                // 4 copies of 5-bit code for (k-1) = 20 bits -> 3 bytes.
                let prev = (k - 1) as u32;
                let packed = (prev << 27) | (prev << 22) | (prev << 17) | (prev << 12);
                d_body.extend_from_slice(&0x0003u16.to_be_bytes()); // non-terminal, len=3
                d_body.extend_from_slice(&packed.to_be_bytes()[..3]);
            }
        }
        for o in d_offs {
            dag_cdic.extend_from_slice(&o.to_be_bytes());
        }
        dag_cdic.extend_from_slice(&d_body);
        // Trigger top level (phrase 29).
        let trigger = vec![(29u8 << 3), 0x00];
        let dag_path = temp.path().join("dag_bomb.mobi");
        write_palmdb(&dag_path, "dag", &[rec0, trigger, dag_huff, dag_cdic]);
        let err = parse_mobi_file(&dag_path, None, Some(temp.path())).unwrap_err();
        assert!(err.to_string().contains("步骤"), "unexpected err: {err}");
    }

    #[test]
    fn huff_cdic_rejects_excessive_phrase_count_and_zero_len_non_terminal() {
        let mut huff = vec![0u8; 24 + 256 * 4 + 32 * 8];
        huff[0..4].copy_from_slice(b"HUFF");
        huff[16..20].copy_from_slice(&24u32.to_be_bytes());
        huff[20..24].copy_from_slice(&((24 + 256 * 4) as u32).to_be_bytes());

        // Zero-length non-terminal phrase must be rejected in load_huff_cdic.
        let mut zero_nt = vec![0u8; 16 + 2 + 2];
        zero_nt[0..4].copy_from_slice(b"CDIC");
        zero_nt[4..8].copy_from_slice(&16u32.to_be_bytes());
        zero_nt[8..12].copy_from_slice(&1u32.to_be_bytes());
        zero_nt[12..16].copy_from_slice(&1u32.to_be_bytes());
        zero_nt[16..18].copy_from_slice(&2u16.to_be_bytes());
        zero_nt[18..20].copy_from_slice(&0x0000u16.to_be_bytes()); // non-terminal, len=0

        let rec0 = build_mobi_record0(17480, 10, 1, 0, 6, u32::MAX, 2, 2, None, 0, "ZeroNT", &[]);
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("zero_nt.mobi");
        write_palmdb(
            &path,
            "zeront",
            &[rec0.clone(), vec![0u8], huff.clone(), zero_nt],
        );
        let err = parse_mobi_file(&path, None, Some(temp.path())).unwrap_err();
        assert!(err.to_string().contains("非终结"), "unexpected err: {err}");

        // Claiming > MAX_HUFF_PHRASES entries in CDIC must be rejected before allocating.
        let mut huge_cdic = vec![0u8; 16];
        huge_cdic[0..4].copy_from_slice(b"CDIC");
        huge_cdic[4..8].copy_from_slice(&16u32.to_be_bytes());
        huge_cdic[8..12].copy_from_slice(&((MAX_HUFF_PHRASES as u32) + 1).to_be_bytes());
        huge_cdic[12..16].copy_from_slice(&20u32.to_be_bytes());
        let huge_path = temp.path().join("huge_cdic.mobi");
        write_palmdb(&huge_path, "huge", &[rec0, vec![0u8], huff, huge_cdic]);
        let err2 = parse_mobi_file(&huge_path, None, Some(temp.path())).unwrap_err();
        assert!(
            err2.to_string().contains("词条总数"),
            "unexpected err: {err2}"
        );
    }

    #[test]
    fn embedded_bmp_combo_kf8_cover_and_non_content_stripping() {
        let temp = TempDir::new().unwrap();

        // Minimal 26-byte BMP header (BITMAPCOREHEADER size=12).
        let mut bmp = vec![0u8; 26];
        bmp[0..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&26u32.to_le_bytes());
        bmp[10..14].copy_from_slice(&26u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&12u32.to_le_bytes());
        bmp[18..20].copy_from_slice(&1u16.to_le_bytes());
        bmp[20..22].copy_from_slice(&1u16.to_le_bytes());

        // 1. Embedded BMP image resolves with 32-byte sniff prefix.
        let cover_zero = 0u32.to_be_bytes();
        let ch_bmp = b"<html><body><p>BMP test</p><img recindex=\"1\"/></body></html>".to_vec();
        let rec0_bmp = build_mobi_record0(
            1,
            ch_bmp.len() as u32,
            1,
            0,
            6,
            2,
            u32::MAX,
            u32::MAX,
            None,
            0,
            "BMPBook",
            &[(201, &cover_zero)],
        );
        let bmp_path = temp.path().join("bmp.mobi");
        write_palmdb(&bmp_path, "bmpbook", &[rec0_bmp, ch_bmp, bmp.clone()]);
        let bmp_path = crate::workspace::canonical_display_path(&bmp_path);
        let bmp_doc = parse_mobi_file(&bmp_path, None, Some(temp.path())).unwrap();
        assert!(
            bmp_doc.html.contains("res/1.bmp"),
            "html missing res/1.bmp: {}",
            bmp_doc.html
        );
        let bmp_asset = read_mobi_archive_asset_with_limit(&bmp_path, "res/1.bmp", 1024).unwrap();
        assert_eq!(bmp_asset.mime_type, "image/bmp");

        // 2. Combo KF8 inline cover falls back to rec/<abs_rec>.<ext> when cov_rec < effective_first_image.
        let png = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
        let mobi_text = b"<html><body><p>Legacy</p></body></html>".to_vec();
        let kf8_text = b"<html><body><h1>KF8 Start</h1><p>Content</p></body></html>".to_vec();
        let kf8_boundary = 3u32.to_be_bytes();
        let rec0_combo = build_mobi_record0(
            1,
            mobi_text.len() as u32,
            1,
            0,
            6,
            2,
            u32::MAX,
            u32::MAX,
            None,
            0,
            "ComboKF8",
            &[(121, &kf8_boundary), (201, &cover_zero)], // KF8 boundary at record 3, rec0 cover at record 2
        );
        let kf8_hdr = build_mobi_record0(
            1,
            kf8_text.len() as u32,
            1,
            0,
            8,
            2, // relative 3 + 2 = 5 (PNG), while rec0 cover at record 2 (BMP)
            u32::MAX,
            u32::MAX,
            None,
            0,
            "ComboKF8",
            &[],
        );
        let combo_path = temp.path().join("combo.azw3");
        // rec0, rec1=mobi_text, rec2=bmp(rec0 cover), rec3=kf8_hdr, rec4=kf8_text, rec5=png(kf8 first img)
        write_palmdb(
            &combo_path,
            "combo",
            &[
                rec0_combo,
                mobi_text,
                bmp.clone(),
                kf8_hdr,
                kf8_text,
                png.to_vec(),
            ],
        );
        let combo_path = crate::workspace::canonical_display_path(&combo_path);
        let asset_root = crate::workspace::canonical_display_path(temp.path());
        let combo_doc = parse_mobi_file(&combo_path, None, Some(&asset_root)).unwrap();
        assert!(
            combo_doc.html.contains("rec/2.bmp"),
            "expected inline rec/2.bmp cover, got: {}",
            combo_doc.html
        );
        let rec_asset = read_mobi_archive_asset_with_limit(&combo_path, "rec/2.bmp", 1024).unwrap();
        assert_eq!(rec_asset.mime_type, "image/bmp");
        assert!(read_mobi_archive_asset_with_limit(&combo_path, "rec/2.png", 1024).is_err());
        assert!(read_mobi_archive_asset_with_limit(&combo_path, "rec/3.bmp", 1024).is_err());

        // 3. Inactive chapter strips <style> & commented <h1>, and recognizes <h5>.
        let combined = b"<html><body><h1>Chapter One</h1><p>First</p><mbp:pagebreak/><style>.x{color:red}</style><!-- <h1>Fake</h1> --><h5>Subheading Five</h5><p>Second</p></body></html>".to_vec();
        let rec0_toc = build_mobi_record0(
            1,
            combined.len() as u32,
            1,
            0,
            6,
            u32::MAX,
            u32::MAX,
            u32::MAX,
            None,
            0,
            "TocStrip",
            &[],
        );
        let toc_path = temp.path().join("toc_strip.mobi");
        write_palmdb(&toc_path, "tocstrip", &[rec0_toc, combined]);
        let doc =
            parse_mobi_file_with_threshold(&toc_path, Some(0), Some(temp.path()), 64, 64).unwrap();
        let titles: Vec<&str> = doc.toc.iter().map(|t| t.title.as_str()).collect();
        assert!(!titles.contains(&"Fake"), "commented h1 leaked: {titles:?}");
        assert!(
            titles.contains(&"Subheading Five"),
            "h5 missing from toc: {titles:?}"
        );
        let (_, sections, _) = extract_mobi_searchable_sections(&toc_path, &|| false).unwrap();
        let all_search: String = sections.iter().map(|s| s.text.as_str()).collect();
        assert!(
            !all_search.contains("color:red"),
            "style leaked into search text"
        );
    }
}
