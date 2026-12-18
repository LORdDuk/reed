use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use ammonia::{Builder, UrlRelative};
use roxmltree::{Document, Node, ParsingOptions};
use zip::result::ZipError;
use zip::ZipArchive;

use crate::dialect::{DialectInfo, RawHtmlPolicy};
use crate::error::CoreError;
use crate::format::{is_epub_file, DocumentFormat};
use crate::markdown::{compute_stats, DocumentSectionInfo, RenderedDocument, TocItem};
use crate::plaintext::{decode_text_bytes, escape_html};
use crate::workspace::{
    has_url_scheme, image_mime_for_path, normalize_display_path, path_is_within,
    percent_decode_str, percent_encode_path_segments, percent_encode_segment,
    strip_prefix_components, ScopedAsset, WorkspaceScope, MAX_ASSET_BYTES,
};

pub const MAX_EPUB_BYTES: u64 = 100 * 1024 * 1024;
pub const MAX_EPUB_XML_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_EPUB_CHAPTER_BYTES: u64 = 8 * 1024 * 1024;
pub const BOOK_ASSET_PROTOCOL_SCHEME: &str = "bookasset";

#[derive(Debug, Clone)]
struct ManifestItem {
    href: String,
    media_type: String,
    properties: String,
}

#[derive(Debug, Clone)]
struct ArchiveEntryIndex {
    exact: HashSet<String>,
    lower_to_actual: HashMap<String, String>,
}

impl ArchiveEntryIndex {
    fn from_archive<R: std::io::Read + std::io::Seek>(archive: &ZipArchive<R>) -> Self {
        let mut exact = HashSet::with_capacity(archive.len());
        let mut lower_to_actual = HashMap::with_capacity(archive.len());
        for raw_name in archive.file_names() {
            let normalized = normalize_zip_path(raw_name);
            if normalized.is_empty() {
                continue;
            }
            lower_to_actual
                .entry(normalized.to_ascii_lowercase())
                .or_insert_with(|| normalized.clone());
            exact.insert(normalized);
        }
        Self {
            exact,
            lower_to_actual,
        }
    }

    fn resolve(&self, candidate: &str) -> Option<String> {
        let norm = normalize_zip_path(candidate);
        if norm.is_empty() {
            return None;
        }
        if self.exact.contains(&norm) {
            return Some(norm);
        }
        self.lower_to_actual.get(&norm.to_ascii_lowercase()).cloned()
    }
}

/// Build the `bookasset` URL used by WebView2 / custom schemes to load embedded EPUB images.
pub fn book_asset_url(book_hex: &str, entry_posix: &str) -> String {
    let encoded_entry = percent_encode_path_segments(entry_posix);
    #[cfg(any(windows, target_os = "android"))]
    {
        format!("http://{BOOK_ASSET_PROTOCOL_SCHEME}.localhost/{book_hex}/{encoded_entry}")
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        format!("{BOOK_ASSET_PROTOCOL_SCHEME}://localhost/{book_hex}/{encoded_entry}")
    }
}

