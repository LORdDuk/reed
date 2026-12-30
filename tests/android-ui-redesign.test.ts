import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import MobileReaderSettingsSheet from '../src/lib/components/MobileReaderSettingsSheet.svelte';
import MobileBookCard from '../src/lib/mobile/MobileBookCard.svelte';
import {
  classifyRecentTimeGroup,
  deriveMobileLibraryCatalog,
  filterAndSortMobileBooks,
  isManagedMobileCopy,
  loadMobileFinished,
  mobileShelfProgress,
  normalizeCoverKey,
  normalizePathKey,
  progressPercent,
  saveMobileFinished,
  scheduleMobileCoverFetch,
} from '../src/lib/mobile/mobileLibraryModel';
import MobileLibraryView from '../src/lib/mobile/MobileLibraryView.svelte';
import MobileSettingsView from '../src/lib/mobile/MobileSettingsView.svelte';
import { DEFAULT_MOBILE_READER_PREFS } from '../src/lib/platform';
import { DEFAULT_READER_PREFERENCES } from '../src/lib/typography';
import type { LibraryBookItem, RecentEntry, WorkspaceSnapshot } from '../src/lib/types';

function makeWorkspace(): WorkspaceSnapshot {
  return {
    rootPath: '/books',
    displayName: '书库',
    kind: 'folder',
    fileCount: 2,
    truncated: false,
    initialFile: null,
    tree: [
      {
        name: 'async-rust.md',
        path: '/books/async-rust.md',
        isDir: false,
        format: 'markdown',
        modifiedAt: 1700000200,
        children: [],
      },
      {
        name: 'design-notes.pdf',
        path: '/books/design-notes.pdf',
        isDir: false,
        format: 'pdf',
        modifiedAt: 1700000100,
        children: [],
      },
    ],
  };
}

function makeBook(overrides: Partial<LibraryBookItem> = {}): LibraryBookItem {
  return {
    path: '/books/async-rust.md',
    fileName: 'async-rust.md',
    title: 'Rust 异步编程实战',
    format: 'markdown',
    source: 'workspace',
    progress: 0.42,
    isFavorite: false,
    tags: ['Rust'],
    ...overrides,
  };
}

