import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import * as bridge from '../src/lib/androidBridge';
import AndroidReadingStatus from '../src/lib/components/AndroidReadingStatus.svelte';
import MobileReaderSettingsSheet from '../src/lib/components/MobileReaderSettingsSheet.svelte';
import MarkdownView from '../src/lib/components/MarkdownView.svelte';
import {
  DEFAULT_MOBILE_READER_PREFS, loadMobileReaderPrefs, saveMobileReaderPrefs,
} from '../src/lib/platform';
import { animatePageTurn, startsInBackGesture } from '../src/lib/reader/androidPageTurn';
import { DEFAULT_READER_PREFERENCES } from '../src/lib/typography';
import type { RenderedDocument } from '../src/lib/types';

const prefs = { ...DEFAULT_MOBILE_READER_PREFS };
const metrics = { width: 1080, backLeft: 96, backRight: 120, battery: 64 };
const section = { title: '第二章', index: 1, total: 4, hasPrev: true, hasNext: true };

afterEach(() => {
  localStorage.removeItem('reed.mobileReaderPrefs.v1');
  vi.useRealTimers();
});

describe('Android reading preferences', () => {
  it('migrates old settings, rejects invalid values and persists all motion modes', () => {
    localStorage.setItem('reed.mobileReaderPrefs.v1', JSON.stringify({
      tapZoneMode: 'left-handed', pageTurnMode: 'spin', showReadingStatus: 'false',
    }));
    expect(loadMobileReaderPrefs()).toMatchObject({
      tapZoneMode: 'left-handed', pageTurnMode: 'slide', showReadingStatus: true,
    });
    for (const pageTurnMode of ['none', 'slide', 'cover'] as const) {
      saveMobileReaderPrefs({ ...prefs, pageTurnMode, showReadingStatus: false });
      expect(loadMobileReaderPrefs()).toMatchObject({ pageTurnMode, showReadingStatus: false });
    }
  });

  it('exposes the controls only on Android and preserves unrelated preferences', async () => {
    const onChangeMobilePrefs = vi.fn();
    const { rerender } = render(MobileReaderSettingsSheet, { props: {
      theme: 'light', preferences: { ...DEFAULT_READER_PREFERENCES }, mobilePrefs: prefs,
      onChangeTheme: vi.fn(), onChangePreferences: vi.fn(), onChangeMobilePrefs,
    } });
    await fireEvent.click(screen.getByRole('tab', { name: '阅读交互' }));
    expect(screen.queryByRole('group', { name: '横向翻页动效' })).toBeNull();
    await rerender({ androidReader: true });
    for (const [name, mode] of [['无动画', 'none'], ['覆盖', 'cover'], ['滑页', 'slide']] as const) {
      await fireEvent.click(screen.getByRole('button', { name }));
      expect(onChangeMobilePrefs).toHaveBeenLastCalledWith({ ...prefs, pageTurnMode: mode });
      await rerender({ mobilePrefs: { ...prefs, pageTurnMode: mode } });
      expect(screen.getByRole('button', { name }).getAttribute('aria-pressed')).toBe('true');
    }
    await fireEvent.click(screen.getByRole('switch', { name: '底部阅读状态栏' }));
    expect(onChangeMobilePrefs).toHaveBeenLastCalledWith({ ...prefs, showReadingStatus: false });
  });
});

describe('reading status', () => {
  it('shows chapter, book percentage, clock and battery, then hides on demand', async () => {
    const onMetrics = vi.fn();
    vi.spyOn(bridge, 'androidReaderMetrics').mockResolvedValue(metrics);
    const { rerender } = render(AndroidReadingStatus, { props: {
      enabled: true, title: '书名', progress: 0.4, section, onMetrics,
    } });
    await waitFor(() => expect(onMetrics).toHaveBeenCalledWith(metrics));
    const bar = screen.getByLabelText('阅读状态栏');
    expect(bar.textContent).toContain('第二章');
    expect(bar.textContent).toContain('35%');
    expect(bar.querySelector('time')?.textContent).toMatch(/^\d{2}:\d{2}$/);
    expect(screen.getByLabelText('剩余电量 64%')).toBeTruthy();
    await rerender({ enabled: false });
    expect(screen.queryByLabelText('阅读状态栏')).toBeNull();
  });

  it('refreshes on resume, tolerates no battery and ignores late results', async () => {
    // Don't let a real minute boundary inject a third metrics request.
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-01-01T10:00:15Z'));
    let resolve!: (value: typeof metrics) => void;
    const fetch = vi.spyOn(bridge, 'androidReaderMetrics')
      .mockImplementationOnce(() => new Promise(done => { resolve = done; }))
      .mockResolvedValue(null);
    const onMetrics = vi.fn();
    const { unmount } = render(AndroidReadingStatus, { props: {
      enabled: true, title: '书名', heading: '小节', progress: 0.75, onMetrics,
    } });
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    document.dispatchEvent(new Event('visibilitychange'));
    resolve(metrics);
    await Promise.resolve();
    expect(onMetrics).not.toHaveBeenCalled();
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event('visibilitychange'));
    await waitFor(() => expect(onMetrics).toHaveBeenCalledWith(null));
    expect(screen.getByText('小节')).toBeTruthy();
    expect(screen.getByText('75%')).toBeTruthy();
    expect(screen.queryByLabelText(/剩余电量/)).toBeNull();
    unmount();
    window.dispatchEvent(new Event('resize'));
    expect(fetch).toHaveBeenCalledTimes(2);
  });
});

