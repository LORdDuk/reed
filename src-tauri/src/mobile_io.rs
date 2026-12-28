#![cfg_attr(not(any(mobile, test)), allow(dead_code))]

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use reader_core::{
    is_supported_document_file, normalize_display_path, MAX_CBZ_BYTES, MAX_DOCUMENT_BYTES,
    MAX_DOCX_BYTES, MAX_EPUB_BYTES, MAX_HTML_BYTES, MAX_MOBI_BYTES, MAX_PDF_BYTES, MAX_PPTX_BYTES,
    MAX_TABULAR_BYTES, MAX_TXT_BYTES, MAX_XLSX_BYTES,
};
use tempfile::NamedTempFile;

const COPY_CHUNK_BYTES: usize = 64 * 1024;
const MAGIC_SNIFF_BYTES: usize = 68;
static UNIQUE_SUFFIX_SEQ: AtomicU64 = AtomicU64::new(0);

/// Maximum permitted imported byte length aligned with `reader-core` limits.
pub fn max_import_bytes_for_ext(ext: &str) -> u64 {
    match ext
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase()
        .as_str()
    {
        "md" | "markdown" | "mdown" | "mkd" | "mdx" => MAX_DOCUMENT_BYTES,
        "txt" | "log" => MAX_TXT_BYTES,
        "csv" | "tsv" => MAX_TABULAR_BYTES,
        "html" | "htm" => MAX_HTML_BYTES,
        "docx" => MAX_DOCX_BYTES,
        "xlsx" => MAX_XLSX_BYTES,
        "pptx" => MAX_PPTX_BYTES,
        "epub" => MAX_EPUB_BYTES,
        "cbz" => MAX_CBZ_BYTES,
        "mobi" | "azw3" => MAX_MOBI_BYTES,
        "pdf" => MAX_PDF_BYTES,
        _ => MAX_DOCUMENT_BYTES,
    }
}

fn percent_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let cleaned = stem.trim_end_matches([' ', '.']).to_ascii_uppercase();
    if matches!(
        cleaned.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return true;
    }
    if let Some(rest) = cleaned
        .strip_prefix("COM")
        .or_else(|| cleaned.strip_prefix("LPT"))
    {
        let mut chars = rest.chars();
        return matches!(chars.next(), Some('0'..='9' | '¹' | '²' | '³')) && chars.next().is_none();
    }
    false
}

fn strip_saf_volume_prefix(segment: &str) -> &str {
    // Strip known Android SAF document-ID prefixes (`primary:`, `home:`, `raw:`, `msf:`, or `<vol>:`)
    // without chopping literal colons inside filenames like `2026-01-01 12:30.md`.
    if let Some((prefix, rest)) = segment.split_once(':') {
        let lower = prefix.to_ascii_lowercase();
        let is_known_prefix = matches!(lower.as_str(), "primary" | "home" | "raw" | "msf")
            || (prefix.len() >= 4
                && prefix.len() <= 16
                && prefix.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'));
        if is_known_prefix && !rest.trim().is_empty() {
            return rest;
        }
    }
    segment
}

fn sanitize_segment_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    cleaned
        .trim()
        .trim_matches('.')
        .trim_end_matches([' ', '.'])
        .to_string()
}

fn infer_extension_from_magic(header: &[u8]) -> Result<&'static str, String> {
    if header.starts_with(b"%PDF-") {
        Ok("pdf")
    } else if header.starts_with(&[b'P', b'K', 0x03, 0x04]) {
        Ok("epub")
    } else if header.get(60..68) == Some(b"BOOKMOBI") {
        Ok("mobi")
    } else if header.contains(&0u8) {
        Err("不支持的二进制文件格式（仅支持 MD / MDX / TXT / LOG / CSV / TSV / HTML / DOCX / XLSX / PPTX / EPUB / MOBI / AZW3 / PDF）。".to_string())
    } else {
        Ok("md")
    }
}

/// Decode an Android SAF `content://` URI or local path into a safe, supported filename.
/// Rejects explicit unsupported extensions; falls back to magic-byte format detection only
/// when no extension is present.
#[cfg(test)]
pub fn extract_imported_file_name(
    raw_uri_or_path: &str,
    magic_header: &[u8],
) -> Result<String, String> {
    extract_imported_file_name_with_meta(raw_uri_or_path, magic_header).map(|(name, _)| name)
}

fn extract_imported_file_name_with_meta(
    raw_uri_or_path: &str,
    magic_header: &[u8],
) -> Result<(String, bool), String> {
    // Strip `?query` and `#fragment` BEFORE percent-decoding so encoded `%3F`/`%23` in filenames survive.
    let trimmed = raw_uri_or_path.trim();
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);

    // Decode up to twice because Android SAF URIs frequently encode `/` and `%` in document IDs.
    let once = percent_decode_lossy(without_query);
    let decoded = percent_decode_lossy(&once).replace('\\', "/");

    let last_raw_segment = decoded
        .rsplit('/')
        .find(|seg| !seg.trim().is_empty())
        .unwrap_or("document");

    // Strip leading SAF volume/document-ID prefix if present (e.g. `primary:a.md` or `raw:/.../a.pdf`).
    let candidate = strip_saf_volume_prefix(last_raw_segment);

    let safe = sanitize_segment_name(candidate);
    let safe = if safe.is_empty() || safe == "." || safe == ".." {
        "document".to_string()
    } else {
        safe
    };

    let (raw_stem, raw_ext) = match safe.rsplit_once('.') {
        Some((s, e)) if !s.trim().is_empty() && !e.trim().is_empty() => (s, Some(e)),
        _ => (safe.as_str(), None),
    };

    let stem: String = {
        let s = raw_stem.trim().trim_end_matches([' ', '.']);
        let prefix = s.split_once('.').map(|(p, _)| p).unwrap_or(s);
        if s.is_empty() || is_windows_reserved_stem(prefix) {
            "document".to_string()
        } else {
            s.chars().take(96).collect()
        }
    };

    let mut inferred_zip = false;
    let chosen_ext = match raw_ext {
        Some(ext) if is_supported_document_file(Path::new(&format!("a.{ext}"))) => {
            ext.to_ascii_lowercase()
        }
        Some(ext) => {
            return Err(format!(
                "不支持导入 .{ext} 格式（仅支持 MD / MDX / TXT / LOG / CSV / TSV / HTML / DOCX / XLSX / PPTX / EPUB / MOBI / AZW3 / PDF / CBZ）。"
            ));
        }
        None => {
            inferred_zip = magic_header.starts_with(&[b'P', b'K', 0x03, 0x04])
                || magic_header.starts_with(&[b'P', b'K', 0x05, 0x06])
                || magic_header.starts_with(&[b'P', b'K', 0x07, 0x08]);
            infer_extension_from_magic(magic_header)?.to_string()
        }
    };

    Ok((format!("{stem}.{chosen_ext}"), inferred_zip))
}

fn ensure_library_dir_safe(library_dir: &Path) -> Result<(), String> {
    match fs::symlink_metadata(library_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err("书架目录异常（不允许使用符号链接或非目录）。".to_string());
            }
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(library_dir).map_err(|e| format!("无法创建书架目录：{e}"))?;
            let meta =
                fs::symlink_metadata(library_dir).map_err(|e| format!("无法校验书架目录：{e}"))?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err("书架目录异常（不允许使用符号链接或非目录）。".to_string());
            }
            Ok(())
        }
        Err(err) => Err(format!("无法访问书架目录：{err}")),
    }
}

