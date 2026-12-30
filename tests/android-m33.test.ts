import { readFileSync } from 'node:fs';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import { addPluginListener, invoke } from '@tauri-apps/api/core';
import { comicMode, loadComic, saveComic } from '../src/lib/reader/androidComic';
import { fontFamily, importFont, listenForRecoveredFont, mountReaderFont } from '../src/lib/reader/androidFonts';
import { reflowText, type ReflowResult } from '../src/lib/reader/pdfReflow';
import { DEFAULT_MOBILE_READER_PREFS } from '../src/lib/platform';
import { DEFAULT_READER_PREFERENCES } from '../src/lib/typography';
import MobileChrome from '../src/lib/components/MobileChrome.svelte';
import Settings from '../src/lib/components/MobileReaderSettingsSheet.svelte';
import MarkdownView from '../src/lib/components/MarkdownView.svelte';
import PdfReflowView from '../src/lib/components/PdfReflowView.svelte';

vi.mock('@tauri-apps/api/core', () => ({ addPluginListener: vi.fn(), invoke: vi.fn(), isTauri: () => true }));

function settings() {
  return {
    theme: 'light' as const, androidReader: true, preferences: DEFAULT_READER_PREFERENCES,
    mobilePrefs: DEFAULT_MOBILE_READER_PREFS, onChangeTheme: vi.fn(),
    onChangePreferences: vi.fn(), onChangeMobilePrefs: vi.fn(),
  };
}