it('keeps the selected paragraph through mobile toolbar reflow from three pages to two and back', async () => {
  let height = 480;
  let resize: (() => void) | undefined;
  // The middle paragraph moves onto the previous page when the controls collapse.
  vi.stubGlobal('ResizeObserver', class {
    constructor(private readonly notify: () => void) {}
    observe(el: HTMLElement) {
      if (!el.matches('.reader-scroll')) return;
      resize = this.notify;
      Object.defineProperties(el, {
        clientWidth: { configurable: true, value: 320 },
        clientHeight: { configurable: true, get: () => height },
      });
    }
    disconnect() {}
  });
  try {
    const onPositionChange = vi.fn();
    const onRenderReady = vi.fn();
    const onProgressChange = vi.fn();
    const { component, container } = render(MarkdownView, { props: {
      document: {
        path: '/sample.epub', fileName: 'sample.epub', title: '测试', format: 'epub',
        dialect: { id: 'epub', name: 'EPUB', rawHtmlPolicy: 'sanitized', extensions: ['epub'] },
        html: '<p>第一段</p><p>正在阅读的段落</p><p>最后一段</p>', toc: [],
        stats: { lines: 3, words: 3, chars: 13 }, section,
      },
      theme: 'light', initialPosition: null, androidTurnMode: 'none',
      mobileMode: true, readingLayout: 'paged', onPositionChange, onRenderReady,
      onActiveHeadingChange: vi.fn(), onProgressChange,
      onOpenFile: vi.fn(), onOpenFolder: vi.fn(), onOpenExternalUrl: vi.fn(),
    } });
    const track = container.querySelector<HTMLElement>('.paged-track')!;
    const stride = () => parseFloat(track.style.width) + 40;
    const expanded = () => parseFloat(track.style.height) > 550;
    Object.defineProperty(track, 'scrollWidth', {
      get: () => (expanded() ? 2 : 3) * stride() - 40,
    });
    await waitFor(() => expect(onRenderReady).toHaveBeenCalled());
    const blocks = container.querySelectorAll<HTMLElement>('article p');
    expect(blocks).toHaveLength(3);
    blocks.forEach((el, i) => {
      el.getBoundingClientRect = () => new DOMRect(
        Math.max(0, i - Number(expanded())) * stride(), 0, stride() - 40, 50,
      );
    });
    component.seekToProgress(.5);
    await waitFor(() => expect(onPositionChange).toHaveBeenCalledWith('/sample.epub',
      expect.objectContaining({ locator: expect.objectContaining({ exact: '正在阅读的段落' }) })));
    expect(component.getMobilePages()).toEqual({ page: 2, total: 3 });
    height = 640;
    resize!();
    await waitFor(() => expect(component.getMobilePages()).toEqual({ page: 1, total: 2 }));
    expect(onProgressChange).toHaveBeenLastCalledWith(0);
    height = 480;
    resize!();
    await waitFor(() => expect(component.getMobilePages()).toEqual({ page: 2, total: 3 }));
    expect(onProgressChange).toHaveBeenLastCalledWith(.5);
    expect(onPositionChange).toHaveBeenCalledTimes(1);

    // Collapse during the page-turn debounce. The new location must be saved
    // before the resize cancels the timer, without another write for the resize.
    vi.useFakeTimers();
    component.seekToProgress(1);
    height = 640;
    resize!();
    await vi.advanceTimersByTimeAsync(60);
    expect(component.getMobilePages()).toEqual({ page: 2, total: 2 });
    expect(onPositionChange).toHaveBeenLastCalledWith('/sample.epub',
      expect.objectContaining({ locator: expect.objectContaining({ exact: '最后一段' }) }));
    await vi.advanceTimersByTimeAsync(500);
    expect(onPositionChange).toHaveBeenCalledTimes(2);

    // Both paragraphs fit on the expanded first page. When controls return,
    // keep the spoken one in view even though the saved page starts earlier.
    component.seekToProgress(0);
    const spoken = blocks[1];
    spoken.getClientRects = () => [spoken.getBoundingClientRect()] as unknown as DOMRectList;
    spoken.classList.add('reed-tts-speaking');
    component.followSpeech(spoken, 'instant');
    height = 480;
    resize!();
    await vi.advanceTimersByTimeAsync(60);
    expect(component.getMobilePages()).toEqual({ page: 2, total: 3 });
    expect(onProgressChange).toHaveBeenLastCalledWith(.5);

    // A manual page change while paused takes priority over the old highlight.
    component.seekToProgress(1);
    height = 640;
    resize!();
    await vi.advanceTimersByTimeAsync(60);
    expect(component.getMobilePages()).toEqual({ page: 2, total: 2 });

    // The last two paragraphs share a page while the speech bar is open.
    // Stopping clears the highlight before ResizeObserver sees the taller
    // page. The old top paragraph now fits on the previous page.
    spoken.classList.remove('reed-tts-speaking');
    const last = blocks[2];
    last.getBoundingClientRect = () => new DOMRect(stride(), 0, stride() - 40, 50);
    last.getClientRects = () => [last.getBoundingClientRect()] as unknown as DOMRectList;
    height = 480;
    resize!();
    await vi.advanceTimersByTimeAsync(60);
    component.seekToProgress(.5);
    await vi.advanceTimersByTimeAsync(250);
    expect(component.captureCurrentPosition()?.locator?.exact).toBe('正在阅读的段落');
    last.classList.add('reed-tts-speaking');
    component.followSpeech(last, 'instant');
    last.classList.remove('reed-tts-speaking');
    height = 640;
    resize!();
    await vi.advanceTimersByTimeAsync(320);
    expect(component.getMobilePages()).toEqual({ page: 2, total: 2 });
    expect(onPositionChange).toHaveBeenLastCalledWith('/sample.epub',
      expect.objectContaining({ scrollRatio: 1, locator: expect.objectContaining({ exact: '最后一段' }) }));

    // A later manual turn must not resurrect the completed speech target.
    component.seekToProgress(0);
    height = 480;
    resize!();
    await vi.advanceTimersByTimeAsync(60);
    expect(component.getMobilePages()).toEqual({ page: 1, total: 3 });
  } finally {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  }
});

