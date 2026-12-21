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
use crate::format::is_markdown_file;
use crate::workspace::{
    canonical_display_path, canonicalize_local_path, is_unc_path, normalize_display_path,
    path_compare_key,
};

pub const ANNOTATION_SCHEMA_VERSION: u32 = 1;
pub const MAX_ANNOTATIONS_PER_DOC: usize = 500;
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

/// Sidecar JSON document persisted under `<app_data_dir>/annotations/<sha256>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentAnnotations {
    pub version: u32,
    pub doc_path: String,
    #[serde(default)]
    pub annotations: Vec<Annotation>,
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

/// File-backed sidecar annotation store implementing `AnnotationStore`.
#[derive(Debug)]
pub struct FileAnnotationStore {
    dir: PathBuf,
    io_lock: Mutex<()>,
    id_seq: AtomicU64,
}

impl FileAnnotationStore {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            io_lock: Mutex::new(()),
            id_seq: AtomicU64::new(0),
        }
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

    fn read_file(
        &self,
        sidecar_path: &Path,
        doc_path: &str,
    ) -> Result<DocumentAnnotations, CoreError> {
        let raw = match fs::read_to_string(sidecar_path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(DocumentAnnotations {
                    version: ANNOTATION_SCHEMA_VERSION,
                    doc_path: doc_path.to_string(),
                    annotations: Vec::new(),
                });
            }
            Err(err) => return Err(CoreError::Io(err)),
        };
        serde_json::from_str::<DocumentAnnotations>(&raw).map_err(CoreError::Serialization)
    }

    /// Atomically write exported Markdown notes to an existing local directory.
    /// Rejects UNC paths, symlink ancestors/leaves, directories, reserved Windows names,
    /// and non-Markdown file extensions without calling `create_dir_all`.
    pub fn write_markdown_export(dest: &Path, markdown: &str) -> Result<(), CoreError> {
        if is_unc_path(dest) {
            return Err(CoreError::OutOfScope(normalize_display_path(dest)));
        }
        if dest
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(CoreError::OutOfScope(normalize_display_path(dest)));
        }

        let file_name_os = dest
            .file_name()
            .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(dest)))?;
        let file_name = file_name_os
            .to_str()
            .ok_or_else(|| CoreError::InvalidPath("Export file name is not valid UTF-8".to_string()))?;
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
                    if meta.file_type().is_symlink() {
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
            return Err(CoreError::InvalidPath(normalize_display_path(&canon_parent)));
        }

        let safe_dest = canon_parent.join(file_name);
        if let Ok(meta) = fs::symlink_metadata(&safe_dest) {
            if meta.file_type().is_symlink() || meta.is_dir() {
                return Err(CoreError::InvalidPath(
                    "Refusing to overwrite a symbolic link or directory".to_string(),
                ));
            }
        }

        let mut tmp = NamedTempFile::new_in(&canon_parent)?;
        tmp.write_all(markdown.as_bytes())?;
        tmp.as_file().sync_all()?;

        // Final check right before atomic replace to narrow TOCTOU window.
        if let Ok(meta) = fs::symlink_metadata(&safe_dest) {
            if meta.file_type().is_symlink() || meta.is_dir() {
                return Err(CoreError::InvalidPath(
                    "Refusing to overwrite a symbolic link or directory".to_string(),
                ));
            }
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
        fs::create_dir_all(&self.dir)?;
        let json = serde_json::to_string_pretty(payload)?;
        let mut tmp = NamedTempFile::new_in(&self.dir)?;
        tmp.write_all(json.as_bytes())?;
        tmp.as_file().sync_all()?;
        tmp.persist(sidecar_path)
            .map_err(|err| CoreError::Io(err.error))?;
        Ok(())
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
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let normalized = Self::normalized_doc_path(doc_path);
        let sidecar = self.sidecar_path_for_normalized(&normalized);
        if !sidecar.exists() {
            return Ok(Vec::new());
        }
        let mut doc = self.read_file(&sidecar, &normalized)?;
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
        let exact_trimmed = anchor.exact.trim();
        if exact_trimmed.is_empty() {
            return Err(CoreError::Render("批注高亮文本不能为空。".to_string()));
        }

        let sanitized_anchor = AnnotationAnchor {
            exact: truncate_chars(exact_trimmed, MAX_EXACT_CHARS),
            prefix: truncate_tail_chars(&anchor.prefix, MAX_CONTEXT_CHARS),
            suffix: truncate_chars(&anchor.suffix, MAX_CONTEXT_CHARS),
            source_line: anchor.source_line,
            section_index: anchor.section_index,
            heading_id: anchor
                .heading_id
                .map(|s| truncate_chars(s.trim(), MAX_HEADING_CHARS))
                .filter(|s| !s.is_empty()),
            heading_title: anchor
                .heading_title
                .map(|s| truncate_chars(s.trim(), MAX_HEADING_CHARS))
                .filter(|s| !s.is_empty()),
        };
        let sanitized_note = truncate_chars(note.trim(), MAX_NOTE_CHARS);

        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let normalized = Self::normalized_doc_path(doc_path);
        let sidecar = self.sidecar_path_for_normalized(&normalized);
        let mut doc = self.read_file(&sidecar, &normalized)?;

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
            if !doc.annotations.iter().any(|existing| existing.id == candidate) {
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
        doc.doc_path = normalized;
        doc.annotations.push(annotation.clone());
        Self::sort_annotations(&mut doc.annotations);
        self.write_file_atomic(&sidecar, &doc)?;

        Ok(annotation)
    }

    pub fn update(
        &self,
        doc_path: &Path,
        id: &str,
        color: Option<HighlightColor>,
        note: Option<String>,
    ) -> Result<Annotation, CoreError> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let normalized = Self::normalized_doc_path(doc_path);
        let sidecar = self.sidecar_path_for_normalized(&normalized);
        if !sidecar.exists() {
            return Err(CoreError::NotFound(format!("未找到批注: {id}")));
        }
        let mut doc = self.read_file(&sidecar, &normalized)?;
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
        doc.doc_path = normalized;
        Self::sort_annotations(&mut doc.annotations);
        self.write_file_atomic(&sidecar, &doc)?;
        Ok(updated)
    }

    pub fn delete(&self, doc_path: &Path, id: &str) -> Result<bool, CoreError> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let normalized = Self::normalized_doc_path(doc_path);
        let sidecar = self.sidecar_path_for_normalized(&normalized);
        if !sidecar.exists() {
            return Ok(false);
        }
        let mut doc = self.read_file(&sidecar, &normalized)?;
        let before = doc.annotations.len();
        doc.annotations.retain(|item| item.id != id);
        if doc.annotations.len() == before {
            return Ok(false);
        }
        if doc.annotations.is_empty() {
            remove_file_ignore_not_found(&sidecar)?;
        } else {
            doc.version = ANNOTATION_SCHEMA_VERSION;
            doc.doc_path = normalized;
            self.write_file_atomic(&sidecar, &doc)?;
        }
        Ok(true)
    }

    /// Delete the sidecar annotation file for a document (e.g. when trashed).
    pub fn remove_document(&self, doc_path: &Path) -> Result<bool, CoreError> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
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
        Ok(removed)
    }

    /// Migrate sidecar annotations when a document is renamed on disk.
    /// Replaces destination sidecar rather than merging stale orphaned notes from previously deleted files.
    pub fn rename_document(&self, old_path: &Path, new_path: &Path) -> Result<(), CoreError> {
        let _guard = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let old_norm = Self::normalized_doc_path(old_path);
        let new_norm = Self::normalized_doc_path(new_path);
        let mut old_sidecar = self.sidecar_path_for_normalized(&old_norm);
        let new_sidecar = self.sidecar_path_for_normalized(&new_norm);

        if !old_sidecar.exists() {
            let raw_old_norm = normalize_display_path(old_path);
            let raw_old_sidecar = self.sidecar_path_for_normalized(&raw_old_norm);
            if raw_old_sidecar.exists() {
                old_sidecar = raw_old_sidecar;
            } else {
                // Remove any orphaned destination sidecar so previously deleted notes cannot resurrect.
                remove_file_ignore_not_found(&new_sidecar)?;
                return Ok(());
            }
        }

        let mut old_doc = self.read_file(&old_sidecar, &old_norm)?;
        old_doc.version = ANNOTATION_SCHEMA_VERSION;
        old_doc.doc_path = new_norm;
        Self::sort_annotations(&mut old_doc.annotations);
        self.write_file_atomic(&new_sidecar, &old_doc)?;

        if old_sidecar != new_sidecar {
            remove_file_ignore_not_found(&old_sidecar)?;
        }
        Ok(())
    }
}

