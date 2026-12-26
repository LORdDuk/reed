use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use reader_core::{
    build_pdf_from_jpeg_pages, canonical_display_path, canonicalize_local_path, contains_file,
    decode_base64_standard, encode_base64_standard,
    export_all_annotations_markdown as render_all_annotations_markdown,
    export_annotations_markdown as render_annotations_markdown, extract_docx_cover_image,
    extract_epub_cover_image, extract_markdown_preview_excerpt, extract_markdown_title_hint,
    extract_mobi_cover_image, extract_pptx_cover_image, inspect_relative_markdown,
    is_supported_document_file, is_unc_path, load_local_dictionary, normalize_display_path,
    open_target, path_has_ignored_dir_relative_to, path_is_within, paths_equal,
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
    MAX_OPENED_WORKSPACES, MAX_PDF_EXTRACT_PAGES, MAX_PDF_EXTRACT_PAGE_JPEG_BYTES,
    MAX_PDF_EXTRACT_TOTAL_BYTES, PORTABLE_ANNOTATIONS_SUBDIR, PORTABLE_REED_DIR,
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
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        false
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

fn path_compare_key_local(path: &str) -> String {
    let norm = path.replace('\\', "/");
    #[cfg(windows)]
    {
        norm.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        norm
    }
}

fn normalized_progress_key(path: &str) -> String {
    path.replace('\\', "/").to_ascii_lowercase()
}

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
        if let Some(pos) = s.get_position(path) {
            let ratio = if pos.scroll_ratio.is_finite() {
                pos.scroll_ratio.clamp(0.0, 1.0)
            } else {
                0.0
            };
            map.insert(normalized_progress_key(path), ratio);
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
    let incoming_root = PathBuf::from(&incoming.snapshot.root_path);
    let mut next: Vec<ActiveWorkspace> = Vec::with_capacity(existing.len() + 1);
    let mut replaced = false;

    for ws in existing {
        let ws_root = PathBuf::from(&ws.snapshot.root_path);
        if incoming.snapshot.kind == WorkspaceKind::Folder
            && ws.snapshot.kind == WorkspaceKind::SingleFile
            && path_is_within(&ws_root, &incoming_root)
        {
            continue;
        }
        if ws.snapshot.kind == incoming.snapshot.kind && paths_equal(&ws_root, &incoming_root) {
            if !replaced {
                next.push(incoming.clone());
                replaced = true;
            }
            continue;
        }
        next.push(ws.clone());
    }

    if !replaced {
        next.push(incoming.clone());
    }

    while next.len() > MAX_OPENED_WORKSPACES {
        if let Some(evict_idx) = next.iter().position(|ws| {
            !(ws.snapshot.kind == incoming.snapshot.kind
                && paths_equal(Path::new(&ws.snapshot.root_path), &incoming_root))
        }) {
            next.remove(evict_idx);
        } else {
            break;
        }
    }

    next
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

#[cfg(desktop)]
fn sync_watcher_from_state(app: &AppHandle, state: &AppState, active_file: Option<&str>) {
    let Some(watcher) = app.try_state::<crate::watcher::WorkspaceWatcherState>() else {
        return;
    };
    let (roots, session_active_path) = {
        let Ok(session) = state.session.lock() else {
            return;
        };
        let roots: Vec<crate::watcher::WatchRoot> = session
            .workspaces
            .iter()
            .map(|ws| crate::watcher::WatchRoot {
                kind: ws.snapshot.kind,
                root_path: PathBuf::from(&ws.snapshot.root_path),
            })
            .collect();
        let fallback_active = session.active_document_path.clone().or_else(|| {
            session
                .active
                .as_ref()
                .filter(|a| a.snapshot.kind == WorkspaceKind::SingleFile)
                .map(|a| PathBuf::from(&a.snapshot.root_path))
        });
        (roots, fallback_active)
    };
    let active_path = active_file
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or(session_active_path);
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
        let mut payload = bootstrap_session_with_stamp(samples_dir, stamp, &state)?;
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
    bootstrap_session_with_stamp(samples_dir, stamp, state)
}

pub(crate) fn resolve_sample_guide_target(samples_dir: &Path) -> PathBuf {
    let welcome = samples_dir.join("welcome.md");
    if welcome.is_file() {
        return welcome;
    }
    samples_dir.to_path_buf()
}

fn bootstrap_session_with_stamp(
    samples_dir: Option<PathBuf>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<BootstrapPayload, String> {
    let samples_available = samples_dir.is_some();
    let sample_guide_target = samples_dir.as_deref().map(resolve_sample_guide_target);
    let app_version = env!("CARGO_PKG_VERSION").to_string();
    let install_kind = crate::updater::detect_install_kind();
    let platform = current_platform_name().to_string();
    let is_mobile = cfg!(mobile);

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
        )
    };
    let target_is_valid = |t: &WorkspaceTarget| -> bool {
        let p = Path::new(&t.path);
        if is_unc_path(p) || path_has_reparse_point_component(p) {
            return false;
        }
        let Ok(sym) = fs::symlink_metadata(p) else {
            return false;
        };
        if sym.file_type().is_symlink() {
            return false;
        }
        let Ok(canon) = canonicalize_local_path(p) else {
            return false;
        };
        if is_unc_path(&canon) || !paths_equal(&canon, p) {
            return false;
        }
        match t.kind {
            WorkspaceKind::Folder => canon.is_dir(),
            WorkspaceKind::SingleFile => canon.is_file() && is_supported_document_file(&canon),
        }
    };
    let removed_target_keys: HashSet<String> = raw_opened_targets
        .iter()
        .filter(|t| !target_is_valid(t))
        .map(|t| path_compare_key_local(&t.path))
        .collect();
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
        .map(|t| !target_is_valid(t))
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
                    s.last_target = s.opened_targets.first().cloned();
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

    let mut restored_workspaces: Vec<ActiveWorkspace> = Vec::new();
    let mut bootstrap_error: Option<String> = None;

    for target in &opened_targets {
        let p = Path::new(&target.path);
        if is_unc_path(p) || !p.exists() {
            continue;
        }
        if target.kind == WorkspaceKind::SingleFile {
            let canonical = canonical_display_path(p);
            if restored_workspaces.iter().any(|ws| {
                ws.snapshot.kind == WorkspaceKind::Folder && ws.scope.allows_document(&canonical)
            }) {
                continue;
            }
        }
        if let Ok(snapshot) = open_target(p) {
            if paths_equal(Path::new(&snapshot.root_path), p) {
                if let Ok(scope) = WorkspaceScope::from_snapshot(&snapshot) {
                    restored_workspaces = merge_workspace_list(
                        &restored_workspaces,
                        ActiveWorkspace { scope, snapshot },
                    );
                }
            }
        }
    }

    if restored_workspaces.is_empty() {
        if let Some(target) = last_target.as_ref() {
            let p = Path::new(&target.path);
            if !is_unc_path(p) && p.exists() {
                if let Ok(snapshot) = open_target(p) {
                    if paths_equal(Path::new(&snapshot.root_path), p) {
                        if let Ok(scope) = WorkspaceScope::from_snapshot(&snapshot) {
                            restored_workspaces = merge_workspace_list(
                                &restored_workspaces,
                                ActiveWorkspace { scope, snapshot },
                            );
                        }
                    }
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

    if restored_workspaces.is_empty() {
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
                Some(fp) if Path::new(fp).exists() => {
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
    app: AppHandle,
) -> Result<Option<u64>, String> {
    use tauri_plugin_dialog::DialogExt;

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut builder = app
        .dialog()
        .file()
        .add_filter(
            "支持的文档 (MD / HTML / Office / 表格 / TXT / EPUB / MOBI / AZW3 / PDF)",
            reader_core::ALL_SUPPORTED_EXTENSIONS,
        )
        .add_filter("Markdown / MDX", &["md", "markdown", "mdown", "mkd", "mdx"])
        .add_filter("电子书 (EPUB / MOBI / AZW3)", &["epub", "mobi", "azw3"])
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
        run_blocking(move || crate::mobile_io::import_picked_files(&app_clone, file_paths)).await?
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
pub async fn pick_workspace_folder() -> Result<Option<u64>, String> {
    Err("移动端暂不支持直接挂载文件夹，请使用“打开文件”导入文档（支持多选）。".to_string())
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
    let Some(mut paths) = target_paths.filter(|p| !p.is_empty()) else {
        return Err("Target authorization expired or is invalid.".to_string());
    };
    paths.truncate(MAX_OPENED_WORKSPACES);
    let preferred_file = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.state().last_active_file.clone()
    };

    if matches!(mode, OpenTargetMode::Import) {
        let mut imported: Vec<ActiveWorkspace> = Vec::new();
        let mut first_err: Option<String> = None;
        for target_path in &paths {
            if state.is_request_stale(stamp) {
                return Err(STALE_REQUEST_ERR.to_string());
            }
            match open_target(target_path) {
                Ok(snapshot) => match WorkspaceScope::from_snapshot(&snapshot) {
                    Ok(scope) => {
                        imported =
                            merge_workspace_list(&imported, ActiveWorkspace { scope, snapshot });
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
        let focused_target = WorkspaceTarget {
            kind: focused_ws.snapshot.kind,
            path: focused_ws.snapshot.root_path.clone(),
        };
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        ensure_pdf_export_navigation_allowed(state)?;

        let mut merged = session.workspaces.clone();
        for ws in imported.iter().rev() {
            merged = merge_workspace_list(&merged, ws.clone());
        }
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

        session
            .store
            .update_and_save(|persisted| {
                for ws in imported.iter().rev() {
                    persisted.add_opened_target(WorkspaceTarget {
                        kind: ws.snapshot.kind,
                        path: ws.snapshot.root_path.clone(),
                    });
                }
                persisted.last_target = Some(focused_target.clone());
            })
            .map_err(|err| err.to_string())?;

        session.workspaces = merged;
        if clears_ephemeral {
            session.ephemeral_workspace = None;
        }
        session.active = Some(focused_ws.clone());
        session.active_format = None;
        session.active_document_path = None;
        session.pending_relative_link = None;
        session.last_committed = stamp;
        state.sync_active_scope(Some(ActiveScopeSnapshot {
            scope: focused_ws.scope.clone(),
            active_format: None,
        }));
        state.prune_secondary_scope(&session.workspaces);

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
        merged = merge_workspace_list(&merged, ws.clone());
    }
    let focused_target = WorkspaceTarget {
        kind: focused_ws.snapshot.kind,
        path: focused_ws.snapshot.root_path.clone(),
    };

    session
        .store
        .update_and_save(|persisted| {
            for ws in formal_workspaces.iter().rev() {
                persisted.add_opened_target(WorkspaceTarget {
                    kind: ws.snapshot.kind,
                    path: ws.snapshot.root_path.clone(),
                });
            }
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
    let owning = state
        .find_workspace_for_document(&canonical)
        .ok_or_else(|| "No active workspace contains this document.".to_string())?;
    let dialect = state.current_dialect();
    let doc = read_document_in_scope_at_section(&canonical, section_index, &owning.scope, &dialect)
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
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RefreshWorkspacesResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = refresh_active_workspace_with_stamp(stamp, &state)?;
        sync_watcher_from_state(&app, &state, None);
        Ok(res)
    })
    .await
}

pub(crate) fn refresh_active_workspace_with_stamp(
    stamp: RequestStamp,
    state: &AppState,
) -> Result<RefreshWorkspacesResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    let current_list = state.get_workspaces();
    if current_list.is_empty() {
        return Err("No active workspace is open.".to_string());
    }

    let mut refreshed_map: Vec<(WorkspaceKind, PathBuf, Option<ActiveWorkspace>)> =
        Vec::with_capacity(current_list.len());
    for existing in &current_list {
        let root_path = PathBuf::from(&existing.snapshot.root_path);
        if is_unc_path(&root_path)
            || !root_path.exists()
            || path_has_reparse_point_component(&root_path)
        {
            refreshed_map.push((existing.snapshot.kind, root_path, None));
            continue;
        }
        match open_target(&root_path) {
            Ok(refreshed) => {
                // An ancestor junction swap makes the same path string resolve to a different
                // canonical root. Never accept that snapshot: drop the workspace, and let the
                // merge below clear the active/secondary scope when the active root is gone.
                if refreshed.kind != existing.snapshot.kind
                    || !paths_equal(Path::new(&refreshed.root_path), &root_path)
                {
                    refreshed_map.push((existing.snapshot.kind, root_path, None));
                    continue;
                }
                match WorkspaceScope::from_snapshot(&refreshed) {
                    Ok(scope) => {
                        refreshed_map.push((
                            existing.snapshot.kind,
                            root_path,
                            Some(ActiveWorkspace {
                                scope,
                                snapshot: refreshed,
                            }),
                        ));
                    }
                    Err(_) => {
                        refreshed_map.push((
                            existing.snapshot.kind,
                            root_path,
                            Some(existing.clone()),
                        ));
                    }
                }
            }
            Err(_) => {
                // Keep existing entry on transient read error (e.g. editor atomic replace).
                refreshed_map.push((existing.snapshot.kind, root_path, Some(existing.clone())));
            }
        }
    }

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    // Merge refreshed snapshots into the *current* workspace list by root path so concurrently
    // opened or closed roots are never wiped out by a background directory refresh.
    let mut merged: Vec<ActiveWorkspace> = Vec::with_capacity(session.workspaces.len());
    for cur in &session.workspaces {
        let cur_root = Path::new(&cur.snapshot.root_path);
        if let Some((_, _, outcome)) = refreshed_map
            .iter()
            .find(|(kind, rp, _)| *kind == cur.snapshot.kind && paths_equal(rp, cur_root))
        {
            if let Some(refreshed) = outcome {
                merged.push(refreshed.clone());
            }
        } else {
            merged.push(cur.clone());
        }
    }

    let prev_active_root = session
        .active
        .as_ref()
        .map(|a| (a.snapshot.kind, PathBuf::from(&a.snapshot.root_path)));
    let kept_active = prev_active_root.as_ref().and_then(|(kind, rp)| {
        merged
            .iter()
            .find(|ws| {
                ws.snapshot.kind == *kind && paths_equal(Path::new(&ws.snapshot.root_path), rp)
            })
            .cloned()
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
        // Document was deleted externally while open; do not block hiding to tray or exiting.
        ScopedPathStatus::MissingInScope => return Ok(()),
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
    if session.last_position_save_seq.len() >= 256
        && !session.last_position_save_seq.contains_key(&key)
    {
        if let Some(evict_key) = session.last_position_save_seq.keys().next().cloned() {
            session.last_position_save_seq.remove(&evict_key);
        }
    }
    session.last_position_save_seq.insert(key, save_seq);
    Ok(())
}

static NEXT_BOOKMARK_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBookmarkInput {
    pub label: String,
    pub scroll_top: f64,
    pub scroll_ratio: f64,
    #[serde(default)]
    pub section_index: Option<usize>,
    #[serde(default)]
    pub heading_id: Option<String>,
    #[serde(default)]
    pub page_number: Option<usize>,
    #[serde(default)]
    pub page_offset_ratio: Option<f64>,
}

fn unix_timestamp_now() -> (u64, u128) {
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (dur.as_secs(), dur.as_millis())
}

#[tauri::command]
pub async fn list_bookmarks(path: String, app: AppHandle) -> Result<Vec<BookmarkEntry>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        list_bookmarks_impl(&path, &state)
    })
    .await
}

pub(crate) fn list_bookmarks_impl(
    path: &str,
    state: &AppState,
) -> Result<Vec<BookmarkEntry>, String> {
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let canonical_str = normalize_display_path(&canonical);
    let session = state.session.lock().map_err(|e| e.to_string())?;
    Ok(session.store.get_bookmarks(&canonical_str))
}

#[tauri::command]
pub async fn add_bookmark(
    path: String,
    bookmark: NewBookmarkInput,
    app: AppHandle,
) -> Result<Vec<BookmarkEntry>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        add_bookmark_impl(&path, bookmark, &state)
    })
    .await
}

pub(crate) fn add_bookmark_impl(
    path: &str,
    bookmark: NewBookmarkInput,
    state: &AppState,
) -> Result<Vec<BookmarkEntry>, String> {
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let canonical_str = normalize_display_path(&canonical);
    let (now_secs, now_millis) = unix_timestamp_now();
    let seq = NEXT_BOOKMARK_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let entry = BookmarkEntry {
        id: format!("bm-{now_millis}-{seq}"),
        label: bookmark.label,
        scroll_top: bookmark.scroll_top,
        scroll_ratio: bookmark.scroll_ratio,
        section_index: bookmark.section_index,
        heading_id: bookmark.heading_id,
        page_number: bookmark.page_number,
        page_offset_ratio: bookmark.page_offset_ratio,
        created_at: now_secs,
    };
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    session
        .store
        .update_and_save(|persisted| {
            out = persisted.add_bookmark(&canonical_str, entry);
        })
        .map_err(|err| err.to_string())?;
    Ok(out)
}

#[tauri::command]
pub async fn delete_bookmark(
    path: String,
    id: String,
    app: AppHandle,
) -> Result<Vec<BookmarkEntry>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        delete_bookmark_impl(&path, &id, &state)
    })
    .await
}

pub(crate) fn delete_bookmark_impl(
    path: &str,
    id: &str,
    state: &AppState,
) -> Result<Vec<BookmarkEntry>, String> {
    let key_str = match resolve_scoped_local_path_status(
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
        ScopedPathStatus::Present(p) => normalize_display_path(&p),
        ScopedPathStatus::MissingInScope => normalize_display_path(Path::new(path)),
    };
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    session
        .store
        .update_and_save(|persisted| {
            out = persisted.delete_bookmark(&key_str, id);
        })
        .map_err(|err| err.to_string())?;
    Ok(out)
}

#[tauri::command]
pub async fn set_book_tags(
    path: String,
    tags: Vec<String>,
    app: AppHandle,
) -> Result<HashMap<String, Vec<String>>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_book_tags_impl(&path, tags, &state)
    })
    .await
}

pub(crate) fn set_book_tags_impl(
    path: &str,
    tags: Vec<String>,
    state: &AppState,
) -> Result<HashMap<String, Vec<String>>, String> {
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let canonical_str = normalize_display_path(&canonical);
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| {
            persisted.set_book_tags(&canonical_str, &tags);
        })
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().book_tags.clone())
}

#[tauri::command]
pub async fn set_book_metadata(
    path: String,
    title: Option<String>,
    author: Option<String>,
    description: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<HashMap<String, BookCustomMeta>, String> {
    let _ = &state;
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_book_metadata_impl(&path, title, author, description, &state)
    })
    .await
}

pub(crate) fn set_book_metadata_impl(
    path: &str,
    title: Option<String>,
    author: Option<String>,
    description: Option<String>,
    state: &AppState,
) -> Result<HashMap<String, BookCustomMeta>, String> {
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let canonical_str = normalize_display_path(&canonical);
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| {
            persisted.set_book_metadata(
                &canonical_str,
                BookCustomMeta {
                    title,
                    author,
                    description,
                },
            );
        })
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().book_metadata.clone())
}

#[tauri::command]
pub async fn batch_update_book_tags(
    paths: Vec<String>,
    add_tags: Vec<String>,
    remove_tags: Vec<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<HashMap<String, Vec<String>>, String> {
    let _ = &state;
    run_blocking(move || {
        let state = app.state::<AppState>();
        batch_update_book_tags_impl(&paths, &add_tags, &remove_tags, &state)
    })
    .await
}

pub(crate) fn batch_update_book_tags_impl(
    paths: &[String],
    add_tags: &[String],
    remove_tags: &[String],
    state: &AppState,
) -> Result<HashMap<String, Vec<String>>, String> {
    // Validate every path first; reject the whole batch if any path is out of scope.
    let mut canonical_paths = Vec::with_capacity(paths.len());
    for path in paths {
        let canonical = resolve_scoped_local_path(
            Path::new(path),
            state,
            ScopeCheckPolicy {
                allow_dirs: false,
                allow_recent: true,
                allow_favorite: true,
                require_supported_doc: true,
                opaque_error: OPAQUE_SCOPE_ERR,
            },
        )?;
        canonical_paths.push(normalize_display_path(&canonical));
    }
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| {
            persisted.batch_update_book_tags(&canonical_paths, add_tags, remove_tags);
        })
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().book_tags.clone())
}

#[tauri::command]
pub async fn record_reading_time(
    path: String,
    date_key: String,
    delta_seconds: u64,
    app: AppHandle,
) -> Result<ReadingStats, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        record_reading_time_impl(&path, &date_key, delta_seconds, &state)
    })
    .await
}

pub(crate) fn record_reading_time_impl(
    path: &str,
    date_key: &str,
    delta_seconds: u64,
    state: &AppState,
) -> Result<ReadingStats, String> {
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
        ScopedPathStatus::MissingInScope => {
            let session = state.session.lock().map_err(|e| e.to_string())?;
            return Ok(session.store.state().reading_stats.clone());
        }
    };
    let canonical_str = normalize_display_path(&canonical);
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save_relaxed(|persisted| {
            persisted.record_reading_time(&canonical_str, date_key, delta_seconds);
        })
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().reading_stats.clone())
}

#[cfg(any(windows, test))]
pub(crate) fn parse_windows_font_registry_name(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('@') {
        return Vec::new();
    }
    let without_suffix = if let Some(idx) = trimmed.rfind(" (") {
        let tail = trimmed[idx + 2..].trim_end();
        if let Some(stripped) = tail.strip_suffix(')') {
            let inside = stripped.to_ascii_lowercase();
            if inside.contains("truetype")
                || inside.contains("opentype")
                || inside.contains("all res")
                || inside.contains("plotter")
            {
                &trimmed[..idx]
            } else {
                trimmed
            }
        } else {
            trimmed
        }
    } else {
        trimmed
    };

    const STYLE_SUFFIXES: &[&str] = &[
        "regular",
        "bold",
        "italic",
        "light",
        "medium",
        "semibold",
        "thin",
        "black",
        "heavy",
        "extralight",
        "extrabold",
        "oblique",
        "demibold",
        "condensed",
        "narrow",
    ];

    const NON_TEXT_FONTS: &[&str] = &[
        "wingdings",
        "wingdings 2",
        "wingdings 3",
        "webdings",
        "symbol",
        "marlett",
        "mt extra",
        "holo mdl2 assets",
        "hololens mdl2 assets",
        "segoe mdl2 assets",
        "segoe fluent icons",
        "segoe ui emoji",
        "segoe ui symbol",
        "zwadobef",
    ];

    let mut out = Vec::new();
    for part in without_suffix.split(" & ") {
        let mut candidate = part.trim();
        if candidate.is_empty() || candidate.starts_with('@') {
            continue;
        }
        while let Some((prefix, last_word)) = candidate.rsplit_once(' ') {
            let lower_last = last_word.to_ascii_lowercase();
            if STYLE_SUFFIXES.contains(&lower_last.as_str()) {
                candidate = prefix.trim_end();
            } else {
                break;
            }
        }
        let cleaned = reader_core::sanitize_custom_font_family(candidate);
        if !cleaned.is_empty()
            && !cleaned.starts_with('@')
            && !NON_TEXT_FONTS.contains(&cleaned.to_ascii_lowercase().as_str())
        {
            out.push(cleaned);
        }
    }
    out
}

#[cfg(windows)]
fn enumerate_system_fonts_os() -> Vec<String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ,
    };

    const ERROR_SUCCESS: u32 = 0;
    const ERROR_NO_MORE_ITEMS: u32 = 259;
    const MAX_VALUES_PER_HIVE: u32 = 4_096;

    struct RegKeyGuard(HKEY);
    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was successfully opened by `RegOpenKeyExW`.
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    let subkey: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut fonts: Vec<String> = Vec::new();

    for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: `subkey` is null-terminated UTF-16 and `hkey` is a valid out-pointer.
        let status = unsafe { RegOpenKeyExW(hive, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
        if status != ERROR_SUCCESS || hkey.is_null() {
            continue;
        }
        let _guard = RegKeyGuard(hkey);

        let mut name_buf = vec![0u16; 512];
        for index in 0..MAX_VALUES_PER_HIVE {
            let mut name_len = name_buf.len() as u32;
            // SAFETY: `name_buf` has capacity `name_len` UTF-16 code units; optional output pointers are null.
            let res = unsafe {
                RegEnumValueW(
                    hkey,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if res == ERROR_NO_MORE_ITEMS {
                break;
            }
            if res != ERROR_SUCCESS {
                continue;
            }
            let raw_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            for family in parse_windows_font_registry_name(&raw_name) {
                let key = family.to_ascii_lowercase();
                if seen.insert(key) {
                    fonts.push(family);
                }
            }
        }
    }

    fonts.sort_by_key(|a| a.to_ascii_lowercase());
    fonts
}

#[cfg(not(windows))]
fn enumerate_system_fonts_os() -> Vec<String> {
    Vec::new()
}

#[tauri::command]
pub async fn list_system_fonts() -> Result<Vec<String>, String> {
    run_blocking(|| Ok(enumerate_system_fonts_os())).await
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

#[tauri::command]
pub async fn set_theme(theme: ThemeMode, app: AppHandle) -> Result<ThemeMode, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        session
            .store
            .update_and_save(|persisted| persisted.set_theme(theme))
            .map_err(|err| err.to_string())?;
        Ok(theme)
    })
    .await
}

#[tauri::command]
pub async fn set_reader_preferences(
    preferences: ReaderPreferences,
    app: AppHandle,
) -> Result<ReaderPreferences, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_reader_preferences_impl(preferences, &state)
    })
    .await
}

#[tauri::command]
pub async fn set_window_mode(
    patch: crate::window_mode::WindowModePatch,
    persist_relaxed: Option<bool>,
    app: AppHandle,
) -> Result<crate::window_mode::WindowModeSnapshot, String> {
    let app_handle = app.clone();
    run_blocking(move || {
        let wm_state = app_handle.state::<crate::window_mode::WindowModeState>();
        let _transaction = wm_state
            .command_serialization_lock
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let (next_prefs, persisted_changed) = wm_state.preview_persisted_preferences(&patch);

        if persisted_changed {
            let app_state = app_handle.state::<AppState>();
            let mut session = app_state.session.lock().map_err(|e| e.to_string())?;
            if persist_relaxed == Some(true) {
                session
                    .store
                    .update_and_save_relaxed(|persisted| {
                        persisted.set_window_preferences(next_prefs)
                    })
                    .map_err(|err| err.to_string())?;
            } else {
                session
                    .store
                    .update_and_save(|persisted| persisted.set_window_preferences(next_prefs))
                    .map_err(|err| err.to_string())?;
            }
        }

        let (snapshot, outcome) = wm_state.apply_patch(patch);
        crate::window_mode::apply_native_window_state(
            &app_handle,
            &wm_state,
            &snapshot,
            outcome.entering_borderless,
            outcome.exiting_borderless,
        );
        Ok(snapshot)
    })
    .await
}

#[tauri::command]
pub async fn reset_window_mode(
    app: AppHandle,
) -> Result<crate::window_mode::WindowModeSnapshot, String> {
    let app_handle = app.clone();
    run_blocking(move || {
        let wm_state = app_handle.state::<crate::window_mode::WindowModeState>();
        let _transaction = wm_state
            .command_serialization_lock
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let app_state = app_handle.state::<AppState>();
        let default_prefs = reader_core::WindowPreferences::default();
        {
            let mut session = app_state.session.lock().map_err(|e| e.to_string())?;
            session
                .store
                .update_and_save(|persisted| persisted.set_window_preferences(default_prefs))
                .map_err(|err| err.to_string())?;
        }
        let (snapshot, outcome) = wm_state.reset_all();
        crate::window_mode::apply_native_window_state(
            &app_handle,
            &wm_state,
            &snapshot,
            outcome.entering_borderless,
            outcome.exiting_borderless,
        );
        Ok(snapshot)
    })
    .await
}

#[tauri::command]
pub fn set_lock_overlay_interactive(active: bool, app: AppHandle) {
    if let Some(wm_state) = app.try_state::<crate::window_mode::WindowModeState>() {
        wm_state.set_lock_overlay_interactive(active);
    }
}

pub(crate) fn set_reader_preferences_impl(
    preferences: ReaderPreferences,
    state: &AppState,
) -> Result<ReaderPreferences, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_preferences(preferences))
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().preferences.clone())
}

#[tauri::command]
pub async fn set_close_behavior(
    behavior: CloseBehavior,
    app: AppHandle,
) -> Result<CloseBehavior, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_close_behavior_impl(behavior, &state)
    })
    .await
}

pub(crate) fn set_close_behavior_impl(
    behavior: CloseBehavior,
    state: &AppState,
) -> Result<CloseBehavior, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_close_behavior(behavior))
        .map_err(|err| err.to_string())?;
    Ok(behavior)
}

#[tauri::command]
pub async fn set_raw_html_policy(
    policy: RawHtmlPolicy,
    app: AppHandle,
) -> Result<RawHtmlPolicy, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_raw_html_policy_impl(policy, &state)
    })
    .await
}

pub(crate) fn set_raw_html_policy_impl(
    policy: RawHtmlPolicy,
    state: &AppState,
) -> Result<RawHtmlPolicy, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_raw_html_policy(policy))
        .map_err(|err| err.to_string())?;
    Ok(policy)
}

#[tauri::command]
pub async fn set_auto_check_updates(enabled: bool, app: AppHandle) -> Result<bool, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_auto_check_updates_impl(enabled, &state)
    })
    .await
}

pub(crate) fn set_auto_check_updates_impl(enabled: bool, state: &AppState) -> Result<bool, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_auto_check_updates(enabled))
        .map_err(|err| err.to_string())?;
    Ok(enabled)
}

#[tauri::command]
pub async fn set_remember_window_bounds(enabled: bool, app: AppHandle) -> Result<bool, String> {
    #[cfg(desktop)]
    if enabled {
        crate::capture_live_window_bounds(&app);
    }
    let result = run_blocking({
        let app = app.clone();
        move || {
            let state = app.state::<AppState>();
            set_remember_window_bounds_impl(enabled, &state)
        }
    })
    .await?;
    #[cfg(desktop)]
    if enabled {
        crate::persist_window_bounds_if_enabled(&app);
    }
    Ok(result)
}

pub(crate) fn set_remember_window_bounds_impl(
    enabled: bool,
    state: &AppState,
) -> Result<bool, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_remember_window_bounds(enabled))
        .map_err(|err| err.to_string())?;
    drop(session);
    #[cfg(any(desktop, test))]
    if !enabled {
        state.clear_cached_window_bounds();
    }
    Ok(enabled)
}

#[tauri::command]
pub async fn reset_window_bounds(app: AppHandle) -> Result<(), String> {
    #[cfg(desktop)]
    {
        if let Some(window) = app.get_webview_window("main") {
            if window.is_maximized().unwrap_or(false) {
                let _ = window.unmaximize();
            }
            let _ = window.set_size(tauri::LogicalSize::new(
                f64::from(reader_core::DEFAULT_WINDOW_WIDTH),
                f64::from(reader_core::DEFAULT_WINDOW_HEIGHT),
            ));
            let _ = window.center();
            crate::persist_window_bounds_if_enabled(&app);
        }
        Ok(())
    }
    #[cfg(mobile)]
    {
        let _ = app;
        Ok(())
    }
}

fn has_ascii_prefix_ignore_case(raw: &str, prefix: &str) -> bool {
    raw.len() >= prefix.len()
        && raw.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn is_non_public_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let octets = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || octets[0] == 0
        || (octets[0] == 100 && (64..=127).contains(&octets[1]))
}

fn is_non_public_ipv6(ip: std::net::Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_non_public_ipv4(v4);
    }
    let segs = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || segs[..6] == [0; 6]
        || (segs[0] & 0xfe00) == 0xfc00
        || (segs[0] & 0xffc0) == 0xfe80
        || (segs[0] & 0xffc0) == 0xfec0
}

fn is_local_or_private_domain(clean_host: &str) -> bool {
    let lower = clean_host.to_ascii_lowercase();
    lower.is_empty()
        || lower == "localhost"
        || lower == "localhost.localdomain"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
}

