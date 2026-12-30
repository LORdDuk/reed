import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import AnnotationsPanel from '../src/lib/components/AnnotationsPanel.svelte';
import AppearancePopover from '../src/lib/components/AppearancePopover.svelte';
import AppSettingsModal from '../src/lib/components/AppSettingsModal.svelte';
import BookCoverCard from '../src/lib/components/BookCoverCard.svelte';
import FileTree from '../src/lib/components/FileTree.svelte';
import LibraryHome from '../src/lib/components/LibraryHome.svelte';
import ReaderSettingsPopover from '../src/lib/components/ReaderSettingsPopover.svelte';
import ShortcutsDialog from '../src/lib/components/ShortcutsDialog.svelte';
import Toolbar from '../src/lib/components/Toolbar.svelte';
import { DEFAULT_READER_PREFERENCES } from '../src/lib/typography';
import { DEFAULT_WINDOW_MODE } from '../src/lib/windowMode';
import type { Annotation, LibraryBookItem, WorkspaceSnapshot } from '../src/lib/types';

vi.mock('../src/lib/api', () => ({
  getBookCover: vi.fn().mockResolvedValue({ dataUrl: null }),
  getStorageUsage: vi.fn().mockResolvedValue({
    folders: { used: 2, limit: 20 }, files: { used: 1, limit: 1000 },
    bookmarks: { used: 0, limit: 500 }, bookTags: { used: 0, limit: 1000 },
    bookMetadata: { used: 0, limit: 1000 }, stateBytes: { used: 8192, limit: 16777216 },
    readOnlyReason: null,
  }),
}));

function makeWorkspace(): WorkspaceSnapshot {
  return {
    kind: 'folder',
    rootPath: 'C:\\vault',
    displayName: 'vault',
    fileCount: 4,
    truncated: false,
    initialFile: 'C:\\vault\\guide.md',
    tree: [
      {
        name: 'guide.md',
        path: 'C:\\vault\\guide.md',
        isDir: false,
        format: 'markdown',
        modifiedAt: 200,
        children: [],
      },
      {
        name: 'story.txt',
        path: 'C:\\vault\\story.txt',
        isDir: false,
        format: 'plain-text',
        modifiedAt: 150,
        children: [],
      },
      {
        name: 'novel.epub',
        path: 'C:\\vault\\novel.epub',
        isDir: false,
        format: 'epub',
        modifiedAt: 120,
        children: [],
      },
      {
        name: 'paper.pdf',
        path: 'C:\\vault\\paper.pdf',
        isDir: false,
        format: 'pdf',
        modifiedAt: 100,
        children: [],
      },
    ],
  };
}

describe('FileTree.svelte', () => {
  it('renders MD/TXT/EPUB/PDF badges, filters by name, cycles sort mode, and selects files', async () => {
    window.localStorage.clear();
    const onSelectFile = vi.fn();

    render(FileTree, {
      props: {
        workspaces: [makeWorkspace()],
        activeWorkspaceRoot: 'C:\\vault',
        activeFilePath: 'C:\\vault\\guide.md',
        favoriteFiles: [],
        recentFiles: [],
        samplesAvailable: true,
        theme: 'light',
        preferences: { ...DEFAULT_READER_PREFERENCES },
        closeBehavior: 'ask',
        rawHtmlPolicy: 'omit',
        autoCheckUpdates: false,
        appVersion: '0.12.0',
        updateAvailableVersion: null,
        checkingUpdate: false,
        trayAvailable: true,
        onSelectFile,
        onSelectFavorite: vi.fn(),
        onSelectRecent: vi.fn(),
        onCloseWorkspaceRoot: vi.fn(),
        onNodeContextMenu: vi.fn(),
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onOpenSamples: vi.fn(),
        onChangeTheme: vi.fn(),
        onChangePreferences: vi.fn(),
        onChangeCloseBehavior: vi.fn(),
        onChangeRawHtmlPolicy: vi.fn(),
        onChangeAutoCheckUpdates: vi.fn(),
        onCheckUpdates: vi.fn(),
        onOpenShortcuts: vi.fn(),
      },
    });

    expect(screen.getByText('MD')).toBeTruthy();
    expect(screen.getByText('TXT')).toBeTruthy();
    expect(screen.getByText('EPUB')).toBeTruthy();
    expect(screen.getByText('PDF')).toBeTruthy();

    await fireEvent.click(screen.getByText('paper.pdf'));
    expect(onSelectFile).toHaveBeenCalledWith('C:\\vault\\paper.pdf');

    const sortBtn = screen.getByRole('button', { name: /切换文件排序/ });
    expect(sortBtn.textContent?.trim()).toBe('A-Z');
    await fireEvent.click(sortBtn);
    expect(sortBtn.textContent?.trim()).toBe('Z-A');

    const filterInput = screen.getByLabelText('过滤文件名');
    await fireEvent.input(filterInput, { target: { value: 'novel' } });
    expect(screen.queryByText('guide.md')).toBeNull();
    expect(screen.getByText('novel.epub')).toBeTruthy();
  });
});