/// Parse an EPUB 2/3 archive on disk and render the requested spine chapter.
pub fn parse_epub_file(
    epub_path: &Path,
    section_index: Option<usize>,
    asset_root: Option<&Path>,
) -> Result<RenderedDocument, CoreError> {
    let size_bytes = fs::metadata(epub_path)?.len();
    if size_bytes > MAX_EPUB_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(epub_path),
            size_bytes,
            limit_bytes: MAX_EPUB_BYTES,
        });
    }

    let file = fs::File::open(epub_path)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("Invalid EPUB archive: {err}")))?;
    let entry_index = ArchiveEntryIndex::from_archive(&archive);

    let container_bytes = read_zip_entry_bounded(
        &mut archive,
        &entry_index,
        "META-INF/container.xml",
        MAX_EPUB_XML_BYTES,
    )?;
    let (container_xml, _) = decode_text_bytes(&container_bytes);
    let container_clean = replace_common_xml_entities(&container_xml);
    let container_doc = parse_xml_doc(&container_clean, "META-INF/container.xml")?;

    let opf_raw_path = container_doc
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name().eq_ignore_ascii_case("rootfile"))
        .and_then(|node| attr_ci(node, "full-path"))
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| {
            CoreError::Render("EPUB container.xml is missing <rootfile full-path>".to_string())
        })?;
    let opf_zip_path = normalize_zip_path(opf_raw_path);
    let opf_dir = zip_parent_dir(&opf_zip_path);

    let opf_bytes =
        read_zip_entry_bounded(&mut archive, &entry_index, &opf_zip_path, MAX_EPUB_XML_BYTES)?;
    let (opf_xml, _) = decode_text_bytes(&opf_bytes);
    let opf_clean = replace_common_xml_entities(&opf_xml);
    let opf_doc = parse_xml_doc(&opf_clean, &opf_zip_path)?;

    let metadata_node = opf_doc
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name().eq_ignore_ascii_case("metadata"));

    let book_title = metadata_node
        .and_then(|meta| first_child_text_ci(meta, "title"))
        .or_else(|| {
            epub_path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "Untitled EPUB".to_string());

    let book_author = metadata_node.and_then(|meta| first_child_text_ci(meta, "creator"));

    let mut manifest = HashMap::<String, ManifestItem>::new();
    let mut nav_zip_path: Option<String> = None;
    let mut ncx_zip_path: Option<String> = None;

    if let Some(manifest_node) = opf_doc
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name().eq_ignore_ascii_case("manifest"))
    {
        for item in manifest_node
            .children()
            .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("item"))
        {
            let Some(id) = attr_ci(item, "id").map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(raw_href) = attr_ci(item, "href").map(str::trim).filter(|s| !s.is_empty())
            else {
                continue;
            };
            let decoded_href =
                percent_decode_str(raw_href).unwrap_or_else(|_| raw_href.to_string());
            let resolved_href = resolve_zip_relative_path(opf_dir, &decoded_href);
            if resolved_href.is_empty() {
                continue;
            }
            let media_type = attr_ci(item, "media-type")
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let properties = attr_ci(item, "properties").unwrap_or("").trim().to_string();

            if nav_zip_path.is_none()
                && properties
                    .split_whitespace()
                    .any(|token| token.eq_ignore_ascii_case("nav"))
            {
                nav_zip_path = Some(resolved_href.clone());
            }
            if ncx_zip_path.is_none() && media_type == "application/x-dtbncx+xml" {
                ncx_zip_path = Some(resolved_href.clone());
            }

            manifest.insert(
                id.to_string(),
                ManifestItem {
                    href: resolved_href,
                    media_type,
                    properties,
                },
            );
        }
    }

    let spine_node = opf_doc
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name().eq_ignore_ascii_case("spine"))
        .ok_or_else(|| CoreError::Render("EPUB OPF is missing <spine>".to_string()))?;

    if let Some(spine_toc_id) = attr_ci(spine_node, "toc") {
        if let Some(item) = manifest.get(spine_toc_id.trim()) {
            ncx_zip_path = Some(item.href.clone());
        }
    }

    let mut spine_paths = Vec::new();
    let mut spine_index_by_path = HashMap::<String, usize>::new();

    for itemref in spine_node
        .children()
        .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("itemref"))
    {
        let Some(idref) = attr_ci(itemref, "idref").map(str::trim) else {
            continue;
        };
        let Some(item) = manifest.get(idref) else {
            continue;
        };
        let _ = (&item.media_type, &item.properties);
        let key = item.href.to_ascii_lowercase();
        if let std::collections::hash_map::Entry::Vacant(slot) = spine_index_by_path.entry(key) {
            let idx = spine_paths.len();
            slot.insert(idx);
            spine_paths.push(item.href.clone());
        }
    }

    if spine_paths.is_empty() {
        return Err(CoreError::Render(
            "EPUB archive contains no readable spine chapters".to_string(),
        ));
    }

    // Build TOC from EPUB 3 nav.xhtml first, then EPUB 2 toc.ncx, else spine fallback.
    let mut toc = Vec::new();
    if let Some(nav_path) = nav_zip_path.as_deref() {
        if let Ok(nav_bytes) =
            read_zip_entry_bounded(&mut archive, &entry_index, nav_path, MAX_EPUB_XML_BYTES)
        {
            let (nav_xml, _) = decode_text_bytes(&nav_bytes);
            let nav_clean = replace_common_xml_entities(&nav_xml);
            if let Ok(nav_doc) = parse_xml_doc(&nav_clean, nav_path) {
                toc =
                    extract_epub3_nav_toc(&nav_doc, zip_parent_dir(nav_path), &spine_index_by_path);
            }
        }
    }

    if toc.is_empty() {
        if let Some(ncx_path) = ncx_zip_path.as_deref() {
            if let Ok(ncx_bytes) =
                read_zip_entry_bounded(&mut archive, &entry_index, ncx_path, MAX_EPUB_XML_BYTES)
            {
                let (ncx_xml, _) = decode_text_bytes(&ncx_bytes);
                let ncx_clean = replace_common_xml_entities(&ncx_xml);
                if let Ok(ncx_doc) = parse_xml_doc(&ncx_clean, ncx_path) {
                    toc = extract_epub2_ncx_toc(
                        &ncx_doc,
                        zip_parent_dir(ncx_path),
                        &spine_index_by_path,
                    );
                }
            }
        }
    }

    if toc.is_empty() {
        toc = spine_paths
            .iter()
            .enumerate()
            .map(|(idx, _)| TocItem {
                id: make_epub_anchor_id(idx, None),
                level: 1,
                title: format!("第 {} 章", idx + 1),
                line: idx + 1,
                section_index: Some(idx),
            })
            .collect();
    }

    let active_idx = section_index
        .unwrap_or(0)
        .min(spine_paths.len().saturating_sub(1));
    let active_chapter_path = &spine_paths[active_idx];
    let chapter_dir = zip_parent_dir(active_chapter_path).to_string();

    let chapter_bytes = read_zip_entry_bounded(
        &mut archive,
        &entry_index,
        active_chapter_path,
        MAX_EPUB_CHAPTER_BYTES,
    )?;
    let (chapter_raw_html, encoding_label) = decode_text_bytes(&chapter_bytes);

    let book_hex = compute_book_hex(epub_path, asset_root);
    let sanitized_body = sanitize_epub_chapter_html(
        &chapter_raw_html,
        active_idx,
        &chapter_dir,
        book_hex.as_deref(),
        &entry_index,
        &spine_index_by_path,
    );

    let mut html = String::with_capacity(sanitized_body.len() + 256);
    let _ = writeln!(
        html,
        "<div id=\"{}\" class=\"epub-section-anchor\"></div>",
        make_epub_anchor_id(active_idx, None)
    );
    if active_idx == 0 {
        if let Some(author) = book_author.as_deref().filter(|a| !a.is_empty()) {
            let _ = writeln!(
                html,
                "<p class=\"epub-book-meta\">{} · {}</p>",
                escape_html(&book_title),
                escape_html(author)
            );
        }
    }
    html.push_str(&sanitized_body);

    let plain_text_for_stats = strip_html_tags_for_stats(&sanitized_body);
    let stats = compute_stats(&plain_text_for_stats);

    let section_title = toc
        .iter()
        .find(|item| item.section_index == Some(active_idx) && !item.title.trim().is_empty())
        .map(|item| item.title.clone())
        .unwrap_or_else(|| format!("第 {} 章", active_idx + 1));

    let dialect_name = match book_author.as_deref().filter(|a| !a.is_empty()) {
        Some(author) => format!("EPUB · {author}"),
        None => "EPUB".to_string(),
    };

    Ok(RenderedDocument {
        path: Some(normalize_display_path(epub_path)),
        file_name: epub_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        title: book_title,
        format: DocumentFormat::Epub,
        encoding: Some(encoding_label),
        dialect: DialectInfo {
            id: "epub".to_string(),
            name: dialect_name,
            raw_html_policy: RawHtmlPolicy::Omit,
            extensions: vec!["epub".to_string()],
        },
        html,
        toc,
        stats,
        section: Some(DocumentSectionInfo {
            index: active_idx,
            total: spine_paths.len(),
            title: section_title,
            has_prev: active_idx > 0,
            has_next: active_idx + 1 < spine_paths.len(),
        }),
    })
}

