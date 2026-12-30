import { render, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import * as bridge from '../src/lib/androidBridge';
import MarkdownView from '../src/lib/components/MarkdownView.svelte';
import { createTtsController, type TtsBackend } from '../src/lib/tts';

afterEach(() => vi.restoreAllMocks());

describe('阅读器分页跟读', () => {
  it.each([false, true])('从可见页开始，翻到同一高亮段并保存页码，Android=%s', async (android) => {
    let receive!: (event: bridge.AndroidTtsEvent) => void;
    vi.spyOn(bridge, 'listenAndroidTtsEvent').mockImplementation(async cb => {
      receive = cb;
      return () => {};
    });
    const command = vi.spyOn(bridge, 'androidTtsCommand').mockResolvedValue();
    const ready = vi.fn();
    const save = vi.fn();
    const view = render(MarkdownView, { props: {
      document: {
        path: '/speech.epub', fileName: 'speech.epub', title: '测试', format: 'epub',
        dialect: { id: 'epub', name: 'EPUB', rawHtmlPolicy: 'sanitized', extensions: ['epub'] },
        html: '<p>第一段</p><p>第二段</p><details><summary>更多</summary><p>第三段</p></details>', toc: [],
        stats: { lines: 3, words: 3, chars: 9 },
      },
      theme: 'light', initialPosition: null, androidTurnMode: 'none',
      mobileMode: true, readingLayout: 'paged', onPositionChange: save, onRenderReady: ready,
      onActiveHeadingChange: vi.fn(), onProgressChange: vi.fn(),
      onOpenFile: vi.fn(), onOpenFolder: vi.fn(), onOpenExternalUrl: vi.fn(),
    } });
    const track = view.container.querySelector<HTMLElement>('.paged-track')!;
    const stage = view.container.querySelector<HTMLElement>('.paged-stage')!;
    const stride = () => parseFloat(track.style.width) + 40;
    Object.defineProperty(track, 'scrollWidth', { get: () => 3 * stride() - 40 });
    await waitFor(() => expect(ready).toHaveBeenCalled());
    const article = view.container.querySelector<HTMLElement>('article')!;
    const blocks = article.querySelectorAll('p');
    const nativeScroll = vi.spyOn(HTMLElement.prototype, 'scrollIntoView');
    const shift = () => (view.component.getMobilePages()!.page - 1) * stride();
    stage.getBoundingClientRect = () => new DOMRect(0, 0, stride() - 40, 500);
    track.getBoundingClientRect = () => new DOMRect(-shift(), 0, stride() * 3, 500);
    blocks.forEach((el, i) => {
      el.getBoundingClientRect = () => new DOMRect(i * stride() - shift(), 0, stride() - 40, 80);
      el.getClientRects = () => [el.getBoundingClientRect()] as unknown as DOMRectList;
    });
    view.component.turnPage(1);
    let advance!: () => void;
    const backend: TtsBackend = {
      supported: true, getVoices: () => [], pause: vi.fn(), resume: vi.fn(), stop: vi.fn(),
      speak: (_text, _rate, _voice, done) => { advance = done; },
    };
    const ctrl = createTtsController(vi.fn(), {
      preferAndroidNative: android, backend: android ? undefined : backend,
      follow: view.component.followSpeech,
    });
    try {
      expect(ctrl.start(article)).toBe(true);
      expect(ctrl.getState().currentIndex).toBe(1);
      if (android) {
        await waitFor(() => expect(command).toHaveBeenCalled());
        const { sessionId, index } = command.mock.calls[0][0];
        expect(index).toBe(1);
        receive({ sessionId, type: 'playing', index: 1, sleep: 0 });
        advance = () => receive({ sessionId, type: 'playing', index: 2, sleep: 0 });
      }
      expect(article.querySelector('.reed-tts-speaking')).toBe(blocks[1]);
      expect(view.component.getMobilePages()!.page).toBe(2);
      advance();
      expect(article.querySelector('.reed-tts-speaking')).toBe(blocks[2]);
      expect(article.querySelector('details')!.open).toBe(true);
      expect(view.component.getMobilePages()!.page).toBe(3);
      expect(nativeScroll).not.toHaveBeenCalled();
      await waitFor(() => expect(save).toHaveBeenLastCalledWith('/speech.epub', expect.objectContaining({
        scrollRatio: 1, locator: expect.objectContaining({ exact: '第三段' }),
      })));
    } finally {
      ctrl.destroy();
      view.unmount();
    }
  });

  it('preserves a desktop speech backend exception and removes the highlight', () => {
    const onError = vi.fn();
    const ctrl = createTtsController(vi.fn(), { onError, backend: {
      supported: true, getVoices: () => [], pause: vi.fn(), resume: vi.fn(), stop: vi.fn(),
      speak: () => { throw new Error('测试引擎不可用'); },
    } });
    const article = document.createElement('article');
    article.innerHTML = '<p>样文</p>';
    ctrl.start(article);
    expect(onError).toHaveBeenCalledWith(expect.stringContaining('测试引擎不可用'));
    expect(ctrl.getState().speaking).toBe(false);
    expect(article.querySelector('.reed-tts-speaking')).toBeNull();
    ctrl.destroy();
  });
});
