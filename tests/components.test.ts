import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import AnnotationsPanel from '../src/lib/components/AnnotationsPanel.svelte';
import AppearancePopover from '../src/lib/components/AppearancePopover.svelte';
import FileTree from '../src/lib/components/FileTree.svelte';
import ShortcutsDialog from '../src/lib/components/ShortcutsDialog.svelte';
import { DEFAULT_READER_PREFERENCES } from '../src/lib/typography';
import type { Annotation, WorkspaceSnapshot } from '../src/lib/types';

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