/// Serve a strictly scoped embedded image from inside an opened EPUB archive.
pub fn read_scoped_epub_asset(
    scope: &WorkspaceScope,
    request_path: &str,
) -> Result<ScopedAsset, CoreError> {
    read_scoped_epub_asset_with_limit(scope, request_path, MAX_ASSET_BYTES)
}

/// Serve a scoped embedded EPUB image with a custom uncompressed size guard.
pub fn read_scoped_epub_asset_with_limit(
    scope: &WorkspaceScope,
    request_path: &str,
    max_bytes: u64,
) -> Result<ScopedAsset, CoreError> {
    let trimmed = request_path.trim_start_matches('/');
    let Some((book_hex, raw_entry_path)) = trimmed.split_once('/') else {
        return Err(CoreError::InvalidPath("Malformed EPUB asset URL".to_string()));
    };
    if book_hex.is_empty() || raw_entry_path.is_empty() {
        return Err(CoreError::InvalidPath(
            "Empty EPUB asset segment".to_string(),
        ));
    }

    let book_rel_posix = hex_decode_utf8(book_hex)?;
    let rel_path = Path::new(&book_rel_posix);
    if book_rel_posix.is_empty()
        || book_rel_posix.starts_with('/')
        || book_rel_posix.starts_with('\\')
        || rel_path.is_absolute()
        || rel_path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return Err(CoreError::OutOfScope(book_rel_posix));
    }

    let canonical_root = fs::canonicalize(scope.asset_root())
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .map_err(|_| CoreError::NotFound(normalize_display_path(scope.asset_root())))?;

    let candidate = canonical_root.join(rel_path);
    if !candidate.exists() {
        return Err(CoreError::NotFound(normalize_display_path(&candidate)));
    }

    let canonical_book = fs::canonicalize(&candidate)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .map_err(CoreError::Io)?;

    if !canonical_book.is_file() {
        return Err(CoreError::InvalidPath(normalize_display_path(
            &canonical_book,
        )));
    }
    if !scope.allows_document(&canonical_book) || !is_epub_file(&canonical_book) {
        return Err(CoreError::OutOfScope(normalize_display_path(
            &canonical_book,
        )));
    }

    let epub_size = fs::metadata(&canonical_book)?.len();
    if epub_size > MAX_EPUB_BYTES {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(&canonical_book),
            size_bytes: epub_size,
            limit_bytes: MAX_EPUB_BYTES,
        });
    }

    let decoded_entry = percent_decode_str(raw_entry_path)?;
    if decoded_entry.is_empty()
        || decoded_entry.starts_with('/')
        || decoded_entry.starts_with('\\')
        || decoded_entry.split(['/', '\\']).any(|seg| seg == "..")
    {
        return Err(CoreError::OutOfScope(decoded_entry));
    }

    let normalized_entry = normalize_zip_path(&decoded_entry);
    let Some(mime_type) = image_mime_for_path(Path::new(&normalized_entry)) else {
        return Err(CoreError::OutOfScope(format!(
            "Unsupported or disallowed EPUB asset extension: {normalized_entry}"
        )));
    };

    let file = fs::File::open(&canonical_book)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|err| CoreError::Render(format!("Invalid EPUB archive: {err}")))?;
    let entry_index = ArchiveEntryIndex::from_archive(&archive);

    let bytes = read_zip_entry_bounded(&mut archive, &entry_index, &normalized_entry, max_bytes)?;
    Ok(ScopedAsset { bytes, mime_type })
}

fn read_zip_entry_bounded<R: std::io::Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    entry_index: &ArchiveEntryIndex,
    candidate_path: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, CoreError> {
    let resolved = entry_index
        .resolve(candidate_path)
        .ok_or_else(|| CoreError::NotFound(format!("EPUB entry not found: {candidate_path}")))?;

    let entry = match archive.by_name(&resolved) {
        Ok(entry) => entry,
        Err(ZipError::FileNotFound) => {
            return Err(CoreError::NotFound(format!(
                "EPUB entry not found: {resolved}"
            )));
        }
        Err(err) => {
            return Err(CoreError::Render(format!(
                "Failed to read EPUB entry `{resolved}`: {err}"
            )));
        }
    };

    let declared_size = entry.size();
    if declared_size > max_bytes {
        return Err(CoreError::FileTooLarge {
            path: resolved,
            size_bytes: declared_size,
            limit_bytes: max_bytes,
        });
    }

    let prealloc = usize::try_from(declared_size.min(1024 * 1024)).unwrap_or(4096);
    let mut buf = Vec::with_capacity(prealloc);
    entry
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)?;

    if (buf.len() as u64) > max_bytes {
        return Err(CoreError::FileTooLarge {
            path: resolved,
            size_bytes: buf.len() as u64,
            limit_bytes: max_bytes,
        });
    }

    Ok(buf)
}

