mod recycle;
mod restore;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::error::CoreError;
use crate::extensions::{AnnotationAnchor, AnnotationStore};
use crate::format::{is_markdown_file, is_pdf_file};
use crate::state::{AnnotationStorageMode, ReaderPreferences, ThemeMode};
use crate::workspace::{
    canonical_display_path, canonicalize_local_path, is_unc_path, normalize_display_path,
    path_compare_key, strip_prefix_components,
};

pub const ANNOTATION_SCHEMA_VERSION: u32 = 1;
pub const BACKUP_SCHEMA_VERSION: u32 = 1;
pub const MAX_ANNOTATIONS_PER_DOC: usize = 500;
pub const MAX_SIDECAR_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_BACKUP_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_BACKUP_DOCUMENTS: usize = 2_000;
pub const PORTABLE_REED_DIR: &str = ".reed";
pub const PORTABLE_ANNOTATIONS_SUBDIR: &str = "annotations";
const MAX_EXACT_CHARS: usize = 4_000;
const MAX_CONTEXT_CHARS: usize = 128;
const MAX_NOTE_CHARS: usize = 10_000;
const MAX_HEADING_CHARS: usize = 300;

/// Highlight color palette supported for non-invasive annotations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum HighlightColor {
    #[default]
    Yellow,
    Green,
    Blue,
    Pink,
}

impl HighlightColor {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Yellow => "暖黄",
            Self::Green => "苔绿",
            Self::Blue => "靛蓝",
            Self::Pink => "绛粉",
        }
    }
}

/// Persisted highlight/note record anchored non-invasively by text quote + line context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Annotation {
    pub id: String,
    pub anchor: AnnotationAnchor,
    #[serde(default)]
    pub color: HighlightColor,
    #[serde(default)]
    pub note: String,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Sidecar JSON document persisted under `<app_data_dir>/annotations/<sha256>.json`
/// or `<workspace_root>/.reed/annotations/<sha256>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentAnnotations {
    pub version: u32,
    pub doc_path: String,
    #[serde(default)]
    pub annotations: Vec<Annotation>,
}

/// Per-document annotation entry inside a portable backup bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableDocumentBackup {
    pub file_name: String,
    #[serde(default)]
    pub relative_hint: String,
    pub doc_path: String,
    /// Optional for older backups, unavailable files, and large documents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    #[serde(default)]
    pub annotations: Vec<Annotation>,
}

impl PortableDocumentBackup {
    pub fn content_id(bytes: &[u8]) -> String {
        sha256_hex(bytes)
    }
}

/// One already resolved, authorized destination in a restore operation.
pub struct AnnotationImport<'a> {
    pub path: PathBuf,
    pub portable_root: Option<PathBuf>,
    pub incoming: &'a [Annotation],
}

#[derive(Debug, Default)]
pub struct AnnotationImportStats {
    /// Number of local annotations before the merge, for the restore preview.
    pub existing: usize,
    pub restored_documents: usize,
    pub added: usize,
    pub conflicts: usize,
    pub skipped: usize,
}

/// Portable cross-machine backup bundle for theme, typography, and annotations.
/// Intentionally excludes `raw_html_policy` so importing a backup can never silently enable HTML.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableBackupBundle {
    pub version: u32,
    pub exported_at: u64,
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub preferences: ReaderPreferences,
    #[serde(default)]
    pub annotation_storage: AnnotationStorageMode,
    #[serde(default)]
    pub documents: Vec<PortableDocumentBackup>,
}

/// Pure-Rust FIPS 180-4 SHA-256 returning lowercase hex string (zero external deps).
pub(crate) fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(input.len() + 72);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in padded.as_chunks::<64>().0 {
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        let _ = write!(out, "{word:08x}");
    }
    out
}

/// Domain separator for the collision-only portable sidecar names. It is used only when the
/// primary lowercase-hash slot belongs to another document, so case variants on a
/// case-sensitive filesystem can never overwrite or delete each other.
const PORTABLE_ANNOTATION_COLLISION_DOMAIN: &[u8] = b"reed.portable-annotations.collision\0";

/// Escape hash used when a case-sensitive filesystem holds both `Note.md` and `note.md` and
/// the primary lowercase-hash slot belongs to another variant.
fn collision_portable_annotation_sidecar_hash(rel_posix: &str) -> String {
    let mut input =
        Vec::with_capacity(PORTABLE_ANNOTATION_COLLISION_DOMAIN.len() + rel_posix.len());
    input.extend_from_slice(PORTABLE_ANNOTATION_COLLISION_DOMAIN);
    input.extend_from_slice(rel_posix.as_bytes());
    sha256_hex(&input)
}

/// Primary portable sidecar hash, compatible with sidecars written before collision handling.
/// The lowercase hash keeps annotations attached across case-only renames on case-insensitive
/// filesystems; on case-sensitive filesystems a colliding variant is diverted to a
/// domain-separated collision slot after checking the stored `doc_path`.
fn portable_annotation_sidecar_hash(rel_posix: &str) -> String {
    sha256_hex(rel_posix.to_lowercase().as_bytes())
}

/// File-backed sidecar annotation store implementing `AnnotationStore`.
#[derive(Debug)]
pub struct FileAnnotationStore {
    dir: PathBuf,
    // A failed coordinated recovery also freezes independent sidecar writes.
    io_lock: Mutex<Option<String>>,
    id_seq: AtomicU64,
}

