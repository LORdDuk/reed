<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { tick, untrack } from 'svelte';
  import { normalizeCoverKey } from '../bookCovers';
  import { createShelfWindow, useBookCovers, type ShelfScrollPositions } from '../shelfWindow.svelte';
  import { getFormatBadge } from '../formats';
  import type {
    BookCustomMeta,
    DocumentFormat,
    FavoriteEntry,
    LibraryBookItem,
    LibrarySortMode,
    LibraryStatusFilter,
    LibraryViewMode,
    RecentEntry,
    WorkspaceSnapshot,
  } from '../types';
  import MobileBookCard from './MobileBookCard.svelte';
  import MobileLibraryFilterSheet from './MobileLibraryFilterSheet.svelte';
  import {
    classifyRecentTimeGroup,
    deriveMobileLibraryCatalog,
    filterAndSortMobileBooks,
    formatLastOpened,
    normalizePathKey,
    progressPercent,
    type MobileLibraryBookEntry,
  } from './mobileLibraryModel';

  const VIEW_MODE_STORAGE_KEY = 'reed:library-view-mode';
  const SORT_MODE_STORAGE_KEY = 'reed:library-sort-mode';

  type ShelfSegment = 'all' | 'favorites' | 'folders';

  interface Props {
    mode: 'shelf' | 'recent';
    workspaces: WorkspaceSnapshot[];
    recentFiles: RecentEntry[];
    favoriteFiles: FavoriteEntry[];
    readingProgress: Record<string, number>;
    currentLocation?: { path: string; label: string } | null;
    bookTags?: Record<string, string[]>;
    bookMetadata?: Record<string, BookCustomMeta>;
    samplesAvailable: boolean;
    busyLabel?: string | null;
    initializing?: boolean;
    disabled?: boolean;
    selectedFolderPath?: string | null;
    onSelectFolderPath?: (path: string | null) => void;
    onCloseFolder?: (rootPath: string) => Promise<void>;
    onSelectionModeChange?: (active: boolean) => void;
    onBookActionSheet?: (item: LibraryBookItem, inRecent: boolean) => void;
    onOpenFile: () => void;
    onOpenFolder: () => void;
    onOpenSources?: () => void;
    onImportFiles?: () => void;
    shelfNotice?: import('svelte').Snippet;
    scrollPositions?: ShelfScrollPositions;
    onImportFolder?: () => void;
    onOpenSamples: () => void;
    onOpenBook: (item: LibraryBookItem) => void;
    onAddToShelf?: (path: string) => void;
    onBatchUpdateTags?: (paths: string[], addTags: string[], removeTags: string[]) => void;
    onBatchRemoveShelfItems?: (paths: string[]) => void;
    onBatchRemoveRecent?: (paths: string[]) => void;
    onPruneMissingRecent?: () => void;
    onClearRecent?: () => void;
  }

  let {
    mode,
    workspaces,
    recentFiles,
    favoriteFiles,
    readingProgress,
    currentLocation = null,
    bookTags = {},
    bookMetadata = {},
    samplesAvailable,
    busyLabel = null,
    initializing = false,
    disabled = false,
    selectedFolderPath = null,
    onSelectFolderPath,
    onCloseFolder,
    onSelectionModeChange,
    onBookActionSheet,
    onOpenFile,
    onOpenFolder,
    onOpenSources,
    onImportFiles,
    shelfNotice,
    scrollPositions = new Map(),
    onImportFolder,
    onOpenSamples,
    onOpenBook,
    onAddToShelf,
    onBatchUpdateTags,
    onBatchRemoveShelfItems,
    onBatchRemoveRecent,
    onPruneMissingRecent,
    onClearRecent,
  }: Props = $props();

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

  let shelfSegment = $state<ShelfSegment>('all');
  let searchOpen = $state(false);
  let searchQuery = $state('');
  let searchInputEl = $state<HTMLInputElement | null>(null);
  let statusFilter = $state<LibraryStatusFilter>('all');
  let formatFilter = $state<DocumentFormat | 'all'>('all');
  let folderFilter = $state('all');
  let selectedTag = $state<string | null>(null);
  let viewMode = $state<LibraryViewMode>(loadInitialViewMode());
  let sortMode = $state<LibrarySortMode>(loadInitialSortMode());
  let filterSheetOpen = $state(false);
  let importSheetOpen = $state(false);
  let recentCleanSheetOpen = $state(false);
  let selectionMode = $state(false);
  let selectedKeys = $state<Set<string>>(new Set());
  let batchTagOpen = $state(false);
  let batchAddTagsInput = $state('');
  let batchRemoveTags = $state<Set<string>>(new Set());
  let inlineSheetEl = $state<HTMLDivElement | null>(null);
  let inlinePreviouslyFocused: HTMLElement | null = null;
  const anyInlineSheetOpen = $derived(importSheetOpen || recentCleanSheetOpen || batchTagOpen);

  function closeInlineSheets() {
    importSheetOpen = false;
    recentCleanSheetOpen = false;
    batchTagOpen = false;
  }

  $effect(() => {
    if (!anyInlineSheetOpen) return;
    inlinePreviouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    void tick().then(() => {
      if (!anyInlineSheetOpen || !inlineSheetEl) return;
      const firstFocusable = inlineSheetEl.querySelector<HTMLElement>(
        'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])',
      );
      firstFocusable?.focus();
    });

    const handleKeyDown = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Escape') {
        if (
          document.querySelector(
            '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"], [data-modal-layer="rename-dialog"], [data-modal-layer="book-meta-modal"], [data-modal-layer="tag-editor-modal"], [data-modal-layer="mobile-action-sheet"]',
          ) !== null ||
          (event.target instanceof Element && event.target.closest('[data-escape-local]') !== null) ||
          document.activeElement?.closest('[data-escape-local]') !== null
        ) {
          return;
        }
        event.preventDefault();
        event.stopImmediatePropagation();
        closeInlineSheets();
        return;
      }
      if (event.key === 'Tab' && inlineSheetEl) {
        const focusables = Array.from(
          inlineSheetEl.querySelectorAll<HTMLElement>(
            'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])',
          ),
        );
        if (focusables.length === 0) {
          event.preventDefault();
          return;
        }
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        const active = document.activeElement;
        if (event.shiftKey) {
          if (active === first || !inlineSheetEl.contains(active)) {
            event.preventDefault();
            last.focus();
          }
        } else if (active === last || !inlineSheetEl.contains(active)) {
          event.preventDefault();
          first.focus();
        }
      }
    };

    window.addEventListener('keydown', handleKeyDown, true);
    return () => {
      window.removeEventListener('keydown', handleKeyDown, true);
      if (inlinePreviouslyFocused && document.contains(inlinePreviouslyFocused)) {
        inlinePreviouslyFocused.focus();
      }
      inlinePreviouslyFocused = null;
    };
  });

  $effect(() => {
    onSelectionModeChange?.(mode === 'shelf' && selectionMode);
  });

  $effect(() => {
    if (mode !== 'shelf' && selectionMode) {
      selectionMode = false;
      clearSelection();
    }
  });

  export function dismissTransientUi(): boolean {
    if (batchTagOpen) {
      batchTagOpen = false;
      return true;
    }
    if (importSheetOpen) {
      importSheetOpen = false;
      return true;
    }
    if (recentCleanSheetOpen) {
      recentCleanSheetOpen = false;
      return true;
    }
    if (filterSheetOpen) {
      filterSheetOpen = false;
      return true;
    }
    if (selectionMode) {
      selectionMode = false;
      clearSelection();
      return true;
    }
    if (searchOpen) {
      searchOpen = false;
      searchQuery = '';
      return true;
    }
    if (shelfSegment === 'folders' && selectedFolderPath) {
      onSelectFolderPath?.(null);
      return true;
    }
    return false;
  }

  const catalog = $derived(
    deriveMobileLibraryCatalog({
      workspaces,
      recentFiles,
      favoriteFiles,
      readingProgress,
      bookTags,
      bookMetadata,
    }),
  );

  const recentKeySet = $derived(new Set(recentFiles.map((r) => normalizePathKey(r.path))));

  const activeFolder = $derived.by(() => {
    if (!selectedFolderPath) return null;
    const target = normalizePathKey(selectedFolderPath);
    return catalog.folderEntries.find((f) => normalizePathKey(f.path) === target) ?? null;
  });

  const effectiveFolderFilter = $derived(
    mode === 'shelf' && shelfSegment === 'all' ? folderFilter : 'all',
  );

  $effect(() => {
    if (formatFilter !== 'all' && !catalog.availableFormats.includes(formatFilter)) {
      formatFilter = 'all';
    }
    if (selectedTag !== null && !catalog.allTags.includes(selectedTag)) {
      selectedTag = null;
    }
    if (
      folderFilter !== 'all' &&
      folderFilter !== '__standalone__' &&
      !catalog.folderEntries.some((f) => normalizePathKey(f.path) === normalizePathKey(folderFilter))
    ) {
      folderFilter = 'all';
    }
  });

  const activeFilterCount = $derived(
    (statusFilter !== 'all' ? 1 : 0) +
      (formatFilter !== 'all' ? 1 : 0) +
      (effectiveFolderFilter !== 'all' ? 1 : 0) +
      (selectedTag !== null ? 1 : 0) +
      (sortMode !== 'recent-desc' ? 1 : 0),
  );

  const hasContentFilters = $derived(
    Boolean(searchQuery.trim()) ||
      statusFilter !== 'all' ||
      formatFilter !== 'all' ||
      effectiveFolderFilter !== 'all' ||
      selectedTag !== null,
  );

  const basePool = $derived.by((): MobileLibraryBookEntry[] => {
    if (mode === 'recent') return catalog.historyBooks;
    if (shelfSegment === 'favorites') return catalog.favoriteBooks;
    if (shelfSegment === 'folders') return activeFolder ? activeFolder.items : [];
    return catalog.shelfBooks;
  });

  const visibleBooks = $derived(
    filterAndSortMobileBooks(basePool, {
      searchQuery,
      statusFilter,
      formatFilter,
      folderFilter: effectiveFolderFilter,
      selectedTag,
      sortMode,
    }),
  );

  const visibleFolders = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    let list = catalog.folderEntries;
    if (q) {
      list = list.filter(
        (f) =>
          f.name.toLowerCase().includes(q) ||
          f.items.some((b) => b.title.toLowerCase().includes(q)),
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

  const recentGroups = $derived.by(() => {
    const today: MobileLibraryBookEntry[] = [];
    const yesterday: MobileLibraryBookEntry[] = [];
    const earlier: MobileLibraryBookEntry[] = [];
    for (const book of catalog.historyBooks) {
      const bucket = classifyRecentTimeGroup(book.lastOpenedAt);
      if (bucket === 'today') today.push(book);
      else if (bucket === 'yesterday') yesterday.push(book);
      else earlier.push(book);
    }
    return [
      { key: 'today', label: '今天', items: today },
      { key: 'yesterday', label: '昨天', items: yesterday },
      { key: 'earlier', label: '更早', items: earlier },
    ].filter((g) => g.items.length > 0);
  });

  const selectedBookItems = $derived(
    visibleBooks.filter((b) => selectedKeys.has(normalizePathKey(b.path))),
  );
  const selectedAnyPaths = $derived(selectedBookItems.map((b) => b.path));
  const selectedSingleFilePaths = $derived(
    selectedBookItems.filter((b) => b.workspaceKind === 'single-file').map((b) => b.path),
  );

  $effect(() => {
    if (!selectionMode) return;
    const visibleKeySet = new Set(visibleBooks.map((b) => normalizePathKey(b.path)));
    const cur = untrack(() => selectedKeys);
    let pruned = false;
    const next = new Set<string>();
    for (const key of cur) {
      if (visibleKeySet.has(key)) next.add(key);
      else pruned = true;
    }
    if (pruned) selectedKeys = next;
  });

  function setViewMode(next: LibraryViewMode) {
    viewMode = next;
    try {
      window.localStorage.setItem(VIEW_MODE_STORAGE_KEY, next);
    } catch {
      // Ignore storage access errors
    }
  }

  function setSortMode(next: LibrarySortMode) {
    sortMode = next;
    try {
      window.localStorage.setItem(SORT_MODE_STORAGE_KEY, next);
    } catch {
      // Ignore storage access errors
    }
  }

  function resetFilters() {
    setSortMode('recent-desc');
    statusFilter = 'all';
    formatFilter = 'all';
    folderFilter = 'all';
    selectedTag = null;
    searchQuery = '';
  }

  function toggleSelectBook(path: string) {
    const key = normalizePathKey(path);
    const next = new Set(selectedKeys);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    selectedKeys = next;
  }

  function toggleSelectAll() {
    const allVisibleSelected =
      visibleBooks.length > 0 &&
      visibleBooks.every((b) => selectedKeys.has(normalizePathKey(b.path)));
    if (allVisibleSelected) {
      selectedKeys = new Set();
    } else {
      selectedKeys = new Set(visibleBooks.map((b) => normalizePathKey(b.path)));
    }
  }

  function clearSelection() {
    selectedKeys = new Set();
    batchTagOpen = false;
    batchAddTagsInput = '';
    batchRemoveTags = new Set();
  }

  function toggleBatchRemoveTag(tag: string) {
    const next = new Set(batchRemoveTags);
    if (next.has(tag)) next.delete(tag);
    else next.add(tag);
    batchRemoveTags = next;
  }

  function applyBatchTags() {
    const addTags = Array.from(
      new Set(
        batchAddTagsInput
          .split(/[\s,，]+/)
          .map((t) => t.trim())
          .filter(Boolean),
      ),
    );
    onBatchUpdateTags?.(selectedAnyPaths, addTags, [...batchRemoveTags]);
    batchTagOpen = false;
    batchAddTagsInput = '';
    batchRemoveTags = new Set();
  }

  function toggleSearch() {
    searchOpen = !searchOpen;
    if (!searchOpen) {
      searchQuery = '';
    } else {
      queueMicrotask(() => searchInputEl?.focus());
    }
  }

  const showWelcome = $derived(mode === 'shelf' && catalog.isEmptyWelcome && !hasContentFilters);
  const showContinueCard = $derived(
    mode === 'shelf' &&
      !showWelcome &&
      shelfSegment === 'all' &&
      sortMode === 'recent-desc' &&
      !searchOpen &&
      !hasContentFilters &&
      !selectionMode &&
      catalog.continueBook !== null,
  );
  // Only the default view promotes a book. Selection, sorting and filtering use the full pool.
  const displayedBooks = $derived.by(() => {
    const resume = catalog.continueBook;
    if (!showContinueCard || !resume) return visibleBooks;
    const key = normalizePathKey(resume.path);
    return visibleBooks.filter((book) => normalizePathKey(book.path) !== key);
  });
  const shelf = createShelfWindow(
    () => displayedBooks,
    () => viewMode,
    () => [mode, shelfSegment, selectedFolderPath, searchQuery, statusFilter, formatFilter, folderFilter, selectedTag, sortMode],
    () => scrollPositions,
  );
  const coverState = useBookCovers(() => mode === 'recent' ? catalog.historyBooks : shelf.books);
  const covers = $derived(coverState.value);

  const showBatchBar = $derived(mode === 'shelf' && selectionMode);
</script>

<div class="ml-shell">
  {#if initializing}
    <header class="ml-header">
      <div class="ml-title-group"><h1>{mode === 'recent' ? '最近阅读' : '书架'}</h1></div>
    </header>
    <div class="ml-empty-block" role="status">
      <p class="ml-empty-desc">{mode === 'recent' ? '正在加载阅读记录…' : '正在加载书架…'}</p>
    </div>
  {:else if mode === 'recent'}
    <header class="ml-header">
      <div class="ml-title-group">
        <h1>最近阅读</h1>
      </div>
      {#if catalog.historyBooks.length > 0 && (onPruneMissingRecent || onClearRecent)}
        <button
          type="button"
          class="ml-text-action"
          {disabled}
          onclick={() => (recentCleanSheetOpen = true)}
        >
          清理
        </button>
      {/if}
    </header>

    <div class="ml-scroll">
      {#if catalog.historyBooks.length === 0}
        <div class="ml-empty-block">
          <p class="ml-empty-title">还没有浏览记录</p>
          <p class="ml-empty-desc">打开或导入任意本地文档后，阅读足迹会自动记录在这里。</p>
        </div>
      {:else}
        <div class="ml-recent-groups">
          {#each recentGroups as group (group.key)}
            <section class="ml-recent-group">
              <h2 class="ml-group-label">{group.label}</h2>
              <div class="ml-recent-list">
                {#each group.items as book (book.path)}
                  {@const badge = getFormatBadge(book.format, book.fileName)}
                  {@const pct = progressPercent(book.progress)}
                  {@const cover = covers[normalizeCoverKey(book.path, book.modifiedAt)] ?? null}
                  {@const opened = formatLastOpened(book.lastOpenedAt)}
                  <div class="ml-recent-card">
                    <div
                      class="ml-recent-main"
                      role="button"
                      tabindex={disabled ? -1 : 0}
                      aria-label={`打开 ${book.title}`}
                      onclick={() => !disabled && onOpenBook(book)}
                      onkeydown={(e) => {
                        if (e.key === 'Enter' || e.key === ' ') {
                          e.preventDefault();
                          if (!disabled) onOpenBook(book);
                        }
                      }}
                    >
                      <div class="ml-recent-cover" aria-hidden="true">
                        {#if cover}
                          <img src={cover} alt="" loading="lazy" decoding="async" />
                        {:else}
                          <span>{badge?.label ?? 'DOC'}</span>
                        {/if}
                      </div>

                      <div class="ml-recent-info">
                        <div class="ml-recent-title">{book.title}</div>
                        <div class="ml-recent-meta">
                          {#if opened}
                            <span>{opened}</span>
                            <span>·</span>
                          {/if}
                          <span>{pct >= 100 ? '已读完' : pct > 0 ? `已读 ${pct}%` : '未读'}</span>
                        </div>
                      </div>
                    </div>

                    {#if book.inShelf || !onAddToShelf}
                      <button
                        type="button"
                        class="ml-pill-btn ml-pill-soft"
                        {disabled}
                        onclick={() => onOpenBook(book)}
                      >
                        继续
                      </button>
                    {:else}
                      <button
                        type="button"
                        class="ml-pill-btn ml-pill-outline"
                        {disabled}
                        onclick={() => onAddToShelf(book.path)}
                      >
                        加入书架
                      </button>
                    {/if}

                    {#if onBookActionSheet}
                      <button
                        type="button"
                        class="ml-icon-more"
                        aria-label={`更多操作 ${book.title}`}
                        {disabled}
                        onclick={() => onBookActionSheet(book, true)}
                      >
                        <svg viewBox="0 0 24 24" aria-hidden="true">
                          <circle cx="12" cy="6" r="1.8" fill="currentColor" />
                          <circle cx="12" cy="12" r="1.8" fill="currentColor" />
                          <circle cx="12" cy="18" r="1.8" fill="currentColor" />
                        </svg>
                      </button>
                    {/if}
                  </div>
                {/each}
              </div>
            </section>
          {/each}
        </div>
      {/if}
    </div>
  {:else if showWelcome}
    <header class="ml-header">
      <div class="ml-title-group">
        <h1>书架</h1>
      </div>
    </header>

    {@render shelfNotice?.()}
    <div class="ml-scroll ml-welcome-scroll">
      <section class="ml-welcome" aria-label="欢迎使用留白">
        <div class="ml-welcome-mark" aria-hidden="true">
          <svg viewBox="0 0 1024 1024">
            <path
              d="M 82 68 C 198 68, 304 94, 386 148 L 386 956 L 82 956 Z"
              fill="currentColor"
            />
            <path
              d="M 502 148 C 600 94, 734 68, 892 68 L 892 372 C 892 518, 824 614, 728 652 L 948 956 L 774 956 L 594 696 C 564 706, 532 712, 502 718 L 502 574 C 638 552, 748 488, 748 364 L 748 224 C 660 224, 568 258, 502 318 Z"
              fill="currentColor"
            />
            <circle cx="642" cy="408" r="64" fill="var(--brand-dot, #c86a3b)" />
          </svg>
        </div>

        <h2 class="ml-welcome-title">开始你的纸感阅读</h2>
        <p class="ml-welcome-desc">
          本地离线保存，无账号打扰。支持 EPUB、PDF、Markdown、Office、MOBI、TXT、HTML 与 CBZ。
        </p>

        {#if busyLabel}
          <p class="ml-busy-note" role="status">{busyLabel}</p>
        {/if}

        <div class="ml-welcome-actions">
          <button
            type="button"
            class="ml-welcome-card is-primary"
            {disabled}
            onclick={() => (onImportFiles ?? onOpenFile)()}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M12 5v14M5 12h14" />
            </svg>
            <div class="ml-welcome-copy">
              <strong>导入本地文档</strong>
              <span>从手机存储选择一个或多个文件</span>
            </div>
          </button>

          <button
            type="button"
            class="ml-welcome-card"
            {disabled}
            onclick={() => (onImportFolder ?? onOpenFolder)()}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path
                d="M3.5 7.5a2 2 0 0 1 2-2h4.2l1.8 2H18.5a2 2 0 0 1 2 2v7.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2V7.5z"
              />
            </svg>
            <div class="ml-welcome-copy">
              <strong>同步手机文件夹</strong>
              <span>授权目录后自动发现新书籍</span>
            </div>
          </button>

          {#if onOpenSources}
            <button type="button" class="ml-welcome-card" {disabled} onclick={onOpenSources}>
              <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="9" /><path d="M3 12h18M12 3q-8 9 0 18q8-9 0-18" /></svg>
              <div class="ml-welcome-copy"><strong>远程书库</strong><span>连接书源，下载到本地书架</span></div>
            </button>
          {/if}
          {#if samplesAvailable || catalog.starterGuide}
            <button
              type="button"
              class="ml-welcome-card"
              {disabled}
              onclick={() =>
                catalog.starterGuide ? onOpenBook(catalog.starterGuide) : onOpenSamples()}
            >
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20" />
                <path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z" />
              </svg>
              <div class="ml-welcome-copy">
                <strong>先读《留白使用指南》</strong>
                <span>了解批注、双链与纸感排版</span>
              </div>
              <span class="ml-chevron" aria-hidden="true">›</span>
            </button>
          {/if}
        </div>
      </section>
    </div>
  {:else}
    <header class="ml-header">
      <div class="ml-title-group">
        <h1>书架</h1>
        <span class="ml-count">{catalog.shelfBooks.length} 册</span>
      </div>
      <div class="ml-header-actions">
        <button
          type="button"
          class="ml-icon-btn"
          class:active={searchOpen}
          aria-label="搜索书架"
          aria-pressed={searchOpen}
          {disabled}
          onclick={toggleSearch}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <circle cx="11" cy="11" r="6.5" />
            <path d="M16 16l4.5 4.5" />
          </svg>
        </button>
        <button
          type="button"
          class="ml-icon-btn"
          aria-label="导入书籍"
          {disabled}
          onclick={() => (importSheetOpen = true)}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M12 5v14M5 12h14" />
          </svg>
        </button>
      </div>
    </header>

    {@render shelfNotice?.()}
    {#if searchOpen}
      <div class="ml-search-wrap">
        <div class="ml-search-box">
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <circle cx="11" cy="11" r="6.5" />
            <path d="M16 16l4 4" />
          </svg>
          <input
            bind:this={searchInputEl}
            type="text"
            bind:value={searchQuery}
            placeholder="搜索书名、作者或格式..."
            aria-label="搜索书架"
            {disabled}
          />
          {#if searchQuery}
            <button
              type="button"
              class="ml-search-clear"
              aria-label="清空搜索"
              onclick={() => {
                searchQuery = '';
                searchInputEl?.focus();
              }}
            >
              ×
            </button>
          {/if}
        </div>
      </div>
    {/if}

    <div class="ml-scroll" class:has-batch-bar={showBatchBar} bind:this={shelf.elements.viewport}>
      {#if busyLabel}
        <div class="ml-busy-pill" role="status">{busyLabel}</div>
      {/if}

      {#if showContinueCard && catalog.continueBook}
        {@const cb = catalog.continueBook}
        {@const cbPct = progressPercent(cb.progress)}
        {@const location = currentLocation && normalizePathKey(currentLocation.path) === normalizePathKey(cb.path)
          ? currentLocation.label : ''}
        <div class="ml-continue-card">
          <svg class="ml-resume-art" viewBox="0 0 350 146" aria-hidden="true">
            <defs>
              <linearGradient id="ml-reed-water" x2="0" y2="1">
                <stop stop-color="#b9d4c3" />
                <stop offset="1" stop-color="#88b8aa" />
              </linearGradient>
              <g id="ml-reed-stalk">
                <path d="M0 0Q1-43-10-77Q3-43 2 0M1 0Q-3-34-24-44Q-4-31 1 0M1-3Q3-39 20-53Q7-35 1-3" />
                <path d="M-9-74Q-17-80-16-94Q-9-86-9-74" />
              </g>
            </defs>
            <circle class="sun" fill="#dc8156" cx="248" cy="44" r="24" />
            <path
              class="birds"
              d="M186 38q4-1 7 3 2-6 8-6m5-9q3-2 5 1 2-4 6-4m-12 21q3-1 5 1 1-3 5-3"
              fill="none"
              stroke="#275447"
              stroke-width="1.3"
            />
            <g class="shore">
              <path fill="#b4cbbd" d="M0 84Q90 59 168 77T276 73L297 68 325 51 350 45V122H0Z" />
              <path fill="#85aa9a" d="M0 90L110 82Q134 72 172 81T230 86L252 94 285 79 307 80 350 57V122H0Z" />
              <path fill="#598979" d="M0 118V90L170 87 189 93 211 103 282 90 312 83 350 72V118Z" />
              <path fill="url(#ml-reed-water)" d="M0 97H279L322 105 256 116 350 146H0Z" />
              <path fill="none" stroke="#e7e8c9" d="M209 102h39m7 0h3m-30 3h12m-24 4h16m-42 5h30m9 9h24m-8 4h22m-41 4h9" />
              <path fill="#173f38" d="M225 117l34-1-7 5h-21zm15-2 1-12 6 12z" />
              <path fill="#326554" d="M239 146q48-12 111-29v29" />
            </g>
            <g class="foreground" fill="#285c4e">
              <use href="#ml-reed-stalk" transform="translate(286 154) scale(.74)" />
              <use href="#ml-reed-stalk" transform="translate(304 153) scale(-.9 .96)" />
              <use href="#ml-reed-stalk" transform="translate(333 156) scale(1.2 1.28)" />
              <use href="#ml-reed-stalk" transform="translate(348 153) scale(-1.1 1.15)" />
            </g>
            <g class="foreground-deep" fill="#143e38">
              <use href="#ml-reed-stalk" transform="translate(274 151) rotate(-11) scale(.66)" />
              <use href="#ml-reed-stalk" transform="translate(304 153) rotate(-9) scale(.85)" />
              <use href="#ml-reed-stalk" transform="translate(318 152) rotate(19) scale(.89)" />
              <use href="#ml-reed-stalk" transform="translate(338 150) rotate(-18)" />
            </g>
          </svg>
          <button type="button" class="ml-resume" {disabled} onclick={() => onOpenBook(cb)}>
            <span class="ml-continue-eyebrow">
              <svg viewBox="0 0 14 18" width="12" height="15" aria-hidden="true">
                <path fill="currentColor" d="M1 0h12v18l-6-4-6 4z" />
              </svg>
              继续阅读
            </span>
            <strong class="ml-continue-title">{cb.title}</strong>
            <span class="ml-continue-progress">
              {#if location}<span>{location}</span>{/if}
              <span>全书 {cbPct}%</span>
            </span>
            <span class="ml-continue-btn">接着读 <span aria-hidden="true">→</span></span>
          </button>
          {#if onBookActionSheet}
            <button
              type="button"
              class="ml-icon-btn ml-resume-more"
              aria-label={`更多操作 ${cb.title}`}
              {disabled}
              onclick={() => onBookActionSheet?.(cb, recentKeySet.has(normalizePathKey(cb.path)))}
            >
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M5 12h.1M12 12h.1M19 12h.1" stroke-width="3.5" />
              </svg>
            </button>
          {/if}
        </div>
      {/if}

      <div class="ml-sub-row">
        <div class="ml-seg" role="tablist" aria-label="书架分类">
          <button
            type="button"
            role="tab"
            class="ml-seg-btn"
            class:active={shelfSegment === 'all'}
            aria-selected={shelfSegment === 'all'}
            onclick={() => {
              shelfSegment = 'all';
              onSelectFolderPath?.(null);
            }}
          >
            全部
          </button>
          <button
            type="button"
            role="tab"
            class="ml-seg-btn"
            class:active={shelfSegment === 'favorites'}
            aria-selected={shelfSegment === 'favorites'}
            onclick={() => {
              shelfSegment = 'favorites';
              onSelectFolderPath?.(null);
            }}
          >
            收藏
          </button>
          <button
            type="button"
            role="tab"
            class="ml-seg-btn"
            class:active={shelfSegment === 'folders'}
            aria-selected={shelfSegment === 'folders'}
            onclick={() => {
              shelfSegment = 'folders';
              selectionMode = false;
              clearSelection();
            }}
          >
            文件夹
          </button>
        </div>

        {#if shelfSegment !== 'folders' || activeFolder}
          <button
            type="button"
            class="ml-icon-btn ml-layout"
            aria-label={viewMode === 'grid' ? '切换为列表' : '切换为网格'}
            onclick={() => setViewMode(viewMode === 'grid' ? 'list' : 'grid')}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              {#if viewMode === 'grid'}
                <path d="M4 5h1M9 5h11M4 12h1M9 12h11M4 19h1M9 19h11" />
              {:else}
                <path d="M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z" />
              {/if}
            </svg>
          </button>
        {/if}
        <button
          type="button"
          class="ml-filter-btn"
          class:has-filters={activeFilterCount > 0}
          aria-label="筛选与排序"
          onclick={() => (filterSheetOpen = true)}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M4 6h16M7 12h10M10 18h4" />
          </svg>

          {#if activeFilterCount > 0}
            <span class="ml-filter-badge">{activeFilterCount}</span>
          {/if}
        </button>
      </div>

      {#if shelfSegment === 'folders' && activeFolder}
        <div class="ml-folder-actions">
          <button type="button" class="ml-folder-back" onclick={() => onSelectFolderPath?.(null)}>
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M15 5l-7 7 7 7" />
            </svg>
            <span>{activeFolder.name}</span>
          </button>
          {#if onCloseFolder && !selectionMode}
            <button type="button" class="ml-folder-close" {disabled}
              title="保留原文件和本地副本"
              onclick={() => activeFolder && onCloseFolder?.(activeFolder.path)}>移出文件夹</button>
          {/if}
        </div>
      {/if}

      {#if shelfSegment === 'folders' && !activeFolder}
        {#if visibleFolders.length === 0}
          <div class="ml-empty-block">
            <p class="ml-empty-title">还没有同步文件夹</p>
            <p class="ml-empty-desc">授权一个本地书籍目录，即可按文件夹整齐管理文档。</p>
            <button
              type="button"
              class="ml-empty-btn"
              {disabled}
              onclick={() => (onImportFolder ?? onOpenFolder)()}
            >
              同步文件夹
            </button>
          </div>
        {:else}
          <div class="ml-folder-list">
            {#each visibleFolders as folder (folder.path)}
              <button
                type="button"
                class="ml-folder-card"
                {disabled}
                onclick={() => onSelectFolderPath?.(folder.path)}
              >
                <span class="ml-folder-icon" aria-hidden="true">
                  <svg viewBox="0 0 24 24">
                    <path
                      d="M3.5 7.5a2 2 0 0 1 2-2h4.2l1.8 2H18.5a2 2 0 0 1 2 2v7.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2V7.5z"
                    />
                  </svg>
                </span>
                <div class="ml-folder-meta">
                  <span class="ml-folder-name">{folder.name}</span>
                  <span class="ml-folder-count">{folder.fileCount} 份文档</span>
                </div>
                <span class="ml-chevron" aria-hidden="true">›</span>
              </button>
            {/each}
          </div>
        {/if}
      {:else if showContinueCard && displayedBooks.length === 0}
        <button type="button" class="ml-empty-btn" {disabled} onclick={() => (importSheetOpen = true)}>
          添加更多书籍
        </button>
      {:else if visibleBooks.length === 0}
        <div class="ml-empty-block">
          {#if hasContentFilters}
            <p class="ml-empty-title">没有找到匹配的书籍</p>
            <p class="ml-empty-desc">试试调整筛选条件或清空搜索关键词。</p>
            <button type="button" class="ml-empty-btn" onclick={resetFilters}>重置筛选</button>
          {:else if shelfSegment === 'favorites'}
            <p class="ml-empty-title">收藏夹还是空的</p>
            <p class="ml-empty-desc">点击书籍卡片的「⋯」或阅读时收藏，即可在这里快速找到。</p>
          {:else}
            <p class="ml-empty-title">书架还是空的</p>
            <p class="ml-empty-desc">点击右上角「+」导入本地文档或同步手机文件夹。</p>
          {/if}
        </div>
      {:else}
        <div
          class:ml-grid={viewMode === 'grid'}
          class:ml-list={viewMode === 'list'}
          bind:this={shelf.elements.container}
          style:padding-top={shelf.before + 'px'}
          style:padding-bottom={shelf.after + 'px'}
        >
          {#each shelf.books as item (item.path)}
            <MobileBookCard
              {item}
              {viewMode}
              coverUrl={covers[normalizeCoverKey(item.path, item.modifiedAt)] ?? null}
              {disabled}
              {selectionMode}
              selected={selectedKeys.has(normalizePathKey(item.path))}
              onToggleSelect={() => toggleSelectBook(item.path)}
              onOpen={onOpenBook}
              onOpenActionSheet={onBookActionSheet
                ? (book) => onBookActionSheet(book, recentKeySet.has(normalizePathKey(book.path)))
                : undefined}
            />
          {/each}
        </div>
      {/if}
    </div>
  {/if}
</div>

{#if showBatchBar}
  <div class="ml-batch-bar" role="region" aria-label="批量操作">
    <button type="button" class="ml-batch-btn" {disabled} onclick={toggleSelectAll}>
      全选({selectedAnyPaths.length})
    </button>
    <button
      type="button"
      class="ml-batch-btn is-accent"
      disabled={disabled || selectedAnyPaths.length === 0}
      onclick={() => (batchTagOpen = true)}
    >
      批量标签
    </button>
    {#if shelfSegment === 'all' && onBatchRemoveShelfItems}
      <button
        type="button"
        class="ml-batch-btn is-danger"
        disabled={disabled || selectedSingleFilePaths.length === 0}
        onclick={() => {
          onBatchRemoveShelfItems(selectedSingleFilePaths);
          selectionMode = false;
          clearSelection();
        }}
      >
        移出书架
      </button>
    {:else if mode === 'recent' && onBatchRemoveRecent}
      <button
        type="button"
        class="ml-batch-btn is-danger"
        disabled={disabled || selectedAnyPaths.length === 0}
        onclick={() => {
          onBatchRemoveRecent(selectedAnyPaths);
          selectionMode = false;
          clearSelection();
        }}
      >
        移出记录
      </button>
    {/if}
    <button
      type="button"
      class="ml-batch-done"
      onclick={() => {
        selectionMode = false;
        clearSelection();
      }}
    >
      完成
    </button>
  </div>
{/if}

<MobileLibraryFilterSheet
  open={filterSheetOpen}
  {sortMode}
  {statusFilter}
  {formatFilter}
  {folderFilter}
  {selectedTag}
  availableFormats={catalog.availableFormats}
  folderEntries={catalog.folderEntries}
  allTags={catalog.allTags}
  showFolderFilter={shelfSegment === 'all'}
  showBatchEntry={!selectionMode && shelfSegment !== 'folders' && visibleBooks.length > 0}
  onChangeSortMode={setSortMode}
  onChangeStatusFilter={(st) => (statusFilter = st)}
  onChangeFormatFilter={(fmt) => (formatFilter = fmt)}
  onChangeFolderFilter={(f) => (folderFilter = f)}
  onChangeSelectedTag={(t) => (selectedTag = t)}
  onResetAll={resetFilters}
  onEnterBatchMode={() => {
    selectionMode = true;
    clearSelection();
  }}
  onClose={() => (filterSheetOpen = false)}
/>

{#if importSheetOpen}
  <button
    type="button"
    class="ml-sheet-backdrop"
    aria-label="关闭导入菜单"
    onclick={() => (importSheetOpen = false)}
  ></button>
  <div
    bind:this={inlineSheetEl}
    class="ml-sheet"
    role="dialog"
    aria-modal="true"
    aria-label="添加到书架"
    data-modal-layer="mobile-inline-sheet"
  >
    <span class="ml-sheet-handle" aria-hidden="true"></span>
    <div class="ml-sheet-head">
      <h2>添加到书架</h2>
      <button type="button" class="ml-sheet-done" onclick={() => (importSheetOpen = false)}>
        完成
      </button>
    </div>
    <div class="ml-sheet-list">
      {#if onOpenSources}
        <button type="button" class="ml-sheet-row" {disabled} onclick={() => { importSheetOpen = false; onOpenSources?.(); }}>
          <span class="ml-sheet-row-icon" aria-hidden="true"><svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="9" /><path d="M3 12h18M12 3q-8 9 0 18q8-9 0-18" /></svg></span>
          <div class="ml-sheet-row-copy"><strong>远程书库</strong><span>OPDS、WebDAV、RSS 与规则书源</span></div>
        </button>
      {/if}
      <button
        type="button"
        class="ml-sheet-row"
        {disabled}
        onclick={() => {
          importSheetOpen = false;
          (onImportFiles ?? onOpenFile)();
        }}
      >
        <span class="ml-sheet-row-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24"><path d="M12 5v14M5 12h14" /></svg>
        </span>
        <div class="ml-sheet-row-copy">
          <strong>导入本地文件</strong>
          <span>EPUB / PDF / MD / DOCX / CBZ / TXT</span>
        </div>
      </button>

      <button
        type="button"
        class="ml-sheet-row"
        {disabled}
        onclick={() => {
          importSheetOpen = false;
          (onImportFolder ?? onOpenFolder)();
        }}
      >
        <span class="ml-sheet-row-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24">
            <path
              d="M3.5 7.5a2 2 0 0 1 2-2h4.2l1.8 2H18.5a2 2 0 0 1 2 2v7.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2V7.5z"
            />
          </svg>
        </span>
        <div class="ml-sheet-row-copy">
          <strong>同步手机文件夹</strong>
          <span>自动扫描目录并保持进度关联</span>
        </div>
      </button>

      {#if samplesAvailable || catalog.starterGuide}
        <button
          type="button"
          class="ml-sheet-row"
          {disabled}
          onclick={() => {
            importSheetOpen = false;
            if (catalog.starterGuide) onOpenBook(catalog.starterGuide);
            else onOpenSamples();
          }}
        >
          <span class="ml-sheet-row-icon" aria-hidden="true">
            <svg viewBox="0 0 24 24">
              <path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20" />
              <path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z" />
            </svg>
          </span>
          <div class="ml-sheet-row-copy">
            <strong>打开使用指南</strong>
            <span>快速了解排版、批注与离线查词</span>
          </div>
        </button>
      {/if}
    </div>
  </div>
{/if}

{#if recentCleanSheetOpen}
  <button
    type="button"
    class="ml-sheet-backdrop"
    aria-label="关闭清理菜单"
    onclick={() => (recentCleanSheetOpen = false)}
  ></button>
  <div
    bind:this={inlineSheetEl}
    class="ml-sheet"
    role="dialog"
    aria-modal="true"
    aria-label="清理最近阅读"
    data-modal-layer="mobile-inline-sheet"
  >
    <span class="ml-sheet-handle" aria-hidden="true"></span>
    <div class="ml-sheet-head">
      <h2>清理最近阅读</h2>
      <button type="button" class="ml-sheet-done" onclick={() => (recentCleanSheetOpen = false)}>
        取消
      </button>
    </div>
    <div class="ml-sheet-list">
      {#if onPruneMissingRecent}
        <button
          type="button"
          class="ml-sheet-row"
          {disabled}
          onclick={() => {
            recentCleanSheetOpen = false;
            onPruneMissingRecent();
          }}
        >
          <div class="ml-sheet-row-copy">
            <strong>清理失效记录</strong>
            <span>仅移除已不存在或不可读的条目</span>
          </div>
        </button>
      {/if}
      {#if onClearRecent}
        <button
          type="button"
          class="ml-sheet-row is-danger"
          {disabled}
          onclick={() => {
            recentCleanSheetOpen = false;
            onClearRecent();
          }}
        >
          <div class="ml-sheet-row-copy">
            <strong>清空最近阅读记录</strong>
            <span>不会删除书架和设备上的原文件</span>
          </div>
        </button>
      {/if}
    </div>
  </div>
{/if}

{#if batchTagOpen}
  <button
    type="button"
    class="ml-sheet-backdrop"
    aria-label="关闭批量标签"
    onclick={() => (batchTagOpen = false)}
  ></button>
  <div
    bind:this={inlineSheetEl}
    class="ml-sheet"
    role="dialog"
    aria-modal="true"
    aria-label="批量管理标签"
    data-modal-layer="mobile-inline-sheet"
  >
    <span class="ml-sheet-handle" aria-hidden="true"></span>
    <div class="ml-sheet-head">
      <h2>批量标签（已选 {selectedAnyPaths.length} 项）</h2>
      <button type="button" class="ml-sheet-done" onclick={() => (batchTagOpen = false)}>
        取消
      </button>
    </div>
    <div class="ml-batch-tag-body">
      <input
        type="text"
        class="ml-batch-input"
        placeholder="添加标签（空格或逗号分隔）"
        aria-label="添加标签"
        bind:value={batchAddTagsInput}
        {disabled}
      />
      {#if catalog.allTags.length > 0}
        <div class="ml-batch-remove-label">点击标记要移除的标签</div>
        <div class="ml-batch-tag-chips">
          {#each catalog.allTags as tag (tag)}
            <button
              type="button"
              class="ml-tag-chip"
              class:active={batchRemoveTags.has(tag)}
              aria-pressed={batchRemoveTags.has(tag)}
              onclick={() => toggleBatchRemoveTag(tag)}
            >
              #{tag}
            </button>
          {/each}
        </div>
      {/if}
      <button
        type="button"
        class="ml-batch-apply-btn"
        {disabled}
        onclick={applyBatchTags}
      >
        应用标签
      </button>
    </div>
  </div>
{/if}

<style>
  .ml-shell {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-app);
    padding-top: env(safe-area-inset-top, 0px);
  }

  .ml-header {
    flex-shrink: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 16px 6px;
    min-height: 54px;
  }

  .ml-title-group {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
  }

  .ml-title-group h1 {
    margin: 0;
    font-family: var(--display-font-family, inherit);
    font-size: calc(25px * var(--ui-font-scale, 1));
    font-weight: 700;
    letter-spacing: -0.01em;
    color: var(--text-primary);
  }

  .ml-count {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .ml-header-actions {
    display: flex;
    align-items: center;
    margin-right: -8px;
  }

  .ml-icon-btn {
    width: 48px;
    height: 48px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-primary);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    -webkit-tap-highlight-color: transparent;
  }

  .ml-icon-btn.active {
    color: var(--text-accent);
  }

  .ml-icon-btn svg {
    width: 21px;
    height: 21px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.9;
    stroke-linecap: round;
  }

  .ml-text-action {
    min-height: 44px;
    padding: 0 12px;
    margin-right: -6px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .ml-search-wrap {
    flex-shrink: 0;
    padding: 0 16px 10px;
  }

  .ml-search-box {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 44px;
    padding: 0 12px;
    border-radius: 999px;
    background: var(--bg-paper);
    border: 1px solid var(--border-hairline);
  }

  .ml-search-box svg {
    width: 17px;
    height: 17px;
    fill: none;
    stroke: var(--text-muted);
    stroke-width: 1.9;
    stroke-linecap: round;
    flex-shrink: 0;
  }

  .ml-search-box input {
    flex: 1;
    min-width: 0;
    border: none;
    background: transparent;
    color: var(--text-primary);
    font-size: calc(13.5px * var(--ui-font-scale, 1));
    outline: none;
  }

  .ml-search-clear {
    width: 44px;
    height: 44px;
    margin-right: -8px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    font-size: 18px;
    line-height: 1;
  }

  .ml-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    -webkit-overflow-scrolling: touch;
    padding: 4px 16px calc(env(safe-area-inset-bottom, 0px) + 98px);
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .ml-scroll.has-batch-bar {
    padding-bottom: calc(env(safe-area-inset-bottom, 0px) + 96px);
  }

  .ml-busy-pill {
    align-self: flex-start;
    padding: 6px 12px;
    border-radius: 999px;
    background: var(--bg-paper);
    border: 1px solid var(--border-hairline);
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
  }

  .ml-continue-card {
    position: relative;
    color: #173f35;
    color-scheme: light;
    background: #e3eddf;
    border-radius: 18px;
    overflow: hidden;
    flex-shrink: 0;
  }

  .ml-resume-art {
    position: absolute;
    top: 0;
    right: 0;
    height: 100%;
    width: auto;
    pointer-events: none;
    z-index: 0;
  }

  .ml-resume {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 5px;
    padding: 16px 18px;
    width: 100%;
    min-height: 148px;
    color: inherit;
    border: 0;
    text-align: left;
    background: linear-gradient(90deg, #e3eddf 25%, #e3eddfef 43%, #e3eddf00 72%);
  }

  .ml-resume-more {
    position: absolute;
    right: 0;
    top: 0;
    z-index: 2;
    color: inherit;
  }

  .ml-continue-eyebrow, .ml-continue-progress, .ml-continue-btn {
    display: flex;
    align-items: center;
    font-size: calc(12px * var(--ui-font-scale, 1));
    gap: 7px;
  }

  .ml-continue-eyebrow { font-weight: 600; letter-spacing: 0.08em; }
  .ml-continue-eyebrow svg { color: #ac4726; }
  .ml-continue-title {
    font: 700 calc(24px * var(--ui-font-scale, 1))/1.4 var(--display-font-family);
    max-width: 69%;
    overflow: hidden;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow-wrap: anywhere;
  }

  .ml-continue-progress { max-width: 69%; }
  .ml-continue-progress span:first-child {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ml-continue-progress span:last-child { flex-shrink: 0; }
  .ml-continue-btn {
    margin-top: 6px;
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
    background: #175342;
    border-radius: 24px;
    padding: 8px 16px;
    color: white;
  }

  :global(.mobile-dark) .ml-continue-card {
    color: #edf5ec;
    color-scheme: dark;
    background: #1c352e;
  }

  :global(.mobile-dark) .ml-resume-art .sun {
    fill: #efc591;
  }

  :global(.mobile-dark) .ml-resume-art .birds {
    stroke: #98b9aa;
  }

  :global(.mobile-dark) .ml-resume-art .shore {
    opacity: 0.32;
  }

  :global(.mobile-dark) .ml-resume-art .foreground {
    fill: #112e29;
  }

  :global(.mobile-dark) .ml-resume-art .foreground-deep {
    fill: #0d2622;
  }

  :global(.mobile-dark) .ml-resume {
    background: linear-gradient(90deg, #1c352e 24%, #1c352eeb 43%, transparent 80%);
  }

  :global(.mobile-dark) .ml-continue-eyebrow svg { color: #f1ab83; }

  :global(.mobile-dark) .ml-continue-btn {
    background: #badac7;
    color: #103d30;
  }

  .ml-sub-row {
    display: flex;
    align-items: center;
    gap: 0;
    margin: -6px -8px -6px -5px;
  }
  .ml-seg { display: flex; margin-right: auto; min-width: 0; overflow-x: auto; }
  .ml-seg-btn {
    position: relative;
    min-height: 48px;
    min-width: 48px;
    padding: 0 9px;
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(14px * var(--ui-font-scale, 1));
    white-space: nowrap;
  }
  .ml-seg-btn.active { color: var(--text-accent); font-weight: 700; }
  .ml-seg-btn.active::after {
    content: '';
    position: absolute;
    bottom: 3px;
    left: calc(50% - 10px);
    background: currentColor;
    height: 3px;
    width: 20px;
    border-radius: 3px;
  }
  .ml-layout { flex-shrink: 0; }
  .ml-filter-btn {
    position: relative;
    display: grid;
    place-items: center;
    width: 48px;
    height: 48px;
    flex-shrink: 0;
    border: none;
    background: transparent;
    color: var(--text-primary);
  }

  .ml-filter-btn.has-filters { color: var(--text-accent); }
  .ml-filter-btn svg {
    width: 21px;
    height: 21px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
  }

  @media (max-height: 740px) {
    .ml-resume { min-height: 120px; padding-block: 10px; gap: 2px; }
  }

  .ml-filter-badge {
    position: absolute;
    top: 0;
    right: 0;
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 999px;
    background: var(--text-accent);
    color: var(--bg-paper);
    font-size: calc(11px * var(--ui-font-scale, 1));
    font-weight: 700;
    line-height: 18px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }

  .ml-grid,
  .ml-list {
    flex: none;
    overflow-anchor: none;
  }

  .ml-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, calc(90px * var(--ui-font-scale, 1))), 1fr));
    gap: 16px 14px;
  }

  @media (min-width: 385px) {
    .ml-grid {
      gap: 16px 12px;
    }
  }

  .ml-list,
  .ml-folder-list,
  .ml-recent-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .ml-folder-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .ml-folder-back span {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .ml-folder-close {
    flex: none;
    min-height: 44px;
    background: transparent;
    border: none;
    font-size: calc(13px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
  }

  .ml-folder-back {
    min-width: 0;
    align-self: flex-start;
    min-height: 44px;
    padding: 0 10px 0 4px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-accent);
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .ml-folder-back svg {
    width: 18px;
    height: 18px;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .ml-folder-card {
    width: 100%;
    min-height: 64px;
    padding: 12px 14px;
    border: 1px solid var(--border-hairline);
    border-radius: 16px;
    background: var(--bg-paper);
    box-shadow: var(--shadow-card);
    display: flex;
    align-items: center;
    gap: 12px;
    text-align: left;
  }

  .ml-folder-icon {
    width: 44px;
    height: 44px;
    border-radius: 12px;
    background: var(--bg-active);
    color: var(--text-accent);
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .ml-folder-icon svg {
    width: 22px;
    height: 22px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linejoin: round;
  }

  .ml-folder-meta {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .ml-folder-name {
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ml-folder-count {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .ml-chevron {
    color: var(--text-muted);
    font-size: 20px;
    flex-shrink: 0;
  }

  /* Recent view */
  .ml-recent-groups {
    display: flex;
    flex-direction: column;
    gap: 20px;
  }

  .ml-recent-group {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .ml-group-label {
    margin: 0;
    padding-left: 2px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-muted);
  }

  .ml-recent-card {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 4px 10px 10px;
    border-radius: 16px;
    background: var(--bg-paper);
    border: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-card);
  }

  .ml-recent-main {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 10px;
    cursor: pointer;
    -webkit-tap-highlight-color: transparent;
  }

  .ml-recent-cover {
    width: 42px;
    height: 56px;
    border-radius: 8px;
    overflow: hidden;
    flex-shrink: 0;
    border: 1px solid var(--border-hairline);
    background: var(--bg-elevated);
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 700;
    color: var(--text-accent);
  }

  .ml-recent-cover img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .ml-recent-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .ml-recent-title {
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ml-recent-meta {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .ml-pill-btn {
    min-height: 44px;
    padding: 0 12px;
    border-radius: 999px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 600;
    flex-shrink: 0;
    white-space: nowrap;
  }

  .ml-pill-soft {
    border: none;
    background: var(--bg-active);
    color: var(--text-accent);
  }

  .ml-pill-outline {
    border: 1px solid var(--text-accent);
    background: transparent;
    color: var(--text-accent);
  }

  .ml-icon-more {
    width: 44px;
    height: 44px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    padding: 0;
  }

  .ml-icon-more svg {
    width: 18px;
    height: 18px;
  }

  /* Empty / welcome */
  .ml-welcome-scroll {
    justify-content: center;
  }

  .ml-welcome {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding-bottom: 24px;
  }

  .ml-welcome-mark {
    width: 48px;
    height: 48px;
    border-radius: 14px;
    background: var(--bg-active);
    color: var(--text-accent);
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .ml-welcome-mark svg {
    width: 26px;
    height: 26px;
  }

  .ml-welcome-title {
    margin: 0;
    font-family: var(--display-font-family, inherit);
    font-size: calc(22px * var(--ui-font-scale, 1));
    font-weight: 700;
    color: var(--text-primary);
  }

  .ml-welcome-desc {
    margin: 0;
    font-size: calc(13px * var(--ui-font-scale, 1));
    line-height: 1.6;
    color: var(--text-secondary);
  }

  .ml-busy-note {
    margin: 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-accent);
  }

  .ml-welcome-actions {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin-top: 4px;
  }

  .ml-welcome-card {
    width: 100%;
    min-height: 60px;
    padding: 12px 16px;
    border-radius: 16px;
    border: 1px solid var(--border-hairline);
    background: var(--bg-paper);
    box-shadow: var(--shadow-card);
    color: var(--text-primary);
    display: flex;
    align-items: center;
    gap: 14px;
    text-align: left;
  }

  .ml-welcome-card.is-primary {
    border-color: transparent;
    background: var(--text-accent);
    color: var(--bg-paper);
  }

  .ml-welcome-card svg {
    width: 22px;
    height: 22px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.9;
    stroke-linecap: round;
    stroke-linejoin: round;
    flex-shrink: 0;
  }

  .ml-welcome-copy {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .ml-welcome-copy strong {
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .ml-welcome-copy span {
    font-size: calc(12px * var(--ui-font-scale, 1));
    opacity: 0.78;
  }

  .ml-empty-block {
    padding: 56px 20px;
    text-align: center;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
  }

  .ml-empty-title {
    margin: 0;
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
  }

  .ml-empty-desc {
    margin: 0;
    max-width: 280px;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    line-height: 1.6;
    color: var(--text-muted);
  }

  .ml-empty-btn {
    margin-top: 8px;
    min-height: 44px;
    padding: 0 20px;
    border: none;
    border-radius: 999px;
    background: var(--text-accent);
    color: var(--bg-paper);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  /* Batch floating bar */
  .ml-batch-bar {
    position: fixed;
    left: 12px;
    right: 12px;
    bottom: calc(env(safe-area-inset-bottom, 0px) + 10px);
    z-index: 85;
    min-height: 56px;
    padding: 6px 8px;
    border-radius: 999px;
    background: var(--surface-glass, color-mix(in srgb, var(--bg-paper) 90%, transparent));
    backdrop-filter: blur(18px);
    -webkit-backdrop-filter: blur(18px);
    border: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-floating);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 4px;
  }

  .ml-batch-btn {
    min-height: 44px;
    padding: 0 10px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 600;
    white-space: nowrap;
  }

  .ml-batch-btn.is-accent {
    color: var(--text-accent);
  }

  .ml-batch-btn.is-danger {
    color: var(--error-text, #b13b2e);
  }

  .ml-batch-btn:disabled {
    opacity: 0.4;
  }

  .ml-batch-done {
    min-height: 44px;
    padding: 0 14px;
    border: none;
    border-radius: 999px;
    background: var(--text-accent);
    color: var(--bg-paper);
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 600;
    white-space: nowrap;
  }

  /* Inline bottom sheets (Import / Recent Clean / Batch Tags) */
  .ml-sheet-backdrop {
    position: fixed;
    inset: 0;
    z-index: 150;
    border: none;
    padding: 0;
    background: rgba(15, 20, 18, 0.42);
  }

  .ml-sheet {
    position: fixed;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 160;
    max-height: 82vh;
    display: flex;
    flex-direction: column;
    background: var(--bg-paper);
    border-top-left-radius: 24px;
    border-top-right-radius: 24px;
    border-top: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-floating);
    padding: 8px 18px calc(env(safe-area-inset-bottom, 0px) + 18px);
  }

  .ml-sheet-handle {
    display: block;
    width: 38px;
    height: 4px;
    border-radius: 999px;
    margin: 0 auto 8px;
    background: var(--border-strong);
  }

  .ml-sheet-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .ml-sheet-head h2 {
    margin: 0;
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 700;
    color: var(--text-primary);
  }

  .ml-sheet-done {
    min-height: 44px;
    padding: 0 10px;
    border: none;
    background: transparent;
    color: var(--text-accent);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .ml-sheet-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    -webkit-overflow-scrolling: touch;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 14px;
  }

  .ml-sheet-row {
    width: 100%;
    min-height: 56px;
    padding: 10px 14px;
    border: 1px solid var(--border-hairline);
    border-radius: 14px;
    background: var(--bg-elevated);
    color: var(--text-primary);
    display: flex;
    align-items: center;
    gap: 12px;
    text-align: left;
  }

  .ml-sheet-row.is-danger {
    color: var(--error-text, #b13b2e);
  }

  .ml-sheet-row-icon {
    width: 40px;
    height: 40px;
    border-radius: 10px;
    background: var(--bg-paper);
    color: var(--text-accent);
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .ml-sheet-row-icon svg {
    width: 20px;
    height: 20px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.9;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .ml-sheet-row-copy {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .ml-sheet-row-copy strong {
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .ml-sheet-row-copy span {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .ml-batch-tag-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    -webkit-overflow-scrolling: touch;
    padding-top: 14px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .ml-batch-input {
    width: 100%;
    min-height: 44px;
    padding: 0 14px;
    border-radius: 12px;
    border: 1px solid var(--border-hairline);
    background: var(--bg-app);
    color: var(--text-primary);
    font-size: calc(14px * var(--ui-font-scale, 1));
  }

  .ml-batch-remove-label {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .ml-batch-tag-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .ml-tag-chip {
    min-height: 44px;
    padding: 0 12px;
    border: 1px solid transparent;
    border-radius: 999px;
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
  }

  .ml-tag-chip.active {
    background: color-mix(in srgb, #b13b2e 14%, transparent);
    border-color: var(--error-text, #b13b2e);
    color: var(--error-text, #b13b2e);
    font-weight: 600;
  }

  .ml-batch-apply-btn {
    min-height: 48px;
    border: none;
    border-radius: 14px;
    background: var(--text-accent);
    color: var(--bg-paper);
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 600;
  }
</style>
