use std::cmp::Ordering;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::cbz::parse_cbz_from_file;
use crate::dialect::MarkdownDialect;
use crate::docx::parse_docx_from_file;
use crate::epub::parse_epub_from_file;
use crate::error::CoreError;
use crate::format::{is_supported_document_file, DocumentFormat};
use crate::html::parse_html_bytes_with_scope;
use crate::markdown::{parse_markdown_with_scope, RenderedDocument};
use crate::mobi::parse_mobi_from_file;
use crate::pdf::parse_pdf_metadata_from_file;
use crate::plaintext::parse_plain_text_at_position;
use crate::pptx::parse_pptx_from_file;
use crate::tabular::parse_tabular_bytes;
use crate::xlsx::parse_xlsx_from_file;

pub const MAX_SCAN_DEPTH: usize = 12;
pub const MAX_SCAN_FILES: usize = 5_000;
pub const MAX_SCAN_ENTRIES: usize = 50_000;
pub const MAX_DOCUMENT_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_ASSET_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_EXPORT_MEDIA_BYTES: usize = 20 * 1024 * 1024;
pub const ASSET_PROTOCOL_SCHEME: &str = "mdasset";

/// Configurable limits for workspace directory scanning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanLimits {
    pub max_depth: usize,
    pub max_files: usize,
    pub max_entries: usize,
}

impl Default for ScanLimits {
    fn default() -> Self {
        Self {
            max_depth: MAX_SCAN_DEPTH,
            max_files: MAX_SCAN_FILES,
            max_entries: MAX_SCAN_ENTRIES,
        }
    }
}

const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "__pycache__",
];

/// Whether the user opened a single Markdown file or a folder workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkspaceKind {
    SingleFile,
    Folder,
}

/// Tree node representing a folder or supported document file inside the workspace sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceNode {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<DocumentFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<u64>,
    pub children: Vec<WorkspaceNode>,
}

fn scan_time_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Snapshot of an opened file or folder returned to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    pub kind: WorkspaceKind,
    pub root_path: String,
    pub display_name: String,
    pub tree: Vec<WorkspaceNode>,
    pub file_count: usize,
    pub truncated: bool,
    pub initial_file: Option<String>,
    #[serde(default)]
    pub scanned_at: u64,
}

/// Authoritative filesystem boundary for the currently opened workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceScope {
    SingleFile { file: PathBuf, asset_root: PathBuf },
    Folder { root: PathBuf },
}

impl WorkspaceScope {
    pub fn from_snapshot(snapshot: &WorkspaceSnapshot) -> Result<Self, CoreError> {
        let root = canonical_display_path(Path::new(&snapshot.root_path));
        match snapshot.kind {
            WorkspaceKind::SingleFile => {
                let asset_root = root
                    .parent()
                    .map(Path::to_path_buf)
                    .ok_or_else(|| CoreError::InvalidPath(snapshot.root_path.clone()))?;
                Ok(Self::SingleFile {
                    file: root,
                    asset_root,
                })
            }
            WorkspaceKind::Folder => Ok(Self::Folder { root }),
        }
    }

    pub fn from_single_file(file_path: &Path) -> Result<Self, CoreError> {
        let canonical = canonical_display_path(file_path);
        let asset_root = canonical
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(&canonical)))?;
        Ok(Self::SingleFile {
            file: canonical,
            asset_root,
        })
    }

    pub fn asset_root(&self) -> &Path {
        match self {
            Self::SingleFile { asset_root, .. } => asset_root,
            Self::Folder { root } => root,
        }
    }

    pub fn allows_document(&self, canonical_path: &Path) -> bool {
        match self {
            Self::SingleFile { file, .. } => paths_equal(canonical_path, file),
            Self::Folder { root } => {
                path_is_within(canonical_path, root)
                    && !path_has_ignored_dir_relative_to(canonical_path, root)
            }
        }
    }

    pub fn allows_markdown(&self, canonical_path: &Path) -> bool {
        self.allows_document(canonical_path)
    }

    pub fn allows_asset(&self, canonical_path: &Path) -> bool {
        path_is_within(canonical_path, self.asset_root())
            && !path_has_ignored_dir_relative_to(canonical_path, self.asset_root())
    }
}

/// Outcome of inspecting a Markdown image URL against the workspace asset boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageRewrite {
    Keep,
    Rewritten(String),
    Blocked,
}

/// Binary payload and MIME type served by the restricted local asset protocol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedAsset {
    pub bytes: Vec<u8>,
    pub mime_type: &'static str,
}

fn is_verbatim_disk_prefix(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() >= 7
        && raw.starts_with(r"\\?\")
        && bytes[4].is_ascii_alphabetic()
        && bytes[5] == b':'
        && matches!(bytes[6], b'\\' | b'/')
}

/// Return true when `path` is a Windows UNC/network share or device namespace path.
pub fn is_unc_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if let Some(Component::Prefix(prefix)) = path.components().next() {
            if matches!(
                prefix.kind(),
                Prefix::UNC(_, _)
                    | Prefix::VerbatimUNC(_, _)
                    | Prefix::DeviceNS(_)
                    | Prefix::Verbatim(_)
            ) {
                return true;
            }
        }
    }

    let raw = path.to_string_lossy();
    let lower = raw.to_ascii_lowercase();
    lower.starts_with(r"\\?\unc\")
        || lower.starts_with(r"\\.\")
        || ((raw.starts_with(r"\\") || raw.starts_with("//")) && !is_verbatim_disk_prefix(&raw))
}

/// Normalize a filesystem path for display and cross-session matching (strips Windows `\\?\` prefix).
pub fn normalize_display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    {
        if raw
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case(r"\\?\unc\"))
        {
            return format!(r"\\{}", &raw[8..]);
        }
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            return stripped.to_string();
        }
    }
    raw.into_owned()
}

/// Canonicalize a path when possible and strip verbatim prefixes.
/// Do NOT use this as the sole security check — prefer `canonicalize_local_path`.
pub fn canonical_display_path(path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    PathBuf::from(normalize_display_path(&canonical))
}

/// Fail-closed canonicalization for local paths: rejects UNC/device paths both before and after
/// resolving symlinks, and propagates filesystem errors instead of falling back to the raw input.
pub fn canonicalize_local_path(path: &Path) -> Result<PathBuf, CoreError> {
    if is_unc_path(path) {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    let resolved = match fs::canonicalize(path) {
        Ok(p) => PathBuf::from(normalize_display_path(&p)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(CoreError::NotFound(normalize_display_path(path)));
        }
        Err(err) => return Err(CoreError::Io(err)),
    };
    if is_unc_path(&resolved) {
        return Err(CoreError::OutOfScope(normalize_display_path(&resolved)));
    }
    Ok(resolved)
}

/// Return the strict MIME type for supported local image extensions.
pub fn image_mime_for_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    match ext.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}

/// Open either a single Markdown file or a folder tree using default `ScanLimits`.
pub fn open_target(path: &Path) -> Result<WorkspaceSnapshot, CoreError> {
    open_target_with_limits(path, ScanLimits::default())
}

/// Open a file or folder tree with an explicit maximum scanned Markdown file count.
pub fn open_target_with_limit(
    path: &Path,
    max_files: usize,
) -> Result<WorkspaceSnapshot, CoreError> {
    open_target_with_limits(
        path,
        ScanLimits {
            max_files,
            ..ScanLimits::default()
        },
    )
}

fn same_file_handle(left: &fs::File, right: &fs::File) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (left.metadata(), right.metadata()) {
            (Ok(left), Ok(right)) => left.dev() == right.dev() && left.ino() == right.ino(),
            _ => false,
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut left_info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
        let mut right_info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
        let left_ok = unsafe { GetFileInformationByHandle(left.as_raw_handle(), &mut left_info) };
        let right_ok =
            unsafe { GetFileInformationByHandle(right.as_raw_handle(), &mut right_info) };
        left_ok != 0
            && right_ok != 0
            && left_info.dwVolumeSerialNumber == right_info.dwVolumeSerialNumber
            && left_info.nFileIndexHigh == right_info.nFileIndexHigh
            && left_info.nFileIndexLow == right_info.nFileIndexLow
    }
    #[cfg(not(any(unix, windows)))]
    {
        match (left.metadata(), right.metadata()) {
            (Ok(left), Ok(right)) => {
                left.len() == right.len()
                    && left.modified().ok() == right.modified().ok()
                    && left.created().ok() == right.created().ok()
            }
            _ => false,
        }
    }
}

/// Open a path only if the resulting handle still resolves to the same canonical path.
/// Callers must perform their scope decision against `path`'s canonical form before parsing.
pub(crate) fn open_verified_canonical_file(path: &Path) -> Result<fs::File, CoreError> {
    if is_unc_path(path) {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    let expected = canonicalize_local_path(path)?;
    if is_unc_path(&expected) || !paths_equal(&expected, path) {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    let before = fs::symlink_metadata(path)?;
    if is_reparse_or_symlink(&before) || !before.is_file() {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }

    let file = fs::File::open(path)?;
    let after = fs::symlink_metadata(path)?;
    let resolved_after = canonicalize_local_path(path)?;
    let path_file = fs::File::open(&resolved_after)?;
    if is_reparse_or_symlink(&after)
        || !after.is_file()
        || !paths_equal(&resolved_after, &expected)
        || !same_file_handle(&file, &path_file)
        || !file.metadata()?.is_file()
    {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    Ok(file)
}

/// Read a canonical local file through a verified handle with a strict byte limit.
/// Callers that enforce a workspace boundary must authorize the canonical path first.
pub fn read_file_bounded(path: &Path, limit_bytes: u64) -> Result<Vec<u8>, CoreError> {
    let file = open_verified_canonical_file(path)?;
    read_file_bounded_from_file(file, path, limit_bytes)
}

pub(crate) fn read_file_bounded_from_file(
    mut file: fs::File,
    path: &Path,
    limit_bytes: u64,
) -> Result<Vec<u8>, CoreError> {
    let opened = file.metadata()?;
    if !opened.is_file() {
        return Err(CoreError::InvalidPath(normalize_display_path(path)));
    }
    let size_bytes = opened.len();
    if size_bytes > limit_bytes {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(path),
            size_bytes,
            limit_bytes,
        });
    }
    let mut bytes = Vec::with_capacity((size_bytes as usize).min(1024 * 1024));
    (&mut file)
        .take(limit_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    let after_metadata = file.metadata()?;
    if opened.len() != after_metadata.len()
        || opened.modified().ok() != after_metadata.modified().ok()
    {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    if bytes.len() as u64 > limit_bytes {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(path),
            size_bytes: bytes.len() as u64,
            limit_bytes,
        });
    }
    Ok(bytes)
}

/// Open a file or folder tree with explicit depth, file, and entry scan limits.
pub fn open_target_with_limits(
    path: &Path,
    limits: ScanLimits,
) -> Result<WorkspaceSnapshot, CoreError> {
    if is_unc_path(path) {
        return Err(CoreError::OutOfScope(format!(
            "Network (UNC) or device paths are not supported: {}",
            normalize_display_path(path)
        )));
    }
    let sym_meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(CoreError::NotFound(normalize_display_path(path)));
        }
        Err(err) => return Err(CoreError::Io(err)),
    };
    if is_reparse_or_symlink(&sym_meta) {
        return Err(CoreError::OutOfScope(format!(
            "Symlinks are not allowed as workspace targets: {}",
            normalize_display_path(path)
        )));
    }

    let resolved = canonical_display_path(path);
    if is_unc_path(&resolved) {
        return Err(CoreError::OutOfScope(format!(
            "Network (UNC) or device paths are not supported: {}",
            normalize_display_path(&resolved)
        )));
    }
    let root_path = normalize_display_path(&resolved);
    let display_name = resolved
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root_path.clone());

    if resolved.is_file() {
        let Some(format) = DocumentFormat::from_path(&resolved) else {
            return Err(CoreError::InvalidPath(format!(
                "Unsupported file type (expected .md / .mdx / .txt / .log / .csv / .tsv / .html / .htm / .docx / .xlsx / .pptx / .epub / .mobi / .azw3 / .pdf / .cbz): {root_path}"
            )));
        };

        let node = WorkspaceNode {
            name: display_name.clone(),
            path: root_path.clone(),
            is_dir: false,
            format: Some(format),
            modified_at: file_modified_unix_secs(&resolved),
            children: Vec::new(),
        };

        return Ok(WorkspaceSnapshot {
            kind: WorkspaceKind::SingleFile,
            root_path: root_path.clone(),
            display_name,
            tree: vec![node],
            file_count: 1,
            truncated: false,
            initial_file: Some(root_path),
            scanned_at: scan_time_ms(),
        });
    }

    if !resolved.is_dir() {
        return Err(CoreError::InvalidPath(root_path));
    }

    let mut remaining_files = limits.max_files;
    let mut remaining_entries = limits.max_entries;
    let mut truncated = false;
    let (tree, file_count) = scan_directory_with_limits(
        &resolved,
        0,
        limits.max_depth,
        &mut remaining_files,
        &mut remaining_entries,
        &mut truncated,
    )?;
    let initial_file = first_file_in_tree(&tree).map(str::to_string);

    Ok(WorkspaceSnapshot {
        kind: WorkspaceKind::Folder,
        scanned_at: scan_time_ms(),
        root_path,
        display_name,
        tree,
        file_count,
        truncated,
        initial_file,
    })
}

