#![cfg_attr(not(any(mobile, test)), allow(dead_code))]

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(mobile)]
use reader_core::MAX_OPENED_WORKSPACES;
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

/// Stream a document into `library_dir` atomically while enforcing per-format size limits.
pub fn stage_stream_into_library<R: Read>(
    mut reader: R,
    library_dir: &Path,
    raw_hint: &str,
) -> Result<PathBuf, String> {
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

    let dest = persist_unique_noclobber(temp, library_dir, &file_name)?;
    Ok(PathBuf::from(normalize_display_path(&dest)))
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
) -> Result<Vec<PathBuf>, String> {
    use tauri_plugin_fs::{FsExt, OpenOptions};

    let library_dir = mobile_library_dir(app)?;
    let limit = picked.len().min(MAX_OPENED_WORKSPACES);
    let mut imported = Vec::with_capacity(limit);
    for file_path in picked.into_iter().take(MAX_OPENED_WORKSPACES) {
        let hint = file_path.to_string();
        let mut opts = OpenOptions::new();
        opts.read(true);
        let file = match app.fs().open(file_path, opts) {
            Ok(f) => f,
            Err(err) => {
                for staged in &imported {
                    let _ = fs::remove_file(staged);
                }
                return Err(format!("无法打开所选文档：{err}"));
            }
        };
        match stage_stream_into_library(file, &library_dir, &hint) {
            Ok(dest) => imported.push(dest),
            Err(err) => {
                for staged in &imported {
                    let _ = fs::remove_file(staged);
                }
                return Err(err);
            }
        }
    }
    Ok(imported)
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
    fn stage_stream_rejects_oversized_import_without_leaving_file() {
        let temp = TempDir::new().unwrap();
        let lib = temp.path().join("library");
        let oversized = vec![b'a'; (MAX_DOCUMENT_BYTES as usize) + 16];

        let err = stage_stream_into_library(io::Cursor::new(oversized), &lib, "big.md")
            .expect_err("oversized markdown must fail");
        assert!(err.contains("上限"));
        assert!(!lib.join("big.md").exists());
    }
}
