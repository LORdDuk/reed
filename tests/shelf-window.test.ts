import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as api from '../src/lib/api';
import LibraryHome from '../src/lib/components/LibraryHome.svelte';
import MobileLibraryView from '../src/lib/mobile/MobileLibraryView.svelte';
import { clearCoverCache } from '../src/lib/bookCovers';
import type { ShelfScrollPositions } from '../src/lib/shelfWindow.svelte';
import type { WorkspaceSnapshot } from '../src/lib/types';

const name = (i: number) => 'Title-' + String(i).padStart(4, '0');
function props(count: number) {
  const scrollPositions: ShelfScrollPositions = new Map();
  const ws: WorkspaceSnapshot = {
    kind: 'folder', displayName: 'Books', rootPath: '/shelf', fileCount: count,
    truncated: false, initialFile: null,
    tree: Array.from({ length: count }, (_, index) => ({
      name: name(index + 1) + '.epub', path: '/shelf/' + name(index + 1) + '.epub',
      isDir: false, children: [], format: 'epub', modifiedAt: count - index,
    })),
  };
  return {
    workspaces: [ws], recentFiles: [], favoriteFiles: [], readingProgress: {},
    samplesAvailable: false, onOpenFile: vi.fn(), onOpenFolder: vi.fn(),
    onOpenSamples: vi.fn(), onOpenBook: vi.fn(), onToggleFavorite: vi.fn(),
    onOpenWorkspaceSearch: vi.fn(), onOpenAppSettings: vi.fn(), onMinimize: vi.fn(),
    onToggleMaximize: vi.fn(), onCloseWindow: vi.fn(), scrollPositions,
  };
}

beforeEach(() => {
  clearCoverCache();
  vi.spyOn(api, 'getBookCover').mockResolvedValue({ dataUrl: 'data:image/png;base64,AAAA' });
});
afterEach(() => {
  clearCoverCache();
  localStorage.removeItem('reed:library-view-mode');
});

describe('large bookshelves', () => {
  it.each([
    ['desktop', 'grid', 500], ['mobile', 'grid', 2000],
    ['desktop', 'list', 2000], ['mobile', 'list', 500],
  ] as const)('windows the %s %s and loads the last of %i covers', async (host, mode, count) => {
    localStorage.setItem('reed:library-view-mode', mode);
    const data = props(count);
    const mobile = host === 'mobile';
    const { container } = mobile
      ? render(MobileLibraryView, { props: { ...data, mode: 'shelf' } })
      : render(LibraryHome, { props: data });
    const scroller = container.querySelector<HTMLElement>(mobile ? '.ml-scroll' : '.lib-scroll')!;
    const cards = () => container.querySelectorAll('[role="button"][aria-label^="打开 Title-"]');
    const last = '打开 ' + name(count);
    const lastPath = '/shelf/' + name(count) + '.epub';
    await tick();
    expect(cards().length).toBeGreaterThan(0);
    expect(cards().length).toBeLessThan(50);
    expect(api.getBookCover).not.toHaveBeenCalledWith(lastPath);
    expect(screen.queryByLabelText(last)).toBeNull();

    scroller.scrollTop = 1_000_000;
    await fireEvent.scroll(scroller);
    const lastCard = await screen.findByLabelText(last);
    await waitFor(() => expect(api.getBookCover).toHaveBeenCalledWith(lastPath));
    await waitFor(() => expect(lastCard.querySelector('img')).toBeTruthy());
    expect(cards().length).toBeLessThan(50);
    expect(vi.mocked(api.getBookCover).mock.calls.length).toBeLessThan(100);
    await fireEvent.click(lastCard);
    expect(data.onOpenBook).toHaveBeenCalledWith(expect.objectContaining({ path: lastPath }));

    if (mobile) await fireEvent.click(screen.getByRole('button', { name: '搜索书架' }));
    const field = container.querySelector<HTMLInputElement>('input[aria-label="搜索书架"]')!;
    await fireEvent.input(field, { target: { value: 'Title-0001' } });
    expect(cards()).toHaveLength(1);
    expect(screen.queryByLabelText(last)).toBeNull();
    await fireEvent.input(field, { target: { value: '' } });
    await tick();
    expect(screen.getByLabelText(last)).toBeTruthy();
    expect(scroller.scrollTop).toBeGreaterThan(0);

    const finalCard = screen.getByLabelText(last);
    finalCard.focus();
    await fireEvent.keyDown(finalCard, { key: 'Home' });
    await tick();
    const first = screen.getByLabelText('打开 Title-0001');
    expect(document.activeElement).toBe(first);
    await fireEvent.keyDown(first, { key: 'End' });
    await tick();
    expect(document.activeElement).toBe(screen.getByLabelText(last));
  });

  it('restores the visible book across remounts even when new books change its row', async () => {
    localStorage.setItem('reed:library-view-mode', 'grid');
    const data = props(600);
    const first = render(LibraryHome, { props: data });
    const scroller = first.container.querySelector<HTMLElement>('.lib-scroll')!;
    scroller.scrollTop = 13080;
    await fireEvent.scroll(scroller);
    const [saved] = data.scrollPositions.values();
    expect(saved.path).toBe('/shelf/Title-0151.epub');
    first.unmount();

    // 120 previously older books now sort before the saved book.
    for (const book of data.workspaces[0].tree.slice(-120)) book.modifiedAt = 1000;
    const second = render(LibraryHome, { props: data });
    await tick();
    expect(screen.getByLabelText('打开 Title-0151')).toBeTruthy();
    expect(second.container.querySelector('.lib-scroll')?.scrollTop).toBeGreaterThan(saved.top);
  });

  it('keeps the bottom visible when the desktop import tile adds a final row', async () => {
    localStorage.setItem('reed:library-view-mode', 'grid');
    const { container } = render(LibraryHome, { props: props(300) });
    const scroller = container.querySelector<HTMLElement>('.lib-scroll')!;
    const extra = () => scroller.querySelector('.add-book-card') ? 260 : 0;
    // happy-dom has no layout engine. Simulate 100 three-column rows and
    // let the scrollbar clamp as the import tile enters the rendered range.
    let y = 0;
    Object.defineProperties(scroller, {
      clientHeight: { value: 600 },
      scrollHeight: { get: () => 26000 + extra() },
      scrollTop: {
        get: () => y,
        set: (value: number) => { y = Math.min(value, scroller.scrollHeight - 600); },
      },
    });
    expect(extra()).toBe(0);
    scroller.scrollTop = scroller.scrollHeight;
    await fireEvent.scroll(scroller);
    await tick();
    expect(extra()).toBe(260);
    expect(scroller.scrollTop + scroller.clientHeight).toBe(scroller.scrollHeight);
  });

  it('removes the selected folder as a unit without offering to delete its books', async () => {
    const onCloseFolder = vi.fn().mockResolvedValue(undefined);
    render(MobileLibraryView, { props: {
      ...props(3), mode: 'shelf', selectedFolderPath: '/shelf', onCloseFolder,
    } });
    await fireEvent.click(screen.getByRole('tab', { name: '文件夹' }));
    await fireEvent.click(screen.getByRole('button', { name: '移出文件夹' }));
    expect(onCloseFolder).toHaveBeenCalledWith('/shelf');
  });
});
