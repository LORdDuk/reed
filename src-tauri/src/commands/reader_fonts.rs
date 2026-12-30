use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{Read, Write},
    path::Path,
};

const LIMIT: usize = 32 * 1024 * 1024;
const MAX_FONTS: usize = 16;
const MAX_TOTAL: u64 = 128 * 1024 * 1024;
const IO: &str = "本地字体读写失败，请检查存储空间和目录权限";

#[derive(serde::Serialize, Clone)]
pub struct ReaderFont {
    id: String,
    name: String,
    #[serde(rename = "legacyId", skip_serializing_if = "Option::is_none")]
    legacy_id: Option<String>,
}

fn validate(name: &str, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > LIMIT {
        return Err("字体不能超过 32 MiB".into());
    }
    let lower = name.to_ascii_lowercase();
    if bytes.len() < 12
        || !matches!(
            &bytes[..4],
            b"OTTO" if lower.ends_with(".otf")
        ) && !(lower.ends_with(".ttf") && matches!(&bytes[..4], b"\0\x01\0\0" | b"true"))
    {
        return Err("请选择格式与扩展名一致的 .ttf 或 .otf 字体".into());
    }
    // Check the sfnt directory before asking WebView to decode the font.
    let count = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    let end = 12 + count * 16;
    if count == 0 || end > bytes.len() {
        return Err("字体表目录不完整".into());
    }
    for entry in bytes[12..end].as_chunks::<16>().0 {
        let offset = u32::from_be_bytes(entry[8..12].try_into().unwrap()) as usize;
        let len = u32::from_be_bytes(entry[12..16].try_into().unwrap()) as usize;
        if offset < end || offset.saturating_add(len) > bytes.len() {
            return Err("字体表超出文件范围".into());
        }
    }
    Ok(())
}

fn content_id(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    format!(
        "{:032x}",
        u128::from_be_bytes(digest[..16].try_into().unwrap())
    )
}

// Only for locating (including repairing) files created before stable IDs.
fn old_id(bytes: &[u8]) -> String {
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    format!("{:016x}", hash.finish())
}

