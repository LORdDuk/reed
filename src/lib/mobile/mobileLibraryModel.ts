import { getBookCover } from '../api';
import type {
  BookCustomMeta,
  DocumentFormat,
  FavoriteEntry,
  LibraryBookItem,
  LibrarySortMode,
  LibraryStatusFilter,
  RecentEntry,
  WorkspaceNode,
  WorkspaceSnapshot,
} from '../types';

export type MobileLibraryBookEntry = LibraryBookItem & { inShelf?: boolean };

export interface MobileFolderEntry {
  path: string;
  name: string;
  fileCount: number;
  modifiedAt: number;
  items: LibraryBookItem[];
}

export interface MobileLibraryCatalogInput {
  workspaces: WorkspaceSnapshot[];
  recentFiles: RecentEntry[];
  favoriteFiles: FavoriteEntry[];
  readingProgress: Record<string, number>;
  bookTags?: Record<string, string[]>;
  bookMetadata?: Record<string, BookCustomMeta>;
}

export interface MobileLibraryCatalog {
  shelfBooks: LibraryBookItem[];
  historyBooks: MobileLibraryBookEntry[];
  favoriteBooks: MobileLibraryBookEntry[];
  folderEntries: MobileFolderEntry[];
  starterGuide: MobileLibraryBookEntry | null;
  continueBook: LibraryBookItem | null;
  isEmptyWelcome: boolean;
  availableFormats: DocumentFormat[];
  allTags: string[];
}

export interface MobileBookFilterOptions {
  searchQuery: string;
  statusFilter: LibraryStatusFilter;
  formatFilter: DocumentFormat | 'all';
  folderFilter: string;
  selectedTag: string | null;
  sortMode: LibrarySortMode;
}

export const FORMAT_FILTER_LABELS: Record<DocumentFormat, string> = {
  markdown: 'Markdown',
  pdf: 'PDF',
  epub: 'EPUB',
  mobi: 'MOBI',
  cbz: 'CBZ',
  docx: 'Word',
  xlsx: 'Excel',
  pptx: 'PPT',
  'plain-text': '纯文本',
  tabular: '表格',
  html: '网页',
};

export function formatFilterLabel(fmt: DocumentFormat): string {
  return FORMAT_FILTER_LABELS[fmt] ?? fmt;
}

export function normalizePathKey(p: string): string {
  return p.replace(/\\/g, '/').toLowerCase();
}

// This device-only override must never replace the reader's actual scroll or page position.
const FINISHED_KEY = 'reed.mobileFinished.v1';

export function loadMobileFinished(): ReadonlySet<string> {
  try {
    const paths: unknown = JSON.parse(localStorage.getItem(FINISHED_KEY) ?? '[]');
    if (Array.isArray(paths)) {
      return new Set(paths.filter((p) => typeof p === 'string' && p).map(normalizePathKey));
    }
  } catch {
    // A WebView may have storage disabled or a malformed preference.
  }
  return new Set();
}

export function saveMobileFinished(paths: ReadonlySet<string>): boolean {
  try {
    if (paths.size) localStorage.setItem(FINISHED_KEY, JSON.stringify([...paths]));
    else localStorage.removeItem(FINISHED_KEY);
    return true;
  } catch {
    return false;
  }
}

export function mobileShelfProgress(
  positions: Record<string, number>,
  finished: ReadonlySet<string>,
): Record<string, number> {
  if (!finished.size) return positions;
  const result = { ...positions };
  for (const path of finished) result[path] = 1;
  return result;
}

export function isBundledGuidePath(p: string): boolean {
  return normalizePathKey(p).endsWith('/samples/welcome.md');
}

export function stripExtension(fileName: string): string {
  const idx = fileName.lastIndexOf('.');
  return idx > 0 ? fileName.slice(0, idx) : fileName;
}

