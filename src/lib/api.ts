import { invoke } from '@tauri-apps/api/core';
import { validateSafeExternalUrl } from './urlSafety';

import type {
  Annotation,
  AnnotationAnchor,
  AnnotationStorageMode,
  BacklinksResponse,
  BackupExportSummary,
  BackupImportSummary,
  BackupPreview,
  BackupPreviewRow,
  BackupRestoreResult,
  StorageUsage,
  BackupSection,
  BackupSelection,
  BookCoverResponse,
  BookCustomMeta,
  BookmarkEntry,
  BootstrapPayload,
  CloseBehavior,
  ConfirmRelativeResponse,
  DictionaryInfo,
  DictionaryLookupResponse,
  DocumentFormat,
  FavoriteEntry,
  FileMutationResponse,
  GlobalAnnotationsResponse,
  HighlightColor,
  NewBookmarkInput,
  OpenTargetMode,
  OpenTargetResponse,
  PageOrientation,
  PaperSize,
  PdfExtractPagePayload,
  PruneRecentResponse,
  RawHtmlPolicy,
  ReadFileResponse,
  ReaderPreferences,
  ReadingPosition,
  ReadingStats,
  RecentEntry,
  RefreshWorkspacesResponse,
  RelativeOpenResponse,
  RenderedDocument,
  ThemeMode,
  ToggleFavoriteResponse,
  UpdateCheckResponse,
  WikilinkPreview,
  WindowModePatch,
  WindowModeSnapshot,
  WorkspaceSearchResponse,
} from './types';

export function pickWorkspaceFile(mode: OpenTargetMode = 'browse'): Promise<number | null> {
  return invoke<number | null>('pick_workspace_file', { mode });
}

export function pickWorkspaceFolder(): Promise<number | null> {
  return invoke<number | null>('pick_workspace_folder');
}

export function bootstrapSession(): Promise<BootstrapPayload> {
  return invoke<BootstrapPayload>('bootstrap_session');
}

export function openAuthorizedTarget(
  token: number,
  sessionEpoch?: number,
  requestSeq?: number,
  mode?: OpenTargetMode,
): Promise<OpenTargetResponse> {
  return invoke<OpenTargetResponse>('open_authorized_target', {
    token,
    sessionEpoch,
    requestSeq,
    mode,
  });
}