describe('mobileLibraryModel', () => {
  it('keeps case-distinct Android paths separate in the shelf, metadata and cover cache', () => {
    const ws = makeWorkspace();
    ws.tree = ['Book.md', 'book.md'].map((name) => ({
      ...ws.tree[0], name, path: '/books/' + name,
    }));
    const catalog = deriveMobileLibraryCatalog({
      workspaces: [ws], recentFiles: [], favoriteFiles: [],
      readingProgress: { '/books/Book.md': 0.1, '/books/book.md': 0.9 },
      bookMetadata: { '/books/Book.md': { title: '甲' }, '/books/book.md': { title: '乙' } },
      bookTags: { '/books/Book.md': ['笔记'] },
    });
    expect(catalog.shelfBooks.map(({ title, progress, tags }) => [title, progress, tags]))
      .toEqual([['甲', 0.1, ['笔记']], ['乙', 0.9, []]]);
    expect(normalizeCoverKey('/books/Book.md')).not.toBe(normalizeCoverKey('/books/book.md'));
    expect(normalizePathKey('C:\\Books\\Ä.MD')).toBe(normalizePathKey('c:/books/ä.md'));
  });

  it('offers local copy removal only to independent imports in the actual library', () => {
    const root = '/app/library';
    const book = makeBook({ path: root + '/Book.md', workspaceKind: 'single-file' });
    expect(isManagedMobileCopy(book, root)).toBe(true);
    expect(isManagedMobileCopy(book, undefined)).toBe(false);
    expect(isManagedMobileCopy({ ...book, workspaceKind: 'folder' }, root)).toBe(false);
    for (const path of ['/app/synced/vault/Book.md', '/app/library2/Book.md', '/app/Library/Book.md']) {
      expect(isManagedMobileCopy({ ...book, path }, root)).toBe(false);
    }
  });

  it('separates shelf books from unimported recent records and supports filtering/sorting', () => {
    const recentOnly: RecentEntry = {
      path: '/downloads/stray.txt',
      fileName: 'stray.txt',
      title: '临时文本',
      lastOpenedAt: Math.floor(Date.now() / 1000),
      workspaceKind: 'single-file',
      workspaceRoot: '/downloads/stray.txt',
    };
    const catalog = deriveMobileLibraryCatalog({
      workspaces: [makeWorkspace()],
      recentFiles: [recentOnly],
      favoriteFiles: [],
      readingProgress: {
        '/books/async-rust.md': 0.8,
        '/books/design-notes.pdf': 0.2,
      },
      bookTags: {
        '/books/async-rust.md': ['技术'],
      },
      bookMetadata: {
        '/books/async-rust.md': { title: 'Rust 异步指南' },
      },
    });

    expect(catalog.shelfBooks).toHaveLength(2);
    expect(catalog.shelfBooks.some((b) => b.path === '/downloads/stray.txt')).toBe(false);
    expect(catalog.historyBooks).toHaveLength(1);
    expect(catalog.historyBooks[0].inShelf).toBe(false);

    const onlyPdf = filterAndSortMobileBooks(catalog.shelfBooks, {
      searchQuery: '',
      statusFilter: 'all',
      formatFilter: 'pdf',
      folderFilter: 'all',
      selectedTag: null,
      sortMode: 'recent-desc',
    });
    expect(onlyPdf).toHaveLength(1);
    expect(onlyPdf[0].format).toBe('pdf');

    const byProgress = filterAndSortMobileBooks(catalog.shelfBooks, {
      searchQuery: '',
      statusFilter: 'reading',
      formatFilter: 'all',
      folderFilter: 'all',
      selectedTag: null,
      sortMode: 'progress-desc',
    });
    expect(byProgress[0].title).toBe('Rust 异步指南');
  });

  it('keeps books in progress until the final position, including rounded 99.9%', () => {
    for (const progress of [0.94, 0.95, 0.99, 0.999, 1]) {
      const catalog = deriveMobileLibraryCatalog({
        workspaces: [makeWorkspace()], recentFiles: [], favoriteFiles: [],
        readingProgress: { '/books/async-rust.md': progress },
      });
      const filter = (statusFilter: 'reading' | 'finished') =>
        filterAndSortMobileBooks(catalog.shelfBooks, {
          searchQuery: '', statusFilter, formatFilter: 'all', folderFilter: 'all',
          selectedTag: null, sortMode: 'recent-desc',
        });
      expect(catalog.continueBook?.path).toBe(progress < 1 ? '/books/async-rust.md' : undefined);
      expect(progressPercent(progress)).toBe(progress === 1 ? 100 : Math.min(99, Math.round(progress * 100)));
      expect(filter('reading')).toHaveLength(progress < 1 ? 1 : 0);
      expect(filter('finished')).toHaveLength(progress === 1 ? 1 : 0);
    }
  });

  it('migrates old completion marks only once and never guesses between case twins', () => {
    const legacy = 'reed.mobileFinished.v1';
    const current = 'reed.mobileFinished.v2';
    localStorage.removeItem(current);
    localStorage.setItem(legacy, JSON.stringify(['/books/solo.md', '/books/a.md', '/books/away.md']));
    const catalog = (names: string[]) => ({
      workspaces: [{
        ...makeWorkspace(),
        tree: names.map((name) => ({ ...makeWorkspace().tree[0], name, path: '/books/' + name })),
      }],
      recentFiles: [], favoriteFiles: [],
    });
    try {
      expect([...loadMobileFinished(catalog(['Solo.md', 'A.md', 'a.md']))]).toEqual(['/books/Solo.md']);
      saveMobileFinished(new Set());
      expect([...loadMobileFinished(catalog(['Solo.md', 'a.md', 'Away.md']))]).toEqual(['/books/Away.md']);
      expect(localStorage.getItem(legacy)).toContain('solo.md');
    } finally {
      localStorage.removeItem(legacy);
      localStorage.removeItem(current);
    }
  });

  it('persists manual completion separately and reveals the original position on undo', () => {
    const key = '/books/async-rust.md';
    const positions = { [key]: 0.975 };
    try {
      expect(saveMobileFinished(new Set([key]))).toBe(true);
      const projected = mobileShelfProgress(positions, loadMobileFinished());
      expect(projected[key]).toBe(1);
      const catalog = deriveMobileLibraryCatalog({
        workspaces: [makeWorkspace()], recentFiles: [], favoriteFiles: [], readingProgress: projected,
      });
      expect(catalog.continueBook).toBeNull();
      expect(positions[key]).toBe(0.975);
      expect(saveMobileFinished(new Set())).toBe(true);
      expect(mobileShelfProgress(positions, loadMobileFinished())[key]).toBe(0.975);
    } finally {
      saveMobileFinished(new Set());
    }
  });

  it('classifies recent entries into today, yesterday, and earlier buckets', () => {
    const now = new Date(2026, 11, 26, 15, 0, 0).getTime();
    const todaySec = Math.floor(new Date(2026, 11, 26, 9, 0, 0).getTime() / 1000);
    const yesterdaySec = Math.floor(new Date(2026, 11, 25, 21, 0, 0).getTime() / 1000);
    const earlierSec = Math.floor(new Date(2026, 11, 20, 12, 0, 0).getTime() / 1000);

    expect(classifyRecentTimeGroup(todaySec, now)).toBe('today');
    expect(classifyRecentTimeGroup(yesterdaySec, now)).toBe('yesterday');
    expect(classifyRecentTimeGroup(earlierSec, now)).toBe('earlier');
  });
});