fn parse_xml_doc<'a>(input: &'a str, label: &str) -> Result<Document<'a>, CoreError> {
    let clean = input.strip_prefix('\u{feff}').unwrap_or(input).trim_start();
    Document::parse_with_options(
        clean,
        ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(|err| CoreError::Render(format!("Failed to parse XML `{label}`: {err}")))
}

fn replace_common_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after_amp = &rest[amp_idx + 1..];
        if let Some(semi_rel) = after_amp[..after_amp.len().min(16)].find(';') {
            let name = &after_amp[..semi_rel];
            if let Some(replacement) = map_html_named_entity(name) {
                out.push_str(replacement);
                rest = &after_amp[semi_rel + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

fn map_html_named_entity(name: &str) -> Option<&'static str> {
    match name {
        "nbsp" => Some("&#160;"),
        "ensp" => Some("&#8194;"),
        "emsp" => Some("&#8195;"),
        "thinsp" => Some("&#8201;"),
        "mdash" => Some("&#8212;"),
        "ndash" => Some("&#8211;"),
        "hellip" => Some("&#8230;"),
        "ldquo" => Some("&#8220;"),
        "rdquo" => Some("&#8221;"),
        "lsquo" => Some("&#8216;"),
        "rsquo" => Some("&#8217;"),
        "laquo" => Some("&#171;"),
        "raquo" => Some("&#187;"),
        "middot" => Some("&#183;"),
        "bull" => Some("&#8226;"),
        "copy" => Some("&#169;"),
        "reg" => Some("&#174;"),
        "trade" => Some("&#8482;"),
        "times" => Some("&#215;"),
        "divide" => Some("&#247;"),
        _ => None,
    }
}

fn attr_ci<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attr| attr.name().eq_ignore_ascii_case(name))
        .map(|attr| attr.value())
}

fn first_child_text_ci(parent: Node<'_, '_>, local_name: &str) -> Option<String> {
    for child in parent.children() {
        if child.is_element() && child.tag_name().name().eq_ignore_ascii_case(local_name) {
            let text = collect_node_text(child);
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

fn collect_node_text(node: Node<'_, '_>) -> String {
    let mut raw = String::new();
    for desc in node.descendants() {
        if desc.is_text() {
            if let Some(t) = desc.text() {
                raw.push_str(t);
            }
        }
    }
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn make_epub_anchor_id(section_index: usize, fragment: Option<&str>) -> String {
    if let Some(frag) = fragment.map(str::trim).filter(|f| !f.is_empty()) {
        format!("epub-s{section_index}-{frag}")
    } else {
        format!("epub-s{section_index}")
    }
}

fn extract_epub3_nav_toc(
    nav_doc: &Document<'_>,
    nav_dir: &str,
    spine_index_by_path: &HashMap<String, usize>,
) -> Vec<TocItem> {
    let nav_node = nav_doc
        .descendants()
        .find(|node| {
            node.is_element()
                && node.tag_name().name().eq_ignore_ascii_case("nav")
                && attr_ci(*node, "type")
                    .is_some_and(|val| val.split_whitespace().any(|t| t.eq_ignore_ascii_case("toc")))
        })
        .or_else(|| {
            nav_doc.descendants().find(|node| {
                node.is_element()
                    && node.tag_name().name().eq_ignore_ascii_case("nav")
                    && node
                        .children()
                        .any(|c| c.is_element() && c.tag_name().name().eq_ignore_ascii_case("ol"))
            })
        });

    let Some(nav) = nav_node else {
        return Vec::new();
    };

    let mut toc = Vec::new();
    for child in nav.children() {
        if child.is_element() && child.tag_name().name().eq_ignore_ascii_case("ol") {
            walk_epub3_ol(child, 1, nav_dir, spine_index_by_path, &mut toc);
        }
    }
    toc
}

fn walk_epub3_ol(
    ol: Node<'_, '_>,
    level: u8,
    nav_dir: &str,
    spine_index_by_path: &HashMap<String, usize>,
    toc: &mut Vec<TocItem>,
) {
    for li in ol
        .children()
        .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("li"))
    {
        if let Some(link) = li
            .children()
            .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("a"))
        {
            let title = collect_node_text(link);
            if let Some(href) = attr_ci(link, "href") {
                if let Some((sec_idx, fragment)) =
                    resolve_href_to_spine(nav_dir, href, spine_index_by_path)
                {
                    let display_title = if title.is_empty() {
                        format!("第 {} 章", sec_idx + 1)
                    } else {
                        title
                    };
                    toc.push(TocItem {
                        id: make_epub_anchor_id(sec_idx, fragment.as_deref()),
                        level: level.clamp(1, 6),
                        title: display_title,
                        line: sec_idx + 1,
                        section_index: Some(sec_idx),
                    });
                }
            }
        }

        for child in li
            .children()
            .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("ol"))
        {
            walk_epub3_ol(
                child,
                level.saturating_add(1).min(6),
                nav_dir,
                spine_index_by_path,
                toc,
            );
        }
    }
}

fn extract_epub2_ncx_toc(
    ncx_doc: &Document<'_>,
    ncx_dir: &str,
    spine_index_by_path: &HashMap<String, usize>,
) -> Vec<TocItem> {
    let Some(nav_map) = ncx_doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("navMap"))
    else {
        return Vec::new();
    };

    let mut toc = Vec::new();
    walk_ncx_nav_points(nav_map, 1, ncx_dir, spine_index_by_path, &mut toc);
    toc
}

