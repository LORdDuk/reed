import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render } from '@testing-library/svelte';
import TtsFloatingBar from '../src/lib/components/TtsFloatingBar.svelte';
import {
  androidTtsCommand, listenAndroidTtsEvent, type AndroidTtsEvent,
} from '../src/lib/androidBridge';
import { createTtsController, type TtsController } from '../src/lib/tts';

vi.mock('../src/lib/androidBridge', () => ({
  androidTtsCommand: vi.fn(),
  androidTtsGetVoices: vi.fn(async () => []),
  listenAndroidTtsEvent: vi.fn(),
}));

describe('Android chapter playback', () => {
  const command = vi.mocked(androidTtsCommand);
  const listen = vi.mocked(listenAndroidTtsEvent);
  const release = vi.fn();
  const error = vi.fn();
  let receive: (event: AndroidTtsEvent) => void;
  let controller: TtsController;
  let article: HTMLElement;
  const flush = () => new Promise(resolve => setTimeout(resolve, 0));

  beforeEach(() => {
    listen.mockImplementation(async cb => {
      receive = cb;
      return release;
    });
    command.mockResolvedValue(undefined);
    controller = createTtsController(vi.fn(), { preferAndroidNative: true, onError: error });
    article = document.createElement('article');
    article.innerHTML = '<h1>甲</h1><p>第一段</p><pre><p>代码</p></pre><h2>乙</h2><p>第二段</p>';
    document.body.appendChild(article);
  });

  afterEach(() => {
    controller.destroy();
    article.remove();
  });

  it('hands off a whole chapter once and follows lock-screen events without re-speaking', async () => {
    controller.start(article, 1, '书名');
    await flush();
    const start = command.mock.calls[0][0];
    expect(start).toMatchObject({
      action: 'start', title: '书名', index: 1,
      blocks: ['甲', '第一段', '乙', '第二段'], boundaries: [0, 2],
    });
    const sessionId = start.sessionId;
    receive({ sessionId, type: 'paused', index: 2, sleep: 15 });
    expect(controller.getState()).toMatchObject({ speaking: true, paused: true, currentIndex: 2, sleep: 15 });
    expect(article.querySelector('.reed-tts-speaking')?.textContent).toBe('乙');
    controller.resume();
    controller.step(-1);
    controller.step(1);
    controller.pause();
    controller.setSleep?.(-1);
    controller.setRate(1.5);
    controller.setVoice('local');
    document.dispatchEvent(new Event('visibilitychange'));
    await flush();
    expect(command.mock.calls.map(([c]) => c.action)).toEqual([
      'start', 'play', 'previous', 'next', 'pause', 'timer', 'settings', 'settings', 'sync',
    ]);
    expect(command).toHaveBeenCalledWith({ sessionId, action: 'timer', sleep: -1 });
    expect(command).toHaveBeenCalledWith({ sessionId, action: 'settings', rate: 1.5, voiceId: 'local' });
    receive({ sessionId, type: 'done', index: 3, sleep: -1 });
    expect(controller.getState()).toMatchObject({ speaking: false, sleep: 0 });
    expect(article.querySelector('.reed-tts-speaking')).toBeNull();
  });

  it('orders stop before switching and discards late events from both stopped sessions', async () => {
    controller.start(article);
    await flush();
    const oldId = command.mock.calls[0][0].sessionId;
    controller.start(article, 0, '书二', true);
    await flush();
    const [, stop, start] = command.mock.calls.map(([c]) => c);
    expect(stop).toEqual({ sessionId: oldId, action: 'stop' });
    expect(start.sessionId).not.toBe(oldId);
    expect(start.boundaries).toEqual([]);
    receive({ sessionId: oldId, type: 'playing', index: 3, sleep: 30 });
    receive({ sessionId: oldId, type: 'error', index: 3, sleep: 30 });
    expect(controller.getState()).toMatchObject({ speaking: true, currentIndex: 0, sleep: 0 });
    expect(error).not.toHaveBeenCalled();
    controller.stop();
    receive({ sessionId: start.sessionId, type: 'playing', index: 1, sleep: 60 });
    expect(controller.getState().speaking).toBe(false);
    expect(article.querySelector('.reed-tts-speaking')).toBeNull();
    await flush();
    expect(command).toHaveBeenLastCalledWith({ sessionId: start.sessionId, action: 'stop' });
  });

  it('cancels a pending start on destruction and releases a late registration', async () => {
    let resolve!: (unsubscribe: () => void) => void;
    listen.mockImplementationOnce(() => new Promise(done => { resolve = done; }));
    controller.start(article);
    await flush();
    controller.destroy();
    resolve(release);
    await flush();
    expect(release).toHaveBeenCalledTimes(1);
    expect(command.mock.calls.map(([c]) => c.action)).toEqual(['stop']);
  });

  it.each(['done', 'stopped'] as const)('restores the last paragraph after screen-off %s', async type => {
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    const scroll = vi.spyOn(article.lastElementChild!, 'scrollIntoView');
    controller.start(article, 0);
    await flush();
    const { sessionId } = command.mock.calls[0][0];
    receive({ sessionId, type, index: 3, sleep: 15 });
    expect(scroll).not.toHaveBeenCalled();
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event('visibilitychange'));
    document.dispatchEvent(new Event('visibilitychange'));
    expect(scroll).toHaveBeenCalledOnce();
    expect(controller.getState().speaking).toBe(false);
  });

  it.each(['done', 'stopped'] as const)('drops a pending %s if the book is closed while hidden', async type => {
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    const scroll = vi.spyOn(article.lastElementChild!, 'scrollIntoView');
    controller.start(article, 0);
    await flush();
    const { sessionId } = command.mock.calls[0][0];
    receive({ sessionId, type, index: 3, sleep: 15 });
    controller.stop();
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event('visibilitychange'));
    expect(scroll).not.toHaveBeenCalled();
    await flush();
  });

  it('follows a delayed external stop but ignores an empty sync or a previous session', async () => {
    const first = vi.spyOn(article.firstElementChild!, 'scrollIntoView');
    const last = vi.spyOn(article.lastElementChild!, 'scrollIntoView');
    controller.start(article, 1);
    await flush();
    const { sessionId } = command.mock.calls[0][0];
    receive({ sessionId, type: 'stopped', index: -1, sleep: 0 });
    expect(first).not.toHaveBeenCalled();
    expect(controller.getState().speaking).toBe(false);
    controller.start(article, 1);
    await flush();
    receive({ sessionId, type: 'stopped', index: 3, sleep: 0 });
    expect(last).not.toHaveBeenCalled();
    expect(controller.getState().speaking).toBe(true);
    receive({ sessionId: command.mock.calls[1][0].sessionId, type: 'stopped', index: 3, sleep: 0 });
    expect(last).toHaveBeenCalledOnce();
    expect(controller.getState().speaking).toBe(false);
  });

  it('does not pull a manually scrolled reader back to a previously followed paused paragraph', async () => {
    const scroll = vi.spyOn(article.lastElementChild!, 'scrollIntoView');
    controller.start(article, 1);
    await flush();
    const { sessionId } = command.mock.calls[0][0];
    receive({ sessionId, type: 'paused', index: 3, sleep: 0 });
    expect(scroll).toHaveBeenCalledOnce();
    article.scrollTop = 100;
    receive({ sessionId, type: 'stopped', index: 3, sleep: 0 });
    expect(scroll).toHaveBeenCalledOnce();
    expect(controller.getState().speaking).toBe(false);
  });

  it('reattaches a paused service from a recreated shelf without starting another queue', async () => {
    controller.reattach?.();
    await flush();
    const { sessionId: attachId } = command.mock.calls[0][0];
    expect(command).toHaveBeenCalledWith({ action: 'attach', sessionId: attachId });
    const snapshot: AndroidTtsEvent = {
      sessionId: 'existing', attachId, type: 'paused', index: 21, totalBlocks: 36,
      rate: 1.25, voiceId: 'local', sleep: 30, title: '上一册',
    };
    receive(snapshot);
    expect(controller.getState()).toMatchObject({
      speaking: true, paused: true, currentIndex: 21, totalBlocks: 36,
      rate: 1.25, voiceURI: 'local', sleep: 30, backgroundTitle: '上一册',
    });
    const bar = render(TtsFloatingBar, { props: {
      state: controller.getState(), mobileMode: true,
      voices: ['local', 'other'].map(name => ({ voiceURI: name, name, lang: 'zh', default: name === 'local' })),
      onPauseResume: () => controller.resume(), onStop: () => controller.stop(),
      onStep: vi.fn(), onChangeSleep: vi.fn(), onChangeRate: vi.fn(), onChangeVoice: vi.fn(),
    } });
    const toolbar = bar.getByRole('toolbar', { name: '离线听书控制栏' });
    expect(toolbar.textContent).toContain('上一册');
    expect(toolbar.textContent).toContain('第 22 / 36 段');
    expect(toolbar.querySelectorAll('.tts-options select')).toHaveLength(3);
    expect(bar.getByDisplayValue('30 分钟')).toBeTruthy();
    await fireEvent.click(bar.getByRole('button', { name: '继续朗读' }));
    receive({ sessionId: 'existing', type: 'playing', index: 22, sleep: 30 });
    await flush();
    expect(controller.getState()).toMatchObject({ paused: false, currentIndex: 22 });
    expect(command).toHaveBeenLastCalledWith({ action: 'play', sessionId: 'existing' });
    controller.destroy(true);
    await flush();
    expect(release).toHaveBeenCalledOnce();
    expect(command.mock.calls.map(([c]) => c.action)).toEqual(['attach', 'play']);
  });

  it('stops the old native session if a book opens before shelf reattachment completes', async () => {
    controller.reattach?.();
    controller.reattach?.();
    controller.stop();
    await flush();
    const { sessionId: attachId } = command.mock.calls[0][0];
    const snapshot: AndroidTtsEvent = {
      sessionId: 'old', attachId, type: 'playing', index: 1, totalBlocks: 40, sleep: 0,
    };
    receive(snapshot);
    receive(snapshot);
    await flush();
    expect(command.mock.calls.map(([c]) => c.action)).toEqual(['attach', 'stop']);
    expect(command).toHaveBeenLastCalledWith({ action: 'stop', sessionId: 'old' });
    expect(controller.getState().speaking).toBe(false);
  });

  it('does not let a late attachment or old focus event take over a new book', async () => {
    controller.reattach?.();
    await flush();
    const { sessionId: attachId } = command.mock.calls[0][0];
    controller.start(article, 1, '新书');
    await flush();
    const { sessionId } = command.mock.calls[1][0];
    receive({ sessionId: 'old', attachId, type: 'paused', index: 22, totalBlocks: 36, sleep: -1 });
    receive({ sessionId: 'old', type: 'playing', index: 23, sleep: -1 });
    expect(controller.getState()).toMatchObject({ speaking: true, paused: false, currentIndex: 1 });
    controller.stop();
    await flush();
    expect(command).toHaveBeenLastCalledWith({ action: 'stop', sessionId });
  });

  it('clears idle attachment requests and reports a rejected background start', async () => {
    controller.reattach?.();
    await flush();
    const { sessionId } = command.mock.calls[0][0];
    receive({ sessionId, attachId: sessionId, type: 'stopped', index: 0, sleep: 0 });
    document.dispatchEvent(new Event('visibilitychange'));
    command.mockRejectedValueOnce(new Error('系统限制后台启动'));
    controller.start(article);
    await flush();
    expect(command.mock.calls.map(([c]) => c.action)).toEqual(['attach', 'start', 'stop']);
    expect(controller.getState().speaking).toBe(false);
    expect(error).toHaveBeenCalledWith(expect.stringContaining('系统限制后台启动'));
  });

  it('preserves the startup error when the best-effort cleanup command also fails', async () => {
    command.mockRejectedValueOnce(new Error('本章正文过长或不可用，无法启动后台听书。'))
      .mockRejectedValueOnce(new Error('cleanup failed'));
    controller.start(article);
    await flush();
    expect(command.mock.calls.map(([c]) => c.action)).toEqual(['start', 'stop']);
    expect(controller.getState().speaking).toBe(false);
    expect(error).toHaveBeenCalledOnce();
    expect(error).toHaveBeenLastCalledWith(expect.stringContaining('本章正文过长'));
  });

  it('reports missing offline voices once and clears the controls', async () => {
    controller.start(article);
    await flush();
    const { sessionId } = command.mock.calls[0][0];
    const unavailable: AndroidTtsEvent = { sessionId, type: 'unavailable', index: 0, sleep: 0 };
    receive(unavailable);
    receive(unavailable);
    expect(controller.getState().speaking).toBe(false);
    expect(error).toHaveBeenCalledOnce();
    expect(error).toHaveBeenCalledWith(expect.stringContaining('安装语音包'));
  });

  it('does not start an unobservable session when listener setup fails', async () => {
    listen.mockRejectedValueOnce(new Error('unavailable'));
    controller.start(article);
    await flush();
    expect(command.mock.calls.map(([c]) => c.action)).toEqual(['stop']);
    expect(controller.getState().speaking).toBe(false);
    expect(error).toHaveBeenCalledTimes(1);
  });

  it('stops instead of scrolling recycled content after the article is replaced', async () => {
    controller.start(article);
    await flush();
    const { sessionId } = command.mock.calls[0][0];
    article.innerHTML = '<p>另一本书</p>';
    receive({ sessionId, type: 'playing', index: 0, sleep: 0 });
    await flush();
    expect(command).toHaveBeenLastCalledWith({ sessionId, action: 'stop' });
    expect(article.querySelector('.reed-tts-speaking')).toBeNull();
  });
});
