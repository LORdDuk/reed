export {
  clearCoverCache as clearMobileCoverCache, getCachedCover as getCachedMobileCover,
  getCoverCacheEpoch, normalizeCoverKey, scheduleCoverFetch as scheduleMobileCoverFetch,
} from '../bookCovers';
import { normalizePathKey } from '../pathKey';
export { normalizePathKey } from '../pathKey';
import { readingStatus, selectContinueBook } from '../bookCatalog';
export { progressPercent } from '../bookCatalog';
import type {
  BootstrapPayload,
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

export function isManagedMobileCopy(item: LibraryBookItem, libraryRoot?: string): boolean {
  if (!libraryRoot || item.source !== 'workspace' || item.workspaceKind !== 'single-file') return false;
  const path = normalizePathKey(item.path);
  return path.slice(0, path.lastIndexOf('/')) === normalizePathKey(libraryRoot);
}

// This device-only override must never replace the reader's actual scroll or page position.
const FINISHED_KEY = 'reed.mobileFinished.v2';
const LEGACY_FINISHED_KEY = 'reed.mobileFinished.v1';

function pathSet(value: unknown): Set<string> {
  return new Set(Array.isArray(value)
    ? value.filter((path) => typeof path === 'string' && path).map(normalizePathKey)
    : []);
}

function readFinished() {
  try {
    const saved = localStorage.getItem(FINISHED_KEY);
    if (saved !== null) {
      const record = JSON.parse(saved);
      return { paths: pathSet(record?.paths), pending: pathSet(record?.pending) };
    }
    return {
      paths: new Set<string>(),
      pending: pathSet(JSON.parse(localStorage.getItem(LEGACY_FINISHED_KEY) ?? '[]')),
    };
  } catch {
    // An invalid preference should not prevent saving new marks.
    return { paths: new Set<string>(), pending: new Set<string>() };
  }
}

type KnownBooks = Pick<BootstrapPayload, 'workspaces' | 'recentFiles' | 'favoriteFiles' | 'unavailableTargets'>;

export function loadMobileFinished(catalog?: KnownBooks): ReadonlySet<string> {
  const { paths, pending } = readFinished();
  if (!catalog || !pending.size) return paths;
  // v1 folded every path. Recover only unique matches, including history.
  // Keep unseen paths pending for offline folders. Never guess between twins.
  const matches = new Map<string, string | null>();
  function consider(path: string) {
    const exact = normalizePathKey(path);
    const old = exact.toLowerCase();
    if (!pending.has(old)) return;
    matches.set(old, matches.has(old) && matches.get(old) !== exact ? null : exact);
  }
  function visit(nodes: WorkspaceNode[]) {
    for (const node of nodes) {
      if (node.isDir) visit(node.children);
      else consider(node.path);
    }
  }
  for (const ws of catalog.workspaces) {
    if (ws.kind === 'single-file') consider(ws.rootPath);
    else visit(ws.tree);
  }
  for (const entry of [...catalog.recentFiles, ...catalog.favoriteFiles]) consider(entry.path);
  for (const target of catalog.unavailableTargets ?? []) {
    if (target.kind === 'single-file') consider(target.path);
  }
  for (const [old, exact] of matches) {
    if (exact) paths.add(exact);
    pending.delete(old);
  }
  if (matches.size) saveMobileFinished(paths, pending);
  return paths;
}

export function saveMobileFinished(paths: ReadonlySet<string>, unresolved?: ReadonlySet<string>): boolean {
  try {
    const pending = new Set(unresolved ?? readFinished().pending);
    if (pending.size) {
      for (const path of paths) pending.delete(path.toLowerCase());
    }
    // Persist an empty record too, so undo cannot resurrect a v1 mark.
    localStorage.setItem(FINISHED_KEY, JSON.stringify({ paths: [...paths], pending: [...pending] }));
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
    shelfKeySet.has(normalizePathKey(path));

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

  const continueBook = selectContinueBook(shelfBooks, historyBooks);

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

  if (statusFilter !== 'all') list = list.filter((b) => readingStatus(b.progress) === statusFilter);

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