export function progressPercent(value: number | null | undefined): number {
  const safe = typeof value === 'number' && Number.isFinite(value) ? value : 0;
  // Do not label an unfinished book as complete just because its percentage rounds up.
  return safe >= 1 ? 100 : safe <= 0 ? 0 : Math.max(1, Math.min(99, Math.round(safe * 100)));
}

export function formatLastOpened(raw?: number | null): string {
  if (!raw || raw <= 0) return '';
  const ms = raw > 1e12 ? raw : raw * 1000;
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return '';
  const now = new Date();
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const startOfDay = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const diffDays = Math.round((startOfToday - startOfDay) / 86_400_000);
  const pad = (n: number) => String(n).padStart(2, '0');
  if (diffDays === 0) return `今天 ${pad(d.getHours())}:${pad(d.getMinutes())}`;
  if (diffDays === 1) return '昨天';
  if (d.getFullYear() === now.getFullYear()) return `${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

export function classifyRecentTimeGroup(
  raw?: number | null,
  nowMs = Date.now(),
): 'today' | 'yesterday' | 'earlier' {
  if (!raw || raw <= 0) return 'earlier';
  const ms = raw > 1e12 ? raw : raw * 1000;
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return 'earlier';
  const now = new Date(nowMs);
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const startOfDay = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const diffDays = Math.round((startOfToday - startOfDay) / 86_400_000);
  if (diffDays <= 0) return 'today';
  if (diffDays === 1) return 'yesterday';
  return 'earlier';
}

export function inferFormat(fileName: string): DocumentFormat | null {
  const dot = fileName.lastIndexOf('.');
  if (dot < 0) return null;
  const ext = fileName.slice(dot + 1).toLowerCase();
  if (['md', 'markdown', 'mdown', 'mkd', 'mdx'].includes(ext)) return 'markdown';
  if (['txt', 'log'].includes(ext)) return 'plain-text';
  if (['csv', 'tsv'].includes(ext)) return 'tabular';
  if (['html', 'htm'].includes(ext)) return 'html';
  if (ext === 'docx') return 'docx';
  if (ext === 'xlsx') return 'xlsx';
  if (ext === 'pptx') return 'pptx';
  if (ext === 'epub') return 'epub';
  if (['mobi', 'azw3'].includes(ext)) return 'mobi';
  if (ext === 'pdf') return 'pdf';
  if (ext === 'cbz') return 'cbz';
  return null;
}

function lookupRecord<T>(map: Record<string, T> | undefined, path: string): T | undefined {
  if (!map) return undefined;
  const norm = normalizePathKey(path);
  if (Object.prototype.hasOwnProperty.call(map, norm)) return map[norm];
  if (Object.prototype.hasOwnProperty.call(map, path)) return map[path];
  return undefined;
}

function flattenWorkspaceFiles(
  nodes: WorkspaceNode[],
  ws: WorkspaceSnapshot,
  readingProgress: Record<string, number>,
  parentRel = '',
): LibraryBookItem[] {
  const out: LibraryBookItem[] = [];
  for (const node of nodes) {
    if (node.isDir) {
      const nextRel = parentRel ? `${parentRel}/${node.name}` : node.name;
      out.push(...flattenWorkspaceFiles(node.children, ws, readingProgress, nextRel));
    } else {
      out.push({
        path: node.path,
        title: stripExtension(node.name),
        fileName: node.name,
        format: node.format ?? inferFormat(node.name),
        progress: lookupRecord(readingProgress, node.path) ?? 0,
        isFavorite: false,
        subtitle: parentRel ? `${ws.displayName} / ${parentRel}` : ws.displayName,
        modifiedAt: node.modifiedAt ?? null,
        workspaceKind: ws.kind,
        workspaceRoot: ws.rootPath,
        source: 'workspace',
      });
    }
  }
  return out;
}

export function deriveMobileLibraryCatalog(input: MobileLibraryCatalogInput): MobileLibraryCatalog {
  const {
    workspaces,
    recentFiles,
    favoriteFiles,
    readingProgress,
    bookTags = {},
    bookMetadata = {},
  } = input;

  const favoriteKeySet = new Set(favoriteFiles.map((f) => normalizePathKey(f.path)));
  const recentByKey = new Map<string, RecentEntry>();
  for (const r of recentFiles) {
    const key = normalizePathKey(r.path);
    const existing = recentByKey.get(key);
    if (!existing || r.lastOpenedAt > existing.lastOpenedAt) {
      recentByKey.set(key, r);
    }
  }

  const mountedFolderRoots = workspaces
    .filter((ws) => ws.kind === 'folder')
    .map((ws) => normalizePathKey(ws.rootPath).replace(/\/+$/, ''))
    .filter((root) => root.length > 0);

  const isCoveredByMountedFolder = (path: string): boolean => {
    const key = normalizePathKey(path);
    return mountedFolderRoots.some((root) => key === root || key.startsWith(`${root}/`));
  };

  const shelfMap = new Map<string, LibraryBookItem>();
  const folderEntries: MobileFolderEntry[] = [];

  for (const ws of workspaces) {
    if (ws.kind === 'single-file') {
      const firstNode = ws.tree[0];
      const fileName =
        firstNode?.name || ws.displayName || ws.rootPath.split(/[\\/]/).pop() || ws.rootPath;
      const key = normalizePathKey(ws.rootPath);
      if (!shelfMap.has(key)) {
        const recent = recentByKey.get(key);
        const meta = lookupRecord(bookMetadata, ws.rootPath);
        const isGuide = isBundledGuidePath(ws.rootPath);
        shelfMap.set(key, {
          path: ws.rootPath,
          title:
            meta?.title?.trim() ||
            recent?.title?.trim() ||
            (isGuide ? '留白 · Reed 使用指南' : stripExtension(fileName)),
          fileName,
          format: firstNode?.format ?? inferFormat(fileName),
          progress: lookupRecord(readingProgress, ws.rootPath) ?? 0,
          isFavorite: favoriteKeySet.has(key),
          tags: lookupRecord(bookTags, ws.rootPath) ?? [],
          subtitle: isGuide ? '使用指南' : '独立导入',
          author: meta?.author,
          description: meta?.description,
          lastOpenedAt: recent?.lastOpenedAt,
          modifiedAt: firstNode?.modifiedAt ?? null,
          workspaceKind: ws.kind,
          workspaceRoot: ws.rootPath,
          source: 'workspace',
        });
      }
    } else {
      let latest = 0;
      const wsFiles = flattenWorkspaceFiles(ws.tree, ws, readingProgress).map((item) => {
        const key = normalizePathKey(item.path);
        const recent = recentByKey.get(key);
        const meta = lookupRecord(bookMetadata, item.path);
        const ts = recent?.lastOpenedAt ?? item.modifiedAt ?? 0;
        if (ts > latest) latest = ts;
        const enriched: LibraryBookItem = {
          ...item,
          title: meta?.title?.trim() || recent?.title?.trim() || item.title,
          lastOpenedAt: recent?.lastOpenedAt,
          isFavorite: favoriteKeySet.has(key),
          tags: lookupRecord(bookTags, item.path) ?? [],
          author: meta?.author ?? item.author,
          description: meta?.description ?? item.description,
        };
        if (!shelfMap.has(key)) {
          shelfMap.set(key, enriched);
        }
        return enriched;
      });
      folderEntries.push({
        path: ws.rootPath,
        name: ws.displayName,
        fileCount: wsFiles.length,
        modifiedAt: latest,
        items: wsFiles,
      });
    }
  }

  const shelfBooks = Array.from(shelfMap.values());
  const shelfKeySet = new Set(shelfBooks.map((b) => normalizePathKey(b.path)));
  const isInShelfPath = (path: string) =>
    shelfKeySet.has(normalizePathKey(path)) || isCoveredByMountedFolder(path);

  const historyBooks: MobileLibraryBookEntry[] = [];
  for (const r of recentByKey.values()) {
    const key = normalizePathKey(r.path);
    const isGuide = isBundledGuidePath(r.path);
    const meta = lookupRecord(bookMetadata, r.path);
    historyBooks.push({
      path: r.path,
      title:
        meta?.title?.trim() ||
        r.title?.trim() ||
        (isGuide ? '留白 · Reed 使用指南' : stripExtension(r.fileName)),
      fileName: r.fileName,
      format: inferFormat(r.fileName),
      progress: lookupRecord(readingProgress, r.path) ?? 0,
      isFavorite: favoriteKeySet.has(key),
      tags: lookupRecord(bookTags, r.path) ?? [],
      author: meta?.author,
      description: meta?.description,
      subtitle: isGuide
        ? '使用指南'
        : r.workspaceRoot
          ? r.workspaceRoot.split(/[\\/]/).pop() || r.workspaceRoot
          : '最近阅读',
      lastOpenedAt: r.lastOpenedAt,
      workspaceKind: r.workspaceKind ?? null,
      workspaceRoot: r.workspaceRoot ?? null,
      source: 'recent',
      inShelf: isInShelfPath(r.path),
    });
  }
  historyBooks.sort((a, b) => (b.lastOpenedAt ?? 0) - (a.lastOpenedAt ?? 0));

  const favMap = new Map<string, MobileLibraryBookEntry>();
  for (const book of shelfBooks) {
    if (!book.isFavorite) continue;
    const key = normalizePathKey(book.path);
    favMap.set(key, { ...book, isFavorite: true, inShelf: true });
  }
  for (const fav of favoriteFiles) {
    const key = normalizePathKey(fav.path);
    const existing = favMap.get(key);
    const meta = lookupRecord(bookMetadata, fav.path);
    if (existing) {
      existing.isFavorite = true;
      if (meta?.title?.trim()) {
        existing.title = meta.title.trim();
      } else if (fav.title?.trim() && existing.title === stripExtension(existing.fileName)) {
        existing.title = fav.title.trim();
      }
      if (meta?.author) existing.author = meta.author;
      if (meta?.description) existing.description = meta.description;
    } else {
      favMap.set(key, {
        path: fav.path,
        title: meta?.title?.trim() || fav.title?.trim() || stripExtension(fav.fileName),
        fileName: fav.fileName,
        format: inferFormat(fav.fileName),
        progress: lookupRecord(readingProgress, fav.path) ?? 0,
        isFavorite: true,
        tags: lookupRecord(bookTags, fav.path) ?? [],
        author: meta?.author,
        description: meta?.description,
        subtitle: fav.workspaceRoot
          ? fav.workspaceRoot.split(/[\\/]/).pop() || fav.workspaceRoot
          : '已收藏',
        lastOpenedAt: recentByKey.get(key)?.lastOpenedAt,
        workspaceKind: fav.workspaceKind ?? null,
        workspaceRoot: fav.workspaceRoot ?? null,
        source: 'favorite',
        inShelf: isInShelfPath(fav.path),
      });
    }
  }
  const favoriteBooks = Array.from(favMap.values());

  const starterGuide =
    [...historyBooks, ...favoriteBooks, ...shelfBooks].find((b) => isBundledGuidePath(b.path)) ??
    null;

  const nonGuideShelfBooks = shelfBooks.filter((b) => !isBundledGuidePath(b.path));
  const shelfIsEmpty = nonGuideShelfBooks.length === 0 && folderEntries.length === 0;
  const hasNonGuideHistory = historyBooks.some((b) => !isBundledGuidePath(b.path));
  const isEmptyWelcome = shelfIsEmpty && !hasNonGuideHistory && favoriteBooks.length === 0;

  let continueBook: LibraryBookItem | null = null;
  const sortedShelf = [...shelfBooks].sort(
    (a, b) => (b.lastOpenedAt ?? b.modifiedAt ?? 0) - (a.lastOpenedAt ?? a.modifiedAt ?? 0),
  );
  for (const book of sortedShelf) {
    const p = book.progress || 0;
    if (p > 0 && p < 1) {
      continueBook = book;
      break;
    }
  }
  if (!continueBook) {
    for (const book of historyBooks) {
      const p = book.progress || 0;
      if (p > 0 && p < 1) {
        continueBook = book;
        break;
      }
    }
  }
  if (!continueBook) {
    continueBook = historyBooks.find((b) => (b.progress || 0) < 1) ?? null;
  }

  const fmtSet = new Set<DocumentFormat>();
  const tagSet = new Set<string>();
  for (const b of [...shelfBooks, ...favoriteBooks, ...historyBooks]) {
    if (b.format) fmtSet.add(b.format);
    for (const tag of b.tags ?? []) {
      if (tag.trim()) tagSet.add(tag.trim());
    }
  }

  return {
    shelfBooks,
    historyBooks,
    favoriteBooks,
    folderEntries,
    starterGuide,
    continueBook,
    isEmptyWelcome,
    availableFormats: Array.from(fmtSet).sort(),
    allTags: Array.from(tagSet).sort((a, b) => a.localeCompare(b, 'zh-CN')),
  };
}

export function filterAndSortMobileBooks<T extends MobileLibraryBookEntry>(
  pool: T[],
  options: MobileBookFilterOptions,
): T[] {
  const { searchQuery, statusFilter, formatFilter, folderFilter, selectedTag, sortMode } = options;
  let list = pool;

  if (statusFilter === 'unread') {
    list = list.filter((b) => (b.progress ?? 0) <= 0);
  } else if (statusFilter === 'reading') {
    list = list.filter((b) => (b.progress ?? 0) > 0 && (b.progress ?? 0) < 1);
  } else if (statusFilter === 'finished') {
    list = list.filter((b) => (b.progress ?? 0) >= 1);
  }

  if (formatFilter !== 'all') {
    list = list.filter((b) => b.format === formatFilter);
  }

  if (folderFilter === '__standalone__') {
    list = list.filter((b) => b.workspaceKind === 'single-file');
  } else if (folderFilter !== 'all') {
    const normRoot = normalizePathKey(folderFilter);
    list = list.filter(
      (b) => b.workspaceRoot && normalizePathKey(b.workspaceRoot) === normRoot,
    );
  }

  if (selectedTag) {
    list = list.filter((b) => (b.tags ?? []).includes(selectedTag));
  }

  const q = searchQuery.trim().toLowerCase();
  if (q) {
    list = list.filter(
      (b) =>
        b.title.toLowerCase().includes(q) ||
        b.fileName.toLowerCase().includes(q) ||
        (b.author ?? '').toLowerCase().includes(q) ||
        (b.subtitle ?? '').toLowerCase().includes(q) ||
        (b.tags ?? []).some((t) => t.toLowerCase().includes(q)),
    );
  }

  const sorted = [...list];
  sorted.sort((a, b) => {
    if (sortMode === 'name-asc') return a.title.localeCompare(b.title, 'zh-CN');
    if (sortMode === 'name-desc') return b.title.localeCompare(a.title, 'zh-CN');
    if (sortMode === 'progress-desc') {
      const diff = (b.progress ?? 0) - (a.progress ?? 0);
      if (diff !== 0) return diff;
      return a.title.localeCompare(b.title, 'zh-CN');
    }
    if (sortMode === 'format-asc') {
      const fmtA = a.format ?? 'zzz';
      const fmtB = b.format ?? 'zzz';
      const diff = fmtA.localeCompare(fmtB);
      if (diff !== 0) return diff;
      return a.title.localeCompare(b.title, 'zh-CN');
    }
    const timeDiff = (b.lastOpenedAt ?? b.modifiedAt ?? 0) - (a.lastOpenedAt ?? a.modifiedAt ?? 0);
    if (timeDiff !== 0) return timeDiff;
    return a.title.localeCompare(b.title, 'zh-CN');
  });

  return sorted;
}

// Bounded LRU cover cache + concurrency-capped queue
const MAX_COVER_CACHE_ENTRIES = 100;
const MAX_COVER_CONCURRENCY = 4;
const coverCache = new Map<string, string | null>();
const inFlightCovers = new Map<string, Promise<string | null>>();
const inFlightTasks = new Map<string, QueuedCoverTask>();
let coverCacheEpoch = 0;
let activeCoverFetches = 0;

interface QueuedCoverTask {
  key: string;
  inFlightKey: string;
  path: string;
  epoch: number;
  subscribers: Set<() => boolean>;
  resolve: (url: string | null) => void;
  reject: (err: unknown) => void;
  fetcher: (path: string) => Promise<{ dataUrl: string | null } | null | undefined>;
}

const pendingCoverQueue: QueuedCoverTask[] = [];

export function normalizeCoverKey(path: string, modifiedAt?: number | null): string {
  return `${normalizePathKey(path)}|${modifiedAt ?? ''}`;
}

export function getCachedMobileCover(key: string): string | null | undefined {
  if (!coverCache.has(key)) return undefined;
  const val = coverCache.get(key) ?? null;
  coverCache.delete(key);
  coverCache.set(key, val);
  return val;
}

function setCachedMobileCover(key: string, value: string | null) {
  if (coverCache.has(key)) {
    coverCache.delete(key);
  }
  coverCache.set(key, value);
  while (coverCache.size > MAX_COVER_CACHE_ENTRIES) {
    const oldest = coverCache.keys().next().value;
    if (oldest === undefined) break;
    coverCache.delete(oldest);
  }
}

function pumpCoverQueue() {
  while (activeCoverFetches < MAX_COVER_CONCURRENCY && pendingCoverQueue.length > 0) {
    const task = pendingCoverQueue.shift()!;
    const allCancelled = Array.from(task.subscribers).every((fn) => fn());
    if (task.epoch !== coverCacheEpoch || allCancelled) {
      inFlightCovers.delete(task.inFlightKey);
      inFlightTasks.delete(task.inFlightKey);
      task.resolve(null);
      continue;
    }
    activeCoverFetches += 1;
    void task
      .fetcher(task.path)
      .then((resp) => {
        const resolved = resp?.dataUrl ?? null;
        if (task.epoch === coverCacheEpoch) {
          setCachedMobileCover(task.key, resolved);
        }
        task.resolve(resolved);
      })
      .catch((err) => {
        task.reject(err);
      })
      .finally(() => {
        activeCoverFetches -= 1;
        if (task.epoch === coverCacheEpoch) {
          inFlightCovers.delete(task.inFlightKey);
          inFlightTasks.delete(task.inFlightKey);
        }
        pumpCoverQueue();
      });
  }
}

export function scheduleMobileCoverFetch(
  key: string,
  path: string,
  isCancelled: () => boolean,
  fetcher: QueuedCoverTask['fetcher'] = getBookCover,
): Promise<string | null> {
  const epoch = coverCacheEpoch;
  const inFlightKey = `${epoch}|${key}`;
  const existing = inFlightCovers.get(inFlightKey);
  const existingTask = inFlightTasks.get(inFlightKey);
  if (existing && existingTask) {
    existingTask.subscribers.add(isCancelled);
    return existing;
  }
  let task!: QueuedCoverTask;
  const promise = new Promise<string | null>((resolve, reject) => {
    task = {
      key,
      inFlightKey,
      path,
      epoch,
      subscribers: new Set([isCancelled]),
      resolve,
      reject,
      fetcher,
    };
    pendingCoverQueue.push(task);
  });
  inFlightCovers.set(inFlightKey, promise);
  inFlightTasks.set(inFlightKey, task);
  pumpCoverQueue();
  return promise;
}

export function clearMobileCoverCache() {
  coverCacheEpoch += 1;
  coverCache.clear();
  inFlightCovers.clear();
  while (pendingCoverQueue.length > 0) {
    pendingCoverQueue.shift()!.resolve(null);
  }
}

export function getCoverCacheEpoch(): number {
  return coverCacheEpoch;
}
