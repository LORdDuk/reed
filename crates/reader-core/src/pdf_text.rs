use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use flate2::read::{DeflateDecoder, ZlibDecoder};

use crate::error::CoreError;

pub const MAX_PDF_SEARCH_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_PDF_SEARCH_PAGES: usize = 500;
const MAX_PDF_STREAM_DECOMPRESSED_BYTES: usize = 8 * 1024 * 1024;
const MAX_PDF_TOTAL_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_PDF_TOTAL_TEXT_BYTES: usize = 16 * 1024 * 1024;
const MAX_PDF_OBJECTS: usize = 65_536;
const MAX_CMAP_ENTRIES: usize = 65_536;
const MAX_PDF_TREE_DEPTH: usize = 32;

/// Extract 1-based `(page_number, normalized_text)` pairs from a PDF file on disk.
///
/// Only pages with non-empty text are returned. Encrypted, malformed, or oversized
/// PDFs return an error so callers can count them as skipped without aborting search.
pub fn extract_pdf_pages_text(path: &Path) -> Result<Vec<(usize, String)>, CoreError> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_PDF_SEARCH_BYTES {
        return Err(CoreError::FileTooLarge {
            path: path.to_string_lossy().into_owned(),
            size_bytes: meta.len(),
            limit_bytes: MAX_PDF_SEARCH_BYTES,
        });
    }
    let file = File::open(path)?;
    let mut reader = BufReader::new(file).take(MAX_PDF_SEARCH_BYTES.saturating_add(1));
    let mut bytes = Vec::with_capacity(meta.len().min(4 * 1024 * 1024) as usize);
    reader.read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PDF_SEARCH_BYTES {
        return Err(CoreError::FileTooLarge {
            path: path.to_string_lossy().into_owned(),
            size_bytes: bytes.len() as u64,
            limit_bytes: MAX_PDF_SEARCH_BYTES,
        });
    }
    extract_pdf_pages_text_from_bytes(&bytes)
}

/// Extract 1-based `(page_number, normalized_text)` pairs from raw PDF bytes.
pub fn extract_pdf_pages_text_from_bytes(bytes: &[u8]) -> Result<Vec<(usize, String)>, CoreError> {
    extract_pdf_pages_text_from_bytes_cancellable(bytes, &|| false)
}

/// Extract 1-based `(page_number, normalized_text)` pairs from raw PDF bytes with cancellation
/// and a shared cumulative decompression budget across all object/CMap/content streams.
pub fn extract_pdf_pages_text_from_bytes_cancellable<F: Fn() -> bool>(
    bytes: &[u8],
    is_cancelled: &F,
) -> Result<Vec<(usize, String)>, CoreError> {
    if is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    let header_limit = bytes.len().min(1024);
    if find_subslice(&bytes[..header_limit], b"%PDF-").is_none() {
        return Err(CoreError::Render("Invalid PDF header".to_string()));
    }

    let objects = parse_top_level_objects(bytes)?;
    if is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    if objects.is_empty() {
        return Err(CoreError::Render("No PDF objects found".to_string()));
    }

    if has_encrypt_entry(bytes, &objects) {
        return Err(CoreError::Render(
            "Encrypted PDF cannot be searched".to_string(),
        ));
    }

    let mut remaining_decompress = MAX_PDF_TOTAL_DECOMPRESSED_BYTES;

    // Expand PDF 1.5+ compressed object streams (`/Type /ObjStm`).
    let mut all_objects = objects;
    let objstm_ids: Vec<u32> = all_objects
        .iter()
        .filter(|(_, obj)| dict_name_equals(&obj.dict, b"Type", b"ObjStm"))
        .map(|(id, _)| *id)
        .collect();
    for id in objstm_ids {
        if is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        if all_objects.len() >= MAX_PDF_OBJECTS || remaining_decompress == 0 {
            break;
        }
        if let Some(obj) = all_objects.get(&id).cloned() {
            let expanded = expand_object_stream(&obj, &mut remaining_decompress);
            for (inner_id, inner_dict) in expanded {
                if all_objects.len() >= MAX_PDF_OBJECTS {
                    break;
                }
                all_objects.entry(inner_id).or_insert(PdfObject {
                    dict: inner_dict,
                    stream: None,
                    is_flate: false,
                });
            }
        }
    }

    let page_entries = collect_pages(&all_objects, bytes);
    let mut cmap_cache: HashMap<u32, ToUnicodeMap> = HashMap::new();
    let mut total_text_bytes = 0usize;
    let mut out = Vec::new();

    for (idx, page_entry) in page_entries
        .into_iter()
        .take(MAX_PDF_SEARCH_PAGES)
        .enumerate()
    {
        if is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        if total_text_bytes >= MAX_PDF_TOTAL_TEXT_BYTES || remaining_decompress == 0 {
            break;
        }
        let page_num = idx + 1;
        let font_maps = resolve_page_fonts(
            &page_entry.resources,
            &all_objects,
            &mut cmap_cache,
            &mut remaining_decompress,
        );
        let content_streams = collect_page_contents(
            &page_entry.obj.dict,
            &all_objects,
            &mut remaining_decompress,
        );
        if content_streams.is_empty() {
            continue;
        }
        let mut raw_page_text = String::new();
        for stream_bytes in content_streams {
            if raw_page_text.len() >= MAX_PDF_TOTAL_TEXT_BYTES.saturating_sub(total_text_bytes) {
                break;
            }
            if !raw_page_text.is_empty() && !raw_page_text.ends_with('\n') {
                raw_page_text.push('\n');
            }
            extract_text_from_content_stream(&stream_bytes, &font_maps, &mut raw_page_text);
        }
        let normalized = normalize_page_text(&raw_page_text);
        if !normalized.is_empty() {
            let remaining = MAX_PDF_TOTAL_TEXT_BYTES.saturating_sub(total_text_bytes);
            if remaining == 0 {
                break;
            }
            let capped = if normalized.len() > remaining {
                let mut end = remaining;
                while end > 0 && !normalized.is_char_boundary(end) {
                    end -= 1;
                }
                normalized[..end].to_string()
            } else {
                normalized
            };
            if !capped.is_empty() {
                total_text_bytes += capped.len();
                out.push((page_num, capped));
            }
        }
    }

    Ok(out)
}

#[derive(Debug, Clone)]
struct PdfObject {
    dict: Vec<u8>,
    stream: Option<Vec<u8>>,
    is_flate: bool,
}