describe('MobileBookCard.svelte', () => {
  it('renders coverless title once inside paper cover without repeating filename', () => {
    const { container } = render(MobileBookCard, {
      props: {
        item: makeBook(),
        viewMode: 'grid',
        coverUrl: null,
        onOpen: vi.fn(),
        onOpenActionSheet: vi.fn(),
      },
    });

    expect(screen.getAllByText('Rust 异步编程实战')).toHaveLength(1);
    expect(container.textContent).not.toContain('async-rust.md');
    expect(container.querySelector('.mb-more-btn')).toBeTruthy();
  });

  it('renders cover image progress bar and supports selection mode toggle', async () => {
    const onToggleSelect = vi.fn();
    const { container } = render(MobileBookCard, {
      props: {
        item: makeBook({ progress: 0.65 }),
        viewMode: 'grid',
        coverUrl: 'data:image/png;base64,AAAA',
        selectionMode: true,
        selected: true,
        onToggleSelect,
        onOpen: vi.fn(),
      },
    });

    const fill = container.querySelector<HTMLElement>('.mb-cover-progress-fill');
    expect(fill?.style.width).toBe('65%');
    expect(container.querySelector('.mb-more-btn')).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: '取消选择 Rust 异步编程实战' }));
    expect(onToggleSelect).toHaveBeenCalledTimes(1);
  });
});