fn valid_id(id: &str, n: usize) -> bool {
    id.len() == n
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn scan(dir: &Path) -> Result<Vec<ReaderFont>, String> {
    let mut fonts = Vec::new();
    for entry in fs::read_dir(dir).map_err(|_| IO)? {
        let entry = entry.map_err(|_| IO)?;
        if !entry.file_type().map_err(|_| IO)?.is_file() {
            continue;
        }
        let filename = entry.file_name();
        let Some((prefix, name)) = filename.to_str().and_then(|s| s.split_once('-')) else {
            continue;
        };
        let Some((stem, ext)) = name.rsplit_once('.') else {
            continue;
        };
        if !matches!(ext, "ttf" | "otf")
            || stem.is_empty()
            || !stem
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        {
            continue;
        }
        let (id, legacy_id) = match prefix.split_once('~') {
            Some((id, old)) if valid_id(id, 32) && valid_id(old, 16) => (id, Some(old.to_owned())),
            None if valid_id(prefix, 16) || valid_id(prefix, 32) => (prefix, None),
            _ => continue,
        };
        fonts.push(ReaderFont {
            id: id.into(),
            name: name.into(),
            legacy_id,
        });
    }
    fonts.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    Ok(fonts)
}

impl ReaderFont {
    fn path(&self, dir: &Path) -> std::path::PathBuf {
        let suffix = self
            .legacy_id
            .as_ref()
            .map(|id| format!("~{id}"))
            .unwrap_or_default();
        dir.join(format!("{}{suffix}-{}", self.id, self.name))
    }

    fn size(&self, dir: &Path) -> Result<u64, String> {
        let path = self.path(dir);
        reader_core::reject_symlink_components_under(dir, Path::new(path.file_name().ok_or(IO)?))
            .map_err(|_| IO)?;
        let meta = fs::symlink_metadata(path).map_err(|_| IO)?;
        if !meta.is_file() {
            return Err(IO.into());
        }
        Ok(meta.len())
    }

    fn read(&self, dir: &Path) -> Result<Vec<u8>, String> {
        let size = self.size(dir)?;
        if size > LIMIT as u64 {
            return Err("字体不能超过 32 MiB".into());
        }
        let mut bytes = Vec::with_capacity(size as usize);
        fs::File::open(self.path(dir))
            .and_then(|file| file.take(LIMIT as u64 + 1).read_to_end(&mut bytes))
            .map_err(|_| IO)?;
        validate(&self.name, &bytes)?;
        if bytes.len() != size as usize || (self.id.len() == 32 && content_id(&bytes) != self.id) {
            return Err("本地字体内容已损坏，请重新导入".into());
        }
        Ok(bytes)
    }

    fn migrate(&self, dir: &Path, id: String) -> Result<ReaderFont, String> {
        let next = ReaderFont {
            id,
            legacy_id: Some(self.id.clone()),
            name: self.name.clone(),
        };
        let dest = next.path(dir);
        if dest.try_exists().map_err(|_| IO)? {
            return Err(IO.into());
        }
        fs::rename(self.path(dir), dest).map_err(|_| IO)?;
        Ok(next)
    }
}

fn list(dir: &Path) -> Result<Vec<ReaderFont>, String> {
    let mut fonts = scan(dir)?;
    let mut ids: std::collections::HashSet<_> = fonts.iter().map(|f| f.id.clone()).collect();
    // Bound upgrade work even if a pre-quota installation has a large library.
    // A failed move leaves the original ID usable and retryable on the next list.
    let mut remaining = MAX_TOTAL;
    for font in fonts
        .iter_mut()
        .filter(|f| f.id.len() == 16)
        .take(MAX_FONTS)
    {
        let Ok(len) = font.size(dir) else {
            continue;
        };
        if len > remaining || len > LIMIT as u64 {
            continue;
        }
        remaining -= len;
        let Ok(bytes) = font.read(dir) else {
            continue;
        };
        let id = content_id(&bytes);
        if old_id(&bytes) == font.id && ids.insert(id.clone()) {
            if let Ok(next) = font.migrate(dir, id) {
                *font = next;
            }
        }
    }
    Ok(fonts)
}

// Only IDs resolved from the private registry are accepted from the WebView.
fn find(dir: &Path, id: &str) -> Result<ReaderFont, String> {
    scan(dir)?
        .into_iter()
        .find(|f| f.id == id || f.legacy_id.as_deref() == Some(id))
        .ok_or_else(|| "本地字体不存在，请重新导入".into())
}

fn check_quota(count: usize, used: u64, old: Option<u64>, new: u64) -> Result<(), String> {
    if old.is_none() && count >= MAX_FONTS {
        return Err("最多导入 16 款本地字体，请先删除不用的字体".into());
    }
    let delta = new.saturating_sub(old.unwrap_or(0));
    if delta > 0 && used.saturating_add(delta) > MAX_TOTAL {
        return Err("本地字体总量不能超过 128 MiB，请先释放空间".into());
    }
    Ok(())
}

fn install(dir: &Path, name: &str, bytes: &[u8]) -> Result<ReaderFont, String> {
    validate(name, bytes)?;
    let fonts = scan(dir)?;
    let id = content_id(bytes);
    let legacy = old_id(bytes);
    let existing = fonts
        .iter()
        .find(|f| f.id == id)
        .or_else(|| fonts.iter().find(|f| f.id == legacy));
    if let Some(old) = existing {
        if let Ok(saved) = old.read(dir) {
            if saved == bytes {
                return if old.id == id {
                    Ok(old.clone())
                } else {
                    old.migrate(dir, id)
                };
            }
            if old.id == id || old_id(&saved) == old.id {
                return Err("字体标识冲突".into());
            }
        }
    }
    let used = fonts.iter().try_fold(0u64, |total, f| {
        f.size(dir).map(|n| total.saturating_add(n))
    })?;
    check_quota(
        fonts.len(),
        used,
        existing.map(|f| f.size(dir)).transpose()?,
        bytes.len() as u64,
    )?;
    let stem: String = name
        .rsplit_once('.')
        .unwrap()
        .0
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .take(48)
        .collect();
    let ext = name[name.len() - 3..].to_ascii_lowercase();
    let stem = if stem.trim().is_empty() {
        "字体"
    } else {
        stem.trim()
    };
    let font = existing.cloned().unwrap_or_else(|| ReaderFont {
        id: id.clone(),
        name: format!("{stem}.{ext}"),
        legacy_id: None,
    });
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| IO)?;
    tmp.write_all(bytes)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|_| IO)?;
    if existing.is_some() {
        // Never unlink first: a failed replacement must leave the old file
        // recoverable. Only the matching private ID may be repaired.
        font.size(dir)?;
        tmp.persist(font.path(dir)).map_err(|_| IO)?;
    } else {
        tmp.persist_noclobber(font.path(dir)).map_err(|_| IO)?;
    }
    if font.id.len() == 16 {
        font.migrate(dir, id)
    } else {
        Ok(font)
    }
}