it('opens controls over a full-page table but leaves its links and horizontal drags alone', async () => {
  const onTapCenter = vi.fn();
  const select = vi.fn();
  const { container } = render(MarkdownView, { props: {
    document: {
      path: '/guide.md', fileName: 'guide.md', title: '表格', format: 'markdown',
      dialect: { id: 'markdown', name: 'Markdown', rawHtmlPolicy: 'sanitized', extensions: ['md'] },
      html: '<table><tbody><tr><td>文字<a href="#note">说明</a></td></tr></tbody></table>',
      toc: [], stats: { lines: 1, words: 2, chars: 4 }, section,
    },
    theme: 'light', initialPosition: null, androidTurnMode: 'none', mobileMode: true,
    readingLayout: 'paged', onPositionChange: vi.fn(), onActiveHeadingChange: vi.fn(),
    onProgressChange: vi.fn(), onOpenFile: vi.fn(), onOpenFolder: vi.fn(),
    onOpenExternalUrl: vi.fn(), onTapCenter, onSelectSection: select,
  } });
  await waitFor(() => expect(container.querySelector('td a')).toBeTruthy());
  function touch(target: string, start: number, end = start) {
    const el = container.querySelector(target)!;
    for (const type of ['touchstart', 'touchend']) {
      const point = { clientX: type === 'touchstart' ? start : end, clientY: innerHeight / 2 };
      el.dispatchEvent(Object.assign(new Event(type, { bubbles: true, cancelable: true }), {
        touches: type === 'touchend' ? [] : [point], changedTouches: [point],
      }));
    }
  }
  touch('td a', innerWidth / 2);
  touch('td', innerWidth / 2, innerWidth * .2);
  touch('td', innerWidth * .8);
  expect(select).not.toHaveBeenCalled();
  expect(onTapCenter).not.toHaveBeenCalled();
  touch('td', innerWidth / 2);
  expect(onTapCenter).toHaveBeenCalledOnce();
});