describe('MobileLibraryView.svelte', () => {
  it('does not flash an empty library or offer imports while restoring the session', async () => {
    const view = render(MobileLibraryView, {
      mode: 'shelf', initializing: true, workspaces: [], recentFiles: [], favoriteFiles: [],
      samplesAvailable: false, readingProgress: {}, onOpenFile: vi.fn(), onOpenFolder: vi.fn(),
      onOpenSamples: vi.fn(), onOpenBook: vi.fn(),
    });
    expect(screen.getByRole('status').textContent).toContain('正在加载书架');
    expect(screen.queryByText('导入本地文档')).toBeNull();
    expect(screen.queryByText('开始你的纸感阅读')).toBeNull();
    await view.rerender({ initializing: false, workspaces: [makeWorkspace()] });
    expect(screen.queryByText('正在加载书架…')).toBeNull();
    expect(view.container.textContent).toContain('async-rust');
    expect(screen.queryByText('开始你的纸感阅读')).toBeNull();
    view.unmount();
  });

  it('shows clean mobile welcome state without desktop shortcuts or drag hints', () => {
    const { container } = render(MobileLibraryView, {
      props: {
        mode: 'shelf',
        workspaces: [],
        recentFiles: [],
        favoriteFiles: [],
        readingProgress: {},
        samplesAvailable: true,
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onOpenSamples: vi.fn(),
        onOpenBook: vi.fn(),
      },
    });

    expect(container.textContent).toContain('开始你的纸感阅读');
    expect(container.textContent).not.toContain('Ctrl+O');
    expect(container.textContent).not.toContain('Ctrl+Shift+O');
    expect(container.textContent).not.toContain('拖拽');
  });

  it('promotes the continuation once and keeps it available in search and batch mode', async () => {
    const onOpenBook = vi.fn();
    const { container } = render(MobileLibraryView, {
      props: {
        mode: 'shelf', workspaces: [makeWorkspace()], recentFiles: [], favoriteFiles: [], samplesAvailable: false,
        readingProgress: { '/books/async-rust.md': 0.99 },
        currentLocation: { path: '/books/async-rust.md', label: '第八章' },
        onOpenFile: vi.fn(), onOpenFolder: vi.fn(), onOpenSamples: vi.fn(), onOpenBook,
      },
    });
    const hero = screen.getByRole('button', { name: /继续阅读.*async-rust/ });
    expect(hero.textContent).toContain('第八章');
    expect(hero.textContent).toContain('99%');
    await fireEvent.click(hero);
    expect(onOpenBook).toHaveBeenCalledTimes(1);
    expect(container.querySelectorAll('.mb-grid-item')).toHaveLength(1);
    await fireEvent.click(screen.getByRole('button', { name: '切换为列表' }));
    expect(container.querySelectorAll('.mb-list-card')).toHaveLength(1);
    expect(container.querySelector('.ml-filter-badge')).toBeNull();
    await fireEvent.click(screen.getByRole('button', { name: '筛选与排序' }));
    await fireEvent.click(screen.getByRole('button', { name: '重置' }));
    await fireEvent.click(screen.getByRole('button', { name: '完成' }));
    expect(container.querySelectorAll('.mb-list-card')).toHaveLength(1);
    await fireEvent.click(screen.getByRole('button', { name: '搜索书架' }));
    expect(container.querySelectorAll('.mb-list-card')).toHaveLength(2);
    expect(screen.queryByRole('button', { name: /继续阅读.*async-rust/ })).toBeNull();
    await fireEvent.click(screen.getByRole('button', { name: '筛选与排序' }));
    await fireEvent.click(screen.getByRole('button', { name: '进入批量管理模式' }));
    expect(screen.getByRole('button', { name: /选择 async-rust/ })).toBeTruthy();
  });

  it('offers import instead of an empty shelf warning when the only book is promoted', async () => {
    const workspace = makeWorkspace();
    workspace.tree = workspace.tree.slice(0, 1);
    workspace.fileCount = 1;
    const onBookActionSheet = vi.fn();
    const onOpenBook = vi.fn();
    render(MobileLibraryView, {
      props: {
        mode: 'shelf', workspaces: [workspace], recentFiles: [], favoriteFiles: [],
        samplesAvailable: false, readingProgress: { '/books/async-rust.md': 0.3 },
        onOpenFile: vi.fn(), onOpenFolder: vi.fn(), onOpenSamples: vi.fn(),
        onOpenBook, onBookActionSheet,
      },
    });
    expect(screen.getByText('添加更多书籍')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: /更多操作 async-rust/ }));
    expect(onBookActionSheet).toHaveBeenCalledWith(expect.objectContaining({ path: '/books/async-rust.md' }), false);
    expect(onOpenBook).not.toHaveBeenCalled();
  });

  it('opens filter sheet, filters live, and enters batch selection mode', async () => {
    const onSelectionModeChange = vi.fn();
    render(MobileLibraryView, {
      props: {
        mode: 'shelf',
        workspaces: [makeWorkspace()],
        recentFiles: [],
        favoriteFiles: [],
        readingProgress: { '/books/async-rust.md': 0.5 },
        samplesAvailable: true,
        onSelectionModeChange,
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onOpenSamples: vi.fn(),
        onOpenBook: vi.fn(),
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: '筛选与排序' }));
    expect(screen.getByRole('dialog', { name: '筛选与排序' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: '进入批量管理模式' }));
    expect(onSelectionModeChange).toHaveBeenCalledWith(true);
    expect(screen.getByRole('region', { name: '批量操作' })).toBeTruthy();
  });

  it('groups recent records by time and triggers add-to-shelf', async () => {
    const onAddToShelf = vi.fn();
    const nowSec = Math.floor(Date.now() / 1000);
    render(MobileLibraryView, {
      props: {
        mode: 'recent',
        workspaces: [],
        recentFiles: [
          {
            path: '/downloads/paper.pdf',
            fileName: 'paper.pdf',
            title: '论文摘录',
            lastOpenedAt: nowSec,
            workspaceKind: 'single-file',
            workspaceRoot: '/downloads/paper.pdf',
          },
        ],
        favoriteFiles: [],
        readingProgress: {},
        samplesAvailable: false,
        onAddToShelf,
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onOpenSamples: vi.fn(),
        onOpenBook: vi.fn(),
      },
    });

    expect(screen.getByText('今天')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: '加入书架' }));
    expect(onAddToShelf).toHaveBeenCalledWith('/downloads/paper.pdf');
  });
});