describe('AnnotationsPanel.svelte', () => {
  it('disables export when empty, supports color filtering, and submits PDF page notes', async () => {
    const onCreatePdfPageNote = vi.fn().mockResolvedValue(true);
    const annYellow: Annotation = {
      id: 'ann-y',
      color: 'yellow',
      note: 'Yellow note',
      createdAt: 1,
      updatedAt: 1,
      anchor: {
        exact: '第 3 页',
        prefix: '',
        suffix: '',
        sourceLine: 3,
        sectionIndex: 2,
        headingId: 'pdf-page-3',
        headingTitle: '第 3 页',
      },
    };
    const annBlue: Annotation = {
      id: 'ann-b',
      color: 'blue',
      note: 'Blue note',
      createdAt: 2,
      updatedAt: 2,
      anchor: {
        exact: 'excerpt text',
        prefix: '',
        suffix: '',
        sourceLine: 5,
        sectionIndex: 4,
        headingId: 'pdf-page-5',
        headingTitle: '第 5 页',
      },
    };

    const { rerender } = render(AnnotationsPanel, {
      props: {
        documentPath: 'C:\\vault\\paper.pdf',
        documentFormat: 'pdf',
        currentPdfPage: 4,
        annotations: [],
        activeAnnotationId: null,
        orphanedIds: new Set<string>(),
        onJump: vi.fn(),
        onUpdate: vi.fn(),
        onDelete: vi.fn(),
        onCreatePdfPageNote,
        onCopyMarkdown: vi.fn(),
        onSaveMarkdown: vi.fn(),
      },
    });

    expect((screen.getByRole('button', { name: '复制' }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole('button', { name: '导出 .md' }) as HTMLButtonElement).disabled).toBe(true);

    // Open PDF page-note composer and submit.
    await fireEvent.click(screen.getByRole('button', { name: /\+ 记第 4 页笔记/ }));
    const textarea = screen.getByPlaceholderText(/记录本页要点或想法/);
    await fireEvent.input(textarea, { target: { value: '重点公式推导' } });
    await fireEvent.click(screen.getByRole('button', { name: '保存' }));
    expect(onCreatePdfPageNote).toHaveBeenCalledWith(4, 'yellow', '重点公式推导');

    await rerender({
      documentPath: 'C:\\vault\\paper.pdf',
      documentFormat: 'pdf',
      currentPdfPage: 4,
      annotations: [annYellow, annBlue],
      activeAnnotationId: null,
      orphanedIds: new Set<string>(),
      onJump: vi.fn(),
      onUpdate: vi.fn(),
      onDelete: vi.fn(),
      onCreatePdfPageNote,
      onCopyMarkdown: vi.fn(),
      onSaveMarkdown: vi.fn(),
    });

    expect(screen.getByText('Yellow note')).toBeTruthy();
    expect(screen.getByText('Blue note')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: '筛选靛蓝批注' }));
    expect(screen.queryByText('Yellow note')).toBeNull();
    expect(screen.getByText('Blue note')).toBeTruthy();
  });
});

describe('AppearancePopover.svelte', () => {
  it('triggers theme, annotation storage mode, and backup export/import callbacks', async () => {
    const onChangeTheme = vi.fn();
    const onChangeAnnotationStorage = vi.fn();
    const onExportBackup = vi.fn();
    const onImportBackup = vi.fn();

    render(AppearancePopover, {
      props: {
        theme: 'light',
        preferences: { ...DEFAULT_READER_PREFERENCES },
        closeBehavior: 'ask',
        rawHtmlPolicy: 'omit',
        annotationStorage: 'app-data',
        backupBusy: false,
        autoCheckUpdates: true,
        appVersion: '0.12.0',
        updateAvailableVersion: null,
        checkingUpdate: false,
        trayAvailable: true,
        onChangeTheme,
        onChangePreferences: vi.fn(),
        onChangeCloseBehavior: vi.fn(),
        onChangeRawHtmlPolicy: vi.fn(),
        onChangeAnnotationStorage,
        onExportBackup,
        onImportBackup,
        onChangeAutoCheckUpdates: vi.fn(),
        onCheckUpdates: vi.fn(),
        onOpenShortcuts: vi.fn(),
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: '护眼' }));
    expect(onChangeTheme).toHaveBeenCalledWith('sepia');

    await fireEvent.click(screen.getByRole('button', { name: '工作区 .reed' }));
    expect(onChangeAnnotationStorage).toHaveBeenCalledWith('workspace-portable');

    await fireEvent.click(screen.getByRole('button', { name: '导出备份' }));
    expect(onExportBackup).toHaveBeenCalledTimes(1);

    await fireEvent.click(screen.getByRole('button', { name: '导入备份' }));
    expect(onImportBackup).toHaveBeenCalledTimes(1);
  });
});