fn walk_ncx_nav_points(
    parent: Node<'_, '_>,
    level: u8,
    ncx_dir: &str,
    spine_index_by_path: &HashMap<String, usize>,
    toc: &mut Vec<TocItem>,
) {
    for point in parent
        .children()
        .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("navPoint"))
    {
        let label = point
            .children()
            .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("navLabel"))
            .and_then(|lbl| first_child_text_ci(lbl, "text"))
            .unwrap_or_default();

        if let Some(src) = point
            .children()
            .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("content"))
            .and_then(|c| attr_ci(c, "src"))
        {
            if let Some((sec_idx, fragment)) =
                resolve_href_to_spine(ncx_dir, src, spine_index_by_path)
            {
                let display_title = if label.is_empty() {
                    format!("第 {} 章", sec_idx + 1)
                } else {
                    label
                };
                toc.push(TocItem {
                    id: make_epub_anchor_id(sec_idx, fragment.as_deref()),
                    level: level.clamp(1, 6),
                    title: display_title,
                    line: sec_idx + 1,
                    section_index: Some(sec_idx),
                });
            }
        }

        walk_ncx_nav_points(
            point,
            level.saturating_add(1).min(6),
            ncx_dir,
            spine_index_by_path,
            toc,
        );
    }
}

fn resolve_href_to_spine(
    base_dir: &str,
    raw_href: &str,
    spine_index_by_path: &HashMap<String, usize>,
) -> Option<(usize, Option<String>)> {
    let trimmed = raw_href.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || has_url_scheme(trimmed) {
        return None;
    }

    let (before_hash, fragment) = match trimmed.split_once('#') {
        Some((path_part, frag)) => {
            let decoded_frag = percent_decode_str(frag).unwrap_or_else(|_| frag.to_string());
            let clean = decoded_frag.trim();
            let frag_opt = if clean.is_empty() {
                None
            } else {
                Some(clean.to_string())
            };
            (path_part, frag_opt)
        }
        None => (trimmed, None),
    };

    let path_only = before_hash
        .split_once('?')
        .map(|(p, _)| p)
        .unwrap_or(before_hash);
    if path_only.is_empty() {
        return None;
    }

    let decoded_path = percent_decode_str(path_only).unwrap_or_else(|_| path_only.to_string());
    let resolved_zip = resolve_zip_relative_path(base_dir, &decoded_path);
    let idx = spine_index_by_path.get(&resolved_zip.to_ascii_lowercase())?;
    Some((*idx, fragment))
}

fn sanitize_epub_chapter_html(
    raw_xhtml: &str,
    active_idx: usize,
    chapter_dir: &str,
    book_hex: Option<&str>,
    entry_index: &ArchiveEntryIndex,
    spine_index_by_path: &HashMap<String, usize>,
) -> String {
    let body_slice = extract_html_body_inner(raw_xhtml);
    let with_covers = replace_cover_svg_images(body_slice);
    let html_ready = expand_xhtml_self_closing_tags(&with_covers);

    let chapter_dir_owned = chapter_dir.to_string();
    let book_hex_owned = book_hex.map(str::to_string);
    let entry_index_owned = entry_index.clone();
    let spine_index_owned = spine_index_by_path.clone();

    let mut builder = Builder::default();
    builder
        .add_clean_content_tags([
            "head",
            "title",
            "noscript",
            "template",
            "script",
            "style",
            "svg",
            "iframe",
            "object",
            "embed",
        ])
        .add_tags([
            "section",
            "article",
            "header",
            "footer",
            "aside",
            "nav",
            "main",
            "figure",
            "figcaption",
            "ruby",
            "rt",
            "rp",
            "rb",
            "rtc",
            "bdi",
            "bdo",
            "mark",
            "small",
            "s",
            "u",
            "cite",
            "q",
            "dfn",
            "abbr",
            "time",
            "wbr",
            "div",
            "span",
        ])
        .add_generic_attributes(["id", "title", "lang", "dir"])
        .add_allowed_classes("figure", ["epub-cover"])
        .add_url_schemes(["bookasset", "http", "https", "mailto"])
        .url_relative(UrlRelative::PassThrough)
        .link_rel(None)
        .attribute_filter(move |element, attribute, value| -> Option<Cow<'_, str>> {
            if attribute == "id" {
                let clean_id = value.trim();
                if clean_id.is_empty() {
                    return None;
                }
                return Some(Cow::Owned(make_epub_anchor_id(active_idx, Some(clean_id))));
            }

            if element == "img" && attribute == "src" {
                return rewrite_epub_image_src(
                    value,
                    &chapter_dir_owned,
                    book_hex_owned.as_deref(),
                    &entry_index_owned,
                )
                .map(Cow::Owned);
            }

            if element == "a" && attribute == "href" {
                return rewrite_epub_anchor_href(
                    value,
                    active_idx,
                    &chapter_dir_owned,
                    &spine_index_owned,
                );
            }

            Some(Cow::Borrowed(value))
        });

    builder.clean(&html_ready).to_string()
}

fn rewrite_epub_image_src(
    raw_src: &str,
    chapter_dir: &str,
    book_hex: Option<&str>,
    entry_index: &ArchiveEntryIndex,
) -> Option<String> {
    let trimmed = raw_src.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("//")
        || has_url_scheme(trimmed)
    {
        return None;
    }

    let before_hash = trimmed.split('#').next().unwrap_or(trimmed);
    let path_part = before_hash.split('?').next().unwrap_or(before_hash);
    let decoded = percent_decode_str(path_part).ok()?;
    if decoded.is_empty() || decoded.starts_with('/') || decoded.starts_with('\\') {
        return None;
    }

    let candidate_zip = resolve_zip_relative_path(chapter_dir, &decoded);
    let actual_zip = entry_index.resolve(&candidate_zip)?;
    image_mime_for_path(Path::new(&actual_zip))?;
    let hex = book_hex?;
    Some(book_asset_url(hex, &actual_zip))
}