export function openSampleWorkspace(
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<OpenTargetResponse> {
  return invoke<OpenTargetResponse>('open_sample_workspace', {
    sessionEpoch,
    requestSeq,
  });
}

export function readMarkdownFile(
  path: string,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<ReadFileResponse> {
  return invoke<ReadFileResponse>('read_markdown_file', {
    path,
    sessionEpoch,
    requestSeq,
  });
}

export function readDocumentSection(
  path: string,
  sectionIndex: number,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<ReadFileResponse> {
  return invoke<ReadFileResponse>('read_document_section', {
    path,
    sectionIndex,
    sessionEpoch,
    requestSeq,
  });
}

export function readSecondaryDocument(
  path: string,
  sectionIndex?: number | null,
  sessionEpoch?: number,
): Promise<RenderedDocument> {
  return invoke<RenderedDocument>('read_secondary_document', {
    path,
    sectionIndex: sectionIndex ?? null,
    sessionEpoch,
  });
}

export function clearSecondaryDocument(): Promise<void> {
  return invoke<void>('clear_secondary_document');
}

export function refreshActiveDocument(
  path: string,
  sectionIndex: number | null,
  sessionEpoch?: number,
  requestSeq?: number,
  tailToEnd = false,
  position?: ReadingPosition | null,
): Promise<RenderedDocument> {
  return invoke<RenderedDocument>('refresh_active_document', {
    path,
    sectionIndex,
    tailToEnd,
    position,
    sessionEpoch,
    requestSeq,
  });
}

export function openWikilink(
  basePath: string,
  wikilinkTarget: string,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<RelativeOpenResponse> {
  return invoke<RelativeOpenResponse>('open_wikilink', {
    basePath,
    wikilinkTarget,
    sessionEpoch,
    requestSeq,
  });
}

export function listBacklinks(
  path: string,
  sessionEpoch?: number,
): Promise<BacklinksResponse> {
  return invoke<BacklinksResponse>('list_backlinks', {
    path,
    sessionEpoch,
  });
}

export function refreshActiveWorkspace(
  sessionEpoch?: number,
  requestSeq?: number,
  fromWatcher = false,
  rootPath?: string,
): Promise<RefreshWorkspacesResponse> {
  return invoke<RefreshWorkspacesResponse>('refresh_active_workspace', {
    sessionEpoch,
    requestSeq,
    fromWatcher,
    rootPath,
  });
}

export function closeWorkspaceRoot(
  rootPath: string,
  activePath: string | null,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<FileMutationResponse> {
  return invoke<FileMutationResponse>('close_workspace_root', {
    rootPath,
    activePath,
    sessionEpoch,
    requestSeq,
  });
}

export function removeLibraryItem(
  path: string,
  activePath: string | null,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<FileMutationResponse> {
  return invoke<FileMutationResponse>('remove_library_item', {
    path,
    activePath,
    sessionEpoch,
    requestSeq,
  });
}

export function addToShelf(
  path: string,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<FileMutationResponse> {
  return invoke<FileMutationResponse>('add_to_shelf', {
    path,
    sessionEpoch,
    requestSeq,
  });
}

export function removeRecentFile(path: string): Promise<RecentEntry[]> {
  return invoke<RecentEntry[]>('remove_recent_file', { path });
}

export function pruneMissingRecentFiles(): Promise<PruneRecentResponse> {
  return invoke<PruneRecentResponse>('prune_missing_recent_files');
}

export function clearRecentFiles(): Promise<PruneRecentResponse> {
  return invoke<PruneRecentResponse>('clear_recent_files');
}

export function clearLibraryRecords(
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<FileMutationResponse | null> {
  return invoke<FileMutationResponse | null>('clear_library_records', {
    sessionEpoch,
    requestSeq,
  });
}

export function resetReadingPosition(path: string): Promise<boolean> {
  return invoke<boolean>('reset_reading_position', { path });
}

export function revealInExplorer(path: string, openDir = false): Promise<void> {
  return invoke<void>('reveal_in_explorer', { path, openDir });
}

export function renameScopedFile(
  path: string,
  newName: string,
  activePath: string | null,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<FileMutationResponse> {
  return invoke<FileMutationResponse>('rename_scoped_file', {
    path,
    newName,
    activePath,
    sessionEpoch,
    requestSeq,
  });
}

export function trashScopedFile(
  path: string,
  activePath: string | null,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<FileMutationResponse | null> {
  return invoke<FileMutationResponse | null>('trash_scoped_file', {
    path,
    activePath,
    sessionEpoch,
    requestSeq,
  });
}

export function openRelativeMarkdown(
  basePath: string,
  relativeHref: string,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<RelativeOpenResponse> {
  return invoke<RelativeOpenResponse>('open_relative_markdown', {
    basePath,
    relativeHref,
    sessionEpoch,
    requestSeq,
  });
}

export function confirmRelativeMarkdown(
  token: number,
  openFolder: boolean,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<ConfirmRelativeResponse | null> {
  return invoke<ConfirmRelativeResponse | null>('confirm_relative_markdown', {
    token,
    openFolder,
    sessionEpoch,
    requestSeq,
  });
}

export function openRecentFile(
  path: string,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<OpenTargetResponse> {
  return invoke<OpenTargetResponse>('open_recent_file', {
    path,
    sessionEpoch,
    requestSeq,
  });
}

export function toggleFavoriteFile(
  path: string,
  title?: string | null,
): Promise<ToggleFavoriteResponse> {
  return invoke<ToggleFavoriteResponse>('toggle_favorite_file', {
    path,
    title: title ?? null,
  });
}

export function openFavoriteFile(
  path: string,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<OpenTargetResponse> {
  return invoke<OpenTargetResponse>('open_favorite_file', {
    path,
    sessionEpoch,
    requestSeq,
  });
}

export function openInExternalEditor(path: string): Promise<void> {
  return invoke<void>('open_in_external_editor', { path });
}

export function saveExportedMedia(
  format: 'svg' | 'png',
  data: string,
  defaultName?: string | null,
): Promise<string | null> {
  return invoke<string | null>('save_exported_media', {
    format,
    data,
    defaultName: defaultName ?? null,
  });
}

export type { FavoriteEntry };

export function saveReadingPosition(
  path: string,
  position: ReadingPosition,
  flush = false,
): Promise<void> {
  return invoke<void>('save_reading_position', { path, position, flush });
}

export function setTheme(theme: ThemeMode): Promise<ThemeMode> {
  return invoke<ThemeMode>('set_theme', { theme });
}

export function setReaderPreferences(preferences: ReaderPreferences): Promise<ReaderPreferences> {
  return invoke<ReaderPreferences>('set_reader_preferences', { preferences });
}

export function setWindowMode(
  patch: WindowModePatch,
  persistRelaxed = false,
): Promise<WindowModeSnapshot> {
  return invoke<WindowModeSnapshot>('set_window_mode', { patch, persistRelaxed });
}

export function resetWindowMode(): Promise<WindowModeSnapshot> {
  return invoke<WindowModeSnapshot>('reset_window_mode');
}

export function setLockOverlayInteractive(active: boolean): Promise<void> {
  return invoke<void>('set_lock_overlay_interactive', { active });
}

export function setCloseBehavior(behavior: CloseBehavior): Promise<CloseBehavior> {
  return invoke<CloseBehavior>('set_close_behavior', { behavior });
}

export function hideToTray(): Promise<void> {
  return invoke<void>('hide_to_tray');
}

export function ackCloseEvent(): Promise<void> {
  return invoke<void>('ack_close_event');
}

export function finalizeExit(generation?: number | null): Promise<boolean> {
  return invoke<boolean>('finalize_exit', { generation: generation ?? null });
}

export function cancelGracefulExit(): Promise<void> {
  return invoke<void>('cancel_graceful_exit');
}

export function showMainWindow(): Promise<void> {
  return invoke<void>('show_main_window');
}

export function setRawHtmlPolicy(policy: RawHtmlPolicy): Promise<RawHtmlPolicy> {
  return invoke<RawHtmlPolicy>('set_raw_html_policy', { policy });
}

export function setAnnotationStorage(mode: AnnotationStorageMode): Promise<AnnotationStorageMode> {
  return invoke<AnnotationStorageMode>('set_annotation_storage', { mode });
}

export function exportSyncBackupV2(sections: BackupSection[]): Promise<BackupExportSummary | null> {
  return invoke('export_sync_backup_v2', { sections });
}

export function previewSyncBackup(): Promise<BackupPreview | null> {
  return invoke('preview_sync_backup');
}

export function clearSerialCache(): Promise<number> {
  return invoke('clear_serial_cache');
}

export function getStorageUsage(): Promise<StorageUsage> {
  return invoke('get_storage_usage');
}

export function reviewSyncBackupTarget(
  token: number, index: number, target: number,
): Promise<BackupPreviewRow> {
  return invoke('review_sync_backup_target', { token, index, target });
}

export function applySyncBackupSelection(selection: BackupSelection): Promise<BackupRestoreResult> {
  return invoke('apply_sync_backup_selection', { selection });
}

export function cancelSyncBackupPreview(token: number): Promise<boolean> {
  return invoke('cancel_sync_backup_preview', { token });
}

export function exportSyncBackup(): Promise<BackupExportSummary | null> {
  return invoke<BackupExportSummary | null>('export_sync_backup');
}

export function importSyncBackup(): Promise<BackupImportSummary | null> {
  return invoke<BackupImportSummary | null>('import_sync_backup');
}

export function setAutoCheckUpdates(enabled: boolean): Promise<boolean> {
  return invoke<boolean>('set_auto_check_updates', { enabled });
}

export function setRememberWindowBounds(enabled: boolean): Promise<boolean> {
  return invoke<boolean>('set_remember_window_bounds', { enabled });
}

export function resetWindowBounds(): Promise<void> {
  return invoke<void>('reset_window_bounds');
}

export function checkForUpdates(): Promise<UpdateCheckResponse> {
  return invoke<UpdateCheckResponse>('check_for_updates');
}

export function installAvailableUpdate(token: number): Promise<void> {
  return invoke<void>('install_available_update', { token });
}

export function resetUpdateExitGuard(): Promise<void> {
  return invoke<void>('reset_update_exit_guard');
}

export function openExternalUrl(url: string): Promise<void> {
  const safe = validateSafeExternalUrl(url);
  if (!safe) {
    return Promise.reject(new Error('已拦截不安全的外部链接'));
  }
  return invoke<void>('open_external_url', { url: safe });
}

export function watchedShelfRoots(): Promise<string[]> {
  return invoke<string[]>('watched_shelf_roots');
}

export function cancelWorkspaceSearch(requestId: string): Promise<boolean> {
  return invoke<boolean>('cancel_workspace_search', { requestId });
}

export function searchWorkspace(params: {
  request?: { id: string; retryPaths?: string[] };
  query: string;
  caseSensitive?: boolean;
  formatFilter?: DocumentFormat | null;
  rootFilter?: string | null;
  limit?: number;
}): Promise<WorkspaceSearchResponse> {
  return invoke<WorkspaceSearchResponse>('search_workspace', {
    request: params.request,
    query: params.query,
    caseSensitive: params.caseSensitive ?? false,
    formatFilter: params.formatFilter ?? null,
    rootFilter: params.rootFilter ?? null,
    limit: params.limit ?? 200,
  });
}

export function listAnnotations(path: string): Promise<Annotation[]> {
  return invoke<Annotation[]>('list_annotations', { path });
}

export function createAnnotation(
  path: string,
  anchor: AnnotationAnchor,
  color: HighlightColor,
  note: string,
): Promise<Annotation> {
  return invoke<Annotation>('create_annotation', { path, anchor, color, note });
}

export function updateAnnotation(
  path: string,
  id: string,
  color?: HighlightColor | null,
  note?: string | null,
): Promise<Annotation> {
  return invoke<Annotation>('update_annotation', {
    path,
    id,
    color: color ?? null,
    note: note ?? null,
  });
}

export function deleteAnnotation(path: string, id: string): Promise<boolean> {
  return invoke<boolean>('delete_annotation', { path, id });
}

export function exportAnnotationsMarkdown(
  path: string,
  docTitle?: string | null,
): Promise<string> {
  return invoke<string>('export_annotations_markdown', {
    path,
    docTitle: docTitle ?? null,
  });
}

export function saveAnnotationsMarkdown(
  path: string,
  docTitle?: string | null,
): Promise<string | null> {
  return invoke<string | null>('save_annotations_markdown', {
    path,
    docTitle: docTitle ?? null,
  });
}

export function listAllAnnotations(
  colorFilter?: HighlightColor | null,
  query?: string | null,
): Promise<GlobalAnnotationsResponse> {
  return invoke<GlobalAnnotationsResponse>('list_all_annotations', {
    colorFilter: colorFilter ?? null,
    query: query ?? null,
  });
}

export function exportAllAnnotationsMarkdown(
  colorFilter?: HighlightColor | null,
  query?: string | null,
): Promise<string> {
  return invoke<string>('export_all_annotations_markdown', {
    colorFilter: colorFilter ?? null,
    query: query ?? null,
  });
}

export function saveAllAnnotationsMarkdown(
  colorFilter?: HighlightColor | null,
  query?: string | null,
): Promise<string | null> {
  return invoke<string | null>('save_all_annotations_markdown', {
    colorFilter: colorFilter ?? null,
    query: query ?? null,
  });
}

export function pickPdfExportTarget(docTitle?: string | null): Promise<number | null> {
  return invoke<number | null>('pick_pdf_export_target', {
    docTitle: docTitle ?? null,
  });
}

export function getBookCover(path: string): Promise<BookCoverResponse> {
  return invoke<BookCoverResponse>('get_book_cover', { path });
}

export function listBookmarks(path: string): Promise<BookmarkEntry[]> {
  return invoke<BookmarkEntry[]>('list_bookmarks', { path });
}

export function addBookmark(path: string, bookmark: NewBookmarkInput): Promise<BookmarkEntry[]> {
  return invoke<BookmarkEntry[]>('add_bookmark', { path, bookmark });
}

export function deleteBookmark(path: string, id: string): Promise<BookmarkEntry[]> {
  return invoke<BookmarkEntry[]>('delete_bookmark', { path, id });
}

export function setBookTags(path: string, tags: string[]): Promise<Record<string, string[]>> {
  return invoke<Record<string, string[]>>('set_book_tags', { path, tags });
}

export function setBookMetadata(
  path: string,
  meta: BookCustomMeta,
): Promise<Record<string, BookCustomMeta>> {
  return invoke<Record<string, BookCustomMeta>>('set_book_metadata', {
    path,
    title: meta.title ?? null,
    author: meta.author ?? null,
    description: meta.description ?? null,
  });
}

export function batchUpdateBookTags(
  paths: string[],
  addTags: string[],
  removeTags: string[],
): Promise<Record<string, string[]>> {
  return invoke<Record<string, string[]>>('batch_update_book_tags', {
    paths,
    addTags,
    removeTags,
  });
}

export function batchRemoveLibraryItems(
  paths: string[],
  activePath?: string | null,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<FileMutationResponse> {
  return invoke<FileMutationResponse>('batch_remove_library_items', {
    paths,
    activePath: activePath ?? null,
    sessionEpoch,
    requestSeq,
  });
}

export function recordReadingTime(
  path: string,
  dateKey: string,
  deltaSeconds: number,
): Promise<ReadingStats> {
  return invoke<ReadingStats>('record_reading_time', { path, dateKey, deltaSeconds });
}

export function listSystemFonts(): Promise<string[]> {
  return invoke<string[]>('list_system_fonts');
}

export function exportAuthorizedPdf(params: {
  token: number;
  paperSize: PaperSize;
  orientation: PageOrientation;
  includeBackgrounds: boolean;
}): Promise<string> {
  return invoke<string>('export_authorized_pdf', {
    token: params.token,
    paperSize: params.paperSize,
    orientation: params.orientation,
    includeBackgrounds: params.includeBackgrounds,
  });
}

export function pickPdfExtractTarget(
  docTitle?: string | null,
  rangeLabel?: string | null,
): Promise<number | null> {
  return invoke<number | null>('pick_pdf_extract_target', {
    docTitle: docTitle ?? null,
    rangeLabel: rangeLabel ?? null,
  });
}

export function exportExtractedPdfPages(
  token: number,
  pages: PdfExtractPagePayload[],
): Promise<string> {
  return invoke<string>('export_extracted_pdf_pages', {
    token,
    pages,
  });
}

export function pickDictionaryFile(): Promise<DictionaryInfo | null> {
  return invoke<DictionaryInfo | null>('pick_dictionary_file');
}

export function getDictionaryInfo(): Promise<DictionaryInfo | null> {
  return invoke<DictionaryInfo | null>('get_dictionary_info');
}

export function clearDictionary(): Promise<void> {
  return invoke<void>('clear_dictionary');
}

export function lookupDictionary(term: string): Promise<DictionaryLookupResponse> {
  return invoke<DictionaryLookupResponse>('lookup_dictionary', { term });
}

export function previewWikilink(
  basePath: string,
  wikilinkTarget: string,
): Promise<WikilinkPreview> {
  return invoke<WikilinkPreview>('preview_wikilink', {
    basePath,
    wikilinkTarget,
  });
}