describe('Android private fonts', () => {
  const font = { id: '123456789abcdef0', name: '行书.ttf' };
  it('cancels silently, selects the imported family and clears it for presets', async () => {
    const props = settings();
    vi.mocked(invoke).mockResolvedValueOnce([]).mockResolvedValueOnce(null).mockResolvedValueOnce([])
      .mockResolvedValueOnce(font).mockResolvedValueOnce([font]);
    render(Settings, { props });
    await fireEvent.click(await screen.findByText('导入本地字体'));
    await screen.findByText('导入本地字体');
    expect(props.onChangePreferences).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByText('导入本地字体'));
    await screen.findByText(font.name);
    expect(props.onChangePreferences).toHaveBeenCalledWith(expect.objectContaining({
      customFontFamily: fontFamily(font.id),
    }));
    await fireEvent.click(screen.getByText('楷体'));
    expect(props.onChangePreferences).toHaveBeenLastCalledWith(expect.objectContaining({
      customFontFamily: '', fontFamily: 'kai',
    }));
  });

  it('migrates a selected legacy family when the private registry supplies its stable ID', async () => {
    const props = settings();
    const upgraded = { ...font, legacyId: font.id, id: '0123456789abcdef'.repeat(2) };
    vi.mocked(invoke).mockResolvedValueOnce([upgraded]);
    const ui = render(Settings, { props: { ...props, preferences: { ...props.preferences, customFontFamily: fontFamily(font.id) } } });
    await screen.findByText(font.name);
    expect(props.onChangePreferences).toHaveBeenCalledWith(expect.objectContaining({
      customFontFamily: fontFamily(upgraded.id),
    }));
    ui.unmount();
  });

  it('allows the Tauri binary IPC endpoint in the bundled WebView', () => {
    const { app } = JSON.parse(readFileSync('src-tauri/tauri.conf.json', 'utf8'));
    const origins = app.security.csp.match(/(?:^|;)\s*connect-src\s+([^;]+)/)?.[1].split(/\s+/);
    expect(origins).toContain('http://ipc.localhost');
    expect(origins).not.toContain('*');
  });

  it.each([false, true])('decodes and releases the font with IPC array fallback=%s', async fallback => {
    const original = Object.getOwnPropertyDescriptor(document, 'fonts');
    const registry = { add: vi.fn(), delete: vi.fn() };
    const bytes = new Uint8Array([0, 1, 0, 0, 18, 164, 255]);
    const decode = vi.fn();
    const loaded = vi.fn();
    const failed = vi.fn();
    vi.stubGlobal('FontFace', class {
      constructor(family: string, data: ArrayBuffer) { decode(family, data); }
      async load() { return this; }
    });
    Object.defineProperty(document, 'fonts', { configurable: true, value: registry });
    try {
      vi.mocked(invoke).mockResolvedValueOnce(fallback ? Array.from(bytes) : bytes.buffer);
      const stable = fontFamily(font.id.repeat(2));
      const dispose = mountReaderFont(stable, loaded, failed);
      await waitFor(() => expect(loaded).toHaveBeenCalledOnce());
      expect(decode).toHaveBeenCalledWith(stable, expect.any(ArrayBuffer));
      expect(new Uint8Array(decode.mock.calls[0][1])).toEqual(bytes);
      expect(registry.add).toHaveBeenCalledOnce();
      dispose?.();
      expect(registry.delete).toHaveBeenCalledWith(registry.add.mock.calls[0][0]);
      expect(failed).not.toHaveBeenCalled();
    } finally {
      if (original) Object.defineProperty(document, 'fonts', original);
      else Reflect.deleteProperty(document, 'fonts');
      vi.unstubAllGlobals();
    }
  });

  it('reloads the selected face after a same-ID repair and stops listening on unmount', async () => {
    const stable = { ...font, id: font.id.repeat(2) };
    const original = Object.getOwnPropertyDescriptor(document, 'fonts');
    const registry = { add: vi.fn(), delete: vi.fn() };
    vi.stubGlobal('FontFace', class { async load() { return this; } });
    Object.defineProperty(document, 'fonts', { configurable: true, value: registry });
    const loaded = vi.fn();
    const failed = vi.fn();
    vi.mocked(invoke).mockRejectedValueOnce('damaged').mockResolvedValueOnce(stable)
      .mockResolvedValueOnce(new ArrayBuffer(64)).mockResolvedValueOnce(stable);
    const dispose = mountReaderFont(fontFamily(stable.id), loaded, failed);
    try {
      await waitFor(() => expect(failed).toHaveBeenCalledOnce());
      await importFont();
      await waitFor(() => expect(loaded).toHaveBeenCalledOnce());
      expect(registry.add).toHaveBeenCalledOnce();
    } finally {
      dispose?.();
      if (original) Object.defineProperty(document, 'fonts', original);
      else Reflect.deleteProperty(document, 'fonts');
      vi.unstubAllGlobals();
    }
    expect(registry.delete).toHaveBeenCalledOnce();
    await importFont();
    expect(invoke).toHaveBeenLastCalledWith('android_import_font');
  });

  it('consumes only the recovered result without opening a second picker or replacing a newer choice', async () => {
    const unregister = vi.fn().mockResolvedValue(undefined);
    let notify!: () => Promise<void>;
    vi.mocked(addPluginListener).mockImplementationOnce(async (name, event, cb) => {
      expect([name, event]).toEqual(['reed-android', 'reader-font-ready']);
      notify = cb as typeof notify;
      return { plugin: name, event, channelId: 17, unregister };
    });
    let revision = 0;
    const choose = vi.fn();
    const report = vi.fn();
    const stop = await listenForRecoveredFont(() => revision, choose, report);
    vi.mocked(invoke).mockResolvedValueOnce(font).mockResolvedValueOnce(null)
      .mockResolvedValueOnce(font).mockRejectedValueOnce('无效的字体来源');
    await notify();
    expect(invoke).toHaveBeenLastCalledWith('android_import_font', { recover: true });
    expect(choose).toHaveBeenCalledWith(fontFamily(font.id));
    expect(report).toHaveBeenCalledWith(expect.stringContaining(font.name));
    await notify();
    expect(report).toHaveBeenCalledOnce();
    const slow = notify();
    revision++;
    await slow;
    expect(choose).toHaveBeenCalledOnce();
    await notify();
    expect(report).toHaveBeenLastCalledWith('无效的字体来源');
    const count = vi.mocked(invoke).mock.calls.length;
    stop();
    await notify();
    expect(invoke).toHaveBeenCalledTimes(count);
    expect(unregister).toHaveBeenCalledOnce();
  });

  it('drops stale reads on switch and handles missing files at startup', async () => {
    const loaded = vi.fn();
    const failed = vi.fn();
    vi.mocked(invoke).mockRejectedValueOnce('missing').mockRejectedValueOnce('missing');
    mountReaderFont(fontFamily(font.id), loaded, failed)?.();
    const unmount = mountReaderFont(fontFamily(font.id), loaded, failed);
    await waitFor(() => expect(failed).toHaveBeenCalledOnce());
    expect(loaded).not.toHaveBeenCalled();
    expect(invoke).toHaveBeenLastCalledWith('android_read_font', { id: font.id });
    expect(mountReaderFont('system', loaded, failed)).toBeUndefined();
    unmount?.();
  });
});