/// Read a supported document file constrained to `scope` and default format byte limits.
pub fn read_document_in_scope(
    path: &Path,
    scope: &WorkspaceScope,
    dialect: &MarkdownDialect,
) -> Result<RenderedDocument, CoreError> {
    read_document_in_scope_at_section(path, None, scope, dialect)
}

/// Read a supported document file at an optional section index constrained to `scope`.
pub fn read_document_in_scope_at_section(
    path: &Path,
    section_index: Option<usize>,
    scope: &WorkspaceScope,
    dialect: &MarkdownDialect,
) -> Result<RenderedDocument, CoreError> {
    read_document_in_scope_internal(path, section_index, scope, dialect, None, None)
}

/// Restore a saved location. Explicit jumps always use the section-only entry point.
pub fn read_document_in_scope_at_position(
    path: &Path,
    position: Option<&crate::ReadingPosition>,
    scope: &WorkspaceScope,
    dialect: &MarkdownDialect,
) -> Result<RenderedDocument, CoreError> {
    // Live refresh positions arrive directly from the WebView and may not
    // have passed through the state store yet. Apply the same bounds before
    // using quotes as search keys in a potentially large document.
    let clean = position
        .cloned()
        .map(crate::state::sanitize_reading_position);
    let position = clean.as_ref();
    read_document_in_scope_internal(
        path,
        position.and_then(|p| p.section_index),
        scope,
        dialect,
        None,
        position,
    )
}

/// Read a supported document file constrained to `scope` and an explicit byte limit.
pub fn read_document_in_scope_with_limit(
    path: &Path,
    scope: &WorkspaceScope,
    dialect: &MarkdownDialect,
    max_bytes: u64,
) -> Result<RenderedDocument, CoreError> {
    read_document_in_scope_internal(path, None, scope, dialect, Some(max_bytes), None)
}

fn read_document_in_scope_internal(
    path: &Path,
    section_index: Option<usize>,
    scope: &WorkspaceScope,
    dialect: &MarkdownDialect,
    explicit_max_bytes: Option<u64>,
    position: Option<&crate::ReadingPosition>,
) -> Result<RenderedDocument, CoreError> {
    if is_unc_path(path) {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    if let Some(rel) = strip_prefix_components(path, scope.asset_root()) {
        reject_symlink_components_under(scope.asset_root(), &rel)?;
    }
    let sym_meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(CoreError::NotFound(normalize_display_path(path)));
        }
        Err(err) => return Err(CoreError::Io(err)),
    };
    if is_reparse_or_symlink(&sym_meta) {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }

    let resolved = fs::canonicalize(path)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .map_err(CoreError::Io)?;
    if is_unc_path(&resolved) {
        return Err(CoreError::OutOfScope(normalize_display_path(&resolved)));
    }

    if !resolved.is_file() {
        return Err(CoreError::InvalidPath(normalize_display_path(&resolved)));
    }

    let Some(format) = DocumentFormat::from_path(&resolved) else {
        return Err(CoreError::InvalidPath(format!(
            "Unsupported file type (expected .md / .mdx / .txt / .log / .csv / .tsv / .html / .htm / .docx / .xlsx / .pptx / .epub / .mobi / .azw3 / .pdf / .cbz): {}",
            normalize_display_path(&resolved)
        )));
    };

    if !scope.allows_document(&resolved) {
        return Err(CoreError::OutOfScope(normalize_display_path(&resolved)));
    }

    let limit_bytes = explicit_max_bytes.unwrap_or_else(|| format.max_bytes());

    // Open and verify once after the scope check. Every format parser below consumes this handle;
    // a path swap after this point cannot redirect the parser to another file.
    let file = open_verified_canonical_file(&resolved)?;
    let size_bytes = file.metadata()?.len();
    if size_bytes > limit_bytes {
        return Err(CoreError::FileTooLarge {
            path: normalize_display_path(&resolved),
            size_bytes,
            limit_bytes,
        });
    }

    match format {
        DocumentFormat::Markdown => {
            let bytes = read_file_bounded_from_file(file, &resolved, limit_bytes)?;
            let content = String::from_utf8(bytes)
                .map_err(|_| CoreError::NotUtf8(normalize_display_path(&resolved)))?;
            parse_markdown_with_scope(&content, Some(&resolved), Some(scope.asset_root()), dialect)
        }
        DocumentFormat::PlainText => {
            let bytes = read_file_bounded_from_file(file, &resolved, limit_bytes)?;
            Ok(parse_plain_text_at_position(
                &bytes,
                Some(&resolved),
                section_index,
                position,
            ))
        }
        DocumentFormat::Tabular => {
            let bytes = read_file_bounded_from_file(file, &resolved, limit_bytes)?;
            Ok(parse_tabular_bytes(&bytes, Some(&resolved), section_index))
        }
        DocumentFormat::Html => {
            let bytes = read_file_bounded_from_file(file, &resolved, limit_bytes)?;
            parse_html_bytes_with_scope(&bytes, Some(&resolved), Some(scope.asset_root()))
        }
        DocumentFormat::Docx => {
            parse_docx_from_file(file, &resolved, section_index, Some(scope.asset_root()))
        }
        DocumentFormat::Xlsx => parse_xlsx_from_file(file, &resolved, section_index),
        DocumentFormat::Pptx => {
            parse_pptx_from_file(file, &resolved, section_index, Some(scope.asset_root()))
        }
        DocumentFormat::Epub => parse_epub_from_file(
            file,
            &resolved,
            section_index,
            Some(scope.asset_root()),
            position,
        ),
        DocumentFormat::Mobi => {
            parse_mobi_from_file(file, &resolved, section_index, Some(scope.asset_root()))
        }
        DocumentFormat::Pdf => {
            parse_pdf_metadata_from_file(file, &resolved, Some(scope.asset_root()))
        }
        DocumentFormat::Cbz => {
            parse_cbz_from_file(file, &resolved, section_index, Some(scope.asset_root()))
        }
    }
}

/// Read a standalone UTF-8 Markdown file (enforcing extension check, size limit, and self-scope).
pub fn read_document(
    path: &Path,
    dialect: &MarkdownDialect,
) -> Result<RenderedDocument, CoreError> {
    if is_unc_path(path) {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    let sym_meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(CoreError::NotFound(normalize_display_path(path)));
        }
        Err(err) => return Err(CoreError::Io(err)),
    };
    if is_reparse_or_symlink(&sym_meta) {
        return Err(CoreError::OutOfScope(normalize_display_path(path)));
    }
    let scope = WorkspaceScope::from_single_file(path)?;
    read_document_in_scope(path, &scope, dialect)
}

/// Outcome of inspecting a relative Markdown link against the active `WorkspaceScope`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelativeMarkdownResolution {
    InScope {
        path: PathBuf,
        fragment: Option<String>,
    },
    RequiresScopeSwitch {
        target_path: PathBuf,
        suggested_folder: PathBuf,
        fragment: Option<String>,
        single_file_mode: bool,
    },
}

/// Resolve a relative Markdown link from `base_file` strictly within `scope`.
pub fn resolve_relative_markdown(
    base_file: &Path,
    relative_href: &str,
    scope: &WorkspaceScope,
) -> Result<(PathBuf, Option<String>), CoreError> {
    match inspect_relative_markdown(base_file, relative_href, scope)? {
        RelativeMarkdownResolution::InScope { path, fragment } => Ok((path, fragment)),
        RelativeMarkdownResolution::RequiresScopeSwitch { target_path, .. } => {
            Err(CoreError::OutOfScope(normalize_display_path(&target_path)))
        }
    }
}

