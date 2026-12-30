//! Only a bounded, validated file can acquire a single-use local import authorization.
use super::super::{
    open_authorized_with_import, AppState, OpenTargetMode, OpenTargetResponse, RequestStamp,
};
use reed_sources::{opds::Format, CancellationToken};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};
use tempfile::NamedTempFile;

const IO: &str = "无法保存书籍，请检查存储空间或目录权限";
const INVALID: &str = "文件内容与书籍格式不符、已损坏或超过阅读器限制";

pub(super) fn limit(format: Format) -> usize {
    reader_core::DocumentFormat::from_extension(format.extension())
        .map_or(0, |local| local.max_bytes() as usize)
}

pub(super) fn child(root: &Path, name: &str) -> Result<PathBuf, String> {
    let dir = root.join(name);
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(IO.into()),
    }
    reader_core::reject_symlink_components_under(root, Path::new(name)).map_err(|_| IO)?;
    if !dir.is_dir() {
        return Err(IO.into());
    }
    Ok(dir)
}
pub(super) fn stage(root: &Path, format: Format) -> Result<NamedTempFile, String> {
    let dir = child(root, "sources-library")?;
    tempfile::Builder::new()
        .prefix(".reed-part-")
        .suffix(&format!(".{}", format.extension()))
        .tempfile_in(dir)
        .map_err(|_| IO.into())
}

pub(super) fn filename(title: &str, format: Format) -> String {
    let name: String = title
        .chars()
        .filter(|c| c.is_alphanumeric() || " -_·（）《》".contains(*c))
        .take(56)
        .collect();
    let name = name.trim();
    let mut name = if name.is_empty() {
        "未命名".into()
    } else {
        name.to_owned()
    };
    let upper = name.to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || upper.starts_with("COM")
        || upper.starts_with("LPT")
    {
        name.insert(0, '_');
    }
    format!("{name}.{}", format.extension())
}

