import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';
import * as api from '../src/lib/api';
import WorkspaceSearchModal from '../src/lib/components/WorkspaceSearchModal.svelte';
import MobileKnowledgePanel from '../src/lib/components/MobileKnowledgePanel.svelte';
import ShelfStatus from '../src/lib/components/ShelfStatus.svelte';
import type { WorkspaceSearchResponse, WorkspaceSnapshot } from '../src/lib/types';

const folder: WorkspaceSnapshot = {
  rootPath: 'C:\\Books', kind: 'folder', displayName: 'Books', fileCount: 1,
  scannedAt: 1700000000000, initialFile: null, truncated: false, tree: [],
};
const page: WorkspaceSearchResponse = {
  query: '晨', groups: [], matchedFiles: 0, totalHits: 0, searchedFiles: 9, elapsedMs: 22,
  skippedPdfFiles: 0, skippedLargeFiles: 0, truncated: false, skippedCount: 150,
  skippedEntries: [{ path: '/a.epub', reason: 'unreadable' }, { path: '/b.cbz', reason: 'unsupported' }],
  partialRoots: ['/partial'], offlineRoots: ['/offline'],
};

function mountSearch(mobile: boolean) {
  if (mobile) return render(MobileKnowledgePanel, {
    scope: 'text', query: '晨', shelfCount: 2, onOpenWorkspaceSearch: vi.fn(),
    onOpenGlobalAnnotations: vi.fn(), onOpenReadingStats: vi.fn(), onJumpToAnnotation: vi.fn(),
    onSelectHit: vi.fn(), onMessage: vi.fn(),
  });
  return render(WorkspaceSearchModal, {
    open: true, workspaces: [folder], initialQuery: '晨', onSelectHit: vi.fn(), onClose: vi.fn(),
  });
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

for (const mobile of [false, true]) {
  const client = mobile ? 'mobile' : 'desktop';

  it(`${client} stop ignores late results and uses the original request ID`, async () => {
    const search = vi.spyOn(api, 'searchWorkspace');
    const cancel = vi.spyOn(api, 'cancelWorkspaceSearch').mockResolvedValue(true);
    const times: number[] = [];
    const benchmark = import.meta.env.VITE_REED_BENCH_UI === '1';
    for (let i = 0; i < (benchmark ? 20 : 1); i++) {
      let finish!: (result: WorkspaceSearchResponse) => void;
      search.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
      const view = mountSearch(mobile);
      await waitFor(() => expect(search).toHaveBeenCalledTimes(i + 1));
      const id = search.mock.calls[i][0].request?.id;
      expect(id).toBeTruthy();
      const stop = screen.getByText('停止检索');
      const start = performance.now();
      stop.click();
      await tick();
      const elapsed = performance.now() - start;
      expect(screen.getByText(/已停止检索/)).toBeTruthy();
      times.push(elapsed);
      expect(cancel).toHaveBeenLastCalledWith(id);
      finish(page);
      await tick();
      expect(screen.queryByText(/跳过文件明细/)).toBeNull();
      expect(screen.getByText(/已停止检索/)).toBeTruthy();
      view.unmount();
    }
    expect(cancel).toHaveBeenCalledTimes(times.length);
    if (benchmark) console.log('REED_UI ' + JSON.stringify({ client, times }));
  }, 20000);

  it(`${client} retries only eligible paths, then restores the full query`, async () => {
    const search = vi.spyOn(api, 'searchWorkspace').mockResolvedValue(page);
    mountSearch(mobile);
    await fireEvent.click(await screen.findByText(/跳过文件明细/));
    expect(screen.getByText(/仅列出前 2 个/)).toBeTruthy();
    expect(screen.getByText(/\/partial/)).toBeTruthy();
    await fireEvent.click(screen.getByText('重试失败文档'));
    await screen.findByText(/仅检索重试文档/);
    expect(search.mock.calls[1][0].request?.retryPaths).toEqual(['/a.epub']);
    expect(search.mock.calls[1][0].request?.id).not.toEqual(search.mock.calls[0][0].request?.id);
    await fireEvent.click(screen.getByText('重新检索全部'));
    await waitFor(() => expect(search).toHaveBeenCalledTimes(3));
    expect(search.mock.calls[2][0].request?.retryPaths).toBeUndefined();
  });
}

it('keeps the next request stoppable when its predecessor rejects late', async () => {
  let rejectFirst!: (error: Error) => void;
  const search = vi.spyOn(api, 'searchWorkspace')
    .mockReturnValueOnce(new Promise((_, reject) => { rejectFirst = reject; }))
    .mockReturnValueOnce(new Promise(() => {}));
  const cancel = vi.spyOn(api, 'cancelWorkspaceSearch').mockResolvedValue(true);
  mountSearch(false);
  await fireEvent.click(screen.getByLabelText('区分大小写'));
  expect(search).toHaveBeenCalledTimes(2);
  expect(cancel).toHaveBeenCalledWith(search.mock.calls[0][0].request?.id);
  rejectFirst(new Error('late failure'));
  await tick();
  expect(screen.queryByText('late failure')).toBeNull();
  await fireEvent.click(screen.getByText('停止检索'));
  expect(cancel).toHaveBeenLastCalledWith(search.mock.calls[1][0].request?.id);
  expect(screen.getByText(/已停止检索/)).toBeTruthy();
});

it('mobile stop during debounce prevents a worker from starting', async () => {
  const search = vi.spyOn(api, 'searchWorkspace').mockResolvedValue(page);
  mountSearch(true);
  await fireEvent.click(screen.getByText('停止检索'));
  await new Promise((resolve) => setTimeout(resolve, 300));
  expect(search).not.toHaveBeenCalled();
  expect(screen.getByText(/已停止检索/)).toBeTruthy();
});

it('reads confirmed watcher state lazily and refreshes a single folder', async () => {
  const watched = vi.spyOn(api, 'watchedShelfRoots').mockResolvedValue(['c:/books']);
  const retry = vi.fn(async () => {});
  render(ShelfStatus, {
    workspaces: [folder, { ...folder, rootPath: '/manual', truncated: true }],
    unavailable: [{ kind: 'folder', path: '/lost' }],
    disabled: false, onRetry: retry,
  });
  expect(watched).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByText(/书架目录状态/));
  expect(await screen.findByText('已实时监听')).toBeTruthy();
  expect(screen.getByText('仅手动刷新')).toBeTruthy();
  expect(screen.getByText(/扫描不全/)).toBeTruthy();
  expect(screen.getByText('离线')).toBeTruthy();
  expect(screen.getAllByText(/最后刷新/)).toHaveLength(3);
  await fireEvent.click(screen.getByText('刷新此目录'));
  expect(retry).toHaveBeenCalledWith(folder.rootPath);
});