describe('MobileSettingsView.svelte', () => {
  it('excludes all desktop-only settings and emits mobile updates', async () => {
    const onChangeTheme = vi.fn();
    const onChangeRawHtmlPolicy = vi.fn();
    const { container } = render(MobileSettingsView, {
      props: {
        theme: 'light',
        rawHtmlPolicy: 'omit',
        backupBusy: false,
        autoCheckUpdates: true,
        preferences: { ...DEFAULT_READER_PREFERENCES },
        appVersion: '1.0.0',
        hostIsMobile: true,
        onChangeTheme,
        onChangePreferences: vi.fn(),
        onChangeRawHtmlPolicy,
        onExportBackup: vi.fn(),
        onImportBackup: vi.fn(),
        onChangeAutoCheckUpdates: vi.fn(),
        onCheckUpdates: vi.fn(),
      },
    });

    const text = container.textContent ?? '';
    expect(text).not.toContain('记住窗口');
    expect(text).not.toContain('托盘');
    expect(text).not.toContain('快捷键说明');
    expect(text).not.toContain('重置大小');
    expect(text).not.toContain('便携版');

    await fireEvent.click(screen.getByRole('button', { name: '深色' }));
    expect(onChangeTheme).toHaveBeenCalledWith('dark');

    await fireEvent.click(screen.getByRole('switch', { name: '内嵌 HTML 安全渲染' }));
    expect(onChangeRawHtmlPolicy).toHaveBeenCalledWith('sanitized');
  });
});

describe('MobileReaderSettingsSheet 2-tab layout & custom sliders', () => {
  it('uses reed-mobile-slider class across both tabs', async () => {
    const { container } = render(MobileReaderSettingsSheet, {
      props: {
        theme: 'light',
        preferences: { ...DEFAULT_READER_PREFERENCES },
        mobilePrefs: { ...DEFAULT_MOBILE_READER_PREFS },
        onChangeTheme: vi.fn(),
        onChangePreferences: vi.fn(),
        onChangeMobilePrefs: vi.fn(),
      },
    });

    const typoSliders = Array.from(container.querySelectorAll('input[type="range"]'));
    expect(typoSliders.length).toBe(3);
    for (const el of typoSliders) {
      expect(el.classList.contains('reed-mobile-slider')).toBe(true);
    }

    await fireEvent.click(screen.getByRole('tab', { name: '阅读交互' }));
    const interSliders = Array.from(container.querySelectorAll('input[type="range"]'));
    expect(interSliders.length).toBe(1);
    expect(interSliders[0].classList.contains('reed-mobile-slider')).toBe(true);
  });
});