/// Inspect a relative Markdown link, separating in-scope reads from links that require
/// explicit user authorization to switch workspace scope (e.g. sibling files in single-file mode).
pub fn inspect_relative_markdown(
    base_file: &Path,
    relative_href: &str,
    scope: &WorkspaceScope,
) -> Result<RelativeMarkdownResolution, CoreError> {
    let trimmed = relative_href.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidPath("Empty relative link".to_string()));
    }
    if has_url_scheme(trimmed) || trimmed.starts_with("//") {
        return Err(CoreError::OutOfScope(trimmed.to_string()));
    }

    let (raw_without_hash, fragment) = match trimmed.split_once('#') {
        Some((before, frag)) => {
            let decoded_frag = percent_decode_str(frag)?;
            let frag_opt = if decoded_frag.is_empty() {
                None
            } else {
                Some(decoded_frag)
            };
            (before, frag_opt)
        }
        None => (trimmed, None),
    };

    let raw_path = raw_without_hash
        .split_once('?')
        .map(|(p, _)| p)
        .unwrap_or(raw_without_hash);

    if raw_path.is_empty() {
        return Err(CoreError::InvalidPath(trimmed.to_string()));
    }

    let decoded_rel = percent_decode_str(raw_path)?;
    if decoded_rel.starts_with('/')
        || decoded_rel.starts_with('\\')
        || is_windows_drive_path(&decoded_rel)
    {
        return Err(CoreError::OutOfScope(decoded_rel));
    }

    let rel_path = Path::new(&decoded_rel);
    if rel_path.is_absolute() {
        return Err(CoreError::OutOfScope(decoded_rel));
    }
    if !is_supported_document_file(rel_path) {
        return Err(CoreError::InvalidPath(format!(
            "Target is not a supported document file: {decoded_rel}"
        )));
    }

    if is_unc_path(base_file) {
        return Err(CoreError::OutOfScope(decoded_rel));
    }
    if fs::symlink_metadata(base_file).is_ok_and(|m| is_reparse_or_symlink(&m)) {
        return Err(CoreError::OutOfScope(normalize_display_path(base_file)));
    }
    let canonical_base = fs::canonicalize(base_file)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .map_err(|_| CoreError::NotFound(normalize_display_path(base_file)))?;

    if !scope.allows_markdown(&canonical_base) {
        return Err(CoreError::OutOfScope(normalize_display_path(
            &canonical_base,
        )));
    }

    let base_dir = canonical_base
        .parent()
        .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(&canonical_base)))?;

    // Walk `rel_path` lexically and reject symlink components before `exists()` / `canonicalize()`
    // to prevent Windows SMB/UNC dereference through symlinked directories or files.
    let mut candidate = base_dir.to_path_buf();
    for comp in rel_path.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(part) => {
                candidate.push(part);
                if fs::symlink_metadata(&candidate).is_ok_and(|m| is_reparse_or_symlink(&m)) {
                    return Err(CoreError::OutOfScope(decoded_rel));
                }
            }
            Component::ParentDir => {
                if !candidate.pop() {
                    return Err(CoreError::OutOfScope(decoded_rel));
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(CoreError::OutOfScope(decoded_rel));
            }
        }
    }
    if is_unc_path(&candidate) {
        return Err(CoreError::OutOfScope(decoded_rel));
    }
    let cand_meta = match fs::symlink_metadata(&candidate) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(CoreError::NotFound(decoded_rel));
        }
        Err(err) => return Err(CoreError::Io(err)),
    };
    if is_reparse_or_symlink(&cand_meta) {
        return Err(CoreError::OutOfScope(decoded_rel));
    }

    let resolved = fs::canonicalize(&candidate)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .map_err(CoreError::Io)?;
    if is_unc_path(&resolved) {
        return Err(CoreError::OutOfScope(decoded_rel));
    }

    if !resolved.is_file() || !is_supported_document_file(&resolved) {
        return Err(CoreError::InvalidPath(decoded_rel));
    }
    if scope.allows_markdown(&resolved) {
        return Ok(RelativeMarkdownResolution::InScope {
            path: resolved,
            fragment,
        });
    }

    let single_file_mode = matches!(scope, WorkspaceScope::SingleFile { .. });
    let suggested_folder = match scope {
        WorkspaceScope::SingleFile { asset_root, .. } if path_is_within(&resolved, asset_root) => {
            asset_root.clone()
        }
        _ => resolved
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| CoreError::InvalidPath(normalize_display_path(&resolved)))?,
    };

    Ok(RelativeMarkdownResolution::RequiresScopeSwitch {
        target_path: resolved,
        suggested_folder,
        fragment,
        single_file_mode,
    })
}

/// Inspect a Markdown image URL and rewrite valid in-scope relative images to `mdasset`.
pub fn rewrite_relative_image(doc_path: &Path, raw_url: &str, asset_root: &Path) -> ImageRewrite {
    if contains_control_or_url_ws(raw_url) {
        return ImageRewrite::Blocked;
    }
    let trimmed = raw_url.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || is_protocol_relative_or_backslash_url(trimmed)
        || is_windows_drive_path(trimmed)
    {
        return ImageRewrite::Blocked;
    }

    if has_url_scheme(trimmed) {
        if let Ok(parsed) = ammonia::Url::parse(trimmed) {
            if matches!(parsed.scheme(), "http" | "https")
                && !is_internal_protocol_url(trimmed)
                && !is_disallowed_markdown_image_protocol(trimmed)
            {
                return ImageRewrite::Keep;
            }
        }
        return ImageRewrite::Blocked;
    }

    let path_without_hash = trimmed.split('#').next().unwrap_or(trimmed);
    let path_part = path_without_hash
        .split('?')
        .next()
        .unwrap_or(path_without_hash);

    let Ok(decoded) = percent_decode_str(path_part) else {
        return ImageRewrite::Blocked;
    };

    if decoded.is_empty()
        || decoded.starts_with('/')
        || decoded.starts_with('\\')
        || is_windows_drive_path(&decoded)
    {
        return ImageRewrite::Blocked;
    }

    let rel = Path::new(&decoded);
    if rel.is_absolute() {
        return ImageRewrite::Blocked;
    }

    let Some(doc_dir) = doc_path.parent() else {
        return ImageRewrite::Blocked;
    };
    if is_unc_path(doc_dir) || is_unc_path(asset_root) {
        return ImageRewrite::Blocked;
    }

    let Ok(canonical_root) = fs::canonicalize(asset_root) else {
        return ImageRewrite::Blocked;
    };
    let canonical_root = PathBuf::from(normalize_display_path(&canonical_root));
    if is_unc_path(&canonical_root) {
        return ImageRewrite::Blocked;
    }

    let Ok(canonical_doc_dir) = fs::canonicalize(doc_dir) else {
        return ImageRewrite::Blocked;
    };
    let canonical_doc_dir = PathBuf::from(normalize_display_path(&canonical_doc_dir));
    if is_unc_path(&canonical_doc_dir) || !path_is_within(&canonical_doc_dir, &canonical_root) {
        return ImageRewrite::Blocked;
    }

    // Resolve `rel` lexically relative to `canonical_doc_dir` so `../assets/pic.png` works
    // within `asset_root` while rejecting symlinks before calling `canonicalize` (prevents UNC/SMB).
    let mut lexical_target = canonical_doc_dir.clone();
    for comp in rel.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(part) => {
                lexical_target.push(part);
                if fs::symlink_metadata(&lexical_target)
                    .is_ok_and(|meta| is_reparse_or_symlink(&meta))
                {
                    return ImageRewrite::Blocked;
                }
            }
            Component::ParentDir => {
                if !lexical_target.pop() || !path_is_within(&lexical_target, &canonical_root) {
                    return ImageRewrite::Blocked;
                }
            }
            Component::RootDir | Component::Prefix(_) => return ImageRewrite::Blocked,
        }
    }
    let Some(rel_under_root) = strip_prefix_components(&lexical_target, &canonical_root) else {
        return ImageRewrite::Blocked;
    };
    if reject_symlink_components_under(&canonical_root, &rel_under_root).is_err() {
        return ImageRewrite::Blocked;
    }

    let candidate = canonical_root.join(&rel_under_root);
    let Ok(canonical_asset) = fs::canonicalize(&candidate) else {
        return ImageRewrite::Blocked;
    };
    let canonical_asset = PathBuf::from(normalize_display_path(&canonical_asset));
    if is_unc_path(&canonical_asset) {
        return ImageRewrite::Blocked;
    }

    if !canonical_asset.is_file()
        || !path_is_within(&canonical_asset, &canonical_root)
        || path_has_ignored_dir_relative_to(&canonical_asset, &canonical_root)
        || image_mime_for_path(&canonical_asset).is_none()
    {
        return ImageRewrite::Blocked;
    }

    let Some(rel_from_root) = strip_prefix_components(&canonical_asset, &canonical_root) else {
        return ImageRewrite::Blocked;
    };

    let rel_posix = rel_from_root
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/");

    if rel_posix.is_empty() {
        return ImageRewrite::Blocked;
    }

    ImageRewrite::Rewritten(asset_url_for_relative_posix(&rel_posix))
}

/// Read an image asset requested via the `mdasset` custom protocol, enforcing scope, extension, and size limits.
pub fn read_scoped_asset(asset_root: &Path, request_path: &str) -> Result<ScopedAsset, CoreError> {
    read_scoped_asset_with_limit(asset_root, request_path, MAX_ASSET_BYTES)
}

/// Read a scoped image asset with a configurable byte limit.
pub fn read_scoped_asset_with_limit(
    asset_root: &Path,
    request_path: &str,
    max_bytes: u64,
) -> Result<ScopedAsset, CoreError> {
    let canonical_root = fs::canonicalize(asset_root)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .map_err(|_| CoreError::NotFound(normalize_display_path(asset_root)))?;
    read_scoped_asset_under_canonical_root(&canonical_root, request_path, max_bytes)
        .map(|(_, asset)| asset)
}

/// Read an image asset for the `mdasset` protocol through the full [`WorkspaceScope`].
///
/// `read_scoped_asset_with_limit` re-canonicalizes its `asset_root` argument, so a root that was
/// renamed and replaced by a junction/symlink would re-anchor the boundary to the new target.
/// This variant keeps the scope's stored canonical root authoritative: it rejects the request
/// when the stored root no longer canonicalizes to itself, then applies
/// [`WorkspaceScope::allows_asset`] to the resolved canonical asset path.
pub fn read_scoped_asset_in_scope(
    scope: &WorkspaceScope,
    request_path: &str,
) -> Result<ScopedAsset, CoreError> {
    read_scoped_asset_in_scope_with_limit(scope, request_path, MAX_ASSET_BYTES)
}

/// Scope-aware image asset read with a configurable byte limit.
pub fn read_scoped_asset_in_scope_with_limit(
    scope: &WorkspaceScope,
    request_path: &str,
    max_bytes: u64,
) -> Result<ScopedAsset, CoreError> {
    let stored_root = scope.asset_root();
    let canonical_root = fs::canonicalize(stored_root)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .map_err(|_| CoreError::NotFound(normalize_display_path(stored_root)))?;
    if is_unc_path(&canonical_root) || !paths_equal(&canonical_root, stored_root) {
        return Err(CoreError::OutOfScope(normalize_display_path(stored_root)));
    }
    let (canonical_asset, asset) =
        read_scoped_asset_under_canonical_root(&canonical_root, request_path, max_bytes)?;
    if !scope.allows_asset(&canonical_asset) {
        return Err(CoreError::OutOfScope(normalize_display_path(
            &canonical_asset,
        )));
    }
    Ok(asset)
}

/// Validate `request_path` relative to an already-canonical asset root and read the asset.
/// Returns the canonical asset path alongside the payload for callers that need it.
fn read_scoped_asset_under_canonical_root(
    canonical_root: &Path,
    request_path: &str,
    max_bytes: u64,
) -> Result<(PathBuf, ScopedAsset), CoreError> {
    let trimmed = request_path.trim_start_matches('/');
    if trimmed.is_empty() {
        return Err(CoreError::InvalidPath("Empty asset path".to_string()));
    }

    let decoded = percent_decode_str(trimmed)?;
    let rel_path = Path::new(&decoded);
    if rel_path.is_absolute()
        || decoded.starts_with('/')
        || decoded.starts_with('\\')
        || rel_path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(CoreError::OutOfScope(decoded));
    }

    reject_symlink_components_under(canonical_root, rel_path)?;

    let candidate = canonical_root.join(rel_path);
    if !candidate.exists() {
        return Err(CoreError::NotFound(normalize_display_path(&candidate)));
    }

    let canonical_asset = fs::canonicalize(&candidate)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .map_err(CoreError::Io)?;

    if !path_is_within(&canonical_asset, canonical_root)
        || path_has_ignored_dir_relative_to(&canonical_asset, canonical_root)
    {
        return Err(CoreError::OutOfScope(normalize_display_path(
            &canonical_asset,
        )));
    }

    if !canonical_asset.is_file() {
        return Err(CoreError::InvalidPath(normalize_display_path(
            &canonical_asset,
        )));
    }

    let Some(mime_type) = image_mime_for_path(&canonical_asset) else {
        return Err(CoreError::OutOfScope(format!(
            "Unsupported or disallowed asset extension: {}",
            normalize_display_path(&canonical_asset)
        )));
    };

    let bytes = read_file_bounded(&canonical_asset, max_bytes)?;
    Ok((canonical_asset, ScopedAsset { bytes, mime_type }))
}