#[cfg(any(test, target_os = "android"))]
async fn picker_permit(
    picker: &tokio::sync::Semaphore,
    recover: bool,
    limit: std::time::Duration,
) -> Result<tokio::sync::SemaphorePermit<'_>, String> {
    if !recover {
        return picker
            .try_acquire()
            .map_err(|_| "已有字体选择器打开".into());
    }
    // The old Activity may still be completing the cancelled picker. A timeout
    // leaves the grant in the new Activity for the next explicit import.
    tokio::time::timeout(limit, picker.acquire())
        .await
        .map_err(|_| "字体选择仍在结束，请再次点击导入以恢复所选字体")?
        .map_err(|_| IO.into())
}

#[cfg(target_os = "android")]
pub mod android {
    use super::*;
    use crate::commands::run_blocking;
    use tauri::AppHandle;
    use tauri_plugin_reed_android::ReedAndroidExt;

    static FONT_IO: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    static PICKER: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

    async fn font_task<T: Send + 'static>(
        action: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let permit = FONT_IO.acquire().await.map_err(|_| IO)?;
        run_blocking(move || {
            let _permit = permit;
            action()
        })
        .await
    }

    fn directory(app: &AppHandle) -> Result<std::path::PathBuf, String> {
        let root = crate::mobile_io::private_root(app)?;
        let dir = root.join("reader-fonts");
        fs::create_dir_all(&dir).map_err(|_| IO)?;
        reader_core::reject_symlink_components_under(&root, Path::new("reader-fonts"))
            .map_err(|_| IO)?;
        Ok(dir)
    }

    #[tauri::command]
    pub async fn android_import_font(
        app: AppHandle,
        recover: Option<bool>,
    ) -> Result<Option<ReaderFont>, String> {
        let recover = recover.unwrap_or(false);
        let picker = picker_permit(&PICKER, recover, std::time::Duration::from_secs(5)).await?;
        let handle = app.clone();
        let picked = run_blocking(move || {
            let _picker = picker;
            handle.reed_android().pick_reader_font(recover)
        })
        .await?;
        let Some(picked) = picked else {
            return Ok(None);
        };
        font_task(move || {
            let url = tauri::Url::parse(&picked.uri).map_err(|_| "无法打开字体")?;
            if url.scheme() != "content" {
                return Err("无效的字体来源".into());
            }
            let bytes = crate::mobile_io::read_mobile_picked_file_bounded(
                &app,
                tauri_plugin_dialog::FilePath::Url(url),
                LIMIT,
            )?;
            install(&directory(&app)?, &picked.name, &bytes).map(Some)
        })
        .await
    }

    #[tauri::command]
    pub async fn android_list_fonts(app: AppHandle) -> Result<Vec<ReaderFont>, String> {
        font_task(move || list(&directory(&app)?)).await
    }

    #[tauri::command]
    pub async fn android_read_font(
        app: AppHandle,
        id: String,
    ) -> Result<tauri::ipc::Response, String> {
        font_task(move || {
            let dir = directory(&app)?;
            find(&dir, &id)?.read(&dir).map(tauri::ipc::Response::new)
        })
        .await
    }

    #[tauri::command]
    pub async fn android_remove_font(app: AppHandle, id: String) -> Result<(), String> {
        font_task(move || {
            let dir = directory(&app)?;
            let font = find(&dir, &id)?;
            font.size(&dir)?;
            fs::remove_file(font.path(&dir)).map_err(|_| IO.to_owned())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_recovery_waits_for_old_activity_and_times_out_without_leaking() {
        use std::time::Duration;
        tauri::async_runtime::block_on(async {
            let picker = tokio::sync::Semaphore::new(1);
            let old = picker.try_acquire().unwrap();
            assert!(picker_permit(&picker, false, Duration::ZERO).await.is_err());
            assert!(picker_permit(&picker, true, Duration::ZERO).await.is_err());
            let recovery = picker_permit(&picker, true, Duration::from_secs(2));
            tokio::pin!(recovery);
            std::future::poll_fn(|cx| {
                assert!(std::future::Future::poll(recovery.as_mut(), cx).is_pending());
                std::task::Poll::Ready(())
            })
            .await;
            drop(old);
            let recovered = recovery.await.unwrap();
            assert_eq!(picker.available_permits(), 0);
            drop(recovered);
            assert!(picker_permit(&picker, false, Duration::ZERO).await.is_ok());
        });
    }

    fn sample() -> Vec<u8> {
        let mut bytes = vec![0; 32];
        bytes[1] = 1;
        bytes[5] = 1;
        bytes[23] = 28;
        bytes[27] = 4;
        bytes
    }

    #[test]
    fn reject_wrong_magic_extension_and_table_bounds() {
        let mut bytes = sample();
        assert!(validate("x.TTF", &bytes).is_ok());
        assert!(validate("x.otf", &bytes).is_err());
        assert!(validate("x.exe", &bytes).is_err());
        bytes[..4].copy_from_slice(b"OTTO");
        assert!(validate("x.OTF", &bytes).is_ok());
        assert!(validate("x.ttf", &bytes).is_err());
        assert!(validate("x.otf", &bytes[..31]).is_err());
        bytes[..4].copy_from_slice(b"wOFF");
        assert!(validate("x.ttf", &bytes).is_err());
        assert!(validate("x.ttf", &[]).is_err());
    }

    #[test]
    fn exact_font_size_limit() {
        let mut bytes = sample();
        bytes.resize(LIMIT + 1, 0);
        assert!(validate("x.ttf", &bytes[..LIMIT]).is_ok());
        assert!(validate("x.ttf", &bytes).unwrap_err().contains("32 MiB"));
    }

    #[test]
    fn stable_identity_repairs_corruption_without_touching_a_different_font() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let bytes = sample();
        let first = install(dir, "中文.ttf", &bytes).unwrap();
        assert_eq!(first.id, "58bdbea1d33c539cd436beedadeec3a4");
        let mut other = sample();
        other[31] = 1;
        let copy = install(dir, "中文.ttf", &other).unwrap();
        assert_ne!(first.id, copy.id);
        for damaged in [b"bad".to_vec(), other.clone()] {
            fs::write(first.path(dir), &damaged).unwrap();
            assert!(first.read(dir).is_err());
            let repaired = install(dir, "renamed.ttf", &bytes).unwrap();
            assert_eq!(repaired.path(dir), first.path(dir));
            assert_eq!(repaired.read(dir).unwrap(), bytes);
            assert_eq!(copy.read(dir).unwrap(), other);
        }
        assert_eq!(list(dir).unwrap().len(), 2);
    }

    #[test]
    fn legacy_fonts_are_migrated_once_and_old_preferences_still_work() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let bytes = sample();
        let old = old_id(&bytes);
        let original = dir.join(format!("{old}-字体.ttf"));
        fs::write(&original, &bytes).unwrap();
        let current = list(dir).unwrap().pop().unwrap();
        assert_eq!(current.legacy_id.as_ref(), Some(&old));
        assert_eq!(current.id, content_id(&bytes));
        assert!(!original.exists());
        for id in [&old, &current.id] {
            assert_eq!(find(dir, id).unwrap().read(dir).unwrap(), bytes);
        }
        assert_eq!(install(dir, "dup.ttf", &bytes).unwrap().id, current.id);
        assert_eq!(list(dir).unwrap().len(), 1);
        fs::remove_file(current.path(dir)).unwrap();
        fs::write(&original, b"broken").unwrap();
        let fixed = install(dir, "again.ttf", &bytes).unwrap();
        assert_eq!(fixed.id, current.id);
        assert_eq!(find(dir, &old).unwrap().read(dir).unwrap(), bytes);
    }

    #[test]
    fn quotas_include_total_bytes_and_allow_repairs_at_capacity() {
        assert!(check_quota(1, MAX_TOTAL - 1, None, 1).is_ok());
        assert!(check_quota(1, MAX_TOTAL - 1, None, 2).is_err());
        assert!(check_quota(16, MAX_TOTAL, Some(32), 32).is_ok());
        assert!(check_quota(16, MAX_TOTAL, Some(32), 33).is_err());
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut bytes = sample();
        for i in 0..MAX_FONTS {
            bytes[31] = i as u8;
            install(dir, "font.ttf", &bytes).unwrap();
        }
        bytes[31] = 99;
        assert!(install(dir, "one more.ttf", &bytes).is_err());
        let font = find(dir, &content_id(&sample())).unwrap();
        fs::write(font.path(dir), b"broken").unwrap();
        install(dir, "repair.ttf", &sample()).unwrap();
        assert_eq!(font.read(dir).unwrap(), sample());
        assert_eq!(list(dir).unwrap().len(), MAX_FONTS);
    }

    #[test]
    fn private_fonts_are_deduplicated_and_resolved_by_id() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let font = install(dir, "../书法.ttf", &sample()).unwrap();
        let again = install(dir, "copy.ttf", &sample()).unwrap();
        assert_eq!(again.name, "书法.ttf");
        assert_eq!(list(dir).unwrap().len(), 1);
        assert_eq!(find(dir, &font.id).unwrap().read(dir).unwrap(), sample());
        assert!(find(dir, "../书法.ttf").is_err());
        assert!(install(dir, "invalid.otf", &sample()).is_err());
    }
}