fn persist_unique_noclobber(
    mut temp: NamedTempFile,
    library_dir: &Path,
    desired_name: &str,
) -> Result<PathBuf, String> {
    let (stem, ext) = match desired_name.rsplit_once('.') {
        Some((s, e)) => (s, format!(".{e}")),
        None => (desired_name, String::new()),
    };

    let initial = library_dir.join(desired_name);
    temp = match temp.persist_noclobber(&initial) {
        Ok(_) => return Ok(initial),
        Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => err.file,
        Err(err) => return Err(format!("保存导入文件失败：{}", err.error)),
    };

    for idx in 2..=9999 {
        let candidate = library_dir.join(format!("{stem} ({idx}){ext}"));
        temp = match temp.persist_noclobber(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => err.file,
            Err(err) => return Err(format!("保存导入文件失败：{}", err.error)),
        };
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = UNIQUE_SUFFIX_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let fallback = library_dir.join(format!("{stem}-{ts}-{seq}{ext}"));
    temp.persist_noclobber(&fallback)
        .map(|_| fallback)
        .map_err(|err| format!("保存导入文件失败：{}", err.error))
}

// Only remember a basename in app-private storage. A source key is just a
// lookup hint: never reuse a file without comparing the complete byte stream.
fn source_marker(dir: &Path, hint: &str) -> PathBuf {
    dir.join(format!(".reed-source-{}", fnv1a_64_hex(hint)))
}

fn previous_import(dir: &Path, hint: &str) -> Option<PathBuf> {
    let bytes = reader_core::read_file_bounded(&source_marker(dir, hint), 512).ok()?;
    let name = std::str::from_utf8(&bytes).ok()?;
    if name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
        || !is_supported_document_file(Path::new(name))
    {
        return None;
    }
    let path = dir.join(name);
    let meta = fs::symlink_metadata(&path).ok()?;
    (meta.is_file() && !meta.file_type().is_symlink()).then_some(path)
}

fn same_import_bytes(path: &Path, temp: &NamedTempFile, len: u64) -> io::Result<bool> {
    let mut current = fs::File::open(path)?;
    if current.metadata()?.len() != len {
        return Ok(false);
    }
    let mut incoming = temp.reopen()?;
    let mut left = vec![0; COPY_CHUNK_BYTES];
    let mut right = vec![0; COPY_CHUNK_BYTES];
    loop {
        let n = incoming.read(&mut left)?;
        if n == 0 {
            return Ok(current.read(&mut right)? == 0);
        }
        current.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
    }
}

struct StagedDocument {
    path: PathBuf,
    new_marker: Option<PathBuf>,
}

impl StagedDocument {
    fn finish(self) -> PathBuf {
        if let (Some(marker), Some(name)) = (self.new_marker, self.path.file_name()) {
            // The index is a cache. Failure must never discard a successful copy.
            if let Some(dir) = marker.parent() {
                if let Ok(mut tmp) = NamedTempFile::new_in(dir) {
                    if io::Write::write_all(&mut tmp, name.to_string_lossy().as_bytes()).is_ok() {
                        let _ = tmp.persist(&marker);
                    }
                }
            }
        }
        self.path
    }
}

fn rollback_staged(staged: &[StagedDocument]) {
    for item in staged.iter().filter(|item| item.new_marker.is_some()) {
        let _ = fs::remove_file(&item.path);
    }
}

#[cfg(test)]
pub fn stage_stream_into_library<R: Read>(
    reader: R,
    library_dir: &Path,
    raw_hint: &str,
) -> Result<PathBuf, String> {
    stage_document(reader, library_dir, raw_hint).map(StagedDocument::finish)
}

/// Stream a document into `library_dir` atomically while enforcing per-format size limits.
fn stage_document<R: Read>(
    mut reader: R,
    library_dir: &Path,
    raw_hint: &str,
) -> Result<StagedDocument, String> {
    ensure_library_dir_safe(library_dir)?;

    let mut sniff_buf = vec![0u8; MAGIC_SNIFF_BYTES];
    let mut sniff_len = 0usize;
    while sniff_len < MAGIC_SNIFF_BYTES {
        match reader.read(&mut sniff_buf[sniff_len..]) {
            Ok(0) => break,
            Ok(n) => sniff_len += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(format!("读取导入文件失败：{err}")),
        }
    }
    sniff_buf.truncate(sniff_len);

    let (mut file_name, inferred_zip) = extract_imported_file_name_with_meta(raw_hint, &sniff_buf)?;
    let ext = Path::new(&file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("md");
    let max_bytes = max_import_bytes_for_ext(ext);

    let mut temp =
        NamedTempFile::new_in(library_dir).map_err(|err| format!("创建临时导入文件失败：{err}"))?;
    let mut written = sniff_buf.len() as u64;
    if written > max_bytes {
        return Err(format!(
            "文件体积超过当前格式上限（{} MiB）。",
            max_bytes / (1024 * 1024)
        ));
    }
    io::Write::write_all(&mut temp, &sniff_buf)
        .map_err(|err| format!("写入导入文件失败：{err}"))?;

    let mut chunk = vec![0u8; COPY_CHUNK_BYTES];
    loop {
        let read_n = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(format!("读取导入文件失败：{err}")),
        };
        written = written.saturating_add(read_n as u64);
        if written > max_bytes {
            return Err(format!(
                "文件体积超过当前格式上限（{} MiB）。",
                max_bytes / (1024 * 1024)
            ));
        }
        io::Write::write_all(&mut temp, &chunk[..read_n])
            .map_err(|err| format!("写入导入文件失败：{err}"))?;
    }

    io::Write::flush(&mut temp).map_err(|err| format!("刷新导入文件失败：{err}"))?;
    temp.as_file()
        .sync_all()
        .map_err(|err| format!("同步导入文件失败：{err}"))?;

    if inferred_zip {
        let sniffed = reader_core::sniff_zip_book_extension(temp.path());
        if matches!(sniffed, "docx" | "xlsx" | "pptx" | "cbz") {
            let cap = match sniffed {
                "docx" => MAX_DOCX_BYTES,
                "xlsx" => MAX_XLSX_BYTES,
                "pptx" => MAX_PPTX_BYTES,
                _ => MAX_CBZ_BYTES,
            };
            if written > cap {
                return Err(format!(
                    "文件体积超过当前格式上限（{} MiB）。",
                    cap / (1024 * 1024)
                ));
            }
            if let Some(stem) = file_name.strip_suffix(".epub") {
                file_name = format!("{stem}.{sniffed}");
            }
        }
    }

    if let Some(path) = previous_import(library_dir, raw_hint) {
        if path.extension() == Path::new(&file_name).extension()
            && same_import_bytes(&path, &temp, written).unwrap_or(false)
        {
            return Ok(StagedDocument {
                path,
                new_marker: None,
            });
        }
    }
    let dest = persist_unique_noclobber(temp, library_dir, &file_name)?;
    Ok(StagedDocument {
        path: PathBuf::from(normalize_display_path(&dest)),
        new_marker: Some(source_marker(library_dir, raw_hint)),
    })
}

/// Filter incoming Android Intent URI strings strictly to unique `content://` URIs.
pub fn filter_incoming_content_uris(uris: &[String]) -> Result<Vec<String>, String> {
    crate::commands::check_pick_count(uris.len())?;
    let mut out = Vec::new();
    for raw in uris {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > 4096 {
            continue;
        }
        if trimmed.chars().any(char::is_control) {
            continue;
        }
        let is_content_scheme = trimmed.len() > "content://".len()
            && trimmed.as_bytes()[..10].eq_ignore_ascii_case(b"content://");
        if !is_content_scheme {
            continue;
        }
        if !out.iter().any(|existing: &String| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    Ok(out)
}

#[cfg(mobile)]
pub fn import_content_uri_strings(
    app: &tauri::AppHandle,
    uris: Vec<String>,
    for_shelf: bool,
) -> Result<Vec<PathBuf>, String> {
    let filtered = filter_incoming_content_uris(&uris)?;
    if filtered.is_empty() {
        return Ok(Vec::new());
    }
    let mut file_paths = Vec::with_capacity(filtered.len());
    for raw in filtered {
        if let Ok(url) = tauri::Url::parse(&raw) {
            file_paths.push(tauri_plugin_dialog::FilePath::Url(url));
        }
    }
    if file_paths.is_empty() {
        return Ok(Vec::new());
    }
    import_picked_files(app, file_paths, for_shelf)
}

/// Stage a picked dictionary file (`.tsv`, `.txt`, `.json`, or StarDict `.zip`) into `dict_root_dir`.
pub fn stage_dictionary_stream_into_dir<R: Read>(
    mut reader: R,
    dict_root_dir: &Path,
    raw_hint: &str,
) -> Result<PathBuf, String> {
    const MAX_GLOSSARY_BYTES: u64 = 32 * 1024 * 1024;
    const MAX_ZIP_BYTES: u64 = 64 * 1024 * 1024;

    ensure_library_dir_safe(dict_root_dir)?;
    let trimmed = raw_hint.trim();
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let once = percent_decode_lossy(without_query);
    let decoded = percent_decode_lossy(&once).replace('\\', "/");
    let last_seg = decoded
        .rsplit('/')
        .find(|s| !s.trim().is_empty())
        .unwrap_or("dictionary");
    let safe_name = {
        let base_name = sanitize_segment_name(strip_saf_volume_prefix(last_seg));
        let stem = base_name.split('.').next().unwrap_or("").trim();
        let is_reserved = matches!(
            stem.to_ascii_uppercase().as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        );
        if is_reserved {
            format!("dict_{base_name}")
        } else {
            base_name
        }
    };
    let ext = Path::new(&safe_name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if !matches!(ext.as_str(), "tsv" | "txt" | "json" | "zip") {
        return Err(
            "不支持的词典文件格式（移动端支持 .tsv / .txt / .json 或 StarDict .zip）。".to_string(),
        );
    }

    let cap = if ext == "zip" {
        MAX_ZIP_BYTES
    } else {
        MAX_GLOSSARY_BYTES
    };
    let mut buf = Vec::new();
    let read_n = reader
        .by_ref()
        .take(cap.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|err| format!("读取词典文件失败：{err}"))?;
    if read_n as u64 > cap {
        return Err(format!(
            "词典文件超过大小上限（{} MiB）。",
            cap / (1024 * 1024)
        ));
    }

    if ext == "zip" {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let seq = UNIQUE_SUFFIX_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        let dest = dict_root_dir.join(format!("stardict-{ts}-{seq}"));
        let ifo_path = match reader_core::extract_stardict_zip_into_dir(&buf, &dest) {
            Ok(p) => p,
            Err(e) => {
                let _ = fs::remove_dir_all(&dest);
                return Err(e.to_string());
            }
        };
        return Ok(PathBuf::from(normalize_display_path(&ifo_path)));
    }

    let mut temp =
        NamedTempFile::new_in(dict_root_dir).map_err(|e| format!("创建临时词典失败：{e}"))?;
    io::Write::write_all(&mut temp, &buf).map_err(|e| format!("写入词典失败：{e}"))?;
    io::Write::flush(&mut temp).map_err(|e| format!("刷新词典失败：{e}"))?;
    let dest = dict_root_dir.join(&safe_name);
    temp.persist(&dest)
        .map(|_| PathBuf::from(normalize_display_path(&dest)))
        .map_err(|e| format!("保存词典失败：{}", e.error))
}

#[cfg(mobile)]
pub fn mobile_dictionary_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    use tauri::Manager;
    let base = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("无法获取应用数据目录：{err}"))?;
    Ok(base.join("dictionaries"))
}

#[cfg(mobile)]
pub fn import_picked_dictionary_file(
    app: &tauri::AppHandle,
    picked: tauri_plugin_dialog::FilePath,
) -> Result<PathBuf, String> {
    use tauri_plugin_fs::{FsExt, OpenOptions};
    let hint = picked.to_string();
    let dict_dir = mobile_dictionary_dir(app)?;
    let mut opts = OpenOptions::new();
    opts.read(true);
    let file = app
        .fs()
        .open(picked, opts)
        .map_err(|err| format!("无法打开所选词典：{err}"))?;
    stage_dictionary_stream_into_dir(file, &dict_dir, &hint)
}

pub const MAX_SAF_SYNC_FILES: usize = 2000;
pub const MAX_SAF_SYNC_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
const SAF_MANIFEST_FILE: &str = ".reed-saf-manifest.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafSyncEntryMeta {
    pub uri: String,
    pub relative_path: String,
    pub size: Option<u64>,
    pub last_modified: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafSyncSummary {
    pub root_path: PathBuf,
    pub display_name: String,
    pub copied: usize,
    pub skipped: usize,
    pub removed: usize,
    pub incomplete: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SafManifestFile {
    tree_uri: String,
    display_name: String,
    entries: std::collections::BTreeMap<String, SafManifestEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SafManifestEntry {
    size: u64,
    last_modified: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    annotation_revisions: Option<std::collections::BTreeMap<String, String>>,
}

pub fn is_valid_saf_content_uri(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 || trimmed.chars().any(char::is_control) {
        return false;
    }
    trimmed
        .get(..10)
        .is_some_and(|p| p.eq_ignore_ascii_case("content://"))
}

fn normalize_saf_relative_path(raw: &str) -> Option<String> {
    let normalized = raw.replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.contains('\0')
        || normalized.chars().any(char::is_control)
    {
        return None;
    }
    let parts: Vec<&str> = normalized.split('/').collect();
    for part in &parts {
        if part.is_empty() || *part == "." || *part == ".." || part.contains(':') {
            return None;
        }
    }
    Some(parts.join("/"))
}

pub fn is_allowed_saf_sync_relative_path(raw: &str) -> bool {
    let Some(rel) = normalize_saf_relative_path(raw) else {
        return false;
    };
    let lower = rel.to_ascii_lowercase();
    let segments: Vec<&str> = lower.split('/').collect();
    if segments.iter().any(|s| {
        matches!(
            *s,
            ".git" | "node_modules" | "target" | ".svn" | ".hg" | "__pycache__"
        )
    }) {
        return false;
    }
    if segments.len() == 3 && segments[0] == ".reed" && segments[1] == "annotations" {
        return lower.ends_with(".json");
    }
    if segments.iter().any(|s| s.starts_with('.')) {
        return false;
    }
    if is_supported_document_file(Path::new(&rel)) {
        return true;
    }
    let ext = Path::new(&rel)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "avif"
    )
}

fn fnv1a_64_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in input.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn prune_empty_ancestors(start: &Path, stop_root: &Path) {
    let mut cur = start;
    while cur != stop_root && cur.starts_with(stop_root) {
        match fs::read_dir(cur) {
            Ok(mut it) => {
                if it.next().is_none() {
                    let _ = fs::remove_dir(cur);
                } else {
                    break;
                }
            }
            Err(_) => break,
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }
}

/// Incrementally mirror allowed SAF tree entries into a local sandbox directory.
#[cfg(test)]
fn sync_saf_entries_into_dir<R: Read, F: FnMut(&str) -> Result<R, String>>(
    dest_root: &Path,
    tree_uri: &str,
    display_name: &str,
    entries: &[SafSyncEntryMeta],
    open_entry: F,
) -> Result<SafSyncSummary, String> {
    let store = reader_core::FileAnnotationStore::new(dest_root.join("app-notes"));
    sync_saf_listing(
        dest_root,
        tree_uri,
        display_name,
        entries,
        true,
        &store,
        open_entry,
    )
}

fn write_saf_manifest(path: &Path, manifest: &SafManifestFile) -> Result<(), String> {
    let parent = path.parent().ok_or("同步清单路径无效")?;
    let mut temp =
        NamedTempFile::new_in(parent).map_err(|e| format!("创建临时同步清单失败：{e}"))?;
    serde_json::to_writer(&mut temp, manifest).map_err(|e| format!("写入同步清单失败：{e}"))?;
    temp.as_file()
        .sync_all()
        .map_err(|e| format!("刷新同步清单失败：{e}"))?;
    temp.persist(path)
        .map_err(|e| format!("保存同步清单失败：{}", e.error))?;
    Ok(())
}

fn sync_saf_listing<R: Read, F: FnMut(&str) -> Result<R, String>>(
    dest_root: &Path,
    tree_uri: &str,
    display_name: &str,
    entries: &[SafSyncEntryMeta],
    complete: bool,
    annotations: &reader_core::FileAnnotationStore,
    mut open_entry: F,
) -> Result<SafSyncSummary, String> {
    // One writer owns the mirror and its manifest throughout a refresh.
    static SYNC_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _writer = SYNC_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    ensure_library_dir_safe(dest_root)?;
    let manifest_path = dest_root.join(SAF_MANIFEST_FILE);
    let prev_manifest: SafManifestFile = match fs::read(&manifest_path) {
        Ok(raw) => serde_json::from_slice(&raw)
            .map_err(|e| format!("同步清单损坏，已保留本地副本：{e}"))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => SafManifestFile::default(),
        Err(e) => return Err(format!("无法读取同步清单：{e}")),
    };
    let mut staged = Vec::new();

    let mut next_manifest = SafManifestFile {
        tree_uri: tree_uri.to_string(),
        display_name: display_name.to_string(),
        entries: std::collections::BTreeMap::new(),
    };

    let mut copied = 0usize;
    let mut skipped = 0usize;
    let mut removed = 0usize;
    let mut total_bytes = 0u64;
    let mut stopped_early = !complete;

    for entry in entries
        .iter()
        .filter(|e| is_allowed_saf_sync_relative_path(&e.relative_path))
    {
        if copied + skipped >= MAX_SAF_SYNC_FILES {
            stopped_early = true;
            break;
        }
        let Some(rel) = normalize_saf_relative_path(&entry.relative_path) else {
            continue;
        };
        if next_manifest.entries.contains_key(&rel) {
            return Err(format!("同步目录中存在重复文件：{rel}"));
        }
        let target_path = dest_root.join(&rel);
        let annotation = rel.to_ascii_lowercase().starts_with(".reed/annotations/");
        let old = prev_manifest.entries.get(&rel);
        if let Some(old_stamp) = old {
            if entry.last_modified > 0
                && old_stamp.last_modified == entry.last_modified
                && entry.size == Some(old_stamp.size)
                && (!annotation || old_stamp.annotation_revisions.is_some())
            {
                if let Ok(meta) = fs::symlink_metadata(&target_path) {
                    if !meta.file_type().is_symlink()
                        && meta.is_file()
                        && (annotation || meta.len() == old_stamp.size)
                    {
                        if total_bytes.saturating_add(meta.len()) > MAX_SAF_SYNC_TOTAL_BYTES {
                            stopped_early = true;
                            break;
                        }
                        skipped += 1;
                        total_bytes = total_bytes.saturating_add(meta.len());
                        next_manifest.entries.insert(rel, old_stamp.clone());
                        continue;
                    }
                }
            }
        }

        let ext = Path::new(&rel)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        let per_file_cap = if annotation {
            reader_core::MAX_SIDECAR_BYTES as u64
        } else if is_supported_document_file(Path::new(&rel)) {
            max_import_bytes_for_ext(ext)
        } else {
            24 * 1024 * 1024
        };
        if total_bytes.saturating_add(entry.size.unwrap_or(0)) > MAX_SAF_SYNC_TOTAL_BYTES {
            stopped_early = true;
            break;
        }

        let parent = target_path
            .parent()
            .ok_or_else(|| "同步目标路径异常。".to_string())?;
        fs::create_dir_all(parent).map_err(|e| format!("创建同步子目录失败：{e}"))?;

        let mut reader = open_entry(&entry.uri)?;
        let mut temp =
            NamedTempFile::new_in(parent).map_err(|e| format!("创建同步临时文件失败：{e}"))?;
        let mut chunk = vec![0u8; COPY_CHUNK_BYTES];
        let mut written = 0u64;
        loop {
            let n = match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(format!("读取同步文件失败：{err}")),
            };
            written = written.saturating_add(n as u64);
            if written > per_file_cap
                || total_bytes.saturating_add(written) > MAX_SAF_SYNC_TOTAL_BYTES
            {
                return Err(format!("同步文件 {rel} 超过体积上限。"));
            }
            io::Write::write_all(&mut temp, &chunk[..n])
                .map_err(|e| format!("写入同步文件失败：{e}"))?;
        }
        if entry.size.is_some_and(|expected| expected != written) {
            return Err(format!(
                "同步文件 {rel} 长度不符，原副本已保留，请重新同步。"
            ));
        }
        io::Write::flush(&mut temp).map_err(|e| format!("刷新同步文件失败：{e}"))?;
        total_bytes = total_bytes.saturating_add(written);
        copied += 1;
        next_manifest.entries.insert(
            rel.clone(),
            SafManifestEntry {
                size: written,
                last_modified: entry.last_modified,
                annotation_revisions: None,
            },
        );
        // Close the file handle while staging, even for very large directories.
        staged.push((rel, temp.into_temp_path(), annotation));
    }

    // No mirror changes until every input stream has been checked. Persist a
    // recoverable inventory first. An interrupted replacement can never match
    // an old timestamp, and a new mirror file remains tracked on the next scan.
    if !staged.is_empty() {
        let mut pending = prev_manifest.clone();
        pending.tree_uri.clone_from(&next_manifest.tree_uri);
        pending.display_name.clone_from(&next_manifest.display_name);
        for (rel, _, _) in &staged {
            let stamp = pending
                .entries
                .entry(rel.clone())
                .or_insert_with(|| next_manifest.entries[rel].clone());
            stamp.last_modified = 0;
        }
        write_saf_manifest(&manifest_path, &pending)?;
        for (rel, temp, annotation) in staged {
            let target_path = dest_root.join(&rel);
            if annotation {
                let revisions = annotations
                    .sync_portable_sidecar(
                        &temp,
                        &target_path,
                        prev_manifest
                            .entries
                            .get(&rel)
                            .and_then(|s| s.annotation_revisions.as_ref()),
                    )
                    .map_err(|err| format!("同步批注 {rel} 失败：{err}"))?;
                next_manifest
                    .entries
                    .get_mut(&rel)
                    .ok_or("同步清单缺少批注记录")?
                    .annotation_revisions = Some(revisions);
            } else {
                temp.persist(&target_path)
                    .map_err(|e| format!("保存同步文件 {rel} 失败：{}", e.error))?;
            }
        }
    }

    if stopped_early {
        for (old_rel, old_stamp) in &prev_manifest.entries {
            next_manifest
                .entries
                .entry(old_rel.clone())
                .or_insert_with(|| old_stamp.clone());
        }
    } else {
        for old_rel in prev_manifest.entries.keys() {
            // A missing source sidecar must never remove unsynced local notes.
            if !is_allowed_saf_sync_relative_path(old_rel)
                || old_rel
                    .to_ascii_lowercase()
                    .starts_with(".reed/annotations/")
            {
                continue;
            }
            if !next_manifest.entries.contains_key(old_rel) {
                let old_path = dest_root.join(old_rel);
                match fs::symlink_metadata(&old_path) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(format!("检查旧副本 {old_rel} 失败：{e}")),
                    Ok(m) if !m.file_type().is_symlink() && m.is_file() => {
                        fs::remove_file(&old_path)
                            .map_err(|e| format!("移除旧副本 {old_rel} 失败：{e}"))?;
                        if let Some(parent) = old_path.parent() {
                            prune_empty_ancestors(parent, dest_root);
                        }
                        removed += 1;
                    }
                    Ok(_) => continue,
                }
            }
        }
    }

    write_saf_manifest(&manifest_path, &next_manifest)?;

    Ok(SafSyncSummary {
        root_path: PathBuf::from(normalize_display_path(dest_root)),
        display_name: display_name.to_string(),
        copied,
        skipped,
        removed,
        incomplete: stopped_early,
    })
}

#[cfg(mobile)]
pub fn sync_saf_tree_listing(
    app: &tauri::AppHandle,
    listing: &tauri_plugin_reed_android::SafTreeListing,
) -> Result<SafSyncSummary, String> {
    use tauri::Manager;
    use tauri_plugin_fs::{FsExt, OpenOptions};

    let base = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("无法获取应用数据目录：{err}"))?;
    let slug: String = listing
        .display_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(24)
        .collect();
    let folder_id = format!(
        "{}-{}",
        if slug.is_empty() { "vault" } else { &slug },
        fnv1a_64_hex(&listing.tree_uri)
    );
    let dest_root = base.join("synced").join(folder_id);
    let entries: Vec<SafSyncEntryMeta> = listing
        .entries
        .iter()
        .map(|e| SafSyncEntryMeta {
            uri: e.uri.clone(),
            relative_path: e.relative_path.clone(),
            size: e.size,
            last_modified: e.last_modified,
        })
        .collect();
    let state = app.state::<crate::state::AppState>();
    {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let catalog = session.store.state();
        if !catalog.opened_targets.iter().any(|target| {
            target.kind == reader_core::WorkspaceKind::Folder
                && reader_core::paths_equal(Path::new(&target.path), &dest_root)
        }) {
            let mut usage = catalog.shelf_usage();
            usage.folders += 1;
            usage.validate()?;
        }
    }
    sync_saf_listing(
        &dest_root,
        &listing.tree_uri,
        &listing.display_name,
        &entries,
        listing.complete,
        &state.annotations,
        |uri_str| {
            if !is_valid_saf_content_uri(uri_str) {
                return Err("仅支持合法的 content:// SAF 文件 URI。".to_string());
            }
            let url = tauri::Url::parse(uri_str).map_err(|e| format!("无效的 SAF URI：{e}"))?;
            let mut opts = OpenOptions::new();
            opts.read(true);
            app.fs()
                .open(tauri_plugin_dialog::FilePath::Url(url), opts)
                .map_err(|e| format!("无法读取 SAF 文件：{e}"))
        },
    )
}

#[cfg(mobile)]
pub fn mobile_library_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    use tauri::Manager;
    let base = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("无法获取应用数据目录：{err}"))?;
    Ok(base.join("library"))
}