pub fn asset_url_for_relative_posix(rel_posix: &str) -> String {
    let encoded = percent_encode_path_segments(rel_posix);
    #[cfg(any(windows, target_os = "android"))]
    {
        format!("http://{ASSET_PROTOCOL_SCHEME}.localhost/{encoded}")
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        format!("{ASSET_PROTOCOL_SCHEME}://localhost/{encoded}")
    }
}

pub fn percent_encode_path_segments(rel_posix: &str) -> String {
    rel_posix
        .split('/')
        .filter(|seg| !seg.is_empty())
        .map(percent_encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) fn percent_encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(*byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

pub fn percent_decode_str(input: &str) -> Result<String, CoreError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(CoreError::InvalidPath(format!(
                    "Incomplete percent-encoding in `{input}`"
                )));
            }
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }

    String::from_utf8(out)
        .map_err(|_| CoreError::InvalidPath(format!("Invalid UTF-8 path `{input}`")))
}

fn hex_val(byte: u8) -> Result<u8, CoreError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(CoreError::InvalidPath(
            "Invalid hex digit in percent-encoded path".to_string(),
        )),
    }
}

pub(crate) fn compute_relative_hex(file_path: &Path, asset_root: Option<&Path>) -> Option<String> {
    let root = asset_root?;
    let canonical_root = fs::canonicalize(root)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .ok()?;
    let canonical_file = fs::canonicalize(file_path)
        .map(|p| PathBuf::from(normalize_display_path(&p)))
        .ok()?;
    if !path_is_within(&canonical_file, &canonical_root) {
        return None;
    }
    let rel = strip_prefix_components(&canonical_file, &canonical_root)?;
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

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub(crate) fn hex_decode_utf8(hex: &str) -> Result<String, CoreError> {
    if !hex.len().is_multiple_of(2) {
        return Err(CoreError::InvalidPath("Invalid hex path token".to_string()));
    }
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(hex.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_val(pair[0])?;
        let lo = hex_val(pair[1])?;
        out.push((hi << 4) | lo);
    }
    String::from_utf8(out).map_err(|_| CoreError::InvalidPath("Invalid UTF-8 path".to_string()))
}

pub(crate) fn is_windows_drive_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

pub(crate) fn contains_control_or_url_ws(value: &str) -> bool {
    value.bytes().any(|b| b <= 0x1F || b == 0x7F)
}

pub(crate) fn is_protocol_relative_or_backslash_url(value: &str) -> bool {
    value.starts_with("//")
        || value.starts_with(r"\\")
        || value.starts_with(r"/\")
        || value.starts_with(r"\/")
}

fn preprocess_whatwg_url(value: &str) -> String {
    let trimmed = value.trim_matches(|ch: char| ch as u32 <= 0x20);
    if !trimmed.contains(['\t', '\r', '\n']) {
        return trimmed.to_string();
    }
    trimmed
        .chars()
        .filter(|&ch| !matches!(ch, '\t' | '\r' | '\n'))
        .collect()
}

#[cfg(windows)]
pub(crate) fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(windows))]
pub(crate) fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn dir_entry_is_reparse_or_symlink(entry: &fs::DirEntry) -> bool {
    match fs::symlink_metadata(entry.path()) {
        Ok(meta) => is_reparse_or_symlink(&meta),
        Err(_) => true,
    }
}

pub fn reject_symlink_components_under(
    canonical_root: &Path,
    rel_path: &Path,
) -> Result<(), CoreError> {
    let mut cur = canonical_root.to_path_buf();
    for comp in rel_path.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(part) => {
                cur.push(part);
                match fs::symlink_metadata(&cur) {
                    Ok(meta) => {
                        if is_reparse_or_symlink(&meta) {
                            return Err(CoreError::OutOfScope(normalize_display_path(&cur)));
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        return Err(CoreError::NotFound(normalize_display_path(&cur)));
                    }
                    Err(err) => return Err(CoreError::Io(err)),
                }
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CoreError::OutOfScope(normalize_display_path(rel_path)));
            }
        }
    }
    Ok(())
}

fn is_internal_protocol_host(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    host.eq_ignore_ascii_case("mdasset.localhost")
        || host.eq_ignore_ascii_case("bookasset.localhost")
        || host.eq_ignore_ascii_case("pdfdoc.localhost")
        || host.eq_ignore_ascii_case("tauri.localhost")
}

fn has_localhost_host_prefix(lower: &str, host: &str) -> bool {
    if !is_protocol_relative_or_backslash_url(lower) {
        return false;
    }
    let Some(rest) = lower[2..].strip_prefix(host) else {
        return false;
    };
    let rest = rest.trim_start_matches('.');
    rest.is_empty()
        || matches!(
            rest.as_bytes().first(),
            Some(b'/' | b'\\' | b'?' | b'#' | b':')
        )
}

pub(crate) fn is_internal_protocol_url(value: &str) -> bool {
    let cleaned = preprocess_whatwg_url(value);
    if let Ok(parsed) = ammonia::Url::parse(&cleaned) {
        return matches!(
            parsed.scheme(),
            "mdasset" | "bookasset" | "pdfdoc" | "tauri"
        ) || parsed.host_str().is_some_and(is_internal_protocol_host);
    }
    let lower = cleaned.to_ascii_lowercase();
    lower.starts_with("mdasset:")
        || lower.starts_with("bookasset:")
        || lower.starts_with("pdfdoc:")
        || lower.starts_with("tauri:")
        || has_localhost_host_prefix(&lower, "mdasset.localhost")
        || has_localhost_host_prefix(&lower, "bookasset.localhost")
        || has_localhost_host_prefix(&lower, "pdfdoc.localhost")
        || has_localhost_host_prefix(&lower, "tauri.localhost")
}

pub(crate) fn is_disallowed_markdown_image_protocol(raw: &str) -> bool {
    if contains_control_or_url_ws(raw) {
        return true;
    }
    let cleaned = raw.trim();
    if let Ok(parsed) = ammonia::Url::parse(cleaned) {
        return matches!(parsed.scheme(), "bookasset" | "pdfdoc" | "tauri")
            || parsed.host_str().is_some_and(|host| {
                let host = host.trim_end_matches('.');
                host.eq_ignore_ascii_case("bookasset.localhost")
                    || host.eq_ignore_ascii_case("pdfdoc.localhost")
                    || host.eq_ignore_ascii_case("tauri.localhost")
            });
    }
    let lower = cleaned.to_ascii_lowercase();
    has_url_scheme(cleaned)
        || has_localhost_host_prefix(&lower, "bookasset.localhost")
        || has_localhost_host_prefix(&lower, "pdfdoc.localhost")
        || has_localhost_host_prefix(&lower, "tauri.localhost")
}

pub(crate) fn has_url_scheme(value: &str) -> bool {
    if is_windows_drive_path(value) {
        return false;
    }
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    for ch in chars {
        if ch == ':' {
            return true;
        }
        if !(ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.')) {
            return false;
        }
    }
    false
}

/// Compare two paths component-by-component (case-insensitive on Windows).
pub fn paths_equal(a: &Path, b: &Path) -> bool {
    if a.as_os_str() == b.as_os_str() {
        return true;
    }
    let mut ca = a.components();
    let mut cb = b.components();
    loop {
        match (ca.next(), cb.next()) {
            (None, None) => return true,
            (Some(pa), Some(pb)) if components_match(pa, pb) => continue,
            _ => return false,
        }
    }
}

/// Return true if `child` is equal to or strictly inside `root` by path components.
pub fn path_is_within(child: &Path, root: &Path) -> bool {
    strip_prefix_components(child, root).is_some()
}

pub fn strip_prefix_components(path: &Path, root: &Path) -> Option<PathBuf> {
    let mut path_components = path.components();
    for root_comp in root.components() {
        let next = path_components.next()?;
        if !components_match(next, root_comp) {
            return None;
        }
    }
    let mut remainder = PathBuf::new();
    for comp in path_components {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return None;
        }
        remainder.push(comp);
    }
    Some(remainder)
}

/// Return true if any directory component of `path` relative to `root` is hidden or ignored.
pub fn path_has_ignored_dir_relative_to(path: &Path, root: &Path) -> bool {
    let check_path = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let Some(rel) = strip_prefix_components(check_path, root) else {
        return false;
    };
    for comp in rel.components() {
        if let Component::Normal(name) = comp {
            if should_ignore_dir(&name.to_string_lossy()) {
                return true;
            }
        }
    }
    false
}

fn components_match(a: Component<'_>, b: Component<'_>) -> bool {
    #[cfg(windows)]
    {
        // Shelf entries typically share an exact directory prefix. Avoid
        // allocating two folded strings per matching component.
        a.as_os_str() == b.as_os_str()
            || a.as_os_str().to_string_lossy().to_lowercase()
                == b.as_os_str().to_string_lossy().to_lowercase()
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

/// Check whether a workspace snapshot contains the given file path.
pub fn contains_file(snapshot: &WorkspaceSnapshot, target_path: &str) -> bool {
    let target_key = path_compare_key(target_path);
    tree_contains(&snapshot.tree, &target_key)
}

impl WorkspaceSnapshot {
    /// Actual file membership, including when the directory scan stopped early.
    pub fn visible_file_keys(&self) -> std::collections::HashSet<String> {
        fn walk(nodes: &[WorkspaceNode], keys: &mut std::collections::HashSet<String>) {
            for node in nodes {
                if node.is_dir {
                    walk(&node.children, keys);
                } else {
                    keys.insert(path_compare_key(&node.path));
                }
            }
        }
        let mut keys = std::collections::HashSet::with_capacity(self.file_count);
        walk(&self.tree, &mut keys);
        keys
    }
}

fn tree_contains(nodes: &[WorkspaceNode], target_key: &str) -> bool {
    for node in nodes {
        if node.is_dir {
            if tree_contains(&node.children, target_key) {
                return true;
            }
        } else if path_compare_key(&node.path) == target_key {
            return true;
        }
    }
    false
}

fn normalize_path_key_base(path: &str) -> String {
    let mut normalized = path.replace('\\', "/");
    #[cfg(windows)]
    {
        if normalized
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("//?/unc/"))
        {
            normalized = format!("//{}", &normalized[8..]);
        } else if let Some(stripped) = normalized.strip_prefix("//?/") {
            normalized = stripped.to_string();
        }
    }
    while normalized.ends_with('/') {
        let is_root = normalized == "/"
            || (normalized.len() == 3
                && normalized.as_bytes()[0].is_ascii_alphabetic()
                && normalized.ends_with(":/"));
        if is_root {
            break;
        }
        normalized.pop();
    }
    normalized
}

pub fn path_compare_key(path: &str) -> String {
    let normalized = normalize_path_key_base(path);
    #[cfg(windows)]
    {
        normalized.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        normalized
    }
}

/// Case-insensitive comparison key for user-authored link targets (wikilinks and relative
/// Markdown links). Unlike `path_compare_key` — which stays case-sensitive on Unix so distinct
/// files remain distinguishable and is only folded on Windows — this folds case with Unicode
/// lowercasing on every platform, so mixed-case relative links keep matching on Linux/macOS.
/// Display paths must keep their original casing; this key is only for lookups.
pub(crate) fn path_lookup_key(path: &str) -> String {
    normalize_path_key_base(path).to_lowercase()
}

fn scan_directory_with_limits(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    remaining_files: &mut usize,
    remaining_entries: &mut usize,
    truncated: &mut bool,
) -> Result<(Vec<WorkspaceNode>, usize), CoreError> {
    if depth >= max_depth {
        if has_unscanned_content(dir, remaining_entries, truncated)? {
            *truncated = true;
        }
        return Ok((Vec::new(), 0));
    }
    if *remaining_files == 0 || *remaining_entries == 0 {
        *truncated = true;
        return Ok((Vec::new(), 0));
    }

    struct CandidateEntry {
        name: String,
        path: PathBuf,
        is_dir: bool,
        modified_at: Option<u64>,
    }

    let read_dir = match fs::read_dir(dir) {
        Ok(iter) => iter,
        Err(err) if depth == 0 => return Err(CoreError::Io(err)),
        Err(_) => {
            *truncated = true;
            return Ok((Vec::new(), 0));
        }
    };

    let mut candidates = Vec::new();
    for entry_res in read_dir {
        if *remaining_entries == 0 {
            *truncated = true;
            break;
        }
        *remaining_entries -= 1;

        let Ok(entry) = entry_res else {
            *truncated = true;
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            *truncated = true;
            continue;
        };
        if file_type.is_symlink() || dir_entry_is_reparse_or_symlink(&entry) {
            continue;
        }

        let name = entry.file_name().to_string_lossy().into_owned();
        let entry_path = entry.path();

        if file_type.is_dir() {
            if !should_ignore_dir(&name) {
                candidates.push(CandidateEntry {
                    name,
                    path: entry_path,
                    is_dir: true,
                    modified_at: None,
                });
            }
        } else if file_type.is_file() && is_supported_document_file(&entry_path) {
            let modified_at = entry
                .metadata()
                .ok()
                .and_then(|meta| meta.modified().ok())
                .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs());
            candidates.push(CandidateEntry {
                name,
                path: entry_path,
                is_dir: false,
                modified_at,
            });
        }
    }

    candidates.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut nodes = Vec::new();
    let mut total_files = 0usize;

    for candidate in candidates {
        if candidate.is_dir {
            if *remaining_files == 0 || *remaining_entries == 0 {
                *truncated = true;
                continue;
            }
            let (children, child_files) = scan_directory_with_limits(
                &candidate.path,
                depth + 1,
                max_depth,
                remaining_files,
                remaining_entries,
                truncated,
            )?;
            if child_files > 0 {
                let latest_child_mtime = children.iter().filter_map(|c| c.modified_at).max();
                total_files += child_files;
                nodes.push(WorkspaceNode {
                    name: candidate.name,
                    path: normalize_display_path(&candidate.path),
                    is_dir: true,
                    format: None,
                    modified_at: latest_child_mtime,
                    children,
                });
            }
        } else {
            if *remaining_files == 0 {
                *truncated = true;
                break;
            }
            *remaining_files -= 1;
            total_files += 1;
            nodes.push(WorkspaceNode {
                name: candidate.name,
                path: normalize_display_path(&candidate.path),
                is_dir: false,
                format: DocumentFormat::from_path(&candidate.path),
                modified_at: candidate.modified_at,
                children: Vec::new(),
            });
        }
    }

    nodes.sort_by(compare_nodes);
    Ok((nodes, total_files))
}

