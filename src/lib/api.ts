import { invoke } from '@tauri-apps/api/core';

import type {
  BootstrapPayload,
  CloseBehavior,
  ConfirmRelativeResponse,
  FileMutationResponse,
  OpenTargetResponse,
  RawHtmlPolicy,
  ReadFileResponse,
  ReaderPreferences,
  ReadingPosition,
  RecentEntry,
  RefreshWorkspacesResponse,
  RelativeOpenResponse,
  RenderedDocument,
  ThemeMode,
  UpdateCheckResponse,
} from './types';

export function pickWorkspaceFile(): Promise<number | null> {
  return invoke<number | null>('pick_workspace_file');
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
): Promise<OpenTargetResponse> {
  return invoke<OpenTargetResponse>('open_authorized_target', {
    token,
    sessionEpoch,
    requestSeq,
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

export function refreshActiveDocument(
  path: string,
  sectionIndex: number | null,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<RenderedDocument> {
  return invoke<RenderedDocument>('refresh_active_document', {
    path,
    sectionIndex,
    sessionEpoch,
    requestSeq,
  });
}

export function refreshActiveWorkspace(
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<RefreshWorkspacesResponse> {
  return invoke<RefreshWorkspacesResponse>('refresh_active_workspace', {
    sessionEpoch,
    requestSeq,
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

export function removeRecentFile(path: string): Promise<RecentEntry[]> {
  return invoke<RecentEntry[]>('remove_recent_file', { path });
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

export function setAutoCheckUpdates(enabled: boolean): Promise<boolean> {
  return invoke<boolean>('set_auto_check_updates', { enabled });
}

export function checkForUpdates(): Promise<UpdateCheckResponse> {
  return invoke<UpdateCheckResponse>('check_for_updates');
}

export function installAvailableUpdate(token: number): Promise<void> {
  return invoke<void>('install_available_update', { token });
}

export function openExternalUrl(url: string): Promise<void> {
  return invoke<void>('open_external_url', { url });
}
