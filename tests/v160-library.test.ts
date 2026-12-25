import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import BookMetaModal from '../src/lib/components/BookMetaModal.svelte';
import LibraryHome from '../src/lib/components/LibraryHome.svelte';
import type { BookCustomMeta, WorkspaceSnapshot } from '../src/lib/types';

vi.mock('../src/lib/api', () => ({
  getBookCover: vi.fn().mockResolvedValue({ dataUrl: null }),
}));

function makeFolderA(): WorkspaceSnapshot {
  return {
    kind: 'folder',
    rootPath: 'C:\\vault-a',
    displayName: 'Alpha',
    fileCount: 2,
    truncated: false,
    initialFile: 'C:\\vault-a\\guide.md',
    tree: [
      {
        name: 'guide.md',
        path: 'C:\\vault-a\\guide.md',
        isDir: false,
        format: 'markdown',
        modifiedAt: 200,
        children: [],
      },
      {
        name: 'paper.pdf',
        path: 'C:\\vault-a\\paper.pdf',
        isDir: false,
        format: 'pdf',
        modifiedAt: 180,
        children: [],
      },
    ],
  };
}

function makeFolderB(): WorkspaceSnapshot {
  return {
    kind: 'folder',
    rootPath: 'C:\\vault-b',
    displayName: 'Beta',
    fileCount: 1,
    truncated: false,
    initialFile: 'C:\\vault-b\\novel.epub',
    tree: [
      {
        name: 'novel.epub',
        path: 'C:\\vault-b\\novel.epub',
        isDir: false,
        format: 'epub',
        modifiedAt: 160,
        children: [],
      },
    ],
  };
}

function makeStandaloneFile(): WorkspaceSnapshot {
  return {
    kind: 'single-file',
    rootPath: 'C:\\books\\solo.pdf',
    displayName: 'solo.pdf',
    fileCount: 1,
    truncated: false,
    initialFile: 'C:\\books\\solo.pdf',
    tree: [
      {
        name: 'solo.pdf',
        path: 'C:\\books\\solo.pdf',
        isDir: false,
        format: 'pdf',
        modifiedAt: 220,
        children: [],
      },
    ],
  };
}

function baseLibraryProps() {
  return {
    workspaces: [makeFolderA(), makeFolderB(), makeStandaloneFile()],
    recentFiles: [],
    favoriteFiles: [],
    readingProgress: {},
    samplesAvailable: false,
    onOpenFile: vi.fn(),
    onOpenFolder: vi.fn(),
    onOpenSamples: vi.fn(),
    onOpenBook: vi.fn(),
    onToggleFavorite: vi.fn(),
    onOpenWorkspaceSearch: vi.fn(),
    onOpenAppSettings: vi.fn(),
    onMinimize: vi.fn(),
    onToggleMaximize: vi.fn(),
    onCloseWindow: vi.fn(),
  };
}

