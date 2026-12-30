import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import BackupModal from '../src/lib/components/BackupModal.svelte';
import StorageUsageCard from '../src/lib/components/StorageUsageCard.svelte';
import { createPositionSync } from '../src/lib/reader/positionSync.svelte';
import { allSections, planRestore, refreshChangedReader } from '../src/lib/reader/backupActions';
import type { BackupPreview, BackupPreviewRow, StorageUsage } from '../src/lib/types';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
beforeEach(() => {
  call.mockReset().mockResolvedValue(true);
});

function row(index: number, overrides: Partial<BackupPreviewRow> = {}): BackupPreviewRow {
  return {
    index, bookId: 'book-' + index, sourcePath: '/old/' + index + '.md', sample: '春日的河面',
    kind: 'exact', target: index, candidates: [index], parts: ['annotations', 'positions'],
    conflicts: [], existingParts: [], addedAnnotations: 1, conflictCopies: 0, issue: null,
    ...overrides,
  };
}

function preview(overrides: Partial<BackupPreview> = {}): BackupPreview {
  return {
    token: 27, version: 2, sections: ['annotations', 'positions'],
    targets: ['/shelf/0.md', '/shelf/1.md', '/shelf/2.md'], documents: [row(0)],
    ...overrides,
  };
}

function open(mode: 'export' | 'import' = 'import') {
  const onClose = vi.fn();
  const onRestored = vi.fn().mockResolvedValue(undefined);
  const onPrepare = vi.fn().mockResolvedValue(undefined);
  const { unmount } = render(BackupModal, { props: { mode, onPrepare, onRestored, onClose } });
  return { onPrepare, onClose, onRestored, unmount };
}

const receipt = {
  restoredDocuments: 1, mergedAnnotations: 2, conflictCopies: 1, skippedAnnotations: 0,
  unmatchedDocuments: 1,
};

const usage: StorageUsage = {
  folders: { used: 20, limit: 20 }, files: { used: 1000, limit: 1000 },
  bookmarks: { used: 500, limit: 500 }, bookTags: { used: 1000, limit: 1000 },
  bookMetadata: { used: 1001, limit: 1000 },
  stateBytes: { used: 16777216, limit: 16777216 }, readOnlyReason: null,
};

describe('committed reading position changes', () => {
  function reader(path: string, inLibrary = false) {
    return {
      positions: createPositionSync(),
      history: { removePath: vi.fn() },
      path, inLibrary, clearFinished: vi.fn(), syncHistory: vi.fn(), reloadRecords: vi.fn(),
      discardPage: vi.fn(), reopen: vi.fn(async (_path: string) => true), showLibrary: vi.fn(),
    };
  }

  it('discards the old serial before reopening and only replaces its progress', async () => {
    const host = reader('C:/Books/Novel.epub');
    const path = 'c:/books/novel.epub';
    const stats = { totalSeconds: 42, dailySeconds: {}, documentSeconds: {} };
    host.positions.initialize({
      readingStats: stats, readingProgress: { [path]: 0.1, '/other': 0.7 },
      activeDocument: null, activePosition: null,
    });
    const pending = refreshChangedReader([path], { [path]: 0.3, '/other': 0.1 }, host);
    expect(host.discardPage).toHaveBeenCalledOnce();
    expect(host.reopen).not.toHaveBeenCalled();
    expect(host.positions.progress).toEqual({ [path]: 0.3, '/other': 0.7 });
    expect(host.positions.stats).toEqual(stats);
    expect(host.history.removePath).toHaveBeenCalledWith(path);
    expect(host.clearFinished).toHaveBeenCalledWith([path]);
    await pending;
    expect(host.reopen).toHaveBeenCalledWith(host.path);
    expect(host.showLibrary).not.toHaveBeenCalled();
  });

  it('keeps the library visible and refreshes unrelated reading records in place', async () => {
    const host = reader('/books/a.epub', true);
    const stats = { totalSeconds: 81, dailySeconds: {}, documentSeconds: {} };
    await refreshChangedReader(['/books/b.epub'], {}, host, stats);
    expect(host.reloadRecords).toHaveBeenCalledOnce();
    expect(host.discardPage).not.toHaveBeenCalled();
    expect(host.positions.stats).toEqual(stats);
    await refreshChangedReader([host.path], {}, host);
    expect(host.discardPage).toHaveBeenCalledOnce();
    expect(host.reopen).not.toHaveBeenCalled();
    expect(host.showLibrary).not.toHaveBeenCalled();
  });

  it('returns to the shelf if the migrated document cannot be opened', async () => {
    const host = reader('/books/a.epub');
    host.reopen.mockResolvedValueOnce(false);
    await refreshChangedReader([host.path], undefined, host);
    expect(host.showLibrary).toHaveBeenCalledOnce();
  });
});