describe('App.svelte P0 mobile chrome isolation', () => {
  it('keeps MobileChrome strictly inside the reader branch and removes embeddedMobile AppSettingsModal', () => {
    const appSource = readFileSync(resolve(process.cwd(), 'src/App.svelte'), 'utf8');
    expect(appSource).not.toContain('embeddedMobile={true}');
    const libIdx = appSource.indexOf('{#if isLibraryStage}');
    const mobileChromeIdx = appSource.indexOf('<MobileChrome');
    const globalBannerIdx = appSource.indexOf('global-banner-stack');
    expect(libIdx).toBeGreaterThan(-1);
    expect(mobileChromeIdx).toBeGreaterThan(libIdx);
    expect(globalBannerIdx).toBeGreaterThan(mobileChromeIdx);
  });

  it('guards hardware back for all overlay modals and excludes find/dictionary from volume paging', () => {
    const appSource = readFileSync(resolve(process.cwd(), 'src/App.svelte'), 'utf8');
    const backStart = appSource.indexOf('async function handleAndroidHardwareBack()');
    const backEnd = appSource.indexOf('function handleAndroidVolumeKey(');
    expect(backStart).toBeGreaterThan(-1);
    expect(backEnd).toBeGreaterThan(backStart);
    const backBody = appSource.slice(backStart, backEnd);
    expect(backBody).toContain('if (closeDialogOpen)');
    expect(backBody).toContain('if (updateDialogOpen)');
    expect(backBody).toContain('if (exportPdfOpen)');
    expect(backBody).toContain('if (dismissReadingDialog()) return;');
    const dialogBody = appSource.slice(appSource.indexOf('function dismissReadingDialog()'), backStart);
    expect(dialogBody).toContain('if (pdfExtractOpen) requestClosePdfExtract()');
    expect(dialogBody).toContain('if (sourcesOpen) sourceBrowser?.back()');
    expect(dialogBody).toContain('if (backupBusy) backupModal?.back()');
    const popBody = appSource.slice(appSource.indexOf('const onPopState ='), appSource.indexOf('let unlistenWindowResize'));
    expect(popBody).toContain('dismissReadingDialog()');
    expect(popBody).toContain('mobileLayerCount()');

    const volEnd = appSource.indexOf('const mobileIsDarkTheme');
    const volBody = appSource.slice(backEnd, volEnd);
    expect(volBody).toContain('!volumeKeyPagingEnabled');
    expect(volBody).toContain('hasOpenModal()');
    expect(appSource).toContain('androidSetVolumeKeyPaging(volumeKeyPagingEnabled)');
    const guard = appSource.match(/const volumeKeyPagingEnabled = \$derived\(([\s\S]*?)\);/)?.[1];
    expect(guard).toContain('!findOpen');
    expect(guard).toContain('!dictionaryPopover.open');
    expect(guard).toContain('!anyOverlayModalOpen');
  });
});