describe('v1.6.0 Library enhancements', () => {
  it('filters shelf books by format chip and restores all formats', async () => {
    window.localStorage.clear();
    render(LibraryHome, { props: baseLibraryProps() });

    const formatGroup = screen.getByRole('group', { name: '格式筛选' });
    expect(formatGroup).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'PDF' }));
    expect(screen.getByRole('button', { name: '打开 paper' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '打开 solo' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '打开 guide' })).toBeNull();
    expect(screen.queryByRole('button', { name: '打开 novel' })).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: '全部格式' }));
    expect(screen.getByRole('button', { name: '打开 guide' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '打开 novel' })).toBeTruthy();
  });

  it('filters shelf books by mounted folder or standalone import', async () => {
    window.localStorage.clear();
    render(LibraryHome, { props: baseLibraryProps() });

    const folderSelect = screen.getByLabelText('按目录筛选') as HTMLSelectElement;
    await fireEvent.change(folderSelect, { target: { value: 'C:\\vault-b' } });
    expect(screen.getByRole('button', { name: '打开 novel' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '打开 guide' })).toBeNull();
    expect(screen.queryByRole('button', { name: '打开 solo' })).toBeNull();

    await fireEvent.change(folderSelect, { target: { value: '__standalone__' } });
    expect(screen.getByRole('button', { name: '打开 solo' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '打开 novel' })).toBeNull();
    expect(screen.queryByRole('button', { name: '打开 paper' })).toBeNull();

    await fireEvent.change(folderSelect, { target: { value: 'all' } });
    expect(screen.getByRole('button', { name: '打开 guide' })).toBeTruthy();
  });

  it('supports multi-select batch tagging and batch removal of standalone shelf items', async () => {
    window.localStorage.clear();
    const onBatchUpdateTags = vi.fn();
    const onBatchRemoveShelfItems = vi.fn();

    render(LibraryHome, {
      props: {
        ...baseLibraryProps(),
        bookTags: {
          'C:\\books\\solo.pdf': ['old-tag'],
          'C:\\vault-a\\guide.md': ['keep'],
        },
        onBatchUpdateTags,
        onBatchRemoveShelfItems,
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: '批量管理' }));
    expect(screen.getByRole('region', { name: '批量操作' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: '选择 solo' }));
    expect(screen.getByText('已选 1 项')).toBeTruthy();

    // Open inline batch tag form, add new tags and remove existing 'old-tag'
    await fireEvent.click(screen.getByRole('button', { name: '批量标签…' }));
    const addInput = screen.getByLabelText('添加标签') as HTMLInputElement;
    await fireEvent.input(addInput, { target: { value: 'featured, study' } });
    const removeGroup = screen.getByRole('group', { name: '待移除标签' });
    const allRemoveChecks = Array.from(
      removeGroup.querySelectorAll('label'),
    ) as HTMLLabelElement[];
    const oldTagLabel = allRemoveChecks.find((l) => l.textContent?.includes('#old-tag'));
    expect(oldTagLabel).toBeTruthy();
    await fireEvent.change(
      oldTagLabel!.querySelector('input[type="checkbox"]') as HTMLInputElement,
      { target: { checked: true } },
    );
    await fireEvent.click(screen.getByRole('button', { name: '应用标签' }));

    expect(onBatchUpdateTags).toHaveBeenCalledWith(
      ['C:\\books\\solo.pdf'],
      ['featured', 'study'],
      ['old-tag'],
    );

    // Batch remove standalone shelf item
    await fireEvent.click(screen.getByRole('button', { name: '批量移出书架' }));
    expect(onBatchRemoveShelfItems).toHaveBeenCalledWith(['C:\\books\\solo.pdf']);
  });

  it('applies custom book metadata overrides, searches by author, and handles BookMetaModal save/reset', async () => {
    window.localStorage.clear();
    const bookMetadata: Record<string, BookCustomMeta> = {
      'C:\\vault-a\\paper.pdf': {
        title: '深入理解留白',
        author: '张三',
        description: '本地阅读器设计笔记',
      },
    };

    const view = render(LibraryHome, {
      props: {
        ...baseLibraryProps(),
        bookMetadata,
      },
    });

    expect(screen.getByRole('button', { name: '打开 深入理解留白' })).toBeTruthy();
    expect(screen.getByText('张三')).toBeTruthy();

    const searchInput = screen.getByLabelText('搜索书架');
    await fireEvent.input(searchInput, { target: { value: '张三' } });
    expect(screen.getByRole('button', { name: '打开 深入理解留白' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '打开 guide' })).toBeNull();

    view.unmount();

    const onSave = vi.fn();
    const onClose = vi.fn();
    render(BookMetaModal, {
      props: {
        open: true,
        bookTitle: 'paper.pdf',
        initialMeta: { title: '旧标题', author: '李四', description: '旧备注' },
        onSave,
        onClose,
      },
    });

    await fireEvent.input(screen.getByLabelText('自定义标题'), {
      target: { value: '新标题' },
    });
    await fireEvent.input(screen.getByLabelText('作者'), {
      target: { value: '王五' },
    });
    await fireEvent.input(screen.getByLabelText('简介或备注'), {
      target: { value: '更新后的备注' },
    });
    await fireEvent.click(screen.getByRole('button', { name: '保存' }));
    expect(onSave).toHaveBeenCalledWith({
      title: '新标题',
      author: '王五',
      description: '更新后的备注',
    });

    await fireEvent.click(screen.getByRole('button', { name: '恢复默认' }));
    expect(onSave).toHaveBeenCalledWith({});
  });
});