fn rewrite_epub_anchor_href<'u>(
    raw_href: &'u str,
    active_idx: usize,
    chapter_dir: &str,
    spine_index_by_path: &HashMap<String, usize>,
) -> Option<Cow<'u, str>> {
    let trimmed = raw_href.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(frag_raw) = trimmed.strip_prefix('#') {
        let decoded = percent_decode_str(frag_raw).unwrap_or_else(|_| frag_raw.to_string());
        let clean = decoded.trim();
        let target_id = if clean.is_empty() {
            make_epub_anchor_id(active_idx, None)
        } else {
            make_epub_anchor_id(active_idx, Some(clean))
        };
        return Some(Cow::Owned(format!("#{}", percent_encode_segment(&target_id))));
    }

    if has_url_scheme(trimmed) || trimmed.starts_with("//") {
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("mailto:")
        {
            return Some(Cow::Borrowed(trimmed));
        }
        return None;
    }

    if let Some((target_idx, fragment)) =
        resolve_href_to_spine(chapter_dir, trimmed, spine_index_by_path)
    {
        if let Some(frag) = fragment {
            let scoped_id = make_epub_anchor_id(target_idx, Some(&frag));
            return Some(Cow::Owned(format!(
                "#reed-epub-sec:{target_idx}:{}",
                percent_encode_segment(&scoped_id)
            )));
        }
        return Some(Cow::Owned(format!("#reed-epub-sec:{target_idx}")));
    }

    None
}

fn extract_html_body_inner(raw: &str) -> &str {
    let clean = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let lower = clean.to_ascii_lowercase();
    let Some(body_open_start) = lower.find("<body") else {
        return clean;
    };
    let Some(after_open) = clean[body_open_start..].find('>') else {
        return clean;
    };
    let content_start = body_open_start + after_open + 1;
    let remaining_lower = &lower[content_start..];
    if let Some(close_rel) = remaining_lower.rfind("</body>") {
        &clean[content_start..content_start + close_rel]
    } else {
        &clean[content_start..]
    }
}

/// Convert SVG cover wrappers (`<svg><image href="cover.jpg"/></svg>`) into clean `<figure>` images
/// before `ammonia` strips `<svg>`.
fn replace_cover_svg_images(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    if !lower.contains("<svg") {
        return input.to_string();
    }

    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;

    while let Some(rel_start) = lower[cursor..].find("<svg") {
        let abs_start = cursor + rel_start;
        out.push_str(&input[cursor..abs_start]);

        if let Some(rel_end) = lower[abs_start..].find("</svg>") {
            let abs_end = abs_start + rel_end + "</svg>".len();
            let block = &input[abs_start..abs_end];
            if let Some(src) = extract_svg_image_href(block) {
                let _ = write!(
                    out,
                    "<figure class=\"epub-cover\"><img src=\"{}\" alt=\"Cover\" /></figure>",
                    escape_html(&src)
                );
            } else {
                out.push_str(block);
            }
            cursor = abs_end;
        } else {
            out.push_str(&input[abs_start..]);
            cursor = input.len();
            break;
        }
    }

    out.push_str(&input[cursor..]);
    out
}

fn extract_svg_image_href(svg_block: &str) -> Option<String> {
    let lower = svg_block.to_ascii_lowercase();
    let img_start = lower.find("<image")?;
    let tag_end_rel = svg_block[img_start..].find('>')?;
    let tag = &svg_block[img_start..img_start + tag_end_rel + 1];
    extract_attr_value(tag, "xlink:href").or_else(|| extract_attr_value(tag, "href"))
}

fn extract_attr_value(tag: &str, attr_name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let attr_lower = attr_name.to_ascii_lowercase();
    let mut search_from = 0usize;
    while let Some(pos) = lower[search_from..].find(&attr_lower) {
        let abs_pos = search_from + pos;
        let prev_ok = abs_pos == 0
            || lower[..abs_pos]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_whitespace());
        let after_attr = abs_pos + attr_lower.len();
        if prev_ok {
            let rest = tag[after_attr..].trim_start();
            if let Some(after_eq) = rest.strip_prefix('=') {
                let after_eq = after_eq.trim_start();
                if let Some(quote) = after_eq.chars().next().filter(|c| *c == '"' || *c == '\'') {
                    if let Some(end_quote) = after_eq[1..].find(quote) {
                        return Some(after_eq[1..1 + end_quote].trim().to_string());
                    }
                }
            }
        }
        search_from = after_attr;
    }
    None
}