impl AnnotationStore for FileAnnotationStore {
    fn list_for_file(&self, path: &Path) -> Result<Vec<AnnotationAnchor>, CoreError> {
        Ok(self
            .list(path)?
            .into_iter()
            .map(|ann| ann.anchor)
            .collect())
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
    if let Some(rest) = upper.strip_prefix("COM").or_else(|| upper.strip_prefix("LPT")) {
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
    let stem = file_name.split_once('.').map(|(s, _)| s).unwrap_or(file_name);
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
        if let Some(sec_idx) = ann.anchor.section_index {
            meta_parts.push(format!("第 {} 节/章", sec_idx + 1));
        }
        if ann.anchor.source_line > 0 {
            meta_parts.push(format!("第 {} 行", ann.anchor.source_line));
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
        assert!(store.rename_document(&doc, &temp.path().join("moved.md")).is_err());
        assert!(sidecar.exists());

        // Tail truncation preserves trailing characters closest to exact match.
        let doc2 = temp.path().join("long-prefix.md");
        fs::write(&doc2, "body").unwrap();
        let long_prefix = format!("{}{}", "A".repeat(200), "TAIL_CONTEXT");
        let created = store
            .create(
                &doc2,
                AnnotationAnchor {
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

        // Case-only rename must keep the sidecar intact.
        let upper_doc = temp.path().join("NEW.md");
        store.rename_document(&new_doc, &upper_doc).unwrap();
        assert_eq!(store.list(&new_doc).unwrap().len(), 1);

        assert!(store.remove_document(&new_doc).unwrap());
        assert!(store.list(&new_doc).unwrap().is_empty());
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
}