#[derive(Debug, Clone)]
struct PageEntry {
    obj: PdfObject,
    resources: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
struct ToUnicodeMap {
    /// Code length in bytes (1 or 2) -> Unicode string.
    codes: HashMap<u32, String>,
    /// True when the CMap primarily maps 2-byte codes.
    two_byte: bool,
}

impl ToUnicodeMap {
    fn decode(&self, raw: &[u8]) -> String {
        let mut out = String::new();
        let mut i = 0;
        while i < raw.len() {
            if self.two_byte && i + 1 < raw.len() {
                let code = u32::from(u16::from_be_bytes([raw[i], raw[i + 1]]));
                if let Some(s) = self.codes.get(&code) {
                    out.push_str(s);
                    i += 2;
                    continue;
                }
                let single = u32::from(raw[i]);
                if let Some(s) = self.codes.get(&single) {
                    out.push_str(s);
                    i += 1;
                    continue;
                }
                out.push(' ');
                i += 2;
            } else {
                let code = u32::from(raw[i]);
                if let Some(s) = self.codes.get(&code) {
                    out.push_str(s);
                } else {
                    out.push(win_ansi_byte_to_char(raw[i]));
                }
                i += 1;
            }
        }
        out
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0C | 0x00)
}

fn is_delim(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn skip_ws_and_comments(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() {
        if is_ws(bytes[i]) {
            i += 1;
        } else if bytes[i] == b'%' {
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
        } else {
            break;
        }
    }
    i
}

fn read_uint(bytes: &[u8], mut i: usize) -> Option<(u32, usize)> {
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    let val = std::str::from_utf8(&bytes[start..i])
        .ok()?
        .parse::<u32>()
        .ok()?;
    Some((val, i))
}

fn read_name(bytes: &[u8], i: usize) -> Option<(&[u8], usize)> {
    if bytes.get(i).copied() != Some(b'/') {
        return None;
    }
    let start = i + 1;
    let mut j = start;
    while j < bytes.len() && !is_ws(bytes[j]) && !is_delim(bytes[j]) {
        j += 1;
    }
    if j == start {
        return None;
    }
    Some((&bytes[start..j], j))
}

fn skip_literal_string(bytes: &[u8], mut i: usize) -> usize {
    if bytes.get(i).copied() != Some(b'(') {
        return i;
    }
    i += 1;
    let mut depth = 1usize;
    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    i
}

fn parse_top_level_objects(bytes: &[u8]) -> Result<HashMap<u32, PdfObject>, CoreError> {
    let mut objects: HashMap<u32, PdfObject> = HashMap::new();
    let mut i = 0;
    let len = bytes.len();

    while i < len {
        i = skip_ws_and_comments(bytes, i);
        if i >= len {
            break;
        }
        // Try matching `<obj_num> <gen_num> obj`
        if bytes[i].is_ascii_digit() {
            if let Some((obj_num, after_obj_num)) = read_uint(bytes, i) {
                let g_start = skip_ws_and_comments(bytes, after_obj_num);
                if let Some((_gen, after_gen)) = read_uint(bytes, g_start) {
                    let kw_start = skip_ws_and_comments(bytes, after_gen);
                    if bytes[kw_start..].starts_with(b"obj")
                        && bytes
                            .get(kw_start + 3)
                            .is_none_or(|b| is_ws(*b) || is_delim(*b))
                    {
                        let body_start = kw_start + 3;
                        let (obj, next_pos) = parse_object_body(bytes, body_start);
                        if objects.len() < MAX_PDF_OBJECTS {
                            objects.insert(obj_num, obj);
                        }
                        i = next_pos;
                        continue;
                    }
                }
            }
        }
        // Skip ahead past delimiters/comments/strings safely.
        match bytes[i] {
            b'(' => i = skip_literal_string(bytes, i),
            b's' if bytes[i..].starts_with(b"stream")
                && bytes.get(i + 6).is_some_and(|b| *b == b'\r' || *b == b'\n') =>
            {
                let mut pos = i + 6;
                if bytes.get(pos) == Some(&b'\r') && bytes.get(pos + 1) == Some(&b'\n') {
                    pos += 2;
                } else {
                    pos += 1;
                }
                if let Some(end_rel) = find_subslice(&bytes[pos..], b"endstream") {
                    i = pos + end_rel + 9;
                } else {
                    i = len;
                }
            }
            _ => i += 1,
        }
    }

    Ok(objects)
}

fn parse_object_body(bytes: &[u8], body_start: usize) -> (PdfObject, usize) {
    let mut i = skip_ws_and_comments(bytes, body_start);
    let mut dict_bytes = Vec::new();
    let mut stream_bytes: Option<Vec<u8>> = None;
    let mut is_flate = false;

    if bytes[i..].starts_with(b"<<") {
        let dict_start = i;
        let dict_end = find_dict_end(bytes, i);
        dict_bytes = bytes[dict_start..dict_end].to_vec();
        is_flate = dict_uses_flate(&dict_bytes);
        i = skip_ws_and_comments(bytes, dict_end);
        if bytes[i..].starts_with(b"stream")
            && bytes.get(i + 6).is_some_and(|b| *b == b'\r' || *b == b'\n')
        {
            let mut data_start = i + 6;
            if bytes.get(data_start) == Some(&b'\r') && bytes.get(data_start + 1) == Some(&b'\n') {
                data_start += 2;
            } else {
                data_start += 1;
            }
            let declared_len = dict_int_value(&dict_bytes, b"Length").map(|v| v as usize);
            let data_end = if let Some(len) = declared_len {
                let candidate = data_start.saturating_add(len);
                if candidate <= bytes.len() {
                    let after = skip_ws_and_comments(bytes, candidate);
                    if bytes[after..].starts_with(b"endstream") {
                        candidate
                    } else {
                        find_stream_end(bytes, data_start)
                    }
                } else {
                    find_stream_end(bytes, data_start)
                }
            } else {
                find_stream_end(bytes, data_start)
            };
            stream_bytes = Some(bytes[data_start..data_end].to_vec());
            i = data_end;
            if let Some(rel) = find_subslice(&bytes[i..bytes.len().min(i + 64)], b"endstream") {
                i += rel + 9;
            }
        }
    } else if let Some(end_rel) = find_subslice(&bytes[i..], b"endobj") {
        dict_bytes = bytes[i..i + end_rel].trim_ascii().to_vec();
        i += end_rel + 6;
        return (
            PdfObject {
                dict: dict_bytes,
                stream: None,
                is_flate: false,
            },
            i,
        );
    }

    // Advance to `endobj`
    let search_from = i;
    if let Some(rel) = find_subslice(&bytes[search_from..], b"endobj") {
        i = search_from + rel + 6;
    } else {
        i = bytes.len();
    }

    (
        PdfObject {
            dict: dict_bytes,
            stream: stream_bytes,
            is_flate,
        },
        i,
    )
}

fn find_dict_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    let mut depth = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => i = skip_literal_string(bytes, i),
            b'%' => {
                while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                    i += 1;
                }
            }
            b'<' if bytes.get(i + 1) == Some(&b'<') => {
                depth += 1;
                i += 2;
            }
            b'>' if bytes.get(i + 1) == Some(&b'>') => {
                depth = depth.saturating_sub(1);
                i += 2;
                if depth == 0 {
                    return i;
                }
            }
            _ => i += 1,
        }
    }
    bytes.len()
}