describe('ShortcutsDialog.svelte', () => {
  it('shows Ctrl + \\ split-view shortcut and invokes onClose', async () => {
    const onClose = vi.fn();
    render(ShortcutsDialog, {
      props: {
        open: true,
        onClose,
      },
    });

    expect(screen.getByText('Ctrl + \\')).toBeTruthy();
    expect(screen.getByText('开启或关闭双文档分屏对照')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: '关闭快捷键速查' }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe('BookCoverCard.svelte', () => {
  it('renders detailed list mode without monogram when no cover, real img when cover exists, and fires callbacks', async () => {
    const onOpen = vi.fn();
    const onToggleFavorite = vi.fn();
    const item: LibraryBookItem = {
      path: 'C:\\vault\\dune.epub',
      title: 'Dune',
      fileName: 'dune.epub',
      format: 'epub',
      subtitle: 'vault',
      progress: 0.42,
      isFavorite: false,
      source: 'workspace',
    };

    const { rerender } = render(BookCoverCard, {
      props: {
        item,
        viewMode: 'list',
        coverUrl: null,
        onOpen,
        onToggleFavorite,
      },
    });

    expect(screen.getByText('EPUB')).toBeTruthy();
    expect(screen.getByText('42%')).toBeTruthy();
    expect(screen.getByText(/vault · dune\.epub/)).toBeTruthy();
    expect(screen.queryByRole('img')).toBeNull();
    // Ensure no giant monogram letter is rendered as standalone thumbnail text.
    expect(screen.queryByText('D')).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: '收藏 Dune' }));
    expect(onToggleFavorite).toHaveBeenCalledWith(item);
    expect(onOpen).not.toHaveBeenCalled();

    const favBtn = screen.getByRole('button', { name: '收藏 Dune' });
    await fireEvent.keyDown(favBtn, { key: 'Enter' });
    await fireEvent.click(favBtn);
    expect(onOpen).not.toHaveBeenCalled();

    await fireEvent.click(screen.getByRole('button', { name: '打开 Dune' }));
    expect(onOpen).toHaveBeenCalledWith(item);

    await rerender({
      item: { ...item, progress: 0 },
      viewMode: 'list',
      coverUrl: 'data:image/png;base64,iVBORw0KGgo=',
      onOpen,
      onToggleFavorite,
    });
    expect(screen.getByRole('img', { name: 'Dune' })).toBeTruthy();
    expect(screen.getByText('未读')).toBeTruthy();
  });
});

describe('LibraryHome.svelte', () => {
  it('defaults to cover grid view, deduplicates books, filters tabs & search, toggles view mode, and opens settings', async () => {
    window.localStorage.clear();
    const onOpenBook = vi.fn();
    const onOpenAppSettings = vi.fn();
    const ws = makeWorkspace();

    render(LibraryHome, {
      props: {
        workspaces: [ws],
        recentFiles: [
          {
            path: 'C:\\vault\\guide.md',
            title: 'Guide Book',
            fileName: 'guide.md',
            lastOpenedAt: 500,
          },
        ],
        favoriteFiles: [
          {
            path: 'C:\\vault\\novel.epub',
            title: 'Favorite Novel',
            fileName: 'novel.epub',
            pinnedAt: 600,
          },
        ],
        readingProgress: { 'C:\\vault\\novel.epub': 0.23 },
        samplesAvailable: true,
        updateAvailableVersion: '1.4.0',
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onOpenSamples: vi.fn(),
        onOpenBook,
        onToggleFavorite: vi.fn(),
        onRemoveRecent: vi.fn(),
        onRevealInExplorer: vi.fn(),
        onOpenWorkspaceSearch: vi.fn(),
        onOpenAppSettings,
        onMinimize: vi.fn(),
        onToggleMaximize: vi.fn(),
        onCloseWindow: vi.fn(),
      },
    });

    // Default view mode is cover grid (toggle button offers switching to list).
    expect(screen.getByRole('button', { name: '切换为列表视图' })).toBeTruthy();

    // Deduped shelf count across workspace (4) = 4 (history & favorites do not inflate shelf count)
    expect(screen.getByRole('tab', { name: /书架\s*4/ })).toBeTruthy();
    expect(screen.getAllByText('23%').length).toBeGreaterThanOrEqual(1);

    // Browsing history tab only includes actual recentFiles (guide.md), NOT favorite-only items (novel.epub)
    expect(screen.getByRole('tab', { name: /浏览记录\s*1/ })).toBeTruthy();
    await fireEvent.click(screen.getByRole('tab', { name: /浏览记录/ }));
    expect(screen.getByRole('button', { name: '打开 Guide Book' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '打开 novel' })).toBeNull();

    // Filter to favorites (uses fav.title fallback 'Favorite Novel' instead of raw filename stem)
    await fireEvent.click(screen.getByRole('tab', { name: /收藏/ }));
    expect(screen.getByRole('button', { name: '打开 Favorite Novel' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '打开 Guide Book' })).toBeNull();

    // Back to shelf & search
    await fireEvent.click(screen.getByRole('tab', { name: /书架/ }));
    const searchInput = screen.getByLabelText('搜索书架');
    await fireEvent.input(searchInput, { target: { value: 'paper' } });
    expect(screen.getByRole('button', { name: '打开 paper' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '打开 story' })).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: '打开 paper' }));
    expect(onOpenBook).toHaveBeenCalledTimes(1);

    // Toggle to list mode and back
    await fireEvent.click(screen.getByRole('button', { name: '切换为列表视图' }));
    expect(screen.getByRole('button', { name: '切换为封面网格' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: '切换为封面网格' }));
    expect(screen.getByRole('button', { name: '切换为列表视图' })).toBeTruthy();

    // Open app settings via pill button
    await fireEvent.click(screen.getByRole('button', { name: '外观与应用设置' }));
    expect(onOpenAppSettings).toHaveBeenCalledTimes(1);
  });

  it('guards search Escape during IME composition, supports persisted sort menu, and exposes recent cleanup actions', async () => {
    window.localStorage.clear();
    const ws = makeWorkspace();
    const onRemoveRecent = vi.fn();
    const onPruneMissingRecent = vi.fn();

    render(LibraryHome, {
      props: {
        workspaces: [ws],
        recentFiles: [
          {
            path: 'C:\\vault\\guide.md',
            title: 'Guide Book',
            fileName: 'guide.md',
            lastOpenedAt: 500,
          },
          {
            path: 'C:\\vault\\story.txt',
            title: 'Story Notes',
            fileName: 'story.txt',
            lastOpenedAt: 400,
          },
        ],
        favoriteFiles: [],
        readingProgress: {
          'C:\\vault\\paper.pdf': 0.9,
          'C:\\vault\\story.txt': 0.4,
          'C:\\vault\\guide.md': 0.1,
          'C:\\vault\\novel.epub': 0.2,
        },
        samplesAvailable: true,
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onOpenSamples: vi.fn(),
        onOpenBook: vi.fn(),
        onToggleFavorite: vi.fn(),
        onRemoveRecent,
        onPruneMissingRecent,
        onOpenWorkspaceSearch: vi.fn(),
        onOpenAppSettings: vi.fn(),
        onMinimize: vi.fn(),
        onToggleMaximize: vi.fn(),
        onCloseWindow: vi.fn(),
      },
    });

    // IME composition Escape must NOT clear search input
    const searchInput = screen.getByLabelText('搜索书架') as HTMLInputElement;
    await fireEvent.input(searchInput, { target: { value: 'gu' } });
    await fireEvent.keyDown(searchInput, { key: 'Escape', isComposing: true });
    expect(searchInput.value).toBe('gu');
    await fireEvent.keyDown(searchInput, { key: 'Escape', isComposing: false });
    expect(searchInput.value).toBe('');

    // Open sort dropdown and sort by progress descending (paper 90% first)
    await fireEvent.click(screen.getByRole('button', { name: /切换排序方式/ }));
    await fireEvent.click(screen.getByRole('menuitemradio', { name: '阅读进度' }));
    expect(window.localStorage.getItem('reed:library-sort-mode')).toBe('progress-desc');
    const buttonsByProgress = screen
      .getAllByRole('button', { name: /^打开 / })
      .map((el) => el.getAttribute('aria-label'));
    expect(buttonsByProgress[0]).toBe('打开 paper');

    // Switch sort to format ascending (epub < markdown < pdf < plain-text)
    await fireEvent.click(screen.getByRole('button', { name: /切换排序方式/ }));
    await fireEvent.click(screen.getByRole('menuitemradio', { name: '文档格式' }));
    expect(window.localStorage.getItem('reed:library-sort-mode')).toBe('format-asc');
    const buttonsByFormat = screen
      .getAllByRole('button', { name: /^打开 / })
      .map((el) => el.getAttribute('aria-label'));
    expect(buttonsByFormat[0]).toBe('打开 novel');

    // Switch to browsing history tab, click per-item remove and prune button
    await fireEvent.click(screen.getByRole('tab', { name: /浏览记录/ }));
    await fireEvent.click(screen.getByRole('button', { name: '从最近阅读移出 Guide Book' }));
    expect(onRemoveRecent).toHaveBeenCalledWith('C:\\vault\\guide.md');

    await fireEvent.click(screen.getByRole('button', { name: '清理失效的最近阅读记录' }));
    expect(onPruneMissingRecent).toHaveBeenCalledTimes(1);
  });

  it('supports clear-recent action and background context menu without book bubbling', async () => {
    window.localStorage.clear();
    const ws = makeWorkspace();
    const onClearRecent = vi.fn();
    const onBookContextMenu = vi.fn();
    const onBackgroundContextMenu = vi.fn();

    render(LibraryHome, {
      props: {
        workspaces: [ws],
        recentFiles: [
          {
            path: 'C:\\vault\\guide.md',
            title: 'Guide Book',
            fileName: 'guide.md',
            lastOpenedAt: 500,
          },
        ],
        favoriteFiles: [],
        readingProgress: {},
        samplesAvailable: true,
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onOpenSamples: vi.fn(),
        onOpenBook: vi.fn(),
        onToggleFavorite: vi.fn(),
        onBookContextMenu,
        onBackgroundContextMenu,
        onClearRecent,
        onOpenWorkspaceSearch: vi.fn(),
        onOpenAppSettings: vi.fn(),
        onMinimize: vi.fn(),
        onToggleMaximize: vi.fn(),
        onCloseWindow: vi.fn(),
      },
    });

    // Right-clicking a book card must NOT bubble to the bookshelf background handler.
    const bookBtn = screen.getByRole('button', { name: '打开 Guide Book' });
    await fireEvent.contextMenu(bookBtn);
    expect(onBookContextMenu).toHaveBeenCalledTimes(1);
    expect(onBackgroundContextMenu).toHaveBeenCalledTimes(0);

    // Right-clicking the main bookshelf area triggers the background context menu.
    const main = document.querySelector('main.lib-main')!;
    await fireEvent.contextMenu(main);
    expect(onBackgroundContextMenu).toHaveBeenCalledTimes(1);

    // Switch to browsing history tab and click the clear-recent button.
    await fireEvent.click(screen.getByRole('tab', { name: /浏览记录/ }));
    await fireEvent.click(screen.getByRole('button', { name: '清空最近阅读记录' }));
    expect(onClearRecent).toHaveBeenCalledTimes(1);
  });

  it('keeps unimported recent files out of shelf and offers one-click add-to-shelf in history tab', async () => {
    window.localStorage.clear();
    const onAddToShelf = vi.fn();
    const ws = makeWorkspace();
    const unimportedPath = 'C:\\temp\\outside-note.md';

    render(LibraryHome, {
      props: {
        workspaces: [ws],
        recentFiles: [
          {
            path: unimportedPath,
            title: 'Outside Note',
            fileName: 'outside-note.md',
            lastOpenedAt: 900,
          },
        ],
        favoriteFiles: [],
        readingProgress: { [unimportedPath]: 0.42 },
        samplesAvailable: true,
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onOpenSamples: vi.fn(),
        onOpenBook: vi.fn(),
        onToggleFavorite: vi.fn(),
        onAddToShelf,
        onOpenWorkspaceSearch: vi.fn(),
        onOpenAppSettings: vi.fn(),
        onMinimize: vi.fn(),
        onToggleMaximize: vi.fn(),
        onCloseWindow: vi.fn(),
      },
    });

    // Shelf contains only the 4 workspace files, NOT the unimported history item.
    expect(screen.getByRole('tab', { name: /书架\s*4/ })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '打开 Outside Note' })).toBeNull();

    // History tab shows the unimported item with a one-click add-to-shelf button.
    await fireEvent.click(screen.getByRole('tab', { name: /浏览记录\s*1/ }));
    expect(screen.getByRole('button', { name: '打开 Outside Note' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: '加入书架' }));
    expect(onAddToShelf).toHaveBeenCalledWith(unimportedPath);
  });

  it('shows minimal welcome start screen when empty or only bundled guide is present', async () => {
    window.localStorage.clear();
    const onOpenBook = vi.fn();
    const onOpenSamples = vi.fn();
    const guideWs: WorkspaceSnapshot = {
      kind: 'single-file',
      rootPath: 'C:\\Program Files\\Reed\\samples\\welcome.md',
      displayName: 'welcome.md',
      fileCount: 1,
      truncated: false,
      initialFile: 'C:\\Program Files\\Reed\\samples\\welcome.md',
      tree: [
        {
          name: 'welcome.md',
          path: 'C:\\Program Files\\Reed\\samples\\welcome.md',
          isDir: false,
          format: 'markdown',
          children: [],
        },
      ],
    };

    const view = render(LibraryHome, {
      props: {
        workspaces: [guideWs],
        recentFiles: [],
        favoriteFiles: [],
        readingProgress: {},
        samplesAvailable: true,
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onOpenSamples,
        onOpenBook,
        onToggleFavorite: vi.fn(),
        onOpenWorkspaceSearch: vi.fn(),
        onOpenAppSettings: vi.fn(),
        onMinimize: vi.fn(),
        onToggleMaximize: vi.fn(),
        onCloseWindow: vi.fn(),
      },
    });

    // Welcome screen hides filter tabs, sort menu, and view switcher
    expect(screen.queryByRole('tab', { name: /书架/ })).toBeNull();
    expect(screen.queryByRole('tab', { name: /收藏/ })).toBeNull();
    expect(screen.queryByRole('button', { name: /切换排序方式/ })).toBeNull();
    expect(screen.queryByRole('button', { name: /切换为封面网格|切换为列表视图/ })).toBeNull();

    // Primary actions, drag-drop guide, and single starter guide card are visible
    expect(screen.getByRole('button', { name: /^导入文件到书架$/ })).toBeTruthy();
    expect(screen.getByRole('button', { name: /^导入文件夹$/ })).toBeTruthy();
    expect(screen.getByRole('button', { name: /^打开文件阅读$/ })).toBeTruthy();
    expect(screen.getByLabelText('拖拽导入引导区')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: '打开 留白 · Reed 使用指南' }));
    expect(onOpenBook).toHaveBeenCalledTimes(1);

    // When no workspaces are mounted at all, clicking the guide card triggers onOpenSamples
    await view.rerender({
      workspaces: [],
      recentFiles: [],
      favoriteFiles: [],
      readingProgress: {},
      samplesAvailable: true,
      onOpenFile: vi.fn(),
      onOpenFolder: vi.fn(),
      onOpenSamples,
      onOpenBook,
      onToggleFavorite: vi.fn(),
      onOpenWorkspaceSearch: vi.fn(),
      onOpenAppSettings: vi.fn(),
      onMinimize: vi.fn(),
      onToggleMaximize: vi.fn(),
      onCloseWindow: vi.fn(),
    });
    await fireEvent.click(screen.getByRole('button', { name: '打开 留白 · Reed 使用指南' }));
    expect(onOpenSamples).toHaveBeenCalledTimes(1);
  });
});