describe('selective backup and restore', () => {
  it('starts with all eight sections, exports only checked sections and handles picker cancellation', async () => {
    call.mockResolvedValueOnce(null).mockResolvedValueOnce({
      documentCount: 2, annotationCount: 5, unavailableFolders: 1,
    });
    const { onPrepare, onClose } = open('export');
    expect(screen.getAllByRole('checkbox', { checked: true })).toHaveLength(8);
    expect(screen.getByText(/请妥善保管/)).toBeTruthy();
    await fireEvent.click(screen.getByText('取消全选'));
    expect(screen.getByText('导出备份（0 项）').hasAttribute('disabled')).toBe(true);
    await fireEvent.click(screen.getByLabelText('批注'));
    await fireEvent.click(screen.getByLabelText('书签'));
    await fireEvent.click(screen.getByText('导出备份（2 项）'));
    await waitFor(() => expect(call).toHaveBeenCalledWith('export_sync_backup_v2', {
      sections: ['annotations', 'bookmarks'],
    }));
    expect(onPrepare).toHaveBeenCalledOnce();
    expect(onClose).not.toHaveBeenCalled();
    await fireEvent.click(await screen.findByText('导出备份（2 项）'));
    await screen.findByText(/1 个文件夹离线/);
    await fireEvent.click(screen.getByText('完成'));
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('can still export persisted records if the current progress cannot be saved', async () => {
    call.mockResolvedValueOnce({ documentCount: 1, annotationCount: 0, path: 'backup.json' });
    const { onPrepare } = open('export');
    onPrepare.mockResolvedValueOnce('状态文件已满');
    await fireEvent.click(screen.getByText('导出备份（8 项）'));
    await screen.findByText(/仅包含上次成功保存的进度。状态文件已满/);
    expect(call).toHaveBeenCalledWith('export_sync_backup_v2', { sections: allSections });
  });

  it('allows v1 preferences without a shelf, reporting only restored data', async () => {
    call.mockResolvedValueOnce(preview({
      version: 1, sections: ['preferences', 'annotations'], targets: [],
      documents: [row(0, { kind: 'unknown', target: null, parts: ['annotations'] })],
    })).mockResolvedValueOnce({ ...receipt, restoredDocuments: 0, mergedAnnotations: 0, conflictCopies: 0 });
    open();
    await screen.findByText(/书架上没有可用的原书/);
    await fireEvent.click(screen.getByText('确认恢复'));
    await screen.findByText('已恢复主题与排版，跳过 1 本。');
    expect(call).toHaveBeenLastCalledWith('apply_sync_backup_selection', {
      selection: { token: 27, sections: ['preferences', 'annotations'], documents: [] },
    });
  });

  it('offers only v1 sections and releases its preview on cancel without a write', async () => {
    call.mockResolvedValueOnce(preview({ version: 1, sections: ['preferences', 'annotations'] }));
    const { onClose, unmount } = open();
    await screen.findByText('v1');
    expect(screen.getAllByRole('checkbox')).toHaveLength(2);
    expect(screen.getByText('/old/0.md')).toBeTruthy();
    expect(screen.getByText('/shelf/0.md')).toBeTruthy();
    expect(screen.getByText(/春日的河面/)).toBeTruthy();
    await fireEvent.click(screen.getByText('取消'));
    unmount();
    expect(onClose).toHaveBeenCalledOnce();
    expect(call.mock.calls).toEqual([['preview_sync_backup'], ['cancel_sync_backup_preview', { token: 27 }]]);
  });

  it('shows conflict copies, merges and skips by book, then submits one token and indices', async () => {
    call.mockResolvedValueOnce(preview({
      documents: [
        row(0), row(1, { existingParts: ['positions'] }),
        row(2, { conflicts: ['annotations'], conflictCopies: 1 }),
      ],
    })).mockResolvedValueOnce(receipt);
    const { onRestored } = open();
    const books = await screen.findAllByRole('article');
    expect(screen.getByText('新增').textContent).toContain('1');
    expect(screen.getByText('合并').textContent).toContain('1');
    expect(screen.getByText('冲突').textContent).toContain('0');
    await fireEvent.click(within(books[0]).getByText('跳过'));
    await fireEvent.click(within(books[2]).getByText('保留冲突副本'));
    expect(screen.getByText('冲突').textContent).toContain('1');
    await fireEvent.click(screen.getByText('确认恢复（2 本）'));
    await waitFor(() => expect(onRestored).toHaveBeenCalledWith(receipt));
    expect(call).toHaveBeenLastCalledWith('apply_sync_backup_selection', { selection: {
      token: 27, sections: ['annotations', 'positions'],
      documents: [
        { index: 1, target: 1, decision: 'automatic' },
        { index: 2, target: 2, decision: 'keepLocal' },
      ],
    } });
    expect(screen.getByText(/保留 1 条冲突副本/)).toBeTruthy();
  });

  it('rechecks manual targets, disables used ones, and invalidates overwrite on a section change', async () => {
    const source = row(1, { kind: 'unknown', target: null, candidates: [] });
    call.mockResolvedValueOnce(preview({ documents: [row(0), source] }))
      .mockResolvedValueOnce({ ...source, target: 2, conflicts: ['positions'] })
      .mockResolvedValueOnce(receipt);
    open();
    const books = await screen.findAllByRole('article');
    await fireEvent.click(within(books[1]).getByText('手动重定位'));
    expect(screen.getByText('已分配').closest('button')?.disabled).toBe(true);
    await fireEvent.input(screen.getByLabelText('搜索书架'), { target: { value: '2.md' } });
    await fireEvent.click(screen.getByText('/shelf/2.md'));
    await screen.findByText('手动指定');
    expect(call).toHaveBeenCalledWith('review_sync_backup_target', { token: 27, index: 1, target: 2 });
    await fireEvent.click(screen.getByText('采用备份'));
    await fireEvent.click(screen.getByLabelText('批注'));
    expect(screen.getByText('确认恢复（1 本）')).toBeTruthy();
    await fireEvent.click(screen.getByText('采用备份'));
    await fireEvent.click(screen.getByText('确认恢复（2 本）'));
    await screen.findByText('恢复完成');
    expect(call).toHaveBeenLastCalledWith('apply_sync_backup_selection', { selection: {
      token: 27, sections: ['positions'], documents: [
        { index: 0, target: 0, decision: 'automatic' },
        { index: 1, target: 2, decision: 'useBackup' },
      ],
    } });
  });

  it('treats an expired or rejected apply as consumed and requires a fresh preview', async () => {
    call.mockResolvedValueOnce(preview()).mockRejectedValueOnce(new Error('超过容量上限'))
      .mockResolvedValueOnce(preview({ token: 39 }));
    const { onRestored, unmount } = open();
    await fireEvent.click(await screen.findByText('确认恢复（1 本）'));
    await screen.findByText('超过容量上限');
    expect(onRestored).not.toHaveBeenCalled();
    expect(screen.queryByText(/确认恢复/)).toBeNull();
    await fireEvent.click(screen.getByText('重新选择备份'));
    await screen.findByText('确认恢复（1 本）');
    unmount();
    expect(call).toHaveBeenLastCalledWith('cancel_sync_backup_preview', { token: 39 });
  });

  it('closes when the file picker is cancelled', async () => {
    call.mockResolvedValueOnce(null);
    const { onClose } = open();
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(call).toHaveBeenCalledOnce();
  });

  it('limits rendering and keeps all selections when filtering a 2,000 book preview', async () => {
    const documents = Array.from({ length: 2000 }, (_, index) => row(index));
    call.mockResolvedValueOnce(preview({ documents, targets: documents.map((d) => d.sourcePath) }));
    open();
    await screen.findByText('确认恢复（2000 本）');
    expect(screen.getAllByRole('article')).toHaveLength(15);
    await fireEvent.click(screen.getByText('只看待核对'));
    expect(screen.queryAllByRole('article')).toHaveLength(0);
    await fireEvent.click(screen.getByText('只看待核对'));
    await fireEvent.input(screen.getByLabelText('搜索备份'), { target: { value: '1989.md' } });
    expect(screen.getAllByRole('article')).toHaveLength(1);
    await fireEvent.click(within(screen.getByRole('article')).getByText('跳过'));
    expect(screen.getByText('确认恢复（1999 本）')).toBeTruthy();
    await fireEvent.click(screen.getByText('全部跳过'));
    expect(screen.getByText('确认恢复').hasAttribute('disabled')).toBe(true);
  });

  it('blocks duplicates and unresolved annotation reads, but permits explicit recovery of unaffected data', () => {
    const data = preview({ documents: [
      row(0, { issue: '批注不可用' }), row(1, { kind: 'revised' }), row(2, { kind: 'relocated' }),
    ] });
    expect(planRestore(data, allSections, {}, {}).selection.documents).toEqual([]);
    expect(planRestore(data, data.sections, { 0: 'keepLocal' }, {}).canApply).toBe(false);
    expect(planRestore(data, ['positions'], { 0: 'keepLocal' }, {}).selection.documents)
      .toEqual([{ index: 0, target: 0, decision: 'keepLocal' }]);
    const duplicate = planRestore(data, ['positions'], { 0: 'keepLocal', 2: 'keepLocal' }, {
      2: row(2, { target: 0 }),
    });
    expect(duplicate.duplicate).toBe(true);
    expect(duplicate.canApply).toBe(false);
    expect(planRestore(data, [], {}, {}).canApply).toBe(false);
    expect(planRestore(data, ['annotations'], {}, { 0: row(0, { target: 2 }) }).canApply).toBe(false);
  });
});

describe('storage usage', () => {
  it('confirms cache cleanup, preserves books and refreshes measured bytes', async () => {
    const serialCache = { used: 3096, reclaimable: 2048, limit: 268435456, busy: false };
    call.mockResolvedValueOnce({ ...usage, serialCache })
      .mockResolvedValueOnce(2048)
      .mockResolvedValueOnce({ ...usage, serialCache: { ...serialCache, used: 1048, reclaimable: 0 } });
    render(StorageUsageCard);
    const clear = await screen.findByRole('button', { name: '清理连载缓存' });
    await waitFor(() => expect((clear as HTMLButtonElement).disabled).toBe(false));
    await fireEvent.click(clear);
    expect(screen.getByText(/已入库书籍、进度、批注/)).toBeTruthy();
    expect(call.mock.calls).toHaveLength(1);
    await fireEvent.click(screen.getByRole('button', { name: '确认清理' }));
    await screen.findByText('已释放 2 KiB。');
    await screen.findByText('可清理 0 MiB');
    expect(call.mock.calls).toEqual([['get_storage_usage'], ['clear_serial_cache'], ['get_storage_usage']]);
  });

  it('disables cleanup during an active serial download', async () => {
    call.mockResolvedValueOnce({ ...usage, serialCache: { used: 512, reclaimable: 0, limit: 268435456, busy: true } });
    render(StorageUsageCard);
    await screen.findByText(/正在下载连载/);
    expect(screen.queryByText('清理连载缓存')).toBeNull();
    expect(call.mock.calls).toHaveLength(1);
  });

  it('shows all six actual limits, clean-up guidance and refreshes after closing backup', async () => {
    call.mockResolvedValueOnce(usage).mockResolvedValueOnce({
      ...usage, stateBytes: { ...usage.stateBytes, used: 512000 },
    });
    const { rerender } = render(StorageUsageCard, { props: { backupBusy: false } });
    await screen.findByText('16 MiB / 16 MiB');
    expect(screen.getAllByRole('meter')).toHaveLength(6);
    expect(screen.getAllByText('已满')).toHaveLength(5);
    expect(screen.getByText('已超额')).toBeTruthy();
    expect(screen.getByText(/先导出备份/)).toBeTruthy();
    expect(screen.getByText(/删除某本书的全部书签/)).toBeTruthy();
    expect(screen.getByRole('meter', { name: '独立文件' }).getAttribute('aria-valuetext')).toBe('1,000 / 1,000');
    expect(screen.getByRole('meter', { name: '自定义书目' }).getAttribute('aria-valuenow')).toBe('1000');
    await rerender({ backupBusy: true });
    await rerender({ backupBusy: false });
    await screen.findByText('500 KiB / 16 MiB');
    expect(call).toHaveBeenCalledTimes(2);
  });

  it('reports capacity errors and allows another read without writing', async () => {
    call.mockRejectedValueOnce(new Error('读取失败')).mockResolvedValueOnce(usage);
    render(StorageUsageCard);
    await screen.findByRole('alert');
    await fireEvent.click(screen.getByText('重新读取'));
    await screen.findByText('20 / 20');
    expect(call.mock.calls).toEqual([['get_storage_usage'], ['get_storage_usage']]);
  });
});

it('keeps an export error above the scroll area with the selection available for retry', async () => {
  call.mockRejectedValueOnce(new Error('写入失败，请检查权限')).mockResolvedValueOnce({ documentCount: 1, annotationCount: 0 });
  open('export');
  await fireEvent.click(screen.getByText('导出备份（8 项）'));
  const alert = await screen.findByRole('alert');
  expect(alert.textContent).toContain('写入失败');
  expect(alert.parentElement?.tagName).toBe('DIALOG');
  expect(alert.nextElementSibling?.classList.contains('content')).toBe(true);
  await fireEvent.click(screen.getByText('导出备份（8 项）'));
  await screen.findByText(/已导出 8 项/);
  expect(screen.queryByRole('alert')).toBeNull();
});

it('puts a refresh failure ahead of the receipt without reapplying saved data', async () => {
  call.mockResolvedValueOnce(preview()).mockResolvedValueOnce(receipt);
  const { onRestored } = open();
  onRestored.mockRejectedValueOnce(new Error('刷新失败'));
  await fireEvent.click(await screen.findByText('确认恢复（1 本）'));
  const alert = await screen.findByRole('alert');
  expect(alert.textContent).toMatch(/数据已经保存.*刷新失败/);
  expect(alert.compareDocumentPosition(screen.getByRole('status')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(screen.queryByText(/确认恢复/)).toBeNull();
  expect(screen.getByText('完成')).toBeTruthy();
});