pub(super) fn digest(
    path: &Path,
    limit: usize,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, String> {
    let mut file = fs::File::open(path).map_err(|_| IO)?;
    let mut hash = Sha256::new();
    let mut remaining = limit;
    let mut buf = [0u8; 32768];
    loop {
        if cancel.is_cancelled() {
            return Err("操作已取消".into());
        }
        let n = file.read(&mut buf).map_err(|_| IO)?;
        if n == 0 {
            break;
        }
        remaining = remaining.checked_sub(n).ok_or(INVALID)?;
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().to_vec())
}

pub(super) fn validate(path: &Path, fmt: Format, cancel: &CancellationToken) -> Result<(), String> {
    if cancel.is_cancelled() {
        return Err("操作已取消".into());
    }
    let mut file = fs::File::open(path).map_err(|_| IO)?;
    let size = file.metadata().map_err(|_| IO)?.len();
    if size == 0 || size > limit(fmt) as u64 {
        return Err(INVALID.into());
    }
    let mut head = [0; 80];
    let n = file.read(&mut head).map_err(|_| IO)?;
    let start = &head[..n];
    let valid = match fmt {
        Format::Epub => {
            start.starts_with(b"PK\x03\x04")
                && reader_core::parse_epub_file(path, Some(0), None).is_ok()
        }
        Format::Cbz => {
            start.starts_with(b"PK\x03\x04")
                && reader_core::parse_cbz_file(path, Some(0), None).is_ok()
        }
        Format::Azw3 | Format::Mobi => {
            start.get(60..68) == Some(b"BOOKMOBI")
                && reader_core::parse_mobi_file(path, Some(0), None).is_ok()
        }
        Format::Pdf => {
            let mut tail = vec![0; size.min(1024) as usize];
            file.seek(SeekFrom::End(-(tail.len() as i64)))
                .map_err(|_| IO)?;
            file.read_exact(&mut tail).map_err(|_| IO)?;
            start.starts_with(b"%PDF-")
                && tail.windows(5).any(|s| s == b"%%EOF")
                && reader_core::pdf::parse_pdf_metadata(path, None).is_ok()
        }
        Format::Docx => {
            start.starts_with(b"PK\x03\x04")
                && reader_core::parse_docx_file(path, Some(0), None).is_ok()
        }
        Format::Pptx => {
            start.starts_with(b"PK\x03\x04")
                && reader_core::parse_pptx_file(path, Some(0), None).is_ok()
        }
        Format::Xlsx => {
            start.starts_with(b"PK\x03\x04") && reader_core::parse_xlsx_file(path, Some(0)).is_ok()
        }
        Format::Txt | Format::Md | Format::Html | Format::Csv | Format::Tsv => {
            if start.starts_with(b"PK\x03\x04")
                || start.starts_with(b"\x89PNG")
                || start.starts_with(b"\xff\xd8\xff")
            {
                return Err(INVALID.into());
            }
            let local =
                reader_core::DocumentFormat::from_extension(fmt.extension()).ok_or(INVALID)?;
            let prefix =
                reader_core::plaintext::inspect_text_stream(&mut file, size, local, || {
                    cancel.is_cancelled()
                })
                .map_err(|e| match e.kind() {
                    std::io::ErrorKind::Interrupted => "操作已取消",
                    std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof => INVALID,
                    _ => IO,
                })?;
            let text = prefix.to_ascii_lowercase();
            !text.starts_with("%pdf-")
                && match fmt {
                    Format::Html => text.starts_with('<'),
                    // A block fragment such as <header> is valid Markdown.
                    Format::Md => !["<!doctype", "<html", "<head", "<body", "<form", "<?xml"]
                        .iter()
                        .any(|tag| {
                            text.strip_prefix(tag).is_some_and(|tail| {
                                tail.is_empty()
                                    || tail.starts_with(['>', '/', '?'])
                                    || tail.starts_with(char::is_whitespace)
                            })
                        }),
                    _ => !text.starts_with('<'),
                }
        }
    };
    if valid {
        Ok(())
    } else {
        Err(INVALID.into())
    }
}

// Validation and hashing are bounded by download slots. Serialize only writes
// to the same content directory, so rechecking a large duplicate never stalls
// publication of an unrelated book. The table lock never spans any I/O.
#[derive(Default)]
pub(super) struct Publications(Mutex<std::collections::HashMap<String, Weak<Mutex<()>>>>);

impl Publications {
    fn for_key(&self, key: &str) -> Result<Arc<Mutex<()>>, String> {
        let mut entries = self.0.lock().map_err(|_| IO)?;
        entries.retain(|_, v| v.strong_count() > 0);
        if let Some(lock) = entries.get(key).and_then(Weak::upgrade) {
            return Ok(lock);
        }
        let lock = Arc::new(Mutex::new(()));
        entries.insert(key.to_owned(), Arc::downgrade(&lock));
        Ok(lock)
    }
}

pub(super) fn publish(
    temp: NamedTempFile,
    title: &str,
    fmt: Format,
    cancel: &CancellationToken,
    stamp: RequestStamp,
    state: &AppState,
    publications: &Publications,
) -> Result<OpenTargetResponse, String> {
    if cancel.is_cancelled() {
        return Err("操作已取消".into());
    }
    if state.is_request_stale(stamp) {
        return Err(super::super::STALE_REQUEST_ERR.into());
    }
    validate(temp.path(), fmt, cancel)?;
    let hash = digest(temp.path(), limit(fmt), cancel)?;
    let key = hash[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let target = publications.for_key(&key)?;
    let _guard = target.lock().map_err(|_| IO)?;
    if cancel.is_cancelled() {
        return Err("操作已取消".into());
    }
    if state.is_request_stale(stamp) {
        return Err(super::super::STALE_REQUEST_ERR.into());
    }
    let dir = child(temp.path().parent().ok_or(IO)?, &key)?;
    let name = filename(title, fmt);
    let dst = dir.join(&name);
    let newly_created = match temp.persist_noclobber(&dst) {
        Ok(_) => true,
        Err(err) if err.error.kind() == std::io::ErrorKind::AlreadyExists => {
            reader_core::reject_symlink_components_under(&dir, Path::new(&name)).map_err(|_| IO)?;
            if !dst.is_file() || digest(&dst, limit(fmt), cancel)? != hash {
                return Err("已有同名文件发生变化，已保留原文件".into());
            }
            false
        }
        Err(_) => return Err(IO.into()),
    };
    let result = if cancel.is_cancelled() {
        Err("操作已取消".into())
    } else {
        let token = state.authorize_targets(vec![dst.clone()]);
        open_authorized_with_import(
            token,
            stamp,
            Some(OpenTargetMode::Import),
            state,
            |_| {
                if cancel.is_cancelled() {
                    Err("操作已取消".into())
                } else {
                    Ok(())
                }
            },
            |_| None,
        )
    };
    if newly_created && result.is_err() {
        let _ = fs::remove_file(dst);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn downloaded_epub_survives_an_offline_shelf_reload_and_duplicate_import() {
        let dir = tempfile::tempdir().unwrap();
        let root = reader_core::canonical_display_path(dir.path());
        let state = AppState::new(root.join("state.json"));
        let token = CancellationToken::new();
        let mut book = reed_sources::epub_builder::EpubBuilder::new("local", "测试", None).unwrap();
        book.add_chapter("第一章", "离线正文", &token).unwrap();
        let bytes = book.finish(None, &token).unwrap();
        for expected in [1, 0] {
            let mut file = stage(&root, Format::Epub).unwrap();
            file.write_all(&bytes).unwrap();
            let res = publish(
                file,
                "../../测试",
                Format::Epub,
                &token,
                state.register_request(None, None),
                &state,
                &Publications::default(),
            )
            .unwrap();
            assert_eq!(res.shelf_import.unwrap().added, expected);
            assert!(res.document.is_none());
            assert_eq!(res.workspaces.len(), 1);
            let path = Path::new(&res.workspaces[0].root_path);
            assert!(path.starts_with(root.join("sources-library")));
            assert_eq!(path.file_name().unwrap(), "测试.epub");
        }
        let fresh = AppState::new(root.join("state.json"));
        let session = fresh.session.lock().unwrap();
        let targets = &session.store.state().opened_targets;
        assert_eq!(targets.len(), 1);
        assert!(
            reader_core::parse_epub_file(Path::new(&targets[0].path), None, None)
                .unwrap()
                .html
                .contains("离线正文")
        );
    }

    #[test]
    fn text_downloads_follow_reader_encodings_and_distinguish_markdown_fragments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("text");
        let cancel = CancellationToken::new();
        for bytes in [
            &b"\xd6\xd0\xce\xc4"[..],
            b"\xff\xfe\x2d\x4e\x87\x65",
            "中文".as_bytes(),
        ] {
            fs::write(&path, bytes).unwrap();
            assert!(validate(&path, Format::Txt, &cancel).is_ok());
        }
        for md in [
            "\u{feff}<https://example.org>",
            "<details>片段</details>",
            "<header>片段</header>",
            "<!-- note -->\n# 标题",
        ] {
            fs::write(&path, md).unwrap();
            assert!(validate(&path, Format::Md, &cancel).is_ok());
        }
        for raw in [
            "<HTML>login",
            "<html lang=zh>",
            "<head>Login</head>",
            "<!DOCTYPE html>",
            "<form>login",
            "not\0text",
            "",
        ] {
            fs::write(&path, raw).unwrap();
            assert!(validate(&path, Format::Md, &cancel).is_err());
        }
    }

    #[test]
    fn text_downloads_use_the_same_per_format_limits_as_local_files() {
        for (fmt, expected) in [
            (Format::Md, reader_core::MAX_DOCUMENT_BYTES),
            (Format::Txt, reader_core::MAX_TXT_BYTES),
            (Format::Csv, reader_core::MAX_TABULAR_BYTES),
            (Format::Tsv, reader_core::MAX_TABULAR_BYTES),
            (Format::Html, reader_core::MAX_HTML_BYTES),
        ] {
            assert_eq!(limit(fmt) as u64, expected);
        }
        let file = NamedTempFile::new().unwrap();
        let mut writer = file.as_file();
        let block = [b'a'; 32 * 1024];
        for _ in 0..=reader_core::MAX_DOCUMENT_BYTES as usize / block.len() {
            writer.write_all(&block).unwrap();
        }
        let cancel = CancellationToken::new();
        assert!(validate(file.path(), Format::Md, &cancel).is_err());
        assert!(validate(file.path(), Format::Txt, &cancel).is_ok());
        writer.write_all(&[0]).unwrap();
        assert!(validate(file.path(), Format::Txt, &cancel).is_err());
    }

    #[test]
    fn only_identical_downloads_share_the_publication_lock() {
        let locks = Publications::default();
        let first = locks.for_key("one").unwrap();
        let guard = first.lock().unwrap();
        assert!(locks.for_key("one").unwrap().try_lock().is_err());
        assert!(locks.for_key("two").unwrap().try_lock().is_ok());
        drop(guard);
        drop(first);
        let _last = locks.for_key("third").unwrap();
        assert_eq!(locks.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn invalid_cancelled_and_stale_transfers_leave_no_book() {
        let dir = tempfile::tempdir().unwrap();
        let root = reader_core::canonical_display_path(dir.path());
        let state = AppState::new(root.join("state.json"));
        for fmt in [
            Format::Epub,
            Format::Pdf,
            Format::Cbz,
            Format::Mobi,
            Format::Azw3,
            Format::Txt,
        ] {
            let mut file = stage(&root, fmt).unwrap();
            file.write_all(b"<html>login</html>").unwrap();
            assert!(publish(
                file,
                "bad",
                fmt,
                &CancellationToken::new(),
                state.register_request(None, None),
                &state,
                &Publications::default(),
            )
            .is_err());
        }
        for cancelled in [true, false] {
            let mut file = stage(&root, Format::Txt).unwrap();
            file.write_all(b"test text").unwrap();
            let stamp = state.register_request(None, None);
            let cancel = CancellationToken::new();
            if cancelled {
                cancel.cancel()
            } else {
                state.register_request(None, None);
            }
            assert!(publish(
                file,
                "CON",
                Format::Txt,
                &cancel,
                stamp,
                &state,
                &Publications::default()
            )
            .is_err());
        }
        for d in fs::read_dir(root.join("sources-library")).unwrap() {
            let d = d.unwrap().path();
            assert!(d.is_dir() && fs::read_dir(d).unwrap().next().is_none());
        }
    }
}