#[cfg(mobile)]
pub fn import_picked_files(
    app: &tauri::AppHandle,
    picked: Vec<tauri_plugin_dialog::FilePath>,
    for_shelf: bool,
) -> Result<Vec<PathBuf>, String> {
    use tauri::Manager;
    use tauri_plugin_fs::{FsExt, OpenOptions};

    crate::commands::check_pick_count(picked.len())?;
    let library_dir = mobile_library_dir(app)?;
    ensure_library_dir_safe(&library_dir)?;
    // Serialize staging so a second intent cannot reuse an uncommitted copy.
    static STAGE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = STAGE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let mut seen = std::collections::HashSet::new();
    let files: Vec<_> = picked
        .into_iter()
        .filter(|p| seen.insert(p.to_string()))
        .collect();
    let check_capacity = |paths: &[Option<&Path>]| -> Result<(), String> {
        if !for_shelf {
            return Ok(());
        }
        let state = app.state::<crate::state::AppState>();
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let new_roots = paths
            .iter()
            .filter(|path| {
                !path.is_some_and(|p| {
                    session
                        .workspaces
                        .iter()
                        .any(|ws| ws.scope.allows_document(p))
                })
            })
            .count();
        let mut usage = session.store.state().shelf_usage();
        usage.files += new_roots;
        usage.validate()
    };
    let previous: Vec<_> = files
        .iter()
        .map(|p| previous_import(&library_dir, &p.to_string()))
        .collect();
    check_capacity(&previous.iter().map(Option::as_deref).collect::<Vec<_>>())?;

    let mut staged = Vec::with_capacity(files.len());
    let stage_all = || -> Result<(), String> {
        for file_path in files {
            let hint = file_path.to_string();
            let mut opts = OpenOptions::new();
            opts.read(true);
            let file = app
                .fs()
                .open(file_path, opts)
                .map_err(|err| format!("无法打开所选文档：{err}"))?;
            staged.push(stage_document(file, &library_dir, &hint)?);
        }
        // A source with changed content needs a new slot even if its URI is unchanged.
        check_capacity(
            &staged
                .iter()
                .map(|s| Some(s.path.as_path()))
                .collect::<Vec<_>>(),
        )
    };
    if let Err(err) = stage_all() {
        rollback_staged(&staged);
        return Err(err);
    }
    Ok(staged.into_iter().map(StagedDocument::finish).collect())
}