pub(crate) fn validate_external_url(raw: &str) -> Result<String, String> {
    // Bound the original IPC value before trimming it; otherwise arbitrarily large leading or
    // trailing whitespace would bypass the URL length cap and still reach parsing.
    if raw.len() > 4096 {
        return Err("External URL is empty or too long.".to_string());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 {
        return Err("External URL is empty or too long.".to_string());
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '"' | '\\' | '<' | '>'))
    {
        return Err("External URL contains invalid characters.".to_string());
    }

    let parsed = tauri::Url::parse(trimmed).map_err(|_| "Malformed external URL.".to_string())?;

    match parsed.scheme() {
        "http" | "https" => {
            // Require an explicit `://` authority form: `http:host`, `http:/host`, and
            // `http:///host` must not be reinterpreted by the URL parser or shell handlers.
            if !(has_ascii_prefix_ignore_case(trimmed, "http://")
                || has_ascii_prefix_ignore_case(trimmed, "https://"))
            {
                return Err("External HTTP(S) URL must start with http:// or https://.".to_string());
            }
            let scheme_sep = trimmed
                .find("://")
                .map(|idx| idx + 3)
                .unwrap_or(trimmed.len());
            let authority_head = &trimmed[scheme_sep..];
            if authority_head.is_empty()
                || authority_head.starts_with('/')
                || authority_head.starts_with('\\')
            {
                return Err("External HTTP(S) URL is missing a host.".to_string());
            }
            let Some(host) = parsed.host_str().filter(|h| !h.is_empty()) else {
                return Err("External HTTP(S) URL is missing a host.".to_string());
            };
            let clean_host = host.trim_end_matches('.');
            if clean_host.eq_ignore_ascii_case("mdasset.localhost")
                || clean_host.eq_ignore_ascii_case("bookasset.localhost")
                || clean_host.eq_ignore_ascii_case("pdfdoc.localhost")
                || clean_host.eq_ignore_ascii_case("tauri.localhost")
            {
                return Err("Internal protocol hosts cannot be opened externally.".to_string());
            }
            if let Ok(ip) = clean_host.parse::<std::net::Ipv4Addr>() {
                if is_non_public_ipv4(ip) {
                    return Err(
                        "Loopback, link-local, and private network addresses cannot be opened externally."
                            .to_string(),
                    );
                }
            } else if let Some(inner) = clean_host
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
            {
                let ip = inner.parse::<std::net::Ipv6Addr>().map_err(|_| {
                    "Loopback, link-local, and private network addresses cannot be opened externally."
                        .to_string()
                })?;
                if is_non_public_ipv6(ip) {
                    return Err(
                        "Loopback, link-local, and private network addresses cannot be opened externally."
                            .to_string(),
                    );
                }
            } else if is_local_or_private_domain(clean_host) {
                return Err(
                    "Loopback, link-local, and private network addresses cannot be opened externally."
                        .to_string(),
                );
            }
            Ok(parsed.as_str().to_string())
        }
        "mailto" => {
            if parsed.path().trim().is_empty() {
                return Err("External mailto URL is missing an address.".to_string());
            }
            Ok(parsed.as_str().to_string())
        }
        _ => Err("Only http://, https://, and mailto: URLs can be opened externally.".to_string()),
    }
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), String> {
    let valid = validate_external_url(&url)?;

    run_blocking(move || {
        #[cfg(windows)]
        {
            open_windows_external_url(&valid)
        }

        #[cfg(target_os = "macos")]
        {
            let mut child = std::process::Command::new("open")
                .arg(&valid)
                .spawn()
                .map_err(|err| format!("Failed to open URL: {err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }

        #[cfg(all(desktop, unix, not(target_os = "macos")))]
        {
            let mut child = std::process::Command::new("xdg-open")
                .arg(&valid)
                .spawn()
                .map_err(|err| format!("Failed to open URL: {err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }

        #[cfg(mobile)]
        {
            let _ = valid;
            Err("移动端暂不支持直接拉起外部浏览器，已复制链接地址。".to_string())
        }
    })
    .await
}

#[tauri::command]
pub fn hide_to_tray(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.ack_close_event();
    #[cfg(mobile)]
    {
        let _ = app;
        return Err("移动端不支持系统托盘。".to_string());
    }
    #[cfg(desktop)]
    {
        if !state.is_tray_available() {
            return Err("System tray is currently unavailable.".to_string());
        }
        crate::persist_window_bounds_if_enabled(&app);
        if let Some(window) = app.get_webview_window("main") {
            window.hide().map_err(|err| err.to_string())?;
        }
        Ok(())
    }
}

#[tauri::command]
pub fn ack_close_event(state: State<'_, AppState>) {
    state.ack_close_event();
}

#[tauri::command]
pub fn finalize_exit(generation: Option<u64>, app: AppHandle, state: State<'_, AppState>) -> bool {
    if state.try_finalize_exit(generation) {
        #[cfg(desktop)]
        crate::persist_window_bounds_if_enabled(&app);
        if let Some(wm_state) = app.try_state::<crate::window_mode::WindowModeState>() {
            wm_state.shutdown();
        }
        app.exit(0);
        true
    } else {
        false
    }
}

#[tauri::command]
pub fn cancel_graceful_exit(app: AppHandle, state: State<'_, AppState>) {
    state.ack_close_event();
    state.cancel_exit();
    #[cfg(desktop)]
    crate::tray::show_and_focus_main_window(&app);
    #[cfg(mobile)]
    let _ = app;
}

#[tauri::command]
pub fn show_main_window(app: AppHandle) {
    #[cfg(desktop)]
    crate::tray::show_and_focus_main_window(&app);
    #[cfg(mobile)]
    let _ = app;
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
    session
        .last_position_save_seq
        .insert(position_seq_key(&doc_path), pos_seq);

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
                ws.snapshot.kind == WorkspaceKind::Folder
                    && ws.scope.allows_document(&canonical_file)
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

            session
                .store
                .update_and_save(|persisted| {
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

            session.workspaces = merge_workspace_list(&session.workspaces, active_ws.clone());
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

    session
        .store
        .update_and_save(|persisted| {
            if !use_ephemeral_workspace {
                persisted.add_opened_target(target.clone());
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

    if use_ephemeral_workspace {
        session.ephemeral_workspace = Some(active_ws.clone());
        session.active = Some(active_ws);
    } else {
        session.workspaces = merge_workspace_list(&session.workspaces, active_ws.clone());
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
        session.active = Some(active_ws);
    }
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
    })
}

fn is_windows_reserved_stem(stem: &str) -> bool {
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

pub(crate) fn validate_new_file_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("文件名不能为空。".to_string());
    }
    if trimmed.len() > 200 {
        return Err("文件名过长（最多 200 字符）。".to_string());
    }
    if trimmed == "." || trimmed == ".." {
        return Err("无效的文件名。".to_string());
    }
    if trimmed.ends_with('.') || trimmed.ends_with(' ') {
        return Err("文件名不能以点号或空格结尾。".to_string());
    }
    if trimmed.chars().any(|ch| {
        ch == '\0'
            || ch.is_control()
            || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return Err("文件名包含不支持的字符。".to_string());
    }
    let stem = trimmed.split_once('.').map(|(s, _)| s).unwrap_or(trimmed);
    if stem.is_empty() || is_windows_reserved_stem(stem) {
        return Err("文件名是系统保留名称，请换一个名称。".to_string());
    }
    if !is_supported_document_file(Path::new(trimmed)) {
        return Err("请保留受支持的扩展名（.md / .mdx / .txt / .log / .csv / .tsv / .html / .htm / .docx / .epub / .mobi / .azw3 / .pdf）。".to_string());
    }
    Ok(trimmed.to_string())
}

fn validate_mutable_document_target(
    raw_path: &Path,
    state: &AppState,
    allow_recent: bool,
) -> Result<PathBuf, String> {
    resolve_scoped_local_path(
        raw_path,
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: "目标文件不在当前已打开工作区内或不可操作。",
        },
    )
}

fn active_path_matches_target(active_path: Option<&str>, target_canonical: &Path) -> bool {
    let Some(ap) = active_path.filter(|s| !s.is_empty()) else {
        return false;
    };
    let ap_path = Path::new(ap);
    if is_unc_path(ap_path) {
        return false;
    }
    canonicalize_local_path(ap_path)
        .map(|canon| paths_equal(&canon, target_canonical))
        .unwrap_or_else(|_| paths_equal(ap_path, target_canonical))
}

fn rescan_workspaces_after_mutation(
    workspaces: &[ActiveWorkspace],
    renamed_single_file: Option<(&Path, &Path)>,
    removed_single_file: Option<&Path>,
) -> Vec<ActiveWorkspace> {
    let mut updated = Vec::with_capacity(workspaces.len());
    for ws in workspaces {
        let mut root_path = PathBuf::from(&ws.snapshot.root_path);
        if ws.snapshot.kind == WorkspaceKind::SingleFile {
            if let Some(removed) = removed_single_file {
                if paths_equal(&root_path, removed) {
                    continue;
                }
            }
            if let Some((old_p, new_p)) = renamed_single_file {
                if paths_equal(&root_path, old_p) {
                    root_path = new_p.to_path_buf();
                }
            }
        }
        if !root_path.exists() {
            continue;
        }
        if let Ok(refreshed) = open_target(&root_path) {
            if let Ok(scope) = WorkspaceScope::from_snapshot(&refreshed) {
                updated.push(ActiveWorkspace {
                    scope,
                    snapshot: refreshed,
                });
            }
        }
    }
    updated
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
    })
}

#[tauri::command]
pub async fn remove_recent_file(path: String, app: AppHandle) -> Result<Vec<RecentEntry>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        remove_recent_file_impl(&path, &state)
    })
    .await
}

pub(crate) fn remove_recent_file_impl(
    path: &str,
    state: &AppState,
) -> Result<Vec<RecentEntry>, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| {
            persisted.remove_recent_file(path);
        })
        .map_err(|err| err.to_string())?;
    Ok(session.store.state().recent_files.clone())
}

#[tauri::command]
pub async fn prune_missing_recent_files(app: AppHandle) -> Result<PruneRecentResponse, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        prune_missing_recent_files_impl(&state)
    })
    .await
}

pub(crate) fn prune_missing_recent_files_impl(
    state: &AppState,
) -> Result<PruneRecentResponse, String> {
    let snapshot: Vec<RecentEntry> = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.state().recent_files.clone()
    };

    let removed_keys: HashSet<String> = snapshot
        .iter()
        .filter(|r| !is_valid_recent_local_file(&r.path))
        .map(|r| path_compare_key_local(&r.path))
        .collect();

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let mut removed_count = 0usize;
    if !removed_keys.is_empty() {
        session
            .store
            .update_and_save(|persisted| {
                let before = persisted.recent_files.len();
                persisted
                    .recent_files
                    .retain(|r| !removed_keys.contains(&path_compare_key_local(&r.path)));
                removed_count = before.saturating_sub(persisted.recent_files.len());
            })
            .map_err(|err| err.to_string())?;
    }

    Ok(PruneRecentResponse {
        recent_files: session.store.state().recent_files.clone(),
        removed_count,
    })
}

#[tauri::command]
pub async fn remove_library_item(
    path: String,
    active_path: Option<String>,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FileMutationResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = remove_library_item_with_stamp(&path, active_path.as_deref(), stamp, &state)?;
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
pub async fn batch_remove_library_items(
    paths: Vec<String>,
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
            batch_remove_library_items_with_stamp(&paths, active_path.as_deref(), stamp, &state)?;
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
pub async fn add_to_shelf(
    path: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FileMutationResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = add_to_shelf_with_stamp(&path, stamp, &state)?;
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
        Ok(res)
    })
    .await
}

pub(crate) fn add_to_shelf_with_stamp(
    path: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<FileMutationResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: true,
            require_supported_doc: true,
            opaque_error: OPAQUE_SCOPE_ERR,
        },
    )?;
    let canonical_path = Path::new(&canonical);
    let display_path = canonical_display_path(canonical_path)
        .to_string_lossy()
        .into_owned();

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let already_present = session.workspaces.iter().any(|ws| {
        (ws.snapshot.kind == WorkspaceKind::SingleFile
            && paths_equal(Path::new(&ws.snapshot.root_path), canonical_path))
            || (ws.snapshot.kind == WorkspaceKind::Folder
                && ws.scope.allows_document(canonical_path))
    });
    if already_present {
        session.last_committed = stamp;
        return Ok(FileMutationResponse {
            document: None,
            active_changed: false,
            workspace: session.active.as_ref().map(|w| w.snapshot.clone()),
            position: None,
            renamed_path: None,
            workspaces: session
                .workspaces
                .iter()
                .map(|ws| ws.snapshot.clone())
                .collect(),
            recent_files: session.store.state().recent_files.clone(),
            favorite_files: session.store.state().favorite_files.clone(),
        });
    }

    let snapshot = open_target(&canonical).map_err(|e| e.to_string())?;
    let active_ws = ActiveWorkspace {
        scope: WorkspaceScope::from_snapshot(&snapshot).map_err(|e| e.to_string())?,
        snapshot,
    };
    session
        .store
        .update_and_save(|persisted| {
            persisted.add_opened_target(WorkspaceTarget {
                kind: WorkspaceKind::SingleFile,
                path: display_path,
            });
        })
        .map_err(|err| err.to_string())?;

    let ephemeral_matches = session.ephemeral_workspace.as_ref().is_some_and(|ws| {
        (ws.snapshot.kind == WorkspaceKind::SingleFile
            && paths_equal(Path::new(&ws.snapshot.root_path), canonical_path))
            || (ws.snapshot.kind == WorkspaceKind::Folder
                && ws.scope.allows_document(canonical_path))
    });
    session.workspaces = merge_workspace_list(&session.workspaces, active_ws);
    if ephemeral_matches {
        session.ephemeral_workspace = None;
    }
    session.last_committed = stamp;

    Ok(FileMutationResponse {
        document: None,
        active_changed: false,
        workspace: session.active.as_ref().map(|w| w.snapshot.clone()),
        position: None,
        renamed_path: None,
        workspaces: session
            .workspaces
            .iter()
            .map(|ws| ws.snapshot.clone())
            .collect(),
        recent_files: session.store.state().recent_files.clone(),
        favorite_files: session.store.state().favorite_files.clone(),
    })
}

pub(crate) fn remove_library_item_with_stamp(
    path: &str,
    active_path: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<FileMutationResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    let raw_path = Path::new(path);
    if is_unc_path(raw_path) {
        return Err("不支持操作网络路径或设备路径。".to_string());
    }
    let target_canon = canonical_display_path(raw_path);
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
            .find(|ws| {
                ws.snapshot.kind == WorkspaceKind::SingleFile
                    && paths_equal(Path::new(&ws.snapshot.root_path), &target_canon)
            })
            .cloned();

        let remaining: Vec<ActiveWorkspace> = session
            .workspaces
            .iter()
            .filter(|ws| {
                !(ws.snapshot.kind == WorkspaceKind::SingleFile
                    && paths_equal(Path::new(&ws.snapshot.root_path), &target_canon))
            })
            .cloned()
            .collect();

        let removed_active = removed_ws.is_some()
            && (session.active.as_ref().is_some_and(|a| {
                a.snapshot.kind == WorkspaceKind::SingleFile
                    && paths_equal(Path::new(&a.snapshot.root_path), &target_canon)
            }) || active_canon.as_ref().is_some_and(|ap_canon| {
                paths_equal(ap_canon, &target_canon)
                    && !remaining
                        .iter()
                        .any(|ws| ws.scope.allows_document(ap_canon))
            }));

        // Persist BEFORE mutating in-memory `session.workspaces` so save failures roll back cleanly.
        session
            .store
            .update_and_save(|persisted| {
                persisted.remove_single_file_library_item(path);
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
        return Ok(FileMutationResponse {
            workspace: session.active.as_ref().map(|a| a.snapshot.clone()),
            workspaces: snapshots_of(&session.workspaces),
            recent_files: session.store.state().recent_files.clone(),
            favorite_files: session.store.state().favorite_files.clone(),
            active_changed: false,
            document: None,
            position: None,
            renamed_path: None,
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
    })
}

pub(crate) fn batch_remove_library_items_with_stamp(
    paths: &[String],
    active_path: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<FileMutationResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let mut targets: Vec<PathBuf> = Vec::new();
    for path in paths {
        if path.trim().is_empty() {
            continue;
        }
        let raw_path = Path::new(path);
        if is_unc_path(raw_path) {
            return Err("不支持操作网络路径或设备路径。".to_string());
        }
        let target_canon = canonical_display_path(raw_path);
        if !targets.iter().any(|t| paths_equal(t, &target_canon)) {
            targets.push(target_canon);
        }
    }
    let active_canon = active_path
        .filter(|s| !s.is_empty())
        .map(Path::new)
        .filter(|p| !is_unc_path(p))
        .map(canonical_display_path);
    let matches_target = |candidate: &Path| targets.iter().any(|t| paths_equal(candidate, t));

    let (remaining, removed_active, recent_files, favorite_files) = {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if state.is_request_stale(stamp) || stamp < session.last_committed {
            return Err(STALE_REQUEST_ERR.to_string());
        }
        ensure_pdf_export_navigation_allowed(state)?;

        let removed_ws = session.workspaces.iter().any(|ws| {
            ws.snapshot.kind == WorkspaceKind::SingleFile
                && matches_target(Path::new(&ws.snapshot.root_path))
        });

        let remaining: Vec<ActiveWorkspace> = session
            .workspaces
            .iter()
            .filter(|ws| {
                !(ws.snapshot.kind == WorkspaceKind::SingleFile
                    && matches_target(Path::new(&ws.snapshot.root_path)))
            })
            .cloned()
            .collect();

        let removed_active = removed_ws
            && (session.active.as_ref().is_some_and(|a| {
                a.snapshot.kind == WorkspaceKind::SingleFile
                    && matches_target(Path::new(&a.snapshot.root_path))
            }) || active_canon.as_ref().is_some_and(|ap_canon| {
                matches_target(ap_canon)
                    && !remaining
                        .iter()
                        .any(|ws| ws.scope.allows_document(ap_canon))
            }));

        // Persist BEFORE mutating in-memory `session.workspaces` so save failures roll back cleanly.
        session
            .store
            .update_and_save(|persisted| {
                for target in &targets {
                    persisted.remove_single_file_library_item(&normalize_display_path(target));
                }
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
        return Ok(FileMutationResponse {
            workspace: session.active.as_ref().map(|a| a.snapshot.clone()),
            workspaces: snapshots_of(&session.workspaces),
            recent_files: session.store.state().recent_files.clone(),
            favorite_files: session.store.state().favorite_files.clone(),
            active_changed: false,
            document: None,
            position: None,
            renamed_path: None,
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
    })
}

#[tauri::command]
pub async fn clear_recent_files(app: AppHandle) -> Result<PruneRecentResponse, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        clear_recent_files_impl(&state)
    })
    .await
}

pub(crate) fn clear_recent_files_impl(state: &AppState) -> Result<PruneRecentResponse, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let mut removed_count = 0usize;
    session
        .store
        .update_and_save(|persisted| {
            removed_count = persisted.clear_recent_files();
        })
        .map_err(|err| err.to_string())?;
    Ok(PruneRecentResponse {
        recent_files: Vec::new(),
        removed_count,
    })
}

#[tauri::command]
pub async fn clear_library_records(
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<FileMutationResponse>, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    let stamp = state.register_request(session_epoch, request_seq);
    ensure_pdf_export_navigation_allowed(&state)?;

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .message("确定要清空当前书架吗？\n\n将移出所有已打开的文件与文件夹、最近阅读及收藏记录，不会删除本地原文件。")
        .title("确认清空书架")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "清空书架".to_string(),
            "取消".to_string(),
        ));
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.parent(&window);
    }

    let confirmed = run_blocking(move || Ok(dialog.blocking_show())).await?;
    if !confirmed {
        return Ok(None);
    }

    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = clear_library_records_with_stamp(stamp, &state)?;
        sync_watcher_from_state(&app, &state, None);
        Ok(Some(res))
    })
    .await
}

pub(crate) fn clear_library_records_with_stamp(
    stamp: RequestStamp,
    state: &AppState,
) -> Result<FileMutationResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    if state.is_request_stale(stamp) || stamp < session.last_committed {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    session
        .store
        .update_and_save(|persisted| {
            persisted.clear_library_records();
        })
        .map_err(|err| err.to_string())?;

    session.workspaces.clear();
    session.ephemeral_workspace = None;
    session.active = None;
    session.active_format = None;
    session.active_document_path = None;
    session.pending_relative_link = None;
    session.last_committed = stamp;
    state.prune_secondary_scope(&[]);
    state.sync_active_scope(None);

    Ok(FileMutationResponse {
        workspace: None,
        workspaces: Vec::new(),
        recent_files: session.store.state().recent_files.clone(),
        favorite_files: session.store.state().favorite_files.clone(),
        active_changed: true,
        document: None,
        position: None,
        renamed_path: None,
    })
}

#[tauri::command]
pub async fn reset_reading_position(path: String, app: AppHandle) -> Result<bool, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        reset_reading_position_impl(&path, &state)
    })
    .await
}

pub(crate) fn reset_reading_position_impl(path: &str, state: &AppState) -> Result<bool, String> {
    if is_unc_path(Path::new(path)) {
        return Err("不支持操作网络路径或设备路径。".to_string());
    }
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let mut removed = false;
    session
        .store
        .update_and_save(|persisted| {
            removed = persisted.clear_position(path);
        })
        .map_err(|err| err.to_string())?;
    Ok(removed)
}

#[tauri::command]
pub async fn reveal_in_explorer(
    path: String,
    open_dir: Option<bool>,
    app: AppHandle,
) -> Result<(), String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let canonical = resolve_scoped_local_path(
            Path::new(&path),
            &state,
            ScopeCheckPolicy {
                allow_dirs: true,
                allow_recent: true,
                allow_favorite: true,
                require_supported_doc: false,
                opaque_error: "目标路径不在当前已打开工作区或最近阅读记录中，或不可用。",
            },
        )?;

        let display_path = normalize_display_path(&canonical);
        if display_path.chars().any(|ch| ch.is_control() || ch == '"') {
            return Err("路径包含非法字符，无法在资源管理器中显示。".to_string());
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let explorer_exe = std::env::var_os("SystemRoot")
                .map(|root| PathBuf::from(root).join("explorer.exe"))
                .filter(|p| p.is_file())
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows\explorer.exe"));
            let mut cmd = std::process::Command::new(explorer_exe);
            let is_drive_root = display_path.len() == 3
                && display_path.as_bytes()[0].is_ascii_alphabetic()
                && display_path.ends_with(":\\");
            if (open_dir == Some(true) && canonical.is_dir()) || is_drive_root {
                let cleaned = if is_drive_root {
                    display_path.as_str()
                } else {
                    display_path.trim_end_matches('\\')
                };
                if is_drive_root {
                    cmd.raw_arg(cleaned);
                } else {
                    cmd.raw_arg(format!("\"{cleaned}\""));
                }
            } else {
                let cleaned = display_path.trim_end_matches('\\');
                cmd.raw_arg(format!("/select,\"{cleaned}\""));
            }
            cmd.spawn()
                .map_err(|err| format!("无法打开资源管理器：{err}"))?;
            Ok(())
        }

        #[cfg(target_os = "macos")]
        {
            let mut cmd = std::process::Command::new("open");
            if open_dir == Some(true) && canonical.is_dir() {
                cmd.arg(&display_path);
            } else {
                cmd.arg("-R").arg(&display_path);
            }
            let mut child = cmd.spawn().map_err(|err| format!("无法打开访达：{err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }

        #[cfg(all(desktop, unix, not(target_os = "macos")))]
        {
            let target_dir = if canonical.is_dir() {
                canonical.as_path()
            } else {
                canonical.parent().unwrap_or(canonical.as_path())
            };
            let mut child = std::process::Command::new("xdg-open")
                .arg(target_dir)
                .spawn()
                .map_err(|err| format!("无法打开文件管理器：{err}"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }

        #[cfg(mobile)]
        {
            let _ = (canonical, display_path, open_dir);
            Err("移动端暂不支持打开系统文件管理器。".to_string())
        }
    })
    .await
}

#[tauri::command]
pub async fn rename_scoped_file(
    path: String,
    new_name: String,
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
            rename_scoped_file_with_stamp(&path, &new_name, active_path.as_deref(), stamp, &state)?;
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

fn rename_no_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};
        use windows_core::PCWSTR;

        let src_w: Vec<u16> = src
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_w: Vec<u16> = dst
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `src_w` and `dst_w` are null-terminated UTF-16 buffers valid for the call.
        unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                MOVE_FILE_FLAGS(0),
            )
        }
        .map_err(|err| std::io::Error::from_raw_os_error(err.code().0 & 0xFFFF))
    }

    #[cfg(unix)]
    {
        match fs::hard_link(src, dst) {
            Ok(()) => {
                if let Err(err) = fs::remove_file(src) {
                    let _ = fs::remove_file(dst);
                    return Err(err);
                }
                Ok(())
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::Unsupported
                        | std::io::ErrorKind::CrossesDevices
                        | std::io::ErrorKind::PermissionDenied
                ) =>
            {
                match fs::symlink_metadata(dst) {
                    Ok(_) => Err(std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        "destination already exists",
                    )),
                    Err(meta_err) if meta_err.kind() == std::io::ErrorKind::NotFound => {
                        fs::rename(src, dst)
                    }
                    Err(meta_err) => Err(meta_err),
                }
            }
            Err(err) => Err(err),
        }
    }
}

pub(crate) fn rename_scoped_file_with_stamp(
    path: &str,
    new_name: &str,
    active_path: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<FileMutationResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    let valid_name = validate_new_file_name(new_name)?;
    let canonical = validate_mutable_document_target(Path::new(path), state, false)?;

    let parent = canonical
        .parent()
        .ok_or_else(|| "无法确定文件所在目录。".to_string())?;
    let dest = parent.join(&valid_name);
    let old_display = normalize_display_path(&canonical);
    let old_name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    // Block unconfirmed cross-format escalation from non-asset formats (.txt/.pdf/etc.) to
    // local-asset-bearing formats (.md/.html) in SingleFile mode (would unlock parent-dir mdasset://).
    let old_fmt = DocumentFormat::from_path(&canonical);
    let new_fmt = DocumentFormat::from_path(&dest);
    if !old_fmt.is_some_and(|f| f.supports_relative_local_assets())
        && new_fmt.is_some_and(|f| f.supports_relative_local_assets())
    {
        let covered_by_folder = state.get_workspaces().iter().any(|ws| {
            ws.snapshot.kind == WorkspaceKind::Folder && ws.scope.allows_document(&canonical)
        });
        if !covered_by_folder {
            return Err(
                "出于安全考虑，单文件模式下不支持将当前文档直接重命名为 Markdown 或 HTML 格式，请先打开所在文件夹后再操作。"
                    .to_string(),
            );
        }
    }

    // Distinguish true self/case-only rename from colliding distinct file (including symlinks).
    let dest_meta = match fs::symlink_metadata(&dest) {
        Ok(m) => Some(m),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(format!("检查目标文件名失败：{err}")),
    };
    let same_file_case = if dest_meta
        .as_ref()
        .is_some_and(|meta| meta.file_type().is_symlink())
    {
        false
    } else if paths_equal(&canonical, &dest) {
        true
    } else if dest_meta.is_some() {
        canonicalize_local_path(&dest)
            .map(|dest_canon| paths_equal(&canonical, &dest_canon))
            .unwrap_or(false)
    } else {
        false
    };
    if !same_file_case && dest_meta.is_some() {
        return Err("目标文件名已存在，请换一个名称。".to_string());
    }

    // Compute `active_changed` against BOTH caller path AND authoritative backend active path.
    let active_changed = active_path_matches_target(active_path, &canonical)
        || state
            .get_active_document_path()
            .is_some_and(|p| paths_equal(&p, &canonical));

    if old_name != valid_name {
        let rename_res = if same_file_case {
            fs::rename(&canonical, &dest)
        } else {
            rename_no_replace(&canonical, &dest)
        };
        rename_res.map_err(|err| {
            if err.kind() == std::io::ErrorKind::AlreadyExists {
                "目标文件名已存在，请换一个名称。".to_string()
            } else {
                format!("重命名失败：{err}")
            }
        })?;
    }
    let new_canonical = canonicalize_local_path(&dest).unwrap_or_else(|_| dest.clone());
    let new_display = normalize_display_path(&new_canonical);

    let current_workspaces = state.get_workspaces();
    let refreshed_workspaces = rescan_workspaces_after_mutation(
        &current_workspaces,
        Some((&canonical, &new_canonical)),
        None,
    );

    let new_owning = refreshed_workspaces
        .iter()
        .find(|ws| ws.scope.allows_document(&new_canonical))
        .cloned();

    let (next_doc, next_pos) = if active_changed {
        if let Some(ref owning) = new_owning {
            let saved_section = saved_section_for_path(state, &canonical);
            let dialect = state.current_dialect();
            match read_document_in_scope_at_section(
                &new_canonical,
                saved_section,
                &owning.scope,
                &dialect,
            ) {
                Ok(doc) => (Some(doc), None),
                Err(err) => {
                    // Roll back rename when changing extensions makes the active document unreadable.
                    if old_name != valid_name {
                        if let Err(rollback_err) = fs::rename(&dest, &canonical) {
                            return Err(format!(
                                "重命名后无法读取该文档，且自动恢复原文件名失败（原错误：{err}；回滚错误：{rollback_err}）"
                            ));
                        }
                    }
                    return Err(format!(
                        "重命名后无法读取该文档（已自动恢复原文件名）：{err}"
                    ));
                }
            }
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let new_title_opt = next_doc.as_ref().map(|d| d.title.as_str());
    // Migrate sidecar annotations outside `session` lock after readability rollback checks passed.
    if !paths_equal(&canonical, &new_canonical) || old_name != valid_name {
        let portable_root = resolve_portable_root_for_doc(&canonical, state, true);
        if let Err(err) = state.annotations.rename_document_with_root(
            &canonical,
            &new_canonical,
            portable_root.as_deref(),
        ) {
            eprintln!("Failed to migrate annotations on rename: {err}");
        }
    }

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    ensure_pdf_export_navigation_allowed(state)?;
    let _ = session.store.update_and_save(|persisted| {
        persisted.rename_file_history(&old_display, &new_display, &valid_name, new_title_opt);
    });

    // Patch matching workspaces inside the *current* `session.workspaces` so concurrent opens/closes aren't lost.
    let mut merged: Vec<ActiveWorkspace> = Vec::with_capacity(session.workspaces.len());
    for cur in &session.workspaces {
        let cur_root = Path::new(&cur.snapshot.root_path);
        let match_root = if cur.snapshot.kind == WorkspaceKind::SingleFile
            && paths_equal(cur_root, &canonical)
        {
            new_canonical.as_path()
        } else {
            cur_root
        };
        if let Some(refreshed) = refreshed_workspaces.iter().find(|ws| {
            ws.snapshot.kind == cur.snapshot.kind
                && paths_equal(Path::new(&ws.snapshot.root_path), match_root)
        }) {
            merged.push(refreshed.clone());
        } else {
            merged.push(cur.clone());
        }
    }
    session.workspaces = merged;

    let is_current = !state.is_request_stale(stamp) && stamp >= session.last_committed;
    let effective_active_changed = active_changed && is_current;

    if is_current {
        if active_changed {
            session.active = new_owning.clone();
            session.active_format = next_doc.as_ref().map(|d| d.format);
            session.active_document_path = next_doc
                .as_ref()
                .and_then(|d| d.path.as_deref())
                .map(PathBuf::from);
            session.pending_relative_link = None;
        } else if let Some(cur_active) = session.active.as_ref() {
            let cur_root = PathBuf::from(&cur_active.snapshot.root_path);
            let target_root = if cur_active.snapshot.kind == WorkspaceKind::SingleFile
                && paths_equal(&cur_root, &canonical)
            {
                new_canonical.clone()
            } else {
                cur_root
            };
            let matched = session
                .workspaces
                .iter()
                .find(|ws| {
                    ws.snapshot.kind == cur_active.snapshot.kind
                        && paths_equal(Path::new(&ws.snapshot.root_path), &target_root)
                })
                .cloned();
            if let Some(ws) = matched {
                let was_renamed_single = cur_active.snapshot.kind == WorkspaceKind::SingleFile
                    && paths_equal(Path::new(&cur_active.snapshot.root_path), &canonical);
                session.active = Some(ws);
                if was_renamed_single {
                    session.active_document_path = Some(new_canonical.clone());
                    session.active_format = DocumentFormat::from_path(&new_canonical);
                }
            } else {
                // Never carry a stale `active_format` onto a different fallback workspace!
                session.active = session.workspaces.first().cloned();
                session.active_format = None;
                session.active_document_path = None;
            }
        }
        session.last_committed = stamp;
        state.sync_active_scope(session.active.as_ref().and_then(|a| {
            if session.active_format.is_some() || a.snapshot.kind == WorkspaceKind::Folder {
                Some(ActiveScopeSnapshot {
                    scope: a.scope.clone(),
                    active_format: session.active_format,
                })
            } else {
                None
            }
        }));
    } else if let Some(cur_active) = session.active.as_ref().cloned() {
        // Keep `session.active` and `active_scope` referentially consistent with `session.workspaces`
        // even when a concurrent request bumped `latest_request_seq` after the disk rename.
        if cur_active.snapshot.kind == WorkspaceKind::SingleFile
            && paths_equal(Path::new(&cur_active.snapshot.root_path), &canonical)
        {
            let replacement = session
                .workspaces
                .iter()
                .find(|ws| {
                    ws.snapshot.kind == WorkspaceKind::SingleFile
                        && paths_equal(Path::new(&ws.snapshot.root_path), &new_canonical)
                })
                .cloned();
            session.active = replacement;
            session.active_document_path = session.active.as_ref().map(|_| new_canonical.clone());
            session.active_format = session
                .active
                .as_ref()
                .and_then(|_| DocumentFormat::from_path(&new_canonical));
            state.sync_active_scope(session.active.as_ref().map(|a| ActiveScopeSnapshot {
                scope: a.scope.clone(),
                active_format: session.active_format,
            }));
        } else if session
            .active_document_path
            .as_deref()
            .is_some_and(|p| paths_equal(p, &canonical))
        {
            session.active_document_path = Some(new_canonical.clone());
            session.active_format = DocumentFormat::from_path(&new_canonical);
            state.sync_active_scope(Some(ActiveScopeSnapshot {
                scope: cur_active.scope.clone(),
                active_format: session.active_format,
            }));
        }
    }

    let replacement = {
        let new_fmt = DocumentFormat::from_path(&new_canonical);
        new_fmt.and_then(|fmt| {
            WorkspaceScope::from_single_file(&new_canonical)
                .ok()
                .map(|next_scope| ActiveScopeSnapshot {
                    scope: next_scope,
                    active_format: Some(fmt),
                })
        })
    };
    state.update_secondary_single_file_if_matches(&canonical, replacement);
    state.prune_secondary_scope(&session.workspaces);

    let active_snapshot = session.active.as_ref().map(|a| a.snapshot.clone());
    let pos = if effective_active_changed {
        session.store.get_position(&new_display).or(next_pos)
    } else {
        None
    };

    Ok(FileMutationResponse {
        workspace: active_snapshot,
        workspaces: snapshots_of(&session.workspaces),
        recent_files: session.store.state().recent_files.clone(),
        favorite_files: session.store.state().favorite_files.clone(),
        active_changed: effective_active_changed,
        document: if effective_active_changed {
            next_doc
        } else {
            None
        },
        position: pos,
        renamed_path: Some(new_display),
    })
}

#[cfg(desktop)]
fn move_file_to_recycle_bin(canonical: &Path) -> Result<(), String> {
    let display = normalize_display_path(canonical);
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        use windows::Win32::Storage::FileSystem::GetVolumePathNameW;
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
            COINIT_DISABLE_OLE1DDE,
        };
        use windows::Win32::UI::Shell::{
            FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName,
            FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE, FOF_NOCONFIRMATION, FOF_NOERRORUI,
            FOF_NORECURSION, FOF_SILENT,
        };
        use windows_core::PCWSTR;
        use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};

        let mut wide_path: Vec<u16> = display.encode_utf16().collect();
        wide_path.push(0);

        let perform = move || -> Result<(), String> {
            // Resolve true volume mount root (handles directory mount points) before querying Recycle Bin.
            let mut vol_buf = vec![0u16; 32768];
            // SAFETY: `wide_path` is null-terminated UTF-16 and `vol_buf` is valid writable memory.
            let vol_ok = unsafe { GetVolumePathNameW(PCWSTR(wide_path.as_ptr()), &mut vol_buf) };
            if vol_ok.is_err() {
                return Err(
                    "无法确认目标磁盘是否支持系统回收站，已取消删除以防止文件被永久移除。"
                        .to_string(),
                );
            }
            let mut info = SHQUERYRBINFO {
                cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
                i64Size: 0,
                i64NumItems: 0,
            };
            // SAFETY: `vol_buf` contains a null-terminated volume root path from `GetVolumePathNameW`.
            let query_hr = unsafe { SHQueryRecycleBinW(vol_buf.as_ptr(), &mut info) };
            if query_hr < 0 {
                return Err(
                    "目标磁盘不支持系统回收站，已取消删除以防止文件被永久移除。".to_string()
                );
            }

            // Inner scope ensures all COM interface pointers drop BEFORE `CoUninitialize`.
            let op_result: Result<(), String> = (|| {
                // SAFETY: Executed on an initialized STA thread.
                let op: IFileOperation =
                    unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL) }
                        .map_err(|err| format!("无法创建系统回收站操作对象：{err}"))?;
                let flags = FOFX_RECYCLEONDELETE
                    | FOFX_ADDUNDORECORD
                    | FOF_NOCONFIRMATION
                    | FOF_SILENT
                    | FOF_NOERRORUI
                    | FOF_NORECURSION;
                unsafe { op.SetOperationFlags(flags) }
                    .map_err(|err| format!("设置回收站操作标志失败：{err}"))?;
                let item: IShellItem =
                    unsafe { SHCreateItemFromParsingName(PCWSTR(wide_path.as_ptr()), None) }
                        .map_err(|err| format!("无法定位待删除文件：{err}"))?;
                unsafe { op.DeleteItem(&item, None) }
                    .map_err(|err| format!("登记回收站删除操作失败：{err}"))?;
                unsafe { op.PerformOperations() }.map_err(|err| {
                    format!(
                        "移入回收站失败（可能因未启用回收站、超过配额或文件被占用），已取消操作以防永久删除：{err}"
                    )
                })?;
                let aborted = unsafe { op.GetAnyOperationsAborted() }
                    .map_err(|err| format!("检查回收站操作结果失败：{err}"))?;
                if aborted.as_bool() {
                    return Err(
                        "移入回收站操作被系统中止（可能无法安全放入回收站或文件被占用），文件未被永久删除。"
                            .to_string(),
                    );
                }
                Ok(())
            })();
            op_result
        };

        // SAFETY: Initializes COM STA for `IFileOperation`.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr == RPC_E_CHANGED_MODE {
            let handle = std::thread::spawn(move || {
                // SAFETY: Fresh thread has no COM apartment initialized yet.
                let thread_hr = unsafe {
                    CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
                };
                if thread_hr.is_err() {
                    return Err("无法初始化系统回收站组件。".to_string());
                }
                let res = perform();
                // SAFETY: Matches successful `CoInitializeEx` on this thread; COM objects already dropped inside `perform`.
                unsafe { CoUninitialize() };
                res
            });
            return handle
                .join()
                .map_err(|_| "移入回收站任务异常终止。".to_string())?;
        }
        if hr.is_err() {
            return Err("无法初始化系统回收站组件。".to_string());
        }
        let res = perform();
        // SAFETY: Matches successful `CoInitializeEx` above; COM objects already dropped inside `perform`.
        unsafe { CoUninitialize() };
        res
    }

    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "tell application \"Finder\" to delete POSIX file (item 1 of argv)",
                "-e",
                "end run",
                "--",
                &display,
            ])
            .status()
            .map_err(|err| format!("移入废纸篓失败：{err}"))?;
        if !status.success() {
            return Err("移入废纸篓失败。".to_string());
        }
        Ok(())
    }

    #[cfg(all(desktop, unix, not(target_os = "macos")))]
    {
        let status = std::process::Command::new("gio")
            .args(["trash", "--", &display])
            .status()
            .map_err(|err| format!("移入回收站失败：{err}"))?;
        if !status.success() {
            return Err("移入回收站失败。".to_string());
        }
        Ok(())
    }

    #[cfg(mobile)]
    {
        let _ = display;
        fs::remove_file(canonical).map_err(|err| format!("移除已导入文档失败：{err}"))
    }
}

fn validate_trash_target(path: &str, state: &AppState) -> Result<PathBuf, String> {
    validate_mutable_document_target(Path::new(path), state, true)
}