/// Expand XHTML non-void self-closing tags (`<a id="x" />`, `<div/>`) into `<tag ...></tag>`
/// before feeding to HTML5 `html5ever`/`ammonia`, preventing anchors from swallowing following paragraphs.
fn expand_xhtml_self_closing_tags(input: &str) -> String {
    if !input.contains("/>") {
        return input.to_string();
    }

    const VOID_TAGS: &[&str] = &[
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
        "source", "track", "wbr",
    ];

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len() + 64);
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            // Find matching closing `>` outside quotes
            let mut j = i + 1;
            let mut quote: Option<u8> = None;
            while j < bytes.len() {
                let b = bytes[j];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    break;
                }
                j += 1;
            }

            if j < bytes.len() && bytes[j] == b'>' {
                let tag_slice = &input[i..=j];
                let inner = &input[i + 1..j];
                let trimmed_end = inner.trim_end();
                if let Some(without_slash) = trimmed_end.strip_suffix('/') {
                    let trimmed = without_slash.trim_start();
                    let tag_name: String = trimmed
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == ':')
                        .collect();
                    let tag_lower = tag_name.to_ascii_lowercase();
                    if !tag_name.is_empty()
                        && !trimmed.starts_with('!')
                        && !trimmed.starts_with('?')
                        && !VOID_TAGS.contains(&tag_lower.as_str())
                    {
                        out.push('<');
                        out.push_str(without_slash.trim_end());
                        out.push_str("></");
                        out.push_str(&tag_name);
                        out.push('>');
                        i = j + 1;
                        continue;
                    }
                }
                out.push_str(tag_slice);
                i = j + 1;
                continue;
            }
        }

        let ch = input[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn strip_html_tags_for_stats(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn normalize_zip_path(raw: &str) -> String {
    let replaced = raw.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn zip_parent_dir(zip_path: &str) -> &str {
    zip_path
        .rsplit_once('/')
        .map(|(dir, _)| dir)
        .unwrap_or("")
}

fn resolve_zip_relative_path(base_dir: &str, rel: &str) -> String {
    let trimmed = rel.trim().replace('\\', "/");
    if trimmed.starts_with('/') {
        normalize_zip_path(&trimmed)
    } else if base_dir.is_empty() {
        normalize_zip_path(&trimmed)
    } else {
        normalize_zip_path(&format!("{base_dir}/{trimmed}"))
    }
}

fn compute_book_hex(epub_path: &Path, asset_root: Option<&Path>) -> Option<String> {
    let root = asset_root?;
    let canonical_root = fs::canonicalize(root)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .ok()?;
    let canonical_book = fs::canonicalize(epub_path)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .ok()?;
    if !path_is_within(&canonical_book, &canonical_root) {
        return None;
    }
    let rel = strip_prefix_components(&canonical_book, &canonical_root)?;
    let rel_posix = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/");
    if rel_posix.is_empty() {
        None
    } else {
        Some(hex_encode(rel_posix.as_bytes()))
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn hex_decode_utf8(hex: &str) -> Result<String, CoreError> {
    if hex.len() % 2 != 0 {
        return Err(CoreError::InvalidPath("Invalid hex book token".to_string()));
    }
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(hex.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = from_hex_digit(pair[0])?;
        let lo = from_hex_digit(pair[1])?;
        out.push((hi << 4) | lo);
    }
    String::from_utf8(out).map_err(|_| CoreError::InvalidPath("Invalid UTF-8 book path".to_string()))
}

fn from_hex_digit(b: u8) -> Result<u8, CoreError> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(CoreError::InvalidPath(
            "Invalid hex digit in EPUB asset URL".to_string(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    use super::*;

    fn write_test_epub3(path: &Path) {
        let file = fs::File::create(path).unwrap();
        let mut zip = ZipWriter::new(file);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.start_file("mimetype", stored).unwrap();
        zip.write_all(b"application/epub+zip").unwrap();

        zip.start_file("META-INF/container.xml", deflated).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#,
        )
        .unwrap();

        zip.start_file("OEBPS/content.opf", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>测试电子书</dc:title>
    <dc:creator>林间作者</dc:creator>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="cover-img" href="images/cover.png" media-type="image/png"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("OEBPS/nav.xhtml", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <nav epub:type="toc">
    <ol>
      <li><a href="text/ch1.xhtml">第一章 起步</a></li>
      <li><a href="text/ch2.xhtml#sec-a">第二章 深入</a></li>
    </ol>
  </nav>
</body>
</html>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("OEBPS/text/ch1.xhtml", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:xlink="http://www.w3.org/1999/xlink">
<head><title>不应该出现在正文中的标题</title><style>body{color:red}</style></head>
<body>
  <svg xmlns="http://www.w3.org/2000/svg"><image xlink:href="../images/cover.png" width="400" height="600"/></svg>
  <h1 id="intro">第一章 起步&nbsp;篇</h1>
  <a id="selfclosing" />
  <p onclick="evil()">正文段落 <a href="ch2.xhtml#sec-a">跳转到第二章</a></p>
  <img src="../images/cover.png" alt="插图" />
  <script>alert('xss')</script>
</body>
</html>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("OEBPS/text/ch2.xhtml", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body>
  <h2 id="sec-a">第二章 深入</h2>
  <p>第二章正文内容。</p>
</body>
</html>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("OEBPS/images/cover.png", deflated).unwrap();
        zip.write_all(b"\x89PNG\r\n\x1a\nFAKEPNG").unwrap();
        zip.finish().unwrap();
    }

    fn write_test_epub2_ncx(path: &Path) {
        let file = fs::File::create(path).unwrap();
        let mut zip = ZipWriter::new(file);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.start_file("META-INF/container.xml", deflated).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#,
        )
        .unwrap();

        zip.start_file("content.opf", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>EPUB2 书籍</dc:title>
    <dc:creator>古籍整理</dc:creator>
  </metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="p1" href="part1.html" media-type="application/xhtml+xml"/>
    <item id="p2" href="part2.html" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx">
    <itemref idref="p1"/>
    <itemref idref="p2"/>
  </spine>
</package>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("toc.ncx", deflated).unwrap();
        zip.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <navMap>
    <navPoint id="n1" playOrder="1">
      <navLabel><text>第一卷</text></navLabel>
      <content src="part1.html"/>
      <navPoint id="n2" playOrder="2">
        <navLabel><text>第一回 序曲</text></navLabel>
        <content src="part2.html#start"/>
      </navPoint>
    </navPoint>
  </navMap>
</ncx>"#
                .as_bytes(),
        )
        .unwrap();

        zip.start_file("part1.html", deflated).unwrap();
        zip.write_all(b"<html><body><h1>Part 1</h1><p>One</p></body></html>")
            .unwrap();
        zip.start_file("part2.html", deflated).unwrap();
        zip.write_all(b"<html><body><h2 id=\"start\">Part 2</h2><p>Two</p></body></html>")
            .unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn parses_epub3_nav_chapters_images_links_and_sanitizes_html() {
        let temp = TempDir::new().unwrap();
        let epub_path = temp.path().join("book.epub");
        write_test_epub3(&epub_path);

        let doc = parse_epub_file(&epub_path, Some(0), Some(temp.path())).expect("parse epub3");

        assert_eq!(doc.format, DocumentFormat::Epub);
        assert_eq!(doc.title, "测试电子书");
        assert_eq!(doc.dialect.name, "EPUB · 林间作者");
        assert_eq!(doc.toc.len(), 2);
        assert_eq!(doc.toc[0].section_index, Some(0));
        assert_eq!(doc.toc[1].section_index, Some(1));
        assert_eq!(doc.toc[1].id, "epub-s1-sec-a");

        let sec = doc.section.expect("section metadata");
        assert_eq!(sec.index, 0);
        assert_eq!(sec.total, 2);
        assert!(!sec.has_prev);
        assert!(sec.has_next);

        assert!(!doc.html.contains("不应该出现在正文中的标题"));
        assert!(!doc.html.contains("<script"));
        assert!(!doc.html.contains("onclick="));
        assert!(doc.html.contains("id=\"epub-s0-intro\""));
        assert!(doc.html.contains("href=\"#reed-epub-sec:1:epub-s1-sec-a\""));
        assert!(doc.html.contains("bookasset.localhost") || doc.html.contains("bookasset://"));
        assert!(doc.html.contains("OEBPS/images/cover.png"));
        // Self-closing <a id="selfclosing" /> must not wrap following <p> inside <a>
        assert!(doc.html.contains("<a id=\"epub-s0-selfclosing\"></a>"));
        assert!(doc.html.contains("<p>正文段落 <a href=\"#reed-epub-sec:1:epub-s1-sec-a\">跳转到第二章</a></p>"));

        let ch2 = parse_epub_file(&epub_path, Some(1), Some(temp.path())).expect("parse ch2");
        assert_eq!(ch2.section.as_ref().unwrap().index, 1);
        assert!(ch2.html.contains("id=\"epub-s1-sec-a\""));
        assert!(ch2.html.contains("第二章正文内容。"));
    }

    #[test]
    fn parses_epub2_ncx_fallback_and_clamps_section_index() {
        let temp = TempDir::new().unwrap();
        let epub_path = temp.path().join("legacy.epub");
        write_test_epub2_ncx(&epub_path);

        let doc = parse_epub_file(&epub_path, Some(99), Some(temp.path())).expect("parse epub2");
        assert_eq!(doc.title, "EPUB2 书籍");
        assert_eq!(doc.dialect.name, "EPUB · 古籍整理");
        assert_eq!(doc.toc.len(), 2);
        assert_eq!(doc.toc[0].level, 1);
        assert_eq!(doc.toc[1].level, 2);
        assert_eq!(doc.toc[1].section_index, Some(1));
        assert_eq!(doc.toc[1].id, "epub-s1-start");

        let sec = doc.section.unwrap();
        assert_eq!(sec.index, 1);
        assert_eq!(sec.total, 2);
        assert!(sec.has_prev);
        assert!(!sec.has_next);
        assert!(doc.html.contains("id=\"epub-s1-start\""));
    }

    #[test]
    fn read_scoped_epub_asset_enforces_scope_mime_traversal_and_size() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("library");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let in_book = docs.join("novel.epub");
        let out_book = outside.join("secret.epub");
        write_test_epub3(&in_book);
        write_test_epub3(&out_book);

        let scope = WorkspaceScope::Folder {
            root: PathBuf::from(normalize_display_path(&fs::canonicalize(&docs).unwrap())),
        };
        let book_hex = hex_encode(b"novel.epub");

        let ok = read_scoped_epub_asset(&scope, &format!("/{book_hex}/OEBPS/images/cover.png"))
            .expect("serves valid embedded png");
        assert_eq!(ok.mime_type, "image/png");
        assert_eq!(ok.bytes, b"\x89PNG\r\n\x1a\nFAKEPNG");

        // Disallows reading XHTML or OPF via asset protocol
        assert!(matches!(
            read_scoped_epub_asset(&scope, &format!("/{book_hex}/OEBPS/text/ch1.xhtml")),
            Err(CoreError::OutOfScope(_))
        ));

        // Disallows .. traversal in ZIP entry or book path
        assert!(matches!(
            read_scoped_epub_asset(&scope, &format!("/{book_hex}/OEBPS/../OEBPS/images/cover.png")),
            Err(CoreError::OutOfScope(_))
        ));
        let outside_hex = hex_encode(b"../outside/secret.epub");
        assert!(matches!(
            read_scoped_epub_asset(&scope, &format!("/{outside_hex}/OEBPS/images/cover.png")),
            Err(CoreError::OutOfScope(_))
        ));

        // Enforces uncompressed size cap (ZIP bomb guard)
        assert!(matches!(
            read_scoped_epub_asset_with_limit(
                &scope,
                &format!("/{book_hex}/OEBPS/images/cover.png"),
                4
            ),
            Err(CoreError::FileTooLarge { .. })
        ));
    }
}
