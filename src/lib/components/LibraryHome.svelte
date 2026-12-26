<script module lang="ts">
  const MAX_COVER_CACHE_ENTRIES = 100;
  const MAX_COVER_CONCURRENCY = 4;
  const coverCache = new Map<string, string | null>();
  const inFlightCovers = new Map<string, Promise<string | null>>();
  let coverCacheEpoch = 0;
  let activeCoverFetches = 0;

  interface QueuedCoverTask {
    key: string;
    inFlightKey: string;
    path: string;
    epoch: number;
    isCancelled: () => boolean;
    resolve: (url: string | null) => void;
    reject: (err: unknown) => void;
    fetcher: (path: string) => Promise<{ dataUrl: string | null } | null | undefined>;
  }

  const pendingCoverQueue: QueuedCoverTask[] = [];

  function normalizeCoverKey(path: string, modifiedAt?: number | null): string {
    return `${path.replace(/\\/g, '/').toLowerCase()}|${modifiedAt ?? ''}`;
  }

  function setCoverCacheEntry(key: string, value: string | null) {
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

  function getCoverCacheEntry(key: string): string | null | undefined {
    if (!coverCache.has(key)) return undefined;
    const val = coverCache.get(key) ?? null;
    coverCache.delete(key);
    coverCache.set(key, val);
    return val;
  }

  function pumpCoverQueue() {
    while (activeCoverFetches < MAX_COVER_CONCURRENCY && pendingCoverQueue.length > 0) {
      const task = pendingCoverQueue.shift()!;
      if (task.epoch !== coverCacheEpoch || task.isCancelled()) {
        inFlightCovers.delete(task.inFlightKey);
        task.resolve(null);
        continue;
      }
      activeCoverFetches += 1;
      void task
        .fetcher(task.path)
        .then((resp) => {
          const resolved = resp?.dataUrl ?? null;
          if (task.epoch === coverCacheEpoch) {
            setCoverCacheEntry(task.key, resolved);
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
          }
          pumpCoverQueue();
        });
    }
  }

  function scheduleCoverFetch(
    key: string,
    path: string,
    fetcher: QueuedCoverTask['fetcher'],
    isCancelled: () => boolean,
  ): Promise<string | null> {
    const epoch = coverCacheEpoch;
    const inFlightKey = `${epoch}|${key}`;
    const existing = inFlightCovers.get(inFlightKey);
    if (existing) {
      return existing;
    }
    const promise = new Promise<string | null>((resolve, reject) => {
      pendingCoverQueue.push({
        key,
        inFlightKey,
        path,
        epoch,
        isCancelled,
        resolve,
        reject,
        fetcher,
      });
    });
    inFlightCovers.set(inFlightKey, promise);
    pumpCoverQueue();
    return promise;
  }

  export function clearBookCoverCache() {
    coverCacheEpoch += 1;
    coverCache.clear();
    inFlightCovers.clear();
    while (pendingCoverQueue.length > 0) {
      const task = pendingCoverQueue.shift()!;
      task.resolve(null);
    }
  }
</script>

<script lang="ts">
  import { untrack } from 'svelte';
  import { getBookCover } from '../api';
  import { getFormatBadge } from '../formats';
  import {
    computeReadingStreak,
    formatReadingDuration,
    getTodayReadingSeconds,
  } from '../readingStats';
  import BookCoverCard from './BookCoverCard.svelte';
  import OpenMenu from './OpenMenu.svelte';
  import type {
    DocumentFormat,
    FavoriteEntry,
    LibraryBookItem,
    LibraryFilterTab,
    LibrarySortMode,
    LibraryStatusFilter,
    LibraryViewMode,
    ReadingStats,
    RecentEntry,
    WorkspaceNode,
    BookCustomMeta,
    WorkspaceSnapshot,
  } from '../types';

  type LibraryBookEntry = LibraryBookItem & { inShelf?: boolean };

  interface Props {
    workspaces: WorkspaceSnapshot[];
    recentFiles: RecentEntry[];
    favoriteFiles: FavoriteEntry[];
    readingProgress: Record<string, number>;
    bookTags?: Record<string, string[]>;
    bookMetadata?: Record<string, BookCustomMeta>;
    readingStats?: ReadingStats | null;
    samplesAvailable: boolean;
    updateAvailableVersion?: string | null;
    busyLabel?: string | null;
    hasActiveWindowMode?: boolean;
    disabled?: boolean;
    isMaximized?: boolean;
    mobileMode?: boolean;
    forcedTab?: 'all' | 'recent';
    selectedFolderPath?: string | null;
    onSelectFolderPath?: (path: string | null) => void;
    onBookActionSheet?: (item: LibraryBookItem, inRecent: boolean) => void;
    onOpenFile: () => void;
    onOpenFolder: () => void;
    onImportFiles?: () => void;
    onImportFolder?: () => void;
    onOpenSamples: () => void;
    onOpenBook: (item: LibraryBookItem) => void;
    onToggleFavorite: (item: LibraryBookItem) => void;
    onAddToShelf?: (path: string) => void;
    onBookContextMenu?: (
      event: MouseEvent,
      item: LibraryBookItem,
      inRecent: boolean,
      activeTab?: LibraryFilterTab,
    ) => void;
    onFolderContextMenu?: (event: MouseEvent, folder: { path: string; name: string }) => void;
    onBackgroundContextMenu?: (
      event: MouseEvent,
      ctx: {
        viewMode: LibraryViewMode;
        toggleViewMode: () => void;
        isWelcomeScreen: boolean;
        activeTab: LibraryFilterTab;
      },
    ) => void;
    onRemoveRecent?: (path: string) => void;
    onBatchUpdateTags?: (paths: string[], addTags: string[], removeTags: string[]) => void;
    onBatchRemoveShelfItems?: (paths: string[]) => void;
    onBatchRemoveRecent?: (paths: string[]) => void;
    onPruneMissingRecent?: () => void;
    onClearRecent?: () => void;
    onRevealInExplorer?: (path: string) => void;
    onOpenWorkspaceSearch: () => void;
    onOpenGlobalAnnotations?: () => void;
    onOpenReadingStats?: () => void;
    onOpenAppSettings: () => void;
    onResetWindowMode?: () => void;
    onMinimize: () => void;
    onToggleMaximize: () => void;
    onCloseWindow: () => void;
  }

  let {
    workspaces,
    recentFiles,
    favoriteFiles,
    readingProgress,
    bookTags = {},
    bookMetadata = {},
    readingStats = null,
    samplesAvailable,
    updateAvailableVersion = null,
    busyLabel = null,
    hasActiveWindowMode = false,
    disabled = false,
    isMaximized = false,
    mobileMode = false,
    forcedTab,
    selectedFolderPath = null,
    onSelectFolderPath,
    onBookActionSheet,
    onOpenFile,
    onOpenFolder,
    onImportFiles,
    onImportFolder,
    onOpenSamples,
    onOpenBook,
    onToggleFavorite,
    onAddToShelf,
    onBookContextMenu,
    onFolderContextMenu,
    onBackgroundContextMenu,
    onRemoveRecent,
    onBatchUpdateTags,
    onBatchRemoveShelfItems,
    onBatchRemoveRecent,
    onPruneMissingRecent,
    onClearRecent,
    onOpenWorkspaceSearch,
    onOpenGlobalAnnotations,
    onOpenReadingStats,
    onOpenAppSettings,
    onResetWindowMode,
    onMinimize,
    onToggleMaximize,
    onCloseWindow,
  }: Props = $props();

  const VIEW_MODE_STORAGE_KEY = 'reed:library-view-mode';
  const SORT_MODE_STORAGE_KEY = 'reed:library-sort-mode';

  const SORT_OPTIONS: Array<{ id: LibrarySortMode; label: string }> = [
    { id: 'recent-desc', label: '最近阅读' },
    { id: 'name-asc', label: '名称 A-Z' },
    { id: 'name-desc', label: '名称 Z-A' },
    { id: 'progress-desc', label: '阅读进度' },
    { id: 'format-asc', label: '文档格式' },
  ];

  function loadInitialViewMode(): LibraryViewMode {
    try {
      const saved = window.localStorage.getItem(VIEW_MODE_STORAGE_KEY);
      if (saved === 'grid' || saved === 'list') return saved;
    } catch {
      // Ignore storage access errors
    }
    return 'grid';
  }

  function loadInitialSortMode(): LibrarySortMode {
    try {
      const saved = window.localStorage.getItem(SORT_MODE_STORAGE_KEY);
      if (
        saved === 'recent-desc' ||
        saved === 'name-asc' ||
        saved === 'name-desc' ||
        saved === 'progress-desc' ||
        saved === 'format-asc'
      ) {
        return saved;
      }
    } catch {
      // Ignore storage access errors
    }
    return 'recent-desc';
  }

  let searchQuery = $state('');
  let filterTab = $state<LibraryFilterTab>('all');

  $effect(() => {
    if (!mobileMode || !forcedTab) return;
    if (forcedTab === 'recent') {
      filterTab = 'recent';
    } else if (filterTab === 'recent') {
      filterTab = 'all';
    }
  });
  let statusFilter = $state<LibraryStatusFilter>('all');
  let selectedTag = $state<string | null>(null);
  let formatFilter = $state<DocumentFormat | 'all'>('all');
  let folderFilter = $state<string>('all');
  let viewMode = $state<LibraryViewMode>(loadInitialViewMode());
  let sortMode = $state<LibrarySortMode>(loadInitialSortMode());
  let openMenuOpen = $state(false);
  let sortMenuOpen = $state(false);
  let continueBarCollapsed = $state(false);
  let openMenuWrap = $state<HTMLDivElement | null>(null);
  let sortMenuWrap = $state<HTMLDivElement | null>(null);
  let searchInputEl = $state<HTMLInputElement | null>(null);
  let selectionMode = $state(false);
  let selectedKeys = $state<Set<string>>(new Set());
  let batchTagOpen = $state(false);
  let batchAddTagsInput = $state('');
  let batchRemoveTags = $state<Set<string>>(new Set());

  // Local reactive cover map synced with bounded module LRU cache
  let covers = $state<Record<string, string | null>>({});

  function toggleViewMode() {
    const next: LibraryViewMode = viewMode === 'grid' ? 'list' : 'grid';
    viewMode = next;
    try {
      window.localStorage.setItem(VIEW_MODE_STORAGE_KEY, next);
    } catch {
      // Ignore storage access errors
    }
  }

  function normalizePathKey(p: string): string {
    return p.replace(/\\/g, '/').toLowerCase();
  }

  function isBundledGuidePath(p: string): boolean {
    return normalizePathKey(p).endsWith('/samples/welcome.md');
  }

  function lookupProgress(p: string): number {
    const norm = normalizePathKey(p);
    if (Object.prototype.hasOwnProperty.call(readingProgress, norm)) {
      return readingProgress[norm] ?? 0;
    }
    if (Object.prototype.hasOwnProperty.call(readingProgress, p)) {
      return readingProgress[p] ?? 0;
    }
    return 0;
  }

  function lookupTags(p: string): string[] {
    const norm = normalizePathKey(p);
    if (Object.prototype.hasOwnProperty.call(bookTags, norm)) {
      return bookTags[norm] ?? [];
    }
    if (Object.prototype.hasOwnProperty.call(bookTags, p)) {
      return bookTags[p] ?? [];
    }
    return [];
  }

  function lookupMetadata(p: string): BookCustomMeta | null {
    const norm = normalizePathKey(p);
    if (Object.prototype.hasOwnProperty.call(bookMetadata, norm)) {
      return bookMetadata[norm] ?? null;
    }
    if (Object.prototype.hasOwnProperty.call(bookMetadata, p)) {
      return bookMetadata[p] ?? null;
    }
    return null;
  }

  function toggleSelectBook(path: string) {
    const key = normalizePathKey(path);
    const next = new Set(selectedKeys);
    if (next.has(key)) {
      next.delete(key);
    } else {
      next.add(key);
    }
    selectedKeys = next;
  }

  function selectAllVisible() {
    selectedKeys = new Set(visibleBooks.map((b) => normalizePathKey(b.path)));
  }

  function clearSelection() {
    selectedKeys = new Set();
    batchTagOpen = false;
    batchAddTagsInput = '';
    batchRemoveTags = new Set();
  }

  function toggleSelectionMode() {
    selectionMode = !selectionMode;
    if (!selectionMode) {
      clearSelection();
    }
  }

  function toggleBatchRemoveTag(tag: string) {
    const next = new Set(batchRemoveTags);
    if (next.has(tag)) {
      next.delete(tag);
    } else {
      next.add(tag);
    }
    batchRemoveTags = next;
  }

  function applyBatchTags() {
    const addTags = Array.from(
      new Set(
        batchAddTagsInput
          .split(/[\s,，]+/)
          .map((tag) => tag.trim())
          .filter(Boolean),
      ),
    );
    onBatchUpdateTags?.(selectedAnyPaths, addTags, [...batchRemoveTags]);
    batchTagOpen = false;
    batchAddTagsInput = '';
    batchRemoveTags = new Set();
  }

  const FORMAT_FILTER_LABELS: Record<DocumentFormat, string> = {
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

  function formatFilterLabel(fmt: DocumentFormat): string {
    return FORMAT_FILTER_LABELS[fmt] ?? fmt;
  }

  function stripExtension(fileName: string): string {
    const idx = fileName.lastIndexOf('.');
    return idx > 0 ? fileName.slice(0, idx) : fileName;
  }

  function progressPercent(value: number | null | undefined): number {
    const safe = typeof value === 'number' && Number.isFinite(value) ? value : 0;
    return Math.round(Math.min(1, Math.max(0, safe)) * 100);
  }

  function formatLastOpened(raw?: number | null): string {
    if (!raw || raw <= 0) return '';
    // Rust stores unix seconds; handle milliseconds gracefully if ever passed.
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

  function inferFormat(fileName: string): DocumentFormat | null {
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

  function flattenWorkspaceFiles(
    nodes: WorkspaceNode[],
    ws: WorkspaceSnapshot,
    parentRel = '',
  ): Array<LibraryBookItem & { folderRel: string }> {
    const out: Array<LibraryBookItem & { folderRel: string }> = [];
    for (const node of nodes) {
      if (node.isDir) {
        const nextRel = parentRel ? `${parentRel}/${node.name}` : node.name;
        out.push(...flattenWorkspaceFiles(node.children, ws, nextRel));
      } else {
        out.push({
          path: node.path,
          title: stripExtension(node.name),
          fileName: node.name,
          format: node.format ?? inferFormat(node.name),
          progress: lookupProgress(node.path),
          isFavorite: false,
          subtitle: parentRel ? `${ws.displayName} / ${parentRel}` : ws.displayName,
          modifiedAt: node.modifiedAt ?? null,
          workspaceKind: ws.kind,
          workspaceRoot: ws.rootPath,
          folderRel: parentRel,
          source: 'workspace',
        });
      }
    }
    return out;
  }

  const favoriteKeySet = $derived(new Set(favoriteFiles.map((f) => normalizePathKey(f.path))));

  const recentByKey = $derived.by(() => {
    const map = new Map<string, RecentEntry>();
    for (const r of recentFiles) {
      map.set(normalizePathKey(r.path), r);
    }
    return map;
  });

  const mountedFolderRoots = $derived.by(() =>
    workspaces
      .filter((ws) => ws.kind === 'folder')
      .map((ws) => normalizePathKey(ws.rootPath).replace(/\/+$/, ''))
      .filter((root) => root.length > 0),
  );

  function isCoveredByMountedFolder(path: string): boolean {
    const key = normalizePathKey(path);
    return mountedFolderRoots.some((root) => key === root || key.startsWith(`${root}/`));
  }

  // Shelf books come ONLY from imported workspaces (folder trees + single files).
  // Recent/favorite records annotate status but never inject unimported items.
  const shelfBooks = $derived.by(() => {
    const map = new Map<string, LibraryBookItem>();

    for (const ws of workspaces) {
      if (ws.kind === 'single-file') {
        const firstNode = ws.tree[0];
        const fileName =
          firstNode?.name || ws.displayName || ws.rootPath.split(/[\\/]/).pop() || ws.rootPath;
        const key = normalizePathKey(ws.rootPath);
        if (!map.has(key)) {
          const recent = recentByKey.get(key);
          const meta = lookupMetadata(ws.rootPath);
          const isGuide = isBundledGuidePath(ws.rootPath);
          map.set(key, {
            path: ws.rootPath,
            title:
              meta?.title?.trim() ||
              recent?.title?.trim() ||
              (isGuide ? '留白 · Reed 使用指南' : stripExtension(fileName)),
            fileName,
            format: firstNode?.format ?? inferFormat(fileName),
            progress: lookupProgress(ws.rootPath),
            isFavorite: favoriteKeySet.has(key),
            tags: lookupTags(ws.rootPath),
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
        for (const item of flattenWorkspaceFiles(ws.tree, ws)) {
          const key = normalizePathKey(item.path);
          if (!map.has(key)) {
            const recent = recentByKey.get(key);
            const meta = lookupMetadata(item.path);
            map.set(key, {
              ...item,
              title: meta?.title?.trim() || recent?.title?.trim() || item.title,
              lastOpenedAt: recent?.lastOpenedAt,
              isFavorite: favoriteKeySet.has(key),
              tags: lookupTags(item.path),
              author: meta?.author ?? item.author,
              description: meta?.description ?? item.description,
            });
          }
        }
      }
    }

    return Array.from(map.values());
  });

  const shelfKeySet = $derived(new Set(shelfBooks.map((b) => normalizePathKey(b.path))));

  function isInShelfPath(path: string): boolean {
    return shelfKeySet.has(normalizePathKey(path)) || isCoveredByMountedFolder(path);
  }

  // Browsing history comes ONLY from recentFiles, newest first.
  const historyBooks = $derived.by(() => {
    const byKey = new Map<string, RecentEntry>();
    for (const r of recentFiles) {
      const key = normalizePathKey(r.path);
      const existing = byKey.get(key);
      if (!existing || r.lastOpenedAt > existing.lastOpenedAt) {
        byKey.set(key, r);
      }
    }
    const list: Array<LibraryBookEntry & { inShelf: boolean }> = [];
    for (const r of byKey.values()) {
      const key = normalizePathKey(r.path);
      const isGuide = isBundledGuidePath(r.path);
      const meta = lookupMetadata(r.path);
      list.push({
        path: r.path,
        title:
          meta?.title?.trim() ||
          r.title?.trim() ||
          (isGuide ? '留白 · Reed 使用指南' : stripExtension(r.fileName)),
        fileName: r.fileName,
        format: inferFormat(r.fileName),
        progress: lookupProgress(r.path),
        isFavorite: favoriteKeySet.has(key),
        tags: lookupTags(r.path),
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
    list.sort((a, b) => (b.lastOpenedAt ?? 0) - (a.lastOpenedAt ?? 0));
    return list;
  });

  // Favorites = pinned favoriteFiles + already-favorited shelf books, deduped by path.
  const favoriteBooks = $derived.by(() => {
    const map = new Map<string, LibraryBookEntry & { inShelf: boolean }>();

    for (const book of shelfBooks) {
      if (!book.isFavorite) continue;
      const key = normalizePathKey(book.path);
      const meta = lookupMetadata(book.path);
      map.set(key, {
        ...book,
        title: meta?.title?.trim() || book.title,
        author: meta?.author ?? book.author,
        description: meta?.description ?? book.description,
        isFavorite: true,
        inShelf: true,
      });
    }

    for (const fav of favoriteFiles) {
      const key = normalizePathKey(fav.path);
      const existing = map.get(key);
      if (existing) {
        const meta = lookupMetadata(fav.path);
        existing.isFavorite = true;
        if (meta?.title?.trim()) {
          existing.title = meta.title.trim();
        } else if (fav.title?.trim() && existing.title === stripExtension(existing.fileName)) {
          existing.title = fav.title.trim();
        }
        if (meta?.author) existing.author = meta.author;
        if (meta?.description) existing.description = meta.description;
      } else {
        const meta = lookupMetadata(fav.path);
        map.set(key, {
          path: fav.path,
          title: meta?.title?.trim() || fav.title?.trim() || stripExtension(fav.fileName),
          fileName: fav.fileName,
          format: inferFormat(fav.fileName),
          progress: lookupProgress(fav.path),
          isFavorite: true,
          tags: lookupTags(fav.path),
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

    return Array.from(map.values());
  });

  const folderEntries = $derived.by(() => {
    const folders: Array<{
      path: string;
      name: string;
      fileCount: number;
      modifiedAt: number;
      items: LibraryBookItem[];
    }> = [];
    for (const ws of workspaces) {
      if (ws.kind !== 'folder') continue;
      let latest = 0;
      const wsFiles = flattenWorkspaceFiles(ws.tree, ws).map((item) => {
        const key = normalizePathKey(item.path);
        const recent = recentByKey.get(key);
        const ts = recent?.lastOpenedAt ?? item.modifiedAt ?? 0;
        if (ts > latest) latest = ts;
        return {
          ...item,
          title: recent?.title?.trim() || item.title,
          lastOpenedAt: recent?.lastOpenedAt,
          isFavorite: favoriteKeySet.has(key),
          tags: lookupTags(item.path),
        };
      });
      folders.push({
        path: ws.rootPath,
        name: ws.displayName,
        fileCount: wsFiles.length,
        modifiedAt: latest,
        items: wsFiles,
      });
    }
    return folders;
  });

  const visibleFolders = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    let list = folderEntries;
    if (q) {
      list = list.filter(
        (f) =>
          f.name.toLowerCase().includes(q) ||
          f.path.toLowerCase().includes(q) ||
          f.items.some(
            (b) => b.title.toLowerCase().includes(q) || b.fileName.toLowerCase().includes(q),
          ),
      );
    }
    const sorted = [...list];
    sorted.sort((a, b) => {
      if (sortMode === 'name-asc') return a.name.localeCompare(b.name, 'zh-CN');
      if (sortMode === 'name-desc') return b.name.localeCompare(a.name, 'zh-CN');
      return b.modifiedAt - a.modifiedAt;
    });
    return sorted;
  });

  const activeFolder = $derived.by(() => {
    if (!selectedFolderPath) return null;
    const target = normalizePathKey(selectedFolderPath);
    return folderEntries.find((f) => normalizePathKey(f.path) === target) ?? null;
  });

  const selectedBookItems = $derived.by(() => {
    let pool: Array<LibraryBookItem & { inShelf?: boolean }>;
    if (filterTab === 'favorites') {
      pool = favoriteBooks;
    } else if (filterTab === 'recent') {
      pool = historyBooks;
    } else if (filterTab === 'folders') {
      pool = activeFolder ? activeFolder.items : [];
    } else {
      pool = shelfBooks;
    }
    return pool.filter((b) => selectedKeys.has(normalizePathKey(b.path)));
  });

  const selectedSingleFilePaths = $derived(
    selectedBookItems
      .filter((b) => b.workspaceKind === 'single-file')
      .map((b) => b.path),
  );

  const selectedAnyPaths = $derived(selectedBookItems.map((b) => b.path));

  const allTags = $derived.by(() => {
    const tagSet = new Set<string>();
    for (const book of [...shelfBooks, ...favoriteBooks, ...historyBooks]) {
      for (const tag of book.tags ?? []) {
        if (tag.trim()) tagSet.add(tag.trim());
      }
    }
    return Array.from(tagSet).sort((a, b) => a.localeCompare(b, 'zh-CN'));
  });

  $effect(() => {
    if (selectedTag && !allTags.includes(selectedTag)) {
      selectedTag = null;
    }
  });

  const availableFormats = $derived.by(() => {
    let source: Array<LibraryBookItem & { inShelf?: boolean }>;
    if (filterTab === 'favorites') {
      source = favoriteBooks;
    } else if (filterTab === 'recent') {
      source = historyBooks;
    } else if (filterTab === 'folders') {
      source = activeFolder ? activeFolder.items : [];
    } else {
      source = shelfBooks;
    }
    const formats = new Set<DocumentFormat>();
    for (const book of source) {
      if (book.format) formats.add(book.format);
    }
    return Array.from(formats).sort((a, b) => a.localeCompare(b));
  });

  const visibleBooks = $derived.by(() => {
    let base: Array<LibraryBookItem & { inShelf?: boolean }>;
    if (filterTab === 'favorites') {
      base = favoriteBooks;
    } else if (filterTab === 'recent') {
      base = historyBooks;
    } else if (filterTab === 'folders') {
      base = activeFolder ? activeFolder.items : [];
    } else {
      base = shelfBooks;
    }

    if (statusFilter === 'unread') {
      base = base.filter((b) => (b.progress || 0) <= 0);
    } else if (statusFilter === 'reading') {
      base = base.filter((b) => (b.progress || 0) > 0 && (b.progress || 0) < 0.95);
    } else if (statusFilter === 'finished') {
      base = base.filter((b) => (b.progress || 0) >= 0.95);
    }

    if (selectedTag) {
      const targetTag = selectedTag.toLowerCase();
      base = base.filter((b) => b.tags?.some((t) => t.toLowerCase() === targetTag));
    }

    if (formatFilter !== 'all') {
      base = base.filter((b) => b.format === formatFilter);
    }

    if (filterTab === 'all' && folderFilter !== 'all') {
      if (folderFilter === '__standalone__') {
        base = base.filter((b) => b.workspaceKind === 'single-file');
      } else {
        const targetRoot = normalizePathKey(folderFilter);
        base = base.filter(
          (b) => b.workspaceRoot != null && normalizePathKey(b.workspaceRoot) === targetRoot,
        );
      }
    }

    const q = searchQuery.trim().toLowerCase();
    if (q) {
      base = base.filter(
        (b) =>
          b.title.toLowerCase().includes(q) ||
          b.fileName.toLowerCase().includes(q) ||
          (b.subtitle ?? '').toLowerCase().includes(q) ||
          (b.tags?.some((t) => t.toLowerCase().includes(q)) ?? false) ||
          (b.author ?? '').toLowerCase().includes(q) ||
          (b.description ?? '').toLowerCase().includes(q),
      );
    }

    const sorted = [...base];
    sorted.sort((a, b) => {
      if (sortMode === 'name-asc') return a.title.localeCompare(b.title, 'zh-CN');
      if (sortMode === 'name-desc') return b.title.localeCompare(a.title, 'zh-CN');
      if (sortMode === 'progress-desc') {
        const diff = (b.progress || 0) - (a.progress || 0);
        if (Math.abs(diff) > 1e-6) return diff;
        const timeDiff = (b.lastOpenedAt ?? b.modifiedAt ?? 0) - (a.lastOpenedAt ?? a.modifiedAt ?? 0);
        if (timeDiff !== 0) return timeDiff;
        return a.title.localeCompare(b.title, 'zh-CN');
      }
      if (sortMode === 'format-asc') {
        const fa = a.format ?? 'zzz';
        const fb = b.format ?? 'zzz';
        const diff = fa.localeCompare(fb);
        if (diff !== 0) return diff;
        return a.title.localeCompare(b.title, 'zh-CN');
      }
      const timeDiff = (b.lastOpenedAt ?? b.modifiedAt ?? 0) - (a.lastOpenedAt ?? a.modifiedAt ?? 0);
      if (timeDiff !== 0) return timeDiff;
      return a.title.localeCompare(b.title, 'zh-CN');
    });
    return sorted;
  });

  const starterGuide = $derived(
    [...historyBooks, ...favoriteBooks, ...shelfBooks].find((b) => isBundledGuidePath(b.path)) ??
      null,
  );

  // Welcome only when shelf is empty (no imported files/folders beyond bundled guide) and no search/status/tag filter.
  const nonGuideShelfBooks = $derived(shelfBooks.filter((b) => !isBundledGuidePath(b.path)));
  const shelfIsEmpty = $derived(nonGuideShelfBooks.length === 0 && folderEntries.length === 0);

  const hasNonGuideHistory = $derived(
    historyBooks.some((b) => !isBundledGuidePath(b.path)),
  );

  const isWelcomeScreen = $derived(
    !searchQuery.trim() &&
      filterTab === 'all' &&
      statusFilter === 'all' &&
      selectedTag === null &&
      shelfIsEmpty &&
      !hasNonGuideHistory &&
      favoriteBooks.length === 0,
  );

  const hasShelfFilters = $derived(
    !!searchQuery.trim() || statusFilter !== 'all' || selectedTag !== null,
  );

  // Recent reading entry for welcome "continue last reading" card.
  const lastReadBook = $derived.by(() => {
    if (starterGuide && !isInShelfPath(starterGuide.path)) {
      const guideProgress = starterGuide.progress || 0;
      if (guideProgress > 0 && guideProgress < 0.95) return starterGuide;
    }
    for (const book of historyBooks) {
      const p = book.progress || 0;
      if (p > 0 && p < 0.95) return book;
    }
    return historyBooks[0] ?? null;
  });

  // Compact continue-reading strip for non-empty shelf in "书架" tab.
  const continueBook = $derived.by(() => {
    for (const book of shelfBooks) {
      const p = book.progress || 0;
      if (p > 0 && p < 0.95) return book;
    }
    const newest = [...shelfBooks].sort(
      (a, b) => (b.lastOpenedAt ?? b.modifiedAt ?? 0) - (a.lastOpenedAt ?? a.modifiedAt ?? 0),
    )[0];
    if (newest && (newest.progress || 0) > 0) return newest;
    return historyBooks[0] ?? null;
  });

  const hasReadingStatsBadge = $derived(
    Boolean(readingStats && readingStats.totalSeconds >= 60),
  );
  const todayReadingSeconds = $derived(getTodayReadingSeconds(readingStats));
  const readingStatsLabel = $derived(
    readingStats && readingStats.totalSeconds >= 60
      ? todayReadingSeconds >= 60
        ? `今日 ${formatReadingDuration(todayReadingSeconds)}`
        : `累计 ${formatReadingDuration(readingStats.totalSeconds)}`
      : '',
  );
  const readingStreak = $derived(computeReadingStreak(readingStats));

  const showShelfContinueBar = $derived(
    !isWelcomeScreen &&
      filterTab === 'all' &&
      !hasShelfFilters &&
      !shelfIsEmpty &&
      (mobileMode ? continueBook !== null : continueBook !== null || hasReadingStatsBadge),
  );

  const visibleFilterTabs = $derived.by(() => {
    const allTabs: Array<{ id: LibraryFilterTab; label: string; count: number }> = [
      { id: 'all', label: '书架', count: shelfBooks.length },
      { id: 'recent', label: '浏览记录', count: historyBooks.length },
      { id: 'favorites', label: '收藏', count: favoriteBooks.length },
      { id: 'folders', label: '文件夹', count: folderEntries.length },
    ];
    if (mobileMode && forcedTab === 'recent') {
      return [];
    }
    if (mobileMode && forcedTab === 'all') {
      return allTabs.filter((t) => t.id !== 'recent');
    }
    return allTabs;
  });

  const filterTabs = $derived(visibleFilterTabs);

  const sortLabel = $derived(
    SORT_OPTIONS.find((opt) => opt.id === sortMode)?.label ?? '最近阅读',
  );

  function selectSortMode(mode: LibrarySortMode) {
    sortMode = mode;
    sortMenuOpen = false;
    try {
      window.localStorage.setItem(SORT_MODE_STORAGE_KEY, mode);
    } catch {
      // Ignore storage access errors
    }
  }

  // Lazy, concurrency-capped (4) cover fetching for EPUB / MOBI / AZW3 / DOCX / PPTX with bounded LRU cache
  $effect(() => {
    const targets = visibleBooks.filter(
      (b) =>
        b.format === 'epub' ||
        b.format === 'mobi' ||
        b.format === 'cbz' ||
        b.format === 'docx' ||
        b.format === 'pptx',
    );
    const currentCovers = untrack(() => covers);
    if (targets.length === 0) {
      if (Object.keys(currentCovers).length > 0) {
        covers = {};
      }
      return;
    }

    let cancelled = false;
    const runEpoch = coverCacheEpoch;
    const targetKeys = new Set<string>();
    const boundedTargets: Array<{ item: LibraryBookItem; key: string }> = [];
    for (const item of targets) {
      const key = normalizeCoverKey(item.path, item.modifiedAt);
      if (targetKeys.has(key)) continue;
      if (targetKeys.size >= MAX_COVER_CACHE_ENTRIES) break;
      targetKeys.add(key);
      boundedTargets.push({ item, key });
    }

    const nextCovers: Record<string, string | null> = {};
    let coversChanged = false;
    const queue: Array<{ item: LibraryBookItem; key: string }> = [];

    for (const { item, key } of boundedTargets) {
      const cached = getCoverCacheEntry(key);
      if (cached !== undefined) {
        nextCovers[key] = cached;
        if (!Object.prototype.hasOwnProperty.call(currentCovers, key) || currentCovers[key] !== cached) {
          coversChanged = true;
        }
      } else {
        if (Object.prototype.hasOwnProperty.call(currentCovers, key)) {
          nextCovers[key] = currentCovers[key];
        }
        queue.push({ item, key });
      }
    }

    if (!coversChanged) {
      for (const existingKey of Object.keys(currentCovers)) {
        if (!targetKeys.has(existingKey)) {
          coversChanged = true;
          break;
        }
      }
    }
    if (coversChanged) {
      covers = nextCovers;
    }

    for (const { item, key } of queue) {
      void scheduleCoverFetch(key, item.path, getBookCover, () => cancelled || runEpoch !== coverCacheEpoch)
        .then((url) => {
          if (cancelled || runEpoch !== coverCacheEpoch || !targetKeys.has(key)) return;
          const prev = untrack(() => covers);
          if (Object.prototype.hasOwnProperty.call(prev, key) && prev[key] === url) return;
          const updated: Record<string, string | null> = {};
          for (const [k, v] of Object.entries(prev)) {
            if (targetKeys.has(k)) updated[k] = v;
          }
          updated[key] = url;
          covers = updated;
        })
        .catch(() => {
          // Do not permanently negative-cache transient IPC errors.
        });
    }

    return () => {
      cancelled = true;
    };
  });

  $effect(() => {
    if (disabled) {
      openMenuOpen = false;
      sortMenuOpen = false;
    }
  });

  // Dismiss OpenMenu / sort menu on outside click / Escape (yield to any open modal dialog)
  $effect(() => {
    if (!openMenuOpen && !sortMenuOpen) return;

    const onDown = (event: MouseEvent) => {
      const target = event.target as Node;
      if (openMenuOpen && openMenuWrap && !openMenuWrap.contains(target)) {
        openMenuOpen = false;
      }
      if (sortMenuOpen && sortMenuWrap && !sortMenuWrap.contains(target)) {
        sortMenuOpen = false;
      }
    };

    const onKey = (event: KeyboardEvent) => {
      if (document.querySelector('[role="dialog"][aria-modal="true"]') !== null) {
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopImmediatePropagation();
        openMenuOpen = false;
        sortMenuOpen = false;
      }
    };

    window.addEventListener('mousedown', onDown);
    window.addEventListener('keydown', onKey, true);
    return () => {
      window.removeEventListener('mousedown', onDown);
      window.removeEventListener('keydown', onKey, true);
    };
  });

  function handleHeaderDoubleClick(event: MouseEvent) {
    const target = event.target as HTMLElement | null;
    if (target?.closest('button, input, [role="menu"], [role="dialog"]')) {
      return;
    }
    onToggleMaximize();
  }

  function handleSearchKeyDown(event: KeyboardEvent) {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === 'Escape' && searchQuery) {
      event.preventDefault();
      event.stopPropagation();
      searchQuery = '';
    }
  }

  function handleBookContext(event: MouseEvent, item: LibraryBookItem) {
    if (!onBookContextMenu) return;
    const inRecent = recentByKey.has(normalizePathKey(item.path));
    onBookContextMenu(event, item, inRecent, filterTab);
  }

  function handleBackgroundContext(event: MouseEvent) {
    if (!onBackgroundContextMenu) return;
    const target = event.target as HTMLElement | null;
    if (
      target?.closest(
        'input, textarea, select, [contenteditable="true"], [role="menu"], [role="dialog"], .book-card-list, .book-card-grid, .folder-card, .welcome-guide-card',
      )
    ) {
      return;
    }
    event.preventDefault();
    onBackgroundContextMenu(event, {
      viewMode,
      toggleViewMode,
      isWelcomeScreen,
      activeTab: filterTab,
    });
  }
</script>

<div class="library-shell" class:mobile-library={mobileMode}>
  <!-- Minimalist 48px draggable top bar -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header class="lib-topbar" data-tauri-drag-region="" ondblclick={handleHeaderDoubleClick}>
    <div class="lib-brand" data-tauri-drag-region="" title="留白 · Reed">
      <svg class="brand-glyph" viewBox="0 0 1024 1024" aria-hidden="true">
        <path
          d="M 82 68 C 198 68, 304 94, 386 148 L 386 956 L 82 956 Z"
          fill="var(--brand-mark)"
        />
        <path
          d="M 502 148 C 600 94, 734 68, 892 68 L 892 372 C 892 518, 824 614, 728 652 L 948 956 L 774 956 L 594 696 C 564 706, 532 712, 502 718 L 502 574 C 638 552, 748 488, 748 364 L 748 224 C 660 224, 568 258, 502 318 Z"
          fill="var(--brand-mark)"
        />
        <circle cx="642" cy="408" r="64" fill="var(--brand-dot)" />
      </svg>
      <span class="lib-brand-name">留白</span>
    </div>

    <div class="lib-search-pill-wrap">
      <div class="lib-search-pill">
        <svg class="pill-search-icon" viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="11" cy="11" r="6.5" fill="none" stroke="currentColor" stroke-width="1.8" />
          <path d="M16 16l4 4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
        </svg>
        <input
          type="text"
          class="pill-search-input"
          bind:this={searchInputEl}
          bind:value={searchQuery}
          {disabled}
          placeholder="搜索书架..."
          aria-label="搜索书架"
          data-escape-local="true"
          onkeydown={handleSearchKeyDown}
        />
        {#if searchQuery}
          <button
            type="button"
            class="pill-icon-btn"
            aria-label="清空搜索"
            data-tip="清空搜索"
            onclick={() => {
              searchQuery = '';
              searchInputEl?.focus();
            }}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M7 7l10 10M17 7L7 17" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
            </svg>
          </button>
        {/if}

        <span class="pill-divider" aria-hidden="true"></span>

        <div class="pill-open-wrap" bind:this={openMenuWrap}>
          <button
            type="button"
            class="pill-icon-btn"
            class:active={openMenuOpen}
            {disabled}
            data-tip="打开文件或文件夹"
            aria-label="打开文件或文件夹"
            aria-haspopup="menu"
            aria-expanded={openMenuOpen}
            onclick={() => {
              sortMenuOpen = false;
              openMenuOpen = !openMenuOpen;
            }}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M12 5v14M5 12h14" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" />
            </svg>
          </button>
          {#if openMenuOpen}
            <OpenMenu
              {samplesAvailable}
              {mobileMode}
              {disabled}
              placement="bottom-end"
              onImportFile={onImportFiles
                ? () => {
                    openMenuOpen = false;
                    onImportFiles();
                  }
                : undefined}
              onImportFolder={onImportFolder
                ? () => {
                    openMenuOpen = false;
                    onImportFolder();
                  }
                : undefined}
              onOpenFile={() => {
                openMenuOpen = false;
                onOpenFile();
              }}
              onOpenFolder={() => {
                openMenuOpen = false;
                onOpenFolder();
              }}
              onOpenSamples={() => {
                openMenuOpen = false;
                onOpenSamples();
              }}
              onClose={() => (openMenuOpen = false)}
            />
          {/if}
        </div>

        {#if workspaces.length > 0 && !isWelcomeScreen}
          <button
            type="button"
            class="pill-icon-btn"
            {disabled}
            data-tip="全文检索 (Ctrl+Shift+F)"
            aria-label="全文检索"
            onclick={onOpenWorkspaceSearch}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path
                d="M4 6h12M4 11h8M4 16h6"
                fill="none"
                stroke="currentColor"
                stroke-width="1.75"
                stroke-linecap="round"
              />
              <circle cx="16.5" cy="15.5" r="3.5" fill="none" stroke="currentColor" stroke-width="1.75" />
              <path d="M19.2 18.2L21 20" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" />
            </svg>
          </button>
        {/if}
      </div>
    </div>

    <div class="lib-topbar-right">
      {#if hasActiveWindowMode && onResetWindowMode}
        <button
          type="button"
          class="lib-reset-wm-pill"
          {disabled}
          data-tip="当前启用了置顶或透明窗口模式，点击恢复默认"
          onclick={onResetWindowMode}
        >
          恢复窗口
        </button>
      {/if}

      {#if !isWelcomeScreen}
        <button
          type="button"
          class="lib-icon-btn"
          {disabled}
          data-tip={viewMode === 'grid' ? '切换为列表视图' : '切换为封面网格'}
          aria-label={viewMode === 'grid' ? '切换为列表视图' : '切换为封面网格'}
          onclick={toggleViewMode}
        >
          {#if viewMode === 'grid'}
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M4 7h16M4 12h16M4 17h16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
            </svg>
          {:else}
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <rect x="4" y="4" width="6.5" height="6.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.7" />
              <rect x="13.5" y="4" width="6.5" height="6.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.7" />
              <rect x="4" y="13.5" width="6.5" height="6.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.7" />
              <rect x="13.5" y="13.5" width="6.5" height="6.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.7" />
            </svg>
          {/if}
        </button>

        <div class="lib-sort-wrap" bind:this={sortMenuWrap}>
          <button
            type="button"
            class="lib-icon-btn"
            class:active={sortMenuOpen}
            {disabled}
            data-tip={`排序：${sortLabel}`}
            aria-label={`切换排序方式，当前为${sortLabel}`}
            aria-haspopup="menu"
            aria-expanded={sortMenuOpen}
            onclick={() => {
              openMenuOpen = false;
              sortMenuOpen = !sortMenuOpen;
            }}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path
                d="M7 5v14M7 19l-3-3M7 19l3-3M14 8h6M14 12h4M14 16h2"
                fill="none"
                stroke="currentColor"
                stroke-width="1.7"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
          </button>

          {#if sortMenuOpen}
            <div class="lib-sort-menu" role="menu" aria-label="排序方式">
              {#each SORT_OPTIONS as opt (opt.id)}
                <button
                  type="button"
                  role="menuitemradio"
                  class="lib-sort-option"
                  class:active={sortMode === opt.id}
                  aria-checked={sortMode === opt.id}
                  onclick={() => selectSortMode(opt.id)}
                >
                  <span>{opt.label}</span>
                  {#if sortMode === opt.id}
                    <svg class="sort-check" viewBox="0 0 24 24" aria-hidden="true">
                      <path
                        d="M5 12.5l4.5 4.5L19 7.5"
                        fill="none"
                        stroke="currentColor"
                        stroke-width="2"
                        stroke-linecap="round"
                        stroke-linejoin="round"
                      />
                    </svg>
                  {/if}
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {/if}

      {#if onOpenReadingStats}
        <button
          type="button"
          class="lib-icon-btn"
          {disabled}
          data-tip="阅读统计"
          aria-label="阅读统计"
          onclick={onOpenReadingStats}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path
              d="M5 19V11M10 19V6M15 19v-5M20 19V9"
              fill="none"
              stroke="currentColor"
              stroke-width="1.8"
              stroke-linecap="round"
            />
          </svg>
        </button>
      {/if}

      {#if onOpenGlobalAnnotations}
        <button
          type="button"
          class="lib-icon-btn"
          {disabled}
          data-tip="全局批注"
          aria-label="全局批注"
          onclick={onOpenGlobalAnnotations}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path
              d="M5 6.5A2.5 2.5 0 0 1 7.5 4h9A2.5 2.5 0 0 1 19 6.5v7A2.5 2.5 0 0 1 16.5 16H11l-4.5 3.5V16H7.5A2.5 2.5 0 0 1 5 13.5v-7Z"
              fill="none"
              stroke="currentColor"
              stroke-width="1.7"
              stroke-linejoin="round"
            />
            <path
              d="M8.5 8.5h7M8.5 11.8h4.5"
              fill="none"
              stroke="currentColor"
              stroke-width="1.6"
              stroke-linecap="round"
            />
          </svg>
        </button>
      {/if}

      {#if !mobileMode}
        <button
          type="button"
          class="lib-settings-pill"
          {disabled}
          data-tip={updateAvailableVersion
            ? `外观、更新与设置（发现新版本 v${updateAvailableVersion}）`
            : '外观、更新与应用设置'}
          data-tip-align="end"
          aria-label="外观与应用设置"
          onclick={onOpenAppSettings}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <circle cx="12" cy="12" r="3" fill="none" stroke="currentColor" stroke-width="1.75" />
            <path
              d="M12 3.5v2M12 18.5v2M4.9 6.5l1.5 1.3M17.6 16.2l1.5 1.3M3.5 12h2M18.5 12h2M4.9 17.5l1.5-1.3M17.6 7.8l1.5-1.3"
              fill="none"
              stroke="currentColor"
              stroke-width="1.75"
              stroke-linecap="round"
            />
          </svg>
          <span>设置</span>
          {#if updateAvailableVersion}
            <span class="lib-update-dot" aria-hidden="true"></span>
          {/if}
        </button>

        <div class="win-controls" aria-label="窗口控制">
          <button
            type="button"
            class="win-btn"
            data-tip="最小化"
            data-tip-align="end"
            aria-label="最小化"
            onclick={onMinimize}
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <path d="M3.5 8h9" />
            </svg>
          </button>
          <button
            type="button"
            class="win-btn"
            data-tip={isMaximized ? '向下还原' : '最大化'}
            data-tip-align="end"
            aria-label={isMaximized ? '向下还原' : '最大化'}
            onclick={onToggleMaximize}
          >
            {#if isMaximized}
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <rect x="3" y="5" width="7.5" height="7.5" rx="1.5" />
                <path d="M5.5 5V4.2A1.2 1.2 0 0 1 6.7 3h5.1A1.2 1.2 0 0 1 13 4.2v5.1a1.2 1.2 0 0 1-1.2 1.2h-.8" />
              </svg>
            {:else}
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <rect x="3.5" y="3.5" width="9" height="9" rx="1.8" />
              </svg>
            {/if}
          </button>
          <button
            type="button"
            class="win-btn win-close"
            data-tip="关闭"
            data-tip-align="end"
            aria-label="关闭"
            onclick={onCloseWindow}
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" />
            </svg>
          </button>
        </div>
      {/if}
    </div>
  </header>

  <!-- Main borderless bookshelf / welcome area -->
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <main class="lib-main" oncontextmenu={handleBackgroundContext}>
    {#if isWelcomeScreen}
      <div class="lib-scroll lib-welcome-scroll">
        <section class="lib-welcome" aria-label="欢迎使用留白">
          <div class="welcome-spread">
            <div class="welcome-lead">
              <div class="welcome-eyebrow">
                <svg class="welcome-glyph" viewBox="0 0 1024 1024" aria-hidden="true">
                  <path
                    d="M 82 68 C 198 68, 304 94, 386 148 L 386 956 L 82 956 Z"
                    fill="var(--brand-mark)"
                  />
                  <path
                    d="M 502 148 C 600 94, 734 68, 892 68 L 892 372 C 892 518, 824 614, 728 652 L 948 956 L 774 956 L 594 696 C 564 706, 532 712, 502 718 L 502 574 C 638 552, 748 488, 748 364 L 748 224 C 660 224, 568 258, 502 318 Z"
                    fill="var(--brand-mark)"
                  />
                  <circle cx="642" cy="408" r="64" fill="var(--brand-dot)" />
                </svg>
                <span>留白 · REED</span>
              </div>
              <h1 class="welcome-title">静心阅读你的每一份本地文档</h1>
              <p class="welcome-subtitle">
                无云端、无打扰。原生支持 Markdown、PDF、EPUB、MOBI、Office 与 CBZ，一站式批注与知识双链。
              </p>

              <div class="welcome-actions">
                <button
                  type="button"
                  class="welcome-btn welcome-btn-primary"
                  {disabled}
                  onclick={() => (onImportFiles ?? onOpenFile)()}
                >
                  <span>导入文件到书架</span>
                </button>
                <button
                  type="button"
                  class="welcome-btn welcome-btn-surface"
                  {disabled}
                  onclick={() => (onImportFolder ?? onOpenFolder)()}
                >
                  <span>导入文件夹</span>
                  <kbd class="welcome-kbd" aria-hidden="true">Ctrl+Shift+O</kbd>
                </button>
                <button
                  type="button"
                  class="welcome-btn welcome-btn-secondary"
                  {disabled}
                  onclick={onOpenFile}
                >
                  <span>打开文件阅读</span>
                  <kbd class="welcome-kbd" aria-hidden="true">Ctrl+O</kbd>
                </button>
              </div>

              {#if busyLabel}
                <p class="welcome-busy" role="status">{busyLabel}</p>
              {/if}
            </div>

            <div class="welcome-side">
              <div class="welcome-dropzone" aria-label="拖拽导入引导区">
                <span class="dropzone-icon" aria-hidden="true">
                  <svg viewBox="0 0 24 24">
                    <path
                      d="M12 15V4"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="1.6"
                      stroke-linecap="round"
                    />
                    <path
                      d="M8 8l4-4 4 4"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="1.6"
                      stroke-linecap="round"
                      stroke-linejoin="round"
                    />
                    <path
                      d="M4 15.5v2.7A1.8 1.8 0 0 0 5.8 20h12.4a1.8 1.8 0 0 0 1.8-1.8v-2.7"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="1.6"
                      stroke-linecap="round"
                    />
                  </svg>
                </span>
                <span class="dropzone-title">拖拽文件到此处，导入到书架</span>
                <span class="dropzone-desc">
                  MD · TXT · CSV · HTML · DOCX · XLSX · PPTX · EPUB · MOBI · PDF · CBZ
                </span>
              </div>

              <div class="welcome-guide-wrap">
                <span class="welcome-guide-label">快速上手</span>
                <button
                  type="button"
                  class="welcome-guide-card"
                  {disabled}
                  aria-label="打开 留白 · Reed 使用指南"
                  onclick={() => (starterGuide ? onOpenBook(starterGuide) : onOpenSamples())}
                  oncontextmenu={(e) => {
                    if (starterGuide && onBookContextMenu) {
                      e.preventDefault();
                      e.stopPropagation();
                      handleBookContext(e, starterGuide);
                    }
                  }}
                >
                  <span class="guide-icon" aria-hidden="true">
                    <svg viewBox="0 0 24 24">
                      <path
                        d="M6.5 3.5h7.8L18.5 7.7V19a1.5 1.5 0 0 1-1.5 1.5H6.5A1.5 1.5 0 0 1 5 19V5a1.5 1.5 0 0 1 1.5-1.5z"
                        fill="none"
                        stroke="currentColor"
                        stroke-width="1.5"
                        stroke-linejoin="round"
                      />
                      <path
                        d="M14 3.5V8h4.5"
                        fill="none"
                        stroke="currentColor"
                        stroke-width="1.4"
                        stroke-linejoin="round"
                      />
                      <line x1="8.5" y1="12" x2="15.5" y2="12" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
                      <line x1="8.5" y1="15.5" x2="13.5" y2="15.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
                    </svg>
                  </span>
                  <span class="guide-meta">
                    <span class="guide-title-row">
                      <span class="guide-title">留白 · Reed 使用指南</span>
                      <span class="guide-badge">MD</span>
                    </span>
                    <span class="guide-desc">
                      {#if starterGuide && starterGuide.progress > 0}
                        继续阅读 · {progressPercent(starterGuide.progress)}%
                      {:else}
                        了解支持格式、阅读模式与常用快捷键
                      {/if}
                    </span>
                  </span>
                  <span class="guide-arrow" aria-hidden="true">→</span>
                </button>
              </div>

              {#if historyBooks.length > 0 && lastReadBook}
                {@const continueBadge = getFormatBadge(lastReadBook.format, lastReadBook.fileName)}
                {@const continuePercent = progressPercent(lastReadBook.progress)}
                {@const continueTime = formatLastOpened(
                  lastReadBook.lastOpenedAt ?? lastReadBook.modifiedAt,
                )}
                <div class="welcome-continue-wrap">
                  <span class="welcome-guide-label">继续上次阅读</span>
                  <div class="welcome-continue-card">
                    <div class="continue-card-head">
                      <span class="continue-card-title" title={lastReadBook.title}>
                        {lastReadBook.title}
                      </span>
                      {#if continueBadge}
                        <span class="continue-format-badge">{continueBadge.label}</span>
                      {/if}
                    </div>
                    <div class="continue-card-progress">
                      <div
                        class="continue-progress-track"
                        role="progressbar"
                        aria-label={`${lastReadBook.title} 阅读进度`}
                        aria-valuemin="0"
                        aria-valuemax="100"
                        aria-valuenow={continuePercent}
                      >
                        <div class="continue-progress-fill" style={`width: ${continuePercent}%`}></div>
                      </div>
                      <span class="continue-percent">{continuePercent}%</span>
                    </div>
                    <div class="continue-card-foot">
                      {#if continueTime}
                        <span class="continue-time">上次阅读：{continueTime}</span>
                      {:else}
                        <span class="continue-time">最近打开</span>
                      {/if}
                      <button
                        type="button"
                        class="welcome-btn continue-resume-btn"
                        {disabled}
                        onclick={() => onOpenBook(lastReadBook)}
                      >
                        继续阅读
                      </button>
                    </div>
                  </div>
                </div>
              {/if}
            </div>
          </div>
        </section>
      </div>
    {:else}
      <div class="lib-content-inner lib-toolbar-row">
      {#if filterTabs.length > 0}
        <div class="lib-filter-pills" role="tablist" aria-label="书架筛选">
          {#each filterTabs as tab}
            <button
              type="button"
              role="tab"
              class="filter-pill"
              class:active={filterTab === tab.id}
              aria-selected={filterTab === tab.id}
              onclick={() => {
                filterTab = tab.id;
                if (tab.id !== 'folders') {
                  onSelectFolderPath?.(null);
                }
              }}
            >
              <span>{tab.label}</span>
              {#if tab.count > 0}
                <span class="filter-count">{tab.count}</span>
              {/if}
            </button>
          {/each}
        </div>
      {:else if mobileMode && forcedTab === 'recent'}
        <h1 class="mobile-section-heading">浏览记录</h1>
      {/if}

      <div class="lib-toolbar-right">
        {#if hasReadingStatsBadge && (mobileMode || !(showShelfContinueBar && !continueBarCollapsed))}
          <button
            type="button"
            class="lib-stats-badge"
            title={`累计阅读 ${formatReadingDuration(readingStats?.totalSeconds ?? 0)}（点击查看统计热力图）`}
            onclick={() => onOpenReadingStats?.()}
          >
            {readingStatsLabel}
          </button>
        {/if}

        {#if filterTab !== 'folders' || activeFolder}
          <div class="lib-status-pills" role="group" aria-label="阅读状态筛选">
            {#each [
              { id: 'all', label: '全部状态' },
              { id: 'unread', label: '未读' },
              { id: 'reading', label: '在读' },
              { id: 'finished', label: '已读' },
            ] as st (st.id)}
              <button
                type="button"
                class="status-pill"
                class:active={statusFilter === st.id}
                aria-pressed={statusFilter === st.id}
                onclick={() => (statusFilter = st.id as LibraryStatusFilter)}
              >
                {st.label}
              </button>
            {/each}
          </div>
        {/if}

        {#if availableFormats.length > 1 && filterTab !== 'folders'}
          <div class="lib-format-chips" role="group" aria-label="格式筛选">
            <button
              type="button"
              class="format-chip"
              class:active={formatFilter === 'all'}
              aria-pressed={formatFilter === 'all'}
              onclick={() => (formatFilter = 'all')}
            >
              全部格式
            </button>
            {#each availableFormats as fmt (fmt)}
              <button
                type="button"
                class="format-chip"
                class:active={formatFilter === fmt}
                aria-pressed={formatFilter === fmt}
                onclick={() => (formatFilter = formatFilter === fmt ? 'all' : fmt)}
              >
                {formatFilterLabel(fmt)}
              </button>
            {/each}
          </div>
        {/if}

        {#if filterTab === 'all' && folderEntries.length > 0}
          <select
            class="lib-folder-filter"
            aria-label="按目录筛选"
            value={folderFilter}
            onchange={(event) => (folderFilter = event.currentTarget.value)}
          >
            <option value="all">全部目录</option>
            {#each folderEntries as folder (folder.path)}
              <option value={folder.path}>{folder.name}</option>
            {/each}
            <option value="__standalone__">独立导入</option>
          </select>
        {/if}

        <button
          type="button"
          class="lib-batch-toggle"
          class:active={selectionMode}
          aria-pressed={selectionMode}
          onclick={toggleSelectionMode}
        >
          批量管理
        </button>

        {#if busyLabel}
          <span class="lib-busy-pill" role="status">{busyLabel}</span>
        {:else if filterTab === 'recent' && recentFiles.length > 0 && (onPruneMissingRecent || onClearRecent)}
          <div class="lib-recent-actions">
            {#if onPruneMissingRecent}
              <button
                type="button"
                class="lib-prune-btn"
                {disabled}
                aria-label="清理失效的最近阅读记录"
                onclick={onPruneMissingRecent}
              >
                清理失效记录
              </button>
            {/if}
            {#if onClearRecent}
              <button
                type="button"
                class="lib-prune-btn lib-clear-recent-btn"
                {disabled}
                aria-label="清空最近阅读记录"
                onclick={onClearRecent}
              >
                清空记录
              </button>
            {/if}
          </div>
        {:else if filterTab === 'folders' && activeFolder}
          <nav class="folder-breadcrumb" aria-label="文件夹路径">
            <button type="button" class="crumb-btn" onclick={() => onSelectFolderPath?.(null)}>
              所有文件夹
            </button>
            <span class="crumb-sep" aria-hidden="true">/</span>
            <span class="crumb-current">{activeFolder.name}</span>
          </nav>
        {/if}
      </div>
    </div>

    {#if allTags.length > 0 && (filterTab !== 'folders' || activeFolder)}
      <div class="lib-content-inner lib-tag-strip" role="group" aria-label="标签筛选">
        <button
          type="button"
          class="tag-filter-pill"
          class:active={selectedTag === null}
          aria-pressed={selectedTag === null}
          onclick={() => (selectedTag = null)}
        >
          全部标签
        </button>
        {#each allTags as tag (tag)}
          <button
            type="button"
            class="tag-filter-pill"
            class:active={selectedTag === tag}
            aria-pressed={selectedTag === tag}
            onclick={() => (selectedTag = selectedTag === tag ? null : tag)}
          >
            #{tag}
          </button>
        {/each}
      </div>
    {/if}

    {#if selectionMode}
      <div class="lib-batch-bar" role="region" aria-label="批量操作">
        <span class="lib-batch-count">已选 {selectedAnyPaths.length} 项</span>
        <button type="button" class="lib-batch-btn" {disabled} onclick={selectAllVisible}>
          全选当前
        </button>
        <button type="button" class="lib-batch-btn" {disabled} onclick={clearSelection}>
          清空选择
        </button>
        <button
          type="button"
          class="lib-batch-btn"
          class:active={batchTagOpen}
          aria-expanded={batchTagOpen}
          {disabled}
          onclick={() => (batchTagOpen = !batchTagOpen)}
        >
          批量标签…
        </button>
        {#if filterTab === 'all' && selectedSingleFilePaths.length > 0 && onBatchRemoveShelfItems}
          <button
            type="button"
            class="lib-batch-btn lib-batch-danger"
            {disabled}
            onclick={() => onBatchRemoveShelfItems(selectedSingleFilePaths)}
          >
            批量移出书架
          </button>
        {:else if filterTab === 'recent' && selectedAnyPaths.length > 0 && onBatchRemoveRecent}
          <button
            type="button"
            class="lib-batch-btn lib-batch-danger"
            {disabled}
            onclick={() => onBatchRemoveRecent(selectedAnyPaths)}
          >
            批量移出记录
          </button>
        {/if}

        {#if batchTagOpen}
          <div class="lib-batch-tag-form">
            <input
              type="text"
              class="lib-batch-tag-input"
              placeholder="添加标签（空格或逗号分隔）"
              aria-label="添加标签"
              bind:value={batchAddTagsInput}
              {disabled}
            />
            {#if allTags.length > 0}
              <div class="lib-batch-tag-remove" role="group" aria-label="待移除标签">
                {#each allTags as tag (tag)}
                  <label class="lib-batch-tag-check">
                    <input
                      type="checkbox"
                      checked={batchRemoveTags.has(tag)}
                      onchange={() => toggleBatchRemoveTag(tag)}
                      {disabled}
                    />
                    <span>#{tag}</span>
                  </label>
                {/each}
              </div>
            {/if}
            <button
              type="button"
              class="lib-batch-btn lib-batch-apply"
              {disabled}
              onclick={applyBatchTags}
            >
              应用标签
            </button>
          </div>
        {/if}
      </div>
    {/if}

    <div class="lib-scroll">
      <div class="lib-content-inner">
      {#if showShelfContinueBar}
        {#if continueBarCollapsed}
          <div class="continue-strip-collapsed">
            <button
              type="button"
              class="continue-strip-toggle"
              aria-label="展开继续阅读"
              onclick={() => (continueBarCollapsed = false)}
            >
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M9 6l6 6-6 6" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
              <span>{continueBook ? `继续阅读 · ${continueBook.title}` : '展开阅读概览'}</span>
            </button>
          </div>
        {:else}
          <div class="bento-strip" class:has-continue={continueBook !== null}>
            {#if continueBook}
              {@const shelfContinuePercent = progressPercent(continueBook.progress)}
              {@const shelfContinueBadge = getFormatBadge(continueBook.format, continueBook.fileName)}
              {@const continueCover = covers[normalizeCoverKey(continueBook.path, continueBook.modifiedAt)] ?? null}
              <div class="bento-card bento-continue" role="region" aria-label="继续阅读">
                <div class="bento-mini-cover" aria-hidden="true">
                  {#if continueCover}
                    <img src={continueCover} alt="" />
                  {:else}
                    <span>{shelfContinueBadge?.label ?? 'DOC'}</span>
                  {/if}
                </div>
                <div class="bento-continue-body">
                  <div class="bento-eyebrow-row">
                    <span class="bento-eyebrow">继续阅读</span>
                    {#if shelfContinueBadge}
                      <span class="continue-format-badge">{shelfContinueBadge.label}</span>
                    {/if}
                  </div>
                  <div class="bento-continue-title" title={continueBook.title}>
                    {continueBook.title}
                  </div>
                  <div class="bento-progress-row">
                    <div
                      class="continue-strip-progress"
                      role="progressbar"
                      aria-label={`${continueBook.title} 阅读进度`}
                      aria-valuemin="0"
                      aria-valuemax="100"
                      aria-valuenow={shelfContinuePercent}
                    >
                      <div
                        class="continue-progress-fill"
                        style={`width: ${shelfContinuePercent}%`}
                      ></div>
                    </div>
                    <span class="continue-percent">{shelfContinuePercent}%</span>
                  </div>
                </div>
                <div class="bento-continue-actions">
                  <button
                    type="button"
                    class="bento-resume-btn"
                    {disabled}
                    onclick={() => onOpenBook(continueBook)}
                  >
                    继续
                  </button>
                  <button
                    type="button"
                    class="continue-strip-collapse"
                    aria-label="收起继续阅读"
                    title="收起"
                    onclick={() => (continueBarCollapsed = true)}
                  >
                    <svg viewBox="0 0 24 24" aria-hidden="true">
                      <path d="M6 6l12 12M18 6L6 18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
                    </svg>
                  </button>
                </div>
              </div>
            {/if}

            <button
              type="button"
              class="bento-card bento-stats"
              {disabled}
              title={`累计阅读 ${formatReadingDuration(readingStats?.totalSeconds ?? 0)}（点击查看统计热力图）`}
              onclick={() => onOpenReadingStats?.()}
            >
              <span class="bento-stats-label">
                {todayReadingSeconds >= 60
                  ? '今日专注阅读'
                  : hasReadingStatsBadge
                    ? '累计阅读时长'
                    : '阅读统计'}
              </span>
              <span class="bento-stats-value">
                {#if hasReadingStatsBadge}
                  {readingStatsLabel}
                {:else}
                  开始今日阅读
                {/if}
              </span>
              <span class="bento-stats-sub">
                {#if readingStreak.current > 0}
                  连续阅读 {readingStreak.current} 天
                {:else}
                  书架共 {shelfBooks.length} 份文档
                {/if}
              </span>
            </button>

            <button
              type="button"
              class="bento-card bento-import"
              {disabled}
              aria-label="快速导入文档"
              onclick={() => (onImportFiles ?? onOpenFile)()}
            >
              <span class="bento-import-plus" aria-hidden="true">+</span>
              <span class="bento-import-label">导入文档</span>
            </button>
          </div>
        {/if}
      {/if}

      {#if filterTab === 'folders' && !activeFolder}
        {#if visibleFolders.length === 0}
          <div class="lib-empty">
            {#if searchQuery.trim()}
              <p class="lib-empty-title">没有找到匹配的文件夹</p>
              <button type="button" class="lib-empty-btn" onclick={() => (searchQuery = '')}>
                清空筛选
              </button>
            {:else}
              <p class="lib-empty-title">还没有打开文件夹</p>
              <p class="lib-empty-desc">打开一个本地书库或笔记目录，即可在这里按文件夹浏览。</p>
              <button
                type="button"
                class="lib-empty-btn"
                {disabled}
                onclick={() => (onImportFolder ?? onOpenFolder)()}
              >
                导入文件夹
              </button>
            {/if}
          </div>
        {:else}
          <div class="lib-grid">
            {#each visibleFolders as folder (folder.path)}
              <button
                type="button"
                class="folder-card"
                {disabled}
                onclick={() => onSelectFolderPath?.(folder.path)}
                oncontextmenu={(e) => {
                  if (onFolderContextMenu) {
                    e.preventDefault();
                    e.stopPropagation();
                    onFolderContextMenu(e, { path: folder.path, name: folder.name });
                  }
                }}
              >
                <div class="folder-card-cover" aria-hidden="true">
                  <svg viewBox="0 0 24 24">
                    <path
                      d="M3.5 7.5a2 2 0 0 1 2-2h4.2l1.8 2H18.5a2 2 0 0 1 2 2v7.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2V7.5z"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="1.4"
                      stroke-linejoin="round"
                    />
                  </svg>
                </div>
                <div class="folder-card-meta">
                  <span class="folder-card-name">{folder.name}</span>
                  <span class="folder-card-count">{folder.fileCount} 份文档</span>
                </div>
              </button>
            {/each}

            <button
              type="button"
              class="add-book-card"
              {disabled}
              title="导入文件夹"
              aria-label="导入文件夹"
              onclick={() => (onImportFolder ?? onOpenFolder)()}
            >
              <span class="add-plus" aria-hidden="true">+</span>
            </button>
          </div>
        {/if}
      {:else if visibleBooks.length === 0}
        {#if searchQuery.trim()}
          <div class="lib-empty">
            <p class="lib-empty-title">没有找到匹配的书籍</p>
            <p class="lib-empty-desc">尝试其他关键词，或点击右上角全文检索。</p>
            <button type="button" class="lib-empty-btn" onclick={() => (searchQuery = '')}>
              清空筛选
            </button>
          </div>
        {:else if filterTab === 'favorites'}
          <div class="lib-empty">
            <p class="lib-empty-title">收藏夹还是空的</p>
            <p class="lib-empty-desc">悬停条目点击星标，或阅读时点击收藏，即可固定常用书籍。</p>
          </div>
        {:else if filterTab === 'recent'}
          <div class="lib-empty">
            <p class="lib-empty-title">还没有浏览记录</p>
            <p class="lib-empty-desc">打开或导入任意本地文档后，浏览记录会自动出现在这里。</p>
          </div>
        {:else}
          <div class="lib-grid">
            <button
              type="button"
              class="add-book-card"
              {disabled}
              title="导入文件到书架"
              aria-label="导入文件到书架"
              onclick={() => (onImportFiles ?? onOpenFile)()}
            >
              <span class="add-plus" aria-hidden="true">+</span>
              <span class="add-label">导入书籍或文档</span>
            </button>
          </div>
          {#if samplesAvailable}
            <div class="lib-sample-hint">
              <button type="button" class="sample-link-btn" {disabled} onclick={onOpenSamples}>
                查看使用指南 →
              </button>
            </div>
          {/if}
        {/if}
      {:else if viewMode === 'grid'}
        <div class="lib-grid">
          {#each visibleBooks as item (item.path)}
            <BookCoverCard
              {item}
              viewMode="grid"
              coverUrl={covers[normalizeCoverKey(item.path, item.modifiedAt)] ?? null}
              author={item.author}
              description={item.description}
              selectionMode={selectionMode}
              selected={selectedKeys.has(normalizePathKey(item.path))}
              onToggleSelect={() => toggleSelectBook(item.path)}
              {disabled}
              onOpen={onOpenBook}
              onToggleFavorite={onToggleFavorite}
              onRemoveRecent={filterTab === 'recent' && onRemoveRecent
                ? (book) => onRemoveRecent(book.path)
                : undefined}
              showAddToShelf={filterTab === 'recent'}
              inShelf={item.inShelf ?? false}
              onAddToShelf={filterTab === 'recent' && onAddToShelf
                ? () => onAddToShelf(item.path)
                : undefined}
              {mobileMode}
              onOpenActionSheet={onBookActionSheet
                ? (book) => onBookActionSheet(book, filterTab === 'recent' || recentByKey.has(normalizePathKey(book.path)))
                : undefined}
              onContextMenu={onBookContextMenu ? handleBookContext : undefined}
            />
          {/each}

          <button
            type="button"
            class="add-book-card"
            {disabled}
            title="导入文件到书架"
            aria-label="导入文件到书架"
            onclick={() => (onImportFiles ?? onOpenFile)()}
          >
            <span class="add-plus" aria-hidden="true">+</span>
          </button>
        </div>
      {:else}
        <div class="lib-list">
          {#each visibleBooks as item (item.path)}
            <BookCoverCard
              {item}
              viewMode="list"
              coverUrl={covers[normalizeCoverKey(item.path, item.modifiedAt)] ?? null}
              author={item.author}
              description={item.description}
              selectionMode={selectionMode}
              selected={selectedKeys.has(normalizePathKey(item.path))}
              onToggleSelect={() => toggleSelectBook(item.path)}
              {disabled}
              onOpen={onOpenBook}
              onToggleFavorite={onToggleFavorite}
              onRemoveRecent={filterTab === 'recent' && onRemoveRecent
                ? (book) => onRemoveRecent(book.path)
                : undefined}
              showAddToShelf={filterTab === 'recent'}
              inShelf={item.inShelf ?? false}
              onAddToShelf={filterTab === 'recent' && onAddToShelf
                ? () => onAddToShelf(item.path)
                : undefined}
              {mobileMode}
              onOpenActionSheet={onBookActionSheet
                ? (book) => onBookActionSheet(book, filterTab === 'recent' || recentByKey.has(normalizePathKey(book.path)))
                : undefined}
              onContextMenu={onBookContextMenu ? handleBookContext : undefined}
            />
          {/each}

          <button
            type="button"
            class="list-add-row"
            {disabled}
            onclick={() => (onImportFiles ?? onOpenFile)()}
          >
            <span class="list-add-icon" aria-hidden="true">+</span>
            <span>导入书籍或文档</span>
          </button>
        </div>
      {/if}
      </div>
    </div>
    {/if}
  </main>
</div>

<style>
  .library-shell {
    flex: 1 1 auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--surface-app-bg, var(--bg-app));
    color: var(--text-primary);
  }

  .lib-topbar {
    flex: 0 0 50px;
    height: 50px;
    display: grid;
    grid-template-columns: auto minmax(220px, 520px) auto;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 0 0 0 18px;
    user-select: none;
    background: var(--surface-glass, transparent);
    backdrop-filter: blur(12px);
    border-bottom: 1px solid var(--border-hairline);
    position: relative;
    z-index: 60;
  }

  .lib-brand {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .brand-glyph {
    width: 18px;
    height: 18px;
    flex: 0 0 18px;
  }

  .lib-brand-name {
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
    letter-spacing: 0.04em;
    color: var(--text-primary);
  }

  .lib-search-pill-wrap {
    display: flex;
    justify-content: center;
    width: 100%;
    min-width: 0;
  }

  .lib-search-pill {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    height: 34px;
    padding: 0 6px 0 13px;
    border-radius: 999px;
    background: var(--surface-paper-bg, var(--bg-paper));
    border: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-sm);
    transition: background-color 0.14s ease, box-shadow 0.14s ease, border-color 0.14s ease;
  }

  .lib-search-pill:focus-within {
    background: var(--surface-paper-bg, var(--bg-paper));
    border-color: color-mix(in srgb, var(--text-accent) 42%, var(--border-hairline));
    box-shadow: 0 2px 12px rgba(45, 36, 24, 0.09);
  }

  .pill-search-icon {
    flex: 0 0 15px;
    width: 15px;
    height: 15px;
    color: var(--text-muted);
  }

  .pill-search-input {
    flex: 1 1 auto;
    min-width: 0;
    border: none;
    background: transparent;
    color: var(--text-primary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    outline: none;
    padding: 0;
  }

  .pill-search-input::placeholder {
    color: var(--text-muted);
  }

  .pill-divider {
    flex: 0 0 1px;
    width: 1px;
    height: 14px;
    background: color-mix(in srgb, var(--text-muted) 26%, transparent);
    margin: 0 2px;
  }

  .pill-open-wrap {
    position: relative;
    display: inline-flex;
  }

  .pill-icon-btn {
    width: 24px;
    height: 24px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    display: grid;
    place-items: center;
    padding: 0;
    cursor: pointer;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .pill-icon-btn:hover:not(:disabled),
  .pill-icon-btn.active {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .pill-icon-btn:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .pill-icon-btn svg {
    width: 15px;
    height: 15px;
  }

  .lib-topbar-right {
    display: flex;
    align-items: center;
    gap: 2px;
    height: 100%;
  }

  .lib-reset-wm-pill {
    height: 26px;
    padding: 0 10px;
    margin-right: 4px;
    border: none;
    border-radius: 999px;
    background: var(--bg-active);
    color: var(--text-accent);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
    white-space: nowrap;
  }

  .lib-reset-wm-pill:hover:not(:disabled) {
    opacity: 0.88;
  }

  .lib-icon-btn {
    width: 30px;
    height: 30px;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--text-secondary);
    display: grid;
    place-items: center;
    padding: 0;
    cursor: pointer;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .lib-sort-wrap {
    position: relative;
    display: inline-flex;
  }

  .lib-icon-btn:hover:not(:disabled),
  .lib-icon-btn.active {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .lib-sort-menu {
    position: absolute;
    top: calc(100% + 6px);
    right: 0;
    min-width: 140px;
    padding: 4px;
    border-radius: 12px;
    background: var(--bg-elevated, var(--bg-paper));
    border: 1px solid var(--border-hairline);
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.14);
    z-index: 80;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .lib-sort-option {
    width: 100%;
    height: 30px;
    padding: 0 10px;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    cursor: pointer;
    text-align: left;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .lib-sort-option:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .lib-sort-option.active {
    color: var(--text-primary);
    font-weight: 600;
  }

  .sort-check {
    width: 13px;
    height: 13px;
    color: var(--text-accent);
    flex-shrink: 0;
  }

  .lib-prune-btn {
    height: 26px;
    padding: 0 11px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .lib-prune-btn:hover:not(:disabled) {
    background: var(--bg-pill-hover);
    color: var(--text-primary);
  }

  .lib-recent-actions {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .lib-clear-recent-btn:hover:not(:disabled) {
    color: var(--error-text);
  }

  .lib-prune-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .lib-toolbar-right {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .lib-stats-badge {
    border: none;
    cursor: pointer;
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    background: var(--bg-pill);
    padding: 3px 9px;
    border-radius: 999px;
    font-variant-numeric: tabular-nums;
  }

  .lib-status-pills {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 999px;
    background: var(--bg-pill);
  }

  .status-pill {
    height: 22px;
    padding: 0 9px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(11px * var(--ui-font-scale, 1));
    cursor: pointer;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .status-pill:hover {
    color: var(--text-primary);
  }

  .status-pill.active {
    background: var(--bg-paper);
    color: var(--text-primary);
    font-weight: 550;
  }

  .lib-tag-strip {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    margin: -8px 0 14px;
  }

  .tag-filter-pill {
    height: 23px;
    padding: 0 10px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(11px * var(--ui-font-scale, 1));
    cursor: pointer;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .tag-filter-pill.active {
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 550;
  }

  .lib-icon-btn:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .lib-icon-btn svg {
    width: 16px;
    height: 16px;
  }

  .lib-settings-pill {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 28px;
    padding: 0 11px;
    margin-left: 2px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .lib-settings-pill:hover:not(:disabled) {
    background: var(--bg-pill-hover);
    color: var(--text-primary);
  }

  .lib-settings-pill:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .lib-settings-pill svg {
    width: 14px;
    height: 14px;
  }

  .lib-update-dot {
    width: 6px;
    height: 6px;
    border-radius: 999px;
    background: var(--brand-dot, #c86a3b);
    flex-shrink: 0;
  }

  .lib-busy-pill {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-accent);
    background: var(--bg-active);
    padding: 2px 10px;
    border-radius: 999px;
  }

  .win-controls {
    display: flex;
    align-items: center;
    gap: 3px;
    height: 100%;
    margin-left: 8px;
    margin-right: 6px;
  }

  .win-btn {
    width: 32px;
    height: 28px;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--text-secondary);
    display: grid;
    place-items: center;
    padding: 0;
    cursor: pointer;
    transition: background-color 0.14s ease, color 0.14s ease, transform 0.1s ease;
  }

  .win-btn:hover {
    background: var(--bg-pill-hover);
    color: var(--text-primary);
  }

  .win-btn:active {
    transform: scale(0.95);
  }

  .win-btn.win-close:hover {
    background: var(--window-close-hover-bg);
    color: var(--window-close-hover-text);
  }

  .win-btn.win-close:active {
    background: var(--window-close-active-bg);
    color: var(--window-close-hover-text);
  }

  .win-btn svg {
    width: 13px;
    height: 13px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.45;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .lib-main {
    flex: 1 1 auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
    padding: 6px 28px 0;
  }

  .lib-content-inner {
    width: 100%;
    max-width: 960px;
    margin-left: auto;
    margin-right: auto;
  }

  .lib-welcome-scroll {
    display: flex;
    align-items: center;
    justify-content: center;
    padding-bottom: 48px;
  }

  .lib-welcome {
    width: 100%;
    max-width: 820px;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    padding: 28px 4px;
  }

  .welcome-spread {
    display: grid;
    grid-template-columns: minmax(0, 1.15fr) minmax(0, 0.95fr);
    gap: 36px;
    align-items: center;
  }

  .welcome-lead {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    text-align: left;
  }

  .welcome-eyebrow {
    display: inline-flex;
    align-items: center;
    gap: 9px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 600;
    letter-spacing: 0.08em;
    color: var(--brand-dot);
    margin-bottom: 14px;
  }

  .welcome-glyph {
    width: 28px;
    height: 28px;
    flex-shrink: 0;
  }

  .welcome-title {
    margin: 0;
    font-family: var(--display-font-family, inherit);
    font-size: calc(30px * var(--ui-font-scale, 1));
    font-weight: 700;
    line-height: 1.28;
    letter-spacing: 0.01em;
    color: var(--text-primary);
  }

  .welcome-subtitle {
    margin: 12px 0 0;
    font-size: calc(13.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    line-height: 1.7;
    max-width: 390px;
  }

  .welcome-actions {
    display: flex;
    align-items: center;
    justify-content: flex-start;
    flex-wrap: wrap;
    gap: 10px;
    margin-top: 26px;
  }

  .welcome-side {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-width: 0;
  }

  .welcome-btn {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 38px;
    padding: 0 18px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
    transition: background-color 0.14s ease, transform 0.12s ease, opacity 0.14s ease;
  }

  .welcome-btn:hover:not(:disabled) {
    background: var(--bg-pill-hover);
  }

  .welcome-btn:active:not(:disabled) {
    transform: scale(0.98);
  }

  .welcome-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .welcome-btn-primary {
    background: var(--text-accent);
    color: var(--bg-paper);
    box-shadow: var(--shadow-sm);
    font-weight: 600;
  }

  .welcome-btn-primary:hover:not(:disabled) {
    background: color-mix(in srgb, var(--text-accent) 90%, #000);
  }

  .welcome-btn-surface {
    background: var(--bg-paper);
    color: var(--text-primary);
    border: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-sm);
    font-weight: 550;
  }

  .welcome-btn-surface:hover:not(:disabled) {
    background: var(--bg-elevated);
  }

  .welcome-btn-secondary {
    background: transparent;
    box-shadow: inset 0 0 0 1px var(--border-hairline);
    color: var(--text-secondary);
  }

  .welcome-btn-secondary:hover:not(:disabled) {
    background: var(--bg-pill);
    color: var(--text-primary);
  }

  .welcome-kbd {
    font-family: ui-monospace, 'Cascadia Mono', monospace;
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    font-weight: 400;
    opacity: 0.72;
  }

  .welcome-busy {
    margin: 14px 0 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-accent);
  }

  .welcome-guide-wrap {
    width: 100%;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    text-align: left;
  }

  .welcome-guide-label {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    padding-left: 4px;
    letter-spacing: 0.04em;
  }

  .welcome-guide-card {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 14px;
    border: none;
    border-radius: 14px;
    background: var(--bg-paper);
    color: var(--text-primary);
    text-align: left;
    cursor: pointer;
    box-shadow: 0 1px 5px rgba(0, 0, 0, 0.05);
    transition: transform 0.14s ease, box-shadow 0.14s ease, background-color 0.14s ease;
  }

  .welcome-guide-card:hover:not(:disabled) {
    transform: translateY(-1px);
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.08);
  }

  .welcome-guide-card:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .guide-icon {
    flex: 0 0 36px;
    width: 36px;
    height: 36px;
    border-radius: 10px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    display: grid;
    place-items: center;
  }

  .guide-icon svg {
    width: 18px;
    height: 18px;
  }

  .guide-meta {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .guide-title-row {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .guide-title {
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 550;
    color: var(--text-primary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .guide-badge {
    flex: 0 0 auto;
    font-size: calc(9.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    letter-spacing: 0.03em;
  }

  .guide-desc {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .guide-arrow {
    flex: 0 0 auto;
    font-size: calc(14px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    transition: transform 0.14s ease, color 0.14s ease;
  }

  .welcome-guide-card:hover:not(:disabled) .guide-arrow {
    transform: translateX(2px);
    color: var(--text-primary);
  }

  .welcome-dropzone {
    width: 100%;
    padding: 24px 18px;
    border: 1.5px dashed color-mix(in srgb, var(--text-muted) 42%, transparent);
    border-radius: 18px;
    background: color-mix(in srgb, var(--bg-paper) 72%, transparent);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 7px;
    text-align: center;
  }

  .dropzone-icon {
    display: grid;
    place-items: center;
    width: 34px;
    height: 34px;
    border-radius: 10px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    margin-bottom: 2px;
  }

  .dropzone-icon svg {
    width: 18px;
    height: 18px;
  }

  .dropzone-title {
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 550;
    color: var(--text-primary);
  }

  .dropzone-desc {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    line-height: 1.6;
  }

  .welcome-continue-wrap {
    width: 100%;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    text-align: left;
  }

  .welcome-continue-card {
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 16px;
    border-radius: 14px;
    background: var(--bg-paper);
    box-shadow: 0 1px 5px rgba(0, 0, 0, 0.05);
  }

  .continue-card-head {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .continue-card-title {
    flex: 1 1 auto;
    min-width: 0;
    font-size: calc(13.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .continue-format-badge {
    flex: 0 0 auto;
    font-size: calc(9.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    letter-spacing: 0.03em;
  }

  .continue-card-progress {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .continue-progress-track {
    flex: 1 1 auto;
    height: 5px;
    border-radius: 999px;
    background: var(--bg-pill-hover);
    overflow: hidden;
  }

  .continue-progress-fill {
    height: 100%;
    border-radius: 999px;
    background: var(--text-accent);
    transition: width 0.2s ease;
  }

  .continue-percent {
    flex: 0 0 auto;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
    font-weight: 500;
    min-width: 34px;
    text-align: right;
  }

  .continue-card-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .continue-time {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .continue-resume-btn {
    flex: 0 0 auto;
    height: 30px;
    padding: 0 14px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    background: var(--bg-pill);
  }

  .bento-strip {
    display: grid;
    grid-template-columns: minmax(0, 1.8fr) minmax(180px, 0.9fr) minmax(112px, 0.48fr);
    gap: 12px;
    margin-bottom: 18px;
    align-items: stretch;
  }

  .bento-strip:not(.has-continue) {
    grid-template-columns: minmax(0, 1fr) minmax(140px, 0.4fr);
  }

  .bento-card {
    border-radius: 16px;
    background: var(--surface-paper-bg, var(--bg-paper));
    border: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-card);
    padding: 12px 14px;
    min-width: 0;
    transition: transform 0.16s ease, box-shadow 0.16s ease, border-color 0.16s ease;
  }

  .bento-continue {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .bento-mini-cover {
    position: relative;
    flex: 0 0 44px;
    width: 44px;
    height: 60px;
    border-radius: 8px;
    overflow: hidden;
    background: linear-gradient(155deg, #233e38, #3b645a);
    color: #fcfbf7;
    display: flex;
    align-items: flex-end;
    justify-content: flex-start;
    padding: 5px;
    font-size: calc(9.5px * var(--ui-font-scale, 1));
    font-weight: 700;
    letter-spacing: 0.04em;
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.14);
  }

  .bento-mini-cover img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
    margin: 0;
  }

  .bento-continue-body {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .bento-eyebrow-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .bento-eyebrow {
    font-size: calc(11px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--brand-dot, #c86a3b);
    letter-spacing: 0.03em;
  }

  .bento-continue-title {
    font-family: var(--display-font-family, inherit);
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 650;
    color: var(--text-primary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .bento-progress-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 2px;
  }

  .bento-continue-actions {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .bento-resume-btn {
    height: 30px;
    padding: 0 14px;
    border: none;
    border-radius: 999px;
    background: var(--text-accent);
    color: var(--bg-paper);
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 600;
    cursor: pointer;
    transition: opacity 0.14s ease, transform 0.12s ease;
  }

  .bento-resume-btn:hover:not(:disabled) {
    opacity: 0.9;
  }

  .bento-resume-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .bento-stats {
    display: flex;
    flex-direction: column;
    justify-content: center;
    align-items: flex-start;
    gap: 3px;
    text-align: left;
    cursor: pointer;
    color: var(--text-primary);
  }

  .bento-stats:hover:not(:disabled) {
    transform: translateY(-1px);
    box-shadow: var(--shadow-card-hover);
  }

  .bento-stats-label {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .bento-stats-value {
    font-size: calc(16px * var(--ui-font-scale, 1));
    font-weight: 700;
    color: var(--text-primary);
    font-variant-numeric: tabular-nums;
  }

  .bento-stats-sub {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
  }

  .bento-import {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 3px;
    cursor: pointer;
    background: var(--bg-active);
    border: 1px dashed color-mix(in srgb, var(--text-accent) 42%, transparent);
    box-shadow: none;
    color: var(--text-accent);
  }

  .bento-import:hover:not(:disabled) {
    transform: translateY(-1px);
    background: color-mix(in srgb, var(--text-accent) 15%, transparent);
  }

  .bento-import-plus {
    font-size: 20px;
    font-weight: 300;
    line-height: 1;
  }

  .bento-import-label {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    white-space: nowrap;
  }

  .mobile-section-heading {
    margin: 0;
    font-family: var(--display-font-family, inherit);
    font-size: calc(20px * var(--ui-font-scale, 1));
    font-weight: 700;
    color: var(--text-primary);
  }

  .continue-strip-progress {
    flex: 1 1 auto;
    min-width: 60px;
    height: 4px;
    border-radius: 999px;
    background: var(--bg-elevated);
    overflow: hidden;
  }

  .continue-strip-collapse {
    flex: 0 0 auto;
    width: 22px;
    height: 22px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    display: grid;
    place-items: center;
    padding: 0;
    cursor: pointer;
  }

  .continue-strip-collapse:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .continue-strip-collapse svg {
    width: 12px;
    height: 12px;
  }

  .continue-strip-collapsed {
    display: flex;
    margin-bottom: 10px;
  }

  .continue-strip-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 10px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
    max-width: 100%;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .continue-strip-toggle:hover {
    background: var(--bg-pill-hover);
    color: var(--text-primary);
  }

  .continue-strip-toggle svg {
    width: 12px;
    height: 12px;
    flex-shrink: 0;
  }

  .lib-toolbar-row {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 18px;
    flex-wrap: wrap;
  }

  .lib-filter-pills {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 3px;
    border-radius: 999px;
    background: var(--bg-elevated);
  }

  .filter-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 12px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
    transition: background-color 0.14s ease, color 0.14s ease, box-shadow 0.14s ease;
  }

  .filter-pill:hover {
    color: var(--text-primary);
  }

  .filter-pill.active {
    background: var(--surface-paper-bg, var(--bg-paper));
    color: var(--text-primary);
    font-weight: 600;
    box-shadow: var(--shadow-sm);
  }

  .filter-count {
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .filter-pill.active .filter-count {
    color: var(--text-secondary);
  }

  .folder-breadcrumb {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .crumb-btn {
    border: none;
    background: transparent;
    color: var(--text-secondary);
    padding: 2px 6px;
    border-radius: 6px;
    cursor: pointer;
  }

  .crumb-btn:hover {
    background: var(--bg-pill);
    color: var(--text-primary);
  }

  .crumb-current {
    color: var(--text-primary);
    font-weight: 550;
  }

  .lib-scroll {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding-bottom: 32px;
    scrollbar-width: thin;
  }

  .lib-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(144px, 168px));
    gap: 24px 20px;
    align-items: start;
  }

  .lib-list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-width: 960px;
  }

  .list-add-row {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 6px;
    padding: 9px 14px;
    border: none;
    border-radius: 12px;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    cursor: pointer;
    text-align: left;
    transition: background-color 0.14s ease, color 0.14s ease;
  }

  .list-add-row:hover:not(:disabled) {
    background: var(--bg-pill);
    color: var(--text-primary);
  }

  .list-add-row:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .list-add-icon {
    width: 36px;
    height: 36px;
    border-radius: 9px;
    background: var(--bg-pill);
    display: grid;
    place-items: center;
    font-size: calc(20px * var(--ui-font-scale, 1));
    font-weight: 300;
    line-height: 1;
  }

  .add-book-card {
    aspect-ratio: 3 / 4.1;
    width: 100%;
    border: none;
    border-radius: 10px;
    background: var(--bg-pill);
    color: var(--text-muted);
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    cursor: pointer;
    transition: background-color 0.16s ease, color 0.16s ease, transform 0.16s ease;
  }

  .add-book-card:hover:not(:disabled) {
    background: var(--bg-pill-hover);
    color: var(--text-primary);
    transform: translateY(-2px);
  }

  .add-book-card:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .add-plus {
    font-size: 36px;
    font-weight: 200;
    line-height: 1;
  }

  .add-label {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .folder-card {
    border: none;
    background: transparent;
    padding: 0;
    text-align: left;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .folder-card-cover {
    aspect-ratio: 3 / 4.1;
    width: 100%;
    border-radius: 10px;
    background: var(--bg-paper);
    display: grid;
    place-items: center;
    color: var(--text-secondary);
    transition: transform 0.16s ease, box-shadow 0.16s ease;
  }

  .folder-card:hover:not(:disabled) .folder-card-cover {
    transform: translateY(-2px);
    box-shadow: 0 6px 18px rgba(0, 0, 0, 0.08);
    color: var(--text-primary);
  }

  .folder-card-cover svg {
    width: 44px;
    height: 44px;
  }

  .folder-card-meta {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 0 2px;
  }

  .folder-card-name {
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .folder-card-count {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .lib-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: 72px 24px;
    text-align: center;
    gap: 8px;
  }

  .lib-empty-title {
    margin: 0;
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
  }

  .lib-empty-desc {
    margin: 0;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    max-width: 340px;
    line-height: 1.6;
  }

  .lib-empty-btn {
    margin-top: 10px;
    height: 32px;
    padding: 0 16px;
    border: none;
    border-radius: 999px;
    background: var(--bg-paper);
    color: var(--text-primary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 550;
    cursor: pointer;
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.08);
  }

  .lib-empty-btn:hover:not(:disabled) {
    background: var(--bg-elevated);
  }

  .lib-sample-hint {
    margin-top: 18px;
  }

  .sample-link-btn {
    border: none;
    background: transparent;
    color: var(--text-accent);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    cursor: pointer;
    padding: 4px 6px;
    border-radius: 6px;
  }

  .sample-link-btn:hover:not(:disabled) {
    background: var(--bg-pill);
  }

  .library-shell.mobile-library {
    padding-top: env(safe-area-inset-top, 0px);
  }

  .library-shell.mobile-library .lib-topbar {
    grid-template-columns: auto minmax(110px, 1fr) auto;
    padding: 8px 12px;
    gap: 8px;
  }

  .library-shell.mobile-library .lib-main {
    padding: 10px 14px 0;
  }

  .library-shell.mobile-library .lib-scroll {
    padding-bottom: calc(env(safe-area-inset-bottom, 0px) + 96px);
  }

  .library-shell.mobile-library .bento-strip {
    grid-template-columns: 1fr;
    gap: 10px;
  }

  .library-shell.mobile-library .bento-stats,
  .library-shell.mobile-library .bento-import {
    display: none;
  }

  .library-shell.mobile-library .welcome-spread {
    grid-template-columns: 1fr;
    gap: 22px;
  }

  .library-shell.mobile-library .lib-grid {
    grid-template-columns: repeat(auto-fill, minmax(108px, 1fr));
    gap: 16px 12px;
  }

  @media (max-width: 780px) {
    .bento-strip {
      grid-template-columns: 1fr;
    }

    .bento-import {
      display: none;
    }
  }

  @media (max-width: 720px) {
    .lib-topbar {
      grid-template-columns: auto minmax(140px, 1fr) auto;
      padding-left: 12px;
      gap: 8px;
    }

    .lib-brand-name {
      display: none;
    }

    .lib-main {
      padding: 8px 16px 0;
    }

    .welcome-spread {
      grid-template-columns: 1fr;
      gap: 24px;
    }

    .welcome-title {
      font-size: calc(24px * var(--ui-font-scale, 1));
    }

    .lib-grid {
      grid-template-columns: repeat(auto-fill, minmax(124px, 1fr));
      gap: 18px 14px;
    }
  }

  .lib-format-chips,
  .lib-status-pills {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .format-chip,
  .lib-batch-toggle {
    height: 26px;
    padding: 0 10px;
    border: 1px solid var(--border-hairline);
    border-radius: 999px;
    background: var(--bg-paper);
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    line-height: 1.4;
    cursor: pointer;
    transition: background-color 0.14s ease, border-color 0.14s ease, color 0.14s ease;
  }

  .format-chip:hover,
  .lib-batch-toggle:hover {
    background: var(--bg-elevated);
    color: var(--text-primary);
  }

  .format-chip.active,
  .lib-batch-toggle.active {
    background: var(--bg-active);
    border-color: color-mix(in srgb, var(--text-accent) 42%, transparent);
    color: var(--text-accent);
    font-weight: 600;
  }

  .lib-folder-filter {
    height: 26px;
    padding: 0 10px;
    border: 1px solid var(--border-hairline);
    border-radius: 999px;
    background: var(--bg-paper);
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .lib-batch-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin: 0 0 12px;
    padding: 8px 14px;
    border: 1px solid var(--border-hairline);
    border-radius: 14px;
    background: var(--bg-paper);
    box-shadow: var(--shadow-sm);
    font-size: calc(12px * var(--ui-font-scale, 1));
  }

  .lib-batch-count {
    font-weight: 600;
    color: var(--text-primary);
  }

  .lib-batch-btn {
    height: 26px;
    padding: 0 10px;
    border: 1px solid var(--border-hairline);
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .lib-batch-btn:hover:not(:disabled) {
    background: var(--bg-elevated);
    color: var(--text-primary);
  }

  .lib-batch-btn.active {
    background: var(--bg-active);
    border-color: color-mix(in srgb, var(--text-accent) 42%, transparent);
    color: var(--text-accent);
  }

  .lib-batch-danger {
    color: var(--error-text, #9f2d20);
  }

  .lib-batch-tag-form {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding-top: 8px;
    border-top: 1px dashed var(--border-hairline);
  }

  .lib-batch-tag-input {
    min-width: 180px;
    flex: 1;
    height: 28px;
    padding: 0 10px;
    border: 1px solid var(--border-hairline);
    border-radius: 999px;
    background: var(--bg-app);
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
  }

  .lib-batch-tag-remove {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .lib-batch-tag-check {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    cursor: pointer;
  }
</style>
