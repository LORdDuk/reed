import { Channel, invoke } from '@tauri-apps/api/core';
import type { OpenTargetResponse } from './types';

export type SourceKind = 'opds' | 'webDav' | 'rss' | 'rule' | 'legado';

export interface SourceConfig {
  id: string;
  name: string;
  kind: SourceKind;
  baseUrl: string;
  allowLan: boolean;
  rule?: Rule;
}

// Write-only. Never store these values in reader state or browser storage.
export type SourceCredentials =
  | { kind: 'basic'; username: string; password: string }
  | { kind: 'bearer'; token: string }
  | { kind: 'cookie'; cookie: string };

export const listSources = () =>
  invoke<{ sources: SourceConfig[]; warning: string | null }>('list_sources');
export type CredentialChange =
  | { mode: 'keep' | 'clear' }
  | { mode: 'session' | 'remember'; credentials: SourceCredentials };
export const saveSource = (config: SourceConfig, auth: CredentialChange = { mode: 'keep' }) =>
  invoke<void>('save_source', { config, auth });
export const removeSource = (id: string) => invoke<void>('remove_source', { id });
export const cancelSourceRequest = (requestId: string) =>
  invoke<boolean>('cancel_source_request', { requestId });

export interface SearchEndpoint { base: string; template: string; description: boolean }
export interface BrowseTarget { book?: string; href?: string; search?: SearchEndpoint; query?: string }
export interface SourceBook {
  title: string;
  author: string;
  href: string | null;
  coverHref: string | null;
  downloads: { ticket: string; format: string }[];
}
export interface SourcePage {
  title: string;
  serial?: { title: string } | null;
  items: SourceBook[];
  next: string | null;
  search: SearchEndpoint | null;
}
export interface DownloadProgress { received: number; total: number | null }
export interface BookDownload {
  id: string;
  ticket: string;
  more?: string[];
  replace?: string;
  refresh?: boolean;
  partial?: boolean;
  serial?: boolean;
  signal: AbortSignal;
  progress: (value: DownloadProgress) => void;
}
export interface BrowserProps {
  onDownload: (book: BookDownload) => Promise<boolean>;
  onClose: () => void;
}

async function withRequest<T>(signal: AbortSignal | undefined, run: (id: string) => Promise<T>, committed = false): Promise<T> {
  const aborted = () => new DOMException('已取消书源请求', 'AbortError');
  if (signal?.aborted) throw aborted();
  const requestId = crypto.randomUUID();
  const cancel = () => { void cancelSourceRequest(requestId).catch(() => {}); };
  signal?.addEventListener('abort', cancel, { once: true });
  try {
    const data = await run(requestId);
    // A cancellation racing with an already committed import must still refresh the shelf.
    if (signal?.aborted && !committed) throw aborted();
    return data;
  } catch (err) {
    if (signal?.aborted) throw aborted();
    throw err;
  } finally {
    signal?.removeEventListener('abort', cancel);
  }
}

// A Set preserves insertion order and lets unmounted rows leave in O(1).
// Only running requests receive IPC IDs. Keep slots until native completion.
const coverQueue = new Set<() => void>();
const MAX_COVERS = 4;
let activeCovers = 0;

function drainCovers() {
  while (activeCovers < MAX_COVERS && coverQueue.size) {
    const next = coverQueue.values().next().value!;
    coverQueue.delete(next);
    next();
  }
}

export function fetchSourceCover(id: string, href: string, signal?: AbortSignal) {
  return new Promise<string>((resolve, reject) => {
    function cancelQueued() {
      coverQueue.delete(start);
      reject(new DOMException('已取消封面加载', 'AbortError'));
    }
    async function start() {
      signal?.removeEventListener('abort', cancelQueued);
      activeCovers++;
      try {
        resolve(await withRequest(signal, requestId => invoke<string>('fetch_source_cover', { id, href, requestId })));
      } catch (error) {
        reject(error);
      } finally {
        activeCovers--;
        drainCovers();
      }
    }
    if (signal?.aborted) return cancelQueued();
    signal?.addEventListener('abort', cancelQueued, { once: true });
    coverQueue.add(start);
    drainCovers();
  });
}

export const browseSource = (id: string, target: BrowseTarget, signal?: AbortSignal) =>
  withRequest(signal, requestId => invoke<SourcePage>('browse_source', {
    id, requestId, book: target.book ?? null, href: target.href ?? null, search: target.search ?? null, query: target.query ?? null,
  }));

export function downloadSource(book: BookDownload, sessionEpoch: number, requestSeq: number) {
  return withRequest(book.signal, async requestId => {
    const progress = new Channel<DownloadProgress>();
    progress.onmessage = value => { if (!book.signal.aborted) book.progress(value); };
    try {
      return await invoke<OpenTargetResponse>('download_source', {
        request: { id: book.id, ticket: book.ticket, more: book.more ?? [], replace: book.replace ?? null, refresh: !!book.refresh, partial: !!book.partial, requestId, sessionEpoch, requestSeq }, progress,
      });
    } finally {
      progress.onmessage = () => {};
    }
  }, true);
}

export type Rule = Record<string, string | number>;
export interface ImportPreview { name: string; status: 'supported' | 'needs_js' | 'unsupported'; reason: string; config: SourceConfig | null }
export interface SerialBook { key: string; title: string; source: string; count: number }
export const listSerialBooks = () => invoke<SerialBook[]>('list_serial_books');
export const previewLegado = (input: string, signal?: AbortSignal) =>
  withRequest(signal, requestId => invoke<ImportPreview[]>('preview_legado', { input, requestId }));
export const testSourceRule = (rule: Rule, base: string, input: string, stage: string, signal?: AbortSignal) =>
  withRequest(signal, requestId => invoke<string[]>('test_source_rule', { rule, base, input, stage, requestId }));

export interface SearchGroup { source: SourceConfig; titles: string[]; error?: string }
export async function searchSources(sources: SourceConfig[], query: string, signal: AbortSignal) {
  const queue = sources.filter(s => s.kind === 'opds' || s.rule);
  const results: SearchGroup[] = [];
  async function worker() {
    while (!signal.aborted) {
      const source = queue.shift();
      if (!source) return;
      try {
        const search = source.rule ? undefined : (await browseSource(source.id, {}, signal)).search;
        if (!source.rule && !search) throw new Error('未提供搜索');
        const page = await browseSource(source.id, { query, search: search ?? undefined }, signal);
        results.push({ source, titles: page.items.slice(0, 8).map(row => row.title) });
      } catch (err) {
        if (!signal.aborted) results.push({ source, titles: [], error: err instanceof Error ? err.message : String(err) });
      }
    }
  }
  await Promise.all(Array.from({ length: 4 }, worker));
  return results;
}