fn find_stream_end(bytes: &[u8], data_start: usize) -> usize {
    if let Some(rel) = find_subslice(&bytes[data_start..], b"endstream") {
        let mut end = data_start + rel;
        if end >= 2 && bytes[end - 2] == b'\r' && bytes[end - 1] == b'\n' {
            end -= 2;
        } else if end >= 1 && (bytes[end - 1] == b'\n' || bytes[end - 1] == b'\r') {
            end -= 1;
        }
        end
    } else {
        bytes.len()
    }
}

fn has_encrypt_entry(bytes: &[u8], objects: &HashMap<u32, PdfObject>) -> bool {
    // Check xref stream dicts (`Type /XRef`) and trailer sections.
    for obj in objects.values() {
        if dict_name_equals(&obj.dict, b"Type", b"XRef")
            && dict_find_value_start(&obj.dict, b"Encrypt").is_some()
        {
            return true;
        }
    }
    let mut search_from = 0;
    while let Some(rel) = find_subslice(&bytes[search_from..], b"trailer") {
        let pos = search_from + rel + 7;
        let dict_start = skip_ws_and_comments(bytes, pos);
        if bytes[dict_start..].starts_with(b"<<") {
            let dict_end = find_dict_end(bytes, dict_start);
            if dict_find_value_start(&bytes[dict_start..dict_end], b"Encrypt").is_some() {
                return true;
            }
            search_from = dict_end;
        } else {
            search_from = pos;
        }
    }
    false
}