describe('Toolbar.svelte', () => {
  it('consolidates controls to 4 right icons, hides history when empty, and exposes updates in 3-tab popover & more menu', async () => {
    const onGoHome = vi.fn();
    const onOpenAppSettings = vi.fn();
    const onCheckUpdates = vi.fn();

    render(Toolbar, {
      props: {
        title: 'Demo Doc',
        hasDocument: true,
        hasWorkspaces: true,
        progress: 0.5,
        theme: 'light',
        preferences: { ...DEFAULT_READER_PREFERENCES },
        windowMode: { ...DEFAULT_WINDOW_MODE },
        updateAvailableVersion: null,
        showFiles: false,
        showToc: false,
        canGoBack: false,
        canGoForward: false,
        focusMode: false,
        busyLabel: null,
        dialogPending: false,
        onGoHome,
        onToggleFiles: vi.fn(),
        onToggleToc: vi.fn(),
        onToggleFocusMode: vi.fn(),
        onGoBack: vi.fn(),
        onGoForward: vi.fn(),
        onOpenFind: vi.fn(),
        onOpenWorkspaceSearch: vi.fn(),
        onCheckUpdates,
        onOpenShortcuts: vi.fn(),
        onOpenAppSettings,
        onChangeTheme: vi.fn(),
        onChangePreferences: vi.fn(),
        onPreviewWindowMode: vi.fn(),
        onCommitWindowMode: vi.fn(),
        onResetWindowMode: vi.fn(),
        onMinimize: vi.fn(),
        onToggleMaximize: vi.fn(),
        onCloseWindow: vi.fn(),
      },
    });

    // History buttons hidden when no history exists
    expect(screen.queryByRole('button', { name: '阅读历史后退' })).toBeNull();
    expect(screen.queryByRole('button', { name: '阅读历史前进' })).toBeNull();

    // Back to library
    await fireEvent.click(screen.getByRole('button', { name: '返回书架' }));
    expect(onGoHome).toHaveBeenCalledTimes(1);

    // Open 3-tab ReaderSettingsPopover (排版 / 窗口 / 应用)
    await fireEvent.click(screen.getByRole('button', { name: '排版与窗口设置' }));
    expect(screen.getByRole('tab', { name: '排版' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('tab', { name: '窗口' }));
    expect(screen.getByText('专注阅读')).toBeTruthy();
    await fireEvent.click(screen.getByRole('tab', { name: '应用' }));
    await fireEvent.click(screen.getByRole('button', { name: '检查更新' }));
    expect(onCheckUpdates).toHaveBeenCalledTimes(1);

    // Open More menu and trigger AppSettings
    await fireEvent.click(screen.getByRole('button', { name: '更多操作' }));
    await fireEvent.click(screen.getByRole('menuitem', { name: '外观与应用设置' }));
    expect(onOpenAppSettings).toHaveBeenCalledTimes(1);
  });
});

describe('AppSettingsModal.svelte', () => {
  it('checks updates inline without closing, shows up-to-date/available states, and guards Escape during downloads', async () => {
    const onClose = vi.fn();
    const onCheckUpdates = vi.fn();
    const onInstallUpdate = vi.fn();
    const onOpenRelease = vi.fn();

    const baseProps = {
      open: true,
      theme: 'light' as const,
      closeBehavior: 'ask' as const,
      rawHtmlPolicy: 'omit' as const,
      annotationStorage: 'app-data' as const,
      backupBusy: false,
      autoCheckUpdates: true,
      appVersion: '1.4.1',
      updateAvailableVersion: null,
      checkingUpdate: false,
      trayAvailable: true,
      onClose,
      onChangeTheme: vi.fn(),
      onChangeCloseBehavior: vi.fn(),
      onChangeRawHtmlPolicy: vi.fn(),
      onChangeAnnotationStorage: vi.fn(),
      onExportBackup: vi.fn(),
      onImportBackup: vi.fn(),
      onChangeAutoCheckUpdates: vi.fn(),
      onCheckUpdates,
      onInstallUpdate,
      onOpenRelease,
      onOpenShortcuts: vi.fn(),
    };

    const { rerender } = render(AppSettingsModal, { props: baseProps });
    await screen.findByText('2 / 20');
    expect(screen.getAllByRole('meter')).toHaveLength(6);

    const dialog = screen.getByRole('dialog', { name: '外观与应用设置' });
    expect(dialog.closest('[data-modal-layer="app-settings-modal"]')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: '检查更新' }));
    expect(onClose).not.toHaveBeenCalled();
    expect(onCheckUpdates).toHaveBeenCalledTimes(1);

    await rerender({ ...baseProps, updatePhase: 'up-to-date' });
    expect(screen.getByText(/当前已是最新版本/)).toBeTruthy();
    expect(screen.getByRole('button', { name: '重新检查' })).toBeTruthy();

    await rerender({
      ...baseProps,
      updatePhase: 'available',
      updateAvailableVersion: '1.5.0',
      availableUpdate: {
        token: 7,
        currentVersion: '1.4.1',
        latestVersion: '1.5.0',
        notes: '新版本说明内容',
        pubDate: '2026-12-23',
        installKind: 'nsis',
        canAutoInstall: true,
        releaseUrl: 'https://github.com/LORdDuk/reed/releases/tag/v1.5.0',
      },
    });
    expect(screen.getByText(/发现新版本 v1\.4\.1 → v1\.5\.0/)).toBeTruthy();
    expect(screen.getByText('新版本说明内容')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: '下载并安装' }));
    expect(onInstallUpdate).toHaveBeenCalledTimes(1);

    await rerender({
      ...baseProps,
      updatePhase: 'downloading',
      updateAvailableVersion: '1.5.0',
      availableUpdate: {
        token: 7,
        currentVersion: '1.4.1',
        latestVersion: '1.5.0',
        notes: '',
        pubDate: null,
        installKind: 'nsis',
        canAutoInstall: true,
        releaseUrl: 'https://github.com/LORdDuk/reed/releases/tag/v1.5.0',
      },
      updateProgress: { token: 7, phase: 'downloading', downloadedBytes: 50, totalBytes: 100 },
    });
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose).not.toHaveBeenCalled();

    await rerender({ ...baseProps, updatePhase: 'idle' });
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('supports UI font preset/dropdown with Escape-local guard and window bounds controls', async () => {
    const onClose = vi.fn();
    const onChangePreferences = vi.fn();
    const onRequestSystemFonts = vi.fn();
    const onChangeRememberWindowBounds = vi.fn();
    const onResetWindowBounds = vi.fn();

    render(AppSettingsModal, {
      props: {
        open: true,
        theme: 'light',
        closeBehavior: 'ask',
        rawHtmlPolicy: 'omit',
        annotationStorage: 'app-data',
        backupBusy: false,
        autoCheckUpdates: true,
        rememberWindowBounds: true,
        preferences: { ...DEFAULT_READER_PREFERENCES },
        systemFonts: ['MiSans', 'Microsoft YaHei UI'],
        appVersion: '1.4.1',
        updateAvailableVersion: null,
        checkingUpdate: false,
        trayAvailable: true,
        onClose,
        onChangeTheme: vi.fn(),
        onChangePreferences,
        onRequestSystemFonts,
        onChangeRememberWindowBounds,
        onResetWindowBounds,
        onChangeCloseBehavior: vi.fn(),
        onChangeRawHtmlPolicy: vi.fn(),
        onChangeAnnotationStorage: vi.fn(),
        onExportBackup: vi.fn(),
        onImportBackup: vi.fn(),
        onChangeAutoCheckUpdates: vi.fn(),
        onCheckUpdates: vi.fn(),
        onOpenShortcuts: vi.fn(),
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: '衬线' }));
    expect(onChangePreferences).toHaveBeenCalledWith(
      expect.objectContaining({ uiFontFamily: 'serif' }),
    );

    const uiFontInput = screen.getByLabelText('自定义界面字体名称');
    await fireEvent.focus(uiFontInput);
    expect(onRequestSystemFonts).toHaveBeenCalledTimes(1);

    await fireEvent.keyDown(uiFontInput, { key: 'Escape' });
    expect(onClose).not.toHaveBeenCalled();

    await fireEvent.focus(uiFontInput);
    await fireEvent.click(screen.getByRole('option', { name: 'MiSans' }));
    expect(onChangePreferences).toHaveBeenCalledWith(
      expect.objectContaining({ customUiFontFamily: 'MiSans' }),
    );

    await fireEvent.click(screen.getByRole('button', { name: '增大界面字号' }));
    expect(onChangePreferences).toHaveBeenCalledWith(
      expect.objectContaining({ uiFontSize: 15 }),
    );
    await fireEvent.click(screen.getByRole('button', { name: '减小界面字号' }));
    expect(onChangePreferences).toHaveBeenCalledWith(
      expect.objectContaining({ uiFontSize: 13 }),
    );

    const boundsRow = screen.getByText('记住窗口大小与位置').closest('.sm-row') as HTMLElement;
    const boundsButtons = boundsRow.querySelectorAll('button');
    await fireEvent.click(boundsButtons[1]);
    expect(onChangeRememberWindowBounds).toHaveBeenCalledWith(false);
    await fireEvent.click(screen.getByRole('button', { name: '重置大小' }));
    expect(onResetWindowBounds).toHaveBeenCalledTimes(1);
  });
});