impl FileAnnotationStore {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            io_lock: Mutex::new(None),
            id_seq: AtomicU64::new(0),
        }
    }

    pub fn suspend_writes(&self, reason: &str) {
        let mut guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert_with(|| reason.to_owned());
    }

    fn lock_for_write(&self) -> Result<std::sync::MutexGuard<'_, Option<String>>, CoreError> {
        let guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(reason) = &*guard {
            return Err(CoreError::Render(reason.clone()));
        }
        Ok(guard)
    }

    /// Normalize a document path consistently before and after rename/delete by
    /// canonicalizing the nearest existing ancestor when the leaf itself does not exist.
    fn normalized_doc_path(doc_path: &Path) -> String {
        let stripped = normalize_display_path(doc_path);
        let candidate = Path::new(&stripped);
        if is_unc_path(candidate) {
            return stripped;
        }
        if candidate.exists() {
            return normalize_display_path(&canonical_display_path(candidate));
        }
        let mut tail: Vec<std::ffi::OsString> = Vec::new();
        let mut cur = candidate;
        while let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
            let Some(parent) = cur.parent() else {
                break;
            };
            if parent.as_os_str().is_empty() {
                break;
            }
            if parent.exists() && !is_unc_path(parent) {
                let mut rebuilt = canonical_display_path(parent);
                for part in tail.into_iter().rev() {
                    rebuilt.push(part);
                }
                return normalize_display_path(&rebuilt);
            }
            cur = parent;
        }
        stripped
    }

    fn sidecar_path_for_normalized(&self, normalized_path: &str) -> PathBuf {
        let key = path_compare_key(normalized_path);
        let hash = sha256_hex(key.as_bytes());
        self.dir.join(format!("{hash}.json"))
    }

    fn read_file_bounded(
        sidecar_path: &Path,
        limit: usize,
    ) -> Result<Option<(String, usize)>, CoreError> {
        let meta = match fs::symlink_metadata(sidecar_path) {
            Ok(m) => m,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(CoreError::Io(err)),
        };
        if crate::workspace::is_reparse_or_symlink(&meta) || !meta.is_file() {
            return Err(CoreError::OutOfScope(normalize_display_path(sidecar_path)));
        }
        let file = match fs::File::open(sidecar_path) {
            Ok(f) => f,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(CoreError::Io(err)),
        };
        let buf = crate::workspace::read_file_bounded_from_file(file, sidecar_path, limit as u64)?;
        let len = buf.len();
        let text = String::from_utf8(buf)
            .map_err(|_| CoreError::NotUtf8(normalize_display_path(sidecar_path)))?;
        Ok(Some((text, len)))
    }

    fn sanitize_annotation(raw: &Annotation) -> Option<Annotation> {
        let id = raw.id.trim();
        if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
            return None;
        }
        Some(Annotation {
            id: id.to_string(),
            anchor: Self::sanitize_anchor(&raw.anchor)?,
            color: raw.color,
            note: truncate_chars(raw.note.trim(), MAX_NOTE_CHARS),
            created_at: raw.created_at,
            updated_at: raw.updated_at.max(raw.created_at),
        })
    }

    fn sanitize_document_annotations(mut doc: DocumentAnnotations) -> DocumentAnnotations {
        let mut by_id: HashMap<String, usize> = HashMap::new();
        let mut cleaned: Vec<Annotation> =
            Vec::with_capacity(doc.annotations.len().min(MAX_ANNOTATIONS_PER_DOC));
        for raw_ann in doc.annotations.drain(..) {
            let Some(entry) = Self::sanitize_annotation(&raw_ann) else {
                continue;
            };
            if let Some(&idx) = by_id.get(&entry.id) {
                if entry.updated_at >= cleaned[idx].updated_at {
                    cleaned[idx] = entry;
                }
            } else if cleaned.len() < MAX_ANNOTATIONS_PER_DOC {
                by_id.insert(entry.id.clone(), cleaned.len());
                cleaned.push(entry);
            }
        }
        doc.annotations = cleaned;
        doc
    }

    fn read_file(
        &self,
        sidecar_path: &Path,
        doc_path: &str,
    ) -> Result<DocumentAnnotations, CoreError> {
        Self::read_file_with_limit(sidecar_path, doc_path, MAX_SIDECAR_BYTES)
    }

    fn read_file_with_limit(
        sidecar_path: &Path,
        doc_path: &str,
        limit: usize,
    ) -> Result<DocumentAnnotations, CoreError> {
        let Some((raw, _)) = Self::read_file_bounded(sidecar_path, limit)? else {
            return Ok(DocumentAnnotations {
                version: ANNOTATION_SCHEMA_VERSION,
                doc_path: doc_path.to_string(),
                annotations: Vec::new(),
            });
        };
        let parsed =
            serde_json::from_str::<DocumentAnnotations>(&raw).map_err(CoreError::Serialization)?;
        let count = parsed.annotations.len();
        let clean = Self::sanitize_document_annotations(parsed);
        if count != clean.annotations.len() || clean.version != ANNOTATION_SCHEMA_VERSION {
            return Err(CoreError::Render(format!(
                "批注记录异常，已保留原件：{}",
                sidecar_path.display()
            )));
        }
        Ok(clean)
    }

    /// Atomically write exported Markdown notes to an existing local directory.
    /// Rejects UNC paths, symlink ancestors/leaves, directories, reserved Windows names,
    /// and non-Markdown file extensions without calling `create_dir_all`.
    pub fn write_markdown_export(dest: &Path, markdown: &str) -> Result<(), CoreError> {
        if is_unc_path(dest) || !dest.is_absolute() {
            return Err(CoreError::OutOfScope(normalize_display_path(dest)));
        }
        let dest_str = dest.to_string_lossy();
        if dest_str.ends_with('/') || dest_str.ends_with('\\') {
            return Err(CoreError::InvalidPath(normalize_display_path(dest)));
        }
        if dest.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(CoreError::OutOfScope(normalize_display_path(dest)));
        }

        let file_name_os = dest
            .file_name()
            .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(dest)))?;
        let file_name = file_name_os.to_str().ok_or_else(|| {
            CoreError::InvalidPath("Export file name is not valid UTF-8".to_string())
        })?;
        validate_export_file_name(file_name)?;

        let raw_parent = match dest.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        if is_unc_path(raw_parent) {
            return Err(CoreError::OutOfScope(normalize_display_path(raw_parent)));
        }

        // Reject any existing symlink along ancestor prefixes BEFORE probing `dest` or canonicalizing.
        let mut prefix = PathBuf::new();
        for comp in raw_parent.components() {
            prefix.push(comp);
            if matches!(comp, Component::Prefix(_) | Component::RootDir) {
                continue;
            }
            match fs::symlink_metadata(&prefix) {
                Ok(meta) => {
                    if crate::workspace::is_reparse_or_symlink(&meta) {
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
                if crate::workspace::is_reparse_or_symlink(&meta) || meta.is_dir() {
                    return Err(CoreError::InvalidPath(
                        "Refusing to overwrite a symbolic link or directory".to_string(),
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(CoreError::Io(err)),
        }

        let mut tmp = NamedTempFile::new_in(&canon_parent)?;
        tmp.write_all(markdown.as_bytes())?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;

        // Final check right before atomic replace to narrow TOCTOU window.
        match fs::symlink_metadata(&safe_dest) {
            Ok(meta) => {
                if crate::workspace::is_reparse_or_symlink(&meta) || meta.is_dir() {
                    return Err(CoreError::InvalidPath(
                        "Refusing to overwrite a symbolic link or directory".to_string(),
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(CoreError::Io(err)),
        }

        tmp.persist(&safe_dest)
            .map_err(|err| CoreError::Io(err.error))?;
        Ok(())
    }

    fn write_file_atomic(
        &self,
        sidecar_path: &Path,
        payload: &DocumentAnnotations,
    ) -> Result<(), CoreError> {
        Self::write_file_atomic_in(&self.dir, sidecar_path, payload)
    }

    fn ensure_portable_dir_safe(dir: &Path) -> Result<(), CoreError> {
        let ann_dir = dir;
        let Some(reed_dir) = ann_dir.parent() else {
            return Err(CoreError::OutOfScope(normalize_display_path(ann_dir)));
        };
        let Some(root_dir) = reed_dir.parent() else {
            return Err(CoreError::OutOfScope(normalize_display_path(ann_dir)));
        };
        let canon_root = canonicalize_local_path(root_dir)?;
        for step in [&reed_dir.to_path_buf(), &ann_dir.to_path_buf()] {
            match fs::symlink_metadata(step) {
                Ok(meta) => {
                    if crate::workspace::is_reparse_or_symlink(&meta) || !meta.is_dir() {
                        return Err(CoreError::OutOfScope(normalize_display_path(step)));
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    match fs::create_dir(step) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(e) => return Err(CoreError::Io(e)),
                    }
                    let meta = fs::symlink_metadata(step)?;
                    if crate::workspace::is_reparse_or_symlink(&meta) || !meta.is_dir() {
                        return Err(CoreError::OutOfScope(normalize_display_path(step)));
                    }
                }
                Err(err) => return Err(CoreError::Io(err)),
            }
        }
        let canon_ann = canonicalize_local_path(ann_dir)?;
        let expected = canon_root
            .join(PORTABLE_REED_DIR)
            .join(PORTABLE_ANNOTATIONS_SUBDIR);
        if path_compare_key(&normalize_display_path(&canon_ann))
            != path_compare_key(&normalize_display_path(&expected))
        {
            return Err(CoreError::OutOfScope(normalize_display_path(&canon_ann)));
        }
        Ok(())
    }

    fn write_file_atomic_in_portable(
        dir: &Path,
        sidecar_path: &Path,
        payload: &DocumentAnnotations,
    ) -> Result<(), CoreError> {
        Self::ensure_portable_dir_safe(dir)?;
        Self::write_file_atomic_checked(dir, sidecar_path, payload)
    }

    fn write_file_atomic_in(
        dir: &Path,
        sidecar_path: &Path,
        payload: &DocumentAnnotations,
    ) -> Result<(), CoreError> {
        fs::create_dir_all(dir)?;
        Self::write_file_atomic_checked(dir, sidecar_path, payload)
    }

    fn encode_sidecar(
        sidecar_path: &Path,
        payload: &DocumentAnnotations,
    ) -> Result<String, CoreError> {
        if payload.annotations.len() > MAX_ANNOTATIONS_PER_DOC {
            return Err(CoreError::Render(format!(
                "单篇批注合并后超过 {MAX_ANNOTATIONS_PER_DOC} 条，已保留原文件。"
            )));
        }
        let json = serde_json::to_string_pretty(payload)?;
        if json.len() > MAX_SIDECAR_BYTES {
            return Err(CoreError::FileTooLarge {
                path: normalize_display_path(sidecar_path),
                size_bytes: json.len() as u64,
                limit_bytes: MAX_SIDECAR_BYTES as u64,
            });
        }
        Ok(json)
    }

    fn write_file_atomic_checked(
        dir: &Path,
        sidecar_path: &Path,
        payload: &DocumentAnnotations,
    ) -> Result<(), CoreError> {
        let json = Self::encode_sidecar(sidecar_path, payload)?;
        let mut tmp = NamedTempFile::new_in(dir)?;
        tmp.write_all(json.as_bytes())?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        match fs::symlink_metadata(sidecar_path) {
            Ok(meta) => {
                if crate::workspace::is_reparse_or_symlink(&meta) || meta.is_dir() {
                    return Err(CoreError::OutOfScope(normalize_display_path(sidecar_path)));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(CoreError::Io(err)),
        }
        tmp.persist(sidecar_path)
            .map_err(|err| CoreError::Io(err.error))?;
        Ok(())
    }

    fn validate_portable_annotations_dir(canonical_root: &Path) -> Result<PathBuf, CoreError> {
        let reed_dir = canonical_root.join(PORTABLE_REED_DIR);
        let mut reed_exists = false;
        match fs::symlink_metadata(&reed_dir) {
            Ok(meta) => {
                if crate::workspace::is_reparse_or_symlink(&meta) || !meta.is_dir() {
                    return Err(CoreError::OutOfScope(normalize_display_path(&reed_dir)));
                }
                reed_exists = true;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(CoreError::Io(err)),
        }
        let ann_dir = reed_dir.join(PORTABLE_ANNOTATIONS_SUBDIR);
        let mut ann_exists = false;
        match fs::symlink_metadata(&ann_dir) {
            Ok(meta) => {
                if crate::workspace::is_reparse_or_symlink(&meta) || !meta.is_dir() {
                    return Err(CoreError::OutOfScope(normalize_display_path(&ann_dir)));
                }
                ann_exists = true;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(CoreError::Io(err)),
        }
        if reed_exists && ann_exists {
            let canon_ann = canonicalize_local_path(&ann_dir)?;
            let expected = canonical_root
                .join(PORTABLE_REED_DIR)
                .join(PORTABLE_ANNOTATIONS_SUBDIR);
            if path_compare_key(&normalize_display_path(&canon_ann))
                != path_compare_key(&normalize_display_path(&expected))
            {
                return Err(CoreError::OutOfScope(normalize_display_path(&canon_ann)));
            }
        }
        Ok(ann_dir)
    }

    /// Resolve the portable sidecar path `<workspace_root>/.reed/annotations/<sha256>.json`
    /// for a document inside `workspace_root`.
    ///
    /// Sidecars are keyed by the lowercased relative POSIX path, which is compatible with
    /// pre-existing sidecars and stays stable across case-only renames on case-insensitive
    /// filesystems. The stored `doc_path` attributes the file to one exact document; on a
    /// case-sensitive filesystem a colliding case variant gets a distinct, domain-separated
    /// collision slot instead of sharing, overwriting, or deleting the other's sidecar.
    pub fn portable_sidecar_for(
        doc_path: &Path,
        workspace_root: &Path,
    ) -> Result<Option<(PathBuf, PathBuf, String)>, CoreError> {
        if is_unc_path(workspace_root) || is_unc_path(doc_path) {
            return Err(CoreError::OutOfScope(normalize_display_path(doc_path)));
        }
        let canon_root = canonicalize_local_path(workspace_root)?;
        let normalized_doc = Self::normalized_doc_path(doc_path);
        let doc_pb = PathBuf::from(&normalized_doc);
        let Some(rel) = strip_prefix_components(&doc_pb, &canon_root) else {
            return Ok(None);
        };
        let rel_posix = rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/");
        if rel_posix.is_empty() {
            return Ok(None);
        }
        let ann_dir = Self::validate_portable_annotations_dir(&canon_root)?;
        let primary_sidecar = ann_dir.join(format!(
            "{}.json",
            portable_annotation_sidecar_hash(&rel_posix)
        ));
        let collision_sidecar = ann_dir.join(format!(
            "{}.json",
            collision_portable_annotation_sidecar_hash(&rel_posix)
        ));
        // A damaged or oversized primary is not evidence of a case collision.
        // Propagate the error instead of silently opening a new, empty file.
        let sidecar_path = match Self::portable_sidecar_belongs_to(&primary_sidecar, &rel_posix)? {
            Some(true) => primary_sidecar,
            Some(false) => collision_sidecar,
            None if collision_sidecar.try_exists()? => collision_sidecar,
            None => primary_sidecar,
        };
        match fs::symlink_metadata(&sidecar_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || meta.is_dir() {
                    return Err(CoreError::OutOfScope(normalize_display_path(&sidecar_path)));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(CoreError::Io(err)),
        }
        Ok(Some((ann_dir, sidecar_path, rel_posix)))
    }

    /// The primary sidecar hash can collide between case variants on a case-sensitive
    /// filesystem. Trust it for this document only when its recorded `doc_path` names this
    /// relative path; on Windows the filesystem is case-insensitive, so a case-only rename
    /// still refers to the same document and must keep its annotations.
    fn portable_sidecar_belongs_to(
        sidecar_path: &Path,
        rel_posix: &str,
    ) -> Result<Option<bool>, CoreError> {
        let Some((raw, _)) = Self::read_file_bounded(sidecar_path, MAX_BACKUP_BYTES)? else {
            return Ok(None);
        };
        let doc = serde_json::from_str::<DocumentAnnotations>(&raw)?;
        #[cfg(windows)]
        let matches = path_compare_key(&doc.doc_path) == path_compare_key(rel_posix);
        #[cfg(not(windows))]
        let matches = doc.doc_path == rel_posix;
        Ok(Some(matches))
    }

    fn sanitize_anchor(anchor: &AnnotationAnchor) -> Option<AnnotationAnchor> {
        let exact_trimmed = anchor.exact.trim();
        if exact_trimmed.is_empty() {
            return None;
        }
        Some(AnnotationAnchor {
            section_id: anchor
                .section_id
                .as_deref()
                .and_then(crate::locator::valid_id),
            exact: truncate_chars(exact_trimmed, MAX_EXACT_CHARS),
            prefix: truncate_tail_chars(&anchor.prefix, MAX_CONTEXT_CHARS),
            suffix: truncate_chars(&anchor.suffix, MAX_CONTEXT_CHARS),
            source_line: anchor.source_line,
            section_index: anchor.section_index,
            heading_id: anchor
                .heading_id
                .as_ref()
                .map(|s| truncate_chars(s.trim(), MAX_HEADING_CHARS))
                .filter(|s| !s.is_empty()),
            heading_title: anchor
                .heading_title
                .as_ref()
                .map(|s| truncate_chars(s.trim(), MAX_HEADING_CHARS))
                .filter(|s| !s.is_empty()),
        })
    }

    fn read_seed_annotations_locked(
        &self,
        normalized_doc: &str,
        portable_sidecar: Option<&Path>,
        rel_posix: Option<&str>,
        limit: usize,
    ) -> Result<DocumentAnnotations, CoreError> {
        let app_sidecar = self.sidecar_path_for_normalized(normalized_doc);
        let mut doc = Self::read_file_with_limit(&app_sidecar, normalized_doc, limit)?;
        if let (Some(path), Some(rel)) = (portable_sidecar, rel_posix) {
            doc.doc_path = rel.to_string();
            if path.try_exists()? {
                let mut portable = Self::read_file_with_limit(path, rel, limit)?;
                // A second store can contain independent edits after switching modes.
                // Only discard the old file after the complete union was persisted.
                Self::merge_distinct(&mut portable.annotations, doc.annotations)?;
                return Ok(portable);
            }
        }
        Ok(doc)
    }

    /// Combine independent stores. A divergent revision is kept under a stable
    /// alternate ID so repeating a transfer cannot duplicate it.
    pub fn merge_distinct(
        items: &mut Vec<Annotation>,
        incoming: Vec<Annotation>,
    ) -> Result<(), CoreError> {
        for mut candidate in incoming {
            if let Some(current) = items.iter_mut().find(|a| a.id == candidate.id) {
                if *current == candidate {
                    continue;
                }
                // Backups and the reader may visit the stores in opposite order.
                // A deterministic tie-breaker gives the same ID to both copies.
                if current.updated_at < candidate.updated_at
                    || (current.updated_at == candidate.updated_at
                        && serde_json::to_vec(current)? < serde_json::to_vec(&candidate)?)
                {
                    std::mem::swap(&mut candidate, current);
                }
                candidate.id = format!("conflict-{}", sha256_hex(&serde_json::to_vec(&candidate)?));
                if let Some(saved) = items.iter().find(|a| a.id == candidate.id) {
                    if saved == &candidate {
                        continue;
                    }
                    return Err(CoreError::Render("批注标识冲突，已保留原文件。".into()));
                }
            }
            if items.len() >= MAX_ANNOTATIONS_PER_DOC {
                return Err(CoreError::Render(format!(
                    "单篇批注合并后超过 {MAX_ANNOTATIONS_PER_DOC} 条，已保留原文件。"
                )));
            }
            items.push(candidate);
        }
        Ok(())
    }

    /// Reconcile an imported SAF sidecar with local edits, under the same lock as
    /// annotation CRUD. The manifest retains hashes of the last source revisions,
    /// never copies of note text. Missing baseline = conservative first import.
    pub fn sync_portable_sidecar(
        &self,
        source: &Path,
        destination: &Path,
        baseline: Option<&std::collections::BTreeMap<String, String>>,
    ) -> Result<std::collections::BTreeMap<String, String>, CoreError> {
        let _guard = self.lock_for_write()?;
        let dir = destination
            .parent()
            .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(destination)))?;
        Self::ensure_portable_dir_safe(dir)?;
        let incoming = self.read_file(source, "")?;
        let mut local = self.read_file(destination, &incoming.doc_path)?;
        if incoming.doc_path.is_empty() || local.doc_path != incoming.doc_path {
            return Err(CoreError::Render(
                "同步批注的文档路径不一致，已保留本地批注。".into(),
            ));
        }
        let fingerprint = |a: &Annotation| -> Result<String, CoreError> {
            Ok(sha256_hex(&serde_json::to_vec(a)?))
        };
        let mut next = std::collections::BTreeMap::new();
        for remote in incoming.annotations {
            let hash = fingerprint(&remote)?;
            let previous = baseline.and_then(|map| map.get(&remote.id));
            let unchanged = previous == Some(&hash);
            next.insert(remote.id.clone(), hash);
            // Locally removed or edited, while the source stayed the same.
            if unchanged {
                continue;
            }
            if let Some(current) = local.annotations.iter_mut().find(|a| a.id == remote.id) {
                if previous == Some(&fingerprint(current)?) {
                    *current = remote;
                    continue;
                }
            }
            Self::merge_distinct(&mut local.annotations, vec![remote])?;
        }
        if let Some(base) = baseline {
            // Only propagate a source deletion if that exact revision is still local.
            let mut kept = Vec::new();
            for item in local.annotations {
                if next.contains_key(&item.id) || base.get(&item.id) != Some(&fingerprint(&item)?) {
                    kept.push(item);
                }
            }
            local.annotations = kept;
        }
        Self::sort_annotations(&mut local.annotations);
        Self::write_file_atomic_in_portable(dir, destination, &local)?;
        Ok(next)
    }

    fn sort_annotations(items: &mut [Annotation]) {
        items.sort_by(|a, b| {
            a.anchor
                .section_index
                .unwrap_or(0)
                .cmp(&b.anchor.section_index.unwrap_or(0))
                .then_with(|| a.anchor.source_line.cmp(&b.anchor.source_line))
                .then_with(|| a.created_at.cmp(&b.created_at))
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    pub fn list(&self, doc_path: &Path) -> Result<Vec<Annotation>, CoreError> {
        self.list_with_root(doc_path, None)
    }

    pub fn list_with_root(
        &self,
        doc_path: &Path,
        portable_root: Option<&Path>,
    ) -> Result<Vec<Annotation>, CoreError> {
        // Older versions could write more than 4 MiB. Allow viewing and
        // Markdown export up to the backup limit, but keep all edits strict.
        self.list_with_limit(doc_path, portable_root, MAX_BACKUP_BYTES)
    }

    /// Failure to inspect any store is not evidence that
    /// a book has no notes. Never replay archived notes while clearing a shelf.
    pub fn has_sidecar<'a>(
        &self,
        doc: &Path,
        roots: impl Iterator<Item = &'a Path>,
    ) -> Result<bool, CoreError> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let exists = |path: &Path| !matches!(fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
        if exists(&self.sidecar_path_for_normalized(&Self::normalized_doc_path(doc))) {
            return Ok(true);
        }
        for root in roots {
            if let Some((_, sidecar, _)) = Self::portable_sidecar_for(doc, root)? {
                if exists(&sidecar) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Validate both stores before moving the file and report whether the
    /// stable backup identity must follow annotations even without history.
    pub fn validate_rename_source(
        &self,
        doc_path: &Path,
        portable_root: Option<&Path>,
    ) -> Result<bool, CoreError> {
        self.list_with_limit(doc_path, portable_root, MAX_SIDECAR_BYTES)
            .map(|notes| !notes.is_empty())
    }

    fn list_with_limit(
        &self,
        doc_path: &Path,
        portable_root: Option<&Path>,
        limit: usize,
    ) -> Result<Vec<Annotation>, CoreError> {
        let suspension = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let normalized = Self::normalized_doc_path(doc_path);
        let portable = match portable_root {
            Some(root) => Self::portable_sidecar_for(doc_path, root)?,
            None => None,
        };
        if suspension.is_none() {
            self.restore_archived_locked(
                doc_path,
                &normalized,
                portable.as_ref().map(|(_, path, _)| path.as_path()),
            )?;
        }
        let mut doc = self.read_seed_annotations_locked(
            &normalized,
            portable.as_ref().map(|(_, s, _)| s.as_path()),
            portable.as_ref().map(|(_, _, r)| r.as_str()),
            limit,
        )?;
        Self::sort_annotations(&mut doc.annotations);
        Ok(doc.annotations)
    }

    pub fn create(
        &self,
        doc_path: &Path,
        anchor: AnnotationAnchor,
        color: HighlightColor,
        note: String,
    ) -> Result<Annotation, CoreError> {
        self.create_with_root(doc_path, None, anchor, color, note)
    }

    pub fn create_with_root(
        &self,
        doc_path: &Path,
        portable_root: Option<&Path>,
        anchor: AnnotationAnchor,
        color: HighlightColor,
        note: String,
    ) -> Result<Annotation, CoreError> {
        let Some(sanitized_anchor) = Self::sanitize_anchor(&anchor) else {
            return Err(CoreError::Render("批注高亮文本不能为空。".to_string()));
        };
        let sanitized_note = truncate_chars(note.trim(), MAX_NOTE_CHARS);

        let _guard = self.lock_for_write()?;
        let normalized = Self::normalized_doc_path(doc_path);
        let portable = match portable_root {
            Some(root) => Self::portable_sidecar_for(doc_path, root)?,
            None => None,
        };
        self.restore_archived_locked(
            doc_path,
            &normalized,
            portable.as_ref().map(|(_, path, _)| path.as_path()),
        )?;
        let mut doc = self.read_seed_annotations_locked(
            &normalized,
            portable.as_ref().map(|(_, s, _)| s.as_path()),
            portable.as_ref().map(|(_, _, r)| r.as_str()),
            MAX_SIDECAR_BYTES,
        )?;

        if doc.annotations.len() >= MAX_ANNOTATIONS_PER_DOC {
            return Err(CoreError::Render(format!(
                "单篇文档最多支持 {MAX_ANNOTATIONS_PER_DOC} 条批注。"
            )));
        }

        let now_ms = unix_timestamp_millis();
        let now_secs = now_ms / 1000;
        let id = loop {
            let seq = self.id_seq.fetch_add(1, Ordering::Relaxed) + 1;
            let candidate = format!("ann-{now_ms}-{seq}");
            if !doc
                .annotations
                .iter()
                .any(|existing| existing.id == candidate)
            {
                break candidate;
            }
        };

        let annotation = Annotation {
            id,
            anchor: sanitized_anchor,
            color,
            note: sanitized_note,
            created_at: now_secs,
            updated_at: now_secs,
        };

        doc.version = ANNOTATION_SCHEMA_VERSION;
        doc.annotations.push(annotation.clone());
        Self::sort_annotations(&mut doc.annotations);

        if let Some((ref ann_dir, ref p_sidecar, ref rel_posix)) = portable {
            let app_sidecar = self.sidecar_path_for_normalized(&normalized);
            doc.doc_path = rel_posix.clone();
            Self::write_file_atomic_in_portable(ann_dir, p_sidecar, &doc)?;
            remove_file_ignore_not_found(&app_sidecar)?;
        } else {
            let sidecar = self.sidecar_path_for_normalized(&normalized);
            doc.doc_path = normalized;
            self.write_file_atomic(&sidecar, &doc)?;
        }

        Ok(annotation)
    }

    pub fn update(
        &self,
        doc_path: &Path,
        id: &str,
        color: Option<HighlightColor>,
        note: Option<String>,
    ) -> Result<Annotation, CoreError> {
        self.update_with_root(doc_path, None, id, color, note)
    }

    pub fn update_with_root(
        &self,
        doc_path: &Path,
        portable_root: Option<&Path>,
        id: &str,
        color: Option<HighlightColor>,
        note: Option<String>,
    ) -> Result<Annotation, CoreError> {
        let _guard = self.lock_for_write()?;
        let normalized = Self::normalized_doc_path(doc_path);
        let portable = match portable_root {
            Some(root) => Self::portable_sidecar_for(doc_path, root)?,
            None => None,
        };
        self.restore_archived_locked(
            doc_path,
            &normalized,
            portable.as_ref().map(|(_, path, _)| path.as_path()),
        )?;
        let app_sidecar = self.sidecar_path_for_normalized(&normalized);
        let has_any = portable.as_ref().is_some_and(|(_, s, _)| s.exists()) || app_sidecar.exists();
        if !has_any {
            return Err(CoreError::NotFound(format!("未找到批注: {id}")));
        }

        let mut doc = self.read_seed_annotations_locked(
            &normalized,
            portable.as_ref().map(|(_, s, _)| s.as_path()),
            portable.as_ref().map(|(_, _, r)| r.as_str()),
            MAX_SIDECAR_BYTES,
        )?;
        let Some(target) = doc.annotations.iter_mut().find(|item| item.id == id) else {
            return Err(CoreError::NotFound(format!("未找到批注: {id}")));
        };
        if let Some(next_color) = color {
            target.color = next_color;
        }
        if let Some(next_note) = note {
            target.note = truncate_chars(next_note.trim(), MAX_NOTE_CHARS);
        }
        target.updated_at = unix_timestamp_secs();
        let updated = target.clone();
        doc.version = ANNOTATION_SCHEMA_VERSION;
        Self::sort_annotations(&mut doc.annotations);

        if let Some((ref ann_dir, ref p_sidecar, ref rel_posix)) = portable {
            doc.doc_path = rel_posix.clone();
            Self::write_file_atomic_in_portable(ann_dir, p_sidecar, &doc)?;
            remove_file_ignore_not_found(&app_sidecar)?;
        } else {
            doc.doc_path = normalized;
            self.write_file_atomic(&app_sidecar, &doc)?;
        }
        Ok(updated)
    }

    pub fn delete(&self, doc_path: &Path, id: &str) -> Result<bool, CoreError> {
        self.delete_with_root(doc_path, None, id)
    }

    pub fn delete_with_root(
        &self,
        doc_path: &Path,
        portable_root: Option<&Path>,
        id: &str,
    ) -> Result<bool, CoreError> {
        let _guard = self.lock_for_write()?;
        let normalized = Self::normalized_doc_path(doc_path);
        let portable = match portable_root {
            Some(root) => Self::portable_sidecar_for(doc_path, root)?,
            None => None,
        };
        self.restore_archived_locked(
            doc_path,
            &normalized,
            portable.as_ref().map(|(_, path, _)| path.as_path()),
        )?;
        let app_sidecar = self.sidecar_path_for_normalized(&normalized);
        if let Some((ref dir, ref path, ref rel)) = portable {
            let mut doc = self.read_seed_annotations_locked(
                &normalized,
                Some(path),
                Some(rel),
                MAX_SIDECAR_BYTES,
            )?;
            let before = doc.annotations.len();
            doc.annotations.retain(|item| item.id != id);
            if before == doc.annotations.len() {
                return Ok(false);
            }
            if doc.annotations.is_empty() {
                remove_file_ignore_not_found(path)?;
            } else {
                doc.version = ANNOTATION_SCHEMA_VERSION;
                doc.doc_path = rel.clone();
                Self::write_file_atomic_in_portable(dir, path, &doc)?;
            }
            remove_file_ignore_not_found(&app_sidecar)?;
            return Ok(true);
        }

        if !app_sidecar.exists() {
            return Ok(false);
        }
        let mut doc = self.read_file(&app_sidecar, &normalized)?;
        let before = doc.annotations.len();
        doc.annotations.retain(|item| item.id != id);
        if doc.annotations.len() == before {
            return Ok(false);
        }
        if doc.annotations.is_empty() {
            remove_file_ignore_not_found(&app_sidecar)?;
        } else {
            doc.version = ANNOTATION_SCHEMA_VERSION;
            doc.doc_path = normalized;
            self.write_file_atomic(&app_sidecar, &doc)?;
        }
        Ok(true)
    }

    /// Delete the sidecar annotation file for a document (e.g. when trashed).
    pub fn remove_document(&self, doc_path: &Path) -> Result<bool, CoreError> {
        self.remove_document_with_root(doc_path, None)
    }

    pub fn remove_document_with_root(
        &self,
        doc_path: &Path,
        portable_root: Option<&Path>,
    ) -> Result<bool, CoreError> {
        let _guard = self.lock_for_write()?;
        let normalized = Self::normalized_doc_path(doc_path);
        let canon_sidecar = self.sidecar_path_for_normalized(&normalized);
        let mut removed = false;
        if canon_sidecar.exists() {
            remove_file_ignore_not_found(&canon_sidecar)?;
            removed = true;
        }
        let raw_norm = normalize_display_path(doc_path);
        let raw_sidecar = self.sidecar_path_for_normalized(&raw_norm);
        if raw_sidecar != canon_sidecar && raw_sidecar.exists() {
            remove_file_ignore_not_found(&raw_sidecar)?;
            removed = true;
        }
        if let Some(root) = portable_root {
            if let Some((_, p_sidecar, _)) = Self::portable_sidecar_for(doc_path, root)? {
                if p_sidecar.exists() {
                    remove_file_ignore_not_found(&p_sidecar)?;
                    removed = true;
                }
            }
        }
        Ok(removed)
    }

    /// Migrate sidecar annotations when a document is renamed on disk.
    /// Replaces destination sidecar rather than merging stale orphaned notes from previously deleted files.
    pub fn rename_document(&self, old_path: &Path, new_path: &Path) -> Result<(), CoreError> {
        self.rename_document_with_root(old_path, new_path, None)
    }

    pub fn rename_document_with_root(
        &self,
        old_path: &Path,
        new_path: &Path,
        portable_root: Option<&Path>,
    ) -> Result<(), CoreError> {
        let _guard = self.lock_for_write()?;
        let old_norm = Self::normalized_doc_path(old_path);
        let new_norm = Self::normalized_doc_path(new_path);
        let mut old_sidecar = self.sidecar_path_for_normalized(&old_norm);
        let new_sidecar = self.sidecar_path_for_normalized(&new_norm);

        let app_exists = if old_sidecar.exists() {
            true
        } else {
            let raw_old_norm = normalize_display_path(old_path);
            let raw_old_sidecar = self.sidecar_path_for_normalized(&raw_old_norm);
            if raw_old_sidecar.exists() {
                old_sidecar = raw_old_sidecar;
                true
            } else {
                false
            }
        };

        if app_exists {
            let mut old_doc = self.read_file(&old_sidecar, &old_norm)?;
            old_doc.version = ANNOTATION_SCHEMA_VERSION;
            old_doc.doc_path = new_norm.clone();
            Self::sort_annotations(&mut old_doc.annotations);
            self.write_file_atomic(&new_sidecar, &old_doc)?;
            if old_sidecar != new_sidecar {
                remove_file_ignore_not_found(&old_sidecar)?;
            }
        } else {
            // Remove any orphaned destination sidecar so previously deleted notes cannot resurrect.
            remove_file_ignore_not_found(&new_sidecar)?;
        }

        if let Some(root) = portable_root {
            let old_p = Self::portable_sidecar_for(old_path, root)?;
            let new_p = Self::portable_sidecar_for(new_path, root)?;
            match (old_p, new_p) {
                (Some((_, old_ps, old_rel)), Some((new_dir, new_ps, new_rel))) => {
                    if old_ps.exists() {
                        let mut p_doc = self.read_file(&old_ps, &old_rel)?;
                        p_doc.version = ANNOTATION_SCHEMA_VERSION;
                        p_doc.doc_path = new_rel;
                        Self::sort_annotations(&mut p_doc.annotations);
                        Self::write_file_atomic_in_portable(&new_dir, &new_ps, &p_doc)?;
                        if old_ps != new_ps {
                            remove_file_ignore_not_found(&old_ps)?;
                        }
                    } else {
                        remove_file_ignore_not_found(&new_ps)?;
                    }
                }
                (Some((_, old_ps, old_rel)), None) => {
                    if old_ps.exists() {
                        // Both stores may contain independent notes.
                        let mut p_doc = self.read_file(&old_ps, &old_rel)?;
                        p_doc.version = ANNOTATION_SCHEMA_VERSION;
                        if app_exists {
                            Self::merge_distinct(
                                &mut p_doc.annotations,
                                self.read_file(&new_sidecar, &new_norm)?.annotations,
                            )?;
                        }
                        p_doc.doc_path = new_norm;
                        Self::sort_annotations(&mut p_doc.annotations);
                        self.write_file_atomic(&new_sidecar, &p_doc)?;
                        remove_file_ignore_not_found(&old_ps)?;
                    }
                }
                (None, Some((_, new_ps, _))) => {
                    remove_file_ignore_not_found(&new_ps)?;
                }
                (None, None) => {}
            }
        }

        Ok(())
    }

    /// Merge a single document using the same conflict policy as a full backup.
    pub fn merge_annotations_with_root(
        &self,
        doc_path: &Path,
        portable_root: Option<&Path>,
        incoming: &[Annotation],
    ) -> Result<usize, CoreError> {
        let stats = self.merge_backup_batch(&[AnnotationImport {
            path: doc_path.to_owned(),
            portable_root: portable_root.map(Path::to_owned),
            incoming,
        }])?;
        Ok(stats.added + stats.conflicts)
    }

    /// Preflight every destination before committing any incoming note. Re-reading
    /// under the same lock bounds peak memory to one local sidecar, even when a
    /// small backup targets thousands of already large annotation files.
    pub fn merge_backup_batch(
        &self,
        imports: &[AnnotationImport<'_>],
    ) -> Result<AnnotationImportStats, CoreError> {
        let _guard = self.lock_for_write()?;
        let mut destinations = std::collections::HashSet::new();
        let mut changes = Vec::new();
        for item in imports {
            if !destinations.insert(path_compare_key(&Self::normalized_doc_path(&item.path))) {
                return Err(CoreError::Render(
                    "备份中有多篇文档指向同一目标，已取消导入。".into(),
                ));
            }
            let preview = self.merge_backup_document_locked(item, false)?;
            if preview.restored_documents > 0 {
                changes.push(item);
            }
        }

        let mut total = AnnotationImportStats {
            skipped: imports.iter().map(|item| item.incoming.len()).sum(),
            ..Default::default()
        };
        for (index, item) in changes.iter().enumerate() {
            let result = self.merge_backup_document_locked(item, true).map_err(|err| {
                CoreError::Render(format!(
                    "已完成 {} 篇，写入「{}」时出错，后续 {} 篇未处理。可重新导入同一备份，已恢复的批注不会重复。{err}",
                    total.restored_documents, item.path.display(), changes.len() - index - 1,
                ))
            })?;
            total.existing += result.existing;
            total.restored_documents += result.restored_documents;
            total.added += result.added;
            total.conflicts += result.conflicts;
            total.skipped -= result.added + result.conflicts;
        }
        Ok(total)
    }

    fn merge_backup_document_locked(
        &self,
        item: &AnnotationImport<'_>,
        commit: bool,
    ) -> Result<AnnotationImportStats, CoreError> {
        if item.incoming.is_empty() {
            return Ok(AnnotationImportStats::default());
        }
        if item.incoming.len() > MAX_ANNOTATIONS_PER_DOC * 4 {
            return Err(CoreError::Render("导入批注数量超出上限。".into()));
        }
        let normalized = Self::normalized_doc_path(&item.path);
        let portable = match &item.portable_root {
            Some(root) => Self::portable_sidecar_for(&item.path, root)?,
            None => None,
        };
        let local = self.sidecar_path_for_normalized(&normalized);
        let target = portable.as_ref().map(|(_, p, _)| p).unwrap_or(&local);
        self.restore_archived_locked(
            &item.path,
            &normalized,
            portable.as_ref().map(|(_, p, _)| p.as_path()),
        )?;
        let (doc, stats) = self.prepare_notes_locked(item, &normalized, portable.as_ref())?;
        if stats.restored_documents == 0 {
            return Ok(stats);
        }
        if !commit {
            Self::encode_sidecar(target, &doc)?;
        } else if let Some((dir, path, _)) = &portable {
            Self::write_file_atomic_in_portable(dir, path, &doc)?;
            remove_file_ignore_not_found(&local)?;
        } else {
            self.write_file_atomic(&local, &doc)?;
        }
        Ok(stats)
    }

    fn prepare_notes_locked(
        &self,
        item: &AnnotationImport<'_>,
        normalized: &str,
        portable: Option<&(PathBuf, PathBuf, String)>,
    ) -> Result<(DocumentAnnotations, AnnotationImportStats), CoreError> {
        let mut stats = AnnotationImportStats::default();
        let mut doc = Self::sanitize_document_annotations(self.read_seed_annotations_locked(
            normalized,
            portable.map(|(_, p, _)| p.as_path()),
            portable.map(|(_, _, rel)| rel.as_str()),
            MAX_SIDECAR_BYTES,
        )?);
        stats.existing = doc.annotations.len();
        for candidate in item.incoming.iter().filter_map(Self::sanitize_annotation) {
            let before = doc.annotations.len();
            let collision = doc.annotations.iter().any(|a| a.id == candidate.id);
            Self::merge_distinct(&mut doc.annotations, vec![candidate])?;
            if doc.annotations.len() > before {
                if collision {
                    stats.conflicts += 1;
                } else {
                    stats.added += 1;
                }
            }
        }
        doc.version = ANNOTATION_SCHEMA_VERSION;
        doc.doc_path = portable
            .map(|(_, _, rel)| rel.clone())
            .unwrap_or_else(|| normalized.to_owned());
        Self::sort_annotations(&mut doc.annotations);
        stats.restored_documents = usize::from(stats.added + stats.conflicts > 0);
        Ok((doc, stats))
    }

    fn read_sidecars_from_dir(dir: &Path) -> Result<Vec<DocumentAnnotations>, CoreError> {
        match fs::symlink_metadata(dir) {
            Ok(meta) => {
                if crate::workspace::is_reparse_or_symlink(&meta) || !meta.is_dir() {
                    return Err(CoreError::OutOfScope(normalize_display_path(dir)));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(CoreError::Io(err)),
        }
        let mut results = Vec::new();
        let mut total_bytes = 0usize;
        let max_entries = MAX_BACKUP_DOCUMENTS * 4;
        for (scanned, entry) in fs::read_dir(dir)?.enumerate() {
            if scanned >= max_entries {
                return Err(CoreError::Render("批注目录条目过多，无法完整扫描。".into()));
            }
            let path = entry?.path();
            if !path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            let (raw, read_len) = Self::read_file_bounded(&path, MAX_SIDECAR_BYTES)?
                .ok_or_else(|| CoreError::NotFound(normalize_display_path(&path)))?;
            total_bytes = total_bytes.saturating_add(read_len);
            if total_bytes > MAX_BACKUP_BYTES || results.len() >= MAX_BACKUP_DOCUMENTS {
                return Err(CoreError::Render(format!(
                    "批注超出完整扫描上限（20 MiB 或 {MAX_BACKUP_DOCUMENTS} 篇），请分批导出。"
                )));
            }
            let parsed: DocumentAnnotations = serde_json::from_str(&raw).map_err(|e| {
                CoreError::Render(format!("无法解析批注文件 {}：{e}", path.display()))
            })?;
            let count = parsed.annotations.len();
            let cleaned = Self::sanitize_document_annotations(parsed);
            if cleaned.version != ANNOTATION_SCHEMA_VERSION
                || cleaned.doc_path.trim().is_empty()
                || count != cleaned.annotations.len()
            {
                return Err(CoreError::Render(format!(
                    "批注文件包含无法完整读取的记录：{}",
                    path.display()
                )));
            }
            if !cleaned.annotations.is_empty() {
                results.push(cleaned);
            }
        }
        Ok(results)
    }

    pub fn list_all_app_data_sidecars(&self) -> Result<Vec<DocumentAnnotations>, CoreError> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        Self::read_sidecars_from_dir(&self.dir)
    }

    pub fn list_all_portable_sidecars(
        workspace_root: &Path,
    ) -> Result<Vec<(String, DocumentAnnotations)>, CoreError> {
        if is_unc_path(workspace_root) {
            return Ok(Vec::new());
        }
        let canon_root = canonicalize_local_path(workspace_root)?;
        let ann_dir = Self::validate_portable_annotations_dir(&canon_root)?;
        let root_str = normalize_display_path(&canon_root);
        let sidecars = Self::read_sidecars_from_dir(&ann_dir)?;
        Ok(sidecars
            .into_iter()
            .map(|doc| (root_str.clone(), doc))
            .collect())
    }
}

impl AnnotationStore for FileAnnotationStore {
    fn list_for_file(&self, path: &Path) -> Result<Vec<AnnotationAnchor>, CoreError> {
        Ok(self.list(path)?.into_iter().map(|ann| ann.anchor).collect())
    }
}

fn remove_file_ignore_not_found(path: &Path) -> Result<(), CoreError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(CoreError::Io(err)),
    }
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

fn validate_export_file_name(file_name: &str) -> Result<(), CoreError> {
    if file_name.is_empty()
        || file_name.trim() != file_name
        || file_name == "."
        || file_name == ".."
        || file_name.ends_with('.')
        || file_name.ends_with(' ')
        || file_name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
    {
        return Err(CoreError::InvalidPath(format!(
            "Invalid export file name: {file_name}"
        )));
    }
    let stem = file_name
        .split_once('.')
        .map(|(s, _)| s)
        .unwrap_or(file_name);
    if stem.is_empty() || is_windows_reserved_name(stem) {
        return Err(CoreError::InvalidPath(format!(
            "Reserved export file name: {file_name}"
        )));
    }
    if !is_markdown_file(Path::new(file_name)) {
        return Err(CoreError::InvalidPath(format!(
            "Export file must use a Markdown extension (.md/.markdown/.mdown/.mkd): {file_name}"
        )));
    }
    Ok(())
}

fn flatten_single_line(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    for ch in input.chars() {
        if ch == '\r' || ch == '\n' {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = ch.is_whitespace();
        }
    }
    out.trim().to_string()
}

fn markdown_inline_code_span(text: &str) -> String {
    let flat = flatten_single_line(text);
    let mut max_run = 0usize;
    let mut cur_run = 0usize;
    for ch in flat.chars() {
        if ch == '`' {
            cur_run += 1;
            max_run = max_run.max(cur_run);
        } else {
            cur_run = 0;
        }
    }
    let fence = "`".repeat(max_run + 1);
    if flat.starts_with('`') || flat.ends_with('`') {
        format!("{fence} {flat} {fence}")
    } else {
        format!("{fence}{flat}{fence}")
    }
}

/// Render document annotations as a clean, deterministic Markdown reading notes file.
pub fn export_annotations_markdown(
    doc_title: &str,
    doc_path: &str,
    annotations: &[Annotation],
) -> String {
    let mut sorted: Vec<&Annotation> = annotations.iter().collect();
    sorted.sort_by(|a, b| {
        a.anchor
            .section_index
            .unwrap_or(0)
            .cmp(&b.anchor.section_index.unwrap_or(0))
            .then_with(|| a.anchor.source_line.cmp(&b.anchor.source_line))
            .then_with(|| a.created_at.cmp(&b.created_at))
            .then_with(|| a.id.cmp(&b.id))
    });

    let safe_title = {
        let flat = flatten_single_line(doc_title);
        if flat.is_empty() {
            "未命名文档".to_string()
        } else {
            flat
        }
    };

    let mut out = String::new();
    let _ = writeln!(out, "# 《{safe_title}》批注笔记");
    let _ = writeln!(out);
    let _ = writeln!(out, "- 来源：{}", markdown_inline_code_span(doc_path));
    let _ = writeln!(out, "- 批注数：{}", sorted.len());
    let _ = writeln!(out);

    #[derive(PartialEq, Eq)]
    enum HeadingState {
        NoneYet,
        Named(String),
        Ungrouped,
    }
    let mut last_heading = HeadingState::NoneYet;

    for ann in sorted {
        let heading = ann
            .anchor
            .heading_title
            .as_deref()
            .map(flatten_single_line)
            .filter(|s| !s.is_empty());

        match heading {
            Some(h) => {
                if !matches!(&last_heading, HeadingState::Named(prev) if prev == &h) {
                    let _ = writeln!(out, "## {h}");
                    let _ = writeln!(out);
                    last_heading = HeadingState::Named(h);
                }
            }
            None => {
                if matches!(last_heading, HeadingState::Named(_)) {
                    let _ = writeln!(out, "## 未分组");
                    let _ = writeln!(out);
                    last_heading = HeadingState::Ungrouped;
                }
            }
        }

        let mut meta_parts = vec![ann.color.label_zh().to_string()];
        let is_pdf_doc = is_pdf_file(Path::new(doc_path));
        let is_pdf_page = is_pdf_doc
            || ann
                .anchor
                .heading_id
                .as_deref()
                .and_then(|h| h.strip_prefix("pdf-page-"))
                .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()));
        if is_pdf_page {
            let page = if ann.anchor.source_line > 0 {
                ann.anchor.source_line
            } else {
                ann.anchor.section_index.unwrap_or(0).saturating_add(1)
            };
            meta_parts.push(format!("第 {} 页", page.max(1)));
        } else {
            if let Some(sec_idx) = ann.anchor.section_index {
                meta_parts.push(format!("第 {} 节/章", sec_idx.saturating_add(1)));
            }
            if ann.anchor.source_line > 0 {
                meta_parts.push(format!("第 {} 行", ann.anchor.source_line));
            }
        }

        if !ann.anchor.exact.is_empty() {
            let normalized_exact = ann.anchor.exact.replace("\r\n", "\n").replace('\r', "\n");
            for line in normalized_exact.split('\n') {
                if line.is_empty() {
                    let _ = writeln!(out, ">");
                } else {
                    let _ = writeln!(out, "> {line}");
                }
            }
            let _ = writeln!(out);
        }

        let _ = writeln!(out, "*{}*", meta_parts.join(" · "));
        if !ann.note.trim().is_empty() {
            let _ = writeln!(out);
            let _ = writeln!(out, "{}", ann.note.trim());
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "---");
        let _ = writeln!(out);
    }

    out
}

/// Aggregated annotations for a single document across AppData and portable `.reed/` stores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalAnnotationDocumentGroup {
    pub doc_path: String,
    pub doc_title: String,
    pub file_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
    pub storage_source: String,
    pub annotations: Vec<Annotation>,
}

/// Response returned by the global annotations hub command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalAnnotationsResponse {
    pub groups: Vec<GlobalAnnotationDocumentGroup>,
    pub total_annotations: usize,
    pub total_documents: usize,
}

/// Render aggregated annotations across multiple documents as a single Markdown export.
pub fn export_all_annotations_markdown(groups: &[GlobalAnnotationDocumentGroup]) -> String {
    let total_docs = groups.len();
    let total_notes: usize = groups.iter().map(|g| g.annotations.len()).sum();

    let mut out = String::new();
    let _ = writeln!(out, "# 全局批注汇总");
    let _ = writeln!(out);
    let _ = writeln!(out, "- 文档数：{total_docs}");
    let _ = writeln!(out, "- 批注总数：{total_notes}");
    let _ = writeln!(out);

    for group in groups {
        if group.annotations.is_empty() {
            continue;
        }
        let safe_title = {
            let flat = flatten_single_line(&group.doc_title);
            if flat.is_empty() {
                group.file_name.clone()
            } else {
                flat
            }
        };
        let _ = writeln!(out, "## 《{safe_title}》");
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "- 来源：{}",
            markdown_inline_code_span(&group.doc_path)
        );
        if let Some(ws_name) = group.workspace_name.as_deref().filter(|s| !s.is_empty()) {
            let _ = writeln!(out, "- 书架目录：{}", flatten_single_line(ws_name));
        }
        let _ = writeln!(out, "- 批注数：{}", group.annotations.len());
        let _ = writeln!(out);

        let mut sorted: Vec<&Annotation> = group.annotations.iter().collect();
        sorted.sort_by(|a, b| {
            a.anchor
                .section_index
                .unwrap_or(0)
                .cmp(&b.anchor.section_index.unwrap_or(0))
                .then_with(|| a.anchor.source_line.cmp(&b.anchor.source_line))
                .then_with(|| a.created_at.cmp(&b.created_at))
                .then_with(|| a.id.cmp(&b.id))
        });

        let is_pdf_doc = is_pdf_file(Path::new(&group.doc_path));
        for ann in sorted {
            let mut meta_parts = vec![ann.color.label_zh().to_string()];
            if let Some(heading) = ann
                .anchor
                .heading_title
                .as_deref()
                .map(flatten_single_line)
                .filter(|s| !s.is_empty())
            {
                meta_parts.push(heading);
            }
            if is_pdf_doc {
                let page = if ann.anchor.source_line > 0 {
                    ann.anchor.source_line
                } else {
                    ann.anchor.section_index.unwrap_or(0).saturating_add(1)
                };
                meta_parts.push(format!("第 {} 页", page.max(1)));
            } else {
                if let Some(sec_idx) = ann.anchor.section_index {
                    meta_parts.push(format!("第 {} 节/章", sec_idx.saturating_add(1)));
                }
                if ann.anchor.source_line > 0 {
                    meta_parts.push(format!("第 {} 行", ann.anchor.source_line));
                }
            }
            if !ann.anchor.exact.is_empty() {
                let normalized_exact = ann.anchor.exact.replace("\r\n", "\n").replace('\r', "\n");
                for line in normalized_exact.split('\n') {
                    if line.is_empty() {
                        let _ = writeln!(out, ">");
                    } else {
                        let _ = writeln!(out, "> {line}");
                    }
                }
                let _ = writeln!(out);
            }
            let _ = writeln!(out, "*{}*", meta_parts.join(" · "));
            if !ann.note.trim().is_empty() {
                let _ = writeln!(out);
                let _ = writeln!(out, "{}", ann.note.trim());
            }
            let _ = writeln!(out);
            let _ = writeln!(out, "---");
            let _ = writeln!(out);
        }
    }

    out
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_string();
    }
    input.chars().take(max_chars).collect()
}

fn truncate_tail_chars(input: &str, max_chars: usize) -> String {
    let total = input.chars().count();
    if total <= max_chars {
        return input.to_string();
    }
    input.chars().skip(total - max_chars).collect()
}

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn unix_timestamp_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn sample_anchor(exact: &str, line: usize, heading: Option<&str>) -> AnnotationAnchor {
        AnnotationAnchor {
            section_id: None,
            exact: exact.to_string(),
            prefix: "前文".to_string(),
            suffix: "后文".to_string(),
            source_line: line,
            section_index: None,
            heading_id: heading.map(|_| "sec-1".to_string()),
            heading_title: heading.map(str::to_string),
        }
    }

    #[test]
    fn sha256_matches_standard_test_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn crud_lifecycle_cleans_up_empty_sidecar_and_implements_trait() {
        let temp = TempDir::new().unwrap();
        let store = FileAnnotationStore::new(temp.path().join("annotations"));
        let doc = temp.path().join("note.md");
        fs::write(&doc, "# Note\nHello world\n").unwrap();

        assert!(store.list(&doc).unwrap().is_empty());
        assert!(store
            .create(
                &doc,
                sample_anchor("   ", 2, None),
                HighlightColor::Yellow,
                String::new()
            )
            .is_err());

        let a1 = store
            .create(
                &doc,
                sample_anchor("第二条引文", 12, Some("第二章")),
                HighlightColor::Blue,
                "初始想法".to_string(),
            )
            .unwrap();
        let a2 = store
            .create(
                &doc,
                sample_anchor("第一条引文", 4, Some("第一章")),
                HighlightColor::Green,
                String::new(),
            )
            .unwrap();

        let listed = store.list(&doc).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, a2.id);
        assert_eq!(listed[1].id, a1.id);
        assert_eq!(store.list_for_file(&doc).unwrap().len(), 2);

        let updated = store
            .update(
                &doc,
                &a1.id,
                Some(HighlightColor::Pink),
                Some("更新后的笔记".to_string()),
            )
            .unwrap();
        assert_eq!(updated.color, HighlightColor::Pink);
        assert_eq!(updated.note, "更新后的笔记");

        assert!(store.delete(&doc, &a1.id).unwrap());
        assert!(!store.delete(&doc, "non-existent").unwrap());
        assert!(store.delete(&doc, &a2.id).unwrap());
        assert!(store.list(&doc).unwrap().is_empty());

        let sidecar_count = fs::read_dir(temp.path().join("annotations"))
            .unwrap()
            .count();
        assert_eq!(sidecar_count, 0);
    }

    #[test]
    fn corrupted_sidecar_refuses_destructive_overwrite_and_prefix_truncates_from_tail() {
        let temp = TempDir::new().unwrap();
        let ann_dir = temp.path().join("annotations");
        let store = FileAnnotationStore::new(ann_dir.clone());
        let doc = temp.path().join("note.md");
        fs::write(&doc, "content").unwrap();

        let norm = FileAnnotationStore::normalized_doc_path(&doc);
        let sidecar = store.sidecar_path_for_normalized(&norm);
        fs::create_dir_all(&ann_dir).unwrap();
        fs::write(&sidecar, "{corrupted json").unwrap();

        assert!(store.list(&doc).is_err());
        assert!(store
            .create(
                &doc,
                sample_anchor("new quote", 1, None),
                HighlightColor::Yellow,
                String::new(),
            )
            .is_err());
        assert_eq!(fs::read_to_string(&sidecar).unwrap(), "{corrupted json");
        assert!(store
            .rename_document(&doc, &temp.path().join("moved.md"))
            .is_err());
        assert!(sidecar.exists());

        // Tail truncation preserves trailing characters closest to exact match.
        let doc2 = temp.path().join("long-prefix.md");
        fs::write(&doc2, "body").unwrap();
        let long_prefix = format!("{}{}", "A".repeat(200), "TAIL_CONTEXT");
        let created = store
            .create(
                &doc2,
                AnnotationAnchor {
                    section_id: None,
                    exact: "target".to_string(),
                    prefix: long_prefix,
                    suffix: String::new(),
                    source_line: 1,
                    section_index: None,
                    heading_id: None,
                    heading_title: None,
                },
                HighlightColor::Yellow,
                String::new(),
            )
            .unwrap();
        assert_eq!(created.anchor.prefix.chars().count(), MAX_CONTEXT_CHARS);
        assert!(created.anchor.prefix.ends_with("TAIL_CONTEXT"));
    }

    #[test]
    fn rename_replaces_stale_sidecar_and_remove_document_cleans_up() {
        let temp = TempDir::new().unwrap();
        let store = FileAnnotationStore::new(temp.path().join("annotations"));
        let old_doc = temp.path().join("old.md");
        let new_doc = temp.path().join("new.md");
        fs::write(&old_doc, "old").unwrap();

        // Seed stale orphaned annotation under `new.md`.
        store
            .create(
                &new_doc,
                sample_anchor("stale ghost note", 1, None),
                HighlightColor::Pink,
                "ghost".to_string(),
            )
            .unwrap();
        store
            .create(
                &old_doc,
                sample_anchor("real note", 3, Some("概览")),
                HighlightColor::Yellow,
                "笔记".to_string(),
            )
            .unwrap();

        fs::rename(&old_doc, &new_doc).unwrap();
        store.rename_document(&old_doc, &new_doc).unwrap();
        assert!(store.list(&old_doc).unwrap().is_empty());
        let after = store.list(&new_doc).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].anchor.exact, "real note");

        // Case-only rename preserves the sidecar under the destination path
        // (and under the original casing on case-insensitive Windows filesystems).
        let upper_doc = temp.path().join("NEW.md");
        store.rename_document(&new_doc, &upper_doc).unwrap();
        assert_eq!(store.list(&upper_doc).unwrap().len(), 1);
        #[cfg(windows)]
        assert_eq!(store.list(&new_doc).unwrap().len(), 1);
        #[cfg(not(windows))]
        assert!(store.list(&new_doc).unwrap().is_empty());

        assert!(store.remove_document(&upper_doc).unwrap());
        assert!(store.list(&upper_doc).unwrap().is_empty());
    }

    #[test]
    fn write_markdown_export_validates_extension_reserved_names_dirs_and_unc() {
        let temp = TempDir::new().unwrap();
        assert!(FileAnnotationStore::write_markdown_export(
            &temp.path().join("bad.bat"),
            "echo hi"
        )
        .is_err());
        assert!(FileAnnotationStore::write_markdown_export(
            &temp.path().join("CON.notes.md"),
            "nope"
        )
        .is_err());
        assert!(FileAnnotationStore::write_markdown_export(
            Path::new(r"\\server\share\notes.md"),
            "nope"
        )
        .is_err());
        assert!(FileAnnotationStore::write_markdown_export(temp.path(), "nope").is_err());

        let good = temp.path().join("notes.md");
        FileAnnotationStore::write_markdown_export(&good, "# Notes\n").unwrap();
        assert_eq!(fs::read_to_string(&good).unwrap(), "# Notes\n");
    }

    #[test]
    fn export_markdown_escapes_headings_backticks_blank_quote_lines_and_grouping() {
        let anns = vec![
            Annotation {
                id: "ann-1".to_string(),
                anchor: AnnotationAnchor {
                    section_id: None,
                    exact: "第一行引文\n\n第二行引文".to_string(),
                    prefix: String::new(),
                    suffix: String::new(),
                    source_line: 2,
                    section_index: Some(0),
                    heading_id: Some("h1".to_string()),
                    heading_title: Some("核心\n观点".to_string()),
                },
                color: HighlightColor::Green,
                note: "值得反复回看。".to_string(),
                created_at: 100,
                updated_at: 100,
            },
            Annotation {
                id: "ann-2".to_string(),
                anchor: AnnotationAnchor {
                    section_id: None,
                    exact: "无标题段".to_string(),
                    prefix: String::new(),
                    suffix: String::new(),
                    source_line: 6,
                    section_index: Some(0),
                    heading_id: None,
                    heading_title: None,
                },
                color: HighlightColor::Yellow,
                note: String::new(),
                created_at: 101,
                updated_at: 101,
            },
            Annotation {
                id: "ann-3".to_string(),
                anchor: AnnotationAnchor {
                    section_id: None,
                    exact: "回到核心".to_string(),
                    prefix: String::new(),
                    suffix: String::new(),
                    source_line: 10,
                    section_index: Some(0),
                    heading_id: Some("h1".to_string()),
                    heading_title: Some("核心\n观点".to_string()),
                },
                color: HighlightColor::Blue,
                note: String::new(),
                created_at: 102,
                updated_at: 102,
            },
        ];

        let md = export_annotations_markdown("标题\n注入", r"C:\Docs\`test`.md", &anns);
        assert!(md.contains("# 《标题 注入》批注笔记"));
        assert!(md.contains("``C:\\Docs\\`test`.md``"));
        assert!(md.contains("> 第一行引文\n>\n> 第二行引文"));
        assert!(md.contains("## 核心 观点"));
        assert!(md.contains("## 未分组"));
        assert_eq!(md.matches("## 核心 观点").count(), 2);
    }

    #[test]
    fn rename_clears_orphaned_dest_and_export_validates_raw_names_and_cr() {
        let temp = TempDir::new().unwrap();
        let store = FileAnnotationStore::new(temp.path().join("ann"));
        let src = temp.path().join("empty-src.md");
        let dst = temp.path().join("stale-dst.md");
        fs::write(&src, "# src").unwrap();
        fs::write(&dst, "# dst").unwrap();

        store
            .create(
                &dst,
                AnnotationAnchor {
                    section_id: None,
                    exact: "ghost".to_string(),
                    prefix: String::new(),
                    suffix: String::new(),
                    source_line: 1,
                    section_index: None,
                    heading_id: None,
                    heading_title: None,
                },
                HighlightColor::Yellow,
                "stale".to_string(),
            )
            .unwrap();
        assert_eq!(store.list(&dst).unwrap().len(), 1);

        // Source has 0 annotations -> destination orphan must be removed.
        store.rename_document(&src, &dst).unwrap();
        assert!(store.list(&dst).unwrap().is_empty());

        // Reject trailing space / control char / Windows reserved names / parent traversal.
        assert!(validate_export_file_name("notes.md ").is_err());
        assert!(validate_export_file_name(" notes.md").is_err());
        assert!(validate_export_file_name("notes.md\n").is_err());
        assert!(validate_export_file_name("CONIN$.md").is_err());
        assert!(validate_export_file_name("CONOUT$.md").is_err());
        assert!(validate_export_file_name("CLOCK$.md").is_err());
        assert!(FileAnnotationStore::write_markdown_export(
            &temp.path().join("sub").join("..").join("out.md"),
            "# x"
        )
        .is_err());

        // Standalone CR must not break out of blockquote.
        let cr_ann = vec![Annotation {
            id: "ann-cr".to_string(),
            anchor: AnnotationAnchor {
                section_id: None,
                exact: "line1\r# injected".to_string(),
                prefix: String::new(),
                suffix: String::new(),
                source_line: 1,
                section_index: None,
                heading_id: None,
                heading_title: None,
            },
            color: HighlightColor::Yellow,
            note: String::new(),
            created_at: 1,
            updated_at: 1,
        }];
        let exported = export_annotations_markdown("doc", r"C:\doc.md", &cr_ann);
        assert!(exported.contains("> line1\n> # injected\n"));
        assert!(!exported.contains('\r'));
    }

    #[test]
    fn switching_stores_unites_independent_edits_before_removing_old_copy() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let path = root.join("a.md");
        fs::write(&path, "# A").unwrap();
        let store = FileAnnotationStore::new(root.join("app"));
        let add = |dir, text: &str| {
            store
                .create_with_root(
                    &path,
                    dir,
                    sample_anchor(text, 1, None),
                    HighlightColor::Blue,
                    text.to_string(),
                )
                .unwrap()
        };
        let a = add(Some(root), "A");
        let b = add(None, "B");
        assert_eq!(store.list_with_root(&path, Some(root)).unwrap().len(), 2);
        let c = add(Some(root), "C");
        assert!(store.list(&path).unwrap().is_empty());
        let reopened = FileAnnotationStore::new(root.join("app"))
            .list_with_root(&path, Some(root))
            .unwrap();
        for item in [a, b, c] {
            assert!(reopened.contains(&item));
        }
    }

    #[test]
    fn oversized_merge_preserves_last_readable_notes() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("a.md");
        fs::write(&path, "# A").unwrap();
        let store = FileAnnotationStore::new(tmp.path().join("app"));
        let old = store
            .create(
                &path,
                sample_anchor("A", 1, None),
                HighlightColor::Blue,
                "old".into(),
            )
            .unwrap();
        let incoming: Vec<_> = (0..140)
            .map(|n| Annotation {
                id: format!("note-{n}"),
                note: "记".repeat(MAX_NOTE_CHARS),
                ..old.clone()
            })
            .collect();
        assert!(matches!(
            store.merge_annotations_with_root(&path, None, &incoming),
            Err(CoreError::FileTooLarge { .. })
        ));
        assert_eq!(store.list(&path).unwrap(), vec![old]);

        // An oversized file created by an older version remains exportable.
        let (_, sidecar, relative) = FileAnnotationStore::portable_sidecar_for(&path, tmp.path())
            .unwrap()
            .unwrap();
        fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        let body = serde_json::to_vec(&DocumentAnnotations {
            version: ANNOTATION_SCHEMA_VERSION,
            doc_path: relative,
            annotations: incoming,
        })
        .unwrap();
        assert!(body.len() > MAX_SIDECAR_BYTES);
        fs::write(&sidecar, &body).unwrap();
        let notes = store.list_with_root(&path, Some(tmp.path())).unwrap();
        assert_eq!(notes.len(), 141);
        assert!(
            export_annotations_markdown("A", "a.md", &notes).contains(&"记".repeat(MAX_NOTE_CHARS))
        );
        assert!(store
            .delete_with_root(&path, Some(tmp.path()), "note-1")
            .is_err());
        assert_eq!(fs::read(sidecar).unwrap(), body);
    }

    #[test]
    fn recycling_restores_only_matching_document_and_rolls_back_on_failure() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let path = root.join("a.md");
        let bin = root.join("simulated-bin");
        fs::write(&path, "# A").unwrap();
        let store = FileAnnotationStore::new(root.join("app"));
        let p = store
            .create_with_root(
                &path,
                Some(root),
                sample_anchor("p", 1, None),
                HighlightColor::Blue,
                "p".into(),
            )
            .unwrap();
        let a = store
            .create(
                &path,
                sample_anchor("a", 2, None),
                HighlightColor::Yellow,
                "a".into(),
            )
            .unwrap();
        assert!(store
            .trash_with_archive(&path, Some(root), |_| Err("cancelled".into()))
            .is_err());
        assert_eq!(
            store.list_with_root(&path, Some(root)).unwrap(),
            vec![p.clone(), a.clone()]
        );
        store
            .trash_with_archive(&path, Some(root), |f| {
                fs::rename(f, &bin).map_err(|e| e.to_string())
            })
            .unwrap();
        fs::write(&path, "# B").unwrap();
        assert!(store.list_with_root(&path, Some(root)).unwrap().is_empty());
        fs::remove_file(&path).unwrap();
        fs::rename(&bin, &path).unwrap();
        let reopened = FileAnnotationStore::new(root.join("app"));
        assert_eq!(
            reopened.list_with_root(&path, Some(root)).unwrap(),
            vec![p, a]
        );
    }

    #[test]
    fn portable_annotations_crud_cow_seed_delete_rename_and_merge() {
        let temp = TempDir::new().unwrap();
        let app_dir = temp.path().join("app-ann");
        let root = temp.path().join("vault");
        fs::create_dir_all(&root).unwrap();
        let doc = root.join("chapter.md");
        let renamed = root.join("chapter-v2.md");
        fs::write(&doc, "# Chapter\nHello portable notes.\n").unwrap();

        let store = FileAnnotationStore::new(app_dir);

        // Seed an annotation in app-data mode first.
        let seeded = store
            .create_with_root(
                &doc,
                None,
                sample_anchor("seeded quote", 2, Some("Chapter")),
                HighlightColor::Yellow,
                "from app data".to_string(),
            )
            .unwrap();

        // Reading in portable mode falls back to app-data seed without creating `.reed` on read.
        let read_portable = store.list_with_root(&doc, Some(&root)).unwrap();
        assert_eq!(read_portable.len(), 1);
        assert_eq!(read_portable[0].id, seeded.id);
        assert!(!root.join(PORTABLE_REED_DIR).exists());

        // Creating in portable mode copy-on-writes the seed into `.reed/annotations/`.
        let added = store
            .create_with_root(
                &doc,
                Some(&root),
                sample_anchor("portable quote", 2, Some("Chapter")),
                HighlightColor::Blue,
                "in reed dir".to_string(),
            )
            .unwrap();
        let ann_dir = root
            .join(PORTABLE_REED_DIR)
            .join(PORTABLE_ANNOTATIONS_SUBDIR);
        assert!(ann_dir.is_dir());
        assert_eq!(store.list_with_root(&doc, Some(&root)).unwrap().len(), 2);

        // Deleting the seeded annotation removes it from both portable and app-data stores (no resurrection).
        assert!(store
            .delete_with_root(&doc, Some(&root), &seeded.id)
            .unwrap());
        assert_eq!(store.list_with_root(&doc, Some(&root)).unwrap().len(), 1);
        assert!(store.list_with_root(&doc, None).unwrap().is_empty());

        // Rename migrates portable sidecar.
        fs::rename(&doc, &renamed).unwrap();
        store
            .rename_document_with_root(&doc, &renamed, Some(&root))
            .unwrap();
        let after_rename = store.list_with_root(&renamed, Some(&root)).unwrap();
        assert_eq!(after_rename.len(), 1);
        assert_eq!(after_rename[0].id, added.id);

        // A newer backup wins the primary ID, but keeps the local revision recoverable.
        let mut newer = added.clone();
        newer.note = "updated from backup".to_string();
        newer.updated_at = added.updated_at + 10;
        let fresh = Annotation {
            id: "ann-fresh-backup".to_string(),
            anchor: sample_anchor("fresh quote", 5, None),
            color: HighlightColor::Green,
            note: "new note".to_string(),
            created_at: 200,
            updated_at: 200,
        };
        let merged = store
            .merge_annotations_with_root(&renamed, Some(&root), &[newer, fresh])
            .unwrap();
        assert_eq!(merged, 2);
        let listed = store.list_with_root(&renamed, Some(&root)).unwrap();
        assert_eq!(listed.len(), 3);
        assert!(listed
            .iter()
            .any(|a| a.id == added.id && a.note == "updated from backup"));
        assert!(listed
            .iter()
            .any(|a| a.id.starts_with("conflict-") && a.note == added.note));

        // Portable sidecar listing returns the document annotations.
        let all_portable = FileAnnotationStore::list_all_portable_sidecars(&root).unwrap();
        assert_eq!(all_portable.len(), 1);
        assert_eq!(all_portable[0].1.annotations.len(), 3);

        // Delete remaining removes portable sidecar cleanly.
        assert!(store
            .remove_document_with_root(&renamed, Some(&root))
            .unwrap());
        assert!(store
            .list_with_root(&renamed, Some(&root))
            .unwrap()
            .is_empty());

        // Symlinked `.reed` dir must be rejected when creating portable dir.
        #[cfg(unix)]
        {
            let other = temp.path().join("outside-reed");
            fs::create_dir_all(&other).unwrap();
            let symlink_root = temp.path().join("sym-vault");
            fs::create_dir_all(&symlink_root).unwrap();
            std::os::unix::fs::symlink(&other, symlink_root.join(PORTABLE_REED_DIR)).unwrap();
            assert!(FileAnnotationStore::validate_portable_annotations_dir(&symlink_root).is_err());
        }
    }

    #[test]
    fn portable_delete_does_not_resurrect_app_shadow_and_export_handles_pdf_and_overflow() {
        let temp = TempDir::new().unwrap();
        let store = FileAnnotationStore::new(temp.path().join("app-ann"));
        let root = temp.path().join("vault");
        fs::create_dir_all(&root).unwrap();
        let doc = root.join("doc.md");
        fs::write(&doc, "# Doc").unwrap();

        // Seed app-data annotation A, then create portable annotation B (removes app shadow).
        let a = store
            .create_with_root(
                &doc,
                None,
                sample_anchor("shadow A", 1, None),
                HighlightColor::Yellow,
                "from app".to_string(),
            )
            .unwrap();
        let b = store
            .create_with_root(
                &doc,
                Some(&root),
                sample_anchor("portable B", 2, None),
                HighlightColor::Blue,
                "from portable".to_string(),
            )
            .unwrap();
        assert!(store.list_with_root(&doc, None).unwrap().is_empty());

        // A later independent AppData note must survive deleting both original notes.
        let app_c = store
            .create_with_root(
                &doc,
                None,
                sample_anchor("divergent C", 3, None),
                HighlightColor::Green,
                "shadow".to_string(),
            )
            .unwrap();
        assert!(store.delete_with_root(&doc, Some(&root), &a.id).unwrap());
        assert!(store.delete_with_root(&doc, Some(&root), &b.id).unwrap());
        assert_eq!(
            store.list_with_root(&doc, Some(&root)).unwrap(),
            vec![app_c.clone()]
        );
        assert!(store.list_with_root(&doc, None).unwrap().is_empty());
        assert!(store
            .delete_with_root(&doc, Some(&root), &app_c.id)
            .unwrap());
        assert!(store.list_with_root(&doc, Some(&root)).unwrap().is_empty());

        // Export markdown: Markdown heading `pdf-page-intro` must not be mislabeled as PDF page;
        // usize::MAX section_index must saturate instead of panicking.
        let md_ann = Annotation {
            id: "ann-md-1".to_string(),
            anchor: AnnotationAnchor {
                section_id: None,
                exact: "line text".to_string(),
                prefix: String::new(),
                suffix: String::new(),
                source_line: 42,
                section_index: Some(usize::MAX),
                heading_id: Some("pdf-page-intro".to_string()),
                heading_title: Some("pdf-page-intro".to_string()),
            },
            color: HighlightColor::Yellow,
            note: String::new(),
            created_at: 1,
            updated_at: 1,
        };
        let exported_md = export_annotations_markdown("Doc", "C:/vault/doc.md", &[md_ann]);
        assert!(exported_md.contains("第 42 行"));
        assert!(!exported_md.contains("第 42 页"));

        let pdf_ann = Annotation {
            id: "ann-pdf-1".to_string(),
            anchor: AnnotationAnchor {
                section_id: None,
                exact: "pdf quote".to_string(),
                prefix: String::new(),
                suffix: String::new(),
                source_line: 0,
                section_index: Some(4),
                heading_id: None,
                heading_title: None,
            },
            color: HighlightColor::Blue,
            note: "note".to_string(),
            created_at: 1,
            updated_at: 1,
        };
        let exported_pdf = export_annotations_markdown("Paper", "C:/vault/paper.pdf", &[pdf_ann]);
        assert!(exported_pdf.contains("第 5 页"));

        // Duplicate incoming ids with ascending updated_at count as 1 unique merged annotation.
        let dup1 = Annotation {
            id: "ann-dup".to_string(),
            anchor: sample_anchor("dup text", 1, None),
            color: HighlightColor::Yellow,
            note: "v1".to_string(),
            created_at: 10,
            updated_at: 10,
        };
        let dup2 = Annotation {
            id: "ann-dup".to_string(),
            anchor: sample_anchor("dup text", 1, None),
            color: HighlightColor::Yellow,
            note: "v2".to_string(),
            created_at: 10,
            updated_at: 20,
        };
        let bad_ctrl = Annotation {
            id: "ann\0bad".to_string(),
            anchor: sample_anchor("ctrl", 1, None),
            color: HighlightColor::Pink,
            note: "nope".to_string(),
            created_at: 10,
            updated_at: 20,
        };
        let count = store
            .merge_annotations_with_root(&doc, Some(&root), &[dup1, dup2, bad_ctrl])
            .unwrap();
        assert_eq!(count, 2);
        let notes = store.list_with_root(&doc, Some(&root)).unwrap();
        assert!(notes.iter().any(|a| a.id == "ann-dup" && a.note == "v2"));
        assert!(notes
            .iter()
            .any(|a| a.id.starts_with("conflict-") && a.note == "v1"));
        assert!(!notes.iter().any(|a| a.note == "nope"));

        // Relative export path must be rejected.
        assert!(FileAnnotationStore::write_markdown_export(Path::new("notes.md"), "# Hi").is_err());
    }

    #[test]
    fn moving_out_of_portable_root_preserves_both_stores() {
        let temp = TempDir::new().unwrap();
        let store = FileAnnotationStore::new(temp.path().join("app-ann"));
        let root = temp.path().join("ws");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let doc = root.join("note.md");
        let moved = outside.join("note.md");
        fs::write(&doc, "hello").unwrap();

        // Seed stale AppData sidecar directly.
        store
            .create_with_root(
                &doc,
                None,
                sample_anchor("stale", 1, None),
                HighlightColor::Yellow,
                "STALE_APP".to_string(),
            )
            .unwrap();
        // Seed newer authoritative portable sidecar directly (without deleting AppData shadow).
        let (p_dir, p_path, p_rel) = FileAnnotationStore::portable_sidecar_for(&doc, &root)
            .unwrap()
            .unwrap();
        let p_doc = DocumentAnnotations {
            version: ANNOTATION_SCHEMA_VERSION,
            doc_path: p_rel,
            annotations: vec![Annotation {
                id: "ann-portable".to_string(),
                anchor: sample_anchor("fresh", 1, None),
                color: HighlightColor::Green,
                note: "FRESH_PORTABLE".to_string(),
                created_at: 20,
                updated_at: 20,
            }],
        };
        FileAnnotationStore::write_file_atomic_in_portable(&p_dir, &p_path, &p_doc).unwrap();
        assert!(p_path.exists());

        store
            .rename_document_with_root(&doc, &moved, Some(&root))
            .unwrap();

        assert!(!p_path.exists(), "old portable sidecar should be removed");
        let after = store.list_with_root(&moved, None).unwrap();
        assert_eq!(after.len(), 2);
        assert!(after.iter().any(|a| a.note == "FRESH_PORTABLE"));
    }

    #[test]
    fn export_all_annotations_markdown_groups_documents_and_counts() {
        let groups = vec![
            GlobalAnnotationDocumentGroup {
                doc_path: "C:\\vault\\a.md".to_string(),
                doc_title: "Book A".to_string(),
                file_name: "a.md".to_string(),
                workspace_root: Some("C:\\vault".to_string()),
                workspace_name: Some("vault".to_string()),
                storage_source: "portable".to_string(),
                annotations: vec![Annotation {
                    id: "ann-1".to_string(),
                    anchor: sample_anchor("quiet reading", 12, Some("Intro")),
                    color: HighlightColor::Yellow,
                    note: "Nice idea".to_string(),
                    created_at: 10,
                    updated_at: 20,
                }],
            },
            GlobalAnnotationDocumentGroup {
                doc_path: "C:\\vault\\b.pdf".to_string(),
                doc_title: "Paper B".to_string(),
                file_name: "b.pdf".to_string(),
                workspace_root: None,
                workspace_name: None,
                storage_source: "app-data".to_string(),
                annotations: vec![Annotation {
                    id: "ann-2".to_string(),
                    anchor: sample_anchor("pdf quote", 4, None),
                    color: HighlightColor::Blue,
                    note: String::new(),
                    created_at: 15,
                    updated_at: 30,
                }],
            },
        ];

        let md = export_all_annotations_markdown(&groups);
        assert!(md.contains("# 全局批注汇总"));
        assert!(md.contains("文档数：2"));
        assert!(md.contains("批注总数：2"));
        assert!(md.contains("## 《Book A》"));
        assert!(md.contains("> quiet reading"));
        assert!(md.contains("Nice idea"));
        assert!(md.contains("## 《Paper B》"));
        assert!(md.contains("第 4 页"));
    }
}