/// Find the byte offset of the value following a top-level dictionary key `/<key>`.
fn dict_find_value_start(dict: &[u8], key: &[u8]) -> Option<usize> {
    let mut i = skip_ws_and_comments(dict, 0);
    if !dict[i..].starts_with(b"<<") {
        return None;
    }
    i += 2;
    let mut depth = 1usize;
    while i < dict.len() {
        i = skip_ws_and_comments(dict, i);
        if i >= dict.len() {
            break;
        }
        match dict[i] {
            b'(' => i = skip_literal_string(dict, i),
            b'<' if dict.get(i + 1) == Some(&b'<') => {
                depth += 1;
                i += 2;
            }
            b'>' if dict.get(i + 1) == Some(&b'>') => {
                depth = depth.saturating_sub(1);
                i += 2;
                if depth == 0 {
                    break;
                }
            }
            b'/' if depth == 1 => {
                if let Some((name, after_name)) = read_name(dict, i) {
                    if name == key {
                        return Some(skip_ws_and_comments(dict, after_name));
                    }
                    i = after_name;
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    None
}

fn dict_name_equals(dict: &[u8], key: &[u8], expected: &[u8]) -> bool {
    let Some(pos) = dict_find_value_start(dict, key) else {
        return false;
    };
    read_name(dict, pos).is_some_and(|(name, _)| name == expected)
}

fn dict_int_value(dict: &[u8], key: &[u8]) -> Option<u32> {
    let pos = dict_find_value_start(dict, key)?;
    let (val, after) = read_uint(dict, pos)?;
    // Ignore indirect references like `12 0 R`.
    let next = skip_ws_and_comments(dict, after);
    if let Some((_, after_gen)) = read_uint(dict, next) {
        let maybe_r = skip_ws_and_comments(dict, after_gen);
        if dict.get(maybe_r) == Some(&b'R') {
            return None;
        }
    }
    Some(val)
}

fn dict_ref_value(dict: &[u8], key: &[u8]) -> Option<u32> {
    let pos = dict_find_value_start(dict, key)?;
    parse_ref(dict, pos).map(|(id, _)| id)
}

fn parse_ref(bytes: &[u8], pos: usize) -> Option<(u32, usize)> {
    let p = skip_ws_and_comments(bytes, pos);
    let (obj_num, after_num) = read_uint(bytes, p)?;
    let g = skip_ws_and_comments(bytes, after_num);
    let (_gen, after_gen) = read_uint(bytes, g)?;
    let r = skip_ws_and_comments(bytes, after_gen);
    if bytes.get(r) == Some(&b'R') {
        Some((obj_num, r + 1))
    } else {
        None
    }
}

fn dict_uses_flate(dict: &[u8]) -> bool {
    let Some(pos) = dict_find_value_start(dict, b"Filter") else {
        return false;
    };
    if let Some((name, _)) = read_name(dict, pos) {
        return name == b"FlateDecode" || name == b"Fl";
    }
    if dict.get(pos) == Some(&b'[') {
        let inner = skip_ws_and_comments(dict, pos + 1);
        if let Some((name, _)) = read_name(dict, inner) {
            return name == b"FlateDecode" || name == b"Fl";
        }
    }
    false
}

fn dict_subdict_or_ref(dict: &[u8], key: &[u8], objects: &HashMap<u32, PdfObject>) -> Vec<u8> {
    let Some(pos) = dict_find_value_start(dict, key) else {
        return Vec::new();
    };
    if dict[pos..].starts_with(b"<<") {
        let end = find_dict_end(dict, pos);
        return dict[pos..end].to_vec();
    }
    if let Some((id, _)) = parse_ref(dict, pos) {
        if let Some(obj) = objects.get(&id) {
            return obj.dict.clone();
        }
    }
    Vec::new()
}

fn dict_ref_array(dict: &[u8], key: &[u8]) -> Vec<u32> {
    let Some(pos) = dict_find_value_start(dict, key) else {
        return Vec::new();
    };
    if dict.get(pos) != Some(&b'[') {
        return Vec::new();
    }
    let mut i = pos + 1;
    let mut refs = Vec::new();
    while i < dict.len() {
        i = skip_ws_and_comments(dict, i);
        if i >= dict.len() || dict[i] == b']' {
            break;
        }
        if let Some((id, next)) = parse_ref(dict, i) {
            refs.push(id);
            i = next;
        } else {
            i += 1;
        }
    }
    refs
}

fn decompress_flate(raw: &[u8], remaining_budget: &mut usize) -> Option<Vec<u8>> {
    let cap = MAX_PDF_STREAM_DECOMPRESSED_BYTES.min(*remaining_budget);
    if cap == 0 {
        return None;
    }
    let limit = (cap + 1) as u64;
    let mut out = Vec::new();
    if ZlibDecoder::new(raw)
        .take(limit)
        .read_to_end(&mut out)
        .is_ok()
        && out.len() <= cap
    {
        *remaining_budget = remaining_budget.saturating_sub(out.len());
        return Some(out);
    }
    out.clear();
    if DeflateDecoder::new(raw)
        .take(limit)
        .read_to_end(&mut out)
        .is_ok()
        && out.len() <= cap
    {
        *remaining_budget = remaining_budget.saturating_sub(out.len());
        return Some(out);
    }
    *remaining_budget = 0;
    None
}

fn decode_object_stream(obj: &PdfObject, remaining_budget: &mut usize) -> Option<Vec<u8>> {
    let raw = obj.stream.as_deref()?;
    if obj.is_flate {
        decompress_flate(raw, remaining_budget)
    } else if raw.len() <= MAX_PDF_STREAM_DECOMPRESSED_BYTES && raw.len() <= *remaining_budget {
        *remaining_budget = remaining_budget.saturating_sub(raw.len());
        Some(raw.to_vec())
    } else {
        None
    }
}

fn expand_object_stream(obj: &PdfObject, remaining_budget: &mut usize) -> Vec<(u32, Vec<u8>)> {
    let Some(count) = dict_int_value(&obj.dict, b"N") else {
        return Vec::new();
    };
    let Some(first) = dict_int_value(&obj.dict, b"First") else {
        return Vec::new();
    };
    let Some(data) = decode_object_stream(obj, remaining_budget) else {
        return Vec::new();
    };
    let first = first as usize;
    if first > data.len() {
        return Vec::new();
    }
    let mut header_pos = 0usize;
    let mut pairs: Vec<(u32, usize)> = Vec::new();
    let max_n = (count as usize).min(MAX_PDF_OBJECTS);
    for _ in 0..max_n {
        header_pos = skip_ws_and_comments(&data[..first], header_pos);
        let Some((id, next1)) = read_uint(&data[..first], header_pos) else {
            break;
        };
        let off_pos = skip_ws_and_comments(&data[..first], next1);
        let Some((rel_off, next2)) = read_uint(&data[..first], off_pos) else {
            break;
        };
        pairs.push((id, rel_off as usize));
        header_pos = next2;
    }
    let mut out = Vec::with_capacity(pairs.len());
    for (idx, (id, rel_off)) in pairs.iter().enumerate() {
        let start = first.saturating_add(*rel_off);
        let end = pairs
            .get(idx + 1)
            .map(|(_, next_off)| first.saturating_add(*next_off))
            .unwrap_or(data.len())
            .min(data.len());
        if start < end {
            out.push((*id, data[start..end].trim_ascii().to_vec()));
        }
    }
    out
}

fn find_root_ref(objects: &HashMap<u32, PdfObject>, bytes: &[u8]) -> Option<u32> {
    for obj in objects.values() {
        if dict_name_equals(&obj.dict, b"Type", b"XRef") {
            if let Some(root) = dict_ref_value(&obj.dict, b"Root") {
                return Some(root);
            }
        }
    }
    let mut search_from = 0;
    while let Some(rel) = find_subslice(&bytes[search_from..], b"trailer") {
        let pos = search_from + rel + 7;
        let dict_start = skip_ws_and_comments(bytes, pos);
        if bytes[dict_start..].starts_with(b"<<") {
            let dict_end = find_dict_end(bytes, dict_start);
            if let Some(root) = dict_ref_value(&bytes[dict_start..dict_end], b"Root") {
                return Some(root);
            }
            search_from = dict_end;
        } else {
            search_from = pos;
        }
    }
    objects
        .iter()
        .find(|(_, obj)| dict_name_equals(&obj.dict, b"Type", b"Catalog"))
        .map(|(id, _)| *id)
}

fn collect_pages(objects: &HashMap<u32, PdfObject>, bytes: &[u8]) -> Vec<PageEntry> {
    if let Some(root_id) = find_root_ref(objects, bytes) {
        if let Some(root) = objects.get(&root_id) {
            if let Some(pages_id) = dict_ref_value(&root.dict, b"Pages") {
                let mut visited = HashSet::new();
                let mut pages = Vec::new();
                walk_page_tree(pages_id, objects, &[], 0, &mut visited, &mut pages);
                if !pages.is_empty() {
                    return pages;
                }
            }
        }
    }
    // Fallback: collect `/Type /Page` objects in ascending object-id order.
    let mut ids: Vec<u32> = objects
        .iter()
        .filter(|(_, obj)| dict_name_equals(&obj.dict, b"Type", b"Page"))
        .map(|(id, _)| *id)
        .collect();
    ids.sort_unstable();
    ids.into_iter()
        .take(MAX_PDF_SEARCH_PAGES)
        .filter_map(|id| {
            let obj = objects.get(&id)?.clone();
            let resources = dict_subdict_or_ref(&obj.dict, b"Resources", objects);
            Some(PageEntry { obj, resources })
        })
        .collect()
}

fn walk_page_tree(
    node_id: u32,
    objects: &HashMap<u32, PdfObject>,
    inherited_resources: &[u8],
    depth: usize,
    visited: &mut HashSet<u32>,
    out: &mut Vec<PageEntry>,
) {
    if depth > MAX_PDF_TREE_DEPTH || out.len() >= MAX_PDF_SEARCH_PAGES || !visited.insert(node_id) {
        return;
    }
    let Some(node) = objects.get(&node_id) else {
        return;
    };
    let own_resources = dict_subdict_or_ref(&node.dict, b"Resources", objects);
    let resources = if own_resources.is_empty() {
        inherited_resources.to_vec()
    } else {
        own_resources
    };
    if dict_name_equals(&node.dict, b"Type", b"Page") {
        out.push(PageEntry {
            obj: node.clone(),
            resources,
        });
        return;
    }
    let kids = dict_ref_array(&node.dict, b"Kids");
    for kid in kids {
        walk_page_tree(kid, objects, &resources, depth + 1, visited, out);
        if out.len() >= MAX_PDF_SEARCH_PAGES {
            break;
        }
    }
}

fn resolve_page_fonts(
    resources: &[u8],
    objects: &HashMap<u32, PdfObject>,
    cmap_cache: &mut HashMap<u32, ToUnicodeMap>,
    remaining_decompress: &mut usize,
) -> HashMap<Vec<u8>, ToUnicodeMap> {
    let mut fonts = HashMap::new();
    let font_dict = dict_subdict_or_ref(resources, b"Font", objects);
    if font_dict.is_empty() {
        return fonts;
    }
    let mut i = skip_ws_and_comments(&font_dict, 0);
    if !font_dict[i..].starts_with(b"<<") {
        return fonts;
    }
    i += 2;
    let mut depth = 1usize;
    while i < font_dict.len() {
        i = skip_ws_and_comments(&font_dict, i);
        if i >= font_dict.len() {
            break;
        }
        match font_dict[i] {
            b'<' if font_dict.get(i + 1) == Some(&b'<') => {
                depth += 1;
                i += 2;
            }
            b'>' if font_dict.get(i + 1) == Some(&b'>') => {
                depth = depth.saturating_sub(1);
                i += 2;
                if depth == 0 {
                    break;
                }
            }
            b'/' if depth == 1 => {
                let Some((font_name, after_name)) = read_name(&font_dict, i) else {
                    i += 1;
                    continue;
                };
                if let Some((font_id, next)) = parse_ref(&font_dict, after_name) {
                    if let Some(font_obj) = objects.get(&font_id) {
                        if let Some(cmap_id) = dict_ref_value(&font_obj.dict, b"ToUnicode") {
                            let map = cmap_cache.entry(cmap_id).or_insert_with(|| {
                                objects
                                    .get(&cmap_id)
                                    .and_then(|o| decode_object_stream(o, remaining_decompress))
                                    .map(|bytes| parse_to_unicode_cmap(&bytes))
                                    .unwrap_or_default()
                            });
                            if !map.codes.is_empty() {
                                fonts.insert(font_name.to_vec(), map.clone());
                            }
                        }
                    }
                    i = next;
                } else {
                    i = after_name;
                }
            }
            _ => i += 1,
        }
    }
    fonts
}

fn parse_to_unicode_cmap(data: &[u8]) -> ToUnicodeMap {
    let text = String::from_utf8_lossy(data);
    let mut map = ToUnicodeMap::default();
    let mut two_byte_count = 0usize;
    let mut one_byte_count = 0usize;

    // Parse `beginbfchar ... endbfchar`
    let mut rest = text.as_ref();
    while let Some(start) = rest.find("beginbfchar") {
        let after = &rest[start + "beginbfchar".len()..];
        let Some(end) = after.find("endbfchar") else {
            break;
        };
        let block = &after[..end];
        let hex_tokens = collect_hex_tokens(block);
        let mut idx = 0;
        while idx + 1 < hex_tokens.len() && map.codes.len() < MAX_CMAP_ENTRIES {
            let src = &hex_tokens[idx];
            let dst = &hex_tokens[idx + 1];
            if let Some((code, is_two)) = parse_cmap_code(src) {
                if let Some(s) = decode_utf16be_hex(dst) {
                    map.codes.insert(code, s);
                    if is_two {
                        two_byte_count += 1;
                    } else {
                        one_byte_count += 1;
                    }
                }
            }
            idx += 2;
        }
        rest = &after[end + "endbfchar".len()..];
    }

    // Parse `beginbfrange ... endbfrange`
    let mut rest = text.as_ref();
    while let Some(start) = rest.find("beginbfrange") {
        let after = &rest[start + "beginbfrange".len()..];
        let Some(end) = after.find("endbfrange") else {
            break;
        };
        let block = &after.as_bytes()[..end];
        let mut i = 0;
        while i < block.len() {
            i = skip_ws_and_comments(block, i);
            let Some((start_hex, next1)) = read_hex_string_raw(block, i) else {
                i += 1;
                continue;
            };
            let p2 = skip_ws_and_comments(block, next1);
            let Some((end_hex, next2)) = read_hex_string_raw(block, p2) else {
                i = next1;
                continue;
            };
            let p3 = skip_ws_and_comments(block, next2);
            let Some((start_code, is_two)) = parse_cmap_code(&start_hex) else {
                i = next2;
                continue;
            };
            let Some((end_code, _)) = parse_cmap_code(&end_hex) else {
                i = next2;
                continue;
            };
            let span = end_code.saturating_sub(start_code).min(4096);
            if block.get(p3) == Some(&b'[') {
                let mut arr_i = p3 + 1;
                let mut offset = 0u32;
                while arr_i < block.len() && offset <= span && map.codes.len() < MAX_CMAP_ENTRIES {
                    arr_i = skip_ws_and_comments(block, arr_i);
                    if block.get(arr_i) == Some(&b']') {
                        arr_i += 1;
                        break;
                    }
                    if let Some((dst_hex, next_d)) = read_hex_string_raw(block, arr_i) {
                        if let Some(s) = decode_utf16be_hex(&dst_hex) {
                            map.codes.insert(start_code + offset, s);
                            if is_two {
                                two_byte_count += 1;
                            } else {
                                one_byte_count += 1;
                            }
                        }
                        offset += 1;
                        arr_i = next_d;
                    } else {
                        arr_i += 1;
                    }
                }
                i = arr_i;
            } else if let Some((dst_hex, next3)) = read_hex_string_raw(block, p3) {
                if dst_hex.len() == 2 {
                    let base = u16::from_be_bytes([dst_hex[0], dst_hex[1]]);
                    for off in 0..=span {
                        if map.codes.len() >= MAX_CMAP_ENTRIES {
                            break;
                        }
                        if let Some(u) = base.checked_add(off as u16) {
                            if let Some(ch) = char::from_u32(u32::from(u)) {
                                map.codes.insert(start_code + off, ch.to_string());
                                if is_two {
                                    two_byte_count += 1;
                                } else {
                                    one_byte_count += 1;
                                }
                            }
                        }
                    }
                } else if dst_hex.len() == 4 {
                    let base = u32::from_be_bytes([dst_hex[0], dst_hex[1], dst_hex[2], dst_hex[3]]);
                    if let Some(s) = decode_utf16be_hex(&dst_hex) {
                        map.codes.insert(start_code, s);
                        if is_two {
                            two_byte_count += 1;
                        } else {
                            one_byte_count += 1;
                        }
                    }
                    let _ = base;
                }
                i = next3;
            } else {
                i = next2;
            }
        }
        rest = &after[end + "endbfrange".len()..];
    }

    map.two_byte = two_byte_count >= one_byte_count && two_byte_count > 0;
    map
}

fn collect_hex_tokens(block: &str) -> Vec<Vec<u8>> {
    let bytes = block.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if let Some((tok, next)) = read_hex_string_raw(bytes, i) {
            tokens.push(tok);
            i = next;
        } else {
            i += 1;
        }
    }
    tokens
}

fn read_hex_string_raw(bytes: &[u8], pos: usize) -> Option<(Vec<u8>, usize)> {
    if bytes.get(pos) != Some(&b'<') || bytes.get(pos + 1) == Some(&b'<') {
        return None;
    }
    let mut i = pos + 1;
    let mut hex = Vec::new();
    while i < bytes.len() && bytes[i] != b'>' {
        let b = bytes[i];
        if !is_ws(b) {
            hex.push(b);
        }
        i += 1;
    }
    if bytes.get(i) != Some(&b'>') {
        return None;
    }
    if hex.len() % 2 == 1 {
        hex.push(b'0');
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    for pair in hex.as_chunks::<2>().0 {
        let hi = hex_digit(pair[0])?;
        let lo = hex_digit(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Some((out, i + 1))
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_cmap_code(bytes: &[u8]) -> Option<(u32, bool)> {
    match bytes.len() {
        1 => Some((u32::from(bytes[0]), false)),
        2 => Some((u32::from(u16::from_be_bytes([bytes[0], bytes[1]])), true)),
        _ => None,
    }
}

fn decode_utf16be_hex(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 2 || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect();
    Some(String::from_utf16_lossy(&units))
}

fn collect_page_contents(
    page_dict: &[u8],
    objects: &HashMap<u32, PdfObject>,
    remaining_decompress: &mut usize,
) -> Vec<Vec<u8>> {
    let Some(pos) = dict_find_value_start(page_dict, b"Contents") else {
        return Vec::new();
    };
    let mut streams = Vec::new();
    if let Some((id, _)) = parse_ref(page_dict, pos) {
        if let Some(obj) = objects.get(&id) {
            if let Some(data) = decode_object_stream(obj, remaining_decompress) {
                streams.push(data);
            } else if obj.dict.starts_with(b"[") {
                for sub_id in parse_ref_list(&obj.dict) {
                    if *remaining_decompress == 0 {
                        break;
                    }
                    if let Some(sub) = objects
                        .get(&sub_id)
                        .and_then(|o| decode_object_stream(o, remaining_decompress))
                    {
                        streams.push(sub);
                    }
                }
            }
        }
    } else if page_dict.get(pos) == Some(&b'[') {
        for sub_id in parse_ref_list(&page_dict[pos..]) {
            if *remaining_decompress == 0 {
                break;
            }
            if let Some(sub) = objects
                .get(&sub_id)
                .and_then(|o| decode_object_stream(o, remaining_decompress))
            {
                streams.push(sub);
            }
        }
    }
    streams
}

fn parse_ref_list(bytes: &[u8]) -> Vec<u32> {
    let mut refs = Vec::new();
    let mut i = if bytes.first() == Some(&b'[') { 1 } else { 0 };
    while i < bytes.len() {
        i = skip_ws_and_comments(bytes, i);
        if i >= bytes.len() || bytes[i] == b']' {
            break;
        }
        if let Some((id, next)) = parse_ref(bytes, i) {
            refs.push(id);
            i = next;
        } else {
            i += 1;
        }
    }
    refs
}

#[derive(Debug, Clone)]
enum Token {
    Name(Vec<u8>),
    Str(Vec<u8>),
    Num(f64),
    Array(Vec<Token>),
    Op(Vec<u8>),
}

fn extract_text_from_content_stream(
    data: &[u8],
    font_maps: &HashMap<Vec<u8>, ToUnicodeMap>,
    out: &mut String,
) {
    let tokens = tokenize_content_stream(data);
    let mut in_text = false;
    let mut operands: Vec<Token> = Vec::new();
    let mut active_font: Option<Vec<u8>> = None;
    let mut last_y: Option<f64> = None;

    for tok in tokens {
        match tok {
            Token::Op(op) => {
                match op.as_slice() {
                    b"BT" => {
                        in_text = true;
                        last_y = None;
                    }
                    b"ET" => {
                        if in_text && !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                        in_text = false;
                    }
                    b"Tf" => {
                        if operands.len() >= 2 {
                            if let Token::Name(name) = &operands[operands.len() - 2] {
                                active_font = Some(name.clone());
                            }
                        }
                    }
                    b"T*" => {
                        if in_text && !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                    }
                    b"Td" | b"TD" => {
                        if in_text && operands.len() >= 2 {
                            if let Token::Num(ty) = operands[operands.len() - 1] {
                                if ty.abs() > 0.5 && !out.is_empty() && !out.ends_with('\n') {
                                    out.push('\n');
                                }
                            }
                        }
                    }
                    b"Tm" => {
                        if in_text && operands.len() >= 6 {
                            if let Token::Num(y) = operands[operands.len() - 1] {
                                if let Some(prev) = last_y {
                                    if (y - prev).abs() > 1.0
                                        && !out.is_empty()
                                        && !out.ends_with('\n')
                                    {
                                        out.push('\n');
                                    }
                                }
                                last_y = Some(y);
                            }
                        }
                    }
                    b"Tj" => {
                        if in_text {
                            if let Some(Token::Str(bytes)) = operands.last() {
                                let cmap = active_font.as_ref().and_then(|f| font_maps.get(f));
                                out.push_str(&decode_pdf_string(bytes, cmap));
                            }
                        }
                    }
                    b"'" => {
                        if in_text {
                            if !out.is_empty() && !out.ends_with('\n') {
                                out.push('\n');
                            }
                            if let Some(Token::Str(bytes)) = operands.last() {
                                let cmap = active_font.as_ref().and_then(|f| font_maps.get(f));
                                out.push_str(&decode_pdf_string(bytes, cmap));
                            }
                        }
                    }
                    b"\"" => {
                        if in_text {
                            if !out.is_empty() && !out.ends_with('\n') {
                                out.push('\n');
                            }
                            if let Some(Token::Str(bytes)) = operands.last() {
                                let cmap = active_font.as_ref().and_then(|f| font_maps.get(f));
                                out.push_str(&decode_pdf_string(bytes, cmap));
                            }
                        }
                    }
                    b"TJ" if in_text => {
                        if let Some(Token::Array(items)) = operands.last() {
                            let cmap = active_font.as_ref().and_then(|f| font_maps.get(f));
                            for item in items {
                                match item {
                                    Token::Str(bytes) => {
                                        out.push_str(&decode_pdf_string(bytes, cmap));
                                    }
                                    Token::Num(adj)
                                        if *adj < -180.0
                                            && !out.ends_with(' ')
                                            && !out.ends_with('\n') =>
                                    {
                                        out.push(' ');
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    _ => {}
                }
                operands.clear();
            }
            other => {
                if operands.len() < 32 {
                    operands.push(other);
                }
            }
        }
    }
}

fn tokenize_content_stream(data: &[u8]) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < data.len() {
        i = skip_ws_and_comments(data, i);
        if i >= data.len() {
            break;
        }
        match data[i] {
            b'(' => {
                let (s, next) = read_literal_string(data, i);
                tokens.push(Token::Str(s));
                i = next;
            }
            b'<' if data.get(i + 1) == Some(&b'<') => {
                i = find_dict_end(data, i);
            }
            b'<' => {
                if let Some((s, next)) = read_hex_string_raw(data, i) {
                    tokens.push(Token::Str(s));
                    i = next;
                } else {
                    i += 1;
                }
            }
            b'[' => {
                let (arr, next) = read_array_tokens(data, i);
                tokens.push(Token::Array(arr));
                i = next;
            }
            b'/' => {
                if let Some((name, next)) = read_name(data, i) {
                    tokens.push(Token::Name(name.to_vec()));
                    i = next;
                } else {
                    i += 1;
                }
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => {
                let start = i;
                i += 1;
                while i < data.len() && (data[i].is_ascii_digit() || data[i] == b'.') {
                    i += 1;
                }
                if let Ok(s) = std::str::from_utf8(&data[start..i]) {
                    if let Ok(n) = s.parse::<f64>() {
                        tokens.push(Token::Num(n));
                    }
                }
            }
            _ => {
                let start = i;
                while i < data.len() && !is_ws(data[i]) && !is_delim(data[i]) {
                    i += 1;
                }
                if i > start {
                    tokens.push(Token::Op(data[start..i].to_vec()));
                } else {
                    i += 1;
                }
            }
        }
    }
    tokens
}

fn read_array_tokens(data: &[u8], pos: usize) -> (Vec<Token>, usize) {
    let mut items = Vec::new();
    let mut i = pos + 1;
    while i < data.len() {
        i = skip_ws_and_comments(data, i);
        if i >= data.len() {
            break;
        }
        if data[i] == b']' {
            return (items, i + 1);
        }
        match data[i] {
            b'(' => {
                let (s, next) = read_literal_string(data, i);
                items.push(Token::Str(s));
                i = next;
            }
            b'<' => {
                if let Some((s, next)) = read_hex_string_raw(data, i) {
                    items.push(Token::Str(s));
                    i = next;
                } else {
                    i += 1;
                }
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => {
                let start = i;
                i += 1;
                while i < data.len() && (data[i].is_ascii_digit() || data[i] == b'.') {
                    i += 1;
                }
                if let Ok(s) = std::str::from_utf8(&data[start..i]) {
                    if let Ok(n) = s.parse::<f64>() {
                        items.push(Token::Num(n));
                    }
                }
            }
            _ => i += 1,
        }
    }
    (items, i)
}

fn read_literal_string(data: &[u8], pos: usize) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut i = pos + 1;
    let mut depth = 1usize;
    while i < data.len() && depth > 0 {
        match data[i] {
            b'\\' => {
                i += 1;
                if i >= data.len() {
                    break;
                }
                match data[i] {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0C),
                    b'(' => out.push(b'('),
                    b')' => out.push(b')'),
                    b'\\' => out.push(b'\\'),
                    b'\r' => {
                        if data.get(i + 1) == Some(&b'\n') {
                            i += 1;
                        }
                    }
                    b'\n' => {}
                    b'0'..=b'7' => {
                        let mut val = u16::from(data[i] - b'0');
                        for _ in 0..2 {
                            if let Some(&next) = data.get(i + 1) {
                                if (b'0'..=b'7').contains(&next) {
                                    val = (val << 3) + u16::from(next - b'0');
                                    i += 1;
                                } else {
                                    break;
                                }
                            }
                        }
                        out.push((val & 0xFF) as u8);
                    }
                    other => out.push(other),
                }
                i += 1;
            }
            b'(' => {
                depth += 1;
                out.push(b'(');
                i += 1;
            }
            b')' => {
                depth -= 1;
                if depth > 0 {
                    out.push(b')');
                }
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    (out, i)
}

fn decode_pdf_string(bytes: &[u8], cmap: Option<&ToUnicodeMap>) -> String {
    if let Some(map) = cmap {
        return map.decode(bytes);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 4 {
        if let Some(s) = decode_utf16be_hex(&bytes[2..]) {
            return s;
        }
    }
    bytes.iter().map(|&b| win_ansi_byte_to_char(b)).collect()
}

fn win_ansi_byte_to_char(b: u8) -> char {
    match b {
        0x80 => '\u{20AC}',
        0x82 => '\u{201A}',
        0x83 => '\u{0192}',
        0x84 => '\u{201E}',
        0x85 => '\u{2026}',
        0x86 => '\u{2020}',
        0x87 => '\u{2021}',
        0x88 => '\u{02C6}',
        0x89 => '\u{2030}',
        0x8A => '\u{0160}',
        0x8B => '\u{2039}',
        0x8C => '\u{0152}',
        0x8E => '\u{017D}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201C}',
        0x94 => '\u{201D}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x98 => '\u{02DC}',
        0x99 => '\u{2122}',
        0x9A => '\u{0161}',
        0x9B => '\u{203A}',
        0x9C => '\u{0153}',
        0x9E => '\u{017E}',
        0x9F => '\u{0178}',
        _ => b as char,
    }
}

fn normalize_page_text(raw: &str) -> String {
    let mut lines = Vec::new();
    for line in raw.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let mut collapsed = String::new();
        let mut prev_ws = false;
        for ch in line.chars() {
            if ch.is_control() && ch != '\t' {
                continue;
            }
            if ch.is_whitespace() {
                if !prev_ws && !collapsed.is_empty() {
                    collapsed.push(' ');
                    prev_ws = true;
                }
            } else {
                collapsed.push(ch);
                prev_ws = false;
            }
        }
        let trimmed = collapsed.trim();
        if !trimmed.is_empty() {
            lines.push(trimmed.to_string());
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn zlib_compress(data: &[u8]) -> Vec<u8> {
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).unwrap();
        enc.finish().unwrap()
    }

    fn build_pdf(objs: &[(u32, Vec<u8>)], root_id: u32, extra_trailer: &str) -> Vec<u8> {
        let mut out = Vec::from(b"%PDF-1.4\n".as_slice());
        for (id, body) in objs {
            out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root {root_id} 0 R {extra_trailer} >>\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    fn stream_obj(dict_extra: &str, data: &[u8]) -> Vec<u8> {
        let mut buf =
            Vec::from(format!("<< /Length {} {dict_extra} >>\nstream\n", data.len()).as_bytes());
        buf.extend_from_slice(data);
        buf.extend_from_slice(b"\nendstream");
        buf
    }

    #[test]
    fn extracts_multipage_plain_text_with_tj_and_escaped_parens() {
        let c1 = b"BT /F1 12 Tf (Hello \\(Reed\\)) Tj T* [(Quiet) -220 (Reading)] TJ ET";
        let c2 = b"BT /F1 12 Tf (Second Page Content) Tj ET";
        let pdf = build_pdf(
            &[
                (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
                (
                    2,
                    b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".to_vec(),
                ),
                (
                    3,
                    b"<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>".to_vec(),
                ),
                (
                    4,
                    b"<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>".to_vec(),
                ),
                (5, stream_obj("", c1)),
                (6, stream_obj("", c2)),
            ],
            1,
            "",
        );
        let pages = extract_pdf_pages_text_from_bytes(&pdf).unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].0, 1);
        assert!(pages[0].1.contains("Hello (Reed)"));
        assert!(pages[0].1.contains("Quiet Reading"));
        assert_eq!(pages[1], (2, "Second Page Content".to_string()));
    }

    #[test]
    fn extracts_flate_compressed_content_stream() {
        let compressed = zlib_compress(b"BT /F1 12 Tf (Compressed Stream Text) Tj ET");
        let pdf = build_pdf(
            &[
                (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
                (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
                (
                    3,
                    b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".to_vec(),
                ),
                (4, stream_obj("/Filter /FlateDecode", &compressed)),
            ],
            1,
            "",
        );
        let pages = extract_pdf_pages_text_from_bytes(&pdf).unwrap();
        assert_eq!(pages, vec![(1, "Compressed Stream Text".to_string())]);
    }

    #[test]
    fn extracts_unicode_cjk_via_tounicode_cmap() {
        let cmap = b"/CIDInit /ProcSet findresource begin\n\
            1 beginbfchar\n<0001> <7559>\nendbfchar\n\
            1 beginbfrange\n<0002> <0004> [<767D> <9605> <8BFB>]\nendbfrange\n\
            endcmap";
        let compressed_cmap = zlib_compress(cmap);
        let content = zlib_compress(b"BT /F1 12 Tf <0001000200030004> Tj ET");
        let pdf = build_pdf(
            &[
                (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
                (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
                (
                    3,
                    b"<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 4 0 R >> >> /Contents 6 0 R >>"
                        .to_vec(),
                ),
                (
                    4,
                    b"<< /Type /Font /Subtype /Type0 /ToUnicode 5 0 R >>".to_vec(),
                ),
                (5, stream_obj("/Filter /FlateDecode", &compressed_cmap)),
                (6, stream_obj("/Filter /FlateDecode", &content)),
            ],
            1,
            "",
        );
        let pages = extract_pdf_pages_text_from_bytes(&pdf).unwrap();
        assert_eq!(pages, vec![(1, "留白阅读".to_string())]);
    }

    #[test]
    fn extracts_page_stored_in_compressed_object_stream() {
        let header = b"3 0 ";
        let obj3 = b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>";
        let mut objstm_raw = Vec::from(header.as_slice());
        objstm_raw.extend_from_slice(obj3);
        let objstm_compressed = zlib_compress(&objstm_raw);
        let content = b"BT /F1 12 Tf (Inside ObjStm) Tj ET";
        let pdf = build_pdf(
            &[
                (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
                (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
                (
                    10,
                    stream_obj(
                        &format!(
                            "/Type /ObjStm /N 1 /First {} /Filter /FlateDecode",
                            header.len()
                        ),
                        &objstm_compressed,
                    ),
                ),
                (4, stream_obj("", content)),
            ],
            1,
            "",
        );
        let pages = extract_pdf_pages_text_from_bytes(&pdf).unwrap();
        assert_eq!(pages, vec![(1, "Inside ObjStm".to_string())]);
    }

    #[test]
    fn rejects_encrypted_and_malformed_and_skips_blank_pages() {
        let encrypted = build_pdf(
            &[
                (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
                (2, b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec()),
            ],
            1,
            "/Encrypt 99 0 R",
        );
        assert!(extract_pdf_pages_text_from_bytes(&encrypted).is_err());
        assert!(extract_pdf_pages_text_from_bytes(b"not a pdf").is_err());

        let blank_pdf = build_pdf(
            &[
                (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
                (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
                (3, b"<< /Type /Page /Parent 2 0 R >>".to_vec()),
            ],
            1,
            "",
        );
        let pages = extract_pdf_pages_text_from_bytes(&blank_pdf).unwrap();
        assert!(pages.is_empty());
    }

    #[test]
    fn pdf_text_cancellable_stops_immediately() {
        let pdf = build_pdf(
            &[
                (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
                (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
                (3, b"<< /Type /Page /Parent 2 0 R >>".to_vec()),
            ],
            1,
            "",
        );
        let err = extract_pdf_pages_text_from_bytes_cancellable(&pdf, &|| true).unwrap_err();
        assert!(matches!(err, CoreError::Cancelled));
    }
}
