import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';

import type {
  BootstrapPayload,
  CloseBehavior,
  ConfirmRelativeResponse,
  OpenTargetResponse,
  RawHtmlPolicy,
  ReadFileResponse,
  ReaderPreferences,
  ReadingPosition,
  RelativeOpenResponse,
  ThemeMode,
} from './types';

export async function pickMarkdownFile(): Promise<string | null> {
  const selected = await open({
    multiple: false,
    directory: false,
    filters: [
      {
        name: '支持的文档 (Markdown / TXT / EPUB / PDF)',
        extensions: ['md', 'markdown', 'mdown', 'mkd', 'txt', 'epub', 'pdf'],
      },
      {
        name: 'Markdown',
        extensions: ['md', 'markdown', 'mdown', 'mkd'],
      },
      {
        name: 'PDF 文档',
        extensions: ['pdf'],
      },
      {
        name: 'EPUB 电子书',
        extensions: ['epub'],
      },
      {
        name: '纯文本 (TXT)',
        extensions: ['txt'],
      },
    ],
  });
  return typeof selected === 'string' ? selected : null;
}

export async function pickMarkdownFolder(): Promise<string | null> {
  const selected = await open({
    multiple: false,
    directory: true,
  });
  return typeof selected === 'string' ? selected : null;
}

export function bootstrapSession(): Promise<BootstrapPayload> {
  return invoke<BootstrapPayload>('bootstrap_session');
}

export function openWorkspaceTarget(
  path: string,
  sessionEpoch?: number,
  requestSeq?: number,
): Promise<OpenTargetResponse> {
  return invoke<OpenTargetResponse>('open_workspace_target', {
    path,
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
): Promise<ConfirmRelativeResponse> {
  return invoke<ConfirmRelativeResponse>('confirm_relative_markdown', {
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

export function saveReadingPosition(path: string, position: ReadingPosition): Promise<void> {
  return invoke<void>('save_reading_position', { path, position });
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

export function finalizeExit(): Promise<void> {
  return invoke<void>('finalize_exit');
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

export function openExternalUrl(url: string): Promise<void> {
  return invoke<void>('open_external_url', { url });
}