#[tauri::command]
pub async fn trash_scoped_file(
    path: String,
    active_path: Option<String>,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<FileMutationResponse>, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    let stamp = state.register_request(session_epoch, request_seq);
    let canonical = {
        let state = app.state::<AppState>();
        validate_trash_target(&path, &state)?
    };
    let display = normalize_display_path(&canonical);
    let file_name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| display.clone());

    #[cfg(mobile)]
    let (dialog_title, dialog_msg, confirm_label) = (
        "确认永久移除副本",
        format!(
            "确定要永久删除书架中的本地副本吗？\n\n{}\n{}\n\n不会影响原位置的文件，删除后无法恢复。",
            file_name, display
        ),
        "永久删除".to_string(),
    );
    #[cfg(desktop)]
    let (dialog_title, dialog_msg, confirm_label) = (
        "确认移入回收站",
        format!(
            "确定要将以下文件移入回收站吗？\n\n{}\n{}\n\n你可以随时从系统回收站恢复该文件。",
            file_name, display
        ),
        "移入回收站".to_string(),
    );

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .message(dialog_msg)
        .title(dialog_title)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            confirm_label,
            "取消".to_string(),
        ));
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.parent(&window);
    }

    let confirmed = run_blocking(move || Ok(dialog.blocking_show())).await?;
    if !confirmed {
        return Ok(None);
    }

    #[cfg(mobile)]
    let mobile_lib_canon = {
        let lib_dir = crate::mobile_io::mobile_library_dir(&app)?;
        canonicalize_local_path(&lib_dir)
            .map_err(|_| "书架目录不存在或不可访问，已取消删除。".to_string())?
    };

    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = trash_scoped_file_with_deleter_confirmed(
            &path,
            Some(&canonical),
            active_path.as_deref(),
            stamp,
            &state,
            |target| {
                #[cfg(mobile)]
                {
                    if !path_is_within(target, &mobile_lib_canon) {
                        return Err("仅允许删除已导入到应用书架目录中的副本。".to_string());
                    }
                    fs::remove_file(target).map_err(|err| format!("移除已导入文档失败：{err}"))
                }
                #[cfg(desktop)]
                {
                    move_file_to_recycle_bin(target)
                }
            },
        )?;
        let next_active_doc = if res.active_changed {
            res.document.as_ref().and_then(|d| d.path.as_deref())
        } else {
            active_path.as_deref()
        };
        sync_watcher_from_state(&app, &state, next_active_doc);
        Ok(Some(res))
    })
    .await
}

#[cfg(test)]
pub(crate) fn trash_scoped_file_with_deleter<F>(
    path: &str,
    active_path: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
    deleter: F,
) -> Result<FileMutationResponse, String>
where
    F: FnOnce(&Path) -> Result<(), String>,
{
    trash_scoped_file_with_deleter_confirmed(path, None, active_path, stamp, state, deleter)
}

pub(crate) fn trash_scoped_file_with_deleter_confirmed<F>(
    path: &str,
    expected_canonical: Option<&Path>,
    active_path: Option<&str>,
    stamp: RequestStamp,
    state: &AppState,
    deleter: F,
) -> Result<FileMutationResponse, String>
where
    F: FnOnce(&Path) -> Result<(), String>,
{
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;

    // Re-validate right before deletion to prevent TOCTOU scope drift or dialog target swap.
    let canonical = validate_trash_target(path, state)?;
    if let Some(expected) = expected_canonical {
        if !paths_equal(&canonical, expected) {
            return Err("目标文件在确认期间已发生变化，已取消删除。".to_string());
        }
    }
    let display = normalize_display_path(&canonical);

    // Compute `active_changed` against BOTH caller path AND authoritative backend active path.
    let active_changed = active_path_matches_target(active_path, &canonical)
        || state
            .get_active_document_path()
            .is_some_and(|p| paths_equal(&p, &canonical));

    deleter(&canonical)?;
    let portable_root = resolve_portable_root_for_doc(&canonical, state, true);
    if let Err(err) = state
        .annotations
        .remove_document_with_root(&canonical, portable_root.as_deref())
    {
        eprintln!("Failed to remove trashed file annotations: {err}");
    }

    let current_workspaces = state.get_workspaces();
    let refreshed_workspaces =
        rescan_workspaces_after_mutation(&current_workspaces, None, Some(&canonical));

    let mut fallback_ws: Option<ActiveWorkspace> = None;
    let mut next_doc: Option<RenderedDocument> = None;
    if active_changed {
        let cur_active_root = state
            .get_active_workspace()
            .map(|a| PathBuf::from(a.snapshot.root_path));
        fallback_ws = cur_active_root
            .as_deref()
            .and_then(|root| {
                refreshed_workspaces
                    .iter()
                    .find(|ws| paths_equal(Path::new(&ws.snapshot.root_path), root))
                    .cloned()
            })
            .or_else(|| {
                refreshed_workspaces
                    .iter()
                    .find(|ws| ws.snapshot.initial_file.is_some())
                    .cloned()
            })
            .or_else(|| refreshed_workspaces.first().cloned());

        if let Some(ref ws) = fallback_ws {
            let next_file = ws
                .snapshot
                .initial_file
                .as_deref()
                .or_else(|| first_file_in_nodes(&ws.snapshot.tree));
            if let Some(fp) = next_file {
                let target_file = Path::new(fp);
                if !is_unc_path(target_file) && target_file.exists() {
                    let saved_section = saved_section_for_path(state, target_file);
                    let dialect = state.current_dialect();
                    next_doc = read_document_in_scope_at_section(
                        target_file,
                        saved_section,
                        &ws.scope,
                        &dialect,
                    )
                    .ok();
                }
            }
        }
    }

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    ensure_pdf_export_navigation_allowed(state)?;
    let is_current = !state.is_request_stale(stamp) && stamp >= session.last_committed;
    let effective_active_changed = active_changed && is_current;

    let _ = session.store.update_and_save(|persisted| {
        persisted.remove_file_history(&display);
        if effective_active_changed {
            persisted.last_target = fallback_ws.as_ref().map(|ws| WorkspaceTarget {
                kind: ws.snapshot.kind,
                path: ws.snapshot.root_path.clone(),
            });
            persisted.last_active_file = next_doc.as_ref().and_then(|d| d.path.clone());
        }
    });

    // Patch matching workspaces inside current `session.workspaces` (removing deleted SingleFile root).
    let mut merged: Vec<ActiveWorkspace> = Vec::with_capacity(session.workspaces.len());
    for cur in &session.workspaces {
        let cur_root = Path::new(&cur.snapshot.root_path);
        if cur.snapshot.kind == WorkspaceKind::SingleFile && paths_equal(cur_root, &canonical) {
            continue;
        }
        if let Some(refreshed) = refreshed_workspaces.iter().find(|ws| {
            ws.snapshot.kind == cur.snapshot.kind
                && paths_equal(Path::new(&ws.snapshot.root_path), cur_root)
        }) {
            merged.push(refreshed.clone());
        } else {
            merged.push(cur.clone());
        }
    }
    session.workspaces = merged;
    state.prune_secondary_scope(&session.workspaces);

    if is_current {
        if active_changed {
            session.active = fallback_ws;
            session.active_format = next_doc.as_ref().map(|d| d.format);
            session.active_document_path = next_doc
                .as_ref()
                .and_then(|d| d.path.as_deref())
                .map(PathBuf::from);
            session.pending_relative_link = None;
        } else if let Some(cur_active) = session.active.as_ref() {
            let cur_root = PathBuf::from(&cur_active.snapshot.root_path);
            let matched = session
                .workspaces
                .iter()
                .find(|ws| {
                    ws.snapshot.kind == cur_active.snapshot.kind
                        && paths_equal(Path::new(&ws.snapshot.root_path), &cur_root)
                })
                .cloned();
            if let Some(ws) = matched {
                session.active = Some(ws);
            } else {
                session.active = session.workspaces.first().cloned();
                session.active_format = None;
                session.active_document_path = None;
            }
        }
        session.last_committed = stamp;
        state.sync_active_scope(session.active.as_ref().and_then(|a| {
            if session.active_format.is_some() || a.snapshot.kind == WorkspaceKind::Folder {
                Some(ActiveScopeSnapshot {
                    scope: a.scope.clone(),
                    active_format: session.active_format,
                })
            } else {
                None
            }
        }));
    } else if let Some(cur_active) = session.active.as_ref().cloned() {
        // Keep `session.active` and `active_scope` referentially consistent after disk deletion.
        if cur_active.snapshot.kind == WorkspaceKind::SingleFile
            && paths_equal(Path::new(&cur_active.snapshot.root_path), &canonical)
        {
            session.active = None;
            session.active_format = None;
            session.active_document_path = None;
            state.sync_active_scope(None);
        } else if session
            .active_document_path
            .as_deref()
            .is_some_and(|p| paths_equal(p, &canonical))
        {
            session.active_document_path = None;
            session.active_format = None;
            state.sync_active_scope(if cur_active.snapshot.kind == WorkspaceKind::Folder {
                Some(ActiveScopeSnapshot {
                    scope: cur_active.scope.clone(),
                    active_format: None,
                })
            } else {
                None
            });
        }
    }

    state.prune_secondary_scope(&session.workspaces);
    let active_snapshot = session.active.as_ref().map(|a| a.snapshot.clone());
    let pos = if effective_active_changed {
        next_doc
            .as_ref()
            .and_then(|d| d.path.as_deref())
            .and_then(|p| session.store.get_position(p))
    } else {
        None
    };

    Ok(FileMutationResponse {
        workspace: active_snapshot,
        workspaces: snapshots_of(&session.workspaces),
        recent_files: session.store.state().recent_files.clone(),
        favorite_files: session.store.state().favorite_files.clone(),
        active_changed: effective_active_changed,
        document: if effective_active_changed {
            next_doc
        } else {
            None
        },
        position: pos,
        renamed_path: None,
    })
}

fn validate_scoped_annotation_doc(path: &str, state: &AppState) -> Result<PathBuf, String> {
    resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: false,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: "目标文档不在当前已打开工作区内或不可用。",
        },
    )
}

fn resolve_portable_root_for_doc(
    canonical: &Path,
    state: &AppState,
    always_if_folder_has_portable_dir: bool,
) -> Option<PathBuf> {
    let storage_mode = state
        .session
        .lock()
        .ok()
        .map(|s| s.store.state().annotation_storage)
        .unwrap_or(AnnotationStorageMode::AppData);
    if !always_if_folder_has_portable_dir
        && storage_mode != AnnotationStorageMode::WorkspacePortable
    {
        return None;
    }

    let matching_folders: Vec<(usize, PathBuf)> = state
        .get_workspaces()
        .into_iter()
        .filter(|ws| ws.snapshot.kind == WorkspaceKind::Folder)
        .filter_map(|ws| {
            let root = PathBuf::from(&ws.snapshot.root_path);
            if path_is_within(canonical, &root)
                && !path_has_ignored_dir_relative_to(canonical, &root)
            {
                if always_if_folder_has_portable_dir {
                    let ann_dir = root
                        .join(PORTABLE_REED_DIR)
                        .join(PORTABLE_ANNOTATIONS_SUBDIR);
                    if !ann_dir.exists() {
                        return None;
                    }
                }
                Some((root.components().count(), root))
            } else {
                None
            }
        })
        .collect();

    matching_folders
        .into_iter()
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, root)| root)
}

#[tauri::command]
pub async fn search_workspace(
    query: String,
    case_sensitive: Option<bool>,
    format_filter: Option<DocumentFormat>,
    root_filter: Option<String>,
    limit: Option<usize>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<WorkspaceSearchResponse, String> {
    let my_seq = state.next_search_seq();
    let opts = SearchOptions {
        query,
        case_sensitive: case_sensitive.unwrap_or(false),
        limit: limit.unwrap_or(200),
        max_hits_per_file: 5,
        format_filter,
        root_filter,
    };
    run_blocking(move || {
        let state = app.state::<AppState>();
        search_workspace_impl(opts, my_seq, &state)
    })
    .await
}

pub(crate) fn search_workspace_impl(
    options: SearchOptions,
    search_seq: u64,
    state: &AppState,
) -> Result<WorkspaceSearchResponse, String> {
    let pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = state
        .get_workspaces()
        .into_iter()
        .map(|ws| (ws.scope, ws.snapshot))
        .collect();
    state
        .search_engine
        .search_workspaces(&pairs, &options, || {
            state.current_search_seq() != search_seq
        })
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn list_annotations(path: String, app: AppHandle) -> Result<Vec<Annotation>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        list_annotations_impl(&path, &state)
    })
    .await
}

pub(crate) fn list_annotations_impl(
    path: &str,
    state: &AppState,
) -> Result<Vec<Annotation>, String> {
    let canonical = validate_scoped_annotation_doc(path, state)?;
    let portable_root = resolve_portable_root_for_doc(&canonical, state, false);
    state
        .annotations
        .list_with_root(&canonical, portable_root.as_deref())
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn create_annotation(
    path: String,
    anchor: AnnotationAnchor,
    color: HighlightColor,
    note: String,
    app: AppHandle,
) -> Result<Annotation, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        create_annotation_impl(&path, anchor, color, note, &state)
    })
    .await
}

pub(crate) fn create_annotation_impl(
    path: &str,
    anchor: AnnotationAnchor,
    color: HighlightColor,
    note: String,
    state: &AppState,
) -> Result<Annotation, String> {
    let canonical = validate_scoped_annotation_doc(path, state)?;
    let portable_root = resolve_portable_root_for_doc(&canonical, state, false);
    state
        .annotations
        .create_with_root(&canonical, portable_root.as_deref(), anchor, color, note)
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn update_annotation(
    path: String,
    id: String,
    color: Option<HighlightColor>,
    note: Option<String>,
    app: AppHandle,
) -> Result<Annotation, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        update_annotation_impl(&path, &id, color, note, &state)
    })
    .await
}

pub(crate) fn update_annotation_impl(
    path: &str,
    id: &str,
    color: Option<HighlightColor>,
    note: Option<String>,
    state: &AppState,
) -> Result<Annotation, String> {
    let canonical = validate_scoped_annotation_doc(path, state)?;
    let portable_root = resolve_portable_root_for_doc(&canonical, state, false);
    state
        .annotations
        .update_with_root(&canonical, portable_root.as_deref(), id, color, note)
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn delete_annotation(path: String, id: String, app: AppHandle) -> Result<bool, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        delete_annotation_impl(&path, &id, &state)
    })
    .await
}

pub(crate) fn delete_annotation_impl(
    path: &str,
    id: &str,
    state: &AppState,
) -> Result<bool, String> {
    let canonical = validate_scoped_annotation_doc(path, state)?;
    let portable_root = resolve_portable_root_for_doc(&canonical, state, false);
    state
        .annotations
        .delete_with_root(&canonical, portable_root.as_deref(), id)
        .map_err(|err| err.to_string())
}

fn build_annotations_markdown_export(
    path: &str,
    doc_title: Option<&str>,
    state: &AppState,
) -> Result<(String, String), String> {
    let canonical = validate_scoped_annotation_doc(path, state)?;
    let portable_root = resolve_portable_root_for_doc(&canonical, state, false);
    let items = state
        .annotations
        .list_with_root(&canonical, portable_root.as_deref())
        .map_err(|err| err.to_string())?;
    if items.is_empty() {
        return Err("当前文档还没有批注可导出。".to_string());
    }
    let fallback_stem = canonical
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty());
    let title = doc_title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(fallback_stem.as_deref())
        .unwrap_or("未命名文档");
    let display_path = normalize_display_path(&canonical);
    let md = render_annotations_markdown(title, &display_path, &items);
    let file_stem = fallback_stem.as_deref().unwrap_or("annotations");
    let default_file_name = format!("{}-批注.md", sanitize_export_file_stem(file_stem));
    Ok((md, default_file_name))
}

#[tauri::command]
pub async fn export_annotations_markdown(
    path: String,
    doc_title: Option<String>,
    app: AppHandle,
) -> Result<String, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        export_annotations_markdown_impl(&path, doc_title.as_deref(), &state)
    })
    .await
}

pub(crate) fn export_annotations_markdown_impl(
    path: &str,
    doc_title: Option<&str>,
    state: &AppState,
) -> Result<String, String> {
    build_annotations_markdown_export(path, doc_title, state).map(|(md, _)| md)
}

fn sanitize_export_file_stem(raw: &str) -> String {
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
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']);
    let head = trimmed.split_once('.').map(|(s, _)| s).unwrap_or(trimmed);
    if trimmed.is_empty() || head.is_empty() || is_windows_reserved_stem(head) {
        "annotations".to_string()
    } else {
        trimmed.chars().take(120).collect()
    }
}

#[tauri::command]
pub async fn list_all_annotations(
    color_filter: Option<HighlightColor>,
    query: Option<String>,
    app: AppHandle,
) -> Result<GlobalAnnotationsResponse, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        list_all_annotations_impl(color_filter, query.as_deref(), &state)
    })
    .await
}

pub(crate) fn list_all_annotations_impl(
    color_filter: Option<HighlightColor>,
    query: Option<&str>,
    state: &AppState,
) -> Result<GlobalAnnotationsResponse, String> {
    let (workspaces, recent_titles, meta_titles) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let mut rec_titles: HashMap<String, String> = HashMap::new();
        for r in &session.store.state().recent_files {
            if !r.title.trim().is_empty() {
                rec_titles.insert(path_compare_key_local(&r.path), r.title.clone());
            }
        }
        let mut m_titles: HashMap<String, String> = HashMap::new();
        for (k, m) in &session.store.state().book_metadata {
            if let Some(t) = m.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                m_titles.insert(path_compare_key_local(k), t.to_string());
            }
        }
        let mut ws_list = session.workspaces.clone();
        if let Some(eph) = &session.ephemeral_workspace {
            ws_list.push(eph.clone());
        }
        (ws_list, rec_titles, m_titles)
    };

    let q_lower = query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase());

    let mut group_map: HashMap<String, (GlobalAnnotationDocumentGroup, HashSet<String>)> =
        HashMap::new();

    let mut push_doc = |doc_path_raw: &str,
                        workspace_root: Option<String>,
                        workspace_name: Option<String>,
                        storage_source: &str,
                        annotations: Vec<Annotation>| {
        if annotations.is_empty() {
            return;
        }
        let norm_path = normalize_display_path(Path::new(doc_path_raw));
        let key = path_compare_key_local(&norm_path);
        let file_name = Path::new(&norm_path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| norm_path.clone());
        let fallback_stem = Path::new(&norm_path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| file_name.clone());
        let doc_title = meta_titles
            .get(&key)
            .or_else(|| recent_titles.get(&key))
            .cloned()
            .unwrap_or(fallback_stem);

        let entry = group_map.entry(key).or_insert_with(|| {
            (
                GlobalAnnotationDocumentGroup {
                    doc_path: norm_path.clone(),
                    doc_title: doc_title.clone(),
                    file_name,
                    workspace_root: workspace_root.clone(),
                    workspace_name: workspace_name.clone(),
                    storage_source: storage_source.to_string(),
                    annotations: Vec::new(),
                },
                HashSet::new(),
            )
        });
        if storage_source == "portable" {
            entry.0.storage_source = "portable".to_string();
        }
        if entry.0.workspace_root.is_none() && workspace_root.is_some() {
            entry.0.workspace_root = workspace_root;
            entry.0.workspace_name = workspace_name;
        }

        for ann in annotations {
            if !entry.1.insert(ann.id.clone()) {
                continue;
            }
            if let Some(color) = color_filter {
                if ann.color != color {
                    continue;
                }
            }
            if let Some(ref needle) = q_lower {
                let matched = entry.0.doc_title.to_lowercase().contains(needle)
                    || entry.0.file_name.to_lowercase().contains(needle)
                    || ann.anchor.exact.to_lowercase().contains(needle)
                    || ann.note.to_lowercase().contains(needle)
                    || ann
                        .anchor
                        .heading_title
                        .as_deref()
                        .is_some_and(|h| h.to_lowercase().contains(needle));
                if !matched {
                    continue;
                }
            }
            entry.0.annotations.push(ann);
        }
    };

    // Scan portable `.reed/annotations` first so dedup prefers authoritative workspace notes.
    for ws in &workspaces {
        if ws.snapshot.kind != WorkspaceKind::Folder {
            continue;
        }
        let root_path = Path::new(&ws.snapshot.root_path);
        if let Ok(portable_docs) = FileAnnotationStore::list_all_portable_sidecars(root_path) {
            for (rel_posix, doc_anns) in portable_docs {
                let full_path =
                    root_path.join(rel_posix.replace('/', std::path::MAIN_SEPARATOR_STR));
                push_doc(
                    &full_path.to_string_lossy(),
                    Some(ws.snapshot.root_path.clone()),
                    Some(ws.snapshot.display_name.clone()),
                    "portable",
                    doc_anns.annotations,
                );
            }
        }
    }

    if let Ok(app_docs) = state.annotations.list_all_app_data_sidecars() {
        for doc_anns in app_docs {
            let p = PathBuf::from(&doc_anns.doc_path);
            let matched_ws = workspaces.iter().find(|ws| {
                ws.snapshot.kind == WorkspaceKind::Folder && ws.scope.allows_document(&p)
            });
            push_doc(
                &doc_anns.doc_path,
                matched_ws.map(|ws| ws.snapshot.root_path.clone()),
                matched_ws.map(|ws| ws.snapshot.display_name.clone()),
                "app-data",
                doc_anns.annotations,
            );
        }
    }

    let mut groups: Vec<GlobalAnnotationDocumentGroup> = group_map
        .into_values()
        .map(|(mut g, _)| {
            g.annotations.sort_by(|a, b| {
                b.updated_at
                    .cmp(&a.updated_at)
                    .then_with(|| a.anchor.source_line.cmp(&b.anchor.source_line))
            });
            g
        })
        .filter(|g| !g.annotations.is_empty())
        .collect();

    groups.sort_by(|a, b| {
        let a_latest = a.annotations.first().map(|n| n.updated_at).unwrap_or(0);
        let b_latest = b.annotations.first().map(|n| n.updated_at).unwrap_or(0);
        b_latest
            .cmp(&a_latest)
            .then_with(|| a.doc_title.cmp(&b.doc_title))
    });

    let total_annotations: usize = groups.iter().map(|g| g.annotations.len()).sum();
    let total_documents = groups.len();
    Ok(GlobalAnnotationsResponse {
        groups,
        total_annotations,
        total_documents,
    })
}

#[tauri::command]
pub async fn export_all_annotations_markdown(
    color_filter: Option<HighlightColor>,
    query: Option<String>,
    app: AppHandle,
) -> Result<String, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        export_all_annotations_markdown_impl(color_filter, query.as_deref(), &state)
    })
    .await
}

pub(crate) fn export_all_annotations_markdown_impl(
    color_filter: Option<HighlightColor>,
    query: Option<&str>,
    state: &AppState,
) -> Result<String, String> {
    let response = list_all_annotations_impl(color_filter, query, state)?;
    if response.total_annotations == 0 {
        return Err("当前筛选条件下没有可导出的批注。".to_string());
    }
    Ok(render_all_annotations_markdown(&response.groups))
}

#[tauri::command]
pub async fn save_all_annotations_markdown(
    color_filter: Option<HighlightColor>,
    query: Option<String>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    let markdown = {
        let app_clone = app.clone();
        run_blocking(move || {
            let state = app_clone.state::<AppState>();
            export_all_annotations_markdown_impl(color_filter, query.as_deref(), &state)
        })
        .await?
    };

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .file()
        .set_title("导出全部批注为 Markdown")
        .set_file_name("reed-all-annotations.md")
        .add_filter("Markdown", &["md"]);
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
                crate::mobile_io::write_mobile_picked_file(&app_clone, other, markdown.as_bytes())
                    .map(Some)
            })
            .await;
        }
        #[cfg(desktop)]
        FilePath::Url(_) => return Err("不支持导出到该目标位置。".to_string()),
    };

    let saved = dest.clone();
    run_blocking(move || {
        FileAnnotationStore::write_markdown_export(&dest, &markdown).map_err(|e| e.to_string())
    })
    .await?;
    Ok(Some(normalize_display_path(&saved)))
}

#[tauri::command]
pub async fn save_annotations_markdown(
    path: String,
    doc_title: Option<String>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    let (markdown, default_name) = {
        let app_clone = app.clone();
        run_blocking(move || {
            let state = app_clone.state::<AppState>();
            build_annotations_markdown_export(&path, doc_title.as_deref(), &state)
        })
        .await?
    };

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .file()
        .set_title("导出批注为 Markdown")
        .set_file_name(&default_name)
        .add_filter("Markdown", &["md"]);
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
                crate::mobile_io::write_mobile_picked_file(&app_clone, other, markdown.as_bytes())
                    .map(Some)
            })
            .await;
        }
        #[cfg(desktop)]
        FilePath::Url(_) => return Err("不支持导出到该目标位置。".to_string()),
    };

    run_blocking(move || {
        reader_core::FileAnnotationStore::write_markdown_export(&dest, &markdown).map_err(
            |err| match err {
                reader_core::CoreError::OutOfScope(_) => {
                    "不支持导出到网络路径、设备路径或包含符号链接的目录。".to_string()
                }
                reader_core::CoreError::InvalidPath(_) => {
                    "导出文件名不合法，请使用 .md / .markdown 扩展名且避免保留名称或覆盖符号链接。"
                        .to_string()
                }
                other => format!("保存导出文件失败：{other}"),
            },
        )?;
        Ok(Some(normalize_display_path(&dest)))
    })
    .await
}

fn ensure_active_exportable_document(state: &AppState) -> Result<PathBuf, String> {
    let session = state.session.lock().map_err(|e| e.to_string())?;
    let Some(doc_path) = session.active_document_path.clone() else {
        return Err("当前没有可导出的打开文档。".to_string());
    };
    if session.active_format == Some(DocumentFormat::Pdf) {
        return Err("PDF 文档本身不支持再次导出为 PDF。".to_string());
    }
    Ok(doc_path)
}

#[cfg(any(desktop, test))]
fn sanitize_pdf_export_file_name(
    raw_title: Option<&str>,
    active_doc_path: Option<&Path>,
) -> String {
    let fallback_stem = active_doc_path
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("document");
    let raw_stem = raw_title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_stem);
    let without_ext = if raw_stem.len() > 4
        && raw_stem.as_bytes()[raw_stem.len() - 4..].eq_ignore_ascii_case(b".pdf")
    {
        &raw_stem[..raw_stem.len() - 4]
    } else {
        raw_stem
    };
    let cleaned: String = without_ext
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
    let truncated: String = cleaned.trim().chars().take(120).collect();
    let trimmed = truncated.trim_end_matches(['.', ' ']);
    let head = trimmed
        .split_once('.')
        .map(|(s, _)| s)
        .unwrap_or(trimmed)
        .trim_end_matches(['.', ' ']);
    let stem = if trimmed.is_empty() || head.is_empty() || is_windows_reserved_stem(head) {
        "document".to_string()
    } else {
        trimmed.to_string()
    };
    format!("{stem}.pdf")
}

fn map_pdf_export_validation_error(err: reader_core::CoreError) -> String {
    match err {
        reader_core::CoreError::OutOfScope(_) => {
            "不支持导出到网络路径、设备路径或包含符号链接的目录。".to_string()
        }
        reader_core::CoreError::InvalidPath(_) => {
            "导出文件名不合法，请使用 .pdf 扩展名且避免保留名称或覆盖符号链接。".to_string()
        }
        other => format!("导出路径校验失败：{other}"),
    }
}

#[tauri::command]
pub async fn pick_pdf_export_target(
    doc_title: Option<String>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<u64>, String> {
    #[cfg(not(windows))]
    {
        let _ = (doc_title, window, app);
        return Err("当前平台暂不支持原生 PDF 导出。".to_string());
    }

    #[cfg(windows)]
    {
        use tauri_plugin_dialog::{DialogExt, FilePath};

        let (default_name, source_doc_path, session_epoch) = {
            let app_clone = app.clone();
            run_blocking(move || {
                let state = app_clone.state::<AppState>();
                if state.is_pdf_export_in_progress() {
                    return Err("正在导出 PDF，请等待当前导出完成。".to_string());
                }
                let active_path = ensure_active_exportable_document(&state)?;
                let epoch = state.current_session_epoch();
                let default_name = sanitize_pdf_export_file_name(
                    doc_title.as_deref(),
                    Some(active_path.as_path()),
                );
                Ok((default_name, active_path, epoch))
            })
            .await?
        };

        let dialog = app
            .dialog()
            .file()
            .set_title("导出为 PDF")
            .set_file_name(&default_name)
            .add_filter("PDF", &["pdf"])
            .set_parent(&window);

        let picked = run_blocking(move || Ok(dialog.blocking_save_file())).await?;
        let Some(picked_path) = picked else {
            app.state::<AppState>().clear_pending_pdf_export();
            return Ok(None);
        };

        let dest = match picked_path {
            FilePath::Path(p) => p,
            FilePath::Url(_) => {
                app.state::<AppState>().clear_pending_pdf_export();
                return Err("不支持导出到该目标位置。".to_string());
            }
        };

        run_blocking(move || {
            let state = app.state::<AppState>();
            let current_doc = ensure_active_exportable_document(&state).inspect_err(|_| {
                state.clear_pending_pdf_export();
            })?;
            if !paths_equal(&current_doc, &source_doc_path)
                || state.current_session_epoch() != session_epoch
            {
                state.clear_pending_pdf_export();
                return Err("当前打开的文档已变更，请重新选择导出位置。".to_string());
            }
            let safe_dest = reader_core::validate_pdf_export_path(&dest).map_err(|err| {
                state.clear_pending_pdf_export();
                map_pdf_export_validation_error(err)
            })?;
            let token = state.authorize_pdf_export(safe_dest, source_doc_path, session_epoch);
            Ok(Some(token))
        })
        .await
    }
}

#[tauri::command]
pub async fn export_authorized_pdf(
    token: u64,
    paper_size: PaperSize,
    orientation: PageOrientation,
    include_backgrounds: bool,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<String, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        let guard = state
            .try_begin_pdf_export()
            .ok_or_else(|| "正在导出 PDF，请等待当前导出完成。".to_string())?;
        let authorized = state
            .take_authorized_pdf_export(token)
            .ok_or_else(|| "PDF 导出授权已失效，请重新选择保存位置。".to_string())?;
        if authorized.session_epoch != state.current_session_epoch() {
            return Err("会话状态已刷新，请重新选择 PDF 保存位置。".to_string());
        }
        let current_doc = ensure_active_exportable_document(&state)?;
        if !paths_equal(&current_doc, &authorized.source_doc_path) {
            return Err("当前文档已切换，已取消导出以免写入错误文件。".to_string());
        }

        let display_dest = normalize_display_path(&authorized.dest_path);
        let options = PdfExportOptions {
            output_path: display_dest.clone(),
            paper_size,
            orientation,
            include_backgrounds,
            margin_top_in: 0.55,
            margin_bottom_in: 0.55,
            margin_left_in: 0.55,
            margin_right_in: 0.55,
        };
        crate::pdf_export::WebView2PdfExporter::new(window)
            .export_pdf_with_guard(&options, guard)
            .map_err(|err| match err {
                reader_core::CoreError::OutOfScope(_) | reader_core::CoreError::InvalidPath(_) => {
                    map_pdf_export_validation_error(err)
                }
                other => other.to_string(),
            })?;
        Ok(display_dest)
    })
    .await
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

#[tauri::command]
pub async fn toggle_favorite_file(
    path: String,
    title: Option<String>,
    app: AppHandle,
) -> Result<ToggleFavoriteResponse, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        toggle_favorite_file_impl(&path, title.as_deref(), &state)
    })
    .await
}

pub(crate) fn toggle_favorite_file_impl(
    path: &str,
    title: Option<&str>,
    state: &AppState,
) -> Result<ToggleFavoriteResponse, String> {
    // Allow unpinning an already-favorited document even if it was deleted on disk.
    {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        if session.store.is_favorite(path) {
            session
                .store
                .update_and_save(|persisted| {
                    persisted.remove_favorite(path);
                })
                .map_err(|err| err.to_string())?;
            return Ok(ToggleFavoriteResponse {
                is_favorite: false,
                favorite_files: session.store.state().favorite_files.clone(),
            });
        }
    }

    let canonical = resolve_scoped_local_path(
        Path::new(path),
        state,
        ScopeCheckPolicy {
            allow_dirs: false,
            allow_recent: true,
            allow_favorite: false,
            require_supported_doc: true,
            opaque_error: "目标文档不在当前已打开工作区或最近阅读记录中，或不可收藏。",
        },
    )?;

    let owning = state.find_workspace_for_document(&canonical);

    let display = normalize_display_path(&canonical);
    let file_name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| display.clone());
    let fallback_stem = canonical
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_name.clone());

    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    let recent_match = session.store.find_recent(&display);
    let resolved_title = title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .or_else(|| {
            recent_match
                .as_ref()
                .map(|r| r.title.trim())
                .filter(|t| !t.is_empty())
                .map(str::to_string)
        })
        .unwrap_or(fallback_stem);

    let ws_target = owning
        .map(|ws| WorkspaceTarget {
            kind: ws.snapshot.kind,
            path: ws.snapshot.root_path,
        })
        .or_else(|| {
            recent_match.as_ref().and_then(|r| {
                Some(WorkspaceTarget {
                    kind: r.workspace_kind?,
                    path: r.workspace_root.clone()?,
                })
            })
        })
        .or_else(|| {
            Some(WorkspaceTarget {
                kind: WorkspaceKind::SingleFile,
                path: display.clone(),
            })
        });

    let mut added = false;
    session
        .store
        .update_and_save(|persisted| {
            added =
                persisted.toggle_favorite(display, resolved_title, file_name, ws_target.as_ref());
        })
        .map_err(|err| err.to_string())?;

    Ok(ToggleFavoriteResponse {
        is_favorite: added,
        favorite_files: session.store.state().favorite_files.clone(),
    })
}

#[tauri::command]
pub async fn open_favorite_file(
    path: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = open_favorite_file_with_stamp(&path, stamp, &state)?;
        sync_watcher_from_state(
            &app,
            &state,
            res.document.as_ref().and_then(|d| d.path.as_deref()),
        );
        Ok(res)
    })
    .await
}