describe('ReaderSettingsPopover.svelte', () => {
  it('closes only when entering window lock (not when unlocking)', async () => {
    const onClose = vi.fn();
    const onCommitWindowMode = vi.fn();

    const baseProps = {
      theme: 'light' as const,
      preferences: { ...DEFAULT_READER_PREFERENCES },
      windowMode: { ...DEFAULT_WINDOW_MODE, windowLocked: false },
      focusMode: false,
      appVersion: '1.3.0',
      updateAvailableVersion: null,
      checkingUpdate: false,
      onChangeTheme: vi.fn(),
      onChangePreferences: vi.fn(),
      onPreviewWindowMode: vi.fn(),
      onCommitWindowMode,
      onResetWindowMode: vi.fn(),
      onToggleFocusMode: vi.fn(),
      onOpenAppSettings: vi.fn(),
      onOpenShortcuts: vi.fn(),
      onCheckUpdates: vi.fn(),
      onClose,
    };

    const { rerender } = render(ReaderSettingsPopover, { props: baseProps });
    await fireEvent.click(screen.getByRole('tab', { name: '窗口' }));
    await fireEvent.click(screen.getByRole('button', { name: '锁定' }));
    expect(onCommitWindowMode).toHaveBeenCalledWith({ windowLocked: true });
    expect(onClose).toHaveBeenCalledTimes(1);

    await rerender({
      ...baseProps,
      windowMode: { ...DEFAULT_WINDOW_MODE, windowLocked: true },
    });
    await fireEvent.click(screen.getByRole('button', { name: '已锁定' }));
    expect(onCommitWindowMode).toHaveBeenCalledWith({ windowLocked: false });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
