mod android;
mod annotations;
mod backup;
mod bootstrap;
mod dictionary;
mod knowledge;
mod library;
mod pdf_ops;
#[cfg(any(test, target_os = "android"))]
mod reader_fonts;
#[cfg(target_os = "android")]
pub(crate) use reader_fonts::android::*;
mod reader_session;
mod shelf_refresh;
pub(crate) mod sources;
#[cfg(test)]
mod tests;
mod window;
mod workspace_open;

pub(crate) use android::*;
pub(crate) use annotations::*;
pub(crate) use backup::*;
pub(crate) use bootstrap::*;
pub(crate) use dictionary::*;
pub(crate) use knowledge::*;
pub(crate) use library::*;
pub(crate) use pdf_ops::*;
pub(crate) use reader_session::*;
pub(crate) use shelf_refresh::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
pub(crate) use window::*;
pub(crate) use workspace_open::*;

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
    read_document_in_scope_at_position, read_document_in_scope_at_section, read_file_bounded,
    reject_symlink_components_under, resolve_wikilink_target, strip_prefix_components,
    validate_exported_svg, write_safe_export_file, Annotation, AnnotationAnchor,
    AnnotationStorageMode, BacklinksResponse, BookCustomMeta, BookmarkEntry, CloseBehavior,
    DictionaryInfo, DictionaryLookupResponse, DocumentFormat, FavoriteEntry, FileAnnotationStore,
    GlobalAnnotationDocumentGroup, GlobalAnnotationsResponse, HighlightColor, PageOrientation,
    PaperSize, PdfExportOptions, PdfRasterPage, PortableBackupBundle, PortableDocumentBackup,
    RawHtmlPolicy, ReaderPreferences, ReadingPosition, ReadingStats, RecentEntry,
    RelativeMarkdownResolution, RenderedDocument, SearchOptions, ThemeMode, WikilinkPreview,
    WikilinkResolution, WorkspaceKind, WorkspaceNode, WorkspaceScope, WorkspaceSearchResponse,
    WorkspaceSnapshot, WorkspaceTarget, BACKUP_SCHEMA_VERSION, MAX_BACKUP_BYTES,
    MAX_BACKUP_DOCUMENTS, MAX_EXPORT_MEDIA_BYTES, MAX_PDF_EXTRACT_PAGES,
    MAX_PDF_EXTRACT_PAGE_JPEG_BYTES, MAX_PDF_EXTRACT_TOTAL_BYTES, PORTABLE_ANNOTATIONS_SUBDIR,
    PORTABLE_REED_DIR,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::state::{
    resolve_samples_dir, ActiveScopeSnapshot, ActiveWorkspace, AppState, PendingRelativeLink,
    RequestStamp,
};

const STALE_REQUEST_ERR: &str = "Superseded by a newer navigation request.";

pub(crate) async fn run_blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|err| format!("Background task failed: {err}"))?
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
        // The normal single-file path can be narrowed before cloning 1,000 scopes.
        // Retain all folder boundaries for the component checks below. Short paths,
        // spelling differences and other aliases still take the full lookup path.
        let all = session
            .workspaces
            .iter()
            .chain(session.ephemeral_workspace.iter());
        let exact = |ws: &ActiveWorkspace| {
            ws.snapshot.kind == WorkspaceKind::SingleFile
                && Path::new(&ws.snapshot.root_path).as_os_str() == raw_path.as_os_str()
                && ws.scope.allows_document(raw_path)
        };
        let narrow = all.clone().any(exact);
        let ws = all
            .filter(|ws| !narrow || ws.snapshot.kind == WorkspaceKind::Folder || exact(ws))
            .map(|ws| {
                (
                    ws.snapshot.kind,
                    ws.snapshot.root_path.clone(),
                    ws.scope.clone(),
                )
            })
            .collect::<Vec<_>>();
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
        for (kind, path, _) in &workspaces {
            match kind {
                WorkspaceKind::Folder => {
                    let root = Path::new(path);
                    if path_is_within(candidate, root)
                        && !path_has_ignored_dir_relative_to(candidate, root)
                    {
                        roots.push(root.to_path_buf());
                        allowed = true;
                    }
                }
                WorkspaceKind::SingleFile => {
                    if paths_equal(candidate, Path::new(path)) {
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
        workspaces.iter().any(|(kind, path, scope)| match kind {
            WorkspaceKind::Folder => {
                let root = Path::new(path);
                path_is_within(&canonical, root)
                    && !path_has_ignored_dir_relative_to(&canonical, root)
            }
            WorkspaceKind::SingleFile => scope.allows_document(&canonical),
        })
    } else {
        workspaces
            .iter()
            .any(|(_, _, scope)| scope.allows_document(&canonical))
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

#[tauri::command]
pub async fn get_book_cover(path: String, app: AppHandle) -> Result<BookCoverResponse, String> {
    run_cover_job(&COVER_SEM, move || {
        let state = app.state::<AppState>();
        get_book_cover_impl(&path, &state)
    })
    .await
}

async fn run_cover_job<T: Send + 'static>(
    slots: &'static tokio::sync::Semaphore,
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let permit = slots
        .acquire()
        .await
        .map_err(|_| OPAQUE_COVER_ERR.to_string())?;
    run_blocking(move || {
        // Dropping the caller does not cancel a running blocking decoder.
        let _permit = permit;
        job()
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_path: Option<String>,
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
    ephemeral: Option<&'a ActiveWorkspace>,
    active: Option<&Path>,
) -> Vec<&'a ActiveWorkspace> {
    const WATCH_LIMIT: usize = 20;
    let mut roots = Vec::with_capacity(WATCH_LIMIT);
    let mut folders = Vec::new();
    let mut files = Vec::new();
    let transient =
        ephemeral.filter(|ws| active.is_some_and(|path| ws.scope.allows_document(path)));
    if let Some(ws) = transient {
        roots.push(ws);
    }
    for ws in workspaces {
        if transient.is_some_and(|temporary| {
            temporary.snapshot.kind == ws.snapshot.kind
                && paths_equal(
                    Path::new(&temporary.snapshot.root_path),
                    Path::new(&ws.snapshot.root_path),
                )
        }) {
            continue;
        }
        if active.is_some_and(|p| ws.scope.allows_document(p)) {
            roots.push(ws);
            if roots.len() == WATCH_LIMIT {
                return roots;
            }
        } else if ws.snapshot.kind == WorkspaceKind::Folder {
            if folders.len() < WATCH_LIMIT {
                folders.push(ws);
            }
        } else if files.len() < WATCH_LIMIT {
            files.push(ws);
        }
    }
    roots.extend(
        folders
            .into_iter()
            .chain(files)
            .take(WATCH_LIMIT - roots.len()),
    );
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
        let roots = live_roots(
            &session.workspaces,
            session.ephemeral_workspace.as_ref(),
            active_path.as_deref(),
        )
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