pub(crate) fn open_favorite_file_with_stamp(
    path: &str,
    stamp: RequestStamp,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    if state.is_request_stale(stamp) {
        return Err(STALE_REQUEST_ERR.to_string());
    }
    ensure_pdf_export_navigation_allowed(state)?;
    let favorite_entry = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.find_favorite(path)
    };
    let favorite_entry =
        favorite_entry.ok_or_else(|| format!("File is not in favorites: {path}"))?;

    let target_file = Path::new(&favorite_entry.path);
    if is_unc_path(target_file) {
        return Err(format!(
            "Network (UNC) or device paths are not supported: {}",
            favorite_entry.path
        ));
    }
    let meta = fs::symlink_metadata(target_file).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!("Favorite file no longer exists: {}", favorite_entry.path)
        } else {
            format!("Unable to inspect favorite file: {err}")
        }
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("Favorite target must be a regular local file (not a symlink).".to_string());
    }

    let canonical_target = canonicalize_local_path(target_file).map_err(|err| err.to_string())?;
    if path_has_reparse_point_component(target_file)
        || !paths_equal(&canonical_target, Path::new(&favorite_entry.path))
    {
        return Err("收藏路径已变化或经过重解析点，已拒绝打开。".to_string());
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
            });
        }
    }

    if favorite_entry.workspace_kind == Some(WorkspaceKind::Folder) {
        if let Some(root_str) = favorite_entry.workspace_root.as_deref() {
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
                | DocumentFormat::Pdf => {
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

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupExportSummary {
    pub path: String,
    pub document_count: usize,
    pub annotation_count: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupImportSummary {
    pub theme: ThemeMode,
    pub preferences: ReaderPreferences,
    pub restored_documents: usize,
    pub merged_annotations: usize,
    pub unmatched_documents: usize,
}

fn append_secondary_query_to_internal_src(html: &str) -> String {
    const PREFIXES: &[&str] = &[
        "http://mdasset.localhost/",
        "https://mdasset.localhost/",
        "mdasset://localhost/",
        "http://bookasset.localhost/",
        "https://bookasset.localhost/",
        "bookasset://localhost/",
    ];
    let mut out = String::with_capacity(html.len() + 64);
    let mut rest = html;
    while let Some(idx) = rest.find("src=\"") {
        let after_key = idx + 5;
        out.push_str(&rest[..after_key]);
        let val_rest = &rest[after_key..];
        let Some(end_quote) = val_rest.find('"') else {
            out.push_str(val_rest);
            return out;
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
            out.push_str(hash_part);
        } else {
            out.push_str(url);
        }
        out.push('"');
        rest = &val_rest[end_quote + 1..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn tag_secondary_document_urls(doc: &mut RenderedDocument) {
    if !doc.html.is_empty() {
        doc.html = append_secondary_query_to_internal_src(&doc.html);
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
            *url = format!("{base}?pane=secondary{hash_part}");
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
        if !state.commit_secondary_scope_if_gen(
            sec_gen,
            ActiveScopeSnapshot {
                scope: owning.scope,
                active_format: Some(doc.format),
            },
        ) {
            return Err(STALE_REQUEST_ERR.to_string());
        }
    }
    tag_secondary_document_urls(&mut doc);
    Ok(doc)
}

#[tauri::command]
pub fn clear_secondary_document(state: State<'_, AppState>) {
    if !state.is_pdf_export_in_progress() {
        state.clear_secondary_scope();
    }
}

#[tauri::command]
pub async fn set_annotation_storage(
    mode: AnnotationStorageMode,
    app: AppHandle,
) -> Result<AnnotationStorageMode, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        set_annotation_storage_impl(mode, &state)
    })
    .await
}

pub(crate) fn set_annotation_storage_impl(
    mode: AnnotationStorageMode,
    state: &AppState,
) -> Result<AnnotationStorageMode, String> {
    let mut session = state.session.lock().map_err(|e| e.to_string())?;
    session
        .store
        .update_and_save(|persisted| persisted.set_annotation_storage(mode))
        .map_err(|err| err.to_string())?;
    Ok(mode)
}

fn collect_workspace_file_index(state: &AppState) -> Vec<(PathBuf, String, String, String)> {
    fn walk_nodes(
        nodes: &[WorkspaceNode],
        root: &Path,
        out: &mut Vec<(PathBuf, String, String, String)>,
    ) {
        for node in nodes {
            if node.is_dir {
                walk_nodes(&node.children, root, out);
            } else {
                let pb = PathBuf::from(&node.path);
                let canon_str = normalize_display_path(&canonical_display_path(&pb));
                let rel_hint = strip_prefix_components(Path::new(&canon_str), root)
                    .map(|rel| {
                        rel.components()
                            .filter_map(|c| match c {
                                std::path::Component::Normal(s) => {
                                    Some(s.to_string_lossy().into_owned())
                                }
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join("/")
                    })
                    .unwrap_or_else(|| node.name.clone());
                out.push((
                    PathBuf::from(&canon_str),
                    canon_str.replace('\\', "/").to_lowercase(),
                    rel_hint.replace('\\', "/").to_lowercase(),
                    node.name.to_lowercase(),
                ));
            }
        }
    }

    let mut out = Vec::new();
    let mut seen_canon = std::collections::HashSet::new();
    for ws in state.get_workspaces() {
        let root = PathBuf::from(&ws.snapshot.root_path);
        walk_nodes(&ws.snapshot.tree, &root, &mut out);
    }
    out.retain(|(_, c_key, _, _)| seen_canon.insert(c_key.clone()));
    out
}

pub(crate) fn build_sync_backup_bundle(state: &AppState) -> Result<PortableBackupBundle, String> {
    let (theme, preferences, annotation_storage) = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let s = session.store.state();
        (s.theme, s.preferences.clone(), s.annotation_storage)
    };

    let workspaces = state.get_workspaces();
    let mut merged: std::collections::BTreeMap<String, PortableDocumentBackup> =
        std::collections::BTreeMap::new();

    let mut insert_sidecar = |doc_path_str: String, rel_hint: String, anns: Vec<Annotation>| {
        let file_name = Path::new(&doc_path_str)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| doc_path_str.clone());
        let key = normalize_display_path(Path::new(&doc_path_str))
            .replace('\\', "/")
            .to_lowercase();
        if !merged.contains_key(&key) && merged.len() >= MAX_BACKUP_DOCUMENTS {
            return;
        }
        let entry = merged.entry(key).or_insert_with(|| PortableDocumentBackup {
            file_name,
            relative_hint: rel_hint,
            doc_path: doc_path_str,
            annotations: Vec::new(),
        });
        for ann in anns {
            if let Some(existing) = entry.annotations.iter_mut().find(|a| a.id == ann.id) {
                if ann.updated_at > existing.updated_at {
                    *existing = ann;
                }
            } else {
                entry.annotations.push(ann);
            }
        }
    };

    for sidecar in state
        .annotations
        .list_all_app_data_sidecars()
        .map_err(|err| err.to_string())?
    {
        let doc_pb = PathBuf::from(&sidecar.doc_path);
        let rel_hint = workspaces
            .iter()
            .filter(|ws| ws.snapshot.kind == WorkspaceKind::Folder)
            .find_map(|ws| {
                let root = Path::new(&ws.snapshot.root_path);
                strip_prefix_components(&doc_pb, root).map(|rel| {
                    rel.components()
                        .filter_map(|c| match c {
                            std::path::Component::Normal(s) => {
                                Some(s.to_string_lossy().into_owned())
                            }
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join("/")
                })
            })
            .unwrap_or_default();
        insert_sidecar(sidecar.doc_path, rel_hint, sidecar.annotations);
    }

    for ws in &workspaces {
        if ws.snapshot.kind != WorkspaceKind::Folder {
            continue;
        }
        let Ok(portable_list) =
            FileAnnotationStore::list_all_portable_sidecars(Path::new(&ws.snapshot.root_path))
        else {
            continue;
        };
        for (root_str, sidecar) in portable_list {
            let rel_posix = sidecar.doc_path.replace('\\', "/");
            let rel_path = Path::new(&rel_posix);
            if is_unc_path(rel_path)
                || rel_path.is_absolute()
                || rel_path
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                continue;
            }
            let root_path = Path::new(&root_str);
            let joined = root_path.join(rel_path);
            if !path_is_within(&joined, root_path) {
                continue;
            }
            let full_path = normalize_display_path(&joined);
            insert_sidecar(full_path, rel_posix, sidecar.annotations);
        }
    }

    let exported_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    Ok(PortableBackupBundle {
        version: BACKUP_SCHEMA_VERSION,
        exported_at,
        theme,
        preferences,
        annotation_storage,
        documents: merged.into_values().collect(),
    })
}

pub(crate) fn apply_sync_backup_bundle(
    bundle: PortableBackupBundle,
    state: &AppState,
) -> Result<BackupImportSummary, String> {
    if bundle.version != BACKUP_SCHEMA_VERSION {
        return Err(format!("不支持的备份文件版本：{}", bundle.version));
    }
    if bundle.documents.len() > MAX_BACKUP_DOCUMENTS {
        return Err(format!(
            "备份文件中的文档数量超过上限（最多 {} 篇）。",
            MAX_BACKUP_DOCUMENTS
        ));
    }
    let clean_prefs = bundle.preferences.sanitized();
    let file_index = collect_workspace_file_index(state);
    let mut restored_documents = 0usize;
    let mut merged_annotations = 0usize;
    let mut unmatched_documents = 0usize;

    for doc_backup in &bundle.documents {
        if doc_backup.annotations.is_empty() {
            continue;
        }
        let abs_key = normalize_display_path(Path::new(&doc_backup.doc_path))
            .replace('\\', "/")
            .to_lowercase();
        let rel_key = doc_backup
            .relative_hint
            .trim()
            .replace('\\', "/")
            .trim_start_matches("./")
            .trim_start_matches('/')
            .to_lowercase();
        let name_key = doc_backup.file_name.trim().to_lowercase();

        let target_path = file_index
            .iter()
            .find(|(_, c_key, _, _)| !abs_key.is_empty() && *c_key == abs_key)
            .or_else(|| {
                if rel_key.is_empty() {
                    return None;
                }
                let matches: Vec<_> = file_index
                    .iter()
                    .filter(|(_, _, r_key, _)| {
                        *r_key == rel_key || r_key.ends_with(&format!("/{rel_key}"))
                    })
                    .collect();
                if matches.len() == 1 {
                    Some(matches[0])
                } else {
                    None
                }
            })
            .or_else(|| {
                // Only fall back to bare file name when no relative path hint was supplied.
                if !rel_key.is_empty() || name_key.is_empty() {
                    return None;
                }
                let matches: Vec<_> = file_index
                    .iter()
                    .filter(|(_, _, _, n_key)| *n_key == name_key)
                    .collect();
                if matches.len() == 1 {
                    Some(matches[0])
                } else {
                    None
                }
            })
            .map(|(path, _, _, _)| path.clone());

        let Some(matched_path) = target_path else {
            unmatched_documents += 1;
            continue;
        };

        let Ok(canonical) = validate_scoped_annotation_doc(&matched_path.to_string_lossy(), state)
        else {
            unmatched_documents += 1;
            continue;
        };
        let portable_root = resolve_portable_root_for_doc(&canonical, state, false);
        let merged = state
            .annotations
            .merge_annotations_with_root(
                &canonical,
                portable_root.as_deref(),
                &doc_backup.annotations,
            )
            .map_err(|err| err.to_string())?;
        if merged > 0 {
            restored_documents += 1;
            merged_annotations += merged;
        }
    }

    {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        session
            .store
            .update_and_save(|persisted| {
                // Intentionally keep local `raw_html_policy` & `close_behavior` untouched.
                persisted.set_theme(bundle.theme);
                persisted.set_preferences(clean_prefs.clone());
            })
            .map_err(|err| err.to_string())?;
    }

    Ok(BackupImportSummary {
        theme: bundle.theme,
        preferences: clean_prefs,
        restored_documents,
        merged_annotations,
        unmatched_documents,
    })
}

#[tauri::command]
pub async fn export_sync_backup(
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<BackupExportSummary>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    let bundle = {
        let app_clone = app.clone();
        run_blocking(move || {
            let state = app_clone.state::<AppState>();
            build_sync_backup_bundle(&state)
        })
        .await?
    };

    let document_count = bundle.documents.len();
    let annotation_count: usize = bundle.documents.iter().map(|d| d.annotations.len()).sum();
    let payload =
        serde_json::to_vec_pretty(&bundle).map_err(|err| format!("序列化备份文件失败：{err}"))?;
    if payload.len() > MAX_BACKUP_BYTES {
        return Err("备份数据超过 20 MiB 上限。".to_string());
    }

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .file()
        .set_title("导出配置与批注备份")
        .set_file_name("reed-backup.json")
        .add_filter("JSON 备份", &["json"]);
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
                let saved_label =
                    crate::mobile_io::write_mobile_picked_file(&app_clone, other, &payload)?;
                Ok(Some(BackupExportSummary {
                    path: saved_label,
                    document_count,
                    annotation_count,
                }))
            })
            .await;
        }
        #[cfg(desktop)]
        FilePath::Url(_) => return Err("不支持保存到该位置。".to_string()),
    };

    run_blocking(move || {
        write_safe_export_file(&dest, &["json"], &payload).map_err(|err| match err {
            reader_core::CoreError::OutOfScope(_) => {
                "不支持保存到网络路径、设备路径或符号链接目录。".to_string()
            }
            other => format!("保存备份失败：{other}"),
        })?;
        Ok(Some(BackupExportSummary {
            path: normalize_display_path(&dest),
            document_count,
            annotation_count,
        }))
    })
    .await
}

#[tauri::command]
pub async fn import_sync_backup(
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<BackupImportSummary>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut dialog = app
        .dialog()
        .file()
        .set_title("导入配置与批注备份")
        .add_filter("JSON 备份", &["json"]);
    #[cfg(any(windows, target_os = "macos"))]
    {
        dialog = dialog.set_parent(&window);
    }

    let picked = run_blocking(move || Ok(dialog.blocking_pick_file())).await?;
    let Some(picked_path) = picked else {
        return Ok(None);
    };
    let source_path = match picked_path {
        FilePath::Path(p) => p,
        #[cfg(mobile)]
        other @ FilePath::Url(_) => {
            let app_clone = app.clone();
            return run_blocking(move || {
                let bytes = crate::mobile_io::read_mobile_picked_file_bounded(
                    &app_clone,
                    other,
                    MAX_BACKUP_BYTES,
                )?;
                let raw = String::from_utf8(bytes)
                    .map_err(|_| "备份文件不是有效的 UTF-8 编码。".to_string())?;
                let bundle: PortableBackupBundle =
                    serde_json::from_str(&raw).map_err(|err| format!("备份文件格式无效：{err}"))?;
                let state = app_clone.state::<AppState>();
                let summary = apply_sync_backup_bundle(bundle, &state)?;
                Ok(Some(summary))
            })
            .await;
        }
        #[cfg(desktop)]
        FilePath::Url(_) => return Err("不支持从该位置读取备份。".to_string()),
    };

    run_blocking(move || {
        if is_unc_path(&source_path) || !source_path.is_absolute() {
            return Err("不支持从网络路径、相对路径或设备路径导入备份。".to_string());
        }
        let mut prefix = PathBuf::new();
        for comp in source_path.components() {
            prefix.push(comp);
            if matches!(
                comp,
                std::path::Component::Prefix(_) | std::path::Component::RootDir
            ) {
                continue;
            }
            let meta = fs::symlink_metadata(&prefix)
                .map_err(|err| format!("无法校验备份路径信息：{err}"))?;
            if meta.file_type().is_symlink() {
                return Err("备份路径不允许包含符号链接。".to_string());
            }
        }
        let meta = fs::symlink_metadata(&source_path)
            .map_err(|err| format!("无法读取备份文件信息：{err}"))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err("备份文件必须是本地常规文件。".to_string());
        }
        let canonical_source = canonicalize_local_path(&source_path)
            .map_err(|err| format!("无法校验备份文件路径：{err}"))?;
        if !paths_equal(&canonical_source, &source_path) {
            return Err("备份路径不允许包含符号链接。".to_string());
        }
        let buf = read_file_bounded(&canonical_source, MAX_BACKUP_BYTES as u64)
            .map_err(|err| format!("读取备份文件失败：{err}"))?;
        let raw =
            String::from_utf8(buf).map_err(|_| "备份文件不是有效的 UTF-8 编码。".to_string())?;
        let bundle: PortableBackupBundle =
            serde_json::from_str(&raw).map_err(|err| format!("备份文件格式无效：{err}"))?;
        let state = app.state::<AppState>();
        let summary = apply_sync_backup_bundle(bundle, &state)?;
        Ok(Some(summary))
    })
    .await
}