#[cfg(mobile)]
pub fn write_mobile_picked_file(
    app: &tauri::AppHandle,
    dest: tauri_plugin_dialog::FilePath,
    bytes: &[u8],
) -> Result<String, String> {
    use tauri_plugin_fs::{FsExt, OpenOptions};

    let label = dest.to_string();
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    let mut file = app
        .fs()
        .open(dest, opts)
        .map_err(|err| format!("无法创建导出文件：{err}"))?;
    io::Write::write_all(&mut file, bytes).map_err(|err| format!("写入导出文件失败：{err}"))?;
    io::Write::flush(&mut file).map_err(|err| format!("刷新导出文件失败：{err}"))?;
    file.sync_all()
        .map_err(|err| format!("同步导出文件失败：{err}"))?;
    Ok(label)
}

#[cfg(mobile)]
pub fn read_mobile_picked_file_bounded(
    app: &tauri::AppHandle,
    src: tauri_plugin_dialog::FilePath,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    use tauri_plugin_fs::{FsExt, OpenOptions};

    let mut opts = OpenOptions::new();
    opts.read(true);
    let file = app
        .fs()
        .open(src, opts)
        .map_err(|err| format!("无法读取所选文件：{err}"))?;
    let mut buf = Vec::new();
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|err| format!("读取文件失败：{err}"))?;
    if buf.len() > max_bytes {
        return Err(format!(
            "文件超过大小上限（{} MiB）。",
            max_bytes / (1024 * 1024)
        ));
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn extract_file_name_decodes_saf_uris_and_magic_headers() {
        assert_eq!(
            extract_imported_file_name(
                "content://com.android.externalstorage.documents/document/primary%3ADocuments%2F%E4%B8%AD%E6%96%87%E7%AC%94%E8%AE%B0.md",
                b"# Title",
            )
            .unwrap(),
            "中文笔记.md"
        );
        assert_eq!(
            extract_imported_file_name(
                "content://com.android.providers.downloads.documents/document/raw%3A%2Fstorage%2Femulated%2F0%2FDownload%2Fpaper%201.pdf",
                b"%PDF-1.7",
            )
            .unwrap(),
            "paper 1.pdf"
        );
        assert_eq!(
            extract_imported_file_name(
                "content://com.android.externalstorage.documents/document/primary%3ADocuments%2FC%23Notes.md?foo=bar",
                b"# C#",
            )
            .unwrap(),
            "C#Notes.md"
        );
        assert_eq!(
            extract_imported_file_name(
                "content://com.android.externalstorage.documents/document/primary%3ADocuments%2F2026-01-01%2012%3A30.md",
                b"# Log",
            )
            .unwrap(),
            "2026-01-01 12_30.md"
        );
        assert_eq!(
            extract_imported_file_name(
                "content://com.android.providers.downloads.documents/document/42",
                b"%PDF-1.4",
            )
            .unwrap(),
            "42.pdf"
        );
        assert_eq!(
            extract_imported_file_name("content://provider/document/book_item", b"PK\x03\x04rest")
                .unwrap(),
            "book_item.epub"
        );
        assert_eq!(
            extract_imported_file_name("content://provider/document/CON", b"hello").unwrap(),
            "document.md"
        );
    }

    #[test]
    fn extract_file_name_rejects_unsupported_ext_and_binary_fallback() {
        assert!(extract_imported_file_name("file:///bad:name*%3F.exe", b"hello").is_err());
        assert!(extract_imported_file_name("file:///malware.exe", b"hello").is_err());
        assert!(extract_imported_file_name("file:///photo.jpg", b"\xff\xd8\xff\xe0").is_err());
        assert!(
            extract_imported_file_name("content://provider/document/blob", b"abc\x00def").is_err()
        );
        assert_eq!(
            extract_imported_file_name("   ", b"%PDF-1.5").unwrap(),
            "document.pdf"
        );
    }

    #[test]
    fn max_import_bytes_matches_reader_core_limits() {
        assert_eq!(max_import_bytes_for_ext("md"), MAX_DOCUMENT_BYTES);
        assert_eq!(max_import_bytes_for_ext("mdx"), MAX_DOCUMENT_BYTES);
        assert_eq!(max_import_bytes_for_ext("TXT"), MAX_TXT_BYTES);
        assert_eq!(max_import_bytes_for_ext("log"), MAX_TXT_BYTES);
        assert_eq!(max_import_bytes_for_ext("csv"), MAX_TABULAR_BYTES);
        assert_eq!(max_import_bytes_for_ext("tsv"), MAX_TABULAR_BYTES);
        assert_eq!(max_import_bytes_for_ext("html"), MAX_HTML_BYTES);
        assert_eq!(max_import_bytes_for_ext("docx"), MAX_DOCX_BYTES);
        assert_eq!(max_import_bytes_for_ext(".epub"), MAX_EPUB_BYTES);
        assert_eq!(max_import_bytes_for_ext("mobi"), MAX_MOBI_BYTES);
        assert_eq!(max_import_bytes_for_ext("AZW3"), MAX_MOBI_BYTES);
        assert_eq!(max_import_bytes_for_ext("pdf"), MAX_PDF_BYTES);
    }

    #[test]
    fn extract_file_name_sniffs_extensionless_bookmobi_header() {
        let mut hdr = vec![0u8; 78];
        hdr[0..6].copy_from_slice(b"mybook");
        hdr[60..68].copy_from_slice(b"BOOKMOBI");
        assert_eq!(
            extract_imported_file_name("content://provider/document/99", &hdr).unwrap(),
            "99.mobi"
        );
    }

    #[test]
    fn stage_stream_sniffs_extensionless_docx_and_epub_zip() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let make_zip = |entry: &str, content: &[u8]| -> Vec<u8> {
            let mut buf = io::Cursor::new(Vec::new());
            {
                let mut writer = ZipWriter::new(&mut buf);
                let opts =
                    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
                writer.start_file(entry, opts).unwrap();
                writer.write_all(content).unwrap();
                writer.finish().unwrap();
            }
            buf.into_inner()
        };

        let temp = TempDir::new().unwrap();
        let lib = temp.path().join("library");
        let docx_bytes = make_zip("word/document.xml", b"<w:document/>");
        let xlsx_bytes = make_zip("xl/workbook.xml", b"<workbook/>");
        let pptx_bytes = make_zip("ppt/presentation.xml", b"<p:presentation/>");
        let epub_bytes = make_zip("META-INF/container.xml", b"<container/>");

        let p_docx = stage_stream_into_library(
            io::Cursor::new(docx_bytes),
            &lib,
            "content://provider/document/42",
        )
        .unwrap();
        let p_xlsx = stage_stream_into_library(
            io::Cursor::new(xlsx_bytes),
            &lib,
            "content://provider/document/42",
        )
        .unwrap();
        let p_pptx = stage_stream_into_library(
            io::Cursor::new(pptx_bytes),
            &lib,
            "content://provider/document/42",
        )
        .unwrap();
        let p_epub = stage_stream_into_library(
            io::Cursor::new(epub_bytes),
            &lib,
            "content://provider/document/42",
        )
        .unwrap();

        assert!(
            p_docx.ends_with("42.docx"),
            "expected .docx, got {p_docx:?}"
        );
        assert!(
            p_xlsx.ends_with("42.xlsx"),
            "expected .xlsx, got {p_xlsx:?}"
        );
        assert!(
            p_pptx.ends_with("42.pptx"),
            "expected .pptx, got {p_pptx:?}"
        );
        assert!(
            p_epub.ends_with("42.epub"),
            "expected .epub, got {p_epub:?}"
        );
    }

    #[test]
    fn stage_stream_deduplicates_filenames_and_preserves_content() {
        let temp = TempDir::new().unwrap();
        let lib = temp.path().join("library");

        let p1 = stage_stream_into_library(
            io::Cursor::new(b"# First\nHello"),
            &lib,
            "content://docs/primary%3Anotes.md",
        )
        .unwrap();
        let p2 = stage_stream_into_library(
            io::Cursor::new(b"# Second\nWorld"),
            &lib,
            "content://docs/primary%3Anotes.md",
        )
        .unwrap();

        assert!(p1.ends_with("notes.md"));
        assert!(p2.ends_with("notes (2).md"));
        assert_eq!(fs::read_to_string(&p1).unwrap(), "# First\nHello");
        assert_eq!(fs::read_to_string(&p2).unwrap(), "# Second\nWorld");
    }

    #[test]
    fn repeated_import_reuses_only_unchanged_source_and_rollback_keeps_it() {
        let temp = TempDir::new().unwrap();
        let dir = reader_core::canonical_display_path(temp.path()).join("library");
        let uri = "content://first/document/book.md";
        let original = stage_stream_into_library(&b"# A"[..], &dir, uri).unwrap();
        let reused = stage_document(&b"# A"[..], &dir, uri).unwrap();
        assert_eq!(original, reused.path);
        let other = stage_document(&b"# A"[..], &dir, "content://other/document/book.md").unwrap();
        assert_ne!(other.path, original);
        let changed = stage_document(&b"# B"[..], &dir, uri).unwrap();
        assert_ne!(changed.path, original);
        let copies = [reused, other, changed];
        rollback_staged(&copies);
        assert!(!copies[1].path.exists() && !copies[2].path.exists());
        assert_eq!(fs::read(&original).unwrap(), b"# A");
        assert_eq!(
            stage_stream_into_library(&b"# A"[..], &dir, uri).unwrap(),
            original
        );
    }

    #[test]
    fn stage_stream_rejects_oversized_import_without_leaving_file() {
        let temp = TempDir::new().unwrap();
        let lib = temp.path().join("library");
        let oversized = vec![b'a'; (MAX_DOCUMENT_BYTES as usize) + 16];

        let err = stage_stream_into_library(io::Cursor::new(oversized), &lib, "big.md")
            .expect_err("oversized markdown must fail");
        assert!(err.contains("上限"));
        assert!(!lib.join("big.md").exists());
    }

    #[test]
    fn filter_incoming_content_uris_keeps_only_unique_content_scheme() {
        let mut raw = vec![
            "content://com.android.externalstorage.documents/document/primary%3Abook.epub"
                .to_string(),
            "CONTENT://com.android.providers.downloads.documents/document/42".to_string(),
            "content://com.android.externalstorage.documents/document/primary%3Abook.epub"
                .to_string(),
            "file:///etc/passwd".to_string(),
            "javascript:alert(1)".to_string(),
            "https://example.com/a.pdf".to_string(),
            "content://bad\nuri".to_string(),
            "   ".to_string(),
        ];
        let filtered = filter_incoming_content_uris(&raw).unwrap();
        assert_eq!(filtered.len(), 2);
        assert!(filtered[0].starts_with("content://"));
        assert!(filtered[1].starts_with("CONTENT://"));

        raw.clear();
        for i in 0..(crate::commands::MAX_PICK_ITEMS + 1) {
            raw.push(format!("content://provider/doc/{i}"));
        }
        assert!(filter_incoming_content_uris(&raw)
            .unwrap_err()
            .contains("上限"));
    }

    #[test]
    fn stage_dictionary_supports_tsv_and_rejects_bad_ext() {
        let temp = TempDir::new().unwrap();
        let dict_dir = temp.path().join("dicts");
        let tsv = b"hello\t\xe4\xbd\xa0\xe5\xa5\xbd\n";
        let path = stage_dictionary_stream_into_dir(
            io::Cursor::new(tsv),
            &dict_dir,
            "content://provider/document/primary%3Ag.tsv",
        )
        .unwrap();
        assert!(path.ends_with("g.tsv"));
        let reserved = stage_dictionary_stream_into_dir(
            io::Cursor::new(tsv),
            &dict_dir,
            "content://provider/document/primary%3ACON.tsv",
        )
        .unwrap();
        assert!(reserved.ends_with("dict_CON.tsv"));
        assert!(stage_dictionary_stream_into_dir(
            io::Cursor::new(b"x"),
            &dict_dir,
            "file:///bad.exe"
        )
        .is_err());
    }

    fn saf_entry(name: &str, n: u64, t: i64) -> SafSyncEntryMeta {
        SafSyncEntryMeta {
            uri: name.into(),
            relative_path: name.into(),
            size: Some(n),
            last_modified: t,
        }
    }

    #[test]
    fn saf_length_mismatch_preserves_previous_copy_and_forces_retry() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dest = tmp.path();
        sync_saf_entries_into_dir(dest, "tree", "Vault", &[saf_entry("a.md", 6, 6)], |_| {
            Ok(io::Cursor::new(b"before".to_vec()))
        })
        .unwrap();
        assert_eq!(fs::read(dest.join("a.md")).unwrap(), b"before");
        let list = [saf_entry("a.md", 6, 7)];
        let result = sync_saf_entries_into_dir(dest, "tree", "Vault", &list, |_| {
            Ok(io::Cursor::new(b"abc".to_vec()))
        });
        assert!(result.is_err());
        assert_eq!(fs::read(dest.join("a.md")).unwrap(), b"before");
        let retry = sync_saf_entries_into_dir(dest, "tree", "Vault", &list, |_| {
            Ok(io::Cursor::new(b"abcdef".to_vec()))
        })
        .unwrap();
        assert_eq!(retry.copied, 1);
        assert_eq!(fs::read(dest.join("a.md")).unwrap(), b"abcdef");
        fs::write(dest.join("a.md"), b"ab").unwrap();
        assert_eq!(
            sync_saf_entries_into_dir(dest, "tree", "Vault", &list, |_| Ok(io::Cursor::new(
                b"abcdef"
            )))
            .unwrap()
            .copied,
            1
        );
        let mut item = saf_entry("zero.md", 0, 1);
        assert!(sync_saf_entries_into_dir(
            dest,
            "tree",
            "Vault",
            std::slice::from_ref(&item),
            |_| Ok(io::Cursor::new(b"x"))
        )
        .is_err());
        item.size = None;
        sync_saf_entries_into_dir(dest, "tree", "Vault", &[item], |_| {
            Ok(io::Cursor::new(b"x"))
        })
        .unwrap();
        assert_eq!(fs::read(dest.join("zero.md")).unwrap(), b"x");
    }

    #[test]
    fn saf_failed_read_preserves_disk_and_manifest() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dest = tmp.path();
        let old = [saf_entry("a.md", 3, 1), saf_entry("b.md", 3, 1)];
        let new = [saf_entry("a.md", 3, 2), saf_entry("b.md", 3, 2)];
        sync_saf_entries_into_dir(dest, "tree", "Vault", &old, |_| {
            Ok(io::Cursor::new(b"old".to_vec()))
        })
        .unwrap();
        let failed = sync_saf_entries_into_dir(dest, "tree", "Vault", &new, |uri| {
            if uri == "b.md" {
                return Err("simulated provider failure".to_string());
            }
            Ok(io::Cursor::new(b"new".to_vec()))
        });
        assert!(failed.is_err());
        assert_eq!(fs::read(dest.join("a.md")).unwrap(), b"old");
        assert_eq!(fs::read(dest.join("b.md")).unwrap(), b"old");
        let retry = sync_saf_entries_into_dir(dest, "tree", "Vault", &old, |_| {
            Ok(io::Cursor::new(b"old".to_vec()))
        })
        .unwrap();
        assert_eq!(retry.skipped, 2);
        assert_eq!(fs::read(dest.join("a.md")).unwrap(), b"old");
    }

    #[test]
    fn saf_failed_first_sync_leaves_no_orphan() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dest = tmp.path();
        let entries = [saf_entry("a.md", 3, 1), saf_entry("b.md", 3, 1)];
        let failure = sync_saf_entries_into_dir(dest, "tree", "Vault", &entries, |uri| {
            if uri == "b.md" {
                return Err("storage disconnected".to_string());
            }
            Ok(io::Cursor::new(b"one".to_vec()))
        });
        assert!(failure.is_err());
        assert!(!dest.join("a.md").exists());
        let rescan =
            sync_saf_entries_into_dir(dest, "tree", "Vault", &[saf_entry("b.md", 3, 2)], |_| {
                Ok(io::Cursor::new(b"two".to_vec()))
            })
            .unwrap();
        assert!(!rescan.incomplete);
        assert_eq!(rescan.removed, 0);
        assert!(dest.join("b.md").is_file());
        assert!(!dest.join("a.md").exists());
    }

    #[test]
    fn saf_manifest_failure_leaves_staged_files_uninstalled_and_retryable() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dest = tmp.path();
        let manifest = dest.join(SAF_MANIFEST_FILE);
        let entries = [saf_entry("empty.md", 0, 1)];
        let failure = sync_saf_entries_into_dir(dest, "tree", "Vault", &entries, |_| {
            // Simulate a failed manifest replacement after the provider opened.
            fs::create_dir(&manifest).unwrap();
            Ok(io::Cursor::new(b""))
        });
        assert!(failure.unwrap_err().contains("同步清单"));
        assert!(!dest.join("empty.md").exists());
        fs::remove_dir(&manifest).unwrap();
        let retry = sync_saf_entries_into_dir(dest, "tree", "Vault", &entries, |_| {
            Ok(io::Cursor::new(b""))
        })
        .unwrap();
        assert_eq!(retry.copied, 1);
        assert_eq!(fs::metadata(dest.join("empty.md")).unwrap().len(), 0);
        let duplicate = [saf_entry("empty.md", 3, 2), saf_entry("empty.md", 0, 1)];
        let failure = sync_saf_entries_into_dir(dest, "tree", "Vault", &duplicate, |_| {
            Ok(io::Cursor::new(b"new"))
        });
        assert!(failure.unwrap_err().contains("重复文件"));
        assert_eq!(fs::metadata(dest.join("empty.md")).unwrap().len(), 0);
    }

    #[test]
    fn saf_interrupted_install_rechecks_files_and_cleans_only_known_entries() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dest = tmp.path();
        let old = [saf_entry("a.md", 3, 1)];
        sync_saf_entries_into_dir(dest, "tree", "Vault", &old, |_| Ok(io::Cursor::new(b"old")))
            .unwrap();
        fs::write(dest.join("unrelated.md"), "keep").unwrap();
        let changed = [
            saf_entry("a.md", 3, 2),
            saf_entry("extra.md", 3, 1),
            saf_entry(".reed/annotations/invalid.json", 3, 2),
        ];
        assert!(
            sync_saf_entries_into_dir(dest, "tree", "Vault", &changed, |_| Ok(io::Cursor::new(
                b"new"
            )))
            .is_err()
        );
        assert_eq!(fs::read(dest.join("a.md")).unwrap(), b"new");
        let retry =
            sync_saf_entries_into_dir(dest, "tree", "Vault", &old, |_| Ok(io::Cursor::new(b"old")))
                .unwrap();
        assert_eq!((retry.copied, retry.removed), (1, 1));
        assert_eq!(fs::read(dest.join("a.md")).unwrap(), b"old");
        assert!(!dest.join("extra.md").exists());
        assert!(dest.join("unrelated.md").exists());
    }

    #[test]
    fn saf_unknown_timestamp_refreshes_and_partial_listings_never_prune() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join("vault");
        let store = reader_core::FileAnnotationStore::new(temp.path().join("store"));
        let sync = |entries: &[SafSyncEntryMeta], complete, byte: u8| {
            sync_saf_listing(&root, "tree", "Vault", entries, complete, &store, |_| {
                Ok(io::Cursor::new([byte]))
            })
            .unwrap()
        };
        let entry = [SafSyncEntryMeta {
            uri: "content://t/a".into(),
            relative_path: "a.md".into(),
            size: Some(1),
            last_modified: 0,
        }];
        sync(&entry, true, b'A');
        assert_eq!(sync(&entry, true, b'B').skipped, 0);
        assert_eq!(fs::read(root.join("a.md")).unwrap(), b"B");
        let filtered: Vec<_> = (0..MAX_SAF_SYNC_FILES)
            .map(|i| SafSyncEntryMeta {
                uri: format!("content://t/{i}"),
                relative_path: format!("{i}.dat"),
                size: Some(1),
                last_modified: 1,
            })
            .collect();
        for entries in [&filtered[..], &[]] {
            let partial = sync(entries, false, 0);
            assert!(partial.incomplete);
            assert_eq!(partial.removed, 0);
            assert!(root.join("a.md").is_file());
        }
        assert_eq!(sync(&[], true, 0).removed, 1);
        assert!(!root.join("a.md").exists());
    }

    #[test]
    fn saf_keeps_local_edits_and_resolves_conflicts_across_reimports() {
        use serde_json::{json, Value};
        let temp = TempDir::new().unwrap();
        let root = temp.path().join("vault");
        let rel = ".reed/annotations/a.json";
        let note = |id: &str, text: &str, time: i32| {
            json!({
                "id":id, "note":text, "createdAt":1, "updatedAt":time,
                "anchor":{"exact":"quote", "prefix":"", "suffix":"", "sourceLine":1}
            })
        };
        let encode = |notes: Vec<Value>| {
            serde_json::to_vec(&json!({
                "version":1, "docPath":"a.md", "annotations":notes
            }))
            .unwrap()
        };
        let sync = |notes| {
            let bytes = encode(notes);
            let entry = SafSyncEntryMeta {
                uri: "content://t/notes".into(),
                relative_path: rel.into(),
                size: Some(bytes.len() as u64),
                last_modified: 0,
            };
            sync_saf_entries_into_dir(&root, "tree", "Vault", &[entry], |_| {
                Ok(io::Cursor::new(&bytes))
            })
            .unwrap();
        };
        let read = || {
            let doc: Value = serde_json::from_slice(&fs::read(root.join(rel)).unwrap()).unwrap();
            let mut texts = doc["annotations"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a["note"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            texts.sort();
            texts
        };
        let a = note("a", "A", 1);
        let b = note("b", "B", 2);
        let c = note("c", "C", 3);
        sync(vec![a.clone()]);
        fs::write(root.join(rel), encode(vec![a.clone(), b.clone()])).unwrap();
        sync(vec![a, c.clone()]);
        assert_eq!(read(), ["A", "B", "C"]);

        fs::write(
            root.join(rel),
            encode(vec![note("a", "local", 4), b, c.clone()]),
        )
        .unwrap();
        let remote = note("a", "remote", 5);
        for _ in 0..2 {
            sync(vec![remote.clone(), c.clone()]);
            assert_eq!(read(), ["B", "C", "local", "remote"]);
        }
        sync(vec![remote.clone()]);
        assert_eq!(read(), ["B", "local", "remote"]);
        // Explicit local deletion survives a refresh of an unchanged source revision.
        fs::write(root.join(rel), encode(vec![note("b", "B", 2)])).unwrap();
        sync(vec![remote]);
        assert_eq!(read(), ["B"]);
        sync_saf_entries_into_dir(&root, "tree", "Vault", &[], |_| Ok(io::empty())).unwrap();
        assert_eq!(read(), ["B"]);
    }

    #[test]
    fn sync_saf_entries_is_incremental_and_blocks_traversal() {
        let temp = TempDir::new().unwrap();
        let dest = temp.path().join("vault");
        let mut blobs = std::collections::HashMap::new();
        blobs.insert("content://t/a".to_string(), b"# Hello".to_vec());
        blobs.insert("content://t/img".to_string(), vec![1, 2, 3, 4]);
        blobs.insert(
            "content://t/ann".to_string(),
            br#"{"version":1,"docPath":"notes/a.md","annotations":[]}"#.to_vec(),
        );
        blobs.insert("content://t/bad".to_string(), b"nope".to_vec());

        let entries_v1 = vec![
            SafSyncEntryMeta {
                uri: "content://t/a".to_string(),
                relative_path: "notes/a.md".to_string(),
                size: Some(7),
                last_modified: 100,
            },
            SafSyncEntryMeta {
                uri: "content://t/img".to_string(),
                relative_path: "notes/pic.png".to_string(),
                size: Some(4),
                last_modified: 100,
            },
            SafSyncEntryMeta {
                uri: "content://t/ann".to_string(),
                relative_path: ".reed/annotations/a.json".to_string(),
                size: Some(blobs["content://t/ann"].len() as u64),
                last_modified: 100,
            },
            SafSyncEntryMeta {
                uri: "content://t/bad".to_string(),
                relative_path: "../escape.md".to_string(),
                size: Some(4),
                last_modified: 100,
            },
        ];

        let s1 = sync_saf_entries_into_dir(&dest, "content://tree/1", "Vault", &entries_v1, |u| {
            Ok(io::Cursor::new(blobs.get(u).cloned().unwrap_or_default()))
        })
        .unwrap();
        assert_eq!(s1.copied, 3);
        assert_eq!(s1.skipped, 0);
        assert_eq!(s1.removed, 0);
        assert!(dest.join("notes/a.md").is_file());
        assert!(dest.join("notes/pic.png").is_file());
        assert!(dest.join(".reed/annotations/a.json").is_file());
        assert!(!temp.path().join("escape.md").exists());

        // Second sync with unchanged metadata skips all 3 files.
        let s2 = sync_saf_entries_into_dir(
            &dest,
            "content://tree/1",
            "Vault",
            &entries_v1,
            |_| -> Result<io::Cursor<Vec<u8>>, String> {
                panic!("unchanged files should be skipped")
            },
        )
        .unwrap();
        assert_eq!(s2.copied, 0);
        assert_eq!(s2.skipped, 3);

        // Removing pic.png cleans it up; modifying a.md re-copies it.
        blobs.insert("content://t/a".to_string(), b"# Updated".to_vec());
        let entries_v2 = vec![
            SafSyncEntryMeta {
                uri: "content://t/a".to_string(),
                relative_path: "notes/a.md".to_string(),
                size: Some(9),
                last_modified: 200,
            },
            entries_v1[2].clone(),
        ];
        let s3 = sync_saf_entries_into_dir(&dest, "content://tree/1", "Vault", &entries_v2, |u| {
            Ok(io::Cursor::new(blobs.get(u).cloned().unwrap_or_default()))
        })
        .unwrap();
        assert_eq!(s3.copied, 1);
        assert_eq!(s3.skipped, 1);
        assert_eq!(s3.removed, 1);
        assert!(!dest.join("notes/pic.png").exists());
        assert_eq!(
            fs::read_to_string(dest.join("notes/a.md")).unwrap(),
            "# Updated"
        );
    }

    #[test]
    fn saf_sync_filters_before_cap_and_preserves_existing_on_byte_cap() {
        let temp = TempDir::new().unwrap();
        let dest = temp.path().join("vault-cap");

        // 2005 ignored entries followed by 1 valid markdown note should still sync the note.
        let mut entries: Vec<SafSyncEntryMeta> = (0..(MAX_SAF_SYNC_FILES + 5))
            .map(|i| SafSyncEntryMeta {
                uri: format!("content://t/ign-{i}"),
                relative_path: format!("node_modules/pkg/f{i}.js"),
                size: Some(1),
                last_modified: 1,
            })
            .collect();
        entries.push(SafSyncEntryMeta {
            uri: "content://t/keep".to_string(),
            relative_path: "keep.md".to_string(),
            size: Some(6),
            last_modified: 10,
        });
        let s1 = sync_saf_entries_into_dir(&dest, "content://tree/cap", "Cap", &entries, |u| {
            assert_eq!(u, "content://t/keep");
            Ok(io::Cursor::new(b"# Keep".to_vec()))
        })
        .unwrap();
        assert_eq!(s1.copied, 1);
        assert!(dest.join("keep.md").is_file());

        // Stopping early on byte cap must NOT prune previously synced keep.md.
        let capped_entries = vec![
            SafSyncEntryMeta {
                uri: "content://t/huge".to_string(),
                relative_path: "huge.pdf".to_string(),
                size: Some(MAX_SAF_SYNC_TOTAL_BYTES + 1),
                last_modified: 20,
            },
            SafSyncEntryMeta {
                uri: "content://t/keep".to_string(),
                relative_path: "keep.md".to_string(),
                size: Some(6),
                last_modified: 10,
            },
        ];
        let s2 = sync_saf_entries_into_dir(
            &dest,
            "content://tree/cap",
            "Cap",
            &capped_entries,
            |_| -> Result<io::Cursor<Vec<u8>>, String> {
                panic!("huge file should trigger early break before opening")
            },
        )
        .unwrap();
        assert_eq!(s2.removed, 0);
        assert!(dest.join("keep.md").is_file());

        // URI validation
        assert!(is_valid_saf_content_uri(
            "content://com.android.externalstorage/doc/1"
        ));
        assert!(is_valid_saf_content_uri("CONTENT://provider/item"));
        assert!(!is_valid_saf_content_uri("file:///etc/passwd"));
        assert!(!is_valid_saf_content_uri("content://bad\nuri"));
        assert!(!is_valid_saf_content_uri(&format!(
            "content://{}",
            "a".repeat(4096)
        )));
    }
}