describe('Android PDF text reflow', () => {
  function item(str: string, x = 16, y = 540, width = 120) {
    return { str, transform: [12, 0, 0, 12, x, y], width, height: 12 };
  }

  it('joins wrapped lines without adding spaces to Chinese prose', () => {
    expect(reflowText([
      item('这是一段分成两行的'), item('中文文字。', 16, 524), item('A new paragraph.', 16, 498),
    ])).toEqual({ paragraphs: ['这是一段分成两行的中文文字。', 'A new paragraph.'] });
  });

  it.each([
    ['双栏', [item('First column'), item('line two', 16, 520), item('Second column', 240)]],
    ['表格', [item('April totals'), item('Revenue', 230), item('Cost', 380)]],
    ['公式', [item('The equation: ∑x² = 1')]],
    ['扫描件', []],
    ['无效编码', [item('broken characters �')]],
  ] as const)('retains the original for %s', (_, items) => {
    expect(reflowText([...items])).toHaveProperty('reason');
  });

  it('switches in the PDF sheet and hides incompatible controls while active', async () => {
    const onPdfAction = vi.fn();
    const onOpenSheet = vi.fn();
    const pdf = (reflow: boolean) => ({
      page: 2, total: 12,
      controls: { zoom: 100, filter: '原色', canReflow: true, canDual: false, active: { reflow } },
    });
    const { rerender } = render(MobileChrome, { props: {
      title: '书', hasDocument: true, visible: true, activeSheet: 'appearance',
      progress: .1, onSeekProgress: vi.fn(), onOpenSheet, onOpenFind: vi.fn(), pdf: pdf(false),
      onToggleFavorite: vi.fn(), onToggleReadingLayout: vi.fn(), onPdfAction,
    } });
    await fireEvent.click(screen.getByText('文字重排'));
    expect(onPdfAction).toHaveBeenCalledWith('reflow');
    expect(onOpenSheet).toHaveBeenCalledWith(null);
    await rerender({ pdf: pdf(true) });
    expect(screen.queryByText('适合宽度')).toBeNull();
    await fireEvent.click(screen.getByText('返回原版'));
    expect(onPdfAction).toHaveBeenCalledTimes(2);
  });

  it('discards stale extraction, renders only text and returns to the same page', async () => {
    let finish!: (value: ReflowResult) => void;
    const read = vi.fn().mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }))
      .mockResolvedValueOnce({ paragraphs: ['<b>正文</b>'] }).mockResolvedValueOnce({ reason: '扫描件' });
    const exit = vi.fn();
    const step = vi.fn();
    const { rerender } = render(PdfReflowView, { props: { page: 1, total: 3, read, exit, step } });
    await rerender({ page: 2 });
    finish({ reason: 'stale' });
    expect((await screen.findByText('<b>正文</b>')).parentElement?.dataset.page).toBe('2');
    expect(exit).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByText('返回原版'));
    expect(exit).toHaveBeenCalledWith();
    await fireEvent.click(screen.getByText('下一页'));
    expect(step).toHaveBeenCalledWith(1);
    await rerender({ page: 3 });
    await waitFor(() => expect(exit).toHaveBeenLastCalledWith('扫描件'));
  });
});

