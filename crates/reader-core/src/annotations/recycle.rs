//! Keep the annotation files alongside their originals until the same file is
//! restored. A different document reusing the path must not inherit old notes.
use super::*;

pub(super) fn identity(path: &Path) -> std::io::Result<String> {
    let file = fs::File::open(path)?;
    let meta = file.metadata()?;
    #[cfg(windows)]
    let id = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the file handle remains open and info is a writable output buffer.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        (
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        )
    };
    #[cfg(unix)]
    let id = {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    };
    #[cfg(not(any(unix, windows)))]
    let id = meta.created()?;
    let key = format!(
        "{id:?}-{:?}-{:?}-{}",
        meta.created().ok(),
        meta.modified()?,
        meta.len()
    );
    Ok(sha256_hex(key.as_bytes()))
}

fn move_if_present(from: &Path, to: &Path) -> Result<bool, CoreError> {
    let meta = match fs::symlink_metadata(from) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    if !meta.is_file() || crate::workspace::is_reparse_or_symlink(&meta) {
        return Err(CoreError::OutOfScope(normalize_display_path(from)));
    }
    match fs::symlink_metadata(to) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
        Ok(_) => {
            return Err(CoreError::Render(
                "存在同名批注归档，已保留两份文件。".into(),
            ))
        }
    }
    fs::rename(from, to)?;
    Ok(true)
}

impl FileAnnotationStore {
    pub(super) fn restore_archived_locked(
        &self,
        doc: &Path,
        normalized: &str,
        portable: Option<&Path>,
    ) -> Result<(), CoreError> {
        let app = self.sidecar_path_for_normalized(normalized);
        let mut key = None;
        for path in std::iter::once(app.as_path()).chain(portable) {
            if path.try_exists()? || !path.parent().is_some_and(Path::is_dir) {
                continue;
            }
            if key.is_none() {
                if !doc.try_exists()? {
                    return Ok(());
                }
                key = Some(identity(doc)?);
            }
            let archived =
                path.with_extension(format!("{}.recycled", key.as_deref().unwrap_or_default()));
            move_if_present(&archived, path)?;
        }
        Ok(())
    }

    pub fn trash_with_archive<F>(
        &self,
        doc: &Path,
        root: Option<&Path>,
        trash: F,
    ) -> Result<(), String>
    where
        F: FnOnce(&Path) -> Result<(), String>,
    {
        let _guard = self.lock_for_write().map_err(|err| err.to_string())?;
        let mut paths = vec![self.sidecar_path_for_normalized(&Self::normalized_doc_path(doc))];
        if let Some(folder) = root {
            if let Some((_, path, _)) =
                Self::portable_sidecar_for(doc, folder).map_err(|e| e.to_string())?
            {
                paths.push(path);
            }
        }
        let key = identity(doc).map_err(|e| format!("无法识别原文，已取消移入回收站：{e}"))?;
        let mut moved = Vec::new();
        let result = (|| {
            for path in paths {
                let archived = path.with_extension(format!("{key}.recycled"));
                if move_if_present(&path, &archived).map_err(|e| format!("批注归档失败：{e}"))?
                {
                    moved.push((path, archived));
                }
            }
            trash(doc)
        })();
        if let Err(error) = result {
            for (path, archived) in moved {
                move_if_present(&archived, &path)
                    .map_err(|e| format!("{error}。批注仍保留在归档中：{e}"))?;
            }
            return Err(error);
        }
        Ok(())
    }
}