describe('Android audit regression tests', () => {
  it('excludes 100% finished books from continueBook and returns null when all finished', () => {
    const catalog = deriveMobileLibraryCatalog({
      workspaces: [makeWorkspace()],
      recentFiles: [
        {
          path: '/books/async-rust.md',
          fileName: 'async-rust.md',
          title: 'Rust 异步编程实战',
          lastOpenedAt: 200,
          workspaceKind: 'folder',
          workspaceRoot: '/books',
        },
        {
          path: '/books/design-notes.pdf',
          fileName: 'design-notes.pdf',
          title: '设计笔记',
          lastOpenedAt: 150,
          workspaceKind: 'folder',
          workspaceRoot: '/books',
        },
      ],
      favoriteFiles: [],
      readingProgress: {
        '/books/async-rust.md': 1.0,
        '/books/design-notes.pdf': 1.0,
      },
      bookTags: {},
      bookMetadata: {},
    });
    expect(catalog.continueBook).toBeNull();
  });

  it('does not resolve null for a live cover subscriber when an earlier subscriber cancels', async () => {
    let releaseFirst!: () => void;
    const blocker = new Promise<{ dataUrl: string | null }>((res) => {
      releaseFirst = () => res({ dataUrl: 'data:image/png;base64,BLOCK' });
    });

    const blockers = [0, 1, 2, 3].map((i) =>
      scheduleMobileCoverFetch(
        `block-${i}`,
        `/books/block-${i}.epub`,
        () => false,
        () => blocker,
      ),
    );

    let firstCancelled = false;
    const sharedFetcher = vi.fn(async () => ({ dataUrl: 'data:image/png;base64,LIVE' }));
    const p1 = scheduleMobileCoverFetch(
      'shared-key',
      '/books/shared.epub',
      () => firstCancelled,
      sharedFetcher,
    );
    const p2 = scheduleMobileCoverFetch(
      'shared-key',
      '/books/shared.epub',
      () => false,
      sharedFetcher,
    );
    expect(p2).toBe(p1);

    firstCancelled = true;
    releaseFirst();
    await Promise.all(blockers);
    expect(await p2).toBe('data:image/png;base64,LIVE');
    expect(sharedFetcher).toHaveBeenCalledTimes(1);
  });

  it('prunes hidden batch selections, hides 移出记录 in favorites, resets stale filters, and dismisses transient UI', async () => {
    const onBatchUpdateTags = vi.fn();
    const onBatchRemoveRecent = vi.fn();
    const ws = makeWorkspace();
    const view = render(MobileLibraryView, {
      props: {
        mode: 'shelf',
        workspaces: [ws],
        recentFiles: [
          {
            path: '/books/async-rust.md',
            fileName: 'async-rust.md',
            title: 'async-rust',
            lastOpenedAt: 200,
            workspaceKind: 'folder',
            workspaceRoot: '/books',
          },
        ],
        favoriteFiles: [
          {
            path: '/books/async-rust.md',
            fileName: 'async-rust.md',
            title: 'async-rust',
            addedAt: 200,
            workspaceKind: 'folder',
            workspaceRoot: '/books',
          },
        ],
        readingProgress: { '/books/async-rust.md': 0.5 },
        bookTags: { '/books/async-rust.md': ['技术'] },
        samplesAvailable: false,
        onBatchUpdateTags,
        onBatchRemoveRecent,
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onOpenSamples: vi.fn(),
        onOpenBook: vi.fn(),
      },
    });

    // Enter batch mode and select async-rust.md
    await fireEvent.click(screen.getByRole('button', { name: '筛选与排序' }));
    await fireEvent.click(screen.getByRole('button', { name: '进入批量管理模式' }));
    await fireEvent.click(screen.getByRole('button', { name: '选择 async-rust' }));
    expect(screen.getByRole('button', { name: '全选(1)' })).toBeTruthy();

    // Filter to PDF so async-rust.md becomes hidden; selection should prune to 0
    await fireEvent.click(screen.getByRole('button', { name: '筛选与排序' }));
    const filterDialog = screen.getByRole('dialog', { name: '筛选与排序' });
    await fireEvent.click(within(filterDialog).getByRole('button', { name: 'PDF' }));
    await fireEvent.click(within(filterDialog).getByRole('button', { name: '完成' }));
    expect(screen.getByRole('button', { name: '全选(0)' })).toBeTruthy();

    // Toggle select-all should select only visible PDF (1)
    await fireEvent.click(screen.getByRole('button', { name: '全选(0)' }));
    expect(screen.getByRole('button', { name: '全选(1)' })).toBeTruthy();

    // Switch to favorites segment: must NOT show 移出记录 even though onBatchRemoveRecent is passed
    await fireEvent.click(screen.getByRole('tab', { name: '收藏' }));
    expect(screen.queryByRole('button', { name: '移出记录' })).toBeNull();

    // dismissTransientUi closes selection mode first
    expect(view.component.dismissTransientUi()).toBe(true);
    await tick();
    expect(screen.queryByRole('region', { name: '批量操作' })).toBeNull();

    // Remove PDF from workspace: stale PDF formatFilter should auto-reset so remaining book shows
    await view.rerender({
      workspaces: [
        {
          ...ws,
          fileCount: 1,
          tree: [ws.tree[0]],
        },
      ],
    });
    await fireEvent.click(screen.getByRole('tab', { name: '全部' }));
    expect(screen.getByRole('button', { name: /继续阅读.*async-rust/ })).toBeTruthy();
  });

  it('auto-recovers MobileBookCard suppressNextClick after 600ms', async () => {
    vi.useFakeTimers();
    try {
      const onOpen = vi.fn();
      const onOpenActionSheet = vi.fn();
      render(MobileBookCard, {
        props: {
          item: makeBook(),
          viewMode: 'grid',
          coverUrl: null,
          onOpen,
          onOpenActionSheet,
        },
      });

      const card = screen.getByRole('button', { name: '打开 Rust 异步编程实战' });
      await fireEvent.touchStart(card, {
        touches: [{ clientX: 20, clientY: 20 }],
      });
      vi.advanceTimersByTime(460);
      expect(onOpenActionSheet).toHaveBeenCalledTimes(1);

      vi.advanceTimersByTime(650);
      await fireEvent.click(card);
      expect(onOpen).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });
});