fn file_modified_unix_secs(path: &Path) -> Option<u64> {
    fs::symlink_metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

fn is_windows_reserved_export_name(stem: &str) -> bool {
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

/// Pure-Rust RFC 4648 standard Base64 encoder (with `=` padding).
pub fn encode_base64_standard(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(n >> 18) & 0x3f] as char);
        out.push(ALPHABET[(n >> 12) & 0x3f] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(n >> 6) & 0x3f] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[n & 0x3f] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Pure-Rust RFC 4648 standard Base64 decoder (ignores ASCII whitespace, rejects non-canonical pad bits).
pub fn decode_base64_standard(input: &str) -> Result<Vec<u8>, CoreError> {
    fn val(b: u8) -> Result<u8, CoreError> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(CoreError::InvalidPath(
                "Invalid character in Base64 payload".to_string(),
            )),
        }
    }

    let mut out = Vec::with_capacity((input.len() / 4).saturating_mul(3));
    let mut quad = [0u8; 4];
    let mut qlen = 0usize;
    let mut saw_padding = false;

    for b in input.bytes() {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            continue;
        }
        if saw_padding {
            return Err(CoreError::InvalidPath(
                "Unexpected Base64 padding before end of input".to_string(),
            ));
        }
        quad[qlen] = b;
        qlen += 1;
        if qlen == 4 {
            let pad1 = quad[2] == b'=';
            let pad2 = quad[3] == b'=';
            if pad1 && !pad2 {
                return Err(CoreError::InvalidPath(
                    "Malformed Base64 padding".to_string(),
                ));
            }
            if pad1 || pad2 {
                saw_padding = true;
            }
            let a = val(quad[0])?;
            let b_val = val(quad[1])?;
            out.push((a << 2) | (b_val >> 4));
            if pad1 {
                if (b_val & 0x0f) != 0 {
                    return Err(CoreError::InvalidPath(
                        "Non-canonical Base64 padding bits".to_string(),
                    ));
                }
            } else {
                let c = val(quad[2])?;
                out.push(((b_val & 0x0f) << 4) | (c >> 2));
                if pad2 {
                    if (c & 0x03) != 0 {
                        return Err(CoreError::InvalidPath(
                            "Non-canonical Base64 padding bits".to_string(),
                        ));
                    }
                } else {
                    let d = val(quad[3])?;
                    out.push(((c & 0x03) << 6) | d);
                }
            }
            qlen = 0;
        }
    }

    if qlen != 0 {
        return Err(CoreError::InvalidPath(
            "Invalid Base64 payload length".to_string(),
        ));
    }

    Ok(out)
}