it.each([false, true])('shows a retry state for host and worker stops without hiding failures (mobile=%s)', async mobile => {
  const search = vi.spyOn(api, 'searchWorkspace')
    .mockRejectedValueOnce('检索已停止')
    .mockRejectedValueOnce(new Error('Operation cancelled'))
    .mockRejectedValueOnce('文件检索工作线程意外停止');
  mountSearch(mobile);
  await screen.findByText(/已停止检索/);
  expect(screen.queryByRole('alert')).toBeNull();
  await fireEvent.click(screen.getByText('重新检索'));
  await waitFor(() => expect(search).toHaveBeenCalledTimes(2));
  await fireEvent.click(await screen.findByText('重新检索'));
  expect((await screen.findByRole('alert')).textContent).toContain('文件检索工作线程意外停止');
});

it('never requests desktop watcher data on Android and preserves case in scan status keys', async () => {
  const watched = vi.spyOn(api, 'watchedShelfRoots').mockResolvedValue(['/books']);
  const retry = vi.fn(async () => {});
  const view = render(ShelfStatus, {
    mobile: true, workspaces: [{ ...folder, rootPath: '/books' }], unavailable: [],
    disabled: false, onRetry: retry,
  });
  await fireEvent.click(screen.getByText(/书架目录状态/));
  expect(screen.getByText('仅手动刷新')).toBeTruthy();
  expect(screen.queryByText(/监听/)).toBeNull();
  expect(watched).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByText('刷新此目录'));
  expect(retry).toHaveBeenCalledWith('/books');
  await view.rerender({ workspaces: [], unavailable: [{ kind: 'folder', path: '/Books' }] });
  expect(screen.getByText(/最后刷新 · 暂无记录/)).toBeTruthy();
});

it('queries the watcher only once when forgetting one of two visible folders', async () => {
  const watched = vi.spyOn(api, 'watchedShelfRoots').mockResolvedValue([]);
  const view = render(ShelfStatus, {
    workspaces: [folder, { ...folder, rootPath: 'C:/Other' }], unavailable: [],
    disabled: false, onRetry: vi.fn(async () => {}),
  });
  await fireEvent.click(screen.getByText(/书架目录状态/));
  expect(watched).toHaveBeenCalledOnce();
  watched.mockClear();
  await view.rerender({ workspaces: [folder] });
  expect(watched).toHaveBeenCalledOnce();
});

it('retains the last successful scan across Windows path aliases and drops forgotten folders', async () => {
  vi.spyOn(api, 'watchedShelfRoots').mockResolvedValue([]);
  const view = render(ShelfStatus, {
    workspaces: [folder], unavailable: [], disabled: false, onRetry: vi.fn(async () => {}),
  });
  await fireEvent.click(screen.getByText(/书架目录状态/));
  const time = screen.getByText(/最后刷新/).textContent!;
  const unavailable = [{ kind: 'folder' as const, path: 'c:/books/' }];
  await view.rerender({ workspaces: [], unavailable });
  expect(screen.getByText(/最后刷新/).textContent).toBe(time);
  await view.rerender({ workspaces: [{ ...folder, rootPath: 'c:/BOOKS', scannedAt: undefined }], unavailable: [] });
  expect(screen.getByText(/最后刷新/).textContent).toBe(time);
  await view.rerender({ workspaces: [], unavailable: [] });
  await view.rerender({ workspaces: [], unavailable });
  if (!screen.queryByText(/最后刷新/)) await fireEvent.click(screen.getByText(/书架目录状态/));
  expect(screen.getByText(/最后刷新 · 暂无记录/)).toBeTruthy();
});
