mod android;
mod annotations;
mod dictionary;
mod knowledge;
mod library;
mod pdf_ops;
#[cfg(test)]
mod tests;
mod window;

pub(crate) use android::*;
pub(crate) use annotations::*;
pub(crate) use dictionary::*;
pub(crate) use knowledge::*;
pub(crate) use library::*;
pub(crate) use pdf_ops::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
pub(crate) use window::*;

use reader_core::{
    build_pdf_from_jpeg_pages, canonical_display_path, canonicalize_local_path, contains_file,
    decode_base64_standard, encode_base64_standard,
    export_all_annotations_markdown as render_all_annotations_markdown,
    export_annotations_markdown as render_annotations_markdown, extract_cbz_cover_image,
    extract_docx_cover_image, extract_epub_cover_image, extract_markdown_preview_excerpt,
    extract_markdown_title_hint, extract_mobi_cover_image, extract_pptx_cover_image,
    inspect_relative_markdown, is_supported_document_file, is_unc_path, load_local_dictionary,
    normalize_display_path, open_target, path_compare_key as path_compare_key_local,
    path_has_ignored_dir_relative_to, path_is_within, paths_equal,
    read_document_in_scope_at_section, read_file_bounded, reject_symlink_components_under,
    resolve_wikilink_target, strip_prefix_components, validate_exported_svg,
    write_safe_export_file, Annotation, AnnotationAnchor, AnnotationStorageMode, BacklinksResponse,
    BookCustomMeta, BookmarkEntry, CloseBehavior, DictionaryInfo, DictionaryLookupResponse,
    DocumentFormat, FavoriteEntry, FileAnnotationStore, GlobalAnnotationDocumentGroup,
    GlobalAnnotationsResponse, HighlightColor, PageOrientation, PaperSize, PdfExportOptions,
    PdfRasterPage, PortableBackupBundle, PortableDocumentBackup, RawHtmlPolicy, ReaderPreferences,
    ReadingPosition, ReadingStats, RecentEntry, RelativeMarkdownResolution, RenderedDocument,
    SearchOptions, ThemeMode, WikilinkPreview, WikilinkResolution, WorkspaceKind, WorkspaceNode,
    WorkspaceScope, WorkspaceSearchResponse, WorkspaceSnapshot, WorkspaceTarget,
    BACKUP_SCHEMA_VERSION, MAX_BACKUP_BYTES, MAX_BACKUP_DOCUMENTS, MAX_EXPORT_MEDIA_BYTES,
    MAX_PDF_EXTRACT_PAGES, MAX_PDF_EXTRACT_PAGE_JPEG_BYTES, MAX_PDF_EXTRACT_TOTAL_BYTES,
    PORTABLE_ANNOTATIONS_SUBDIR, PORTABLE_REED_DIR,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::state::{
    resolve_samples_dir, ActiveScopeSnapshot, ActiveWorkspace, AppState, PendingRelativeLink,
    RequestStamp,
};

const STALE_REQUEST_ERR: &str = "Superseded by a newer navigation request.";

async fn run_blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|err| format!("Background task failed: {err}"))?
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapPayload {
    pub session_epoch: u64,
    pub theme: ThemeMode,
    pub preferences: ReaderPreferences,
    pub window_mode: crate::window_mode::WindowModeSnapshot,
    pub close_behavior: CloseBehavior,
    pub raw_html_policy: RawHtmlPolicy,
    pub annotation_storage: AnnotationStorageMode,
    pub auto_check_updates: bool,
    pub remember_window_bounds: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictionary_info: Option<DictionaryInfo>,
    pub app_version: String,
    pub install_kind: crate::updater::InstallKind,
    pub platform: String,
    pub is_mobile: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mobile_library_root: Option<String>,
    pub tray_available: bool,
    pub recent_files: Vec<RecentEntry>,
    pub favorite_files: Vec<FavoriteEntry>,
    #[serde(default)]
    pub reading_progress: HashMap<String, f64>,
    #[serde(default)]
    pub book_tags: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub book_metadata: HashMap<String, BookCustomMeta>,
    #[serde(default)]
    pub reading_stats: ReadingStats,
    #[serde(default)]
    pub active_bookmarks: Vec<BookmarkEntry>,
    pub workspace: Option<WorkspaceSnapshot>,
    pub workspaces: Vec<WorkspaceSnapshot>,
    #[serde(default)]
    pub unavailable_targets: Vec<WorkspaceTarget>,
    pub active_document: Option<RenderedDocument>,
    pub active_position: Option<ReadingPosition>,
    pub samples_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed_launch_token: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PruneRecentResponse {
    pub recent_files: Vec<RecentEntry>,
    pub removed_count: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookCoverResponse {
    pub data_url: Option<String>,
}

const MAX_BOOK_COVER_BYTES: u64 = 2 * 1024 * 1024;
const MAX_CONCURRENT_COVERS: usize = 6;
const OPAQUE_COVER_ERR: &str = "无法读取该书籍封面。";
const OPAQUE_SCOPE_ERR: &str = "目标路径不在当前已打开工作区内或不可用。";

#[derive(Clone, Copy)]
struct ScopeCheckPolicy {
    allow_dirs: bool,
    allow_recent: bool,
    allow_favorite: bool,
    require_supported_doc: bool,
    opaque_error: &'static str,
}

#[cfg(windows)]
fn query_windows_long_path(path: &Path) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::Storage::FileSystem::GetLongPathNameW;
    use windows_core::PCWSTR;

    let wide_in: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide_in` is null-terminated UTF-16; passing `None` queries the required buffer size.
    let needed = unsafe { GetLongPathNameW(PCWSTR(wide_in.as_ptr()), None) };
    if needed == 0 || needed > 32_768 {
        return None;
    }
    let mut buf = vec![0u16; needed as usize];
    // SAFETY: `buf` has `needed` writable UTF-16 elements matching the preceding query.
    let written = unsafe { GetLongPathNameW(PCWSTR(wide_in.as_ptr()), Some(&mut buf)) };
    if written == 0 || written as usize > buf.len() {
        return None;
    }
    buf.truncate(written as usize);
    Some(PathBuf::from(OsString::from_wide(&buf)))
}

#[cfg(windows)]
fn expand_windows_short_path(path: &Path) -> Option<PathBuf> {
    use std::ffi::OsString;

    let has_tilde = path.components().any(|c| match c {
        std::path::Component::Normal(part) => part.to_string_lossy().contains('~'),
        _ => false,
    });
    if !has_tilde {
        return None;
    }

    if let Some(long) = query_windows_long_path(path) {
        return Some(long);
    }

    // When the leaf (or intermediate dir) was deleted, walk up to the nearest
    // existing ancestor so Windows 8.3 short components (e.g. `RUNNER~1`) still
    // expand before lexical scope comparison.
    let mut tail: Vec<OsString> = Vec::new();
    let mut cur = path;
    for _ in 0..64 {
        let name = cur.file_name()?;
        let parent = cur.parent()?;
        tail.push(name.to_os_string());
        if let Some(mut expanded) = query_windows_long_path(parent) {
            for part in tail.into_iter().rev() {
                expanded.push(part);
            }
            return Some(expanded);
        }
        cur = parent;
    }
    None
}

enum ScopedPathStatus {
    Present(PathBuf),
    MissingInScope,
}

const PDF_EXPORT_NAVIGATION_BLOCKED_ERR: &str = "正在导出 PDF，请等待当前导出完成后再切换文档。";

/// Reject navigation state changes while a PDF export holds the backend export guard.
fn ensure_pdf_export_navigation_allowed(state: &AppState) -> Result<(), String> {
    if state.is_pdf_export_in_progress() {
        Err(PDF_EXPORT_NAVIGATION_BLOCKED_ERR.to_string())
    } else {
        Ok(())
    }
}

/// True for a symbolic link, and on Windows also for any other reparse point (e.g. a junction).
fn metadata_is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_type().is_symlink()
            || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// Return true when any existing ancestor component or the leaf of `path` is a symlink/reparse
/// point (Windows directory junctions included). Persisted paths were stored in canonical form,
/// so an ancestor junction swapped in later must not be followed to another directory.
fn path_has_reparse_point_component(path: &Path) -> bool {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component.as_os_str());
        match component {
            std::path::Component::Prefix(_)
            | std::path::Component::RootDir
            | std::path::Component::CurDir => continue,
            _ => {}
        }
        let Ok(meta) = fs::symlink_metadata(&current) else {
            return true;
        };
        if metadata_is_reparse_or_symlink(&meta) {
            return true;
        }
    }
    false
}

fn is_valid_recent_local_file(raw: &str) -> bool {
    let p = Path::new(raw);
    if is_unc_path(p) || path_has_reparse_point_component(p) {
        return false;
    }
    let Ok(sym) = fs::symlink_metadata(p) else {
        return false;
    };
    if sym.file_type().is_symlink() || !sym.is_file() {
        return false;
    }
    let Ok(canon) = canonicalize_local_path(p) else {
        return false;
    };
    !is_unc_path(&canon) && canon.is_file() && paths_equal(&canon, p)
}

/// Resolve a user/IPC path strictly inside allowed scope WITHOUT probing the filesystem
/// for out-of-scope paths (prevents existence/type oracles and symlink/UNC traversal).
fn resolve_scoped_local_path(
    raw_path: &Path,
    state: &AppState,
    policy: ScopeCheckPolicy,
) -> Result<PathBuf, String> {
    match resolve_scoped_local_path_status(raw_path, state, policy)? {
        ScopedPathStatus::Present(path) => Ok(path),
        ScopedPathStatus::MissingInScope => Err(policy.opaque_error.to_string()),
    }
}

fn resolve_scoped_local_path_status(
    raw_path: &Path,
    state: &AppState,
    policy: ScopeCheckPolicy,
) -> Result<ScopedPathStatus, String> {
    if is_unc_path(raw_path)
        || raw_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(policy.opaque_error.to_string());
    }

    let (workspaces, recent_paths, favorite_paths) = {
        let session = state
            .session
            .lock()
            .map_err(|_| policy.opaque_error.to_string())?;
        let mut ws = session.workspaces.clone();
        if let Some(eph) = &session.ephemeral_workspace {
            ws.push(eph.clone());
        }
        let rec: Vec<PathBuf> = if policy.allow_recent {
            session
                .store
                .state()
                .recent_files
                .iter()
                .map(|e| PathBuf::from(&e.path))
                .collect()
        } else {
            Vec::new()
        };
        let fav: Vec<PathBuf> = if policy.allow_favorite {
            session
                .store
                .state()
                .favorite_files
                .iter()
                .map(|e| PathBuf::from(&e.path))
                .collect()
        } else {
            Vec::new()
        };
        (ws, rec, fav)
    };

    let check_lexical = |candidate: &Path| -> (bool, Vec<PathBuf>) {
        let mut roots: Vec<PathBuf> = Vec::new();
        let mut allowed = false;
        for ws in &workspaces {
            match ws.snapshot.kind {
                WorkspaceKind::Folder => {
                    let root = Path::new(&ws.snapshot.root_path);
                    if path_is_within(candidate, root)
                        && !path_has_ignored_dir_relative_to(candidate, root)
                    {
                        roots.push(root.to_path_buf());
                        allowed = true;
                    }
                }
                WorkspaceKind::SingleFile => {
                    if paths_equal(candidate, Path::new(&ws.snapshot.root_path)) {
                        allowed = true;
                    }
                }
            }
        }
        if !allowed && (policy.allow_recent || policy.allow_favorite) {
            allowed = recent_paths
                .iter()
                .chain(favorite_paths.iter())
                .any(|p| paths_equal(candidate, p));
        }
        (allowed, roots)
    };

    #[cfg_attr(not(windows), allow(unused_mut))]
    let (mut pre_allowed, mut matching_folder_roots) = check_lexical(raw_path);
    #[cfg(windows)]
    let expanded_storage: Option<PathBuf> = if !pre_allowed {
        expand_windows_short_path(raw_path).filter(|expanded| {
            !is_unc_path(expanded)
                && !expanded
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
        })
    } else {
        None
    };
    #[cfg(windows)]
    let effective_path: &Path = if let Some(ref expanded) = expanded_storage {
        let (ok, roots) = check_lexical(expanded);
        pre_allowed = ok;
        matching_folder_roots = roots;
        expanded.as_path()
    } else {
        raw_path
    };
    #[cfg(not(windows))]
    let effective_path: &Path = raw_path;

    if !pre_allowed {
        return Err(policy.opaque_error.to_string());
    }

    let mut missing_under_folder = false;
    for root in &matching_folder_roots {
        if let Some(rel) = strip_prefix_components(effective_path, root) {
            match reject_symlink_components_under(root, &rel) {
                Ok(()) => {}
                Err(reader_core::CoreError::NotFound(_)) => {
                    missing_under_folder = true;
                }
                Err(_) => return Err(policy.opaque_error.to_string()),
            }
        }
    }
    if missing_under_folder {
        if policy.require_supported_doc && !is_supported_document_file(effective_path) {
            return Err(policy.opaque_error.to_string());
        }
        return Ok(ScopedPathStatus::MissingInScope);
    }

    let meta = match fs::symlink_metadata(effective_path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if policy.require_supported_doc && !is_supported_document_file(effective_path) {
                return Err(policy.opaque_error.to_string());
            }
            return Ok(ScopedPathStatus::MissingInScope);
        }
        Err(_) => return Err(policy.opaque_error.to_string()),
    };
    if meta.file_type().is_symlink() {
        return Err(policy.opaque_error.to_string());
    }
    if policy.allow_dirs {
        if !meta.is_file() && !meta.is_dir() {
            return Err(policy.opaque_error.to_string());
        }
    } else if !meta.is_file() {
        return Err(policy.opaque_error.to_string());
    }

    let canonical =
        canonicalize_local_path(effective_path).map_err(|_| policy.opaque_error.to_string())?;
    if is_unc_path(&canonical) {
        return Err(policy.opaque_error.to_string());
    }

    let in_ws = if policy.allow_dirs {
        workspaces.iter().any(|ws| match ws.snapshot.kind {
            WorkspaceKind::Folder => {
                let root = Path::new(&ws.snapshot.root_path);
                path_is_within(&canonical, root)
                    && !path_has_ignored_dir_relative_to(&canonical, root)
            }
            WorkspaceKind::SingleFile => ws.scope.allows_document(&canonical),
        })
    } else {
        workspaces
            .iter()
            .any(|ws| ws.scope.allows_document(&canonical))
    };
    let in_rec_or_fav = (policy.allow_recent
        && recent_paths.iter().any(|p| paths_equal(&canonical, p)))
        || (policy.allow_favorite && favorite_paths.iter().any(|p| paths_equal(&canonical, p)));
    if !in_ws && !in_rec_or_fav {
        return Err(policy.opaque_error.to_string());
    }

    if policy.require_supported_doc
        && (!canonical.is_file() || !is_supported_document_file(&canonical))
    {
        return Err(policy.opaque_error.to_string());
    }

    Ok(ScopedPathStatus::Present(canonical))
}

static COVER_SEM: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_CONCURRENT_COVERS);

fn collect_workspace_file_paths(nodes: &[WorkspaceNode], out: &mut Vec<String>) {
    for node in nodes {
        if node.is_dir {
            collect_workspace_file_paths(&node.children, out);
        } else {
            out.push(node.path.clone());
        }
    }
}

fn collect_reading_progress_from_state(
    s: &reader_core::PersistedState,
    workspaces: &[ActiveWorkspace],
) -> HashMap<String, f64> {
    let mut map = HashMap::new();
    let mut ws_paths = Vec::new();
    for ws in workspaces {
        if ws.snapshot.kind == WorkspaceKind::SingleFile {
            ws_paths.push(ws.snapshot.root_path.clone());
        } else {
            collect_workspace_file_paths(&ws.snapshot.tree, &mut ws_paths);
        }
    }
    for path in ws_paths
        .iter()
        .map(String::as_str)
        .chain(s.recent_files.iter().map(|e| e.path.as_str()))
        .chain(s.favorite_files.iter().map(|e| e.path.as_str()))
    {
        // Workspace and recent paths have already been normalized. Avoid a disk
        // lookup per book while holding the session lock on large shelves.
        let key = path_compare_key_local(path);
        if let Some(pos) = s.positions.get(&key) {
            let ratio = if pos.scroll_ratio.is_finite() {
                pos.scroll_ratio.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let overall = match (pos.section_index, pos.section_total) {
                (Some(idx), Some(total)) if total > 1 && idx < total => {
                    (idx as f64 + ratio) / total as f64
                }
                _ => ratio,
            };
            map.insert(key, overall);
        }
    }
    map
}

fn collect_reading_progress_map(state: &AppState) -> HashMap<String, f64> {
    let Ok(session) = state.session.lock() else {
        return HashMap::new();
    };
    collect_reading_progress_from_state(session.store.state(), &session.workspaces)
}

fn collect_book_metadata_map(state: &AppState) -> HashMap<String, BookCustomMeta> {
    let Ok(session) = state.session.lock() else {
        return HashMap::new();
    };
    session.store.state().book_metadata.clone()
}

fn collect_bootstrap_v140_fields(
    state: &AppState,
    active_path: Option<&str>,
) -> (
    HashMap<String, Vec<String>>,
    ReadingStats,
    Vec<BookmarkEntry>,
) {
    let Ok(session) = state.session.lock() else {
        return (HashMap::new(), ReadingStats::default(), Vec::new());
    };
    let st = session.store.state();
    let active_bookmarks = active_path.map(|p| st.get_bookmarks(p)).unwrap_or_default();
    (
        st.book_tags.clone(),
        st.reading_stats.clone(),
        active_bookmarks,
    )
}

#[tauri::command]
pub async fn get_book_cover(path: String, app: AppHandle) -> Result<BookCoverResponse, String> {
    let _permit = COVER_SEM
        .acquire()
        .await
        .map_err(|_| OPAQUE_COVER_ERR.to_string())?;
    run_blocking(move || {
        let state = app.state::<AppState>();
        get_book_cover_impl(&path, &state)
    })
    .await
}

pub(crate) fn get_book_cover_impl(
    raw_path: &str,
    state: &AppState,
) -> Result<BookCoverResponse, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Ok(BookCoverResponse { data_url: None });
    }
    let input = Path::new(trimmed);
    let canonical = resolve_scoped_local_path(
        input,
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_COVER_ERR,
        },
    )?;

    let cover = match DocumentFormat::from_path(&canonical) {
        Some(DocumentFormat::Epub) => extract_epub_cover_image(&canonical, MAX_BOOK_COVER_BYTES)
            .map_err(|_| OPAQUE_COVER_ERR.to_string())?,
        Some(DocumentFormat::Mobi) => extract_mobi_cover_image(&canonical, MAX_BOOK_COVER_BYTES)
            .map_err(|_| OPAQUE_COVER_ERR.to_string())?,
        Some(DocumentFormat::Docx) => extract_docx_cover_image(&canonical, MAX_BOOK_COVER_BYTES)
            .map_err(|_| OPAQUE_COVER_ERR.to_string())?,
        Some(DocumentFormat::Pptx) => extract_pptx_cover_image(&canonical, MAX_BOOK_COVER_BYTES)
            .map_err(|_| OPAQUE_COVER_ERR.to_string())?,
        Some(DocumentFormat::Cbz) => extract_cbz_cover_image(&canonical, MAX_BOOK_COVER_BYTES)
            .map_err(|_| OPAQUE_COVER_ERR.to_string())?,
        _ => None,
    };

    let data_url = cover.map(|asset| {
        let encoded = encode_base64_standard(&asset.bytes);
        format!("data:{};base64,{encoded}", asset.mime_type)
    });
    Ok(BookCoverResponse { data_url })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OpenTargetMode {
    #[default]
    Browse,
    Import,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenTargetResponse {
    pub workspace: WorkspaceSnapshot,
    pub workspaces: Vec<WorkspaceSnapshot>,
    pub document: Option<RenderedDocument>,
    pub position: Option<ReadingPosition>,
    pub recent_files: Vec<RecentEntry>,
    #[serde(default)]
    pub opened_file_explicitly: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shelf_import: Option<ShelfImportSummary>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfImportSummary {
    pub requested: usize,
    pub added: usize,
    pub covered: usize,
    pub failed: usize,
    pub unavailable_targets: Vec<WorkspaceTarget>,
    pub reading_progress: HashMap<String, f64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadFileResponse {
    pub workspace: WorkspaceSnapshot,
    pub document: RenderedDocument,
    pub position: Option<ReadingPosition>,
    pub recent_files: Vec<RecentEntry>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum RelativeOpenResponse {
    #[serde(rename_all = "camelCase")]
    Opened {
        workspace: WorkspaceSnapshot,
        document: Box<RenderedDocument>,
        position: Option<ReadingPosition>,
        recent_files: Vec<RecentEntry>,
        fragment: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block_id: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    RequiresConfirmation {
        token: u64,
        target_path: String,
        target_file_name: String,
        suggested_folder: String,
        suggested_folder_name: String,
        fragment: Option<String>,
        single_file_mode: bool,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmRelativeResponse {
    pub workspace: WorkspaceSnapshot,
    pub workspaces: Vec<WorkspaceSnapshot>,
    pub document: Option<RenderedDocument>,
    pub position: Option<ReadingPosition>,
    pub recent_files: Vec<RecentEntry>,
    pub fragment: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshWorkspacesResponse {
    pub workspace: Option<WorkspaceSnapshot>,
    pub workspaces: Vec<WorkspaceSnapshot>,
    pub unavailable_targets: Vec<WorkspaceTarget>,
    pub reading_progress: HashMap<String, f64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMutationResponse {
    pub workspace: Option<WorkspaceSnapshot>,
    pub workspaces: Vec<WorkspaceSnapshot>,
    pub recent_files: Vec<RecentEntry>,
    pub favorite_files: Vec<FavoriteEntry>,
    pub active_changed: bool,
    pub document: Option<RenderedDocument>,
    pub position: Option<ReadingPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToggleFavoriteResponse {
    pub is_favorite: bool,
    pub favorite_files: Vec<FavoriteEntry>,
}

fn snapshots_of(workspaces: &[ActiveWorkspace]) -> Vec<WorkspaceSnapshot> {
    workspaces.iter().map(|ws| ws.snapshot.clone()).collect()
}

fn merge_workspace_list(
    existing: &[ActiveWorkspace],
    incoming: ActiveWorkspace,
) -> Vec<ActiveWorkspace> {
    let mut next = existing.to_vec();
    merge_workspace_into(&mut next, incoming);
    next
}

fn folder_lists(ws: &ActiveWorkspace, file: &Path) -> bool {
    ws.snapshot.kind == WorkspaceKind::Folder
        && ws.scope.allows_document(file)
        && contains_file(&ws.snapshot, &normalize_display_path(file))
}

// Persist the same membership as the visible snapshots. Keep unavailable roots
// until the user removes them or an exact root is reconnected.
fn merged_catalog(
    session: &crate::state::SessionState,
    merged: &[ActiveWorkspace],
) -> Vec<WorkspaceTarget> {
    let mut targets = Vec::with_capacity(merged.len());
    let mut seen = HashSet::with_capacity(merged.len());
    for ws in merged {
        let snapshot = &ws.snapshot;
        seen.insert(shelf_key(snapshot.kind, &snapshot.root_path));
        targets.push(WorkspaceTarget {
            kind: snapshot.kind,
            path: snapshot.root_path.clone(),
        });
    }
    targets.extend(unavailable_shelf_targets(session).into_iter().filter(|t| {
        !seen.contains(&shelf_key(t.kind, &t.path))
            && !(t.kind == WorkspaceKind::SingleFile
                && merged.iter().any(|ws| folder_lists(ws, Path::new(&t.path))))
    }));
    targets
}

// Only a file actually listed in the snapshot can lose its standalone entry.
fn merge_workspace_into(next: &mut Vec<ActiveWorkspace>, incoming: ActiveWorkspace) {
    let kind = incoming.snapshot.kind;
    let root = Path::new(&incoming.snapshot.root_path);
    if kind == WorkspaceKind::SingleFile {
        if next.iter().any(|ws| folder_lists(ws, root)) {
            return;
        }
    } else {
        let visible = incoming.snapshot.visible_file_keys();
        next.retain(|ws| {
            ws.snapshot.kind != WorkspaceKind::SingleFile
                || !visible.contains(&path_compare_key_local(&ws.snapshot.root_path))
        });
    }
    if let Some(previous) = next
        .iter_mut()
        .find(|ws| ws.snapshot.kind == kind && paths_equal(Path::new(&ws.snapshot.root_path), root))
    {
        *previous = incoming;
    } else {
        next.push(incoming);
    }
}

fn check_shelf_capacity(roots: &[ActiveWorkspace]) -> Result<(), String> {
    reader_core::ShelfUsage::from_kinds(roots.iter().map(|ws| ws.snapshot.kind)).validate()
}

// Bound work per operation independently of shelf size and filesystem watchers.
pub(crate) const MAX_PICK_ITEMS: usize = 100;

pub(crate) fn check_pick_count(requested: usize) -> Result<(), String> {
    if requested > MAX_PICK_ITEMS {
        return Err(format!("单次选择上限为 {MAX_PICK_ITEMS} 项，已选 {requested} 项。本次未添加，请分批选择或导入文件夹。"));
    }
    Ok(())
}

fn first_file_in_nodes(nodes: &[WorkspaceNode]) -> Option<&str> {
    for node in nodes {
        if node.is_dir {
            if let Some(found) = first_file_in_nodes(&node.children) {
                return Some(found);
            }
        } else {
            return Some(&node.path);
        }
    }
    None
}

/// Bound OS watcher registrations independently of the number of shelf entries.
/// The current document wins a slot, then folders, then other independent files.
fn live_roots<'a>(
    workspaces: &'a [ActiveWorkspace],
    active: Option<&Path>,
) -> Vec<&'a ActiveWorkspace> {
    const WATCH_LIMIT: usize = 20;
    let mut roots: Vec<_> = workspaces.iter().collect();
    roots.sort_by_key(|ws| {
        if active.is_some_and(|p| ws.scope.allows_document(p)) {
            0
        } else if ws.snapshot.kind == WorkspaceKind::Folder {
            1
        } else {
            2
        }
    });
    roots.truncate(WATCH_LIMIT);
    roots
}

#[cfg(desktop)]
fn sync_watcher_from_state(app: &AppHandle, state: &AppState, active_file: Option<&str>) {
    let Some(watcher) = app.try_state::<crate::watcher::WorkspaceWatcherState>() else {
        return;
    };
    let (roots, active_path) = {
        let Ok(session) = state.session.lock() else {
            return;
        };
        let active_path = active_file
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| session.active_document_path.clone())
            .or_else(|| {
                session
                    .active
                    .as_ref()
                    .filter(|a| a.snapshot.kind == WorkspaceKind::SingleFile)
                    .map(|a| PathBuf::from(&a.snapshot.root_path))
            });
        let roots = live_roots(&session.workspaces, active_path.as_deref())
            .into_iter()
            .map(|ws| crate::watcher::WatchRoot {
                kind: ws.snapshot.kind,
                root_path: PathBuf::from(&ws.snapshot.root_path),
            })
            .collect();
        (roots, active_path)
    };
    watcher.sync_targets(app, roots, active_path);
}

#[cfg(mobile)]
fn sync_watcher_from_state(_app: &AppHandle, _state: &AppState, _active_file: Option<&str>) {}

fn current_platform_name() -> &'static str {
    std::env::consts::OS
}

#[tauri::command]
pub async fn bootstrap_session(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BootstrapPayload, String> {
    let stamp = state.begin_new_session();
    state.mark_webview_ready();
    let samples_dir = resolve_samples_dir(&app);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let mut payload = bootstrap_session_with_stamp(samples_dir, stamp, &state, cfg!(mobile))?;
        #[cfg(mobile)]
        {
            payload.mobile_library_root = crate::mobile_io::mobile_library_dir(&app)
                .ok()
                .map(|path| normalize_display_path(&canonical_display_path(&path)));
        }
        if let Some(wm_state) = app.try_state::<crate::window_mode::WindowModeState>() {
            payload.window_mode = wm_state.snapshot();
        }
        let active_path = payload
            .active_document
            .as_ref()
            .and_then(|d| d.path.as_deref());
        sync_watcher_from_state(&app, &state, active_path);
        Ok(payload)
    })
    .await
}

#[cfg(test)]
pub(crate) fn bootstrap_session_with_samples(
    samples_dir: Option<PathBuf>,
    state: &AppState,
) -> Result<BootstrapPayload, String> {
    let stamp = state.begin_new_session();
    state.mark_webview_ready();
    bootstrap_session_with_stamp(samples_dir, stamp, state, cfg!(mobile))
}

pub(crate) fn resolve_sample_guide_target(samples_dir: &Path) -> PathBuf {
    let welcome = samples_dir.join("welcome.md");
    if welcome.is_file() {
        return welcome;
    }
    samples_dir.to_path_buf()
}

#[derive(PartialEq, Eq)]
enum ShelfTargetStatus {
    Ready,
    Unavailable,
    Invalid,
}

/// Offline paths stay in the catalog, but never confer workspace permissions.
/// Revalidate the original path on each reconnect, including all ancestors.
fn shelf_target_status(target: &WorkspaceTarget) -> ShelfTargetStatus {
    use ShelfTargetStatus::*;
    let path = Path::new(&target.path);
    if !path.is_absolute()
        || is_unc_path(path)
        || (target.kind == WorkspaceKind::SingleFile && !is_supported_document_file(path))
    {
        return Invalid;
    }
    let mut prefix = PathBuf::new();
    for part in path.components() {
        prefix.push(part);
        match part {
            std::path::Component::ParentDir => return Invalid,
            std::path::Component::Normal(_) => {}
            _ => continue,
        }
        match fs::symlink_metadata(&prefix) {
            Ok(meta) if metadata_is_reparse_or_symlink(&meta) => return Invalid,
            Ok(_) => {}
            Err(_) => return Unavailable,
        }
    }
    let Ok(canonical) = canonicalize_local_path(path) else {
        return Unavailable;
    };
    if is_unc_path(&canonical) || !paths_equal(&canonical, path) {
        return Invalid;
    }
    match target.kind {
        WorkspaceKind::Folder if canonical.is_dir() => Ready,
        WorkspaceKind::SingleFile if canonical.is_file() => Ready,
        _ => Invalid,
    }
}

fn load_shelf_target(target: &WorkspaceTarget) -> Option<ActiveWorkspace> {
    let path = Path::new(&target.path);
    let snapshot = open_target(path).ok()?;
    if snapshot.kind != target.kind || !paths_equal(Path::new(&snapshot.root_path), path) {
        return None;
    }
    let scope = WorkspaceScope::from_snapshot(&snapshot).ok()?;
    Some(ActiveWorkspace { scope, snapshot })
}

fn bootstrap_session_with_stamp(
    samples_dir: Option<PathBuf>,
    stamp: RequestStamp,
    state: &AppState,
    is_mobile: bool,
) -> Result<BootstrapPayload, String> {
    let samples_available = samples_dir.is_some();
    let sample_guide_target = samples_dir.as_deref().map(resolve_sample_guide_target);
    let app_version = crate::updater::current_app_version();
    let install_kind = crate::updater::detect_install_kind();
    let platform = current_platform_name().to_string();

    let (
        theme,
        preferences,
        close_behavior,
        raw_html_policy,
        annotation_storage,
        auto_check_updates,
        remember_window_bounds,
        raw_opened_targets,
        last_target,
        last_active_file,
        raw_recent_files,
        favorite_files,
        mut bootstrap_error,
    ) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let s = session.store.state();
        (
            s.theme,
            s.preferences.clone(),
            s.close_behavior,
            s.raw_html_policy,
            s.annotation_storage,
            s.auto_check_updates,
            s.remember_window_bounds,
            s.opened_targets.clone(),
            s.last_target.clone(),
            s.last_active_file.clone(),
            s.recent_files.clone(),
            s.favorite_files.clone(),
            session.store.read_only_reason().map(str::to_owned),
        )
    };
    let mut unavailable_keys = HashSet::new();
    let mut removed_target_keys = HashSet::new();
    for target in &raw_opened_targets {
        let key = path_compare_key_local(&target.path);
        match shelf_target_status(target) {
            ShelfTargetStatus::Ready => {}
            ShelfTargetStatus::Unavailable => {
                unavailable_keys.insert(key);
            }
            ShelfTargetStatus::Invalid => {
                removed_target_keys.insert(key);
            }
        }
    }
    let removed_recent_keys: HashSet<String> = raw_recent_files
        .iter()
        .filter(|r| !is_valid_recent_local_file(&r.path))
        .map(|r| path_compare_key_local(&r.path))
        .collect();
    let removed_favorite_keys: HashSet<String> = favorite_files
        .iter()
        .filter(|f| !is_valid_recent_local_file(&f.path))
        .map(|f| path_compare_key_local(&f.path))
        .collect();
    let prune_last_target = last_target
        .as_ref()
        .map(|t| shelf_target_status(t) != ShelfTargetStatus::Ready)
        .unwrap_or(false);
    let prune_last_active = last_active_file
        .as_deref()
        .map(|f| !is_valid_recent_local_file(f))
        .unwrap_or(false);
    let legacy_samples_migration: Option<(PathBuf, PathBuf)> =
        match (samples_dir.as_ref(), sample_guide_target.as_ref()) {
            (Some(sdir), Some(guide)) if guide != sdir => {
                Some((canonical_display_path(sdir), canonical_display_path(guide)))
            }
            _ => None,
        };
    let matches_legacy_samples = |t: &WorkspaceTarget, sdir: &Path| -> bool {
        if t.kind != WorkspaceKind::Folder {
            return false;
        }
        let p = Path::new(&t.path);
        paths_equal(p, sdir) || (!is_unc_path(p) && paths_equal(&canonical_display_path(p), sdir))
    };
    let migrate_legacy_samples_folder = legacy_samples_migration
        .as_ref()
        .map(|(sdir, _)| {
            raw_opened_targets
                .iter()
                .any(|t| matches_legacy_samples(t, sdir))
                || last_target
                    .as_ref()
                    .map(|t| matches_legacy_samples(t, sdir))
                    .unwrap_or(false)
        })
        .unwrap_or(false);

    let (opened_targets, recent_files, last_target, last_active_file, favorite_files) =
        if !removed_target_keys.is_empty()
            || !removed_recent_keys.is_empty()
            || !removed_favorite_keys.is_empty()
            || prune_last_target
            || prune_last_active
            || migrate_legacy_samples_folder
        {
            let mut session = state.session.lock().map_err(|e| e.to_string())?;
            if state.is_request_stale(stamp) {
                return Err(STALE_REQUEST_ERR.to_string());
            }
            let _ = session.store.update_and_save(|s| {
                if !removed_target_keys.is_empty() {
                    s.opened_targets.retain(|t| {
                        !removed_target_keys.contains(&path_compare_key_local(&t.path))
                    });
                }
                if migrate_legacy_samples_folder {
                    if let Some((ref sdir, ref guide)) = legacy_samples_migration {
                        let guide_str = normalize_display_path(guide);
                        let guide_target = WorkspaceTarget {
                            kind: WorkspaceKind::SingleFile,
                            path: guide_str.clone(),
                        };
                        let mut seen = HashSet::new();
                        let mut migrated = Vec::with_capacity(s.opened_targets.len());
                        for t in s.opened_targets.drain(..) {
                            let next = if matches_legacy_samples(&t, sdir) {
                                guide_target.clone()
                            } else {
                                t
                            };
                            let key = path_compare_key_local(&next.path);
                            if seen.insert(key) {
                                migrated.push(next);
                            }
                        }
                        s.opened_targets = migrated;
                        if s.last_target
                            .as_ref()
                            .map(|t| matches_legacy_samples(t, sdir))
                            .unwrap_or(false)
                        {
                            s.last_target = Some(guide_target);
                        }
                    }
                }
                if !removed_recent_keys.is_empty() {
                    s.recent_files.retain(|r| {
                        !removed_recent_keys.contains(&path_compare_key_local(&r.path))
                    });
                }
                if !removed_favorite_keys.is_empty() {
                    s.favorite_files.retain(|f| {
                        !removed_favorite_keys.contains(&path_compare_key_local(&f.path))
                    });
                }
                if prune_last_target {
                    s.last_target = s
                        .opened_targets
                        .iter()
                        .find(|t| !unavailable_keys.contains(&path_compare_key_local(&t.path)))
                        .cloned();
                }
                if prune_last_active {
                    s.last_active_file = None;
                }
            });
            let st = session.store.state();
            (
                st.opened_targets.clone(),
                st.recent_files.clone(),
                st.last_target.clone(),
                st.last_active_file.clone(),
                st.favorite_files.clone(),
            )
        } else {
            (
                raw_opened_targets,
                raw_recent_files,
                last_target,
                last_active_file,
                favorite_files,
            )
        };
    let tray_available = state.is_tray_available();

    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    let pending_launch = state.peek_pending_launch_target();
    let pending_launch_token = pending_launch.as_ref().and_then(|p| p.authorized_token);
    let mut consumed_launch_token: Option<u64> = None;
    let launch_target = pending_launch.map(|p| p.path);

    // The persisted catalog is already deduplicated. Build each authorized
    // scope once instead of re-cloning every previous tree for each book.
    let mut restored_workspaces = Vec::with_capacity(opened_targets.len());
    let mut unavailable_targets = Vec::new();
    for target in &opened_targets {
        if state.is_request_stale(stamp) {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        let key = path_compare_key_local(&target.path);
        if removed_target_keys.contains(&key) {
            continue;
        }
        if !unavailable_keys.contains(&key) {
            if let Some(ws) = load_shelf_target(target) {
                restored_workspaces.push(ws);
                continue;
            }
        }
        unavailable_targets.push(target.clone());
    }

    if restored_workspaces.is_empty() && opened_targets.is_empty() {
        if let Some(target) = last_target.as_ref() {
            if shelf_target_status(target) == ShelfTargetStatus::Ready {
                if let Some(ws) = load_shelf_target(target) {
                    restored_workspaces.push(ws);
                }
            }
        }
    }

    // Install restored workspaces first so launch_target merges cleanly on top of them.
    // Do NOT pre-sync `active_scope` with a stale `active_format` before rendering the initial document.
    {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        session.workspaces = restored_workspaces.clone();
        session.active = restored_workspaces.first().cloned();
        session.active_format = None;
        session.active_document_path = None;
        state.sync_active_scope(None);
    }

    if let Some(launch_path) = launch_target {
        match open_workspace_internal_with_options(
            &launch_path,
            last_active_file.as_deref(),
            false,
            stamp,
            state,
        ) {
            Ok(opened) => {
                state.clear_pending_launch_target_if_matches(&launch_path);
                if let Some(tok) = pending_launch_token {
                    state.clear_pending_launch_target_if_token(tok);
                    state.discard_authorized_target(tok);
                    consumed_launch_token = Some(tok);
                }
                let (book_tags, reading_stats, active_bookmarks) = collect_bootstrap_v140_fields(
                    state,
                    opened.document.as_ref().and_then(|d| d.path.as_deref()),
                );
                // Bootstrap never loads the offline dictionary synchronously; the frontend
                // fetches it asynchronously via `get_dictionary_info` after startup.
                return Ok(BootstrapPayload {
                    session_epoch: stamp.session_epoch,
                    theme,
                    preferences,
                    window_mode: crate::window_mode::WindowModeSnapshot::default(),
                    close_behavior,
                    raw_html_policy,
                    annotation_storage,
                    auto_check_updates,
                    remember_window_bounds,
                    dictionary_info: None,
                    app_version,
                    install_kind,
                    platform,
                    is_mobile,
                    mobile_library_root: None,
                    tray_available,
                    recent_files: opened.recent_files,
                    favorite_files: favorite_files.clone(),
                    reading_progress: collect_reading_progress_map(state),
                    book_tags,
                    book_metadata: collect_book_metadata_map(state),
                    reading_stats,
                    active_bookmarks,
                    workspace: Some(opened.workspace),
                    workspaces: opened.workspaces,
                    unavailable_targets,
                    active_document: opened.document,
                    active_position: opened.position,
                    samples_available,
                    bootstrap_error,
                    consumed_launch_token,
                });
            }
            Err(err) if err == STALE_REQUEST_ERR => return Err(err),
            Err(err) => {
                if state.is_request_stale(stamp) {
                    return Err(STALE_REQUEST_ERR.to_string());
                }
                state.clear_pending_launch_target_if_matches(&launch_path);
                if let Some(tok) = pending_launch_token {
                    state.clear_pending_launch_target_if_token(tok);
                    state.discard_authorized_target(tok);
                    consumed_launch_token = Some(tok);
                }
                bootstrap_error = Some(err);
            }
        }
    }

    // Mobile shows the shelf first. The guide and saved book are opened on demand.
    if !is_mobile && restored_workspaces.is_empty() {
        if let Some(target_path) = sample_guide_target {
            match open_workspace_internal_with_options(&target_path, None, false, stamp, state) {
                Ok(opened) => {
                    let (book_tags, reading_stats, active_bookmarks) =
                        collect_bootstrap_v140_fields(
                            state,
                            opened.document.as_ref().and_then(|d| d.path.as_deref()),
                        );
                    return Ok(BootstrapPayload {
                        session_epoch: stamp.session_epoch,
                        theme,
                        preferences,
                        window_mode: crate::window_mode::WindowModeSnapshot::default(),
                        close_behavior,
                        raw_html_policy,
                        annotation_storage,
                        auto_check_updates,
                        remember_window_bounds,
                        dictionary_info: None,
                        app_version,
                        install_kind,
                        platform,
                        is_mobile,
                        mobile_library_root: None,
                        tray_available,
                        recent_files: opened.recent_files,
                        favorite_files: favorite_files.clone(),
                        reading_progress: collect_reading_progress_map(state),
                        book_tags,
                        book_metadata: collect_book_metadata_map(state),
                        reading_stats,
                        active_bookmarks,
                        workspace: Some(opened.workspace),
                        workspaces: opened.workspaces,
                        unavailable_targets,
                        active_document: opened.document,
                        active_position: opened.position,
                        samples_available,
                        bootstrap_error,
                        consumed_launch_token,
                    });
                }
                Err(err) if err == STALE_REQUEST_ERR => return Err(err),
                Err(err) => {
                    if bootstrap_error.is_none() {
                        bootstrap_error = Some(err);
                    }
                }
            }
        }
    }

    if !restored_workspaces.is_empty() {
        let mut chosen: Option<(ActiveWorkspace, Option<String>)> = None;

        if let Some(active_str) = last_active_file.as_deref() {
            let active_path = Path::new(active_str);
            if !is_unc_path(active_path) && active_path.exists() {
                let canonical = canonical_display_path(active_path);
                if let Some(ws) = state.find_workspace_for_document(&canonical) {
                    chosen = Some((ws, Some(normalize_display_path(&canonical))));
                }
            }
        }

        if chosen.is_none() {
            if let Some(last) = last_target.as_ref() {
                let last_path = Path::new(&last.path);
                if let Some(ws) = restored_workspaces.iter().find(|ws| {
                    ws.snapshot.kind == last.kind
                        && paths_equal(Path::new(&ws.snapshot.root_path), last_path)
                }) {
                    chosen = Some((ws.clone(), ws.snapshot.initial_file.clone()));
                }
            }
        }

        if chosen.is_none() {
            let ws = restored_workspaces
                .iter()
                .find(|w| w.snapshot.initial_file.is_some())
                .unwrap_or(&restored_workspaces[0]);
            chosen = Some((ws.clone(), ws.snapshot.initial_file.clone()));
        }

        if let Some((active_ws, preferred_file)) = chosen {
            let dialect = state.current_dialect();
            let active_doc = match preferred_file.as_deref() {
                Some(fp) if !is_mobile && Path::new(fp).exists() => {
                    let target_path = Path::new(fp);
                    let saved_section = saved_section_for_path(state, target_path);
                    match read_document_in_scope_at_section(
                        target_path,
                        saved_section,
                        &active_ws.scope,
                        &dialect,
                    ) {
                        Ok(doc) => Some(doc),
                        Err(err) => {
                            if bootstrap_error.is_none() {
                                bootstrap_error = Some(err.to_string());
                            }
                            None
                        }
                    }
                }
                _ => None,
            };

            let mut session = state.session.lock().map_err(|e| e.to_string())?;
            if state.is_request_stale(stamp) {
                return Err(STALE_REQUEST_ERR.to_string());
            }
            session.workspaces = restored_workspaces;
            session.active = Some(active_ws.clone());
            session.active_format = active_doc.as_ref().map(|d| d.format);
            session.active_document_path = active_doc
                .as_ref()
                .and_then(|d| d.path.as_deref())
                .map(PathBuf::from);
            session.pending_relative_link = None;
            session.last_committed = stamp;
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope: active_ws.scope.clone(),
                active_format: session.active_format,
            }));

            let active_position = active_doc
                .as_ref()
                .and_then(|d| d.path.as_deref())
                .and_then(|p| session.store.get_position(p));
            let workspaces = snapshots_of(&session.workspaces);
            let recent_files = session.store.state().recent_files.clone();
            let favorite_files = session.store.state().favorite_files.clone();
            let reading_progress =
                collect_reading_progress_from_state(session.store.state(), &session.workspaces);
            let book_tags = session.store.state().book_tags.clone();
            let book_metadata = session.store.state().book_metadata.clone();
            let reading_stats = session.store.state().reading_stats.clone();
            let active_bookmarks = active_doc
                .as_ref()
                .and_then(|d| d.path.as_deref())
                .map(|p| session.store.get_bookmarks(p))
                .unwrap_or_default();
            drop(session);

            return Ok(BootstrapPayload {
                session_epoch: stamp.session_epoch,
                theme,
                preferences,
                window_mode: crate::window_mode::WindowModeSnapshot::default(),
                close_behavior,
                raw_html_policy,
                annotation_storage,
                auto_check_updates,
                remember_window_bounds,
                dictionary_info: None,
                app_version,
                install_kind,
                platform,
                is_mobile,
                mobile_library_root: None,
                tray_available,
                recent_files,
                favorite_files,
                reading_progress,
                book_tags,
                book_metadata,
                reading_stats,
                active_bookmarks,
                workspace: Some(active_ws.snapshot),
                workspaces,
                unavailable_targets,
                active_document: active_doc,
                active_position,
                samples_available,
                bootstrap_error,
                consumed_launch_token,
            });
        }
    }

    state.clear_active_workspace_if_current(stamp);
    let (book_tags, reading_stats, active_bookmarks) = collect_bootstrap_v140_fields(state, None);
    Ok(BootstrapPayload {
        session_epoch: stamp.session_epoch,
        theme,
        preferences,
        window_mode: crate::window_mode::WindowModeSnapshot::default(),
        close_behavior,
        raw_html_policy,
        annotation_storage,
        auto_check_updates,
        remember_window_bounds,
        dictionary_info: None,
        app_version,
        install_kind,
        platform,
        is_mobile,
        mobile_library_root: None,
        tray_available,
        recent_files,
        favorite_files,
        reading_progress: collect_reading_progress_map(state),
        book_tags,
        book_metadata: collect_book_metadata_map(state),
        reading_stats,
        active_bookmarks,
        workspace: None,
        workspaces: Vec::new(),
        unavailable_targets,
        active_document: None,
        active_position: None,
        samples_available,
        bootstrap_error,
        consumed_launch_token,
    })
}

#[tauri::command]
pub async fn pick_workspace_file(
    #[allow(unused_variables)] window: tauri::Window,
    #[allow(unused_variables)] mode: Option<OpenTargetMode>,
    app: AppHandle,
) -> Result<Option<u64>, String> {
    use tauri_plugin_dialog::DialogExt;

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut builder = app
        .dialog()
        .file()
        .add_filter(
            "支持的文档 (MD / HTML / Office / 表格 / TXT / EPUB / MOBI / AZW3 / PDF / CBZ)",
            reader_core::ALL_SUPPORTED_EXTENSIONS,
        )
        .add_filter("Markdown / MDX", &["md", "markdown", "mdown", "mkd", "mdx"])
        .add_filter("电子书 (EPUB / MOBI / AZW3)", &["epub", "mobi", "azw3"])
        .add_filter("漫画归档 (CBZ)", &["cbz"])
        .add_filter(
            "Office 文档 (DOCX / XLSX / PPTX)",
            &["docx", "xlsx", "pptx"],
        )
        .add_filter("Word 文档 (DOCX)", &["docx"])
        .add_filter("Excel 表格 (XLSX / CSV / TSV)", &["xlsx", "csv", "tsv"])
        .add_filter("PowerPoint 演示文稿 (PPTX)", &["pptx"])
        .add_filter("HTML 离线网页", &["html", "htm"])
        .add_filter("表格 (CSV / TSV)", &["csv", "tsv"])
        .add_filter("纯文本 / 日志 (TXT / LOG)", &["txt", "log"])
        .add_filter("PDF 文档", &["pdf"]);
    #[cfg(any(windows, target_os = "macos"))]
    {
        builder = builder.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(builder.blocking_pick_files())).await?;
    let Some(file_paths) = picked else {
        return Ok(None);
    };
    #[cfg(mobile)]
    let paths = {
        let app_clone = app.clone();
        run_blocking(move || {
            crate::mobile_io::import_picked_files(
                &app_clone,
                file_paths,
                mode == Some(OpenTargetMode::Import),
            )
        })
        .await?
    };
    #[cfg(desktop)]
    let paths = {
        let mut out = Vec::with_capacity(file_paths.len());
        for file_path in file_paths {
            out.push(file_path.into_path().map_err(|err| err.to_string())?);
        }
        out
    };
    if paths.is_empty() {
        return Ok(None);
    }
    let state = app.state::<AppState>();
    Ok(Some(state.authorize_targets(paths)))
}

#[cfg(desktop)]
#[tauri::command]
pub async fn pick_workspace_folder(
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<u64>, String> {
    use tauri_plugin_dialog::DialogExt;

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut builder = app.dialog().file();
    #[cfg(any(windows, target_os = "macos"))]
    {
        builder = builder.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(builder.blocking_pick_folder())).await?;
    let Some(folder_path) = picked else {
        return Ok(None);
    };
    let path = folder_path.into_path().map_err(|err| err.to_string())?;
    let state = app.state::<AppState>();
    Ok(Some(state.authorize_target(path)))
}

#[cfg(mobile)]
#[tauri::command]
pub async fn pick_workspace_folder(app: AppHandle) -> Result<Option<u64>, String> {
    use tauri_plugin_reed_android::ReedAndroidExt;

    let app_clone = app.clone();
    let picked = run_blocking(move || app_clone.reed_android().pick_saf_directory()).await?;
    let Some(listing) = picked else {
        return Ok(None);
    };
    let app_sync = app.clone();
    let summary =
        run_blocking(move || crate::mobile_io::sync_saf_tree_listing(&app_sync, &listing)).await?;
    let state = app.state::<AppState>();
    if summary.incomplete {
        use tauri_plugin_dialog::DialogExt;
        app.dialog().message("文件夹只完成了部分同步，已保留未列出的离线副本。请检查目录权限、文件数量和容量限制。").title("同步未完成").show(|_| {});
    }
    Ok(Some(state.authorize_targets(vec![summary.root_path])))
}

#[tauri::command]
pub async fn open_authorized_target(
    token: u64,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    mode: Option<OpenTargetMode>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = open_authorized_target_with_stamp(token, stamp, mode, &state)?;
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
        Ok(res)
    })
    .await
}

pub(crate) fn open_authorized_target_with_stamp(
    token: u64,
    stamp: RequestStamp,
    mode: Option<OpenTargetMode>,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    let mode = mode.unwrap_or(OpenTargetMode::Browse);
    // A second-instance / drag-drop open token must not swap the document while PrintToPdf
    // is capturing the current DOM. Checked before the token is consumed so it stays usable.
    ensure_pdf_export_navigation_allowed(state)?;
    let target_paths = state.take_authorized_targets(token);
    state.clear_pending_launch_target_if_token(token);
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    let Some(paths) = target_paths.filter(|p| !p.is_empty()) else {
        return Err("Target authorization expired or is invalid.".to_string());
    };
    check_pick_count(paths.len())?;
    // Limit recursive work before scanning, even when mixed with a large
    // selection of cheap single-file entries. The final check also accounts
    // for folders that were already on the shelf.
    if paths.len() > reader_core::MAX_OPENED_WORKSPACES {
        let folders: HashSet<_> = paths
            .iter()
            .filter(|p| !is_unc_path(p) && p.is_dir())
            .map(|p| path_compare_key_local(&normalize_display_path(&canonical_display_path(p))))
            .collect();
        reader_core::ShelfUsage {
            files: 0,
            folders: folders.len(),
        }
        .validate()?;
    }
    let preferred_file = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.state().last_active_file.clone()
    };

    if matches!(mode, OpenTargetMode::Import) {
        let mut imported: Vec<ActiveWorkspace> = Vec::new();
        let mut first_err: Option<String> = None;
        let mut valid = 0usize;
        for target_path in &paths {
            if state.is_request_stale(stamp) {
                return Err(STALE_REQUEST_ERR.to_string());
            }
            match open_target(target_path) {
                Ok(snapshot) => match WorkspaceScope::from_snapshot(&snapshot) {
                    Ok(scope) => {
                        valid += 1;
                        merge_workspace_into(&mut imported, ActiveWorkspace { scope, snapshot });
                    }
                    Err(err) => {
                        if first_err.is_none() {
                            first_err = Some(err.to_string());
                        }
                    }
                },
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err.to_string());
                    }
                }
            }
        }

        if imported.is_empty() {
            return Err(first_err.unwrap_or_else(|| "No valid targets to import.".to_string()));
        }

        let focused_ws = imported[0].clone();
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        ensure_pdf_export_navigation_allowed(state)?;

        let mut merged = session.workspaces.clone();
        for ws in imported.iter().rev() {
            merge_workspace_into(&mut merged, ws.clone());
        }
        check_shelf_capacity(&merged)?;
        let added = merged
            .iter()
            .filter(|ws| {
                !session.workspaces.iter().any(|old| {
                    old.snapshot.kind == ws.snapshot.kind
                        && paths_equal(
                            Path::new(&old.snapshot.root_path),
                            Path::new(&ws.snapshot.root_path),
                        )
                })
            })
            .count();
        let preserve_reader = session.active_document_path.is_some();
        let clears_ephemeral = session
            .ephemeral_workspace
            .as_ref()
            .map(|ephemeral| {
                let ephemeral_root = Path::new(&ephemeral.snapshot.root_path);
                imported.iter().any(|ws| {
                    let imported_root = Path::new(&ws.snapshot.root_path);
                    ephemeral_root == imported_root
                        || path_is_within(ephemeral_root, imported_root)
                        || path_is_within(imported_root, ephemeral_root)
                })
            })
            .unwrap_or(false);

        let catalog = merged_catalog(&session, &merged);
        let focused_ws = if focused_ws.snapshot.kind == WorkspaceKind::SingleFile {
            merged
                .iter()
                .find(|ws| folder_lists(ws, Path::new(&focused_ws.snapshot.root_path)))
                .cloned()
                .unwrap_or(focused_ws)
        } else {
            focused_ws
        };
        session
            .store
            .update_and_save(|persisted| {
                let previous_target = persisted.last_target.clone();
                persisted.opened_targets = catalog;
                persisted.last_target = if preserve_reader {
                    previous_target
                } else {
                    Some(WorkspaceTarget {
                        kind: focused_ws.snapshot.kind,
                        path: focused_ws.snapshot.root_path.clone(),
                    })
                };
            })
            .map_err(|err| err.to_string())?;

        session.workspaces = merged;
        if clears_ephemeral {
            session.ephemeral_workspace = None;
        }
        if !preserve_reader {
            session.active = Some(focused_ws.clone());
            session.pending_relative_link = None;
            session.active_format = None;
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope: focused_ws.scope.clone(),
                active_format: None,
            }));
        }
        // A shelf import must not change the primary resource root of the
        // displayed document, even if its single-file root was just promoted.
        session.last_committed = stamp;
        state.prune_secondary_scope(&session.workspaces);

        let unavailable_targets = unavailable_shelf_targets(&session);
        let reading_progress =
            collect_reading_progress_from_state(session.store.state(), &imported);
        let recent_files = session.store.state().recent_files.clone();
        let workspaces = snapshots_of(&session.workspaces);
        drop(session);

        for ws in &imported {
            state.clear_pending_launch_target_if_matches(Path::new(&ws.snapshot.root_path));
        }

        return Ok(OpenTargetResponse {
            workspace: focused_ws.snapshot,
            workspaces,
            document: None,
            position: None,
            recent_files,
            opened_file_explicitly: false,
            shelf_import: Some(ShelfImportSummary {
                requested: paths.len(),
                added,
                covered: valid - added,
                failed: paths.len() - valid,
                unavailable_targets,
                reading_progress,
            }),
        });
    }

    if paths.len() == 1 {
        return open_workspace_internal_with_options(
            &paths[0],
            preferred_file.as_deref(),
            false,
            stamp,
            state,
        );
    }

    // Multi-file/folder batch: scan all valid targets in memory first, then commit atomically
    // in one transaction so a single bad file cannot leave backend state diverged from UI.
    let existing_folders: Vec<ActiveWorkspace> = state
        .get_workspaces()
        .into_iter()
        .filter(|ws| ws.snapshot.kind == WorkspaceKind::Folder)
        .collect();
    let mut batch_folders: Vec<PathBuf> = Vec::new();
    for p in &paths {
        if !is_unc_path(p) && p.is_dir() {
            batch_folders.push(canonical_display_path(p));
        }
    }

    let mut valid_workspaces: Vec<ActiveWorkspace> = Vec::new();
    let mut first_err: Option<String> = None;
    let mut preferred_from_batch: Option<String> = None;
    let mut opened_file_explicitly = false;

    for target_path in &paths {
        if state.is_request_stale(stamp) {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        if !is_unc_path(target_path) && target_path.is_file() {
            opened_file_explicitly = true;
            let canon_file = canonical_display_path(target_path);
            let covered_by_batch = batch_folders.iter().any(|fr| {
                path_is_within(&canon_file, fr)
                    && !path_has_ignored_dir_relative_to(&canon_file, fr)
            });
            if covered_by_batch {
                if preferred_from_batch.is_none() {
                    preferred_from_batch = Some(normalize_display_path(&canon_file));
                }
                continue;
            }
            if let Some(covering_ws) = existing_folders
                .iter()
                .filter(|ws| {
                    let root = Path::new(&ws.snapshot.root_path);
                    ws.scope.allows_document(&canon_file)
                        && !path_has_ignored_dir_relative_to(&canon_file, root)
                        && root.is_dir()
                })
                .max_by_key(|ws| Path::new(&ws.snapshot.root_path).components().count())
            {
                let folder_root = PathBuf::from(&covering_ws.snapshot.root_path);
                if let Ok(snapshot) = open_target(&folder_root) {
                    if let Ok(scope) = WorkspaceScope::from_snapshot(&snapshot) {
                        if preferred_from_batch.is_none() {
                            preferred_from_batch = Some(normalize_display_path(&canon_file));
                        }
                        valid_workspaces = merge_workspace_list(
                            &valid_workspaces,
                            ActiveWorkspace { scope, snapshot },
                        );
                        continue;
                    }
                }
            }
        }
        match open_target(target_path) {
            Ok(snapshot) => match WorkspaceScope::from_snapshot(&snapshot) {
                Ok(scope) => {
                    valid_workspaces = merge_workspace_list(
                        &valid_workspaces,
                        ActiveWorkspace { scope, snapshot },
                    );
                }
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err.to_string());
                    }
                }
            },
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err.to_string());
                }
            }
        }
    }

    if valid_workspaces.is_empty() {
        return Err(first_err.unwrap_or_else(|| "No valid targets to open.".to_string()));
    }

    let focused_ws = valid_workspaces[0].clone();
    let single_file_focus = focused_ws.snapshot.kind == WorkspaceKind::SingleFile;
    let formal_workspaces: Vec<ActiveWorkspace> = valid_workspaces
        .iter()
        .filter(|ws| ws.snapshot.kind != WorkspaceKind::SingleFile)
        .cloned()
        .collect();
    let selected_file = preferred_from_batch
        .as_deref()
        .or(preferred_file.as_deref())
        .filter(|candidate| {
            !is_unc_path(Path::new(candidate))
                && Path::new(candidate).exists()
                && contains_file(&focused_ws.snapshot, candidate)
        })
        .map(str::to_string)
        .or_else(|| focused_ws.snapshot.initial_file.clone());

    let dialect = state.current_dialect();
    let document = match selected_file.as_deref() {
        Some(file_path) => {
            let target_path = Path::new(file_path);
            let saved_section = saved_section_for_path(state, target_path);
            Some(
                read_document_in_scope_at_section(
                    target_path,
                    saved_section,
                    &focused_ws.scope,
                    &dialect,
                )
                .map_err(|e| e.to_string())?,
            )
        }
        None => None,
    };

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    // Scanning/rendering a multi-file batch can take a while. Re-check the export guard while
    // holding the session lock so a PDF export that started in the meantime cannot be switched
    // away from its document between the entry check and this commit.
    ensure_pdf_export_navigation_allowed(state)?;

    let mut merged = session.workspaces.clone();
    for ws in formal_workspaces.iter().rev() {
        merge_workspace_into(&mut merged, ws.clone());
    }
    check_shelf_capacity(&merged)?;
    let focused_target = WorkspaceTarget {
        kind: focused_ws.snapshot.kind,
        path: focused_ws.snapshot.root_path.clone(),
    };

    let catalog = merged_catalog(&session, &merged);
    session
        .store
        .update_and_save(|persisted| {
            persisted.opened_targets = catalog;
            persisted.last_target = Some(focused_target.clone());
            if let Some(doc) = document.as_ref() {
                if let Some(doc_path) = doc.path.as_ref() {
                    let file_name = doc.file_name.clone().unwrap_or_else(|| doc.title.clone());
                    persisted.record_open_file(
                        doc_path.clone(),
                        doc.title.clone(),
                        file_name,
                        Some(&focused_target),
                    );
                }
            }
        })
        .map_err(|err| err.to_string())?;

    session.workspaces = merged;
    if single_file_focus {
        session.ephemeral_workspace = Some(focused_ws.clone());
    }
    session.active = Some(focused_ws.clone());
    session.active_format = document.as_ref().map(|d| d.format);
    session.active_document_path = document
        .as_ref()
        .and_then(|d| d.path.as_deref())
        .map(PathBuf::from);
    session.pending_relative_link = None;
    session.last_committed = stamp;
    state.sync_active_scope(Some(ActiveScopeSnapshot {
        scope: focused_ws.scope.clone(),
        active_format: session.active_format,
    }));
    state.prune_secondary_scope(&session.workspaces);

    let pos = document
        .as_ref()
        .and_then(|doc| doc.path.as_deref())
        .and_then(|p| session.store.get_position(p));
    let recent_files = session.store.state().recent_files.clone();
    let workspaces = snapshots_of(&session.workspaces);
    drop(session);

    for ws in &valid_workspaces {
        state.clear_pending_launch_target_if_matches(Path::new(&ws.snapshot.root_path));
    }

    Ok(OpenTargetResponse {
        workspace: focused_ws.snapshot,
        workspaces,
        document,
        position: pos,
        recent_files,
        opened_file_explicitly,
        shelf_import: None,
    })
}

#[tauri::command]
pub async fn open_sample_workspace(
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    let samples_dir = resolve_samples_dir(&app)
        .ok_or_else(|| "Sample workspace directory was not found.".to_string())?;
    run_blocking(move || {
        let state = app.state::<AppState>();
        let sample_target = resolve_sample_guide_target(&samples_dir);
        let res = open_workspace_internal_with_options(&sample_target, None, false, stamp, &state)?;
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn read_markdown_file(
    path: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ReadFileResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = read_markdown_file_with_stamp(&path, stamp, &state)?;
        sync_watcher_from_state(&app, &state, res.document.path.as_deref());
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn refresh_active_document(
    path: String,
    section_index: Option<usize>,
    tail_to_end: Option<bool>,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RenderedDocument, String> {
    let effective_section = if tail_to_end.unwrap_or(false) {
        Some(usize::MAX)
    } else {
        section_index
    };
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        refresh_active_document_with_stamp(&path, effective_section, stamp, &state)
    })
    .await
}

pub(crate) fn refresh_active_document_with_stamp(
    path: &str,
    section_index: Option<usize>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<RenderedDocument, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: false,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    // A promoted single file still serves images from its original parent.
    // Re-render against the same scope used by the primary asset protocol.
    let scope = state
        .get_active_scope()
        .filter(|scope| scope.allows_document(&canonical))
        .or_else(|| {
            state
                .find_workspace_for_document(&canonical)
                .map(|ws| ws.scope)
        })
        .ok_or_else(|| "No active workspace contains this document.".to_string())?;
    let dialect = state.current_dialect();
    let doc = read_document_in_scope_at_section(&canonical, section_index, &scope, &dialect)
        .map_err(|err| err.to_string())?;
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    if state.is_pdf_export_in_progress() {
        return Err(PDF_EXPORT_NAVIGATION_BLOCKED_ERR.to_string());
    }
    Ok(doc)
}

#[tauri::command]
pub async fn refresh_active_workspace(
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    from_watcher: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RefreshWorkspacesResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = if from_watcher.unwrap_or(false) {
            refresh_shelf_with_stamp(stamp, &state, true)?
        } else {
            refresh_active_workspace_with_stamp(stamp, &state)?
        };
        sync_watcher_from_state(&app, &state, None);
        Ok(res)
    })
    .await
}

pub(crate) fn refresh_active_workspace_with_stamp(
    stamp: RequestStamp,
    state: &AppState,
) -> Result<RefreshWorkspacesResponse, String> {
    refresh_shelf_with_stamp(stamp, state, false)
}

fn shelf_key(kind: WorkspaceKind, path: &str) -> (bool, String) {
    (kind == WorkspaceKind::Folder, path_compare_key_local(path))
}

fn unavailable_shelf_targets(session: &crate::state::SessionState) -> Vec<WorkspaceTarget> {
    let available: HashSet<_> = session
        .workspaces
        .iter()
        .map(|ws| shelf_key(ws.snapshot.kind, &ws.snapshot.root_path))
        .collect();
    session
        .store
        .state()
        .opened_targets
        .iter()
        .filter(|t| !available.contains(&shelf_key(t.kind, &t.path)))
        .cloned()
        .collect()
}

fn refresh_shelf_with_stamp(
    stamp: RequestStamp,
    state: &AppState,
    from_watcher: bool,
) -> Result<RefreshWorkspacesResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    // Automatic events refresh just the monitored roots. An explicit refresh
    // also retries offline catalog entries, even when no live scopes remain.
    let targets = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let mut targets = if from_watcher {
            live_roots(&session.workspaces, session.active_document_path.as_deref())
        } else {
            session.workspaces.iter().collect()
        }
        .into_iter()
        .map(|ws| WorkspaceTarget {
            kind: ws.snapshot.kind,
            path: ws.snapshot.root_path.clone(),
        })
        .collect::<Vec<_>>();
        if !from_watcher {
            targets.extend(unavailable_shelf_targets(&session));
        }
        targets
    };
    let mut refreshed = HashMap::with_capacity(targets.len());
    for target in targets {
        if state.is_request_stale(stamp) {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        let result = if shelf_target_status(&target) == ShelfTargetStatus::Ready {
            load_shelf_target(&target)
        } else {
            None
        };
        refreshed.insert(shelf_key(target.kind, &target.path), result);
    }

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    let mut merged = Vec::with_capacity(session.workspaces.len());
    for current in std::mem::take(&mut session.workspaces) {
        match refreshed.remove(&shelf_key(
            current.snapshot.kind,
            &current.snapshot.root_path,
        )) {
            Some(Some(next)) => merged.push(next),
            Some(None) => {}
            None => merged.push(current),
        }
    }
    // A concurrent close must win over a slow reconnect. Re-check membership
    // against the current persisted catalog, never an old copy from the client.
    for target in &session.store.state().opened_targets {
        if let Some(Some(next)) = refreshed.remove(&shelf_key(target.kind, &target.path)) {
            merged.push(next);
        }
    }
    let reading_progress = if from_watcher {
        HashMap::new()
    } else {
        collect_reading_progress_from_state(session.store.state(), &merged)
    };

    let prev_active_root = session
        .active
        .as_ref()
        .map(|a| (a.snapshot.kind, PathBuf::from(&a.snapshot.root_path)));
    let kept_active = prev_active_root.as_ref().and_then(|(kind, rp)| {
        merged
            .iter()
            .chain(session.ephemeral_workspace.iter())
            .find(|ws| {
                ws.snapshot.kind == *kind && paths_equal(Path::new(&ws.snapshot.root_path), rp)
            })
            .cloned()
    });
    // Import can promote the displayed standalone book into a folder. Its
    // rendered URLs remain relative to the original file until the next read.
    let kept_active = kept_active.or_else(|| {
        let current = session.active.as_ref()?;
        let path = session.active_document_path.as_deref()?;
        (current.snapshot.kind == WorkspaceKind::SingleFile
            && paths_equal(Path::new(&current.snapshot.root_path), path)
            && merged.iter().any(|ws| folder_lists(ws, path)))
        .then(|| current.clone())
    });
    let active_changed_ws = kept_active.is_none();
    let next_active = kept_active.or_else(|| merged.first().cloned());

    session.workspaces = merged;
    session.active = next_active.clone();
    if active_changed_ws {
        session.active_format = None;
        session.active_document_path = None;
        state.sync_active_scope(None);
    } else {
        state.sync_active_scope(next_active.as_ref().map(|cur| ActiveScopeSnapshot {
            scope: cur.scope.clone(),
            active_format: session.active_format,
        }));
    }
    state.prune_secondary_scope(&session.workspaces);

    Ok(RefreshWorkspacesResponse {
        workspace: next_active.map(|a| a.snapshot),
        workspaces: snapshots_of(&session.workspaces),
        unavailable_targets: unavailable_shelf_targets(&session),
        reading_progress,
    })
}

#[tauri::command]
pub async fn read_document_section(
    path: String,
    section_index: usize,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ReadFileResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = read_document_section_with_stamp(&path, section_index, stamp, &state)?;
        sync_watcher_from_state(&app, &state, res.document.path.as_deref());
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn open_relative_markdown(
    base_path: String,
    relative_href: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RelativeOpenResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = open_relative_markdown_with_stamp(&base_path, &relative_href, stamp, &state)?;
        if let RelativeOpenResponse::Opened { ref document, .. } = res {
            sync_watcher_from_state(&app, &state, document.path.as_deref());
        }
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn confirm_relative_markdown(
    token: u64,
    open_folder: bool,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<ConfirmRelativeResponse>, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    let stamp = state.register_request(session_epoch, request_seq);
    let (target_path, suggested_folder) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        let Some(item) = session.pending_relative_link.as_ref().filter(|item| {
            item.stamp.session_epoch == stamp.session_epoch && item.stamp.seq == token
        }) else {
            return Err(
                "Pending relative link confirmation expired or does not match.".to_string(),
            );
        };
        (item.target_path.clone(), item.suggested_folder.clone())
    };

    let prompt_message = if open_folder {
        format!(
            "即将切换工作区文件夹并读取外部文档：\n文件夹：{}\n目标文件：{}\n\n确认授权打开吗？",
            normalize_display_path(&suggested_folder),
            normalize_display_path(&target_path)
        )
    } else {
        format!(
            "即将以单文件模式授权打开外部文档：\n{}\n\n确认授权打开吗？",
            normalize_display_path(&target_path)
        )
    };

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .message(prompt_message)
        .title("确认切换阅读范围")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "允许打开".to_string(),
            "取消".to_string(),
        ));
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.parent(&window);
    }

    let approved = run_blocking(move || Ok(dialog.blocking_show())).await?;
    if !approved {
        let state = app.state::<AppState>();
        if let Ok(mut session) = state.session.lock() {
            let matches = session.pending_relative_link.as_ref().is_some_and(|item| {
                item.stamp.session_epoch == stamp.session_epoch && item.stamp.seq == token
            });
            if matches {
                session.pending_relative_link = None;
            }
        }
        return Ok(None);
    }

    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = confirm_relative_markdown_with_stamp(token, open_folder, stamp, &state)?;
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
        Ok(Some(res))
    })
    .await
}

#[tauri::command]
pub async fn open_recent_file(
    path: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = open_recent_file_with_stamp(&path, stamp, &state)?;
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
        Ok(res)
    })
    .await
}

#[tauri::command]
pub async fn save_reading_position(
    path: String,
    position: ReadingPosition,
    flush: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let save_seq = state.next_position_save_seq();
    let sync_disk = flush.unwrap_or(false);
    run_blocking(move || {
        let state = app.state::<AppState>();
        save_reading_position_with_seq(&path, position, sync_disk, save_seq, &state)
    })
    .await
}

pub(crate) fn save_reading_position_with_seq(
    path: &str,
    position: ReadingPosition,
    sync_disk: bool,
    save_seq: u64,
    state: &AppState,
) -> Result<(), String> {
    let canonical = match resolve_scoped_local_path_status(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )? {
        ScopedPathStatus::Present(p) => p,
        // An external volume may have been detached. Save only the position in app
        // state, using the previously opened path. Never recreate the missing file.
        ScopedPathStatus::MissingInScope => {
            let session = state.session.lock().map_err(|e| e.to_string())?;
            session
                .active_document_path
                .as_deref()
                .into_iter()
                .chain(
                    session
                        .store
                        .state()
                        .recent_files
                        .iter()
                        .map(|r| Path::new(&r.path)),
                )
                .find(|known| paths_equal(known, Path::new(path)))
                .map(Path::to_path_buf)
                .ok_or_else(|| "文档暂时不可用，请重新连接后重试保存进度。".to_string())?
        }
    };
    let canonical_str = normalize_display_path(&canonical);
    let key = position_seq_key(&canonical_str);
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if session
        .last_position_save_seq
        .get(&key)
        .copied()
        .unwrap_or(0)
        > save_seq
    {
        return Ok(());
    }
    if sync_disk {
        session
            .store
            .update_and_save(|persisted| persisted.save_position(&canonical_str, position))
            .map_err(|err| err.to_string())?;
    } else {
        session
            .store
            .update_and_save_relaxed(|persisted| persisted.save_position(&canonical_str, position))
            .map_err(|err| err.to_string())?;
    }
    session.record_position_seq(key, save_seq);
    Ok(())
}

fn position_seq_key(path: &str) -> String {
    let raw_path = Path::new(path);
    let normalized = if is_unc_path(raw_path) {
        normalize_display_path(raw_path)
    } else {
        normalize_display_path(&canonical_display_path(raw_path))
    }
    .replace('\\', "/");
    #[cfg(windows)]
    {
        normalized.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        normalized
    }
}

fn saved_section_for_path(state: &AppState, path: &Path) -> Option<usize> {
    let canonical = canonical_display_path(path);
    let key = normalize_display_path(&canonical);
    state
        .session
        .lock()
        .ok()
        .and_then(|guard| guard.store.get_position(&key))
        .and_then(|pos| pos.section_index)
}

pub(crate) fn read_markdown_file_with_stamp(
    path: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<ReadFileResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: false,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let owning = state
        .find_workspace_for_document(&canonical)
        .ok_or_else(|| "No active workspace contains this document.".to_string())?;

    let saved_section = saved_section_for_path(state, &canonical);
    let dialect = state.current_dialect();
    let document =
        read_document_in_scope_at_section(&canonical, saved_section, &owning.scope, &dialect)
            .map_err(|err| err.to_string())?;

    let (position, recent_files) = record_document_open(state, &document, &owning, stamp)?;

    Ok(ReadFileResponse {
        workspace: owning.snapshot,
        document,
        position,
        recent_files,
    })
}

pub(crate) fn read_document_section_with_stamp(
    path: &str,
    section_index: usize,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<ReadFileResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: false,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let owning = state
        .find_workspace_for_document(&canonical)
        .ok_or_else(|| "No active workspace contains this document.".to_string())?;

    let dialect = state.current_dialect();
    let document =
        read_document_in_scope_at_section(&canonical, Some(section_index), &owning.scope, &dialect)
            .map_err(|err| err.to_string())?;

    let actual_section = document
        .section
        .as_ref()
        .map(|s| s.index)
        .unwrap_or(section_index);
    let initial_heading = document
        .toc
        .iter()
        .find(|item| item.section_index == Some(actual_section))
        .map(|item| item.id.clone());

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let matches_owning = |cur: &ActiveWorkspace| {
        cur.snapshot.kind == owning.snapshot.kind
            && paths_equal(
                Path::new(&cur.snapshot.root_path),
                Path::new(&owning.snapshot.root_path),
            )
    };
    let still_present = session.workspaces.iter().any(matches_owning)
        || session
            .ephemeral_workspace
            .as_ref()
            .is_some_and(matches_owning);
    if !still_present {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    let doc_path = document
        .path
        .clone()
        .unwrap_or_else(|| normalize_display_path(&canonical));
    let next_pos = ReadingPosition {
        scroll_top: 0.0,
        scroll_ratio: 0.0,
        active_heading_id: initial_heading,
        section_index: document.section.as_ref().map(|s| s.index),
        section_total: document.section.as_ref().map(|s| s.total),
        page_offset_ratio: None,
        updated_at: 0,
    };

    let pos_seq = state.next_position_save_seq();
    session
        .store
        .update_and_save(|persisted| {
            persisted.save_position(&doc_path, next_pos);
        })
        .map_err(|err| err.to_string())?;
    session.record_position_seq(position_seq_key(&doc_path), pos_seq);

    session.active = Some(owning.clone());
    session.active_format = Some(document.format);
    session.active_document_path = document.path.as_deref().map(PathBuf::from);
    session.pending_relative_link = None;
    session.last_committed = stamp;
    state.sync_active_scope(Some(ActiveScopeSnapshot {
        scope: owning.scope.clone(),
        active_format: session.active_format,
    }));

    let position = session.store.get_position(&doc_path);
    let recent_files = session.store.state().recent_files.clone();
    Ok(ReadFileResponse {
        workspace: owning.snapshot,
        document,
        position,
        recent_files,
    })
}

pub(crate) fn open_relative_markdown_with_stamp(
    base_path: &str,
    relative_href: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<RelativeOpenResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let canonical_base = resolve_scoped_local_path(
        Path::new(base_path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: false,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let active = state
        .find_workspace_for_document(&canonical_base)
        .or_else(|| state.get_active_workspace())
        .ok_or_else(|| "No active workspace is open.".to_string())?;

    match inspect_relative_markdown(&canonical_base, relative_href, &active.scope)
        .map_err(|err| err.to_string())?
    {
        RelativeMarkdownResolution::InScope { path, fragment } => {
            let saved_section = if fragment.is_some() {
                None
            } else {
                saved_section_for_path(state, &path)
            };
            let dialect = state.current_dialect();
            let document =
                read_document_in_scope_at_section(&path, saved_section, &active.scope, &dialect)
                    .map_err(|err| err.to_string())?;
            let (position, recent_files) = record_document_open(state, &document, &active, stamp)?;

            Ok(RelativeOpenResponse::Opened {
                workspace: active.snapshot,
                document: Box::new(document),
                position,
                recent_files,
                fragment,
                block_id: None,
            })
        }
        RelativeMarkdownResolution::RequiresScopeSwitch {
            target_path,
            suggested_folder,
            fragment,
            single_file_mode,
        } => {
            // If another already-opened workspace contains the target file, open it seamlessly.
            if let Some(other_ws) = state.find_workspace_for_document(&target_path) {
                let saved_section = if fragment.is_some() {
                    None
                } else {
                    saved_section_for_path(state, &target_path)
                };
                let dialect = state.current_dialect();
                let document = read_document_in_scope_at_section(
                    &target_path,
                    saved_section,
                    &other_ws.scope,
                    &dialect,
                )
                .map_err(|err| err.to_string())?;
                let (position, recent_files) =
                    record_document_open(state, &document, &other_ws, stamp)?;
                return Ok(RelativeOpenResponse::Opened {
                    workspace: other_ws.snapshot,
                    document: Box::new(document),
                    position,
                    recent_files,
                    fragment,
                    block_id: None,
                });
            }

            let target_path_str = normalize_display_path(&target_path);
            let target_file_name = target_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| target_path_str.clone());
            let suggested_folder_str = normalize_display_path(&suggested_folder);
            let suggested_folder_name = suggested_folder
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| suggested_folder_str.clone());

            let mut session = state.session.lock().map_err(|e| e.to_string())?;
            if state.is_request_stale(stamp) || stamp < session.last_committed {
                return Err(STALE_REQUEST_ERR.to_string());
            }
            ensure_pdf_export_navigation_allowed(state)?;

            session.pending_relative_link = Some(PendingRelativeLink {
                stamp,
                target_path,
                suggested_folder,
                fragment: fragment.clone(),
            });

            Ok(RelativeOpenResponse::RequiresConfirmation {
                token: stamp.seq,
                target_path: target_path_str,
                target_file_name,
                suggested_folder: suggested_folder_str,
                suggested_folder_name,
                fragment,
                single_file_mode,
            })
        }
    }
}

pub(crate) fn confirm_relative_markdown_with_stamp(
    token: u64,
    open_folder: bool,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<ConfirmRelativeResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let pending = {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        ensure_pdf_export_navigation_allowed(state)?;
        let matches = session.pending_relative_link.as_ref().is_some_and(|item| {
            item.stamp.session_epoch == stamp.session_epoch && item.stamp.seq == token
        });
        if !matches {
            return Err(
                "Pending relative link confirmation expired or does not match.".to_string(),
            );
        }
        session.pending_relative_link.take().expect("checked above")
    };

    let target_str = normalize_display_path(&pending.target_path);
    let open_root = if open_folder {
        pending.suggested_folder.as_path()
    } else {
        pending.target_path.as_path()
    };

    let opened =
        open_workspace_internal_with_options(open_root, Some(&target_str), false, stamp, state)?;

    Ok(ConfirmRelativeResponse {
        workspace: opened.workspace,
        workspaces: opened.workspaces,
        document: opened.document,
        position: opened.position,
        recent_files: opened.recent_files,
        fragment: pending.fragment,
    })
}

pub(crate) fn open_recent_file_with_stamp(
    path: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let recent_entry = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.find_recent(path)
    };

    let recent_entry =
        recent_entry.ok_or_else(|| format!("File is not in recent reading history: {path}"))?;

    let target_file = Path::new(&recent_entry.path);
    if is_unc_path(target_file) {
        return Err(format!(
            "Network (UNC) or device paths are not supported: {}",
            recent_entry.path
        ));
    }
    let target_sym = fs::symlink_metadata(target_file)
        .map_err(|_| format!("Recent file no longer exists: {}", recent_entry.path))?;
    if target_sym.file_type().is_symlink() || !target_sym.is_file() {
        return Err("出于安全考虑，不支持打开符号链接或非普通文件。".to_string());
    }

    let canonical_target = canonicalize_local_path(target_file).map_err(|err| err.to_string())?;
    if is_unc_path(&canonical_target) {
        return Err(format!(
            "Network (UNC) or device paths are not supported: {}",
            recent_entry.path
        ));
    }
    if path_has_reparse_point_component(target_file)
        || !paths_equal(&canonical_target, Path::new(&recent_entry.path))
    {
        return Err("最近记录路径已变化或经过重解析点，已拒绝打开。".to_string());
    }
    let canonical_target_str = normalize_display_path(&canonical_target);

    if let Some(owning) = state.find_workspace_for_document(&canonical_target) {
        if Path::new(&owning.snapshot.root_path).exists() {
            let saved_section = saved_section_for_path(state, &canonical_target);
            let dialect = state.current_dialect();
            let document = read_document_in_scope_at_section(
                &canonical_target,
                saved_section,
                &owning.scope,
                &dialect,
            )
            .map_err(|err| err.to_string())?;
            let (position, recent_files) = record_document_open(state, &document, &owning, stamp)?;
            let workspaces = snapshots_of(&state.get_workspaces());
            return Ok(OpenTargetResponse {
                workspace: owning.snapshot,
                workspaces,
                document: Some(document),
                position,
                recent_files,
                opened_file_explicitly: true,
                shelf_import: None,
            });
        }
    }

    if recent_entry.workspace_kind == Some(WorkspaceKind::Folder) {
        if let Some(root_str) = recent_entry.workspace_root.as_deref() {
            let root_path = Path::new(root_str);
            if !is_unc_path(root_path)
                && fs::symlink_metadata(root_path)
                    .is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir())
            {
                if let Ok(candidate_ws) = open_target(root_path) {
                    if contains_file(&candidate_ws, &canonical_target_str) {
                        match open_workspace_internal_with_options(
                            root_path,
                            Some(&canonical_target_str),
                            false,
                            stamp,
                            state,
                        ) {
                            Ok(opened) => {
                                if opened
                                    .document
                                    .as_ref()
                                    .and_then(|d| d.path.as_deref())
                                    .is_some_and(|p| paths_equal(Path::new(p), &canonical_target))
                                {
                                    return Ok(opened);
                                }
                            }
                            Err(err) if err == STALE_REQUEST_ERR => return Err(err),
                            Err(_) => {}
                        }
                    }
                }
            }
        }
    }

    open_workspace_internal_with_options(
        target_file,
        Some(&canonical_target_str),
        false,
        stamp,
        state,
    )
}

fn record_document_open(
    state: &AppState,
    document: &RenderedDocument,
    expected_workspace: &ActiveWorkspace,
    stamp: RequestStamp,
) -> Result<(Option<ReadingPosition>, Vec<RecentEntry>), String> {
    ensure_pdf_export_navigation_allowed(state)?;
    let target = WorkspaceTarget {
        kind: expected_workspace.snapshot.kind,
        path: expected_workspace.snapshot.root_path.clone(),
    };

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let matches_expected = |ws: &ActiveWorkspace| {
        ws.snapshot.kind == expected_workspace.snapshot.kind
            && paths_equal(
                Path::new(&ws.snapshot.root_path),
                Path::new(&expected_workspace.snapshot.root_path),
            )
    };
    let still_present = session.workspaces.iter().any(matches_expected)
        || session
            .ephemeral_workspace
            .as_ref()
            .is_some_and(matches_expected);
    if !still_present {
        return Err(STALE_REQUEST_ERR.to_string());
    }

    session
        .store
        .update_and_save(|persisted| {
            persisted.last_target = Some(target.clone());
            if let Some(doc_path) = document.path.as_ref() {
                let file_name = document
                    .file_name
                    .clone()
                    .unwrap_or_else(|| document.title.clone());
                persisted.record_open_file(
                    doc_path.clone(),
                    document.title.clone(),
                    file_name,
                    Some(&target),
                );
            }
        })
        .map_err(|err| err.to_string())?;

    session.active = Some(expected_workspace.clone());
    session.active_format = Some(document.format);
    session.active_document_path = document.path.as_deref().map(PathBuf::from);
    session.pending_relative_link = None;
    session.last_committed = stamp;
    state.sync_active_scope(Some(ActiveScopeSnapshot {
        scope: expected_workspace.scope.clone(),
        active_format: session.active_format,
    }));

    let pos = document
        .path
        .as_deref()
        .and_then(|p| session.store.get_position(p));
    let recent = session.store.state().recent_files.clone();
    Ok((pos, recent))
}

#[cfg(test)]
pub(crate) fn open_workspace_internal_with_stamp(
    path: &Path,
    preferred_file: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    open_workspace_internal_with_options(path, preferred_file, true, stamp, state)
}

pub(crate) fn open_workspace_internal_with_options(
    target_path: &Path,
    preferred_file: Option<&str>,
    persist_to_shelf: bool,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    // If opening a single file that already lives inside an opened Folder workspace, reuse the deepest covering folder.
    if !is_unc_path(target_path) && target_path.exists() && target_path.is_file() {
        let canonical_file = canonical_display_path(target_path);
        let covering_folder = state
            .get_workspaces()
            .into_iter()
            .filter(|ws| {
                let root = Path::new(&ws.snapshot.root_path);
                folder_lists(ws, &canonical_file)
                    && !path_has_ignored_dir_relative_to(&canonical_file, root)
                    && root.is_dir()
            })
            .max_by_key(|ws| Path::new(&ws.snapshot.root_path).components().count());
        if let Some(folder_ws) = covering_folder {
            let folder_root = PathBuf::from(&folder_ws.snapshot.root_path);
            let refreshed = open_target(&folder_root).map_err(|err| err.to_string())?;
            let scope = WorkspaceScope::from_snapshot(&refreshed).map_err(|err| err.to_string())?;
            let canonical_file_str = normalize_display_path(&canonical_file);
            let saved_section = saved_section_for_path(state, &canonical_file);
            let dialect = state.current_dialect();
            let document =
                read_document_in_scope_at_section(&canonical_file, saved_section, &scope, &dialect)
                    .map_err(|e| e.to_string())?;

            let target = WorkspaceTarget {
                kind: refreshed.kind,
                path: refreshed.root_path.clone(),
            };
            let active_ws = ActiveWorkspace {
                scope: scope.clone(),
                snapshot: refreshed.clone(),
            };

            let mut session = state.session.lock().map_err(|e| e.to_string())?;
            if state.is_request_stale(stamp) || stamp < session.last_committed {
                return Err(STALE_REQUEST_ERR.to_string());
            }
            ensure_pdf_export_navigation_allowed(state)?;

            let merged = merge_workspace_list(&session.workspaces, active_ws.clone());
            let catalog = merged_catalog(&session, &merged);
            session
                .store
                .update_and_save(|persisted| {
                    persisted.opened_targets = catalog;
                    persisted.last_target = Some(target.clone());
                    let file_name = document
                        .file_name
                        .clone()
                        .unwrap_or_else(|| document.title.clone());
                    persisted.record_open_file(
                        document
                            .path
                            .clone()
                            .unwrap_or_else(|| canonical_file_str.clone()),
                        document.title.clone(),
                        file_name,
                        Some(&target),
                    );
                })
                .map_err(|err| err.to_string())?;

            session.workspaces = merged;
            let clear_ephemeral = match session.ephemeral_workspace.as_ref() {
                Some(ws) => {
                    ws.snapshot.root_path == refreshed.root_path
                        || (refreshed.kind == WorkspaceKind::Folder
                            && scope.allows_document(Path::new(&ws.snapshot.root_path)))
                }
                None => false,
            };
            if clear_ephemeral {
                session.ephemeral_workspace = None;
            }
            state.prune_secondary_scope(&session.workspaces);
            session.active = Some(active_ws);
            session.active_format = Some(document.format);
            session.active_document_path = document.path.as_deref().map(PathBuf::from);
            session.pending_relative_link = None;
            session.last_committed = stamp;
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope,
                active_format: session.active_format,
            }));

            let pos = document
                .path
                .as_deref()
                .and_then(|p| session.store.get_position(p));
            let recent_files = session.store.state().recent_files.clone();
            let workspaces = snapshots_of(&session.workspaces);
            drop(session);

            state.clear_pending_launch_target_if_matches(&canonical_file);
            return Ok(OpenTargetResponse {
                workspace: refreshed,
                workspaces,
                document: Some(document),
                position: pos,
                recent_files,
                opened_file_explicitly: true,
                shelf_import: None,
            });
        }
    }

    let workspace = open_target(target_path).map_err(|err| err.to_string())?;
    let scope = WorkspaceScope::from_snapshot(&workspace).map_err(|err| err.to_string())?;

    let preferred_selected = preferred_file
        .filter(|candidate| {
            let candidate_path = Path::new(candidate);
            !is_unc_path(candidate_path)
                && candidate_path.exists()
                && contains_file(&workspace, candidate)
        })
        .map(|candidate| candidate.to_string());
    let selected_file = preferred_selected.or_else(|| workspace.initial_file.clone());

    let dialect = state.current_dialect();
    let document = match selected_file.as_deref() {
        Some(file_path) => {
            let target_path = Path::new(file_path);
            let saved_section = saved_section_for_path(state, target_path);
            Some(
                read_document_in_scope_at_section(target_path, saved_section, &scope, &dialect)
                    .map_err(|e| e.to_string())?,
            )
        }
        None => None,
    };

    let target = WorkspaceTarget {
        kind: workspace.kind,
        path: workspace.root_path.clone(),
    };
    let active_ws = ActiveWorkspace {
        scope: scope.clone(),
        snapshot: workspace.clone(),
    };

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let has_existing_single_file_override = session.workspaces.iter().any(|ws| {
        ws.snapshot.kind == WorkspaceKind::SingleFile
            && ws.snapshot.root_path == workspace.root_path
    });
    let use_ephemeral_workspace = !persist_to_shelf
        && workspace.kind == WorkspaceKind::SingleFile
        && !has_existing_single_file_override;
    let merged = if use_ephemeral_workspace {
        None
    } else {
        let next = merge_workspace_list(&session.workspaces, active_ws.clone());
        check_shelf_capacity(&next)?;
        Some(next)
    };

    let catalog = merged
        .as_deref()
        .map(|roots| merged_catalog(&session, roots));
    session
        .store
        .update_and_save(|persisted| {
            if let Some(targets) = catalog {
                persisted.opened_targets = targets;
                persisted.last_target = Some(target.clone());
            }
            if let Some(doc) = document.as_ref() {
                if let Some(doc_path) = doc.path.as_ref() {
                    let file_name = doc.file_name.clone().unwrap_or_else(|| doc.title.clone());
                    persisted.record_open_file(
                        doc_path.clone(),
                        doc.title.clone(),
                        file_name,
                        Some(&target),
                    );
                }
            }
        })
        .map_err(|err| err.to_string())?;

    if let Some(merged) = merged {
        session.workspaces = merged;
        let clear_ephemeral = match session.ephemeral_workspace.as_ref() {
            Some(ws) => {
                ws.snapshot.root_path == workspace.root_path
                    || (workspace.kind == WorkspaceKind::Folder
                        && scope.allows_document(Path::new(&ws.snapshot.root_path)))
            }
            None => false,
        };
        if clear_ephemeral {
            session.ephemeral_workspace = None;
        }
    } else {
        session.ephemeral_workspace = Some(active_ws.clone());
    }
    session.active = Some(active_ws);
    session.active_format = document.as_ref().map(|d| d.format);
    session.active_document_path = document
        .as_ref()
        .and_then(|d| d.path.as_deref())
        .map(PathBuf::from);
    session.pending_relative_link = None;
    session.last_committed = stamp;
    state.sync_active_scope(Some(ActiveScopeSnapshot {
        scope,
        active_format: session.active_format,
    }));
    state.prune_secondary_scope(&session.workspaces);

    let pos = document
        .as_ref()
        .and_then(|doc| doc.path.as_deref())
        .and_then(|p| session.store.get_position(p));
    let recent_files = session.store.state().recent_files.clone();
    let workspaces = snapshots_of(&session.workspaces);
    drop(session);

    state.clear_pending_launch_target_if_matches(Path::new(&workspace.root_path));

    let opened_file_explicitly = workspace.kind == WorkspaceKind::SingleFile;
    Ok(OpenTargetResponse {
        workspace,
        workspaces,
        document,
        position: pos,
        recent_files,
        opened_file_explicitly,
        shelf_import: None,
    })
}

#[tauri::command]
pub async fn close_workspace_root(
    root_path: String,
    active_path: Option<String>,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FileMutationResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res =
            close_workspace_root_with_stamp(&root_path, active_path.as_deref(), stamp, &state)?;
        let next_active_doc = if res.active_changed {
            res.document.as_ref().and_then(|d| d.path.as_deref())
        } else {
            active_path.as_deref()
        };
        sync_watcher_from_state(&app, &state, next_active_doc);
        Ok(res)
    })
    .await
}

pub(crate) fn close_workspace_root_with_stamp(
    root_path: &str,
    active_path: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<FileMutationResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    let raw_root = Path::new(root_path);
    if is_unc_path(raw_root) {
        return Err("不支持操作网络路径或设备路径。".to_string());
    }
    let target_root = canonical_display_path(raw_root);
    let active_canon = active_path
        .filter(|s| !s.is_empty())
        .map(Path::new)
        .filter(|p| !is_unc_path(p))
        .map(canonical_display_path);

    let (remaining, removed_active, recent_files, favorite_files) = {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        ensure_pdf_export_navigation_allowed(state)?;

        let removed_ws = session
            .workspaces
            .iter()
            .find(|ws| paths_equal(Path::new(&ws.snapshot.root_path), &target_root))
            .cloned();

        let remaining: Vec<ActiveWorkspace> = session
            .workspaces
            .iter()
            .filter(|ws| !paths_equal(Path::new(&ws.snapshot.root_path), &target_root))
            .cloned()
            .collect();

        let removed_active = session
            .active
            .as_ref()
            .is_some_and(|a| paths_equal(Path::new(&a.snapshot.root_path), &target_root))
            || active_canon.as_ref().is_some_and(|ap_canon| {
                removed_ws
                    .as_ref()
                    .is_some_and(|ws| ws.scope.allows_document(ap_canon))
                    && !remaining
                        .iter()
                        .any(|ws| ws.scope.allows_document(ap_canon))
            });

        // Persist BEFORE mutating in-memory `session.workspaces` so save failures roll back cleanly.
        session
            .store
            .update_and_save(|persisted| {
                persisted.remove_opened_target(root_path);
                if removed_active {
                    persisted.last_active_file = None;
                }
            })
            .map_err(|err| err.to_string())?;

        session.workspaces = remaining.clone();
        state.prune_secondary_scope(&remaining);
        if removed_active {
            session.active = None;
            session.active_format = None;
            session.active_document_path = None;
            session.pending_relative_link = None;
            state.sync_active_scope(None);
        }
        session.last_committed = stamp;
        (
            remaining,
            removed_active,
            session.store.state().recent_files.clone(),
            session.store.state().favorite_files.clone(),
        )
    };

    if !removed_active {
        let current_active = state.get_active_workspace().map(|a| a.snapshot);
        return Ok(FileMutationResponse {
            workspace: current_active,
            workspaces: snapshots_of(&remaining),
            recent_files,
            favorite_files,
            active_changed: false,
            document: None,
            position: None,
            renamed_path: None,
            warning: None,
        });
    }

    let fallback_ws = remaining
        .iter()
        .find(|w| w.snapshot.initial_file.is_some())
        .or_else(|| remaining.first())
        .cloned();

    let (next_doc, next_pos) = if let Some(ref ws) = fallback_ws {
        if let Some(ref fp) = ws.snapshot.initial_file {
            let target_file = Path::new(fp);
            if !is_unc_path(target_file) && target_file.exists() {
                let saved_section = saved_section_for_path(state, target_file);
                let dialect = state.current_dialect();
                let doc = read_document_in_scope_at_section(
                    target_file,
                    saved_section,
                    &ws.scope,
                    &dialect,
                )
                .ok();
                let pos = doc.as_ref().and_then(|d| {
                    d.path.as_deref().and_then(|p| {
                        state
                            .session
                            .lock()
                            .ok()
                            .and_then(|g| g.store.get_position(p))
                    })
                });
                (doc, pos)
            } else {
                (None, None)
            }
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        // A newer navigation took over while we were reading the fallback doc.
        return Ok(FileMutationResponse {
            workspace: session.active.as_ref().map(|a| a.snapshot.clone()),
            workspaces: snapshots_of(&session.workspaces),
            recent_files: session.store.state().recent_files.clone(),
            favorite_files: session.store.state().favorite_files.clone(),
            active_changed: false,
            document: None,
            position: None,
            renamed_path: None,
            warning: None,
        });
    }

    let verified_fallback = fallback_ws.filter(|fb| {
        session.workspaces.iter().any(|ws| {
            ws.snapshot.kind == fb.snapshot.kind
                && paths_equal(
                    Path::new(&ws.snapshot.root_path),
                    Path::new(&fb.snapshot.root_path),
                )
        })
    });
    let commit_doc = if verified_fallback.is_some() {
        next_doc
    } else {
        None
    };

    let _ = session.store.update_and_save(|persisted| {
        persisted.last_target = verified_fallback.as_ref().map(|ws| WorkspaceTarget {
            kind: ws.snapshot.kind,
            path: ws.snapshot.root_path.clone(),
        });
        persisted.last_active_file = commit_doc.as_ref().and_then(|d| d.path.clone());
    });

    session.active = verified_fallback.clone();
    session.active_format = commit_doc.as_ref().map(|d| d.format);
    session.active_document_path = commit_doc
        .as_ref()
        .and_then(|d| d.path.as_deref())
        .map(PathBuf::from);
    session.pending_relative_link = None;
    state.sync_active_scope(verified_fallback.as_ref().map(|ws| ActiveScopeSnapshot {
        scope: ws.scope.clone(),
        active_format: session.active_format,
    }));

    let pos_out = if commit_doc.is_some() { next_pos } else { None };
    Ok(FileMutationResponse {
        workspace: verified_fallback.map(|w| w.snapshot),
        workspaces: snapshots_of(&session.workspaces),
        recent_files: session.store.state().recent_files.clone(),
        favorite_files: session.store.state().favorite_files.clone(),
        active_changed: true,
        document: commit_doc,
        position: pos_out,
        renamed_path: None,
        warning: None,
    })
}

#[cfg(test)]
pub(crate) fn open_workspace_internal(
    path: &Path,
    preferred_file: Option<&str>,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(None, None);
    open_workspace_internal_with_stamp(path, preferred_file, stamp, state)
}

#[cfg(test)]
pub(crate) fn read_markdown_file_impl(
    path: &str,
    state: &AppState,
) -> Result<ReadFileResponse, String> {
    let stamp = state.register_request(None, None);
    read_markdown_file_with_stamp(path, stamp, state)
}

#[cfg(test)]
pub(crate) fn open_relative_markdown_impl(
    base_path: &str,
    relative_href: &str,
    state: &AppState,
) -> Result<RelativeOpenResponse, String> {
    let stamp = state.register_request(None, None);
    open_relative_markdown_with_stamp(base_path, relative_href, stamp, state)
}

pub(crate) fn validate_external_editor_target(
    path: &str,
    state: &AppState,
) -> Result<(PathBuf, DocumentFormat), String> {
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: "目标文档不在当前已打开工作区、收藏或最近阅读记录中，或不可打开。",
        },
    )?;
    let Some(format) = DocumentFormat::from_path(&canonical) else {
        return Err("仅支持在外部应用中打开受支持的文档文件。".to_string());
    };
    let display = normalize_display_path(&canonical);
    if display.chars().any(|ch| ch.is_control()) {
        return Err("路径包含非法控制字符。".to_string());
    }
    Ok((canonical, format))
}

#[cfg(windows)]
fn read_registry_string_value(
    root: windows_sys::Win32::System::Registry::HKEY,
    subkey: &str,
    value_name: Option<&str>,
) -> Option<String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ,
    };

    let subkey_wide: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let mut hkey: HKEY = std::ptr::null_mut();
    // SAFETY: `subkey_wide` is null-terminated UTF-16 and `hkey` is initialized on success.
    let status = unsafe { RegOpenKeyExW(root, subkey_wide.as_ptr(), 0, KEY_READ, &mut hkey) };
    if status != 0 || hkey.is_null() {
        return None;
    }

    let value_wide: Option<Vec<u16>> =
        value_name.map(|name| name.encode_utf16().chain(std::iter::once(0)).collect());
    let value_ptr = value_wide
        .as_ref()
        .map_or(std::ptr::null(), |buf| buf.as_ptr());

    let mut value_type: u32 = 0;
    let mut byte_len: u32 = 0;
    // SAFETY: Queries required buffer size for the registry value under an open `hkey`.
    let probe = unsafe {
        RegQueryValueExW(
            hkey,
            value_ptr,
            std::ptr::null_mut(),
            &mut value_type,
            std::ptr::null_mut(),
            &mut byte_len,
        )
    };
    if probe != 0
        || !matches!(value_type, REG_SZ | REG_EXPAND_SZ)
        || byte_len == 0
        || byte_len > 8192
    {
        // SAFETY: Matches the successful `RegOpenKeyExW` call.
        unsafe { RegCloseKey(hkey) };
        return None;
    }

    let u16_len = (byte_len as usize).div_ceil(2);
    let mut buf = vec![0u16; u16_len];
    let mut actual_bytes = (u16_len * 2) as u32;
    // SAFETY: `buf` holds at least `actual_bytes` writable bytes.
    let read_status = unsafe {
        RegQueryValueExW(
            hkey,
            value_ptr,
            std::ptr::null_mut(),
            &mut value_type,
            buf.as_mut_ptr() as *mut u8,
            &mut actual_bytes,
        )
    };
    // SAFETY: Matches the successful `RegOpenKeyExW` call.
    unsafe { RegCloseKey(hkey) };

    if read_status != 0 {
        return None;
    }

    let written_u16 = (actual_bytes as usize) / 2;
    let slice = &buf[..written_u16.min(buf.len())];
    let trimmed = slice
        .iter()
        .position(|&u| u == 0)
        .map_or(slice, |idx| &slice[..idx]);
    let s = String::from_utf16_lossy(trimmed).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(windows)]
fn is_windows_default_handler_reed(canonical: &Path) -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER};

    let Some(ext) = canonical.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext_lower = ext.to_ascii_lowercase();
    let user_choice_key = format!(
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.{ext_lower}\UserChoice"
    );
    let prog_id = read_registry_string_value(HKEY_CURRENT_USER, &user_choice_key, Some("ProgId"))
        .or_else(|| read_registry_string_value(HKEY_CLASSES_ROOT, &format!(".{ext_lower}"), None));

    let Some(prog_id) = prog_id else {
        return false;
    };
    if prog_id.to_ascii_lowercase().starts_with("reed.") {
        return true;
    }
    let command_key = format!(r"{prog_id}\shell\open\command");
    read_registry_string_value(HKEY_CLASSES_ROOT, &command_key, None)
        .is_some_and(|cmd| cmd.to_ascii_lowercase().contains("reed.exe"))
}

#[cfg(windows)]
fn open_windows_external_url(url: &str) -> Result<(), String> {
    // 1. Prefer NULL verb (Windows recommended default protocol handler).
    let null_res = shell_execute_verb_optional(None, url);
    if null_res > 32 {
        return Ok(());
    }

    // 2. Fallback to explicit "open" verb.
    let open_res = shell_execute_verb_on_path("open", url);
    if open_res > 32 {
        return Ok(());
    }

    // No explorer.exe fallback: ShellExecuteEx re-parses unquoted URL characters
    // (`,`, `/`, `=`) as switches/separators, and spawning bare `explorer.exe`
    // resolves through the current directory/PATH. Report failure instead.
    Err(format!(
        "Failed to open URL in system browser (ShellExecute codes {null_res}/{open_res})."
    ))
}

#[cfg(windows)]
fn shell_execute_verb_on_path(verb: &str, display_path: &str) -> isize {
    shell_execute_verb_optional(Some(verb), display_path)
}

#[cfg(windows)]
fn shell_execute_verb_optional(verb: Option<&str>, target: &str) -> isize {
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    const RPC_E_CHANGED_MODE_HR: i32 = 0x8001_0106_u32 as i32;

    let perform = |v: Option<&str>, p: &str| -> isize {
        let verb_wide: Option<Vec<u16>> =
            v.map(|verb| verb.encode_utf16().chain(std::iter::once(0)).collect());
        let path_wide: Vec<u16> = p.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `path_wide` and, when present, `verb_wide` are null-terminated UTF-16 buffers.
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb_wide.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                path_wide.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            ) as isize
        }
    };

    // SAFETY: Initializes COM in STA mode on this blocking thread and cleans up when successful.
    let hr = unsafe {
        CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    if hr == RPC_E_CHANGED_MODE_HR {
        let verb_owned = verb.map(str::to_string);
        let path_owned = target.to_string();
        return std::thread::spawn(move || {
            // SAFETY: Fresh thread has no COM apartment initialized yet.
            let thread_hr = unsafe {
                CoInitializeEx(
                    std::ptr::null(),
                    (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
                )
            };
            if thread_hr < 0 {
                return 0;
            }
            let res = perform(verb_owned.as_deref(), &path_owned);
            // SAFETY: Matches successful `CoInitializeEx` on this thread.
            unsafe { CoUninitialize() };
            res
        })
        .join()
        .unwrap_or(0);
    }
    if hr < 0 {
        return 0;
    }
    let result = perform(verb, target);
    // SAFETY: Matches the successful `CoInitializeEx` call above.
    unsafe { CoUninitialize() };
    result
}

#[cfg(windows)]
fn spawn_known_windows_text_editor(display_path: &str) -> Result<(), String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local_app_data)
                .join("Programs")
                .join("Microsoft VS Code")
                .join("Code.exe"),
        );
    }
    if let Some(prog_files) = std::env::var_os("ProgramFiles") {
        let pf = PathBuf::from(prog_files);
        candidates.push(pf.join("Microsoft VS Code").join("Code.exe"));
        candidates.push(pf.join("Notepad++").join("notepad++.exe"));
    }
    if let Some(prog_files_x86) = std::env::var_os("ProgramFiles(x86)") {
        candidates.push(
            PathBuf::from(prog_files_x86)
                .join("Notepad++")
                .join("notepad++.exe"),
        );
    }
    if let Some(sys_root) = std::env::var_os("SystemRoot") {
        candidates.push(PathBuf::from(sys_root).join("System32").join("notepad.exe"));
    }

    for exe in candidates {
        if exe.is_file() {
            let mut child = std::process::Command::new(exe)
                .arg(display_path)
                .spawn()
                .map_err(|err| format!("无法启动外部编辑器：{err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(());
        }
    }

    Err("未找到可用的外部文本编辑器，请先在系统中关联编辑器。".to_string())
}

#[tauri::command]
pub async fn open_in_external_editor(path: String, app: AppHandle) -> Result<(), String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let (canonical, format) = validate_external_editor_target(&path, &state)?;
        let display_path = normalize_display_path(&canonical);

        #[cfg(windows)]
        {
            if format == DocumentFormat::Html {
                if shell_execute_verb_on_path("edit", &display_path) > 32 {
                    return Ok(());
                }
                return spawn_known_windows_text_editor(&display_path);
            }
            let handler_is_reed = is_windows_default_handler_reed(&canonical);
            if !handler_is_reed && shell_execute_verb_on_path("open", &display_path) > 32 {
                return Ok(());
            }
            match format {
                DocumentFormat::Markdown
                | DocumentFormat::PlainText
                | DocumentFormat::Tabular
                | DocumentFormat::Html => {
                    if shell_execute_verb_on_path("edit", &display_path) > 32 {
                        return Ok(());
                    }
                    spawn_known_windows_text_editor(&display_path)
                }
                DocumentFormat::Docx
                | DocumentFormat::Xlsx
                | DocumentFormat::Pptx
                | DocumentFormat::Epub
                | DocumentFormat::Mobi
                | DocumentFormat::Pdf
                | DocumentFormat::Cbz => {
                    if shell_execute_verb_on_path("openas", &display_path) > 32 {
                        return Ok(());
                    }
                    Err("当前文件默认由留白打开，且无法呼出系统应用选择器。".to_string())
                }
            }
        }

        #[cfg(target_os = "macos")]
        {
            let mut cmd = std::process::Command::new("open");
            if matches!(
                format,
                DocumentFormat::Markdown
                    | DocumentFormat::PlainText
                    | DocumentFormat::Tabular
                    | DocumentFormat::Html
            ) {
                cmd.arg("-t");
            }
            cmd.arg(&display_path);
            let mut child = cmd
                .spawn()
                .map_err(|err| format!("无法在外部应用中打开：{err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }

        #[cfg(all(desktop, unix, not(target_os = "macos")))]
        {
            if format == DocumentFormat::Html {
                let mut candidates: Vec<String> = Vec::new();
                for env_key in ["VISUAL", "EDITOR"] {
                    if let Ok(val) = std::env::var(env_key) {
                        if let Some(bin) = val.split_whitespace().next() {
                            if !bin.is_empty() && !bin.chars().any(|c| c.is_control()) {
                                candidates.push(bin.to_string());
                            }
                        }
                    }
                }
                for known in ["code", "gedit", "kate", "mousepad", "xed", "pluma", "subl"] {
                    candidates.push(known.to_string());
                }
                for editor in candidates {
                    if let Ok(mut child) = std::process::Command::new(&editor)
                        .arg(&display_path)
                        .spawn()
                    {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                        return Ok(());
                    }
                }
                return Err(
                    "出于安全考虑，留白不会直接用浏览器打开本地 HTML；请配置 $EDITOR 或使用文本编辑器手动打开。"
                        .to_string(),
                );
            }
            let mut child = std::process::Command::new("xdg-open")
                .arg(&display_path)
                .spawn()
                .map_err(|err| format!("无法在外部应用中打开：{err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }

        #[cfg(mobile)]
        {
            let _ = (canonical, display_path, format);
            Err("移动端暂不支持调用外部编辑器。".to_string())
        }
    })
    .await
}

pub(crate) fn prepare_exported_media_bytes(
    format: &str,
    data: &str,
) -> Result<(Vec<u8>, &'static str, &'static str), String> {
    let max_encoded = (MAX_EXPORT_MEDIA_BYTES / 3)
        .saturating_mul(4)
        .saturating_add(64);
    if data.len() > max_encoded {
        return Err("导出的图表数据超过大小限制（20 MiB）。".to_string());
    }

    match format.trim().to_ascii_lowercase().as_str() {
        "svg" => {
            let bytes = validate_exported_svg(data).map_err(|err| err.to_string())?;
            Ok((bytes, "svg", "SVG 矢量图"))
        }
        "png" => {
            let bytes = decode_base64_standard(data)
                .map_err(|_| "PNG Base64 数据格式无效。".to_string())?;
            if bytes.len() > MAX_EXPORT_MEDIA_BYTES {
                return Err("导出的 PNG 文件超过大小限制（20 MiB）。".to_string());
            }
            const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
            if !bytes.starts_with(&PNG_SIG) {
                return Err("PNG 文件头校验失败。".to_string());
            }
            Ok((bytes, "png", "PNG 图片"))
        }
        _ => Err("不支持的导出格式（仅支持 svg / png）。".to_string()),
    }
}

fn sanitize_media_export_file_name(raw_name: Option<&str>, ext: &str) -> String {
    let suffix = format!(".{ext}");
    let raw_stem = raw_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("mermaid-diagram");
    let stripped = if raw_stem.len() > suffix.len()
        && raw_stem.as_bytes()[raw_stem.len() - suffix.len()..]
            .eq_ignore_ascii_case(suffix.as_bytes())
    {
        &raw_stem[..raw_stem.len() - suffix.len()]
    } else {
        raw_stem
    };
    let cleaned: String = stripped
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .take(96)
        .collect();
    let trimmed = cleaned
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' ']);
    let head = trimmed.split_once('.').map(|(s, _)| s).unwrap_or(trimmed);
    let base = if trimmed.is_empty() || head.is_empty() || is_windows_reserved_stem(head) {
        "mermaid-diagram"
    } else {
        trimmed
    };
    format!("{base}.{ext}")
}

#[tauri::command]
pub async fn save_exported_media(
    format: String,
    data: String,
    default_name: Option<String>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    let (bytes, ext, filter_label) = prepare_exported_media_bytes(&format, &data)?;
    let file_name = sanitize_media_export_file_name(default_name.as_deref(), ext);

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .file()
        .set_title(format!("导出图表为 {}", ext.to_ascii_uppercase()))
        .set_file_name(&file_name)
        .add_filter(filter_label, &[ext]);
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(dialog.blocking_save_file())).await?;
    let Some(picked_path) = picked else {
        return Ok(None);
    };
    let dest = match picked_path {
        FilePath::Path(p) => p,
        #[cfg(mobile)]
        other @ FilePath::Url(_) => {
            let app_clone = app.clone();
            return run_blocking(move || {
                crate::mobile_io::write_mobile_picked_file(&app_clone, other, &bytes).map(Some)
            })
            .await;
        }
        #[cfg(desktop)]
        FilePath::Url(_) => return Err("不支持导出到该目标位置。".to_string()),
    };

    run_blocking(move || {
        write_safe_export_file(&dest, &[ext], &bytes).map_err(|err| match err {
            reader_core::CoreError::OutOfScope(_) => {
                "不支持导出到网络路径、设备路径或包含符号链接的目录。".to_string()
            }
            reader_core::CoreError::InvalidPath(_) => {
                "导出文件名不合法，请使用匹配的扩展名并避免保留名称或覆盖符号链接。".to_string()
            }
            other => format!("保存导出文件失败：{other}"),
        })?;
        Ok(Some(normalize_display_path(&dest)))
    })
    .await
}

fn append_secondary_query_to_internal_src(html: &str, token: Option<&str>) -> String {
    const PREFIXES: &[&str] = &[
        "http://mdasset.localhost/",
        "https://mdasset.localhost/",
        "mdasset://localhost/",
        "http://bookasset.localhost/",
        "https://bookasset.localhost/",
        "bookasset://localhost/",
    ];
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len() + 64);
    let mut pos = 0usize;
    while pos < bytes.len() {
        let rest = &html[pos..];
        let next_dq = rest.find("src=\"");
        let next_sq = rest.find("src='");
        let (rel_idx, quote_char) = match (next_dq, next_sq) {
            (Some(a), Some(b)) => {
                if a <= b {
                    (a, '"')
                } else {
                    (b, '\'')
                }
            }
            (Some(a), None) => (a, '"'),
            (None, Some(b)) => (b, '\''),
            (None, None) => {
                out.push_str(rest);
                break;
            }
        };
        let after_key = pos + rel_idx + 5;
        out.push_str(&html[pos..after_key]);
        let val_rest = &html[after_key..];
        let Some(end_quote) = val_rest.find(quote_char) else {
            out.push_str(val_rest);
            break;
        };
        let url = &val_rest[..end_quote];
        let is_internal = PREFIXES.iter().any(|p| {
            url.len() >= p.len() && url.as_bytes()[..p.len()].eq_ignore_ascii_case(p.as_bytes())
        });
        if is_internal {
            let (without_hash, hash_part) = match url.find('#') {
                Some(h) => (&url[..h], &url[h..]),
                None => (url, ""),
            };
            let base = without_hash.split('?').next().unwrap_or(without_hash);
            out.push_str(base);
            out.push_str("?pane=secondary");
            if let Some(tok) = token.filter(|t| !t.is_empty()) {
                out.push_str("&token=");
                out.push_str(tok);
            }
            out.push_str(hash_part);
        } else {
            out.push_str(url);
        }
        out.push(quote_char);
        pos = after_key + end_quote + 1;
    }
    out
}

#[cfg(test)]
pub(crate) fn tag_secondary_document_urls(doc: &mut RenderedDocument) {
    tag_secondary_document_urls_with_token(doc, None);
}

pub(crate) fn tag_secondary_document_urls_with_token(
    doc: &mut RenderedDocument,
    token: Option<&str>,
) {
    if !doc.html.is_empty() {
        doc.html = append_secondary_query_to_internal_src(&doc.html, token);
    }
    if let Some(url) = doc.resource_url.as_mut() {
        let lower = url.to_ascii_lowercase();
        let is_pdf_internal = lower.starts_with("http://pdfdoc.localhost/")
            || lower.starts_with("https://pdfdoc.localhost/")
            || lower.starts_with("pdfdoc://localhost/");
        if is_pdf_internal {
            let (without_hash, hash_part) = match url.find('#') {
                Some(h) => (&url[..h], &url[h..]),
                None => (url.as_str(), ""),
            };
            let base = without_hash.split('?').next().unwrap_or(without_hash);
            *url = match token.filter(|t| !t.is_empty()) {
                Some(tok) => format!("{base}?pane=secondary&token={tok}{hash_part}"),
                None => format!("{base}?pane=secondary{hash_part}"),
            };
        }
    }
}

#[tauri::command]
pub async fn read_secondary_document(
    path: String,
    section_index: Option<usize>,
    session_epoch: Option<u64>,
    app: AppHandle,
) -> Result<RenderedDocument, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        if session_epoch.is_some_and(|ep| state.is_session_epoch_stale(ep)) {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        let doc = read_secondary_document_impl(&path, section_index, &state)?;
        if session_epoch.is_some_and(|ep| state.is_session_epoch_stale(ep)) {
            state.clear_secondary_scope();
            return Err(STALE_REQUEST_ERR.to_string());
        }
        Ok(doc)
    })
    .await
}

pub(crate) fn read_secondary_document_impl(
    path: &str,
    section_index: Option<usize>,
    state: &AppState,
) -> Result<RenderedDocument, String> {
    ensure_pdf_export_navigation_allowed(state)?;
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: false,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: "分屏仅支持打开当前已打开工作区内的文档。",
        },
    )?;
    let sec_gen = state.next_secondary_generation();
    let owning = state
        .find_workspace_for_document(&canonical)
        .ok_or_else(|| "分屏仅支持打开当前已打开工作区内的文档。".to_string())?;
    let dialect = state.current_dialect();
    let mut doc =
        read_document_in_scope_at_section(&canonical, section_index, &owning.scope, &dialect)
            .map_err(|err| err.to_string())?;
    {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        ensure_pdf_export_navigation_allowed(state)?;
        let matches_open = |ws: &ActiveWorkspace| {
            ws.scope.allows_document(&canonical)
                && paths_equal(
                    Path::new(&ws.snapshot.root_path),
                    Path::new(&owning.snapshot.root_path),
                )
        };
        let still_open = session.workspaces.iter().any(matches_open)
            || session
                .ephemeral_workspace
                .as_ref()
                .is_some_and(matches_open);
        if !still_open {
            return Err("目标文档所在工作区已关闭。".to_string());
        }
        let Some(sec_token) = state.commit_secondary_scope_if_gen(
            sec_gen,
            ActiveScopeSnapshot {
                scope: owning.scope,
                active_format: Some(doc.format),
            },
        ) else {
            return Err(STALE_REQUEST_ERR.to_string());
        };
        tag_secondary_document_urls_with_token(&mut doc, Some(&sec_token));
    }
    Ok(doc)
}

#[tauri::command]
pub fn clear_secondary_document(state: State<'_, AppState>) {
    if !state.is_pdf_export_in_progress() {
        state.clear_secondary_scope();
    }
}

#[cfg(test)]
pub(crate) fn open_recent_file_impl(
    path: &str,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(None, None);
    open_recent_file_with_stamp(path, stamp, state)
}