/// Safely and atomically write exported bytes (e.g. SVG/PNG diagram exports) to disk.
/// Rejects UNC/device paths, parent traversal, Windows reserved names, disallowed extensions,
/// symlink ancestors, and symlink/directory targets.
pub fn write_safe_export_file(
    dest: &Path,
    allowed_exts: &[&str],
    bytes: &[u8],
) -> Result<(), CoreError> {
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
    let file_name = file_name_os
        .to_str()
        .ok_or_else(|| CoreError::InvalidPath("Export file name is not valid UTF-8".to_string()))?;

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
    if stem.is_empty() || is_windows_reserved_export_name(stem) {
        return Err(CoreError::InvalidPath(format!(
            "Reserved or invalid export file name: {file_name}"
        )));
    }

    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if ext.is_empty()
        || !allowed_exts
            .iter()
            .any(|allowed| ext.eq_ignore_ascii_case(allowed))
    {
        return Err(CoreError::InvalidPath(format!(
            "Disallowed export extension: {file_name}"
        )));
    }

    let raw_parent = match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    if is_unc_path(raw_parent) {
        return Err(CoreError::OutOfScope(normalize_display_path(raw_parent)));
    }

    let mut prefix = PathBuf::new();
    for comp in raw_parent.components() {
        prefix.push(comp);
        if matches!(comp, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        match fs::symlink_metadata(&prefix) {
            Ok(meta) => {
                if is_reparse_or_symlink(&meta) {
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
            if is_reparse_or_symlink(&meta) || meta.is_dir() {
                return Err(CoreError::InvalidPath(
                    "Refusing to overwrite a symbolic link or directory".to_string(),
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(CoreError::Io(err)),
    }

    let mut tmp = NamedTempFile::new_in(&canon_parent)?;
    tmp.write_all(bytes)?;
    tmp.flush()?;
    tmp.as_file().sync_all()?;

    match fs::symlink_metadata(&safe_dest) {
        Ok(meta) => {
            if is_reparse_or_symlink(&meta) || meta.is_dir() {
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

fn has_unscanned_content(
    dir: &Path,
    remaining_entries: &mut usize,
    truncated: &mut bool,
) -> Result<bool, CoreError> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        *truncated = true;
        return Ok(false);
    };
    for entry_res in read_dir {
        if *remaining_entries == 0 {
            *truncated = true;
            return Ok(true);
        }
        *remaining_entries -= 1;

        let Ok(entry) = entry_res else {
            *truncated = true;
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            *truncated = true;
            continue;
        };
        if file_type.is_symlink() || dir_entry_is_reparse_or_symlink(&entry) {
            continue;
        }

        let name = entry.file_name().to_string_lossy().into_owned();
        let entry_path = entry.path();

        if file_type.is_dir() && !should_ignore_dir(&name) {
            return Ok(true);
        }
        if file_type.is_file() && is_supported_document_file(&entry_path) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn should_ignore_dir(name: &str) -> bool {
    name.starts_with('.')
        || IGNORED_DIRS
            .iter()
            .any(|ignored| name.eq_ignore_ascii_case(ignored))
}

fn compare_nodes(a: &WorkspaceNode, b: &WorkspaceNode) -> Ordering {
    match (a.is_dir, b.is_dir) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => a
            .name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name)),
    }
}

fn first_file_in_tree(nodes: &[WorkspaceNode]) -> Option<&str> {
    for node in nodes {
        if !node.is_dir {
            return Some(&node.path);
        }
    }
    for node in nodes {
        if node.is_dir {
            if let Some(found) = first_file_in_tree(&node.children) {
                return Some(found);
            }
        }
    }
    None
}

const ALLOWED_SVG_ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "defs",
    "symbol",
    "use",
    "title",
    "desc",
    "metadata",
    "switch",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "textpath",
    "style",
    "marker",
    "clippath",
    "mask",
    "pattern",
    "lineargradient",
    "radialgradient",
    "stop",
    "filter",
    "fegaussianblur",
    "fedropshadow",
    "feoffset",
    "feblend",
    "fecolormatrix",
    "fecomponenttransfer",
    "fefunca",
    "fefuncr",
    "fefuncg",
    "fefuncb",
    "fecomposite",
    "feflood",
    "femerge",
    "femergenode",
    "femorphology",
    "a",
    "image",
];

fn css_contains_unsafe_reference(css: &str) -> bool {
    let mut stripped = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        stripped.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("*/") else {
            return true;
        };
        rest = &after[end + 2..];
    }
    stripped.push_str(rest);

    let collapsed: String = stripped
        .chars()
        .filter(|&c| c != '\\')
        .flat_map(|c| c.to_lowercase())
        .collect();
    if [
        "@import",
        "expression(",
        "behavior:",
        "-moz-binding",
        "javascript:",
        "vbscript:",
        "image-set(",
        "-webkit-image-set(",
    ]
    .iter()
    .any(|needle| collapsed.contains(needle))
    {
        return true;
    }

    let check_urls = |haystack: &str| -> bool {
        let mut cursor = haystack;
        while let Some(idx) = cursor.find("url(") {
            let after = &cursor[idx + 4..];
            let Some(close_idx) = after.find(')') else {
                return true;
            };
            let inner = after[..close_idx].trim();
            let unquoted = if (inner.starts_with('"') && inner.ends_with('"') && inner.len() >= 2)
                || (inner.starts_with('\'') && inner.ends_with('\'') && inner.len() >= 2)
            {
                inner[1..inner.len() - 1].trim()
            } else {
                inner
            };
            if unquoted.len() <= 1
                || !unquoted.starts_with('#')
                || unquoted
                    .chars()
                    .any(|c| c == '\\' || c.is_control() || c.is_whitespace())
            {
                return true;
            }
            cursor = &after[close_idx + 1..];
        }
        false
    };

    let stripped_lower: String = stripped.chars().flat_map(|c| c.to_lowercase()).collect();
    check_urls(&collapsed) || check_urls(&stripped_lower)
}

fn is_allowed_svg_namespace(ns: Option<&str>) -> bool {
    matches!(ns, None | Some("http://www.w3.org/2000/svg"))
}

fn is_allowed_svg_attr_namespace(ns: Option<&str>) -> bool {
    matches!(
        ns,
        None | Some("http://www.w3.org/1999/xlink") | Some("http://www.w3.org/XML/1998/namespace")
    )
}

/// Validate exported SVG markup strictly before persisting to disk.
pub fn validate_exported_svg(raw: &str) -> Result<Vec<u8>, CoreError> {
    if raw.len() > MAX_EXPORT_MEDIA_BYTES {
        return Err(CoreError::Render(
            "导出的 SVG 文件超过大小限制（20 MiB）。".to_string(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Render("无效的 SVG 图表数据。".to_string()));
    }
    crate::epub::check_xml_nesting_depth(trimmed, 128, 200_000, "exported.svg")?;
    let doc = roxmltree::Document::parse_with_options(
        trimmed,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 200_000,
        },
    )
    .map_err(|err| CoreError::Render(format!("无效的 SVG XML 结构：{err}")))?;
    if doc.descendants().any(|n| n.is_pi()) {
        return Err(CoreError::Render(
            "导出的 SVG 包含不允许的处理指令（PI）。".to_string(),
        ));
    }
    let root = doc.root_element();
    if !root.tag_name().name().eq_ignore_ascii_case("svg")
        || !is_allowed_svg_namespace(root.tag_name().namespace())
    {
        return Err(CoreError::Render(
            "导出的 SVG 根节点必须是 <svg>。".to_string(),
        ));
    }
    for node in doc.descendants().filter(|n| n.is_element()) {
        let tag = node.tag_name().name();
        let tag_lower = tag.to_ascii_lowercase();
        if !is_allowed_svg_namespace(node.tag_name().namespace()) {
            return Err(CoreError::Render(format!(
                "导出的 SVG 包含不允许的命名空间元素：<{tag}>。"
            )));
        }
        if !ALLOWED_SVG_ELEMENTS.contains(&tag_lower.as_str()) {
            return Err(CoreError::Render(format!(
                "导出的 SVG 包含不允许的元素：<{tag}>。"
            )));
        }
        if tag_lower == "style" {
            for text_node in node.children().filter(|c| c.is_text()) {
                if let Some(text) = text_node.text() {
                    if css_contains_unsafe_reference(text) {
                        return Err(CoreError::Render(
                            "导出的 SVG <style> 包含不安全的 CSS 引用。".to_string(),
                        ));
                    }
                }
            }
        }
        for attr in node.attributes() {
            if !is_allowed_svg_attr_namespace(attr.namespace()) {
                return Err(CoreError::Render(format!(
                    "导出的 SVG 包含不允许的属性命名空间：{}。",
                    attr.name()
                )));
            }
            let attr_name = attr.name();
            let attr_lower = attr_name.to_ascii_lowercase();
            if attr_lower.starts_with("on")
                || matches!(
                    attr_lower.as_str(),
                    "srcdoc" | "formaction" | "action" | "xlink:actuate" | "actuate"
                )
            {
                return Err(CoreError::Render(format!(
                    "导出的 SVG 包含不允许的事件属性：{attr_name}。"
                )));
            }
            if matches!(attr_lower.as_str(), "href" | "xlink:href" | "src") {
                let val_trimmed = attr.value().trim();
                let val_compact: String = val_trimmed
                    .chars()
                    .filter(|c| !c.is_control() && !c.is_whitespace())
                    .collect();
                let val_lower = val_compact.to_ascii_lowercase();
                if val_lower.starts_with('#')
                    && val_lower.len() > 1
                    && !val_trimmed.chars().any(|c| c.is_control())
                {
                    continue;
                }
                let is_safe_raster_data = tag_lower == "image"
                    && (val_lower.starts_with("data:image/png;base64,")
                        || val_lower.starts_with("data:image/jpeg;base64,")
                        || val_lower.starts_with("data:image/gif;base64,")
                        || val_lower.starts_with("data:image/webp;base64,"));
                if !is_safe_raster_data {
                    return Err(CoreError::Render(
                        "导出的 SVG 包含不安全或外部资源链接。".to_string(),
                    ));
                }
            } else if matches!(
                attr_lower.as_str(),
                "style"
                    | "fill"
                    | "stroke"
                    | "filter"
                    | "clip-path"
                    | "mask"
                    | "marker-start"
                    | "marker-mid"
                    | "marker-end"
                    | "cursor"
            ) && css_contains_unsafe_reference(attr.value())
            {
                return Err(CoreError::Render(format!(
                    "导出的 SVG 属性 {attr_name} 包含不安全的 CSS 引用。"
                )));
            }
        }
    }
    Ok(raw.as_bytes().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn scans_folder_prunes_empty_and_hidden_dirs_and_sorts() {
        let temp = TempDir::new().expect("tempdir");
        let root = temp.path();

        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/ignored.md"), "# Ignored").unwrap();
        fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        fs::write(root.join("node_modules/pkg/ignored.md"), "# Ignored").unwrap();
        fs::create_dir_all(root.join("empty_dir")).unwrap();
        fs::write(root.join("empty_dir/notes.bin"), "binary blob").unwrap();

        fs::create_dir_all(root.join("guides")).unwrap();
        fs::write(root.join("guides/02-second.markdown"), "# Second").unwrap();
        fs::write(root.join("01-first.md"), "# First").unwrap();

        let snapshot = open_target(root).expect("open folder");
        assert_eq!(snapshot.kind, WorkspaceKind::Folder);
        assert_eq!(snapshot.file_count, 2);
        assert!(!snapshot.truncated);
        assert_eq!(snapshot.tree.len(), 2);
        assert!(snapshot.tree[0].is_dir);
        assert_eq!(snapshot.tree[0].name, "guides");
        assert_eq!(snapshot.tree[1].name, "01-first.md");
        assert!(snapshot
            .initial_file
            .as_deref()
            .unwrap()
            .ends_with("01-first.md"));
    }

    #[test]
    fn marks_snapshot_truncated_when_file_limit_is_reached() {
        let temp = TempDir::new().expect("tempdir");
        let root = temp.path();
        for i in 1..=5 {
            fs::write(root.join(format!("doc-{i}.md")), format!("# Doc {i}")).unwrap();
        }

        let snapshot = open_target_with_limit(root, 3).expect("truncated scan");
        assert_eq!(snapshot.file_count, 3);
        assert!(snapshot.truncated);
    }

    #[test]
    fn marks_snapshot_truncated_when_max_depth_is_exceeded() {
        let temp = TempDir::new().expect("tempdir");
        let root = temp.path();
        fs::write(root.join("top.md"), "# Top").unwrap();
        fs::create_dir_all(root.join("d1/d2")).unwrap();
        fs::write(root.join("d1/d2/deep.md"), "# Deep").unwrap();

        let limits = ScanLimits {
            max_depth: 2,
            ..ScanLimits::default()
        };
        let snapshot = open_target_with_limits(root, limits).expect("depth scan");
        assert_eq!(snapshot.file_count, 1);
        assert!(snapshot.truncated);

        // Empty folder at max_depth should NOT report truncation.
        let empty_root = temp.path().join("empty-depth");
        fs::create_dir_all(empty_root.join("d1/d2")).unwrap();
        fs::write(empty_root.join("top.md"), "# Top").unwrap();
        let clean = open_target_with_limits(&empty_root, limits).expect("clean scan");
        assert_eq!(clean.file_count, 1);
        assert!(!clean.truncated);
    }

    #[test]
    fn marks_snapshot_truncated_when_max_entries_is_exceeded() {
        let temp = TempDir::new().expect("tempdir");
        let root = temp.path();
        for i in 1..=10 {
            fs::write(root.join(format!("blob-{i}.bin")), "non-doc").unwrap();
        }
        fs::write(root.join("z-last.md"), "# Last").unwrap();

        let snapshot = open_target_with_limits(
            root,
            ScanLimits {
                max_depth: 12,
                max_files: 5000,
                max_entries: 4,
            },
        )
        .expect("entry limit scan");
        assert!(snapshot.truncated);
    }

    #[test]
    fn enforces_markdown_extension_scope_and_size_limit() {
        let temp = TempDir::new().expect("tempdir");
        let workspace_dir = temp.path().join("workspace");
        let sibling_dir = temp.path().join("workspace-secret");
        fs::create_dir_all(workspace_dir.join("sub")).unwrap();
        fs::create_dir_all(&sibling_dir).unwrap();

        let base_md = workspace_dir.join("sub/index.md");
        let target_md = workspace_dir.join("guide.md");
        let bin_file = workspace_dir.join("notes.bin");
        let outside_md = sibling_dir.join("secret.md");

        fs::write(&base_md, "# Index").unwrap();
        fs::write(&target_md, "# Guide").unwrap();
        fs::write(&bin_file, "binary").unwrap();
        fs::write(&outside_md, "# Secret").unwrap();

        let scope = WorkspaceScope::Folder {
            root: canonical_display_path(&workspace_dir),
        };

        // Valid relative traversal inside workspace works
        let (resolved, frag) =
            resolve_relative_markdown(&base_md, "../guide.md#intro", &scope).expect("in scope");
        assert!(paths_equal(&resolved, &canonical_display_path(&target_md)));
        assert_eq!(frag.as_deref(), Some("intro"));

        // Escaping to sibling prefix directory (`workspace-secret`) is rejected!
        let err = resolve_relative_markdown(&base_md, "../../workspace-secret/secret.md", &scope)
            .expect_err("must block out-of-scope escape");
        assert!(matches!(err, CoreError::OutOfScope(_)));

        // Unsupported files cannot be opened via read_document_in_scope or relative link
        let bin_err = read_document_in_scope(&bin_file, &scope, &MarkdownDialect::default())
            .expect_err("must reject unsupported file");
        assert!(matches!(bin_err, CoreError::InvalidPath(_)));

        // Size limit rejects oversized files before loading full content
        let size_err =
            read_document_in_scope_with_limit(&target_md, &scope, &MarkdownDialect::default(), 3)
                .expect_err("must reject oversized document");
        assert!(matches!(size_err, CoreError::FileTooLarge { .. }));
    }

    #[test]
    fn resolves_and_restricts_scoped_image_assets() {
        let temp = TempDir::new().expect("tempdir");
        let root = temp.path().join("docs");
        let outside = temp.path().join("outside");
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let img_path = root.join("assets/diagram 1.png");
        let doc_path = root.join("sub/note.md");
        let outside_img = outside.join("leak.png");
        let non_img = root.join("assets/data.txt");

        fs::write(&img_path, b"\x89PNG\r\n\x1a\n").unwrap();
        fs::write(&outside_img, b"\x89PNG").unwrap();
        fs::write(&non_img, b"not-an-image").unwrap();
        fs::write(
            &doc_path,
            "![ok](../assets/diagram%201.png)\n![bad](../../outside/leak.png)\n![txt](../assets/data.txt)\n![web](https://example.com/a.png)\n",
        )
        .unwrap();

        let scope = WorkspaceScope::Folder {
            root: canonical_display_path(&root),
        };
        let doc =
            read_document_in_scope(&doc_path, &scope, &MarkdownDialect::default()).expect("parse");

        assert!(doc
            .html
            .contains(&asset_url_for_relative_posix("assets/diagram 1.png")));
        assert!(!doc.html.contains("leak.png"));
        assert!(!doc.html.contains("data.txt"));
        assert!(doc.html.contains("https://example.com/a.png"));

        let asset = read_scoped_asset(&root, "assets/diagram%201.png").expect("reads scoped asset");
        assert_eq!(asset.mime_type, "image/png");
        assert_eq!(asset.bytes, b"\x89PNG\r\n\x1a\n");

        let traversal = read_scoped_asset(&root, "../outside/leak.png")
            .expect_err("traversal must be rejected");
        assert!(matches!(traversal, CoreError::OutOfScope(_)));

        let non_image_err =
            read_scoped_asset(&root, "assets/data.txt").expect_err("non-image rejected");
        assert!(matches!(non_image_err, CoreError::OutOfScope(_)));

        assert_eq!(
            rewrite_relative_image(&doc_path, r"C:\secret\leak.png", &root),
            ImageRewrite::Blocked
        );
        assert_eq!(
            rewrite_relative_image(&doc_path, "//evil.example/pixel.png", &root),
            ImageRewrite::Blocked
        );
        assert_eq!(
            rewrite_relative_image(&doc_path, "ftp://example.com/a.png", &root),
            ImageRewrite::Blocked
        );
        assert_eq!(
            rewrite_relative_image(&doc_path, "bookasset://localhost/deadbeef/a.png", &root),
            ImageRewrite::Blocked
        );
    }

    #[test]
    fn inspects_single_file_sibling_and_outside_markdown_links() {
        let temp = TempDir::new().expect("tempdir");
        let dir_a = temp.path().join("book");
        let dir_b = temp.path().join("other");
        fs::create_dir_all(dir_a.join("sub")).unwrap();
        fs::create_dir_all(&dir_b).unwrap();

        let guide = dir_a.join("guide.md");
        let chapter = dir_a.join("sub/chapter.md");
        let notes_bin = dir_a.join("notes.bin");
        let other = dir_b.join("doc.md");

        fs::write(&guide, "# Guide").unwrap();
        fs::write(&chapter, "# Chapter").unwrap();
        fs::write(&notes_bin, "binary").unwrap();
        fs::write(&other, "# Other").unwrap();

        let single_scope = WorkspaceScope::from_single_file(&guide).expect("single scope");
        let res = inspect_relative_markdown(&guide, "sub/chapter.md#s1", &single_scope)
            .expect("inspect sibling");
        assert_eq!(
            res,
            RelativeMarkdownResolution::RequiresScopeSwitch {
                target_path: canonical_display_path(&chapter),
                suggested_folder: canonical_display_path(&dir_a),
                fragment: Some("s1".to_string()),
                single_file_mode: true,
            }
        );

        let folder_scope = WorkspaceScope::Folder {
            root: canonical_display_path(&dir_a),
        };
        let out_res = inspect_relative_markdown(&guide, "../other/doc.md", &folder_scope)
            .expect("inspect outside");
        assert_eq!(
            out_res,
            RelativeMarkdownResolution::RequiresScopeSwitch {
                target_path: canonical_display_path(&other),
                suggested_folder: canonical_display_path(&dir_b),
                fragment: None,
                single_file_mode: false,
            }
        );

        let bin_err = inspect_relative_markdown(&guide, "notes.bin", &single_scope)
            .expect_err("unsupported extension must still be hard rejected");
        assert!(matches!(bin_err, CoreError::InvalidPath(_)));
    }

    #[test]
    fn scans_and_reads_txt_documents_with_gbk_encoding_in_scope() {
        let temp = TempDir::new().expect("tempdir");
        let root = temp.path();

        let (gbk_bytes, _, _) =
            encoding_rs::GB18030.encode("第一卷 墨香\r\n第一章 青苇\r\n　　清晨读一本旧书。\r\n");
        let txt_path = root.join("novel.txt");
        fs::write(&txt_path, &gbk_bytes).unwrap();

        let snapshot = open_target(root).expect("scan txt folder");
        assert_eq!(snapshot.file_count, 1);
        assert_eq!(snapshot.tree[0].format, Some(DocumentFormat::PlainText));

        let scope = WorkspaceScope::from_snapshot(&snapshot).expect("scope");
        let doc =
            read_document_in_scope_at_section(&txt_path, None, &scope, &MarkdownDialect::default())
                .expect("read gbk txt");
        assert_eq!(doc.format, DocumentFormat::PlainText);
        assert_eq!(doc.encoding.as_deref(), Some("GB18030"));
        assert!(doc.html.contains("清晨读一本旧书。"));
        assert_eq!(doc.toc.len(), 2);
    }

    #[test]
    fn rejects_unc_and_device_paths_before_touching_filesystem() {
        assert!(is_unc_path(Path::new(r"\\server\share\doc.md")));
        assert!(is_unc_path(Path::new("//server/share/doc.md")));
        assert!(is_unc_path(Path::new(r"\\?\UNC\server\share\doc.md")));
        assert!(is_unc_path(Path::new(r"\\?\unc\server\share\doc.md")));
        assert!(is_unc_path(Path::new(
            r"\\?\GLOBALROOT\Device\Mup\127.0.0.1\share\doc.md"
        )));
        assert!(is_unc_path(Path::new(r"\\?\pipe\test")));
        assert!(is_unc_path(Path::new(r"\\.\pipe\test")));
        assert!(!is_unc_path(Path::new(r"C:\docs\a.md")));
        assert!(!is_unc_path(Path::new(r"\\?\C:\docs\a.md")));

        #[cfg(windows)]
        assert_eq!(
            normalize_display_path(Path::new(r"\\?\unc\server\share\doc.md")),
            r"\\server\share\doc.md"
        );

        let err = open_target(Path::new(r"\\127.0.0.1\share\doc.md"))
            .expect_err("UNC target must be rejected before probing");
        assert!(matches!(err, CoreError::OutOfScope(_)));
        let globalroot_err = open_target(Path::new(
            r"\\?\GLOBALROOT\Device\Mup\127.0.0.1\share\doc.md",
        ))
        .expect_err("verbatim GLOBALROOT target must be rejected before probing");
        assert!(matches!(globalroot_err, CoreError::OutOfScope(_)));
    }

    #[test]
    fn inspect_relative_markdown_blocks_non_document_existence_oracle() {
        let temp = TempDir::new().expect("tempdir");
        let docs = temp.path().join("docs");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let guide = docs.join("guide.md");
        let secret_bin = outside.join("secret.bin");
        fs::write(&guide, "# Guide").unwrap();
        fs::write(&secret_bin, b"secret").unwrap();

        let scope = WorkspaceScope::Folder {
            root: canonical_display_path(&docs),
        };

        let existing_err = inspect_relative_markdown(&guide, "../outside/secret.bin", &scope)
            .expect_err("existing non-document outside scope must be rejected");
        let missing_err = inspect_relative_markdown(&guide, "../outside/missing.bin", &scope)
            .expect_err("missing non-document outside scope must be rejected");

        assert!(matches!(existing_err, CoreError::InvalidPath(_)));
        assert!(matches!(missing_err, CoreError::InvalidPath(_)));
        assert!(
            !existing_err.to_string().contains("outside/secret.bin")
                || existing_err.to_string().contains("../outside/secret.bin")
        );
        assert!(!existing_err
            .to_string()
            .contains(&normalize_display_path(&secret_bin)));
    }

    #[test]
    fn does_not_drop_files_or_falsely_truncate_when_exact_entry_limit_is_reached() {
        let temp = TempDir::new().expect("tempdir");
        let exact_dir = temp.path().join("exact");
        fs::create_dir_all(&exact_dir).unwrap();
        for i in 1..=4 {
            fs::write(exact_dir.join(format!("doc-{i}.md")), format!("# Doc {i}")).unwrap();
        }

        let exact = open_target_with_limits(
            &exact_dir,
            ScanLimits {
                max_depth: 12,
                max_files: 5000,
                max_entries: 4,
            },
        )
        .expect("exact entry boundary scan");
        assert_eq!(exact.file_count, 4);
        assert!(!exact.truncated);

        fs::write(exact_dir.join("doc-5.md"), "# Doc 5").unwrap();
        let over = open_target_with_limits(
            &exact_dir,
            ScanLimits {
                max_depth: 12,
                max_files: 5000,
                max_entries: 4,
            },
        )
        .expect("over entry limit scan");
        assert_eq!(over.file_count, 4);
        assert!(over.truncated);
    }

    #[test]
    fn strip_prefix_rejects_parent_dir_and_ignored_dir_check_and_canonicalize_local_blocks_unc() {
        let root = if cfg!(windows) {
            Path::new(r"C:\Workspace")
        } else {
            Path::new("/workspace")
        };
        assert!(!path_is_within(&root.join("..").join("secret.md"), root));
        assert!(
            strip_prefix_components(&root.join("sub").join("..").join("secret.md"), root).is_none()
        );
        assert!(path_is_within(&root.join("sub").join("note.md"), root));

        assert!(path_has_ignored_dir_relative_to(
            &root.join(".git").join("config.md"),
            root
        ));
        assert!(path_has_ignored_dir_relative_to(
            &root.join("NODE_MODULES").join("pkg").join("README.md"),
            root
        ));
        assert!(!path_has_ignored_dir_relative_to(
            &root.join("docs").join("note.md"),
            root
        ));

        assert!(matches!(
            canonicalize_local_path(Path::new(r"\\attacker\share\doc.md")),
            Err(CoreError::OutOfScope(_))
        ));
    }

    #[test]
    fn non_ascii_windows_paths_do_not_panic_in_normalize_or_compare_key() {
        let verbatim_disk = Path::new(r"\\?\D:\文档\a.md");
        let plain_disk = Path::new(r"D:\文档\a.md");
        let verbatim_unc = Path::new(r"\\?\UNC\srv\文档\a.md");
        let lower_unc = Path::new(r"\\?\unc\srv\文档\a.md");

        let _ = normalize_display_path(verbatim_disk);
        let _ = normalize_display_path(plain_disk);
        let _ = normalize_display_path(verbatim_unc);
        let _ = normalize_display_path(lower_unc);

        let _ = path_compare_key(r"\\?\D:\文档\a.md");
        let _ = path_compare_key(r"D:\文档\a.md");
        let _ = path_compare_key(r"//?/unc/srv/文档/a.md");

        #[cfg(windows)]
        {
            assert_eq!(normalize_display_path(verbatim_disk), r"D:\文档\a.md");
            assert_eq!(normalize_display_path(plain_disk), r"D:\文档\a.md");
            assert_eq!(normalize_display_path(verbatim_unc), r"\\srv\文档\a.md");
            assert_eq!(
                path_compare_key(r"\\?\D:\文档\a.md"),
                path_compare_key(r"D:\文档\a.md")
            );
            assert_eq!(
                path_compare_key(r"//?/unc/srv/文档/a.md"),
                path_compare_key(r"//srv/文档/a.md")
            );
        }
    }

    #[test]
    fn internal_protocol_url_blocks_trailing_dot_hosts() {
        assert!(is_internal_protocol_url(
            "http://mdasset.localhost./pic.png"
        ));
        assert!(is_internal_protocol_url(
            "https://bookasset.localhost../a/b.png"
        ));
        assert!(is_internal_protocol_url("//pdfdoc.localhost./doc.pdf"));
        assert!(!is_internal_protocol_url("https://example.com/pic.png"));
    }

    #[test]
    fn internal_protocol_url_blocks_tauri_hosts_and_scheme() {
        for blocked in [
            "http://tauri.localhost/",
            "https://tauri.localhost./index.html",
            "http://TAURI.LOCALHOST:1420/asset/index.js",
            "tauri://localhost",
            "tauri://localhost/index.html",
            "TAURI://localhost/index.html",
            "tauri:foo",
            "tauri:",
            "//tauri.localhost/x",
            "//tauri.localhost./x",
            r"\\tauri.localhost\x",
            r"/\tauri.localhost/x",
        ] {
            assert!(
                is_internal_protocol_url(blocked),
                "expected blocked: {blocked}"
            );
        }
        for allowed in [
            "https://tauri.localhost.evil.example/x",
            "https://example.com/tauri.localhost",
            "https://example.com/tauri:foo",
            "tauri.localhost.example.com/x",
            "https://example.com/pic.png",
        ] {
            assert!(
                !is_internal_protocol_url(allowed),
                "expected allowed: {allowed}"
            );
        }

        // Image protocol checks must agree with the internal-host list.
        for disallowed_image in [
            "tauri://localhost/x.png",
            "https://tauri.localhost/x.png",
            "https://tauri.localhost./x.png",
            "tauri:foo",
            "//tauri.localhost/x.png",
        ] {
            assert!(
                is_disallowed_markdown_image_protocol(disallowed_image),
                "expected disallowed image: {disallowed_image}"
            );
        }
        assert!(!is_disallowed_markdown_image_protocol(
            "https://example.com/x.png"
        ));
        assert!(!is_disallowed_markdown_image_protocol(
            "mdasset://localhost/x.png"
        ));
    }

    #[test]
    fn rewrite_relative_image_blocks_tauri_internal_urls() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join("docs");
        fs::create_dir_all(&root).unwrap();
        let doc = root.join("note.md");
        fs::write(&doc, "# Note").unwrap();

        for url in [
            "https://tauri.localhost/asset/pic.png",
            "http://tauri.localhost./pic.png",
            "tauri://localhost/pic.png",
            "tauri:foo.png",
        ] {
            assert_eq!(
                rewrite_relative_image(&doc, url, &root),
                ImageRewrite::Blocked,
                "url={url}"
            );
        }
        assert_eq!(
            rewrite_relative_image(&doc, "https://example.com/pic.png", &root),
            ImageRewrite::Keep
        );
    }

    #[test]
    fn explicit_max_bytes_applies_to_container_documents_before_parsing() {
        use std::io::Write as _;

        fn write_minimal_docx(path: &Path) {
            let document = r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello DOCX</w:t></w:r></w:p></w:body></w:document>"#;
            let file = fs::File::create(path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            writer.start_file("word/document.xml", options).unwrap();
            writer.write_all(document.as_bytes()).unwrap();
            writer.finish().unwrap();
        }

        let temp = TempDir::new().unwrap();
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        let docx = root.join("mini.docx");
        write_minimal_docx(&docx);
        let size = fs::metadata(&docx).unwrap().len();
        assert!(size > 0);
        let scope = WorkspaceScope::Folder {
            root: canonical_display_path(&root),
        };
        let dialect = MarkdownDialect::default();

        let ok = read_document_in_scope_with_limit(&docx, &scope, &dialect, size)
            .expect("container within explicit limit must parse");
        assert_eq!(ok.format, DocumentFormat::Docx);
        assert!(ok.html.contains("Hello DOCX"));

        read_document_in_scope(&docx, &scope, &dialect).expect("default limit must still parse");

        let err = read_document_in_scope_with_limit(&docx, &scope, &dialect, size - 1)
            .expect_err("explicit limit below container size must fail");
        match err {
            CoreError::FileTooLarge {
                path,
                size_bytes,
                limit_bytes,
            } => {
                assert_eq!(size_bytes, size);
                assert_eq!(limit_bytes, size - 1);
                assert!(path.ends_with("mini.docx"));
            }
            other => panic!("expected FileTooLarge, got {other:?}"),
        }

        // The pre-check runs before container parsing: invalid archive bytes still report
        // FileTooLarge rather than a parse error when the explicit limit is smaller.
        let fake = root.join("fake.docx");
        fs::write(&fake, b"this is not a zip archive").unwrap();
        let fake_err = read_document_in_scope_with_limit(&fake, &scope, &dialect, 4)
            .expect_err("oversized invalid container must be rejected by size first");
        assert!(matches!(
            fake_err,
            CoreError::FileTooLarge { limit_bytes: 4, .. }
        ));
    }

    #[test]
    fn workspace_nodes_include_modified_at_and_safe_media_export_validates() {
        let temp = tempfile::TempDir::new().unwrap();
        let sub = temp.path().join("notes");
        fs::create_dir_all(&sub).unwrap();
        let md = sub.join("hello.md");
        fs::write(&md, "# Hello").unwrap();

        let snap = open_target(temp.path()).expect("scan");
        assert_eq!(snap.tree.len(), 1);
        assert!(snap.tree[0].modified_at.is_some());
        assert!(snap.tree[0].children[0].modified_at.is_some());

        let decoded = decode_base64_standard("iVBORw0KGgo=").expect("valid base64");
        assert_eq!(decoded, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(encode_base64_standard(&[]), "");
        assert_eq!(encode_base64_standard(b"f"), "Zg==");
        assert_eq!(encode_base64_standard(b"fo"), "Zm8=");
        assert_eq!(encode_base64_standard(b"foo"), "Zm9v");
        assert_eq!(encode_base64_standard(&decoded), "iVBORw0KGgo=");
        assert_eq!(
            decode_base64_standard(&encode_base64_standard(b"reed-cover-roundtrip!")).unwrap(),
            b"reed-cover-roundtrip!"
        );
        assert!(decode_base64_standard("not!valid").is_err());
        assert!(decode_base64_standard("abc").is_err());
        assert!(
            decode_base64_standard("AB==").is_err(),
            "non-zero pad bits must fail"
        );
        assert!(
            decode_base64_standard("AAB=").is_err(),
            "non-zero pad bits must fail"
        );
        assert!(
            decode_base64_standard("AA==AAAA").is_err(),
            "mid-stream padding must fail"
        );

        let good_svg = temp.path().join("chart.svg");
        write_safe_export_file(&good_svg, &["svg"], b"<svg></svg>").expect("write svg");
        assert_eq!(fs::read_to_string(&good_svg).unwrap(), "<svg></svg>");

        assert!(write_safe_export_file(Path::new("relative.svg"), &["svg"], b"<svg/>").is_err());
        assert!(write_safe_export_file(&temp.path().join("bad.exe"), &["svg"], b"<svg/>").is_err());
        assert!(write_safe_export_file(&temp.path().join("CON.svg"), &["svg"], b"<svg/>").is_err());
        assert!(
            write_safe_export_file(Path::new(r"\\server\share\a.svg"), &["svg"], b"<svg/>")
                .is_err()
        );
        let trailing_sep = format!("{}\\", temp.path().join("chart.svg").display());
        assert!(write_safe_export_file(Path::new(&trailing_sep), &["svg"], b"<svg/>").is_err());
    }

    #[test]
    fn read_file_bounded_enforces_exact_limit() {
        let temp = TempDir::new().unwrap();
        let p = temp.path().join("sample.txt");
        fs::write(&p, b"12345").unwrap();
        let p = canonical_display_path(&p);
        assert_eq!(read_file_bounded(&p, 5).unwrap(), b"12345");
        assert!(matches!(
            read_file_bounded(&p, 4),
            Err(CoreError::FileTooLarge {
                size_bytes: 5,
                limit_bytes: 4,
                ..
            })
        ));
    }

    #[test]
    fn verified_handle_reads_original_file_after_path_replacement() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("sample.txt");
        fs::write(&path, b"workspace content").unwrap();
        let path = canonical_display_path(&path);

        let file = open_verified_canonical_file(&path).expect("open verified file handle");
        fs::remove_file(&path).expect("remove original pathname");
        fs::write(&path, b"replacement content").expect("replace original pathname");

        let bytes = read_file_bounded_from_file(file, &path, 1024)
            .expect("read the already-opened file handle");
        assert_eq!(bytes, b"workspace content");
    }

    #[test]
    fn validate_exported_svg_accepts_safe_svg_and_rejects_active_content() {
        let safe = r##"<?xml version="1.0" encoding="UTF-8"?><svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 10 10"><defs><marker id="arr"><path d="M0 0 L5 5"/></marker></defs><style>#mmd-1{marker-end:url(#arr);}</style><path d="M0 0 L10 10" marker-end="url(#arr)"/><use xlink:href="#arr"/><image href="data:image/png;base64,iVBORw0KGgo="/></svg>"##;
        assert!(validate_exported_svg(safe).is_ok());
        assert!(validate_exported_svg("<div></div>").is_err());
        assert!(validate_exported_svg("<svg><script>alert(1)</script></svg>").is_err());
        assert!(validate_exported_svg("<svg><foreignObject/></svg>").is_err());
        assert!(validate_exported_svg(r#"<svg onload="alert(1)"/>"#).is_err());
        assert!(validate_exported_svg(r#"<svg><a href="javascript:alert(1)"/></svg>"#).is_err());
        assert!(
            validate_exported_svg(r#"<svg><image href="https://evil.example/x.png"/></svg>"#)
                .is_err()
        );
        assert!(validate_exported_svg(
            r#"<svg><image href="data:image/svg+xml;base64,PHN2Zz4="/></svg>"#
        )
        .is_err());
        assert!(validate_exported_svg("<!DOCTYPE svg [<!ENTITY x 'y'>]><svg/>").is_err());
        // XML processing instruction
        assert!(validate_exported_svg(
            r#"<?xml-stylesheet type="text/xsl" href="evil.xsl"?><svg/>"#
        )
        .is_err());
        // SMIL & non-allowlisted elements
        assert!(validate_exported_svg(
            r#"<svg><animate attributeName="href" to="javascript:alert(1)"/></svg>"#
        )
        .is_err());
        assert!(validate_exported_svg(
            r#"<svg><set attributeName="onbegin" to="alert(1)"/></svg>"#
        )
        .is_err());
        assert!(validate_exported_svg(
            r#"<svg><feImage href="https://evil.example/x.png"/></svg>"#
        )
        .is_err());
        // Embedded XHTML namespace
        assert!(validate_exported_svg(r#"<svg xmlns="http://www.w3.org/2000/svg"><div xmlns="http://www.w3.org/1999/xhtml"/></svg>"#).is_err());
        // Disallowed href forms
        assert!(
            validate_exported_svg(r#"<svg><use href="data:image/png;base64,AAAA"/></svg>"#)
                .is_err()
        );
        assert!(validate_exported_svg(r#"<svg><a href="relative/file.html"/></svg>"#).is_err());
        assert!(validate_exported_svg(r##"<svg><a href="#"/></svg>"##).is_err());
        // Unsafe CSS in <style> and attributes (including escape/comment obfuscation)
        assert!(validate_exported_svg(
            r#"<svg><style>@import url("https://evil.example/a.css");</style></svg>"#
        )
        .is_err());
        assert!(validate_exported_svg(
            r#"<svg><style>path{fill:url(https://evil.example/a.png)}</style></svg>"#
        )
        .is_err());
        assert!(validate_exported_svg(
            r#"<svg><path style="filter:url(https://evil.example/f.svg#x)"/></svg>"#
        )
        .is_err());
        assert!(validate_exported_svg(
            r#"<svg><style>path{fill:url(\68ttps://evil.example/a.png)}</style></svg>"#
        )
        .is_err());
        assert!(
            validate_exported_svg(r#"<svg><style>path{/* unclosed comment</style></svg>"#).is_err()
        );
    }

    #[test]
    fn components_match_folds_unicode_case_on_windows() {
        let upper = Component::Normal(std::ffi::OsStr::new("Über"));
        let lower = Component::Normal(std::ffi::OsStr::new("über"));
        #[cfg(windows)]
        assert!(components_match(upper, lower));
        #[cfg(not(windows))]
        assert!(!components_match(upper, lower));
    }
}