#[cfg(test)]
pub(crate) fn open_recent_file_impl(
    path: &str,
    state: &AppState,
) -> Result<OpenTargetResponse, String> {
    let stamp = state.register_request(None, None);
    open_recent_file_with_stamp(path, stamp, state)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use crate::state::CloseIntent;

    use super::*;

    /// Create a directory link (Windows junction or Unix symlink) redirecting `link` to `target`.
    fn create_test_directory_link(link: &Path, target: &Path) -> bool {
        #[cfg(windows)]
        {
            let created = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|status| status.success())
                .unwrap_or(false);
            created && link.exists()
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok() && link.exists()
        }
    }

    #[cfg(windows)]
    fn remove_test_directory_link(link: &Path) {
        let _ = fs::remove_dir(link);
    }

    #[cfg(unix)]
    fn remove_test_directory_link(link: &Path) {
        let _ = fs::remove_file(link);
    }

    #[test]
    fn enforces_scope_on_read_and_relative_links_and_switches_workspace_for_recent_files() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        let a1 = folder_a.join("a1.md");
        let a2 = folder_a.join("a2.md");
        let b1 = folder_b.join("b1.md");
        let single = temp.path().join("single.md");

        fs::write(&a1, "# A1\n\n[Go A2](a2.md#sec)").unwrap();
        fs::write(&a2, "# A2\n\n## sec").unwrap();
        fs::write(&b1, "# B1").unwrap();
        fs::write(&single, "# Single").unwrap();

        let state = AppState::new(state_file);

        // Open folder A -> opens a1.md
        let opened_a = open_workspace_internal(&folder_a, None, &state).unwrap();
        assert_eq!(opened_a.workspace.kind, WorkspaceKind::Folder);

        // Relative link inside folder A works and returns fragment
        let rel = open_relative_markdown_impl(&a1.to_string_lossy(), "a2.md#sec", &state).unwrap();
        match rel {
            RelativeOpenResponse::Opened {
                document, fragment, ..
            } => {
                assert_eq!(document.title, "A2");
                assert_eq!(fragment.as_deref(), Some("sec"));
            }
            other => panic!("expected Opened, got {other:?}"),
        }

        // Relative link escaping folder A requires explicit confirmation and does NOT switch scope yet
        let escape =
            open_relative_markdown_impl(&a1.to_string_lossy(), "../folder-b/b1.md", &state)
                .unwrap();
        assert!(matches!(
            escape,
            RelativeOpenResponse::RequiresConfirmation {
                single_file_mode: false,
                ..
            }
        ));
        assert_eq!(
            state.get_active_workspace().unwrap().snapshot.display_name,
            "folder-a"
        );

        // Direct read_markdown_file outside active scope is rejected
        let direct_outside = read_markdown_file_impl(&b1.to_string_lossy(), &state);
        assert!(direct_outside.is_err());

        // Open folder B and single file so both appear in recent history
        open_workspace_internal(&folder_b, None, &state).unwrap();
        open_workspace_internal(&single, None, &state).unwrap();

        // Clicking a1.md in recent files switches workspace back to folder A
        let switched = open_recent_file_impl(&a1.to_string_lossy(), &state).unwrap();
        assert_eq!(switched.workspace.kind, WorkspaceKind::Folder);
        assert_eq!(switched.workspace.display_name, "folder-a");
        assert_eq!(switched.document.as_ref().unwrap().title, "A1");

        // Clicking single.md in recent files opens it as a single-file workspace
        let switched_single = open_recent_file_impl(&single.to_string_lossy(), &state).unwrap();
        assert_eq!(switched_single.workspace.kind, WorkspaceKind::SingleFile);
        assert_eq!(switched_single.document.as_ref().unwrap().title, "Single");
    }

    #[test]
    fn preserves_active_workspace_and_scope_when_state_save_fails() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        let a1 = folder_a.join("a1.md");
        let b1 = folder_b.join("b1.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&b1, "# B1").unwrap();

        let state = AppState::new(state_file.clone());
        open_workspace_internal(&folder_a, None, &state).unwrap();

        // Lock state file read-only so switching to folder_b fails at persistence time.
        let mut perms = fs::metadata(&state_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&state_file, perms).unwrap();

        let err = open_workspace_internal(&folder_b, None, &state)
            .expect_err("workspace switch must fail when state persistence fails");
        assert!(!err.is_empty());

        // Restore write permission for cleanup.
        let mut restore_perms = fs::metadata(&state_file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        restore_perms.set_readonly(false);
        fs::set_permissions(&state_file, restore_perms).unwrap();

        // Active workspace, scope, and persisted store must all remain at folder_a.
        let active = state.get_active_workspace().expect("folder_a still active");
        assert_eq!(active.snapshot.display_name, "folder-a");
        assert!(active.scope.allows_markdown(&canonical_display_path(&a1)));
        assert!(!active.scope.allows_markdown(&canonical_display_path(&b1)));

        assert!(read_markdown_file_impl(&b1.to_string_lossy(), &state).is_err());
        assert!(read_markdown_file_impl(&a1.to_string_lossy(), &state).is_ok());

        let session = state.session.lock().unwrap();
        assert_eq!(
            session.store.state().last_active_file.as_deref(),
            Some(canonical_display_path(&a1).to_string_lossy().as_ref())
        );
    }

    #[test]
    fn rejects_stale_out_of_order_workspace_switch_without_mutating_backend_state() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        let a1 = folder_a.join("a1.md");
        let b1 = folder_b.join("b1.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&b1, "# B1").unwrap();

        let state = AppState::new(state_file);

        // (a) seq=1 registered first, seq=2 registered & committed to folder-b
        let stamp1 = state.register_request(Some(1), Some(1));
        let stamp2 = state.register_request(Some(1), Some(2));
        open_workspace_internal_with_stamp(&folder_b, None, stamp2, &state).unwrap();

        // Out-of-order seq=1 trying to commit folder-a must be rejected and leave folder-b intact
        let stale_err = open_workspace_internal_with_stamp(&folder_a, None, stamp1, &state)
            .expect_err("stale seq=1 must be rejected");
        assert_eq!(stale_err, STALE_REQUEST_ERR);

        let active = state.get_active_workspace().unwrap();
        assert_eq!(active.snapshot.display_name, "folder-b");
        assert!(active.scope.allows_markdown(&canonical_display_path(&b1)));
        assert!(!active.scope.allows_markdown(&canonical_display_path(&a1)));

        // (b) seq=3 registered, seq=4 registered (not yet committed) -> seq=3 already stale
        let stamp3 = state.register_request(Some(1), Some(3));
        let _stamp4 = state.register_request(Some(1), Some(4));
        let superseded_err = open_workspace_internal_with_stamp(&folder_a, None, stamp3, &state)
            .expect_err("seq=3 superseded by registered seq=4");
        assert_eq!(superseded_err, STALE_REQUEST_ERR);
        assert_eq!(
            state.get_active_workspace().unwrap().snapshot.display_name,
            "folder-b"
        );
    }

    #[test]
    fn rejects_stale_document_read_after_workspace_switch() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        let a1 = folder_a.join("a1.md");
        let a2 = folder_a.join("a2.md");
        let b1 = folder_b.join("b1.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&a2, "# A2").unwrap();
        fs::write(&b1, "# B1").unwrap();

        let state = AppState::new(state_file);

        let stamp1 = state.register_request(Some(1), Some(1));
        open_workspace_internal_with_stamp(&folder_a, None, stamp1, &state).unwrap();

        // Register read for a2 at seq=2, then workspace switches to folder-b at seq=3
        let stamp2 = state.register_request(Some(1), Some(2));
        let stamp3 = state.register_request(Some(1), Some(3));
        open_workspace_internal_with_stamp(&folder_b, None, stamp3, &state).unwrap();

        let err = read_markdown_file_with_stamp(&a2.to_string_lossy(), stamp2, &state)
            .expect_err("stale read after workspace switch must be rejected");
        assert_eq!(err, STALE_REQUEST_ERR);

        let session = state.session.lock().unwrap();
        assert_eq!(
            session.store.state().last_active_file.as_deref(),
            Some(canonical_display_path(&b1).to_string_lossy().as_ref())
        );
    }

    #[test]
    fn prompts_and_authorizes_relative_link_from_single_file_workspace() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let book_dir = temp.path().join("book");
        fs::create_dir_all(&book_dir).unwrap();

        let guide = book_dir.join("guide.md");
        let chapter = book_dir.join("chapter.md");
        fs::write(&guide, "# Guide\n\n[Next](chapter.md#part2)").unwrap();
        fs::write(&chapter, "# Chapter\n\n## part2").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&guide, None, &state).unwrap();

        // Following sibling link from SingleFile workspace prompts instead of reading silently
        let prompt =
            open_relative_markdown_impl(&guide.to_string_lossy(), "chapter.md#part2", &state)
                .unwrap();
        let token = match prompt {
            RelativeOpenResponse::RequiresConfirmation {
                token,
                target_file_name,
                suggested_folder_name,
                fragment,
                single_file_mode,
                ..
            } => {
                assert!(single_file_mode);
                assert_eq!(target_file_name, "chapter.md");
                assert_eq!(suggested_folder_name, "book");
                assert_eq!(fragment.as_deref(), Some("part2"));
                token
            }
            other => panic!("expected RequiresConfirmation, got {other:?}"),
        };

        // Workspace remains SingleFile(guide.md) before confirmation
        assert_eq!(
            state.get_active_workspace().unwrap().snapshot.kind,
            WorkspaceKind::SingleFile
        );

        // Wrong token fails cleanly
        let bad_stamp = state.register_request(None, None);
        assert!(
            confirm_relative_markdown_with_stamp(token + 999, true, bad_stamp, &state).is_err()
        );

        // Confirm with open_folder=true switches to parent folder and opens chapter.md
        let confirm_stamp = state.register_request(None, None);
        let confirmed = confirm_relative_markdown_with_stamp(token, true, confirm_stamp, &state)
            .expect("confirmed folder switch");
        assert_eq!(confirmed.workspace.kind, WorkspaceKind::Folder);
        assert_eq!(confirmed.workspace.display_name, "book");
        assert_eq!(confirmed.document.as_ref().unwrap().title, "Chapter");
        assert_eq!(confirmed.fragment.as_deref(), Some("part2"));

        // Re-open guide as SingleFile (close `book` folder first so single-file scope is isolated)
        let close_stamp = state.register_request(None, None);
        close_workspace_root_with_stamp(&book_dir.to_string_lossy(), None, close_stamp, &state)
            .expect("close book folder");
        open_workspace_internal(&guide, None, &state).unwrap();
        let prompt2 =
            open_relative_markdown_impl(&guide.to_string_lossy(), "chapter.md", &state).unwrap();
        let token2 = match prompt2 {
            RelativeOpenResponse::RequiresConfirmation { token, .. } => token,
            other => panic!("expected RequiresConfirmation, got {other:?}"),
        };
        let confirm_stamp2 = state.register_request(None, None);
        let single_res =
            confirm_relative_markdown_with_stamp(token2, false, confirm_stamp2, &state)
                .expect("confirmed single-file switch");
        assert_eq!(single_res.workspace.kind, WorkspaceKind::SingleFile);
        assert_eq!(single_res.document.as_ref().unwrap().title, "Chapter");
    }

    #[test]
    fn allows_fresh_bootstrap_and_navigation_after_webview_reload() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let samples_dir = temp.path().join("samples");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&samples_dir).unwrap();
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();

        fs::write(samples_dir.join("welcome.md"), "# Welcome").unwrap();
        let a1 = folder_a.join("a1.md");
        let a2 = folder_a.join("a2.md");
        let b1 = folder_b.join("b1.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&a2, "# A2").unwrap();
        fs::write(&b1, "# B1").unwrap();

        let state = AppState::new(state_file);

        // Session 1: initial bootstrap -> epoch=1, then advance request seq to 6
        let boot1 = bootstrap_session_with_samples(Some(samples_dir.clone()), &state).unwrap();
        assert_eq!(boot1.session_epoch, 1);

        let s1_open_a = state.register_request(Some(1), Some(2));
        open_workspace_internal_with_stamp(&folder_a, None, s1_open_a, &state).unwrap();

        let s1_read_a2 = state.register_request(Some(1), Some(6));
        read_markdown_file_with_stamp(&a2.to_string_lossy(), s1_read_a2, &state).unwrap();

        // Simulate WebView reload without restarting Tauri process -> fresh session_epoch=2
        let boot2 = bootstrap_session_with_samples(Some(samples_dir), &state).unwrap();
        assert_eq!(boot2.session_epoch, 2);
        assert_eq!(boot2.workspace.as_ref().unwrap().display_name, "folder-a");
        assert_eq!(boot2.active_document.as_ref().unwrap().title, "A2");

        // Late in-flight request from epoch=1 (even with seq=99) must be rejected in epoch=2
        let late_epoch1 = state.register_request(Some(1), Some(99));
        let stale_err = open_workspace_internal_with_stamp(&folder_b, None, late_epoch1, &state)
            .expect_err("old epoch request must be rejected after reload");
        assert_eq!(stale_err, STALE_REQUEST_ERR);
        assert_eq!(
            state.get_active_workspace().unwrap().snapshot.display_name,
            "folder-a"
        );

        // Fresh navigation in epoch=2 starting with low client seq=2 must succeed immediately!
        let fresh_epoch2 = state.register_request(Some(2), Some(2));
        let opened_b = open_workspace_internal_with_stamp(&folder_b, None, fresh_epoch2, &state)
            .expect("fresh navigation in epoch=2 must not be treated as stale");
        assert_eq!(opened_b.workspace.display_name, "folder-b");
        assert_eq!(opened_b.document.as_ref().unwrap().title, "B1");
    }

    #[test]
    fn close_intent_handles_preferences_tray_fallback_and_exit_override() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("close-state.json");
        let state = AppState::new(state_file.clone());

        state.set_tray_available(true);
        assert_eq!(state.resolve_close_intent(), CloseIntent::PromptUser);

        set_close_behavior_impl(CloseBehavior::MinimizeToTray, &state)
            .expect("save minimize-to-tray");
        assert_eq!(state.resolve_close_intent(), CloseIntent::HideToTray);

        // When tray is unavailable, MinimizeToTray safely falls back to exit rather than stranding hidden windows.
        state.set_tray_available(false);
        assert_eq!(
            state.resolve_close_intent(),
            CloseIntent::RequestFlushAndExit
        );

        // Transactional persistence failure keeps previous close_behavior unchanged.
        let mut perms = fs::metadata(&state_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&state_file, perms).unwrap();
        assert!(set_close_behavior_impl(CloseBehavior::Exit, &state).is_err());
        assert_eq!(state.get_close_behavior(), CloseBehavior::MinimizeToTray);

        let mut restore_perms = fs::metadata(&state_file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        restore_perms.set_readonly(false);
        fs::set_permissions(&state_file, restore_perms).unwrap();

        set_close_behavior_impl(CloseBehavior::Exit, &state).expect("save exit");
        assert_eq!(
            state.resolve_close_intent(),
            CloseIntent::RequestFlushAndExit
        );

        state.mark_allow_exit();
        assert_eq!(state.resolve_close_intent(), CloseIntent::AllowExit);
    }

    #[test]
    fn opens_txt_document_and_switches_sections_with_saved_progress() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("txt-state.json");
        let docs_dir = temp.path().join("books");
        fs::create_dir_all(&docs_dir).unwrap();

        let txt_path = docs_dir.join("story.txt");
        let filler = "这是用于填充分节阈值的正文段落文字。\n".repeat(4500);
        let full_txt =
            format!("第一章 开始\n{filler}\n第二章 转折\n{filler}\n第三章 尾声\n最终结局段落。\n");
        fs::write(&txt_path, full_txt.as_bytes()).unwrap();

        let state = AppState::new(state_file.clone());
        let opened = open_workspace_internal(&txt_path, None, &state).expect("open txt");
        let doc0 = opened.document.as_ref().expect("doc0 present");
        assert_eq!(doc0.toc.len(), 3);
        let sec0 = doc0.section.as_ref().expect("section info present");
        assert_eq!(sec0.index, 0);
        assert_eq!(sec0.total, 3);

        let stamp = state.register_request(None, None);
        let switched =
            read_document_section_with_stamp(&txt_path.to_string_lossy(), 2, stamp, &state)
                .expect("switch to section 2");
        assert_eq!(switched.document.section.as_ref().unwrap().index, 2);
        assert!(switched.document.html.contains("最终结局段落。"));

        // Reload AppState from disk and verify re-opening restores section 2 automatically
        let reloaded = AppState::new(state_file);
        let restored = open_workspace_internal(&txt_path, None, &reloaded).expect("reopen txt");
        assert_eq!(restored.document.unwrap().section.unwrap().index, 2);
    }

    #[test]
    fn epub_workspace_opens_switches_chapters_and_restores_saved_chapter() {
        use reader_core::DocumentFormat;
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("epub-state.json");
        let docs_dir = temp.path().join("library");
        fs::create_dir_all(&docs_dir).unwrap();
        let epub_path = docs_dir.join("reader-test.epub");

        {
            let file = fs::File::create(&epub_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            let deflated =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

            zip.start_file("mimetype", stored).unwrap();
            zip.write_all(b"application/epub+zip").unwrap();

            zip.start_file("META-INF/container.xml", deflated).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#,
            )
            .unwrap();

            zip.start_file("OEBPS/content.opf", deflated).unwrap();
            zip.write_all(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>电子书闭环测试</dc:title></metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="c1"/><itemref idref="c2"/></spine>
</package>"#
                    .as_bytes(),
            )
            .unwrap();

            zip.start_file("OEBPS/nav.xhtml", deflated).unwrap();
            zip.write_all(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol>
  <li><a href="c1.xhtml">第一章</a></li>
  <li><a href="c2.xhtml">第二章</a></li>
</ol></nav></body></html>"#
                    .as_bytes(),
            )
            .unwrap();

            zip.start_file("OEBPS/c1.xhtml", deflated).unwrap();
            zip.write_all(b"<html><body><h1>Ch 1</h1><p>First chapter</p></body></html>")
                .unwrap();
            zip.start_file("OEBPS/c2.xhtml", deflated).unwrap();
            zip.write_all(b"<html><body><h1>Ch 2</h1><p>Second chapter body</p></body></html>")
                .unwrap();
            zip.finish().unwrap();
        }

        let state = AppState::new(state_file.clone());
        let opened = open_workspace_internal(&epub_path, None, &state).expect("open epub");
        let doc0 = opened.document.as_ref().expect("doc0");
        assert_eq!(doc0.format, DocumentFormat::Epub);
        assert_eq!(doc0.toc.len(), 2);
        assert_eq!(doc0.section.as_ref().unwrap().index, 0);

        let stamp = state.register_request(None, None);
        let switched =
            read_document_section_with_stamp(&epub_path.to_string_lossy(), 1, stamp, &state)
                .expect("switch to chapter 1");
        assert_eq!(switched.document.section.as_ref().unwrap().index, 1);
        assert!(switched.document.html.contains("Second chapter body"));

        let reloaded = AppState::new(state_file);
        let restored = open_workspace_internal(&epub_path, None, &reloaded).expect("reopen epub");
        assert_eq!(restored.document.unwrap().section.unwrap().index, 1);
    }

    #[test]
    fn pdf_workspace_opens_and_persists_saved_page_position() {
        use reader_core::DocumentFormat;

        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("pdf-state.json");
        let docs_dir = temp.path().join("library");
        fs::create_dir_all(&docs_dir).unwrap();
        let pdf_path = docs_dir.join("manual.pdf");
        let pdf_bytes = b"%PDF-1.4\n%minimal pdf stream\n%%EOF\n";
        fs::write(&pdf_path, pdf_bytes).unwrap();

        let state = AppState::new(state_file.clone());
        let opened = open_workspace_internal(&pdf_path, None, &state).expect("open pdf");
        let doc = opened.document.as_ref().expect("pdf document");
        assert_eq!(doc.format, DocumentFormat::Pdf);
        assert_eq!(doc.title, "manual");
        assert_eq!(doc.file_size_bytes, Some(pdf_bytes.len() as u64));
        assert!(doc
            .resource_url
            .as_deref()
            .is_some_and(|url| url.contains("pdfdoc")));

        let canonical_key = doc.path.clone().unwrap();
        {
            let mut session = state.session.lock().unwrap();
            session
                .store
                .update_and_save(|persisted| {
                    persisted.save_position(
                        &canonical_key,
                        ReadingPosition {
                            scroll_top: 420.0,
                            scroll_ratio: 0.45,
                            active_heading_id: Some("pdf-page-5".to_string()),
                            section_index: Some(4),
                            page_offset_ratio: Some(0.35),
                            updated_at: 1700000555,
                        },
                    );
                })
                .expect("save pdf position");
        }

        let reloaded = AppState::new(state_file);
        let restored = open_workspace_internal(&pdf_path, None, &reloaded).expect("reopen pdf");
        let restored_pos = restored.position.expect("saved pdf position");
        assert_eq!(restored_pos.section_index, Some(4));
        assert_eq!(restored_pos.page_offset_ratio, Some(0.35));
        assert_eq!(
            restored_pos.active_heading_id.as_deref(),
            Some("pdf-page-5")
        );
    }

    #[test]
    fn exit_generation_cancels_cleanly_on_save_failure_and_allows_retry() {
        let temp = TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("exit-gen.json"));

        let gen1 = state.try_begin_exit().expect("first graceful exit begins");
        assert!(state.is_exit_generation_active(gen1));
        assert!(
            state.try_begin_exit().is_none(),
            "duplicate begin while in progress must be ignored"
        );

        state.cancel_exit();
        assert!(
            !state.is_exit_generation_active(gen1),
            "cancelled generation must prevent 1500ms failsafe exit"
        );

        let gen2 = state
            .try_begin_exit()
            .expect("retry after cancel starts new generation");
        assert!(gen2 > gen1);
        assert!(state.is_exit_generation_active(gen2));

        state.mark_allow_exit();
        assert!(!state.is_exit_generation_active(gen2));
    }

    #[test]
    fn validate_external_url_allows_web_and_mailto_and_blocks_dangerous_schemes() {
        assert_eq!(
            validate_external_url(" https://github.com/LORdDuk/reed ").unwrap(),
            "https://github.com/LORdDuk/reed"
        );
        assert_eq!(
            validate_external_url("http://example.com").unwrap(),
            "http://example.com/"
        );
        assert_eq!(
            validate_external_url("mailto:reader@example.com").unwrap(),
            "mailto:reader@example.com"
        );
        assert_eq!(
            validate_external_url("https://en.wikipedia.org/wiki/O'Brien").unwrap(),
            "https://en.wikipedia.org/wiki/O'Brien"
        );
        assert!(
            validate_external_url(&format!("https://example.com/{}", "a".repeat(4100))).is_err()
        );

        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("file:///C:/Windows/win.ini").is_err());
        assert!(validate_external_url("ms-msdt:/id").is_err());
        assert!(validate_external_url("https://").is_err());
        assert!(validate_external_url("https://example.com/a b").is_err());
        assert!(validate_external_url("https://\"").is_err());
        assert!(validate_external_url(r"https://\foo").is_err());
        assert!(validate_external_url("http://@").is_err());
        assert!(validate_external_url("mailto:a\" --arg").is_err());
        assert!(validate_external_url("http://mdasset.localhost/pic.png").is_err());
    }

    #[test]
    fn validate_external_url_requires_explicit_web_authority_and_normalizes() {
        assert_eq!(
            validate_external_url("HTTP://Example.COM:80/Path?q=1").unwrap(),
            "http://example.com/Path?q=1"
        );
        assert_eq!(
            validate_external_url("https://Example.COM:443/").unwrap(),
            "https://example.com/"
        );
        assert_eq!(
            validate_external_url("https://example.com").unwrap(),
            "https://example.com/"
        );
        assert_eq!(
            validate_external_url("https://example.com:8443/a").unwrap(),
            "https://example.com:8443/a"
        );
        assert_eq!(
            validate_external_url("MAILTO:reader@example.com").unwrap(),
            "mailto:reader@example.com"
        );

        // Scheme-relative or slash-less forms must be rejected before the OS handler sees them.
        assert!(validate_external_url("http:example.com").is_err());
        assert!(validate_external_url("http:/example.com").is_err());
        assert!(validate_external_url("https:host").is_err());
        assert!(validate_external_url("http:///").is_err());
        assert!(validate_external_url("http:///example.com").is_err());
        assert!(validate_external_url("https:///example.com").is_err());
        assert!(validate_external_url(r"https://\example.com").is_err());
        assert!(validate_external_url("//example.com").is_err());
        assert!(validate_external_url("mailto:").is_err());
        assert!(validate_external_url("mailto:   ").is_err());
        assert!(validate_external_url("https://tauri.localhost/").is_err());
        assert!(
            validate_external_url(&format!("{}https://example.com", " ".repeat(4097))).is_err()
        );

        // Unicode whitespace and C1 control characters are rejected too.
        assert!(validate_external_url("https://example.com/a\u{00a0}b").is_err());
        assert!(validate_external_url("https://example.com/a\u{0085}b").is_err());
        assert!(validate_external_url("https://example.com/a\u{2028}b").is_err());
    }

    #[test]
    fn bootstrap_prioritizes_pending_launch_target_over_last_target() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("launch-state.json");
        let last_dir = temp.path().join("last-dir");
        let cli_doc = temp.path().join("cli-note.md");
        fs::create_dir_all(&last_dir).unwrap();
        fs::write(last_dir.join("old.md"), "# Old").unwrap();
        fs::write(&cli_doc, "# CLI Launch").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&last_dir, None, &state).unwrap();

        state.set_pending_launch_target(cli_doc.clone());
        let boot = bootstrap_session_with_samples(None, &state).unwrap();
        assert_eq!(boot.active_document.as_ref().unwrap().title, "CLI Launch");
        assert!(state.take_pending_launch_target().is_none());
    }

    #[test]
    fn set_raw_html_policy_persists_and_affects_markdown_rendering() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("html-policy-state.json");
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let note = docs.join("note.md");
        fs::write(
            &note,
            "# Title\n\n<details><summary>Open</summary><p>Safe</p></details>\n<script>alert(1)</script>\n",
        )
        .unwrap();

        let state = AppState::new(state_file.clone());
        let first = open_workspace_internal(&note, None, &state).unwrap();
        assert!(!first.document.unwrap().html.contains("<details>"));

        let saved = set_raw_html_policy_impl(RawHtmlPolicy::Sanitized, &state).unwrap();
        assert_eq!(saved, RawHtmlPolicy::Sanitized);

        let updated = read_markdown_file_impl(&note.to_string_lossy(), &state).unwrap();
        assert!(updated
            .document
            .html
            .contains("<details><summary>Open</summary>"));
        assert!(!updated.document.html.contains("<script"));

        let reloaded = AppState::new(state_file);
        assert_eq!(reloaded.get_raw_html_policy(), RawHtmlPolicy::Sanitized);
    }

    #[test]
    fn open_workspace_clears_stale_pending_launch_target_before_reload() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("reload-launch-state.json");
        let file_a = temp.path().join("file-a.md");
        let file_b = temp.path().join("file-b.md");
        fs::write(&file_a, "# File A").unwrap();
        fs::write(&file_b, "# File B").unwrap();

        let state = AppState::new(state_file);
        state.set_pending_launch_target(file_a.clone());
        open_workspace_internal(&file_a, None, &state).unwrap();
        open_workspace_internal(&file_b, None, &state).unwrap();

        let reboot = bootstrap_session_with_samples(None, &state).unwrap();
        assert_eq!(reboot.active_document.as_ref().unwrap().title, "File B");
    }

    #[test]
    fn open_authorized_target_requires_valid_single_use_token() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("auth-open-state.json");
        let doc_path = temp.path().join("doc.md");
        fs::write(&doc_path, "# Authorized Doc").unwrap();

        let state = AppState::new(state_file);
        let token = state.authorize_target(doc_path);

        let stamp1 = state.register_request(None, None);
        let opened = open_authorized_target_with_stamp(token, stamp1, None, &state)
            .expect("single-use authorized token opens target");
        assert_eq!(opened.document.unwrap().title, "Authorized Doc");

        // Replaying the same token or passing an unknown token must be rejected.
        let stamp2 = state.register_request(None, None);
        assert!(open_authorized_target_with_stamp(token, stamp2, None, &state).is_err());
        let stamp3 = state.register_request(None, None);
        assert!(open_authorized_target_with_stamp(token + 42, stamp3, None, &state).is_err());
    }

    #[test]
    fn opening_unrelated_workspace_does_not_clobber_pending_launch_target() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("pending-match-state.json");
        let file_a = temp.path().join("a.md");
        let file_b = temp.path().join("b.md");
        fs::write(&file_a, "# A").unwrap();
        fs::write(&file_b, "# B").unwrap();

        let state = AppState::new(state_file);
        let token = state.set_pending_launch_target_and_authorize(file_b.clone());

        // Opening unrelated file A must preserve pending launch target file B.
        open_workspace_internal(&file_a, None, &state).unwrap();
        let still_pending = state
            .take_pending_launch_target()
            .expect("unrelated open must keep pending launch target");
        assert_eq!(still_pending.authorized_token, Some(token));
        assert!(reader_core::paths_equal(
            &canonical_display_path(&still_pending.path),
            &canonical_display_path(&file_b)
        ));
    }

    #[test]
    fn bootstrap_surfaces_error_and_falls_back_when_launch_target_fails() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("bootstrap-fallback-state.json");
        let samples_dir = temp.path().join("samples");
        fs::create_dir_all(&samples_dir).unwrap();
        fs::write(samples_dir.join("welcome.md"), "# Welcome").unwrap();

        let missing_launch = temp.path().join("nonexistent-launch.md");
        let state = AppState::new(state_file);
        state.set_pending_launch_target(missing_launch);

        let boot = bootstrap_session_with_samples(Some(samples_dir), &state).unwrap();
        assert!(boot.bootstrap_error.is_some());
        assert_eq!(
            boot.active_document.as_ref().unwrap().title,
            "Welcome",
            "should fall back to sample workspace instead of blank state"
        );
    }

    #[test]
    fn bootstrap_opens_single_sample_guide_file_instead_of_folder() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("single-guide-state.json");
        let samples_dir = temp.path().join("samples");
        fs::create_dir_all(&samples_dir).unwrap();
        fs::write(samples_dir.join("welcome.md"), "# 留白 · Reed 使用指南\n").unwrap();

        let state = AppState::new(state_file);
        let boot = bootstrap_session_with_samples(Some(samples_dir), &state).unwrap();
        assert_eq!(
            boot.workspace.as_ref().unwrap().kind,
            WorkspaceKind::SingleFile
        );
        assert_eq!(
            boot.active_document.as_ref().unwrap().title,
            "留白 · Reed 使用指南"
        );
    }

    #[test]
    fn bootstrap_migrates_legacy_samples_folder_target_to_single_guide() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("migrate-guide-state.json");
        let samples_dir = temp.path().join("samples");
        fs::create_dir_all(&samples_dir).unwrap();
        let welcome_path = samples_dir.join("welcome.md");
        fs::write(&welcome_path, "# 留白 · Reed 使用指南\n").unwrap();
        let samples_canon = canonical_display_path(&samples_dir);
        let welcome_canon = canonical_display_path(&welcome_path);
        let legacy_recent_path = samples_canon.join("01-welcome.md");

        let state = AppState::new(state_file);
        {
            let mut session = state.session.lock().unwrap();
            let folder_target = WorkspaceTarget {
                kind: WorkspaceKind::Folder,
                path: normalize_display_path(&samples_canon),
            };
            session
                .store
                .update_and_save(|s| {
                    s.opened_targets = vec![folder_target.clone()];
                    s.last_target = Some(folder_target.clone());
                    s.recent_files.push(reader_core::RecentEntry {
                        path: normalize_display_path(&legacy_recent_path),
                        title: "Legacy Welcome".to_string(),
                        file_name: "01-welcome.md".to_string(),
                        last_opened_at: 100,
                        workspace_root: Some(normalize_display_path(&samples_canon)),
                        workspace_kind: Some(WorkspaceKind::Folder),
                    });
                })
                .unwrap();
        }

        let boot = bootstrap_session_with_samples(Some(samples_dir), &state).unwrap();
        let ws = boot.workspace.as_ref().unwrap();
        assert_eq!(ws.kind, WorkspaceKind::SingleFile);
        assert!(paths_equal(Path::new(&ws.root_path), &welcome_canon));
        assert!(boot
            .workspaces
            .iter()
            .all(|item| item.kind != WorkspaceKind::Folder));
        assert!(boot
            .recent_files
            .iter()
            .all(|r| r.file_name != "01-welcome.md"));
    }

    #[test]
    fn save_reading_position_ignores_out_of_order_older_sequence() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("pos-seq-state.json");
        let doc = temp.path().join("note.md");
        fs::write(&doc, "# Note").unwrap();
        let doc_str = normalize_display_path(&doc);

        let state = AppState::new(state_file.clone());
        open_workspace_internal(&doc, None, &state).unwrap();
        let seq1 = state.next_position_save_seq();
        let seq2 = state.next_position_save_seq();

        save_reading_position_with_seq(
            &doc_str,
            ReadingPosition {
                scroll_top: 900.0,
                scroll_ratio: 0.9,
                active_heading_id: Some("newer".to_string()),
                section_index: None,
                page_offset_ratio: None,
                updated_at: 200,
            },
            true,
            seq2,
            &state,
        )
        .unwrap();

        // Delayed older seq1 must be ignored so it cannot overwrite seq2.
        save_reading_position_with_seq(
            &doc_str,
            ReadingPosition {
                scroll_top: 100.0,
                scroll_ratio: 0.1,
                active_heading_id: Some("older".to_string()),
                section_index: None,
                page_offset_ratio: None,
                updated_at: 100,
            },
            false,
            seq1,
            &state,
        )
        .unwrap();

        let reloaded = AppState::new(state_file);
        let session = reloaded.session.lock().unwrap();
        let saved = session.store.get_position(&doc_str).unwrap();
        assert_eq!(saved.active_heading_id.as_deref(), Some("newer"));
        assert!((saved.scroll_top - 900.0).abs() < f64::EPSILON);
    }

    #[test]
    fn save_reading_position_handles_deleted_in_scope_doc_without_blocking_and_rejects_outside() {
        let temp = TempDir::new().unwrap();
        let vault = temp.path().join("vault");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let doc = vault.join("a.md");
        fs::write(&doc, "# A").unwrap();
        let state = AppState::new(temp.path().join("state.json"));
        open_workspace_internal(&vault, None, &state).unwrap();

        fs::remove_file(&doc).unwrap();
        let pos = ReadingPosition {
            scroll_top: 120.0,
            scroll_ratio: 0.4,
            active_heading_id: Some("sec-1".to_string()),
            section_index: None,
            page_offset_ratio: None,
            updated_at: 300,
        };
        let seq = state.next_position_save_seq();
        assert!(save_reading_position_with_seq(
            &normalize_display_path(&doc),
            pos.clone(),
            true,
            seq,
            &state,
        )
        .is_ok());

        let outside_missing = outside.join("gone.md");
        let err_out = save_reading_position_with_seq(
            &normalize_display_path(&outside_missing),
            pos.clone(),
            true,
            state.next_position_save_seq(),
            &state,
        )
        .unwrap_err();
        assert_eq!(err_out, OPAQUE_SCOPE_ERR);

        let inside_unsupported = vault.join("gone.exe");
        let err_unsup = save_reading_position_with_seq(
            &normalize_display_path(&inside_unsupported),
            pos,
            true,
            state.next_position_save_seq(),
            &state,
        )
        .unwrap_err();
        assert_eq!(err_unsup, OPAQUE_SCOPE_ERR);
    }

    #[test]
    fn failed_authorized_open_clears_matching_pending_launch_target() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("failed-launch-clear.json");
        let missing = temp.path().join("missing-launch.md");

        let state = AppState::new(state_file);
        let token = state.set_pending_launch_target_and_authorize(missing);
        let stamp = state.register_request(None, None);
        assert!(open_authorized_target_with_stamp(token, stamp, None, &state).is_err());
        assert!(
            state.take_pending_launch_target().is_none(),
            "failed authorized open must clear matching pending launch target"
        );
    }

    #[test]
    fn open_recent_file_does_not_commit_unrelated_folder_when_truncated() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("recent-truncated.json");
        let docs = temp.path().join("docs");
        let deep = docs.join((0..=13).map(|i| format!("d{i}")).collect::<PathBuf>());
        fs::create_dir_all(&deep).unwrap();

        let top = docs.join("00-top.md");
        let deep_note = deep.join("deep.md");
        fs::write(&top, "# Top").unwrap();
        fs::write(&deep_note, "# Deep Note").unwrap();

        let state = AppState::new(state_file);
        {
            let mut session = state.session.lock().unwrap();
            let deep_str = normalize_display_path(&canonical_display_path(&deep_note));
            let docs_str = normalize_display_path(&canonical_display_path(&docs));
            session
                .store
                .update_and_save(|persisted| {
                    persisted.record_open_file(
                        deep_str,
                        "Deep Note".to_string(),
                        "deep.md".to_string(),
                        Some(&WorkspaceTarget {
                            kind: WorkspaceKind::Folder,
                            path: docs_str,
                        }),
                    );
                })
                .unwrap();
        }

        let res = open_recent_file_impl(&deep_note.to_string_lossy(), &state).unwrap();
        assert_eq!(res.workspace.kind, WorkspaceKind::SingleFile);
        assert_eq!(res.document.as_ref().unwrap().title, "Deep Note");

        // Ensure `00-top.md` was never polluted into recent files.
        let session = state.session.lock().unwrap();
        assert!(session
            .store
            .state()
            .recent_files
            .iter()
            .all(|entry| entry.file_name != "00-top.md"));
    }

    #[test]
    fn bootstrap_exposes_version_install_kind_and_auto_check_updates() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("updater-bootstrap.json");
        let state = AppState::new(state_file);

        let boot = bootstrap_session_with_samples(None, &state).unwrap();
        assert_eq!(boot.app_version, env!("CARGO_PKG_VERSION"));
        assert!(boot.auto_check_updates);
        assert_eq!(boot.install_kind, crate::updater::InstallKind::Dev);

        assert!(!set_auto_check_updates_impl(false, &state).unwrap());
        let reboot = bootstrap_session_with_samples(None, &state).unwrap();
        assert!(!reboot.auto_check_updates);
    }

    #[test]
    fn bootstrap_exposes_and_toggles_remember_window_bounds() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("window-bounds-state.json");
        let state = AppState::new(state_file);

        let boot = bootstrap_session_with_samples(None, &state).unwrap();
        assert!(boot.remember_window_bounds);

        state.record_normal_window_bounds(1440, 900, 120, 80);
        {
            let mut session = state.session.lock().unwrap();
            let cached = state.current_cached_window_bounds();
            session
                .store
                .update_and_save(|p| p.set_saved_window_bounds(cached))
                .unwrap();
        }
        assert!(state
            .session
            .lock()
            .unwrap()
            .store
            .state()
            .saved_window_bounds
            .is_some());

        assert!(!set_remember_window_bounds_impl(false, &state).unwrap());
        let reboot = bootstrap_session_with_samples(None, &state).unwrap();
        assert!(!reboot.remember_window_bounds);
        assert!(state
            .session
            .lock()
            .unwrap()
            .store
            .state()
            .saved_window_bounds
            .is_none());
        assert!(state.current_cached_window_bounds().is_none());
    }

    #[test]
    fn refresh_active_document_and_workspace_respect_scope_without_reordering_recent() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("refresh-test.json");
        let docs = temp.path().join("docs");
        let outside = temp.path().join("outside.md");
        fs::create_dir_all(&docs).unwrap();
        let a = docs.join("a.md");
        let b = docs.join("b.md");
        fs::write(&a, "# A v1").unwrap();
        fs::write(&b, "# B").unwrap();
        fs::write(&outside, "# Secret").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&docs, Some(&a.to_string_lossy()), &state).unwrap();
        read_markdown_file_impl(&b.to_string_lossy(), &state).unwrap();

        // Recent order is now [b, a]. Refreshing `a` must not bump `a` ahead of `b`.
        fs::write(&a, "# A v2\nUpdated externally").unwrap();
        let stamp = state.register_request(None, None);
        let refreshed =
            refresh_active_document_with_stamp(&a.to_string_lossy(), None, stamp, &state).unwrap();
        assert_eq!(refreshed.title, "A v2");
        assert!(refreshed.html.contains("Updated externally"));

        {
            let session = state.session.lock().unwrap();
            assert_eq!(session.store.state().recent_files[0].file_name, "b.md");
        }

        // Out-of-scope refresh must be rejected.
        let outside_stamp = state.register_request(None, None);
        assert!(refresh_active_document_with_stamp(
            &outside.to_string_lossy(),
            None,
            outside_stamp,
            &state
        )
        .is_err());

        // Creating a new markdown file in docs should appear after refresh_active_workspace.
        let c = docs.join("c.md");
        fs::write(&c, "# C").unwrap();
        let ws_stamp = state.register_request(None, None);
        let refreshed_res = refresh_active_workspace_with_stamp(ws_stamp, &state).unwrap();
        let ws = refreshed_res.workspace.expect("active workspace present");
        assert_eq!(ws.file_count, 3);
        assert!(contains_file(
            &ws,
            &normalize_display_path(&canonical_display_path(&c))
        ));
    }

    #[test]
    fn list_and_export_all_annotations_aggregates_portable_and_app_data() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let note_a = docs.join("alpha.md");
        let note_b = docs.join("beta.md");
        fs::write(&note_a, "# Alpha\n\nPortable highlight quote.\n").unwrap();
        fs::write(&note_b, "# Beta\n\nAppData highlight quote.\n").unwrap();

        let state = AppState::new(temp.path().join("state.json"));
        open_workspace_internal(&docs, Some(&note_a.to_string_lossy()), &state).unwrap();

        // Create a portable annotation in note_a and an app-data annotation in note_b.
        {
            let a_canon = canonical_display_path(&note_a);
            let b_canon = canonical_display_path(&note_b);
            let docs_canon = canonical_display_path(&docs);
            let anchor_a = AnnotationAnchor {
                exact: "Portable highlight quote.".to_string(),
                prefix: String::new(),
                suffix: String::new(),
                source_line: 3,
                section_index: None,
                heading_id: None,
                heading_title: Some("Alpha".to_string()),
            };
            let anchor_b = AnnotationAnchor {
                exact: "AppData highlight quote.".to_string(),
                prefix: String::new(),
                suffix: String::new(),
                source_line: 3,
                section_index: None,
                heading_id: None,
                heading_title: Some("Beta".to_string()),
            };
            state
                .annotations
                .create_with_root(
                    &a_canon,
                    Some(&docs_canon),
                    anchor_a,
                    HighlightColor::Yellow,
                    "portable note".to_string(),
                )
                .unwrap();
            state
                .annotations
                .create_with_root(
                    &b_canon,
                    None,
                    anchor_b,
                    HighlightColor::Blue,
                    "appdata note".to_string(),
                )
                .unwrap();
        }

        let all = list_all_annotations_impl(None, None, &state).unwrap();
        assert_eq!(all.total_documents, 2);
        assert_eq!(all.total_annotations, 2);

        let yellow_only =
            list_all_annotations_impl(Some(HighlightColor::Yellow), None, &state).unwrap();
        assert_eq!(yellow_only.total_documents, 1);
        assert_eq!(yellow_only.total_annotations, 1);
        assert_eq!(yellow_only.groups[0].storage_source, "portable");

        let by_query = list_all_annotations_impl(None, Some("appdata note"), &state).unwrap();
        assert_eq!(by_query.total_documents, 1);
        assert_eq!(by_query.groups[0].file_name, "beta.md");

        let md = export_all_annotations_markdown_impl(None, None, &state).unwrap();
        assert!(md.contains("# 全局批注汇总"));
        assert!(md.contains("Portable highlight quote."));
        assert!(md.contains("AppData highlight quote."));
        assert!(export_all_annotations_markdown_impl(None, Some("no-such-match"), &state).is_err());
    }

    #[test]
    fn multi_root_shelf_persists_coexists_reuses_folder_and_closes_roots() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("shelf-state.json");
        let folder_a = temp.path().join("folder-a");
        let folder_b = temp.path().join("folder-b");
        fs::create_dir_all(&folder_a).unwrap();
        fs::create_dir_all(&folder_b).unwrap();
        let a1 = folder_a.join("a1.md");
        let a2 = folder_a.join("a2.md");
        let b1 = folder_b.join("b1.md");
        let single = temp.path().join("loose.md");
        fs::write(&a1, "# A1").unwrap();
        fs::write(&a2, "# A2").unwrap();
        fs::write(&b1, "# B1").unwrap();
        fs::write(&single, "# Loose").unwrap();

        let state = AppState::new(state_file.clone());
        open_workspace_internal(&folder_a, None, &state).unwrap();
        let res_b = open_workspace_internal(&folder_b, None, &state).unwrap();
        assert_eq!(res_b.workspaces.len(), 2);

        let res_s = open_workspace_internal(&single, None, &state).unwrap();
        assert_eq!(res_s.workspaces.len(), 3);

        // Opening a2.md inside already-opened folder_a reuses folder_a without adding a duplicate root.
        let res_a2 = open_workspace_internal(&a2, None, &state).unwrap();
        assert_eq!(res_a2.workspaces.len(), 3);
        assert_eq!(res_a2.workspace.display_name, "folder-a");
        assert_eq!(res_a2.document.as_ref().unwrap().title, "A2");

        // Reloading AppState restores all 3 roots and active document.
        let reloaded = AppState::new(state_file);
        let boot = bootstrap_session_with_samples(None, &reloaded).unwrap();
        assert_eq!(boot.workspaces.len(), 3);
        assert_eq!(boot.active_document.as_ref().unwrap().title, "A2");

        // Closing non-active root (`single`) leaves active doc untouched and keeps file on disk.
        let close_non_active = reloaded.register_request(None, None);
        let closed = close_workspace_root_with_stamp(
            &single.to_string_lossy(),
            boot.active_document
                .as_ref()
                .and_then(|d| d.path.as_deref()),
            close_non_active,
            &reloaded,
        )
        .unwrap();
        assert!(!closed.active_changed);
        assert_eq!(closed.workspaces.len(), 2);
        assert!(single.exists());

        // Closing active root (`folder-a`) falls back cleanly to `folder-b`.
        let close_active = reloaded.register_request(None, None);
        let closed2 = close_workspace_root_with_stamp(
            &folder_a.to_string_lossy(),
            boot.active_document
                .as_ref()
                .and_then(|d| d.path.as_deref()),
            close_active,
            &reloaded,
        )
        .unwrap();
        assert!(closed2.active_changed);
        assert_eq!(closed2.workspaces.len(), 1);
        assert_eq!(closed2.workspace.as_ref().unwrap().display_name, "folder-b");
        assert_eq!(closed2.document.as_ref().unwrap().title, "B1");
    }

    #[test]
    fn book_metadata_and_batch_tags_enforce_scope_and_persist() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("metadata-tags-state.json");
        let docs = temp.path().join("docs");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let a = docs.join("alpha.md");
        let b = docs.join("beta.md");
        let secret = outside.join("secret.md");
        fs::write(&a, "# Alpha").unwrap();
        fs::write(&b, "# Beta").unwrap();
        fs::write(&secret, "# Secret").unwrap();
        let a_canon = normalize_display_path(&canonical_display_path(&a));
        let b_canon = normalize_display_path(&canonical_display_path(&b));
        let secret_canon = normalize_display_path(&canonical_display_path(&secret));
        let a_key = path_compare_key_local(&a_canon);
        let b_key = path_compare_key_local(&b_canon);
        let secret_key = path_compare_key_local(&secret_canon);

        let state = AppState::new(state_file.clone());
        open_workspace_internal(&docs, Some(&a_canon), &state).unwrap();

        // Valid metadata write persists to disk.
        let metadata = set_book_metadata_impl(
            &a_canon,
            Some("Alpha Title".to_string()),
            Some("Alpha Author".to_string()),
            Some("Alpha Description".to_string()),
            &state,
        )
        .unwrap();
        let saved = metadata
            .get(&a_key)
            .expect("metadata should be returned for the scoped file");
        assert_eq!(saved.title.as_deref(), Some("Alpha Title"));
        assert_eq!(saved.author.as_deref(), Some("Alpha Author"));
        assert_eq!(saved.description.as_deref(), Some("Alpha Description"));
        assert!(fs::read_to_string(&state_file)
            .unwrap()
            .contains("Alpha Title"));

        // Out-of-scope metadata write is rejected and does not pollute existing data.
        assert!(set_book_metadata_impl(
            &secret_canon,
            Some("Stolen".to_string()),
            None,
            None,
            &state,
        )
        .is_err());
        let metadata_after_reject = state
            .session
            .lock()
            .unwrap()
            .store
            .state()
            .book_metadata
            .clone();
        assert_eq!(
            metadata_after_reject.get(&a_key).unwrap().title.as_deref(),
            Some("Alpha Title")
        );
        assert!(!metadata_after_reject.contains_key(&secret_key));

        // Clearing metadata clears title/author/description and persists the clear.
        let cleared = set_book_metadata_impl(&a_canon, None, None, None, &state).unwrap();
        assert!(!cleared.contains_key(&a_key));
        assert!(!fs::read_to_string(&state_file)
            .unwrap()
            .contains("Alpha Title"));

        // Two valid files receive tags in a single batch.
        let paths = vec![a_canon.clone(), b_canon.clone()];
        let keys = [&a_key, &b_key];
        let add_tags = vec!["rust".to_string(), "shelf".to_string()];
        let tags = batch_update_book_tags_impl(&paths, &add_tags, &[], &state).unwrap();
        for key in keys {
            let entry = tags
                .get(key)
                .expect("tags should be returned for each file");
            assert!(entry.iter().any(|tag| tag == "rust"));
            assert!(entry.iter().any(|tag| tag == "shelf"));
        }

        // One out-of-scope path rejects the whole batch with no partial tag writes.
        assert!(batch_update_book_tags_impl(
            &[a_canon.clone(), secret_canon.clone()],
            &["poisoned".to_string()],
            &[],
            &state,
        )
        .is_err());
        let tags_after_reject = state
            .session
            .lock()
            .unwrap()
            .store
            .state()
            .book_tags
            .clone();
        assert!(tags_after_reject
            .get(&a_key)
            .unwrap()
            .iter()
            .all(|tag| tag != "poisoned"));
        assert!(tags_after_reject
            .get(&b_key)
            .unwrap()
            .iter()
            .all(|tag| tag != "poisoned"));

        // Removing a tag updates both legal files and persists.
        let tags = batch_update_book_tags_impl(&paths, &[], &["rust".to_string()], &state).unwrap();
        for key in keys {
            let entry = tags
                .get(key)
                .expect("tags should be returned after removal");
            assert!(!entry.iter().any(|tag| tag == "rust"));
            assert!(entry.iter().any(|tag| tag == "shelf"));
        }
        assert!(fs::read_to_string(&state_file).unwrap().contains("shelf"));
    }

    #[test]
    fn batch_remove_library_items_removes_only_single_file_shelf_roots() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("batch-remove-state.json");
        let single_a = temp.path().join("single-a.md");
        let single_b = temp.path().join("single-b.md");
        fs::write(&single_a, "# Single A").unwrap();
        fs::write(&single_b, "# Single B").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&single_a, None, &state).unwrap();
        open_workspace_internal(&single_b, None, &state).unwrap();
        let a_canon = normalize_display_path(&canonical_display_path(&single_a));
        let b_canon = normalize_display_path(&canonical_display_path(&single_b));
        read_markdown_file_impl(&a_canon, &state).unwrap();
        read_markdown_file_impl(&b_canon, &state).unwrap();
        assert_eq!(state.session.lock().unwrap().workspaces.len(), 2);

        let stamp = state.register_request(None, None);
        let res = batch_remove_library_items_with_stamp(
            &[a_canon.clone(), b_canon.clone()],
            None,
            stamp,
            &state,
        )
        .unwrap();

        // All SingleFile shelf roots are removed from workspaces/opened_targets.
        assert!(res.workspaces.is_empty());
        let session = state.session.lock().unwrap();
        assert!(session.workspaces.is_empty());
        assert!(session.store.state().opened_targets.is_empty());
        drop(session);

        // Isolation semantics: recent records and files on disk are preserved.
        assert!(res
            .recent_files
            .iter()
            .any(|r| r.file_name == "single-a.md"));
        assert!(res
            .recent_files
            .iter()
            .any(|r| r.file_name == "single-b.md"));
        assert!(single_a.exists());
        assert!(single_b.exists());
    }

    #[test]
    fn rename_remove_recent_and_trash_enforce_scope_and_update_state() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("ops-state.json");
        let docs = temp.path().join("docs");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let a = docs.join("alpha.md");
        let b = docs.join("beta.md");
        let secret = outside.join("secret.md");
        fs::write(&a, "# Alpha").unwrap();
        fs::write(&b, "# Beta").unwrap();
        fs::write(&secret, "# Secret").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&docs, Some(&a.to_string_lossy()), &state).unwrap();

        // Reject invalid filenames & out-of-scope renames.
        let s1 = state.register_request(None, None);
        assert!(rename_scoped_file_with_stamp(
            &a.to_string_lossy(),
            "../evil.md",
            None,
            s1,
            &state
        )
        .is_err());
        let s2 = state.register_request(None, None);
        assert!(
            rename_scoped_file_with_stamp(&a.to_string_lossy(), "alpha.exe", None, s2, &state)
                .is_err()
        );
        let s3 = state.register_request(None, None);
        assert!(
            rename_scoped_file_with_stamp(&a.to_string_lossy(), "CON.md", None, s3, &state)
                .is_err()
        );
        let s4 = state.register_request(None, None);
        assert!(
            rename_scoped_file_with_stamp(&a.to_string_lossy(), "beta.md", None, s4, &state)
                .is_err()
        );
        let s5 = state.register_request(None, None);
        assert!(rename_scoped_file_with_stamp(
            &secret.to_string_lossy(),
            "stolen.md",
            None,
            s5,
            &state
        )
        .is_err());

        // Rename active alpha.md -> gamma.md
        let a_canon = normalize_display_path(&canonical_display_path(&a));
        let s6 = state.register_request(None, None);
        let renamed =
            rename_scoped_file_with_stamp(&a_canon, "gamma.md", Some(&a_canon), s6, &state)
                .unwrap();
        assert!(renamed.active_changed);
        let gamma = docs.join("gamma.md");
        assert!(gamma.exists());
        assert!(!a.exists());
        assert_eq!(
            renamed.document.as_ref().unwrap().file_name.as_deref(),
            Some("gamma.md")
        );
        assert_eq!(renamed.recent_files[0].file_name, "gamma.md");

        // Trash rejects out-of-scope file and folder path.
        let s7 = state.register_request(None, None);
        assert!(trash_scoped_file_with_deleter(
            &secret.to_string_lossy(),
            None,
            s7,
            &state,
            |_| Ok(())
        )
        .is_err());
        let s8 = state.register_request(None, None);
        assert!(
            trash_scoped_file_with_deleter(&docs.to_string_lossy(), None, s8, &state, |_| Ok(()))
                .is_err()
        );

        // Trash active gamma.md (using temp fs::remove_file deleter in unit test) falls back to beta.md.
        let gamma_canon = normalize_display_path(&canonical_display_path(&gamma));
        let s9 = state.register_request(None, None);
        let trashed =
            trash_scoped_file_with_deleter(&gamma_canon, Some(&gamma_canon), s9, &state, |p| {
                fs::remove_file(p).map_err(|e| e.to_string())
            })
            .unwrap();
        assert!(trashed.active_changed);
        assert!(!gamma.exists());
        assert_eq!(
            trashed.document.as_ref().unwrap().file_name.as_deref(),
            Some("beta.md")
        );
        assert!(trashed
            .recent_files
            .iter()
            .all(|r| r.file_name != "gamma.md"));

        // Removing beta from recent list does not delete beta.md from disk.
        let b_canon = normalize_display_path(&canonical_display_path(&b));
        read_markdown_file_impl(&b_canon, &state).unwrap();
        let after_remove = remove_recent_file_impl(&b_canon, &state).unwrap();
        assert!(after_remove.iter().all(|r| r.file_name != "beta.md"));
        assert!(b.exists());
    }

    #[test]
    fn remove_library_item_removes_single_file_workspace_root_while_preserving_recent_favorite_and_disk_file(
    ) {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("remove-item-state.json");
        let single_a = temp.path().join("single-a.md");
        let single_b = temp.path().join("single-b.md");
        fs::write(&single_a, "# Single A").unwrap();
        fs::write(&single_b, "# Single B").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&single_a, None, &state).unwrap();
        open_workspace_internal(&single_b, None, &state).unwrap();
        let a_canon = normalize_display_path(&canonical_display_path(&single_a));
        let b_canon = normalize_display_path(&canonical_display_path(&single_b));
        toggle_favorite_file_impl(&a_canon, Some("Single A"), &state).unwrap();

        let stamp = state.register_request(None, None);
        let res = remove_library_item_with_stamp(&a_canon, Some(&b_canon), stamp, &state).unwrap();
        assert!(!res.active_changed);
        assert_eq!(res.workspaces.len(), 1);
        assert!(paths_equal(
            Path::new(&res.workspaces[0].root_path),
            Path::new(&b_canon)
        ));
        // Isolation semantics: only the SingleFile shelf root is removed;
        // recent/favorite records are preserved.
        assert!(res
            .recent_files
            .iter()
            .any(|r| r.file_name == "single-a.md"));
        assert!(res
            .favorite_files
            .iter()
            .any(|f| f.file_name == "single-a.md"));
        assert!(single_a.exists());
    }

    #[test]
    fn clear_recent_files_and_reset_reading_position_and_clear_library_records_work_cleanly() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("clear-ops-state.json");
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let note = docs.join("note.md");
        fs::write(&note, "# Note").unwrap();
        let note_canon = normalize_display_path(&canonical_display_path(&note));

        let state = AppState::new(state_file);
        open_workspace_internal(&docs, Some(&note_canon), &state).unwrap();
        toggle_favorite_file_impl(&note_canon, Some("Note"), &state).unwrap();
        save_reading_position_with_seq(
            &note_canon,
            ReadingPosition {
                scroll_top: 240.0,
                scroll_ratio: 0.5,
                active_heading_id: None,
                section_index: None,
                page_offset_ratio: None,
                updated_at: 42,
            },
            true,
            0,
            &state,
        )
        .unwrap();

        assert!(reset_reading_position_impl(&note_canon, &state).unwrap());
        assert!(!reset_reading_position_impl(&note_canon, &state).unwrap());

        let cleared_recent = clear_recent_files_impl(&state).unwrap();
        assert_eq!(cleared_recent.removed_count, 1);
        assert!(cleared_recent.recent_files.is_empty());

        // clear_recent_files must not remove the shelf workspace root; reading the
        // file again re-populates recent_files without touching the shelf.
        read_markdown_file_impl(&note_canon, &state).unwrap();

        let clear_stamp = state.register_request(None, None);
        let cleared_lib = clear_library_records_with_stamp(clear_stamp, &state).unwrap();
        assert!(cleared_lib.active_changed);
        assert!(cleared_lib.workspaces.is_empty());
        // Isolation semantics: clear_library_records only clears shelf roots and
        // preserves recent_files/favorite_files.
        assert!(cleared_lib
            .recent_files
            .iter()
            .any(|r| r.file_name == "note.md"));
        assert!(cleared_lib
            .favorite_files
            .iter()
            .any(|f| f.file_name == "note.md"));
        assert!(cleared_lib.document.is_none());
        assert!(note.exists());
    }

    #[test]
    fn browse_mode_single_file_uses_ephemeral_workspace_without_polluting_shelf() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("browse-ephemeral-state.json");
        let file = temp.path().join("browse.md");
        fs::write(&file, "# Browse").unwrap();
        let file_str = normalize_display_path(&canonical_display_path(&file));

        let state = AppState::new(state_file);
        let stamp = state.register_request(None, None);
        let tok = state.authorize_targets(vec![PathBuf::from(file_str.clone())]);
        let opened =
            open_authorized_target_with_stamp(tok, stamp, Some(OpenTargetMode::Browse), &state)
                .unwrap();

        assert!(opened.workspaces.is_empty());
        assert!(state
            .session
            .lock()
            .unwrap()
            .store
            .state()
            .opened_targets
            .is_empty());
        assert!(opened
            .recent_files
            .iter()
            .any(|r| r.file_name == "browse.md"));
        assert!(state.get_ephemeral_workspace().is_some());
        assert!(validate_scoped_annotation_doc(&file_str, &state).is_ok());
        save_reading_position_with_seq(
            &file_str,
            ReadingPosition {
                scroll_top: 120.0,
                scroll_ratio: 0.25,
                active_heading_id: None,
                section_index: None,
                page_offset_ratio: None,
                updated_at: 7,
            },
            true,
            0,
            &state,
        )
        .unwrap();
        assert!(reset_reading_position_impl(&file_str, &state).unwrap());
    }

    #[test]
    fn import_mode_adds_to_shelf_without_polluting_recent_files() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("import-shelf-state.json");
        let file = temp.path().join("import.md");
        fs::write(&file, "# Import").unwrap();
        let file_str = normalize_display_path(&canonical_display_path(&file));

        let state = AppState::new(state_file);
        let stamp = state.register_request(None, None);
        let tok = state.authorize_targets(vec![PathBuf::from(file_str.clone())]);
        let opened =
            open_authorized_target_with_stamp(tok, stamp, Some(OpenTargetMode::Import), &state)
                .unwrap();

        assert!(opened.document.is_none());
        assert!(!opened.opened_file_explicitly);
        assert_eq!(opened.workspaces.len(), 1);
        assert!(opened.recent_files.is_empty());
        let workspace_root = normalize_display_path(&canonical_display_path(Path::new(
            &opened.workspaces[0].root_path,
        )));
        assert!(paths_equal(
            Path::new(&workspace_root),
            Path::new(&file_str)
        ));
    }

    #[test]
    fn add_to_shelf_promotes_ephemeral_and_recent_file_without_touching_history() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("promote-state.json");
        let file = temp.path().join("promote.md");
        fs::write(&file, "# Promote").unwrap();
        let file_str = normalize_display_path(&canonical_display_path(&file));

        let state = AppState::new(state_file);
        let stamp = state.register_request(None, None);
        let tok = state.authorize_targets(vec![PathBuf::from(file_str.clone())]);
        let opened =
            open_authorized_target_with_stamp(tok, stamp, Some(OpenTargetMode::Browse), &state)
                .unwrap();
        assert!(opened.workspaces.is_empty());
        assert!(opened
            .recent_files
            .iter()
            .any(|r| r.file_name == "promote.md"));
        assert!(state.get_ephemeral_workspace().is_some());

        let stamp2 = state.register_request(None, None);
        let added = add_to_shelf_with_stamp(&file_str, stamp2, &state).unwrap();
        assert_eq!(added.workspaces.len(), 1);
        assert!(state.get_ephemeral_workspace().is_none());
        assert_eq!(added.recent_files.len(), 1);
        let promoted_root = normalize_display_path(&canonical_display_path(Path::new(
            &added.workspaces[0].root_path,
        )));
        assert!(paths_equal(Path::new(&promoted_root), Path::new(&file_str)));

        let stamp3 = state.register_request(None, None);
        let removed = remove_library_item_with_stamp(&file_str, None, stamp3, &state).unwrap();
        assert!(removed.workspaces.is_empty());
        assert_eq!(removed.recent_files.len(), 1);

        let stamp4 = state.register_request(None, None);
        let reopened = open_recent_file_with_stamp(&file_str, stamp4, &state).unwrap();
        assert!(reopened.workspaces.is_empty());
        assert!(state
            .session
            .lock()
            .unwrap()
            .store
            .state()
            .opened_targets
            .is_empty());
        assert_eq!(reopened.recent_files.len(), 1);
    }

    #[test]
    fn blocks_renaming_or_trashing_non_documents_and_ignored_dirs_and_hardens_reserved_names() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("sec-ops.json");
        let docs = temp.path().join("docs");
        let git_dir = docs.join(".git");
        fs::create_dir_all(&git_dir).unwrap();
        let env_file = docs.join(".env");
        let git_note = git_dir.join("notes.md");
        let ok_note = docs.join("ok.md");
        fs::write(&env_file, "SECRET=123").unwrap();
        fs::write(&git_note, "# Internal").unwrap();
        fs::write(&ok_note, "# OK").unwrap();

        let state = AppState::new(state_file.clone());
        open_workspace_internal(&docs, None, &state).unwrap();

        // P0: cannot rename .env -> leak.txt or read it back!
        let s1 = state.register_request(None, None);
        assert!(rename_scoped_file_with_stamp(
            &env_file.to_string_lossy(),
            "leak.txt",
            Some(&env_file.to_string_lossy()),
            s1,
            &state
        )
        .is_err());
        assert!(env_file.exists());

        // P0: cannot trash .env or .git/notes.md!
        let s2 = state.register_request(None, None);
        assert!(trash_scoped_file_with_deleter(
            &env_file.to_string_lossy(),
            None,
            s2,
            &state,
            |_| panic!("must not delete .env")
        )
        .is_err());
        let s3 = state.register_request(None, None);
        assert!(trash_scoped_file_with_deleter(
            &git_note.to_string_lossy(),
            None,
            s3,
            &state,
            |_| panic!("must not delete .git/notes.md")
        )
        .is_err());

        // Windows reserved names with trailing space or 0 index rejected.
        assert!(validate_new_file_name("CON .md").is_err());
        assert!(validate_new_file_name("COM0.md").is_err());
        assert!(validate_new_file_name("LPT0.txt").is_err());

        // Multi-file open with [bad.exe, ok.md] commits ok.md cleanly without error divergence.
        let bad_exe = temp.path().join("bad.exe");
        fs::write(&bad_exe, b"MZ").unwrap();
        let tok = state.authorize_targets(vec![bad_exe, ok_note.clone()]);
        let s4 = state.register_request(None, None);
        let batch_res = open_authorized_target_with_stamp(tok, s4, None, &state).unwrap();
        assert_eq!(batch_res.document.as_ref().unwrap().title, "OK");

        // Close rollback: read-only state file must leave in-memory `session.workspaces` intact.
        let mut perms = fs::metadata(&state_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&state_file, perms).unwrap();
        let s5 = state.register_request(None, None);
        assert!(
            close_workspace_root_with_stamp(&docs.to_string_lossy(), None, s5, &state).is_err()
        );
        let mut restore = fs::metadata(&state_file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        restore.set_readonly(false);
        fs::set_permissions(&state_file, restore).unwrap();
        assert!(!state.get_workspaces().is_empty());
    }

    #[test]
    fn renaming_single_file_markdown_away_never_leaks_mdasset_format_to_pdf() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("mdasset-leak.json");
        let pdf_dir = temp.path().join("pdf-dir");
        let md_dir = temp.path().join("md-dir");
        fs::create_dir_all(&pdf_dir).unwrap();
        fs::create_dir_all(&md_dir).unwrap();
        let pdf = pdf_dir.join("statement.pdf");
        let md = md_dir.join("note.md");
        fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").unwrap();
        fs::write(&md, "# Note").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&pdf, None, &state).unwrap();
        open_workspace_internal(&md, None, &state).unwrap();
        assert!(state.get_active_mdasset_scope().is_some());

        // Rename note.md without passing active_path: `session.active` must stay on note2.md
        // and never leak `Some(Markdown)` onto statement.pdf.
        let s = state.register_request(None, None);
        rename_scoped_file_with_stamp(&md.to_string_lossy(), "note2.md", None, s, &state).unwrap();
        let active = state.get_active_workspace().unwrap();
        assert!(active.snapshot.root_path.ends_with("note2.md"));
        assert_eq!(
            state
                .get_active_document_path()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
            Some("note2.md".to_string())
        );

        // Removing note2.md falls back to statement.pdf with mdasset scope disabled.
        let note2 = md_dir.join("note2.md");
        let s2 = state.register_request(None, None);
        trash_scoped_file_with_deleter(
            &note2.to_string_lossy(),
            Some(&note2.to_string_lossy()),
            s2,
            &state,
            |p| fs::remove_file(p).map_err(|e| e.to_string()),
        )
        .unwrap();
        assert!(state.get_active_mdasset_scope().is_none());
    }

    #[test]
    fn renaming_secondary_single_file_html_sets_asset_root_to_parent_dir() {
        let temp = TempDir::new().unwrap();
        let dir = temp.path().join("split-docs");
        fs::create_dir_all(&dir).unwrap();
        let main_md = dir.join("main.md");
        let sec_html = dir.join("side.html");
        fs::write(&main_md, "# Main").unwrap();
        fs::write(&sec_html, "<h1>Side</h1>").unwrap();

        let state = AppState::new(temp.path().join("state-sec-rename.json"));
        open_workspace_internal(&main_md, None, &state).unwrap();
        open_workspace_internal(&sec_html, None, &state).unwrap();
        read_secondary_document_impl(&sec_html.to_string_lossy(), None, &state).unwrap();

        let req_seq = state.register_request(None, None);
        rename_scoped_file_with_stamp(
            &sec_html.to_string_lossy(),
            "side-renamed.html",
            None,
            req_seq,
            &state,
        )
        .expect("rename secondary html");

        let renamed_path = reader_core::canonical_display_path(&dir.join("side-renamed.html"));
        let expected_parent = reader_core::canonical_display_path(&dir);
        let sec_scope = state
            .get_secondary_mdasset_scope()
            .expect("secondary html mdasset scope must stay enabled");
        assert!(reader_core::paths_equal(
            sec_scope.asset_root(),
            &expected_parent
        ));
        assert!(!reader_core::paths_equal(
            sec_scope.asset_root(),
            &renamed_path
        ));
    }

    #[test]
    fn renaming_secondary_single_file_docx_preserves_bookasset_scope_and_blocks_mdasset() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let temp = TempDir::new().unwrap();
        let dir = temp.path().join("split-docx");
        fs::create_dir_all(&dir).unwrap();
        let main_md = dir.join("main.md");
        let sec_docx = dir.join("side.docx");
        fs::write(&main_md, "# Main").unwrap();

        {
            let file = fs::File::create(&sec_docx).unwrap();
            let mut writer = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            writer.start_file("word/document.xml", opts).unwrap();
            writer
                .write_all(
                    br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body>
</w:document>"#,
                )
                .unwrap();
            writer.finish().unwrap();
        }

        let state = AppState::new(temp.path().join("state-sec-docx-rename.json"));
        open_workspace_internal(&main_md, None, &state).unwrap();
        open_workspace_internal(&sec_docx, None, &state).unwrap();
        read_secondary_document_impl(&sec_docx.to_string_lossy(), None, &state).unwrap();

        let req_seq = state.register_request(None, None);
        rename_scoped_file_with_stamp(
            &sec_docx.to_string_lossy(),
            "side-renamed.docx",
            None,
            req_seq,
            &state,
        )
        .expect("rename secondary docx");

        let renamed_path = reader_core::canonical_display_path(&dir.join("side-renamed.docx"));
        let sec_scope = state
            .get_secondary_scope()
            .expect("secondary docx scope must stay preserved for bookasset");
        assert!(sec_scope.allows_document(Path::new(&renamed_path)));
        assert!(state.get_secondary_mdasset_scope().is_none());
    }

    #[test]
    fn search_workspace_enforces_scope_filters_and_counts_pdfs() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let dir_a = temp.path().join("folder-a");
        let dir_b = temp.path().join("folder-b");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();
        fs::create_dir_all(&outside).unwrap();

        fs::write(
            dir_a.join("guide.md"),
            "# Guide\nKeyword horizon appears here.\n",
        )
        .unwrap();
        fs::write(dir_a.join("notes.txt"), "Another horizon line.\n").unwrap();
        fs::write(dir_a.join("scan.pdf"), b"%PDF-1.4\n%%EOF\n").unwrap();
        fs::write(dir_b.join("memo.md"), "Folder B horizon match.\n").unwrap();
        fs::write(outside.join("secret.md"), "horizon must never leak.\n").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&dir_a, None, &state).unwrap();
        open_workspace_internal(&dir_b, None, &state).unwrap();

        let seq = state.next_search_seq();
        let all = search_workspace_impl(
            SearchOptions {
                query: "horizon".into(),
                ..Default::default()
            },
            seq,
            &state,
        )
        .unwrap();
        assert_eq!(all.total_hits, 3);
        assert_eq!(all.skipped_pdf_files, 1);
        assert!(all.groups.iter().all(|g| !g.path.contains("outside")));

        let only_a_md = search_workspace_impl(
            SearchOptions {
                query: "horizon".into(),
                format_filter: Some(DocumentFormat::Markdown),
                root_filter: Some(normalize_display_path(&dir_a)),
                ..Default::default()
            },
            seq,
            &state,
        )
        .unwrap();
        assert_eq!(only_a_md.total_hits, 1);
        assert_eq!(only_a_md.groups[0].file_name, "guide.md");
    }

    #[test]
    fn annotation_commands_enforce_scope_crud_export_and_migrate_on_rename() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let docs = temp.path().join("docs");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let note = docs.join("book.md");
        let outside_note = outside.join("secret.md");
        fs::write(&note, "# Book\n\nNotable passage here.\n").unwrap();
        fs::write(&outside_note, "# Secret\nHidden.\n").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&docs, None, &state).unwrap();

        // Out-of-scope and UNC paths rejected.
        assert!(list_annotations_impl(&outside_note.to_string_lossy(), &state).is_err());
        assert!(list_annotations_impl(r"\\server\share\book.md", &state).is_err());

        let anchor = AnnotationAnchor {
            exact: "Notable passage".to_string(),
            prefix: String::new(),
            suffix: " here.".to_string(),
            source_line: 3,
            section_index: None,
            heading_id: Some("book".to_string()),
            heading_title: Some("Book".to_string()),
        };
        let created = create_annotation_impl(
            &note.to_string_lossy(),
            anchor,
            HighlightColor::Yellow,
            "My thought".to_string(),
            &state,
        )
        .unwrap();
        assert_eq!(
            list_annotations_impl(&note.to_string_lossy(), &state)
                .unwrap()
                .len(),
            1
        );

        let updated = update_annotation_impl(
            &note.to_string_lossy(),
            &created.id,
            Some(HighlightColor::Blue),
            Some("Updated note".to_string()),
            &state,
        )
        .unwrap();
        assert_eq!(updated.color, HighlightColor::Blue);
        assert_eq!(updated.note, "Updated note");

        let exported =
            export_annotations_markdown_impl(&note.to_string_lossy(), Some("My Book"), &state)
                .unwrap();
        assert!(exported.contains("# 《My Book》批注笔记"));
        assert!(exported.contains("> Notable passage"));
        assert!(exported.contains("靛蓝"));
        assert!(exported.contains("Updated note"));

        // Renaming document migrates sidecar annotations seamlessly.
        let s = state.register_request(None, None);
        rename_scoped_file_with_stamp(
            &note.to_string_lossy(),
            "book-renamed.md",
            Some(&note.to_string_lossy()),
            s,
            &state,
        )
        .unwrap();
        let renamed = docs.join("book-renamed.md");
        let after_rename = list_annotations_impl(&renamed.to_string_lossy(), &state).unwrap();
        assert_eq!(after_rename.len(), 1);
        assert_eq!(after_rename[0].note, "Updated note");

        assert!(delete_annotation_impl(&renamed.to_string_lossy(), &created.id, &state).unwrap());
        assert!(list_annotations_impl(&renamed.to_string_lossy(), &state)
            .unwrap()
            .is_empty());

        // Empty export rejected consistently.
        assert!(
            export_annotations_markdown_impl(&renamed.to_string_lossy(), None, &state).is_err()
        );
        // Reserved dotted stem sanitized.
        assert_eq!(sanitize_export_file_stem("CON.notes"), "annotations");

        // PDF annotations are now supported; non-document files are still rejected.
        let pdf = docs.join("paper.pdf");
        fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").unwrap();
        let pdf_ann = create_annotation_impl(
            &pdf.to_string_lossy(),
            AnnotationAnchor {
                exact: "第 2 页".to_string(),
                prefix: String::new(),
                suffix: String::new(),
                source_line: 2,
                section_index: Some(1),
                heading_id: Some("pdf-page-2".to_string()),
                heading_title: Some("第 2 页".to_string()),
            },
            HighlightColor::Green,
            "PDF page note".to_string(),
            &state,
        )
        .unwrap();
        assert_eq!(
            list_annotations_impl(&pdf.to_string_lossy(), &state)
                .unwrap()
                .len(),
            1
        );
        assert!(delete_annotation_impl(&pdf.to_string_lossy(), &pdf_ann.id, &state).unwrap());

        let image = docs.join("photo.png");
        fs::write(&image, b"PNG").unwrap();
        assert!(list_annotations_impl(&image.to_string_lossy(), &state).is_err());

        // Trashing a document cleans up its sidecar annotations so recreating the path won't resurrect them.
        let disposable = docs.join("disposable.md");
        fs::write(&disposable, "# Bye\n\nTemporary quote.\n").unwrap();
        create_annotation_impl(
            &disposable.to_string_lossy(),
            AnnotationAnchor {
                exact: "Temporary quote.".to_string(),
                prefix: String::new(),
                suffix: String::new(),
                source_line: 3,
                section_index: None,
                heading_id: None,
                heading_title: None,
            },
            HighlightColor::Yellow,
            "should be deleted".to_string(),
            &state,
        )
        .unwrap();
        let ts = state.register_request(None, None);
        trash_scoped_file_with_deleter(&disposable.to_string_lossy(), None, ts, &state, |p| {
            fs::remove_file(p).map_err(|e| e.to_string())
        })
        .unwrap();
        fs::write(&disposable, "# Reborn\n").unwrap();
        assert!(list_annotations_impl(&disposable.to_string_lossy(), &state)
            .unwrap()
            .is_empty());

        // Nested explicitly opened folder inside an ignored dir allows annotations.
        let nested_docs = docs.join(".docs");
        fs::create_dir_all(&nested_docs).unwrap();
        let nested_note = nested_docs.join("hidden-ok.md");
        fs::write(&nested_note, "# Nested\n").unwrap();
        open_workspace_internal(&nested_docs, None, &state).unwrap();
        assert!(list_annotations_impl(&nested_note.to_string_lossy(), &state).is_ok());
    }

    #[test]
    fn reader_preferences_and_pdf_export_authorization_guards() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let note = docs.join("chapter.md");
        let pdf = docs.join("paper.pdf");
        fs::write(&note, "# Hello\n\nBody.\n").unwrap();
        fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").unwrap();

        let state = AppState::new(temp.path().join("state.json"));
        let saved = set_reader_preferences_impl(
            ReaderPreferences {
                font_size: 19,
                line_height: 1.9,
                content_width: 900,
                paragraph_spacing: 3.5,
                font_family: reader_core::FontFamilyPreset::Serif,
                custom_font_family: "  LXGW; \"WenKai\"  ".to_string(),
                reading_layout: reader_core::ReadingLayout::Dual,
                ..ReaderPreferences::default()
            },
            &state,
        )
        .unwrap();
        assert!((saved.paragraph_spacing - 2.0).abs() < f64::EPSILON);
        assert_eq!(saved.font_family, reader_core::FontFamilyPreset::Serif);
        assert_eq!(saved.custom_font_family, "LXGW WenKai");
        assert_eq!(saved.reading_layout, reader_core::ReadingLayout::Dual);

        // No active document rejected.
        assert!(ensure_active_exportable_document(&state).is_err());

        // Markdown active document allowed.
        open_workspace_internal(&note, None, &state).unwrap();
        assert!(ensure_active_exportable_document(&state).is_ok());

        // PDF active document rejected.
        open_workspace_internal(&pdf, None, &state).unwrap();
        assert!(ensure_active_exportable_document(&state).is_err());

        // Authorized PDF export token is single-use and bound to source doc + session epoch.
        let out_pdf = docs.join("out.pdf");
        let epoch = state.current_session_epoch();
        let token = state.authorize_pdf_export(out_pdf.clone(), note.clone(), epoch);
        assert!(state.take_authorized_pdf_export(token + 999).is_none());
        let consumed = state
            .take_authorized_pdf_export(token)
            .expect("valid token");
        assert_eq!(consumed.dest_path, out_pdf);
        assert_eq!(consumed.source_doc_path, note);
        assert_eq!(consumed.session_epoch, epoch);
        assert!(state.take_authorized_pdf_export(token).is_none());

        // Session reload clears any pending PDF export token.
        let stale_token = state.authorize_pdf_export(out_pdf.clone(), note.clone(), epoch);
        let _ = state.begin_new_session();
        assert!(state.take_authorized_pdf_export(stale_token).is_none());

        // Concurrency guard allows only one active export at a time.
        let guard = state.try_begin_pdf_export().expect("first guard");
        assert!(state.is_pdf_export_in_progress());
        assert!(state.try_begin_pdf_export().is_none());
        drop(guard);
        assert!(!state.is_pdf_export_in_progress());
        assert!(state.try_begin_pdf_export().is_some());

        // Filename sanitization handles empty, reserved, double-.pdf, and illegal chars.
        assert_eq!(
            sanitize_pdf_export_file_name(Some("CON.draft"), None),
            "document.pdf"
        );
        assert_eq!(
            sanitize_pdf_export_file_name(Some("a/b:c*"), None),
            "a_b_c_.pdf"
        );
        assert_eq!(
            sanitize_pdf_export_file_name(Some("report.pdf"), None),
            "report.pdf"
        );
        assert_eq!(
            sanitize_pdf_export_file_name(None, Some(Path::new("D:/books/essay.md"))),
            "essay.pdf"
        );
        assert_eq!(
            sanitize_pdf_export_file_name(Some("   "), None),
            "document.pdf"
        );
        assert_eq!(
            sanitize_pdf_export_file_name(Some("欢迎使用"), None),
            "欢迎使用.pdf"
        );
        assert_eq!(
            sanitize_pdf_export_file_name(Some("笔记.PDF"), None),
            "笔记.pdf"
        );
        assert_eq!(
            sanitize_pdf_export_file_name(Some("CONIN$"), None),
            "document.pdf"
        );
    }

    #[test]
    fn v0101_security_and_state_consistency_regressions() {
        // Trailing-dot internal hosts rejected by external URL validator.
        assert!(validate_external_url("http://mdasset.localhost./pic.png").is_err());
        assert!(validate_external_url("https://bookasset.localhost./a/b.png").is_err());
    }

    #[test]
    fn validate_external_url_blocks_loopback_private_and_link_local_hosts() {
        let blocked = [
            "http://localhost/",
            "https://sub.localhost/a",
            "http://localhost.localdomain/",
            "http://printer.local/",
            "http://127.0.0.1:8080/",
            "http://0.0.0.0/",
            "http://10.0.0.1/",
            "http://172.16.0.1/",
            "http://192.168.1.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.64.0.1/",
            "http://2130706433/",
            "http://0x7f000001/",
            "http://[::1]/",
            "http://[::]/",
            "http://[::ffff:127.0.0.1]/",
            "http://[::ffff:169.254.169.254]/",
            "http://[fe80::1]/",
            "http://[fc00::1]/",
            "http://[ff02::1]/",
        ];
        for url in blocked {
            assert!(
                validate_external_url(url).is_err(),
                "expected URL to be blocked: {url}"
            );
        }

        assert!(validate_external_url("https://1.1.1.1/").is_ok());
        assert!(validate_external_url("https://[2606:4700:4700::1111]/").is_ok());
        assert!(validate_external_url("https://github.com/LORdDuk/reed").is_ok());
    }

    #[test]
    fn rename_no_replace_refuses_to_overwrite_existing_file() {
        let temp = TempDir::new().unwrap();
        let src = temp.path().join("src.md");
        let dst = temp.path().join("dst.md");
        let fresh = temp.path().join("fresh.md");

        fs::write(&src, "source content").unwrap();
        fs::write(&dst, "existing content").unwrap();

        let err = rename_no_replace(&src, &dst).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&src).unwrap(), "source content");
        assert_eq!(fs::read_to_string(&dst).unwrap(), "existing content");

        rename_no_replace(&src, &fresh).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read_to_string(&fresh).unwrap(), "source content");
    }

    #[test]
    fn v0101_rename_active_single_file_checks_backend_active_path() {
        let temp = TempDir::new().unwrap();
        let state = AppState::new(temp.path().join("state.json"));
        let dir = temp.path().join("single");
        fs::create_dir_all(&dir).unwrap();
        let md_file = dir.join("note.md");
        fs::write(&md_file, "# Hello").unwrap();
        open_workspace_internal(&md_file, None, &state).unwrap();
        assert!(state.get_active_mdasset_scope().is_some());

        let s_bad_pdf = state.register_request(None, None);
        assert!(rename_scoped_file_with_stamp(
            &md_file.to_string_lossy(),
            "note.pdf",
            None,
            s_bad_pdf,
            &state
        )
        .is_err());
        assert!(md_file.exists());
        assert!(state.get_active_mdasset_scope().is_some());

        let s_ren = state.register_request(None, None);
        let ren_res = rename_scoped_file_with_stamp(
            &md_file.to_string_lossy(),
            "note.txt",
            None,
            s_ren,
            &state,
        )
        .unwrap();
        assert!(ren_res.renamed_path.is_some());
        assert!(state.get_active_mdasset_scope().is_none());

        // Outer folder does NOT hijack explicitly opened file inside an ignored dir.
        let repo = temp.path().join("repo");
        let hidden = repo.join(".docs");
        fs::create_dir_all(&hidden).unwrap();
        let root_md = repo.join("README.md");
        let hidden_md = hidden.join("guide.md");
        fs::write(&root_md, "# Root").unwrap();
        fs::write(&hidden_md, "# Hidden").unwrap();
        open_workspace_internal(&repo, None, &state).unwrap();
        let opened_hidden = open_workspace_internal(&hidden_md, None, &state).unwrap();
        assert_eq!(opened_hidden.workspace.kind, WorkspaceKind::SingleFile);

        // Explicitly opened nested hidden folder allows file mutation despite outer repo being present.
        open_workspace_internal(&hidden, None, &state).unwrap();
        assert!(validate_mutable_document_target(&hidden_md, &state, false).is_ok());

        // refresh_active_workspace rejects stale stamp after scan.
        let stale_stamp = RequestStamp {
            session_epoch: state.current_session_epoch(),
            seq: 0,
        };
        assert!(refresh_active_workspace_with_stamp(stale_stamp, &state).is_err());

        // read_document_section advances last_position_save_seq so older queued saves cannot revert section.
        let txt_file = repo.join("novel.txt");
        let filler = "这是用于填充分节阈值的正文段落文字。\n".repeat(4500);
        let content =
            format!("第一章 开始\n{filler}\n第二章 转折\n{filler}\n第三章 尾声\n最终结局段落。\n");
        fs::write(&txt_file, content).unwrap();
        open_workspace_internal(&txt_file, None, &state).unwrap();
        let old_seq = state.next_position_save_seq();
        let sec_stamp = state.register_request(None, None);
        let _ = read_document_section_with_stamp(&txt_file.to_string_lossy(), 1, sec_stamp, &state)
            .unwrap();
        save_reading_position_with_seq(
            &txt_file.to_string_lossy(),
            ReadingPosition {
                scroll_top: 10.0,
                scroll_ratio: 0.1,
                active_heading_id: None,
                section_index: Some(0),
                page_offset_ratio: None,
                updated_at: 1,
            },
            true,
            old_seq,
            &state,
        )
        .unwrap();
        let saved_sec = saved_section_for_path(&state, &txt_file);
        assert_eq!(saved_sec, Some(1));

        // Stale-stamp trash on active SingleFile clears session.active and active_scope (no dangling scope).
        let del_file = temp.path().join("ephemeral.md");
        fs::write(&del_file, "# Temp").unwrap();
        open_workspace_internal(&del_file, None, &state).unwrap();
        assert!(state.get_active_scope().is_some());
        let stale_trash_stamp = state.register_request(None, None);
        // Simulate concurrent newer request advancing latest_request_seq before trash acquires session lock.
        let _newer_stamp = state.register_request(None, None);
        // Remove manually via deleter inside stale-stamp trash call.
        let res = trash_scoped_file_with_deleter_confirmed(
            &del_file.to_string_lossy(),
            None,
            None,
            stale_trash_stamp,
            &state,
            |_| Ok(()),
        );
        // Rejected cleanly at entry while stale.
        assert!(res.is_err());

        // Now verify mid-flight staleness: advance latest_request_seq INSIDE the deleter (after entry check, before lock).
        let fresh_trash_stamp = state.register_request(None, None);
        let _ = trash_scoped_file_with_deleter_confirmed(
            &del_file.to_string_lossy(),
            None,
            None,
            fresh_trash_stamp,
            &state,
            |p| {
                let _ = state.register_request(None, None);
                fs::remove_file(p).map_err(|e| e.to_string())
            },
        )
        .unwrap();
        assert!(state.get_active_workspace().is_none());
        assert!(state.get_active_scope().is_none());
    }

    #[test]
    fn v0110_favorites_external_editor_and_media_export_guards() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let folder = temp.path().join("vault");
        let outside = temp.path().join("outside.md");
        let non_doc = folder.join("run.exe");
        fs::create_dir_all(&folder).unwrap();
        let doc = folder.join("note.md");
        fs::write(&doc, "---\ntitle: Note Title\n---\n\nBody").unwrap();
        fs::write(&outside, "# Outside").unwrap();
        fs::write(&non_doc, "MZ").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&folder, None, &state).expect("open vault");

        let added = toggle_favorite_file_impl(&doc.to_string_lossy(), Some("Note Title"), &state)
            .expect("add fav");
        assert!(added.is_favorite);
        assert_eq!(added.favorite_files.len(), 1);

        let opened = open_favorite_file_with_stamp(
            &doc.to_string_lossy(),
            state.register_request(None, None),
            &state,
        )
        .expect("open fav");
        assert_eq!(
            opened.document.as_ref().map(|d| d.title.as_str()),
            Some("Note Title")
        );

        assert!(toggle_favorite_file_impl(&outside.to_string_lossy(), None, &state).is_err());
        assert!(toggle_favorite_file_impl(&non_doc.to_string_lossy(), None, &state).is_err());

        let (validated_path, fmt) =
            validate_external_editor_target(&doc.to_string_lossy(), &state).expect("valid doc");
        assert_eq!(fmt, DocumentFormat::Markdown);
        assert!(paths_equal(&validated_path, &canonical_display_path(&doc)));
        assert!(validate_external_editor_target(&outside.to_string_lossy(), &state).is_err());
        assert!(validate_external_editor_target(&non_doc.to_string_lossy(), &state).is_err());
        assert!(validate_external_editor_target(r"\\server\share\a.md", &state).is_err());

        let (svg_bytes, svg_ext, _) =
            prepare_exported_media_bytes("svg", "<svg xmlns='http://www.w3.org/2000/svg'></svg>")
                .expect("valid svg");
        assert_eq!(svg_ext, "svg");
        assert!(!svg_bytes.is_empty());
        assert!(prepare_exported_media_bytes("svg", "not an image").is_err());

        let (png_bytes, png_ext, _) =
            prepare_exported_media_bytes("png", "iVBORw0KGgo=").expect("valid png sig");
        assert_eq!(png_ext, "png");
        assert_eq!(png_bytes.len(), 8);
        assert!(prepare_exported_media_bytes("png", "AAAA").is_err());
        assert!(prepare_exported_media_bytes("pdf", "hello").is_err());

        assert_eq!(
            sanitize_media_export_file_name(Some("my/bad:chart.svg"), "svg"),
            "my_bad_chart.svg"
        );

        // Unfavorite still succeeds even after the underlying file is deleted.
        fs::remove_file(&doc).unwrap();
        let removed =
            toggle_favorite_file_impl(&doc.to_string_lossy(), None, &state).expect("unpin deleted");
        assert!(!removed.is_favorite);
        assert!(removed.favorite_files.is_empty());
    }

    #[test]
    fn v0120_split_view_portable_annotations_and_sync_backup() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let vault = temp.path().join("vault");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let doc_a = vault.join("a.md");
        let doc_b = vault.join("b.md");
        let doc_out = outside.join("out.md");
        fs::write(&doc_a, "# Doc A\n\n![img](./a.png)\n").unwrap();
        fs::write(&doc_b, "# Doc B\n\n![img](./b.png)\n").unwrap();
        fs::write(vault.join("b.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        fs::write(&doc_out, "# Outside\n").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&vault, None, &state).expect("open vault");

        // Secondary URL tagging isolates custom protocol hosts.
        let tagged = append_secondary_query_to_internal_src(
            r#"<img src="http://mdasset.localhost/a.png"><img src="https://bookasset.localhost/c.jpg"><img src="https://example.com/x.png">"#,
        );
        assert!(tagged.contains("http://mdasset.localhost/a.png?pane=secondary"));
        assert!(tagged.contains("https://bookasset.localhost/c.jpg?pane=secondary"));
        assert!(tagged.contains("https://example.com/x.png\""));

        // Secondary split doc enforces scope and updates isolated secondary_scope.
        assert!(read_secondary_document_impl(&doc_out.to_string_lossy(), None, &state).is_err());
        assert!(read_secondary_document_impl(r"\\server\share\a.md", None, &state).is_err());
        let mut sec = read_secondary_document_impl(&doc_b.to_string_lossy(), None, &state)
            .expect("open secondary doc b");
        assert!(sec.html.contains("?pane=secondary"));
        sec.resource_url = Some("http://pdfdoc.localhost/abc".to_string());
        tag_secondary_document_urls(&mut sec);
        assert_eq!(
            sec.resource_url.as_deref(),
            Some("http://pdfdoc.localhost/abc?pane=secondary")
        );
        assert!(state.get_secondary_scope().is_some());
        state.sync_secondary_scope(None);
        assert!(state.get_secondary_scope().is_none());

        // Switching annotation storage mode persists and writes into `.reed/annotations/`.
        assert_eq!(
            set_annotation_storage_impl(AnnotationStorageMode::WorkspacePortable, &state).unwrap(),
            AnnotationStorageMode::WorkspacePortable
        );
        let ann = create_annotation_impl(
            &doc_a.to_string_lossy(),
            AnnotationAnchor {
                exact: "Doc A quote".to_string(),
                prefix: String::new(),
                suffix: String::new(),
                source_line: 3,
                section_index: None,
                heading_id: None,
                heading_title: None,
            },
            HighlightColor::Yellow,
            "portable".to_string(),
            &state,
        )
        .unwrap();
        assert!(vault
            .join(PORTABLE_REED_DIR)
            .join(PORTABLE_ANNOTATIONS_SUBDIR)
            .is_dir());

        // Backup bundle intentionally excludes raw_html_policy and preserves local policy on import.
        let _ = set_raw_html_policy_impl(RawHtmlPolicy::Omit, &state).unwrap();
        let mut bundle = build_sync_backup_bundle(&state).expect("build backup");
        assert_eq!(bundle.version, BACKUP_SCHEMA_VERSION);
        assert_eq!(bundle.documents.len(), 1);
        let json = serde_json::to_string(&bundle).unwrap();
        assert!(!json.contains("rawHtmlPolicy"));
        assert!(!json.contains("raw_html_policy"));

        // Import into a fresh state targeting the same vault with relative hint matching.
        let state2 = AppState::new(temp.path().join("state2.json"));
        open_workspace_internal(&vault, None, &state2).expect("open vault 2");
        let _ = set_raw_html_policy_impl(RawHtmlPolicy::Omit, &state2).unwrap();
        bundle.theme = ThemeMode::Sepia;
        bundle.documents[0].doc_path = "C:\\other-pc\\vault\\a.md".to_string();
        bundle.documents[0].relative_hint = "a.md".to_string();
        bundle.documents.push(PortableDocumentBackup {
            doc_path: "C:\\other-pc\\missing.md".to_string(),
            relative_hint: "missing.md".to_string(),
            file_name: "missing.md".to_string(),
            annotations: vec![ann.clone()],
        });

        let summary = apply_sync_backup_bundle(bundle, &state2).expect("apply backup");
        assert_eq!(summary.theme, ThemeMode::Sepia);
        assert_eq!(summary.restored_documents, 1);
        assert_eq!(summary.unmatched_documents, 1);
        let session2 = state2.session.lock().unwrap();
        assert_eq!(session2.store.state().raw_html_policy, RawHtmlPolicy::Omit);
    }

    #[test]
    fn v100_audit_regressions_secondary_scope_backup_and_media_name() {
        // Reserved Windows names and leading dots in media exports must sanitize cleanly.
        assert_eq!(
            sanitize_media_export_file_name(Some("CON.notes"), "svg"),
            "mermaid-diagram.svg"
        );
        assert_eq!(
            sanitize_media_export_file_name(Some(".env"), "png"),
            "env.png"
        );
        assert_eq!(
            sanitize_media_export_file_name(Some("..."), "svg"),
            "mermaid-diagram.svg"
        );

        // Secondary URL tagger must strip pre-existing query strings before appending ?pane=secondary.
        let mut fake_doc = RenderedDocument {
            path: None,
            file_name: None,
            title: "sec".to_string(),
            format: DocumentFormat::Markdown,
            encoding: None,
            dialect: reader_core::MarkdownDialect::default().info(),
            html: r#"<img src="http://mdasset.localhost/a.png?evil=1#frag">"#.to_string(),
            toc: Vec::new(),
            stats: reader_core::DocumentStats {
                lines: 0,
                words: 0,
                chars: 0,
                cjk_chars: 0,
                latin_words: 0,
                reading_minutes: 0,
            },
            section: None,
            resource_url: Some("http://pdfdoc.localhost/x.pdf?evil=1".to_string()),
            file_size_bytes: None,
            front_matter: None,
        };
        tag_secondary_document_urls(&mut fake_doc);
        assert!(fake_doc
            .html
            .contains("http://mdasset.localhost/a.png?pane=secondary#frag"));
        assert!(!fake_doc.html.contains("evil=1"));
        assert_eq!(
            fake_doc.resource_url.as_deref(),
            Some("http://pdfdoc.localhost/x.pdf?pane=secondary")
        );

        // Nested open folders deduplicate in file index so backup restore does not drop matching doc.
        let temp = TempDir::new().unwrap();
        let outer = temp.path().join("outer");
        let sub = outer.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let doc = sub.join("doc.md");
        fs::write(&doc, "# Doc").unwrap();
        let state = AppState::new(temp.path().join("state.json"));
        open_workspace_internal(&outer, None, &state).unwrap();
        open_workspace_internal(&sub, None, &state).unwrap();
        let index = collect_workspace_file_index(&state);
        assert_eq!(index.len(), 1);
    }

    #[test]
    fn bootstrap_includes_reading_progress_map() {
        let temp = TempDir::new().unwrap();
        let doc = temp.path().join("note.md");
        fs::write(&doc, "# Hello\n\nBody").unwrap();
        let state = AppState::new(temp.path().join("state.json"));
        let opened = open_workspace_internal(&doc, None, &state).unwrap();
        let doc_path = opened.document.unwrap().path.unwrap();
        {
            let mut session = state.session.lock().unwrap();
            session
                .store
                .update_and_save(|s| {
                    s.save_position(
                        &doc_path,
                        ReadingPosition {
                            scroll_top: 120.0,
                            scroll_ratio: 0.42,
                            active_heading_id: None,
                            section_index: None,
                            page_offset_ratio: None,
                            updated_at: 100,
                        },
                    );
                })
                .unwrap();
        }
        let payload = bootstrap_session_with_samples(None, &state).unwrap();
        let ratio = payload
            .reading_progress
            .get(&normalized_progress_key(&doc_path))
            .copied()
            .expect("reading_progress should include doc");
        assert!((ratio - 0.42).abs() < 1e-6);
    }

    #[test]
    fn get_book_cover_enforces_scope_and_returns_data_url_for_epub_and_mobi() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let png_bytes: &[u8] = &[
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R',
        ];
        let temp = TempDir::new().unwrap();
        let vault = temp.path().join("vault");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let make_epub = |dest: &Path| {
            let file = fs::File::create(dest).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
            zip.start_file("content.opf", opts).unwrap();
            zip.write_all(br#"<?xml version="1.0"?><package version="3.0"><metadata/><manifest><item id="c" href="cover.png" media-type="image/png" properties="cover-image"/><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="ch1"/></spine></package>"#).unwrap();
            zip.start_file("cover.png", opts).unwrap();
            zip.write_all(png_bytes).unwrap();
            zip.start_file("ch1.xhtml", opts).unwrap();
            zip.write_all(b"<html><body><p>Chapter 1</p></body></html>")
                .unwrap();
            zip.finish().unwrap();
        };

        let make_mobi = |dest: &Path| {
            let html = b"<html><body><p>Hello</p></body></html>";
            let mut exth = Vec::new();
            let mut body = Vec::new();
            // EXTH 201 cover_offset = 0
            body.extend_from_slice(&201u32.to_be_bytes());
            body.extend_from_slice(&12u32.to_be_bytes());
            body.extend_from_slice(&0u32.to_be_bytes());
            exth.extend_from_slice(b"EXTH");
            exth.extend_from_slice(&((12 + body.len()) as u32).to_be_bytes());
            exth.extend_from_slice(&1u32.to_be_bytes());
            exth.extend_from_slice(&body);

            let mut rec0 = vec![0u8; 248];
            rec0[0..2].copy_from_slice(&1u16.to_be_bytes()); // uncompressed
            rec0[4..8].copy_from_slice(&(html.len() as u32).to_be_bytes());
            rec0[8..10].copy_from_slice(&1u16.to_be_bytes()); // 1 text record
            rec0[16..20].copy_from_slice(b"MOBI");
            rec0[20..24].copy_from_slice(&232u32.to_be_bytes());
            rec0[24..28].copy_from_slice(&2u32.to_be_bytes());
            rec0[28..32].copy_from_slice(&65001u32.to_be_bytes());
            rec0[36..40].copy_from_slice(&6u32.to_be_bytes());
            rec0[108..112].copy_from_slice(&2u32.to_be_bytes()); // first image record index = 2
            rec0[128..132].copy_from_slice(&0x40u32.to_be_bytes()); // exth flag
            rec0.extend_from_slice(&exth);

            let recs: Vec<&[u8]> = vec![&rec0, html, png_bytes];
            let mut pdb = vec![0u8; 78 + recs.len() * 8];
            pdb[0..4].copy_from_slice(b"Book");
            pdb[60..68].copy_from_slice(b"BOOKMOBI");
            pdb[76..78].copy_from_slice(&(recs.len() as u16).to_be_bytes());
            let mut offset = pdb.len() as u32;
            for (i, r) in recs.iter().enumerate() {
                let p = 78 + i * 8;
                pdb[p..p + 4].copy_from_slice(&offset.to_be_bytes());
                offset += r.len() as u32;
            }
            for r in recs {
                pdb.extend_from_slice(r);
            }
            fs::write(dest, pdb).unwrap();
        };

        let in_epub = vault.join("book.epub");
        let in_mobi = vault.join("book.mobi");
        let out_epub = outside.join("secret.epub");
        make_epub(&in_epub);
        make_mobi(&in_mobi);
        make_epub(&out_epub);

        let state = AppState::new(temp.path().join("state.json"));
        open_workspace_internal(&vault, None, &state).unwrap();

        let epub_resp = get_book_cover_impl(&normalize_display_path(&in_epub), &state).unwrap();
        assert!(epub_resp
            .data_url
            .as_deref()
            .unwrap()
            .starts_with("data:image/png;base64,"));

        let mobi_resp = get_book_cover_impl(&normalize_display_path(&in_mobi), &state).unwrap();
        assert!(mobi_resp
            .data_url
            .as_deref()
            .unwrap()
            .starts_with("data:image/png;base64,"));

        let err_out = get_book_cover_impl(&normalize_display_path(&out_epub), &state).unwrap_err();
        let err_missing =
            get_book_cover_impl(&normalize_display_path(&vault.join("missing.epub")), &state)
                .unwrap_err();
        let err_dir = get_book_cover_impl(&normalize_display_path(&vault), &state).unwrap_err();
        assert_eq!(err_out, OPAQUE_COVER_ERR);
        assert_eq!(err_missing, OPAQUE_COVER_ERR);
        assert_eq!(err_dir, OPAQUE_COVER_ERR);

        // Hidden/ignored directory inside open folder workspace must also be rejected.
        let git_dir = vault.join(".git");
        fs::create_dir_all(&git_dir).unwrap();
        let hidden_epub = git_dir.join("hidden.epub");
        make_epub(&hidden_epub);
        assert_eq!(
            get_book_cover_impl(&normalize_display_path(&hidden_epub), &state).unwrap_err(),
            OPAQUE_COVER_ERR
        );

        // Explicit file inside an already-opened folder must set opened_file_explicitly = true.
        let tok = state.authorize_targets(vec![in_epub.clone()]);
        let stamp = state.register_request(None, None);
        let opened = open_authorized_target_with_stamp(tok, stamp, None, &state).unwrap();
        assert_eq!(opened.workspace.kind, WorkspaceKind::Folder);
        assert!(opened.opened_file_explicitly);
    }

    #[test]
    fn bootstrap_prunes_missing_recent_files_and_targets() {
        let temp = TempDir::new().unwrap();
        let existing_dir = temp.path().join("alive");
        let missing_dir = temp.path().join("gone");
        let replaced_with_dir = temp.path().join("was_file.md");
        fs::create_dir_all(&existing_dir).unwrap();
        fs::create_dir_all(&replaced_with_dir).unwrap();
        let alive_doc = existing_dir.join("keep.md");
        fs::write(&alive_doc, "# Keep").unwrap();
        let gone_doc = missing_dir.join("deleted.md");
        let state_file = temp.path().join("state.json");

        {
            let state = AppState::new(state_file.clone());
            let mut session = state.session.lock().unwrap();
            let alive_str = normalize_display_path(&alive_doc);
            let alive_dir_str = normalize_display_path(&existing_dir);
            let gone_str = normalize_display_path(&gone_doc);
            let gone_dir_str = normalize_display_path(&missing_dir);
            let replaced_str = normalize_display_path(&replaced_with_dir);
            session
                .store
                .update_and_save(|s| {
                    s.opened_targets = vec![
                        WorkspaceTarget {
                            kind: WorkspaceKind::Folder,
                            path: gone_dir_str.clone(),
                        },
                        WorkspaceTarget {
                            kind: WorkspaceKind::SingleFile,
                            path: replaced_str,
                        },
                        WorkspaceTarget {
                            kind: WorkspaceKind::Folder,
                            path: alive_dir_str.clone(),
                        },
                    ];
                    s.last_target = Some(WorkspaceTarget {
                        kind: WorkspaceKind::Folder,
                        path: gone_dir_str.clone(),
                    });
                    s.last_active_file = Some(gone_str.clone());
                    s.recent_files = vec![
                        RecentEntry {
                            path: gone_str,
                            title: "Deleted".to_string(),
                            file_name: "deleted.md".to_string(),
                            last_opened_at: 200,
                            workspace_kind: Some(WorkspaceKind::Folder),
                            workspace_root: Some(gone_dir_str),
                        },
                        RecentEntry {
                            path: alive_str,
                            title: "Keep".to_string(),
                            file_name: "keep.md".to_string(),
                            last_opened_at: 100,
                            workspace_kind: Some(WorkspaceKind::Folder),
                            workspace_root: Some(alive_dir_str),
                        },
                    ];
                })
                .unwrap();
        }

        let reloaded = AppState::new(state_file.clone());
        let boot = bootstrap_session_with_samples(None, &reloaded).unwrap();
        assert_eq!(boot.workspaces.len(), 1);
        assert_eq!(boot.workspaces[0].display_name, "alive");
        assert_eq!(boot.recent_files.len(), 1);
        assert_eq!(boot.recent_files[0].file_name, "keep.md");

        let persisted = AppState::new(state_file);
        let session = persisted.session.lock().unwrap();
        assert_eq!(session.store.state().opened_targets.len(), 1);
        assert_eq!(session.store.state().recent_files.len(), 1);
        assert_eq!(
            session
                .store
                .state()
                .last_target
                .as_ref()
                .map(|t| t.path.as_str()),
            session
                .store
                .state()
                .opened_targets
                .first()
                .map(|t| t.path.as_str())
        );
        assert!(session.store.state().last_active_file.is_none());
    }

    #[test]
    fn prune_missing_recent_files_removes_deleted_entries_and_preserves_valid_ones() {
        let temp = TempDir::new().unwrap();
        let alive_doc = temp.path().join("alive.md");
        let gone_doc = temp.path().join("gone.md");
        fs::write(&alive_doc, "# Alive").unwrap();
        // Persisted recent paths are canonical (see `normalize_persisted_path`); on CI runners
        // TEMP may itself contain a junction/8.3 alias, so keep the realistic canonical form.
        let alive_str = normalize_display_path(&canonical_display_path(&alive_doc));
        let gone_str = normalize_display_path(&gone_doc);

        let state_file = temp.path().join("prune-state.json");
        let state = AppState::new(state_file.clone());
        {
            let mut session = state.session.lock().unwrap();
            session
                .store
                .update_and_save(|s| {
                    s.recent_files = vec![
                        RecentEntry {
                            path: alive_str.clone(),
                            title: "Alive".to_string(),
                            file_name: "alive.md".to_string(),
                            last_opened_at: 200,
                            workspace_kind: Some(WorkspaceKind::SingleFile),
                            workspace_root: Some(alive_str.clone()),
                        },
                        RecentEntry {
                            path: gone_str,
                            title: "Gone".to_string(),
                            file_name: "gone.md".to_string(),
                            last_opened_at: 100,
                            workspace_kind: Some(WorkspaceKind::SingleFile),
                            workspace_root: None,
                        },
                    ];
                })
                .unwrap();
        }

        let res = prune_missing_recent_files_impl(&state).unwrap();
        assert_eq!(res.removed_count, 1);
        assert_eq!(res.recent_files.len(), 1);
        assert_eq!(res.recent_files[0].file_name, "alive.md");

        let res_again = prune_missing_recent_files_impl(&state).unwrap();
        assert_eq!(res_again.removed_count, 0);
        assert_eq!(res_again.recent_files.len(), 1);
    }

    #[test]
    fn ignored_hidden_dir_is_blocked_for_folder_workspace_but_allowed_when_opened_explicitly() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("state.json");
        let repo = temp.path().join("repo");
        let hidden = repo.join(".hidden");
        fs::create_dir_all(&hidden).unwrap();
        let pub_doc = repo.join("index.md");
        let secret_doc = hidden.join("secret.txt");
        fs::write(&pub_doc, "# Index\n\n[secret](./.hidden/secret.txt)\n").unwrap();
        fs::write(&secret_doc, "TOP_SECRET_VALUE").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&repo, None, &state).expect("open folder");

        let canon_secret = canonical_display_path(&secret_doc);
        assert!(state.find_workspace_for_document(&canon_secret).is_none());

        let stamp = state.session.lock().unwrap().last_committed;
        assert!(
            read_markdown_file_with_stamp(&secret_doc.to_string_lossy(), stamp, &state).is_err()
        );
        assert!(read_secondary_document_impl(&secret_doc.to_string_lossy(), None, &state).is_err());
        assert!(toggle_favorite_file_impl(&secret_doc.to_string_lossy(), None, &state).is_err());

        let rel = open_relative_markdown_with_stamp(
            &pub_doc.to_string_lossy(),
            "./.hidden/secret.txt",
            stamp,
            &state,
        )
        .expect("relative link requires confirmation");
        assert!(matches!(
            rel,
            RelativeOpenResponse::RequiresConfirmation { .. }
        ));

        // Explicitly opening the hidden file as SingleFile binds to SingleFile, not parent Folder.
        open_workspace_internal(&secret_doc, None, &state).expect("open hidden single file");
        let bound = state
            .find_workspace_for_document(&canon_secret)
            .expect("explicit single file should bind");
        assert_eq!(bound.snapshot.kind, WorkspaceKind::SingleFile);
        let stamp2 = state.session.lock().unwrap().last_committed;
        let ok = read_markdown_file_with_stamp(&secret_doc.to_string_lossy(), stamp2, &state)
            .expect("explicit hidden single file readable");
        assert!(ok.document.html.contains("TOP_SECRET_VALUE"));
    }

    #[test]
    fn batch2_single_file_escalation_secondary_gen_and_opaque_scope_errors() {
        let temp = TempDir::new().unwrap();
        let state_file = temp.path().join("batch2.json");
        let single_dir = temp.path().join("single");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&single_dir).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let txt = single_dir.join("note.txt");
        fs::write(&txt, "<p>plain</p>").unwrap();
        let out_existing = outside.join("exists.md");
        let out_missing = outside.join("missing.md");
        fs::write(&out_existing, "# secret").unwrap();

        let state = AppState::new(state_file);
        open_workspace_internal(&txt, None, &state).unwrap();

        // Single-file .txt -> .html / .md must be rejected so mdasset:// cannot escalate.
        let s1 = state.register_request(None, None);
        assert!(rename_scoped_file_with_stamp(
            &txt.to_string_lossy(),
            "note.html",
            None,
            s1,
            &state
        )
        .is_err());
        let s2 = state.register_request(None, None);
        assert!(
            rename_scoped_file_with_stamp(&txt.to_string_lossy(), "note.md", None, s2, &state)
                .is_err()
        );
        assert!(txt.exists());

        // Atomic secondary scope generation check prevents resurrection after clear.
        let gen = state.next_secondary_generation();
        state.clear_secondary_scope();
        let committed = state.commit_secondary_scope_if_gen(
            gen,
            ActiveScopeSnapshot {
                scope: WorkspaceScope::from_single_file(&txt).unwrap(),
                active_format: Some(DocumentFormat::PlainText),
            },
        );
        assert!(!committed);
        assert!(state.get_secondary_scope().is_none());

        // Out-of-scope errors are identical for existing vs nonexistent files (no existence oracle).
        let err_existing =
            validate_scoped_annotation_doc(&out_existing.to_string_lossy(), &state).unwrap_err();
        let err_missing =
            validate_scoped_annotation_doc(&out_missing.to_string_lossy(), &state).unwrap_err();
        assert_eq!(err_existing, err_missing);
    }

    #[test]
    fn v140_bookmarks_tags_reading_time_and_docx_cover_enforce_scope() {
        let temp = TempDir::new().unwrap();
        let vault = temp.path().join("vault");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let doc = vault.join("note.md");
        fs::write(&doc, "# Note\n\nBody.").unwrap();
        let out_doc = outside.join("secret.md");
        fs::write(&out_doc, "# Secret").unwrap();

        let docx_path = vault.join("illustrated.docx");
        {
            use std::io::Write as _;
            let file = fs::File::create(&docx_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("word/document.xml", opts).unwrap();
            zip.write_all(
                br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body/></w:document>"#,
            )
            .unwrap();
            zip.start_file("word/media/cover.png", opts).unwrap();
            zip.write_all(b"\x89PNG\r\n\x1a\nDOCXCOVER").unwrap();
            zip.finish().unwrap();
        }

        let state = AppState::new(temp.path().join("v140-state.json"));
        open_workspace_internal(&vault, None, &state).unwrap();
        let doc_str = normalize_display_path(&doc);
        let out_str = normalize_display_path(&out_doc);

        // Bookmarks CRUD & scope enforcement
        let added = add_bookmark_impl(
            &doc_str,
            NewBookmarkInput {
                label: "第一章要点".to_string(),
                scroll_top: 240.0,
                scroll_ratio: 0.45,
                section_index: Some(0),
                heading_id: Some("sec-1".to_string()),
                page_number: None,
                page_offset_ratio: None,
            },
            &state,
        )
        .unwrap();
        assert_eq!(added.len(), 1);
        assert_eq!(list_bookmarks_impl(&doc_str, &state).unwrap().len(), 1);
        assert_eq!(
            list_bookmarks_impl(&out_str, &state).unwrap_err(),
            OPAQUE_SCOPE_ERR
        );
        let after_del = delete_bookmark_impl(&doc_str, &added[0].id, &state).unwrap();
        assert!(after_del.is_empty());

        // Tags CRUD & scope enforcement
        let tags_map = set_book_tags_impl(
            &doc_str,
            vec!["技术".to_string(), " Rust ".to_string()],
            &state,
        )
        .unwrap();
        assert_eq!(tags_map.len(), 1);
        assert_eq!(
            set_book_tags_impl(&out_str, vec!["x".to_string()], &state).unwrap_err(),
            OPAQUE_SCOPE_ERR
        );

        // Reading stats clamping + deleted in-scope tolerance + out-of-scope rejection
        let stats = record_reading_time_impl(&doc_str, "2026-12-22", 600, &state).unwrap();
        assert_eq!(stats.total_seconds, reader_core::MAX_READING_DELTA_SECONDS);
        assert_eq!(
            record_reading_time_impl(&out_str, "2026-12-22", 15, &state).unwrap_err(),
            OPAQUE_SCOPE_ERR
        );
        fs::remove_file(&doc).unwrap();
        let stats_after_del = record_reading_time_impl(&doc_str, "2026-12-22", 20, &state).unwrap();
        assert_eq!(
            stats_after_del.total_seconds,
            reader_core::MAX_READING_DELTA_SECONDS
        );

        // DOCX cover extraction via get_book_cover_impl
        let cover_resp = get_book_cover_impl(&normalize_display_path(&docx_path), &state).unwrap();
        assert!(cover_resp
            .data_url
            .as_deref()
            .is_some_and(|u| u.starts_with("data:image/png;base64,")));

        // Font registry name parsing
        assert_eq!(
            parse_windows_font_registry_name("Microsoft YaHei & Microsoft YaHei UI (TrueType)"),
            vec!["Microsoft YaHei", "Microsoft YaHei UI"]
        );
        assert_eq!(
            parse_windows_font_registry_name("Noto Serif SC SemiBold Italic (OpenType)"),
            vec!["Noto Serif SC"]
        );
        assert!(parse_windows_font_registry_name("@Microsoft YaHei (TrueType)").is_empty());
        assert!(parse_windows_font_registry_name("Wingdings (TrueType)").is_empty());
        assert!(parse_windows_font_registry_name("Segoe Fluent Icons (TrueType)").is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn expand_windows_short_path_handles_deleted_leaf_when_short_names_available() {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;
        use windows_core::PCWSTR;

        let temp = TempDir::new().unwrap();
        let long_dir = temp.path().join("very-long-directory-name-for-8dot3");
        fs::create_dir_all(&long_dir).unwrap();
        let doc = long_dir.join("note.md");
        fs::write(&doc, "# Deleted").unwrap();

        let wide_in: Vec<u16> = doc
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide_in` is null-terminated UTF-16; passing `None` queries the required size.
        let needed = unsafe { GetShortPathNameW(PCWSTR(wide_in.as_ptr()), None) };
        if needed == 0 || needed > 32_768 {
            return;
        }
        let mut buf = vec![0u16; needed as usize];
        // SAFETY: `buf` has `needed` writable UTF-16 elements.
        let written = unsafe { GetShortPathNameW(PCWSTR(wide_in.as_ptr()), Some(&mut buf)) };
        if written == 0 || written as usize > buf.len() {
            return;
        }
        buf.truncate(written as usize);
        let short_doc = PathBuf::from(OsString::from_wide(&buf));
        let has_tilde = short_doc.components().any(|c| match c {
            std::path::Component::Normal(part) => part.to_string_lossy().contains('~'),
            _ => false,
        });
        if !has_tilde {
            // Volume has 8.3 short name generation disabled; skip assertion gracefully.
            return;
        }

        let expected_long = query_windows_long_path(&short_doc).unwrap();
        fs::remove_file(&doc).unwrap();
        let expanded = expand_windows_short_path(&short_doc).unwrap();
        assert!(paths_equal(&expanded, &expected_long));
    }

    #[test]
    fn preview_wikilink_resolves_alias_heading_and_block_without_mutating_recent() {
        let temp = TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let source = root.join("index.md");
        let target = root.join("guide.md");
        fs::write(&source, "# Index\nSee [[指南#^b1]].\n").unwrap();
        fs::write(
            &target,
            "---\ntitle: 使用指南\naliases:\n  - 指南\n---\n\n# 使用指南\n\n## 核心章节\n\n关键内容摘要。 ^b1\n",
        )
        .unwrap();

        let state = AppState::new(root.join("state.json"));
        open_workspace_internal(&root, Some(&normalize_display_path(&source)), &state).unwrap();
        let recent_before = state
            .session
            .lock()
            .unwrap()
            .store
            .state()
            .recent_files
            .len();

        let preview =
            preview_wikilink_impl(&normalize_display_path(&source), "指南#^b1", &state).unwrap();
        assert!(paths_equal(
            Path::new(&preview.target_path),
            &canonical_display_path(&target)
        ));
        assert_eq!(preview.title, "使用指南");
        assert_eq!(preview.file_name, "guide.md");
        assert_eq!(preview.block_id.as_deref(), Some("b1"));
        assert_eq!(preview.format, "markdown");
        assert!(preview.excerpt.contains("关键内容摘要。"));

        let recent_after = state
            .session
            .lock()
            .unwrap()
            .store
            .state()
            .recent_files
            .len();
        assert_eq!(recent_before, recent_after);
    }

    #[test]
    fn v150_wikilink_backlinks_extract_and_dictionary_commands() {
        let temp = TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let note_a = root.join("alpha.md");
        let note_b = root.join("beta.md");
        let dict_file = root.join("mini.tsv");
        let pdf_file = root.join("sample.pdf");
        let out_pdf = root.join("extracted.pdf");
        fs::write(&note_a, "# Alpha\nJump to [[beta#Intro|Beta Intro]].\n").unwrap();
        fs::write(&note_b, "# Beta\n## Intro\nHello.\n").unwrap();
        fs::write(&dict_file, "reed\t/riːd/\t芦苇；留白阅读器\n").unwrap();
        fs::write(&pdf_file, b"%PDF-1.4\n%%EOF\n").unwrap();

        let state = AppState::new(root.join("state.json"));
        open_workspace_internal(&root, Some(&normalize_display_path(&note_a)), &state).unwrap();

        // Wikilink resolution
        let stamp = state.register_request(None, None);
        let res = open_wikilink_with_stamp(
            &normalize_display_path(&note_a),
            "beta#Intro",
            stamp,
            &state,
        )
        .unwrap();
        match res {
            RelativeOpenResponse::Opened {
                document, fragment, ..
            } => {
                assert_eq!(document.title, "Beta");
                assert_eq!(fragment.as_deref(), Some("Intro"));
            }
            _ => panic!("expected Opened response for wikilink"),
        }

        // Backlinks lookup
        let bl = list_backlinks_impl(&normalize_display_path(&note_b), &state).unwrap();
        assert_eq!(bl.items.len(), 1);
        assert_eq!(bl.items[0].source_title, "Alpha");

        // Dictionary unconfigured -> configured -> lookup -> clear
        let unconf = lookup_dictionary_impl("reed", &state).unwrap();
        assert!(!unconf.configured);
        let loaded = set_dictionary_file_impl(&dict_file, &state).unwrap();
        assert_eq!(loaded.entry_count, 1);
        let hit = lookup_dictionary_impl("reed", &state).unwrap();
        assert!(hit.configured);
        assert_eq!(hit.entries.len(), 1);
        assert_eq!(hit.entries[0].definition, "芦苇；留白阅读器");
        clear_dictionary_impl(&state).unwrap();
        let after_clear = lookup_dictionary_impl("reed", &state).unwrap();
        assert!(!after_clear.configured);

        // Extracted PDF pages authorization + stale token rejection
        let open_pdf = read_markdown_file_impl(&normalize_display_path(&pdf_file), &state).unwrap();
        assert_eq!(open_pdf.document.format, DocumentFormat::Pdf);
        let epoch = state.current_session_epoch();
        let tok = state.authorize_pdf_export(out_pdf.clone(), pdf_file.clone(), epoch);
        let mini_jpeg: Vec<u8> = vec![
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x01, 0x00, 0x02, 0x03, 0x01, 0x11,
            0x00, 0x02, 0x11, 0x00, 0x03, 0x11, 0x00, 0xFF, 0xD9,
        ];
        let payload = vec![PdfExtractPagePayload {
            width_pt: 595.28,
            height_pt: 841.89,
            jpeg_base64: encode_base64_standard(&mini_jpeg),
        }];
        let saved = export_extracted_pdf_pages_impl(tok, payload.clone(), &state).unwrap();
        assert!(paths_equal(Path::new(&saved), &out_pdf));
        assert!(fs::read(&out_pdf).unwrap().starts_with(b"%PDF-1.4\n"));
        // Consumed token must fail on replay
        assert!(export_extracted_pdf_pages_impl(tok, payload, &state).is_err());
    }

    #[test]
    fn pdf_extract_rejects_source_overwrite_and_keeps_source_intact() {
        let temp = TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let note = root.join("note.md");
        let pdf_file = root.join("source.pdf");
        let original = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF\n".to_vec();
        fs::write(&note, "# Note").unwrap();
        fs::write(&pdf_file, &original).unwrap();

        let state = AppState::new(root.join("state.json"));
        open_workspace_internal(&root, Some(&normalize_display_path(&note)), &state).unwrap();
        let open_pdf = read_markdown_file_impl(&normalize_display_path(&pdf_file), &state).unwrap();
        assert_eq!(open_pdf.document.format, DocumentFormat::Pdf);

        let epoch = state.current_session_epoch();
        let mini_jpeg: Vec<u8> = vec![
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x01, 0x00, 0x02, 0x03, 0x01, 0x11,
            0x00, 0x02, 0x11, 0x00, 0x03, 0x11, 0x00, 0xFF, 0xD9,
        ];
        let make_payload = || {
            vec![PdfExtractPagePayload {
                width_pt: 595.28,
                height_pt: 841.89,
                jpeg_base64: encode_base64_standard(&mini_jpeg),
            }]
        };

        // Even if authorization somehow points the destination at the source PDF,
        // export refuses to overwrite it and leaves the bytes untouched.
        let tok = state.authorize_pdf_export(pdf_file.clone(), pdf_file.clone(), epoch);
        let err = export_extracted_pdf_pages_impl(tok, make_payload(), &state).unwrap_err();
        assert!(
            err.contains("不允许覆盖源 PDF 文档"),
            "unexpected error: {err}"
        );
        assert_eq!(fs::read(&pdf_file).unwrap(), original);
        // The rejected export consumed the single-use token.
        assert!(export_extracted_pdf_pages_impl(tok, make_payload(), &state).is_err());
        assert_eq!(fs::read(&pdf_file).unwrap(), original);
    }

    #[test]
    fn pdf_extract_rejects_oversized_and_whitespace_base64_before_decoding() {
        let temp = TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let note = root.join("note.md");
        let pdf_file = root.join("sample.pdf");
        let out_pdf = root.join("out.pdf");
        fs::write(&note, "# Note").unwrap();
        fs::write(&pdf_file, b"%PDF-1.4\n%%EOF\n").unwrap();

        let state = AppState::new(root.join("state.json"));
        open_workspace_internal(&root, Some(&normalize_display_path(&note)), &state).unwrap();
        let open_pdf = read_markdown_file_impl(&normalize_display_path(&pdf_file), &state).unwrap();
        assert_eq!(open_pdf.document.format, DocumentFormat::Pdf);
        let epoch = state.current_session_epoch();

        // Each page is under the per-page cap, but the combined Base64 payload exceeds the
        // 64 MiB decoded budget and must be rejected before any page is decoded.
        let per_page_b64_len = 1_800_000usize;
        let oversized: Vec<PdfExtractPagePayload> = (0..MAX_PDF_EXTRACT_PAGES)
            .map(|_| PdfExtractPagePayload {
                width_pt: 595.28,
                height_pt: 841.89,
                jpeg_base64: "A".repeat(per_page_b64_len),
            })
            .collect();
        assert!(
            oversized.iter().map(|p| p.jpeg_base64.len()).sum::<usize>()
                > MAX_PDF_EXTRACT_TOTAL_BYTES.div_ceil(3) * 4
        );
        let tok = state.authorize_pdf_export(out_pdf.clone(), pdf_file.clone(), epoch);
        let err = export_extracted_pdf_pages_impl(tok, oversized, &state).unwrap_err();
        assert!(err.contains("64 MiB"), "unexpected error: {err}");
        assert!(!out_pdf.exists());

        // Whitespace is skipped by the shared Base64 decoder, so it is rejected up front.
        let spaced = vec![PdfExtractPagePayload {
            width_pt: 100.0,
            height_pt: 100.0,
            jpeg_base64: "A A A A".to_string(),
        }];
        let tok = state.authorize_pdf_export(out_pdf.clone(), pdf_file.clone(), epoch);
        let err = export_extracted_pdf_pages_impl(tok, spaced, &state).unwrap_err();
        assert!(err.contains("空白"), "unexpected error: {err}");
        assert!(!out_pdf.exists());
    }

    #[test]
    fn backlinks_jobs_cancel_superseded_scans_and_reject_stale_epoch() {
        let temp = TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let note_a = root.join("alpha.md");
        let note_b = root.join("beta.md");
        fs::write(&note_a, "# Alpha\nJump to [[beta|Beta]].\n").unwrap();
        fs::write(&note_b, "# Beta\nHello.\n").unwrap();
        let state = AppState::new(root.join("state.json"));
        open_workspace_internal(&root, Some(&normalize_display_path(&note_a)), &state).unwrap();
        let target = normalize_display_path(&note_b);
        let (canonical, ws_pairs) = prepare_backlinks_inputs(&target, &state).unwrap();
        let epoch = state.current_session_epoch();

        // A newer request supersedes the older job id.
        let job_old = state.begin_backlinks_job();
        assert!(state.is_backlinks_job_current(job_old));
        let job_new = state.begin_backlinks_job();
        assert_ne!(job_old, job_new);
        assert!(!state.is_backlinks_job_current(job_old));
        assert!(state.is_backlinks_job_current(job_new));
        assert!(!state.is_backlinks_job_current(0));

        // The superseded job stops cooperatively (Ok(None)) and is surfaced as STALE.
        let err = run_backlinks_job(&canonical, &ws_pairs, job_old, epoch, &state).unwrap_err();
        assert_eq!(err, STALE_REQUEST_ERR);

        // The current job returns the real backlink result.
        let ok = run_backlinks_job(&canonical, &ws_pairs, job_new, epoch, &state).unwrap();
        assert_eq!(ok.items.len(), 1);
        assert_eq!(ok.items[0].source_title, "Alpha");

        // An epoch change also cancels the job closure.
        let err = run_backlinks_job(
            &canonical,
            &ws_pairs,
            job_new,
            epoch.wrapping_add(1),
            &state,
        )
        .unwrap_err();
        assert_eq!(err, STALE_REQUEST_ERR);

        // Two concurrent tasks: once the newer task begins its scan, the older in-flight
        // task observes cancellation and reports STALE instead of returning results.
        let job_a = state.begin_backlinks_job();
        let (start_tx, start_rx) = std::sync::mpsc::channel::<()>();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<BacklinksResponse, String>>();
        let canonical_for_old = canonical.clone();
        let ws_for_old = ws_pairs.clone();
        let state_ref = &state;
        std::thread::scope(|scope| {
            scope.spawn(move || {
                start_rx.recv().unwrap();
                let res =
                    run_backlinks_job(&canonical_for_old, &ws_for_old, job_a, epoch, state_ref);
                done_tx.send(res).unwrap();
            });
            let job_b = state.begin_backlinks_job();
            start_tx.send(()).unwrap();
            assert!(state.is_backlinks_job_current(job_b));
            let res = run_backlinks_job(&canonical, &ws_pairs, job_b, epoch, &state).unwrap();
            assert_eq!(res.items.len(), 1);
            assert_eq!(done_rx.recv().unwrap().unwrap_err(), STALE_REQUEST_ERR);
        });

        // A new session cancels all in-flight jobs.
        state.begin_new_session();
        assert!(!state.is_backlinks_job_current(job_new));
        assert!(!state.is_backlinks_job_current(job_a));

        // Session-provided epoch mismatch is rejected before scanning.
        assert_eq!(
            list_backlinks_expected_epoch(Some(epoch), &state).unwrap_err(),
            STALE_REQUEST_ERR
        );
        assert_eq!(
            list_backlinks_expected_epoch(None, &state).unwrap(),
            state.current_session_epoch()
        );
    }

    #[test]
    fn dictionary_set_and_clear_preserve_cache_on_failure_and_reload_on_change() {
        let temp = TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let state_file = root.join("state.json");
        let dict_a = root.join("a.tsv");
        let dict_b = root.join("b.tsv");
        fs::write(&dict_a, "reed\t/riːd/\t芦苇\n").unwrap();
        fs::write(&dict_b, "serendipity\t/\t意外发现\n").unwrap();

        let state = AppState::new(state_file);
        let info_a = set_dictionary_file_impl(&dict_a, &state).unwrap();
        assert_eq!(info_a.entry_count, 1);
        let key_a = reader_core::dictionary::dictionary_cache_key(&dict_a).unwrap();
        assert!(state.get_cached_dictionary(&key_a).is_some());
        assert_eq!(
            lookup_dictionary_impl("reed", &state)
                .unwrap()
                .entries
                .len(),
            1
        );

        // Setting a non-existent dictionary fails and must leave the old cache + state intact.
        assert!(set_dictionary_file_impl(&root.join("missing.tsv"), &state).is_err());
        assert!(state.get_cached_dictionary(&key_a).is_some());
        let still_a = lookup_dictionary_impl("reed", &state).unwrap();
        assert!(still_a.configured);
        assert_eq!(still_a.entries.len(), 1);

        // Switching to B replaces the cache only after B loaded + persisted.
        let info_b = set_dictionary_file_impl(&dict_b, &state).unwrap();
        assert_eq!(info_b.entry_count, 1);
        let key_b = reader_core::dictionary::dictionary_cache_key(&dict_b).unwrap();
        assert!(state.get_cached_dictionary(&key_b).is_some());
        assert!(state.get_cached_dictionary(&key_a).is_none());
        assert_eq!(
            lookup_dictionary_impl("serendipity", &state)
                .unwrap()
                .entries
                .len(),
            1
        );

        // In-place content change is observed on the next lookup (fingerprint mismatch reload).
        fs::write(&dict_b, "serendipity\t/\t意外发现\nephemeral\t/\t短暂\n").unwrap();
        let changed = lookup_dictionary_impl("ephemeral", &state).unwrap();
        assert!(changed.configured);
        assert_eq!(changed.entries.len(), 1);
        let key_b2 = reader_core::dictionary::dictionary_cache_key(&dict_b).unwrap();
        assert_ne!(key_b, key_b2);
        assert!(state.get_cached_dictionary(&key_b2).is_some());
        assert!(state.get_cached_dictionary(&key_b).is_none());

        // Removing the configured dictionary fails lookup and drops the loaded handle.
        fs::remove_file(&dict_b).unwrap();
        assert!(lookup_dictionary_impl("serendipity", &state).is_err());
        assert!(state.get_cached_dictionary(&key_b2).is_none());

        // A successful clear empties persisted state and cache.
        clear_dictionary_impl(&state).unwrap();
        assert!(!lookup_dictionary_impl("reed", &state).unwrap().configured);
    }

    #[test]
    fn dictionary_persistence_failure_keeps_old_cache_and_state_consistent() {
        let temp = TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let blocked = root.join("blocked-state");
        fs::write(&blocked, b"not a directory").unwrap();
        // Parent of the state file is a regular file, so every persisted state save fails.
        let state = AppState::new(blocked.join("state.json"));
        let dict_a = root.join("a.tsv");
        let dict_b = root.join("b.tsv");
        fs::write(&dict_a, "reed\t/riːd/\t芦苇\n").unwrap();
        fs::write(&dict_b, "serendipity\t/\t意外发现\n").unwrap();

        // Seed the in-memory configured path (matching what set would persist) and warm cache A.
        let canonical_a = load_local_dictionary(&dict_a).unwrap().info().path.clone();
        state
            .session
            .lock()
            .unwrap()
            .store
            .set_dictionary_path(Some(canonical_a));
        let key_a = reader_core::dictionary::dictionary_cache_key(&dict_a).unwrap();
        assert_eq!(
            lookup_dictionary_impl("reed", &state)
                .unwrap()
                .entries
                .len(),
            1
        );
        assert!(state.get_cached_dictionary(&key_a).is_some());

        // set: persistence fails -> Err, new dictionary is not cached and A stays active.
        assert!(set_dictionary_file_impl(&dict_b, &state).is_err());
        let key_b = reader_core::dictionary::dictionary_cache_key(&dict_b).unwrap();
        assert!(state.get_cached_dictionary(&key_b).is_none());
        assert!(state.get_cached_dictionary(&key_a).is_some());
        let still_a = lookup_dictionary_impl("reed", &state).unwrap();
        assert!(still_a.configured);
        assert_eq!(still_a.entries.len(), 1);

        // clear: persistence fails -> Err, cache and configured state remain intact.
        assert!(clear_dictionary_impl(&state).is_err());
        assert!(state.get_cached_dictionary(&key_a).is_some());
        let still_configured = lookup_dictionary_impl("reed", &state).unwrap();
        assert!(still_configured.configured);
        assert_eq!(still_configured.entries.len(), 1);
    }

    #[test]
    fn bootstrap_defers_dictionary_loading_until_get_dictionary_info() {
        let temp = TempDir::new().unwrap();
        let root = canonical_display_path(temp.path());
        let note = root.join("note.md");
        let dict_file = root.join("mini.tsv");
        let state_file = root.join("state.json");
        fs::write(&note, "# Note\n").unwrap();
        fs::write(&dict_file, "reed\t/riːd/\t芦苇\n").unwrap();

        {
            let state = AppState::new(state_file.clone());
            open_workspace_internal(&root, Some(&normalize_display_path(&note)), &state).unwrap();
            set_dictionary_file_impl(&dict_file, &state).unwrap();
            // Drop the warm cache so only the persisted path carries over.
            state.clear_dictionary_cache();
        }

        let state = AppState::new(state_file);
        let key = reader_core::dictionary::dictionary_cache_key(&dict_file).unwrap();
        assert!(state.get_cached_dictionary(&key).is_none());
        // Bootstrap must not load the full dictionary or populate the cache.
        let boot = bootstrap_session_with_samples(None, &state).unwrap();
        assert!(boot.dictionary_info.is_none());
        assert!(boot.active_document.is_some());
        assert!(state.get_cached_dictionary(&key).is_none());

        // The on-demand resolver (used by async `get_dictionary_info`) returns the info
        // and only now fills the cache.
        let info =
            resolve_bootstrap_dictionary_info(&state).expect("dictionary resolves on demand");
        assert_eq!(info.entry_count, 1);
        assert!(state.get_cached_dictionary(&key).is_some());
        assert_eq!(
            resolve_bootstrap_dictionary_info(&state)
                .unwrap()
                .entry_count,
            1
        );

        // A missing/broken dictionary never blocks bootstrap and resolves to None.
        fs::remove_file(&dict_file).unwrap();
        state.clear_dictionary_cache();
        let boot_after_removal = bootstrap_session_with_samples(None, &state).unwrap();
        assert!(boot_after_removal.dictionary_info.is_none());
        assert!(resolve_bootstrap_dictionary_info(&state).is_none());
    }

    #[test]
    fn refresh_active_workspace_rejects_ancestor_junction_root_swap() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        fs::write(docs.join("note.md"), "# Original\n").unwrap();
        let state = AppState::new(temp.path().join("state.json"));
        open_workspace_internal(&docs, None, &state).unwrap();
        assert_eq!(state.get_workspaces().len(), 1);

        let replacement = temp.path().join("replacement");
        fs::create_dir_all(&replacement).unwrap();
        fs::write(replacement.join("note.md"), "# Replacement\n").unwrap();
        fs::rename(&docs, temp.path().join("docs-moved")).unwrap();
        if !create_test_directory_link(&docs, &replacement) {
            return;
        }

        let stamp = state.register_request(None, None);
        let refreshed = refresh_active_workspace_with_stamp(stamp, &state).unwrap();

        assert!(refreshed.workspaces.is_empty());
        assert!(refreshed.workspace.is_none());
        assert!(state.get_workspaces().is_empty());
        assert!(state.get_active_workspace().is_none());
        assert!(state.get_active_mdasset_scope().is_none());
        assert!(state.get_active_document_path().is_none());

        remove_test_directory_link(&docs);
    }

    #[test]
    fn recent_and_favorite_opens_reject_ancestor_junction_swap() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let note = docs.join("note.md");
        fs::write(&note, "# Original\n").unwrap();
        let state = AppState::new(temp.path().join("state.json"));
        open_workspace_internal(&docs, None, &state).unwrap();
        toggle_favorite_file_impl(&note.to_string_lossy(), None, &state).unwrap();
        assert_eq!(
            state
                .session
                .lock()
                .unwrap()
                .store
                .state()
                .favorite_files
                .len(),
            1
        );
        assert_eq!(
            state
                .session
                .lock()
                .unwrap()
                .store
                .state()
                .recent_files
                .len(),
            1
        );

        let replacement = temp.path().join("replacement");
        fs::create_dir_all(&replacement).unwrap();
        fs::write(replacement.join("note.md"), "# Replacement\n").unwrap();
        fs::rename(&docs, temp.path().join("docs-moved")).unwrap();
        if !create_test_directory_link(&docs, &replacement) {
            return;
        }

        let note_str = note.to_string_lossy().to_string();
        let recent_stamp = state.register_request(None, None);
        assert!(open_recent_file_with_stamp(&note_str, recent_stamp, &state).is_err());
        let favorite_stamp = state.register_request(None, None);
        assert!(open_favorite_file_with_stamp(&note_str, favorite_stamp, &state).is_err());

        remove_test_directory_link(&docs);
    }

    #[test]
    fn bootstrap_rejects_ancestor_junction_targets() {
        let temp = TempDir::new().unwrap();
        let docs = temp.path().join("docs");
        fs::create_dir_all(&docs).unwrap();
        let note = docs.join("note.md");
        fs::write(&note, "# Original\n").unwrap();
        let state = AppState::new(temp.path().join("state.json"));
        open_workspace_internal(&docs, None, &state).unwrap();
        toggle_favorite_file_impl(&note.to_string_lossy(), None, &state).unwrap();

        let replacement = temp.path().join("replacement");
        fs::create_dir_all(&replacement).unwrap();
        fs::write(replacement.join("note.md"), "# Replacement\n").unwrap();
        fs::rename(&docs, temp.path().join("docs-moved")).unwrap();
        if !create_test_directory_link(&docs, &replacement) {
            return;
        }

        let boot = bootstrap_session_with_samples(None, &state).unwrap();
        assert!(boot.workspaces.is_empty());
        assert!(boot.workspace.is_none());
        assert!(boot.active_document.is_none());
        assert!(boot.recent_files.is_empty());
        assert!(boot.favorite_files.is_empty());

        remove_test_directory_link(&docs);
    }

    #[test]
    fn authorized_navigation_is_blocked_during_pdf_export_without_consuming_token() {
        let temp = TempDir::new().unwrap();
        let first = temp.path().join("first.md");
        let second = temp.path().join("second.md");
        fs::write(&first, "# First\n").unwrap();
        fs::write(&second, "# Second\n").unwrap();

        let state = AppState::new(temp.path().join("state.json"));
        open_workspace_internal(&first, None, &state).unwrap();
        let original_active = state.get_active_document_path();
        let token = state.authorize_target(second.clone());
        let stamp = state.register_request(None, None);
        let guard = state.try_begin_pdf_export().expect("export guard");

        assert!(open_authorized_target_with_stamp(token, stamp, None, &state).is_err());
        assert_eq!(state.get_active_document_path(), original_active);
        assert_eq!(
            state.get_active_document_path(),
            Some(canonical_display_path(&first))
        );

        drop(guard);
        let opened = open_authorized_target_with_stamp(token, stamp, None, &state).unwrap();
        assert_eq!(
            opened.document.and_then(|doc| doc.path),
            Some(normalize_display_path(&canonical_display_path(&second)))
        );
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfExtractPagePayload {
    pub width_pt: f64,
    pub height_pt: f64,
    pub jpeg_base64: String,
}

/// Validates the local dictionary leaf and derives the authoritative core fingerprint
/// (canonical entry path plus every companion source file's path/size/mtime).
fn dictionary_key_for_local(
    path: &Path,
) -> Result<reader_core::dictionary::DictionaryCacheKey, String> {
    if is_unc_path(path) {
        return Err("不支持网络 (UNC) 词典路径。".to_string());
    }
    let sym = fs::symlink_metadata(path).map_err(|_| "词典文件不存在或无法访问。".to_string())?;
    if sym.file_type().is_symlink() || !sym.is_file() {
        return Err("不支持符号链接或非文件词典路径。".to_string());
    }
    let key = reader_core::dictionary::dictionary_cache_key(path).map_err(|e| e.to_string())?;
    if is_unc_path(&key.canonical_ifo) {
        return Err("不支持网络 (UNC) 词典路径。".to_string());
    }
    Ok(key)
}

fn load_dictionary_uncached(
    path: &Path,
) -> Result<
    (
        reader_core::dictionary::DictionaryCacheKey,
        std::sync::Arc<reader_core::LoadedDictionary>,
    ),
    String,
> {
    let key = dictionary_key_for_local(path)?;
    let loaded =
        std::sync::Arc::new(load_local_dictionary(&key.canonical_ifo).map_err(|e| e.to_string())?);
    // The cache-key capture and dictionary loader open the source files separately. Re-capture
    // after loading and validate the loader's own stamps so a source swap during that interval
    // cannot associate one dictionary's contents with another version's cache key.
    let post_load_key = dictionary_key_for_local(&key.canonical_ifo)?;
    loaded
        .revalidate_sources()
        .map_err(|err| format!("词典源文件在加载期间发生变化：{err}"))?;
    if post_load_key != key {
        return Err("词典源文件在加载期间发生变化，请重试。".to_string());
    }
    Ok((key, loaded))
}

fn load_or_get_dictionary(
    state: &AppState,
    path: &Path,
) -> Result<std::sync::Arc<reader_core::LoadedDictionary>, String> {
    let key = match dictionary_key_for_local(path) {
        Ok(key) => key,
        Err(err) => {
            // A configured path that can no longer be fingerprinted must not leave a stale
            // loaded handle behind in the cache.
            state.clear_dictionary_cache();
            return Err(err);
        }
    };
    if let Some(cached) = state.get_cached_dictionary(&key) {
        if cached.revalidate_sources().is_ok() {
            return Ok(cached);
        }
        state.clear_dictionary_cache();
    }
    let (loaded_key, loaded) = match load_dictionary_uncached(&key.canonical_ifo) {
        Ok(loaded) => loaded,
        Err(err) => {
            state.clear_dictionary_cache();
            return Err(err);
        }
    };
    if loaded_key != key {
        state.clear_dictionary_cache();
        return Err("词典源文件在加载期间发生变化，请重试。".to_string());
    }
    state.set_cached_dictionary(crate::state::CachedDictionary {
        key: loaded_key,
        loaded: std::sync::Arc::clone(&loaded),
    });
    Ok(loaded)
}

fn resolve_bootstrap_dictionary_info(state: &AppState) -> Option<DictionaryInfo> {
    let dict_path = {
        let session = state.session.lock().ok()?;
        session.store.state().dictionary_path.clone()?
    };
    load_or_get_dictionary(state, Path::new(&dict_path))
        .ok()
        .map(|d| d.info().clone())
}

#[tauri::command]
pub async fn get_dictionary_info(app: AppHandle) -> Result<Option<DictionaryInfo>, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        Ok(resolve_bootstrap_dictionary_info(&state))
    })
    .await
}

pub(crate) fn open_wikilink_with_stamp(
    base_path: &str,
    wikilink_target: &str,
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
    let ws_pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let mut ws_pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = session
            .workspaces
            .iter()
            .map(|w| (w.scope.clone(), w.snapshot.clone()))
            .collect();
        if let Some(eph) = &session.ephemeral_workspace {
            ws_pairs.push((eph.scope.clone(), eph.snapshot.clone()));
        }
        ws_pairs
    };
    if ws_pairs.is_empty() {
        return Err("No active workspace is open.".to_string());
    }
    match resolve_wikilink_target(&canonical_base, wikilink_target, &ws_pairs)
        .map_err(|err| err.to_string())?
    {
        WikilinkResolution::SameDocument { fragment, block_id } => {
            let active = state
                .find_workspace_for_document(&canonical_base)
                .or_else(|| state.get_active_workspace())
                .ok_or_else(|| "No active workspace is open.".to_string())?;
            let dialect = state.current_dialect();
            let document =
                read_document_in_scope_at_section(&canonical_base, None, &active.scope, &dialect)
                    .map_err(|err| err.to_string())?;
            let (position, recent_files) = record_document_open(state, &document, &active, stamp)?;
            Ok(RelativeOpenResponse::Opened {
                workspace: active.snapshot,
                document: Box::new(document),
                position,
                recent_files,
                fragment,
                block_id,
            })
        }
        WikilinkResolution::InWorkspace {
            path,
            fragment,
            block_id,
            ..
        } => {
            let target_ws = state
                .find_workspace_for_document(&path)
                .or_else(|| state.get_active_workspace())
                .ok_or_else(|| "No active workspace contains the target document.".to_string())?;
            let saved_section = if fragment.is_some() || block_id.is_some() {
                None
            } else {
                saved_section_for_path(state, &path)
            };
            let dialect = state.current_dialect();
            let document =
                read_document_in_scope_at_section(&path, saved_section, &target_ws.scope, &dialect)
                    .map_err(|err| err.to_string())?;
            let (position, recent_files) =
                record_document_open(state, &document, &target_ws, stamp)?;
            Ok(RelativeOpenResponse::Opened {
                workspace: target_ws.snapshot,
                document: Box::new(document),
                position,
                recent_files,
                fragment,
                block_id,
            })
        }
    }
}

#[tauri::command]
pub async fn open_wikilink(
    base_path: String,
    wikilink_target: String,
    session_epoch: Option<u64>,
    request_seq: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RelativeOpenResponse, String> {
    let stamp = state.register_request(session_epoch, request_seq);
    run_blocking(move || {
        let state = app.state::<AppState>();
        let res = open_wikilink_with_stamp(&base_path, &wikilink_target, stamp, &state)?;
        if let RelativeOpenResponse::Opened { ref document, .. } = res {
            sync_watcher_from_state(&app, &state, document.path.as_deref());
        }
        Ok(res)
    })
    .await
}

fn preview_wikilink_impl(
    base_path: &str,
    wikilink_target: &str,
    state: &AppState,
) -> Result<WikilinkPreview, String> {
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
    let ws_pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let mut ws_pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = session
            .workspaces
            .iter()
            .map(|w| (w.scope.clone(), w.snapshot.clone()))
            .collect();
        if let Some(eph) = &session.ephemeral_workspace {
            ws_pairs.push((eph.scope.clone(), eph.snapshot.clone()));
        }
        ws_pairs
    };
    if ws_pairs.is_empty() {
        return Err("No active workspace is open.".to_string());
    }
    let (target_path, fragment, block_id) =
        match resolve_wikilink_target(&canonical_base, wikilink_target, &ws_pairs)
            .map_err(|err| err.to_string())?
        {
            WikilinkResolution::SameDocument { fragment, block_id } => {
                (canonical_base, fragment, block_id)
            }
            WikilinkResolution::InWorkspace {
                path,
                fragment,
                block_id,
                ..
            } => (path, fragment, block_id),
        };

    let format = DocumentFormat::from_path(&target_path).unwrap_or(DocumentFormat::Markdown);
    let file_name = target_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let fallback_title = target_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| file_name.clone());

    let (title, excerpt) = match format {
        DocumentFormat::Markdown
        | DocumentFormat::PlainText
        | DocumentFormat::Tabular
        | DocumentFormat::Html => {
            use std::io::Read;
            let bytes = fs::File::open(&target_path)
                .and_then(|mut f| {
                    let mut buf = Vec::with_capacity(8192);
                    f.by_ref().take(65_536).read_to_end(&mut buf)?;
                    Ok(buf)
                })
                .map_err(|err| format!("读取双链预览失败：{err}"))?;
            let text = String::from_utf8_lossy(&bytes);
            let title_hint = if format == DocumentFormat::Markdown {
                extract_markdown_title_hint(&text)
            } else {
                None
            };
            let excerpt = if format == DocumentFormat::Markdown {
                extract_markdown_preview_excerpt(
                    &text,
                    fragment.as_deref(),
                    block_id.as_deref(),
                    560,
                )
            } else {
                text.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .take(6)
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            (title_hint.unwrap_or(fallback_title), excerpt)
        }
        DocumentFormat::Pdf => (fallback_title, "PDF 文档 · 点击打开查看".to_string()),
        DocumentFormat::Epub => (fallback_title, "EPUB 电子书 · 点击打开查看".to_string()),
        DocumentFormat::Mobi => (
            fallback_title,
            "MOBI/AZW3 电子书 · 点击打开查看".to_string(),
        ),
        DocumentFormat::Docx => (fallback_title, "Word 文档 · 点击打开查看".to_string()),
        DocumentFormat::Xlsx => (fallback_title, "Excel 表格 · 点击打开查看".to_string()),
        DocumentFormat::Pptx => (
            fallback_title,
            "PowerPoint 演示文稿 · 点击打开查看".to_string(),
        ),
    };

    let format_str = match format {
        DocumentFormat::Markdown => "markdown",
        DocumentFormat::PlainText => "plain-text",
        DocumentFormat::Tabular => "tabular",
        DocumentFormat::Html => "html",
        DocumentFormat::Docx => "docx",
        DocumentFormat::Xlsx => "xlsx",
        DocumentFormat::Pptx => "pptx",
        DocumentFormat::Epub => "epub",
        DocumentFormat::Mobi => "mobi",
        DocumentFormat::Pdf => "pdf",
    }
    .to_string();

    Ok(WikilinkPreview {
        target_path: normalize_display_path(&target_path),
        title,
        file_name,
        excerpt,
        fragment,
        block_id,
        format: format_str,
    })
}

#[tauri::command]
pub async fn preview_wikilink(
    base_path: String,
    wikilink_target: String,
    app: AppHandle,
) -> Result<WikilinkPreview, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        preview_wikilink_impl(&base_path, &wikilink_target, &state)
    })
    .await
}

fn prepare_backlinks_inputs(
    path: &str,
    state: &AppState,
) -> Result<(PathBuf, Vec<(WorkspaceScope, WorkspaceSnapshot)>), String> {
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
    let ws_pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        let mut ws_pairs: Vec<(WorkspaceScope, WorkspaceSnapshot)> = session
            .workspaces
            .iter()
            .map(|w| (w.scope.clone(), w.snapshot.clone()))
            .collect();
        if let Some(eph) = &session.ephemeral_workspace {
            ws_pairs.push((eph.scope.clone(), eph.snapshot.clone()));
        }
        ws_pairs
    };
    Ok((canonical, ws_pairs))
}

#[cfg(test)]
fn list_backlinks_impl(path: &str, state: &AppState) -> Result<BacklinksResponse, String> {
    let (canonical, ws_pairs) = prepare_backlinks_inputs(path, state)?;
    reader_core::find_backlinks(&canonical, &ws_pairs).map_err(|e| e.to_string())
}

fn run_backlinks_job(
    canonical: &Path,
    ws_pairs: &[(WorkspaceScope, WorkspaceSnapshot)],
    job: u64,
    expected_epoch: u64,
    state: &AppState,
) -> Result<BacklinksResponse, String> {
    let is_cancelled =
        || !state.is_backlinks_job_current(job) || state.current_session_epoch() != expected_epoch;
    reader_core::backlinks::find_backlinks_cancellable(canonical, ws_pairs, &is_cancelled)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| STALE_REQUEST_ERR.to_string())
}

fn list_backlinks_cancellable_impl(
    path: &str,
    expected_epoch: u64,
    state: &AppState,
) -> Result<BacklinksResponse, String> {
    // Registering this job immediately supersedes (cancels) any older in-flight scan.
    let job = state.begin_backlinks_job();
    let (canonical, ws_pairs) = prepare_backlinks_inputs(path, state)?;
    run_backlinks_job(&canonical, &ws_pairs, job, expected_epoch, state)
}

fn list_backlinks_expected_epoch(
    session_epoch: Option<u64>,
    state: &AppState,
) -> Result<u64, String> {
    let current_epoch = state.current_session_epoch();
    match session_epoch {
        Some(ep) if ep != current_epoch => Err(STALE_REQUEST_ERR.to_string()),
        Some(ep) => Ok(ep),
        None => Ok(current_epoch),
    }
}

#[tauri::command]
pub async fn list_backlinks(
    path: String,
    session_epoch: Option<u64>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BacklinksResponse, String> {
    let expected_epoch = list_backlinks_expected_epoch(session_epoch, &state)?;
    run_blocking(move || {
        let state = app.state::<AppState>();
        list_backlinks_cancellable_impl(&path, expected_epoch, &state)
    })
    .await
}

#[cfg(any(desktop, test))]
fn ensure_active_pdf_document(state: &AppState) -> Result<PathBuf, String> {
    let session = state.session.lock().map_err(|e| e.to_string())?;
    let Some(doc_path) = session.active_document_path.clone() else {
        return Err("当前没有打开的 PDF 文档。".to_string());
    };
    if session.active_format != Some(DocumentFormat::Pdf) {
        return Err("只有 PDF 文档支持页面提取导出。".to_string());
    }
    Ok(doc_path)
}

#[tauri::command]
pub async fn pick_pdf_extract_target(
    doc_title: Option<String>,
    range_label: Option<String>,
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<u64>, String> {
    #[cfg(not(desktop))]
    {
        let _ = (doc_title, range_label, window, app);
        return Err("当前平台暂不支持 PDF 页面提取导出。".to_string());
    }

    #[cfg(desktop)]
    {
        use tauri_plugin_dialog::{DialogExt, FilePath};

        let (default_name, source_doc_path, session_epoch) = {
            let app_clone = app.clone();
            run_blocking(move || {
                let state = app_clone.state::<AppState>();
                if state.is_pdf_export_in_progress() {
                    return Err("正在导出 PDF，请等待当前任务完成。".to_string());
                }
                let active_path = ensure_active_pdf_document(&state)?;
                let epoch = state.current_session_epoch();
                let suffix = range_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| {
                        format!(
                            "-p{}",
                            s.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|', ' '], "")
                        )
                    })
                    .unwrap_or_else(|| "-pages".to_string());
                let raw_base = doc_title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| active_path.file_stem().and_then(|s| s.to_str()))
                    .unwrap_or("document");
                let combined = format!("{raw_base}{suffix}");
                let default_name =
                    sanitize_pdf_export_file_name(Some(&combined), Some(&active_path));
                Ok((default_name, active_path, epoch))
            })
            .await?
        };

        let dialog = app
            .dialog()
            .file()
            .set_title("提取页面并保存为 PDF")
            .set_file_name(&default_name)
            .add_filter("PDF", &["pdf"])
            .set_parent(&window);

        let picked = run_blocking(move || Ok(dialog.blocking_save_file())).await?;
        let Some(picked_path) = picked else {
            app.state::<AppState>().clear_pending_pdf_export();
            return Ok(None);
        };

        let dest = match picked_path {
            FilePath::Path(p) => p,
            FilePath::Url(_) => {
                app.state::<AppState>().clear_pending_pdf_export();
                return Err("不支持导出到该目标位置。".to_string());
            }
        };

        run_blocking(move || {
            let state = app.state::<AppState>();
            let current_doc = ensure_active_pdf_document(&state).inspect_err(|_| {
                state.clear_pending_pdf_export();
            })?;
            if !paths_equal(&current_doc, &source_doc_path)
                || state.current_session_epoch() != session_epoch
            {
                state.clear_pending_pdf_export();
                return Err("当前打开的 PDF 已变更，请重新选择保存位置。".to_string());
            }
            let safe_dest = reader_core::validate_pdf_export_path(&dest).map_err(|err| {
                state.clear_pending_pdf_export();
                map_pdf_export_validation_error(err)
            })?;
            if paths_equal(&safe_dest, &source_doc_path) {
                state.clear_pending_pdf_export();
                return Err("不允许覆盖源 PDF 文档，请选择其他保存位置。".to_string());
            }
            let token = state.authorize_pdf_export(safe_dest, source_doc_path, session_epoch);
            Ok(Some(token))
        })
        .await
    }
}

fn export_extracted_pdf_pages_impl(
    token: u64,
    pages: Vec<PdfExtractPagePayload>,
    state: &AppState,
) -> Result<String, String> {
    let _guard = state
        .try_begin_pdf_export()
        .ok_or_else(|| "正在导出 PDF，请等待当前任务完成。".to_string())?;
    let authorized = state
        .take_authorized_pdf_export(token)
        .ok_or_else(|| "PDF 导出授权已失效，请重新选择保存位置。".to_string())?;
    if authorized.session_epoch != state.current_session_epoch() {
        return Err("会话状态已刷新，请重新选择 PDF 保存位置。".to_string());
    }
    if paths_equal(&authorized.dest_path, &authorized.source_doc_path) {
        return Err("不允许覆盖源 PDF 文档，请重新选择保存位置。".to_string());
    }
    #[cfg(any(desktop, test))]
    {
        let current_doc = ensure_active_pdf_document(state)?;
        if !paths_equal(&current_doc, &authorized.source_doc_path) {
            return Err("当前文档已切换，已取消导出以免写入错误文件。".to_string());
        }
    }
    if pages.is_empty() || pages.len() > MAX_PDF_EXTRACT_PAGES {
        return Err(format!(
            "单次提取页数必须在 1–{MAX_PDF_EXTRACT_PAGES} 页之间。"
        ));
    }

    // Bound the total Base64 payload (including per-page padding slack) before decoding a
    // single page, so an oversized request is rejected while it is still one flat string
    // allocation and never fans out into hundreds of MiB of decoded buffers.
    let max_b64_len = MAX_PDF_EXTRACT_PAGE_JPEG_BYTES.div_ceil(3) * 4 + 64;
    let total_b64_len = pages
        .iter()
        .try_fold(0usize, |acc, page| acc.checked_add(page.jpeg_base64.len()))
        .ok_or_else(|| "提取页面总数据量超出 64 MiB 上限。".to_string())?;
    let max_total_b64_len = MAX_PDF_EXTRACT_TOTAL_BYTES
        .div_ceil(3)
        .saturating_mul(4)
        .saturating_add(pages.len().saturating_mul(64));
    if total_b64_len > max_total_b64_len {
        return Err("提取页面总数据量超出 64 MiB 上限。".to_string());
    }

    let mut total_decoded = 0usize;
    let mut raster_pages = Vec::with_capacity(pages.len());
    for page in pages {
        let PdfExtractPagePayload {
            width_pt,
            height_pt,
            jpeg_base64,
        } = page;
        if jpeg_base64.len() > max_b64_len {
            return Err("单页图像数据超出限制。".to_string());
        }
        // `decode_base64_standard` skips ASCII whitespace; reject it up front so padding
        // cannot inflate the in-memory Base64 representation past the byte budget.
        if jpeg_base64.bytes().any(|b| b.is_ascii_whitespace()) {
            return Err("页面图像数据包含非法空白字符。".to_string());
        }
        let jpeg_bytes = decode_base64_standard(&jpeg_base64)
            .map_err(|err| format!("页面图像解码失败：{err}"))?;
        drop(jpeg_base64);
        if jpeg_bytes.len() > MAX_PDF_EXTRACT_PAGE_JPEG_BYTES {
            return Err("单页图像大小超出限制。".to_string());
        }
        total_decoded = total_decoded.saturating_add(jpeg_bytes.len());
        if total_decoded > MAX_PDF_EXTRACT_TOTAL_BYTES {
            return Err("提取页面总数据量超出 64 MiB 上限。".to_string());
        }
        raster_pages.push(PdfRasterPage {
            width_pt,
            height_pt,
            jpeg_bytes,
        });
    }

    let pdf_bytes = build_pdf_from_jpeg_pages(&raster_pages).map_err(|e| e.to_string())?;
    drop(raster_pages);
    write_safe_export_file(&authorized.dest_path, &["pdf"], &pdf_bytes).map_err(
        |err| match err {
            other @ (reader_core::CoreError::OutOfScope(_)
            | reader_core::CoreError::InvalidPath(_)) => map_pdf_export_validation_error(other),
            other => format!("写入 PDF 文件失败：{other}"),
        },
    )?;
    Ok(normalize_display_path(&authorized.dest_path))
}

#[tauri::command]
pub async fn export_extracted_pdf_pages(
    token: u64,
    pages: Vec<PdfExtractPagePayload>,
    app: AppHandle,
) -> Result<String, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        export_extracted_pdf_pages_impl(token, pages, &state)
    })
    .await
}

#[cfg(any(desktop, test))]
fn set_dictionary_file_impl(path: &Path, state: &AppState) -> Result<DictionaryInfo, String> {
    // Load and validate the new dictionary without touching the currently cached one.
    // Only after the new path is durably persisted do we swap the cache, so a failed
    // load or failed save leaves both the persisted state and the old cache intact.
    let (key, loaded) = load_dictionary_uncached(path)?;
    let info = loaded.info().clone();
    let canonical_str = info.path.clone();
    {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        session
            .store
            .update_and_save(|s| {
                s.set_dictionary_path(Some(canonical_str));
            })
            .map_err(|e| e.to_string())?;
    }
    state.set_cached_dictionary(crate::state::CachedDictionary { key, loaded });
    Ok(info)
}

#[tauri::command]
pub async fn pick_dictionary_file(
    #[allow(unused_variables)] window: tauri::Window,
    app: AppHandle,
) -> Result<Option<DictionaryInfo>, String> {
    #[cfg(mobile)]
    {
        let _ = (window, app);
        return Err("移动端暂不支持导入本地离线词典。".to_string());
    }

    #[cfg(desktop)]
    {
        use tauri_plugin_dialog::{DialogExt, FilePath};

        #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
        let mut dialog = app
            .dialog()
            .file()
            .set_title("选择本地离线词典（StarDict / TSV / JSON）")
            .add_filter(
                "离线词典 (ifo, tsv, txt, json)",
                &["ifo", "tsv", "txt", "json"],
            );
        #[cfg(any(windows, target_os = "macos"))]
        {
            dialog = dialog.set_parent(&window);
        }

        let picked = run_blocking(move || Ok(dialog.blocking_pick_file())).await?;
        let Some(FilePath::Path(path)) = picked else {
            return Ok(None);
        };
        run_blocking(move || {
            let state = app.state::<AppState>();
            let info = set_dictionary_file_impl(&path, &state)?;
            Ok(Some(info))
        })
        .await
    }
}

fn clear_dictionary_impl(state: &AppState) -> Result<(), String> {
    {
        let mut session = state.session.lock().map_err(|e| e.to_string())?;
        session
            .store
            .update_and_save(|s| {
                s.set_dictionary_path(None);
            })
            .map_err(|e| e.to_string())?;
    }
    // Clear the cache only after the persisted state no longer references the dictionary.
    state.clear_dictionary_cache();
    Ok(())
}

#[tauri::command]
pub async fn clear_dictionary(app: AppHandle) -> Result<(), String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        clear_dictionary_impl(&state)
    })
    .await
}

fn lookup_dictionary_impl(
    term: &str,
    state: &AppState,
) -> Result<DictionaryLookupResponse, String> {
    let configured_path = {
        let session = state.session.lock().map_err(|e| e.to_string())?;
        session.store.state().dictionary_path.clone()
    };
    let Some(dict_path) = configured_path else {
        return Ok(DictionaryLookupResponse {
            configured: false,
            dictionary_name: None,
            query: term.trim().to_string(),
            entries: Vec::new(),
            suggestions: Vec::new(),
        });
    };
    let loaded = load_or_get_dictionary(state, Path::new(&dict_path))?;
    if let Err(err) = loaded.revalidate_sources() {
        state.clear_dictionary_cache();
        return Err(err.to_string());
    }
    Ok(loaded.lookup(term))
}

#[tauri::command]
pub async fn lookup_dictionary(
    term: String,
    app: AppHandle,
) -> Result<DictionaryLookupResponse, String> {
    run_blocking(move || {
        let state = app.state::<AppState>();
        lookup_dictionary_impl(&term, &state)
    })
    .await
}