describe('Android per-book comics', () => {
  it('separates case-sensitive Android paths, preserves RTL and clamps magnification', () => {
    const a = '/library/a.cbz';
    const b = '/library/A.cbz';
    expect(loadComic(a, 'paged-rtl')).toEqual({ layout: 'single', rtl: true, scale: 1 });
    expect(saveComic(a, { layout: 'double', rtl: true, scale: 1.754 })).toBe(true);
    saveComic(b, { layout: 'strip', rtl: false, scale: 10 });
    expect(loadComic(a, 'vertical-strip')).toEqual({ layout: 'double', rtl: true, scale: 1.75 });
    expect(comicMode(loadComic(a, 'vertical-strip'))).toBe('paged-rtl');
    expect(loadComic(b, 'paged-rtl')).toEqual({ layout: 'strip', rtl: false, scale: 2.8 });
    saveComic(a, { layout: 'single', rtl: false, scale: .3 });
    expect(loadComic(a, 'paged-rtl')).toEqual({ layout: 'single', rtl: false, scale: 1 });
  });

  it('falls back cleanly for damaged or unavailable WebView storage', () => {
    vi.stubGlobal('localStorage', {
      getItem: () => 'invalid JSON',
      setItem: () => { throw Error('quota'); },
    });
    try {
      const prefs = loadComic('/offline.cbz', 'paged-ltr');
      expect(prefs).toEqual({ layout: 'single', rtl: false, scale: 1 });
      expect(saveComic('/offline.cbz', prefs)).toBe(false);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('keeps layout changes local to the active book', async () => {
    const props = settings();
    const onComic = vi.fn();
    vi.mocked(invoke).mockResolvedValueOnce([]);
    render(Settings, { props: {
      ...props, isCbz: true, comic: { layout: 'single', rtl: true, scale: 1.4 }, onComic,
    } });
    await fireEvent.click(screen.getByRole('tab', { name: '阅读交互' }));
    await fireEvent.click(screen.getByText('双页'));
    expect(onComic).toHaveBeenCalledWith({ layout: 'double', rtl: true, scale: 1.4 });
    expect(props.onChangeMobilePrefs).not.toHaveBeenCalled();
    expect(props.onChangePreferences).not.toHaveBeenCalled();
  });

  it('ignores unassigned RTL tap zones, keeps the center toolbar and honors deliberate turns', async () => {
    const onTapCenter = vi.fn();
    const ui = render(MarkdownView, { props: {
      document: {
        path: '/comic.cbz', fileName: 'comic.cbz', title: '画册', format: 'cbz',
        dialect: { id: 'cbz', name: 'CBZ', rawHtmlPolicy: 'sanitized', extensions: ['cbz'] },
        html: '<div class="cbz-reader">' + '<figure class="cbz-page"><img alt="画"></figure>'.repeat(3) + '</div>',
        toc: [], stats: { lines: 1, words: 1, chars: 2 },
      },
      theme: 'light', initialPosition: null, androidTurnMode: 'none', androidSelection: true,
      mobileMode: true, readingLayout: 'paged', cbzReadingMode: 'paged-rtl', tapZoneMode: 'swipe-only',
      onTapCenter, onPositionChange: vi.fn(), onActiveHeadingChange: vi.fn(), onProgressChange: vi.fn(),
      onOpenFile: vi.fn(), onOpenFolder: vi.fn(), onOpenExternalUrl: vi.fn(),
    } });
    await waitFor(() => expect(ui.component.getMobilePages()).toEqual({ page: 1, total: 3 }));
    const image = ui.container.querySelector('figure img')!;
    const tap = async (x: number, y: number) => {
      const point = { clientX: innerWidth * x, clientY: innerHeight * y };
      for (const type of ['touchstart', 'touchend']) {
        image.dispatchEvent(Object.assign(new Event(type, { bubbles: true, cancelable: true }), {
          touches: type === 'touchstart' ? [point] : [], changedTouches: [point],
        }));
      }
      await vi.advanceTimersByTimeAsync(320);
      return ui.component.getMobilePages()?.page;
    };
    vi.useFakeTimers();
    try {
      expect(await tap(.15, .5)).toBe(1);
      await ui.rerender({ tapZoneMode: 'standard' });
      expect(await tap(.5, .07)).toBe(1);
      expect(onTapCenter).not.toHaveBeenCalled();
      expect(await tap(.5, .5)).toBe(1);
      expect(onTapCenter).toHaveBeenCalledOnce();
      expect(await tap(.15, .5)).toBe(2);
      expect(await tap(.85, .5)).toBe(1);
      await ui.rerender({ tapZoneMode: 'left-handed' });
      expect(await tap(.15, .5)).toBe(2);
      expect(await tap(.5, .5)).toBe(2);
      expect(onTapCenter).toHaveBeenCalledTimes(2);
      expect(await tap(.85, .5)).toBe(3);
    } finally {
      vi.useRealTimers();
    }
  });

  it('pairs pages on a narrow screen, commits only completed pinches and restores scale', async () => {
    const onComicScale = vi.fn();
    const { container, rerender, component } = render(MarkdownView, { props: {
      document: {
        path: '/comic.cbz', fileName: 'comic.cbz', title: '画册', format: 'cbz',
        dialect: { id: 'cbz', name: 'CBZ', rawHtmlPolicy: 'sanitized', extensions: ['cbz'] },
        html: '<div class="cbz-reader">' + '<figure class="cbz-page"><img alt="画"></figure>'.repeat(3) + '</div>',
        toc: [], stats: { lines: 1, words: 1, chars: 2 },
      },
      theme: 'light', initialPosition: null, androidTurnMode: 'none', androidSelection: true,
      mobileMode: true, readingLayout: 'dual', cbzReadingMode: 'paged-rtl', comicScale: 1.2, onComicScale,
      onPositionChange: vi.fn(), onActiveHeadingChange: vi.fn(), onProgressChange: vi.fn(),
      onOpenFile: vi.fn(), onOpenFolder: vi.fn(), onOpenExternalUrl: vi.fn(),
    } });
    const view = container.querySelector<HTMLElement>('.reader-scroll')!;
    expect(view.classList.contains('reverse-pair')).toBe(true);
    await waitFor(() => expect(component.getMobilePages()).toEqual({ page: 1, total: 2 }));
    expect(container.querySelector('.page-flip-bar')).toBeNull();
    const chrome = render(MobileChrome, { props: {
      title: '画册', hasDocument: true, visible: true, activeSheet: null, readingLayout: 'dual',
      progress: 0, pages: component.getMobilePages(), onStepPage: component.turnPage,
      onSeekProgress: component.seekToProgress, onOpenSheet: vi.fn(), onOpenFind: vi.fn(),
      onToggleFavorite: vi.fn(), onToggleReadingLayout: vi.fn(),
    } });
    expect(screen.getByText('第 1 / 2 页').parentElement).toBe(screen.getByLabelText('阅读页码').parentElement);
    await fireEvent.click(screen.getByRole('button', { name: '下一页' }));
    await waitFor(() => expect(component.getMobilePages()?.page).toBe(2));
    await chrome.rerender({ pages: component.getMobilePages() });
    expect(screen.getByText('第 2 / 2 页')).toBeTruthy();
    expect((screen.getByRole('button', { name: '下一页' }) as HTMLButtonElement).disabled).toBe(true);
    const touch = (type: string, dist: number) => {
      const points = [100, 100 + dist].map(clientX => ({ clientX, clientY: 100 }));
      view.dispatchEvent(Object.assign(new Event(type, { bubbles: true, cancelable: true }), {
        touches: dist ? points : [], changedTouches: points,
      }));
    };
    touch('touchstart', 100);
    touch('touchmove', 200);
    touch('touchcancel', 0);
    expect(onComicScale).not.toHaveBeenCalled();
    touch('touchstart', 100);
    touch('touchmove', 150);
    touch('touchend', 0);
    await tick();
    expect(onComicScale.mock.calls[0][0]).toBeCloseTo(1.8);
    await rerender({ comicScale: 1.5 });
    expect(view.style.getPropertyValue('--comic-size')).toBe('150%');
  });
});