describe('back gesture isolation', () => {
  it('maps asymmetric physical insets to CSS pixels and reserves a safe fallback', () => {
    expect(startsInBackGesture(32, 360, metrics)).toBe(true);
    expect(startsInBackGesture(33, 360, metrics)).toBe(false);
    expect(startsInBackGesture(320, 360, metrics)).toBe(true);
    expect(startsInBackGesture(319, 360, metrics)).toBe(false);
    expect(startsInBackGesture(23, 360, null)).toBe(true);
    expect(startsInBackGesture(337, 360, null)).toBe(true);
    expect(startsInBackGesture(100, 360, null)).toBe(false);
  });

  it('leaves both system edges alone, ignores cancellation and still turns inside the page', async () => {
    const doc: RenderedDocument = {
      path: 'test.md', fileName: 'test.md', title: '测试', format: 'markdown',
      dialect: { id: 'markdown', name: 'Markdown', rawHtmlPolicy: 'sanitized', extensions: ['md'] },
      html: '<p>正文</p>', toc: [], stats: { lines: 1, words: 1, chars: 2 }, section,
    };
    const select = vi.fn();
    const adjust = vi.fn();
    const { container } = render(MarkdownView, { props: {
      document: doc, theme: 'light', initialPosition: null, androidTurnMode: 'none',
      mobileMode: true, readingLayout: 'paged', edgeBrightnessGesture: true, onAdjustBrightness: adjust,
      onPositionChange: vi.fn(), onActiveHeadingChange: vi.fn(), onProgressChange: vi.fn(),
      onOpenFile: vi.fn(), onOpenFolder: vi.fn(), onOpenExternalUrl: vi.fn(), onSelectSection: select,
    } });
    expect(container.querySelector('[aria-label="翻页控制"]')).toBeNull();
    const page = container.querySelector('.reader-scroll')!;
    function touch(type: string, x: number, y = 150) {
      const point = { clientX: x, clientY: y };
      page.dispatchEvent(Object.assign(new Event(type, { bubbles: true, cancelable: true }), {
        touches: type === 'touchend' ? [] : [point], changedTouches: [point],
      }));
    }
    touch('touchstart', 3);
    touch('touchmove', 4, 80);
    touch('touchend', 103);
    touch('touchstart', innerWidth - 4);
    touch('touchend', innerWidth - 104);
    touch('touchstart', 200);
    touch('touchcancel', 200);
    touch('touchend', 100);
    expect(select).not.toHaveBeenCalled();
    expect(adjust).not.toHaveBeenCalled();
    touch('touchstart', 200);
    touch('touchend', 10);
    expect(select).toHaveBeenCalledWith(2, null, 'start');
  });
});

describe('page turn animations', () => {
  function setup() {
    const stage = document.createElement('div');
    const track = stage.appendChild(document.createElement('div'));
    const cancel = vi.fn();
    const play = vi.fn(() => ({ cancel }));
    Object.defineProperty(track, 'animate', { value: play });
    Object.defineProperty(stage, 'animate', { value: play });
    const commit = vi.fn();
    return { stage, play, cancel, turn: { from: 1, to: 2, rtl: false, stride: 320, track, commit } };
  }

  it('commits once without animation in none mode and under reduced motion', () => {
    const { turn, play } = setup();
    animatePageTurn({ ...turn, mode: 'none' });
    vi.spyOn(window, 'matchMedia').mockReturnValue({ matches: true } as MediaQueryList);
    animatePageTurn({ ...turn, mode: 'slide' });
    animatePageTurn({ ...turn, mode: 'cover' });
    expect(play).not.toHaveBeenCalled();
    expect(turn.commit).toHaveBeenCalledTimes(3);
  });

  it('slides by the actual column stride, and cancelling never replays the position', () => {
    const { turn, play, cancel } = setup();
    const interrupt = animatePageTurn({ ...turn, mode: 'slide' });
    expect(play).toHaveBeenCalledWith([
      { transform: 'translateX(-320px)' }, { transform: 'translateX(-640px)' },
    ], expect.objectContaining({ duration: 220 }));
    interrupt?.();
    expect(cancel).toHaveBeenCalledOnce();
    expect(turn.commit).toHaveBeenCalledOnce();
  });

  it('reverses the cover direction for manga and blocks a delayed commit after switching', async () => {
    const { stage, turn } = setup();
    let update!: () => Promise<void>;
    const skipTransition = vi.fn();
    const descriptor = Object.getOwnPropertyDescriptor(document, 'startViewTransition');
    Object.defineProperty(document, 'startViewTransition', {
      configurable: true,
      value: (callback: () => Promise<void>) => {
        update = callback;
        return { skipTransition, ready: Promise.resolve(), finished: Promise.resolve() };
      },
    });
    try {
      const cancel = animatePageTurn({ ...turn, mode: 'cover', rtl: true });
      expect(stage.style.viewTransitionName).toBe('reed-cover-right');
      cancel?.();
      await update();
      expect(skipTransition).toHaveBeenCalledOnce();
      expect(turn.commit).not.toHaveBeenCalled();
      expect(stage.dataset.reedTurn).toBeUndefined();
      animatePageTurn({ ...turn, mode: 'cover' });
      expect(stage.style.viewTransitionName).toBe('reed-cover-left');
      await update();
      expect(turn.commit).toHaveBeenCalledOnce();
    } finally {
      if (descriptor) Object.defineProperty(document, 'startViewTransition', descriptor);
      else Reflect.deleteProperty(document, 'startViewTransition');
    }
  });
});
