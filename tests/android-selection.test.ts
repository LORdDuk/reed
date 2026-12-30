import { fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { patchMainActivity } from '../scripts/sync-android-project.mjs';
import MarkdownView from '../src/lib/components/MarkdownView.svelte';
import AndroidSelectionBar from '../src/lib/components/AndroidSelectionBar.svelte';
import { copyTextToClipboard } from '../src/lib/clipboard';
import { androidSelectionToolbar } from '../src/lib/androidBridge';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }));
vi.mock('../src/lib/clipboard', () => ({ copyTextToClipboard: vi.fn(async () => true) }));

describe('Android floating ActionMode integration', () => {
  it('upgrades an existing volume hook without duplicating callbacks or replacing activity setup', () => {
    const source = `package io.github.lordduk.reed
import android.view.KeyEvent
import io.github.lordduk.reed.android.ReedAndroidPlugin
class MainActivity : TauriActivity() {
  override fun onCreate(state: Bundle?) { super.onCreate(state) }
  // REED_VOLUME_HOOK_START
  override fun dispatchKeyEvent(event: KeyEvent): Boolean = super.dispatchKeyEvent(event)
  // REED_VOLUME_HOOK_END
}`;
    const once = patchMainActivity(source);
    expect(patchMainActivity(once)).toBe(once);
    for (const name of ['onActionModeStarted', 'onActionModeFinished', 'dispatchKeyEvent', 'onWebViewCreate']) {
      expect(once.split('override fun ' + name)).toHaveLength(2);
      expect(once).toContain('super.' + name + '(');
    }
    expect(once.match(/mode: ActionMode\?\) \{\s+if \(mode == null\) return/g)).toHaveLength(2);
    expect(once).toContain('ReedAndroidPlugin.onReaderWebViewCreated(this, webView)');
    expect(once).toContain('ReedAndroidPlugin.onSelectionModeStarted(this, mode)');
    expect(once).toContain('ReedAndroidPlugin.onSelectionModeFinished(this, mode)');
    expect(once).toContain('class MainActivity : ReedIntentActivity()');
    expect(once).toContain('super.onCreate(state)');
    expect(once).toContain('ReedAndroidPlugin.handleKeyEvent(this, event)');
  });

  it('fails the build if the generated activity no longer accepts the hooks', () => {
    expect(() => patchMainActivity('class OtherActivity : TauriActivity()')).toThrow(/lifecycle/);
    expect(() => patchMainActivity('class MainActivity : TauriActivity() {')).toThrow(/lifecycle/);
    expect(() => patchMainActivity('class MainActivity : OtherActivity()')).toThrow(/lifecycle/);
  });

  it('serializes claim, release and the next document without sending selected text', async () => {
    let complete!: (value: boolean) => void;
    vi.mocked(invoke).mockImplementationOnce(() => new Promise(resolve => { complete = resolve; }));
    const calls = [androidSelectionToolbar(true), androidSelectionToolbar(false), androidSelectionToolbar(true)];
    await Promise.resolve();
    expect(invoke).toHaveBeenCalledOnce();
    complete(true);
    await Promise.all(calls);
    expect(vi.mocked(invoke).mock.calls).toEqual([true, false, true].map(visible => [
      'android_set_selection_toolbar', { visible },
    ]));
  });
});

describe('reader context menus', () => {
  it('lets Android handle long-press on text, preserves links and images, and keeps desktop behavior', async () => {
    const onReaderContextMenu = vi.fn();
    const { container, rerender } = render(MarkdownView, { props: {
      document: {
        path: 'test.md', fileName: 'test.md', title: '选区', format: 'markdown',
        dialect: { id: 'markdown', name: 'Markdown', rawHtmlPolicy: 'sanitized', extensions: ['md'] },
        html: '<p>正文</p><a href="https://example.org">链接</a><img alt="图片">',
        toc: [], stats: { lines: 1, words: 2, chars: 4 },
      },
      initialPosition: null, theme: 'light', mobileMode: true, androidSelection: true,
      onReaderContextMenu, onCreateAnnotation: vi.fn(), onOpenExternalUrl: vi.fn(),
      onPositionChange: vi.fn(), onProgressChange: vi.fn(), onActiveHeadingChange: vi.fn(),
      onOpenFile: vi.fn(), onOpenFolder: vi.fn(),
    } });
    const menu = (selector: string) => {
      const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
      container.querySelector('article.md-prose ' + selector)!.dispatchEvent(event);
      return event.defaultPrevented;
    };
    expect(menu('p')).toBe(false);
    // Long press can select a title even when WebView reports the surrounding margin.
    const margin = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
    container.querySelector('article.md-prose')!.parentElement!.dispatchEvent(margin);
    expect(margin.defaultPrevented).toBe(false);
    expect(onReaderContextMenu).not.toHaveBeenCalled();
    expect(menu('a')).toBe(true);
    expect(menu('img')).toBe(true);
    expect(onReaderContextMenu).toHaveBeenCalledTimes(2);
    await rerender({ androidSelection: false });
    expect(menu('p')).toBe(true);
    expect(onReaderContextMenu).toHaveBeenCalledTimes(3);
  });
});

describe('Reed selection toolbar', () => {
  const anchor = { exact: 'hello', prefix: '', suffix: '', sourceLine: 2 };
  let fixture: HTMLElement;
  let rect: DOMRect;
  const selectionChanged = () => document.dispatchEvent(new Event('selectionchange'));
  const settle = () => vi.advanceTimersByTimeAsync(100);
  function select(selector = '.md-prose', length = 5) {
    const node = fixture.querySelector(selector)!.firstChild!;
    const range = document.createRange();
    range.setStart(node, 0);
    range.setEnd(node, length);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    vi.spyOn(selection.getRangeAt(0), 'getBoundingClientRect').mockReturnValue(rect);
    selectionChanged();
  }
  function mount(pdf = false) {
    const props = {
      pdf,
      readAnchor: vi.fn(() => anchor),
      onExcerpt: vi.fn(async () => true),
      onHighlight: vi.fn(), onLookup: vi.fn(), onNote: vi.fn(), onNotice: vi.fn(),
    };
    const result = render(AndroidSelectionBar, { props });
    return { ...result, ...props };
  }

  beforeEach(() => {
    vi.useFakeTimers();
    vi.mocked(invoke).mockResolvedValue(true);
    rect = new DOMRect(11, 150, 49, 18);
    fixture = document.body.appendChild(document.createElement('div'));
    fixture.innerHTML = `<div class="reader-scroll"><article class="md-prose">hello ${'a'.repeat(90)}</article></div>
      <div class="pdf-scroll"><div class="textLayer">hello PDF</div></div>
      <div contenteditable="true">hello editor</div><input value="hello"><p>hello outside</p>`;
  });
  afterEach(async () => {
    window.getSelection()?.removeAllRanges();
    selectionChanged();
    fixture.remove();
    await vi.advanceTimersByTimeAsync(0);
    vi.useRealTimers();
  });

  it('keeps the selected PDF page and quote after the native selection is cleared', async () => {
    const { onExcerpt } = mount(true);
    fixture.innerHTML = '<article class="pdf-reflow" data-page="2">hello PDF</article>';
    select('.pdf-reflow');
    await settle();
    await fireEvent.click(screen.getByText('摘录'));
    expect(window.getSelection()?.isCollapsed).toBe(true);
    await fireEvent.input(screen.getByLabelText('摘录笔记'), { target: { value: ' 留作参考 ' } });
    await fireEvent.click(screen.getByText('保存摘录'));
    expect(onExcerpt).toHaveBeenCalledWith(anchor, '留作参考');
  });

  it('waits for native acknowledgement and never revives a cleared selection', async () => {
    let complete!: (value: boolean) => void;
    vi.mocked(invoke).mockImplementationOnce(() => new Promise(resolve => { complete = resolve; }));
    mount();
    select();
    await settle();
    expect(screen.queryByRole('toolbar')).toBeNull();
    window.getSelection()?.removeAllRanges();
    selectionChanged();
    complete(true);
    await settle();
    expect(screen.queryByRole('toolbar')).toBeNull();
    expect(invoke).toHaveBeenLastCalledWith('android_set_selection_toolbar', { visible: false });
  });

  it('uses the final handle position, renews hiding only while visible and restores the stock menu', async () => {
    const { readAnchor } = mount();
    select('.md-prose', 2);
    select();
    await settle();
    expect(readAnchor).toHaveBeenCalledOnce();
    expect(screen.getByRole('toolbar')).toBeTruthy();
    await vi.advanceTimersByTimeAsync(1300);
    expect(invoke).toHaveBeenCalledTimes(2);
    await fireEvent.click(screen.getByLabelText('显示系统选区菜单'));
    selectionChanged();
    await vi.advanceTimersByTimeAsync(3500);
    expect(invoke).toHaveBeenCalledTimes(3);
    expect(invoke).toHaveBeenLastCalledWith('android_set_selection_toolbar', { visible: false });
    expect(screen.queryByRole('toolbar')).toBeNull();
    expect(window.getSelection()?.toString()).toBe('hello');
  });

  it('keeps native editor, non-reader and invalid selections untouched', async () => {
    const { readAnchor } = mount();
    select('[contenteditable]');
    await settle();
    select('p');
    await settle();
    select();
    fixture.querySelector('input')!.focus();
    await settle();
    expect(readAnchor).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalled();
  });

  it('falls back to Android if the plugin rejects the request', async () => {
    vi.mocked(invoke).mockRejectedValueOnce(new Error('editor'));
    mount();
    select();
    await settle();
    expect(screen.queryByRole('toolbar')).toBeNull();
    expect(window.getSelection()?.toString()).toBe('hello');
  });

  it('supports short lookup, four highlighter colors and notes without losing the anchor', async () => {
    const { onLookup, onHighlight, onNote } = mount();
    select();
    await settle();
    expect(screen.getAllByLabelText(/^高亮为/)).toHaveLength(4);
    await fireEvent.click(screen.getByText('查词'));
    expect(onLookup).toHaveBeenCalledWith('hello', rect, anchor);
    expect(window.getSelection()?.isCollapsed).toBe(true);
    select();
    await settle();
    await fireEvent.click(screen.getByLabelText('高亮为苔绿'));
    expect(onHighlight).toHaveBeenCalledWith(anchor, 'green');
    select();
    await settle();
    await fireEvent.click(screen.getByText('批注'));
    expect(onNote).toHaveBeenCalledWith(anchor, rect);
    expect(screen.queryByRole('toolbar')).toBeNull();
  });

  it('keeps the excerpt and copy targets stable when ActionMode becomes available late', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(false);
    mount(true);
    select('.textLayer');
    await settle();
    const bar = screen.getByRole('toolbar');
    const excerpt = screen.getByRole('button', { name: '摘录' });
    const copy = screen.getByRole('button', { name: '复制' });
    expect(bar.classList.contains('reserve-system-menu')).toBe(true);
    expect(screen.queryByText('更多')).toBeNull();

    await vi.advanceTimersByTimeAsync(1300);
    expect(screen.getByLabelText('显示系统选区菜单')).toBeTruthy();
    expect(bar.classList.contains('reserve-system-menu')).toBe(false);
    expect(screen.getByRole('button', { name: '摘录' })).toBe(excerpt);
    expect(screen.getByRole('button', { name: '复制' })).toBe(copy);
    await fireEvent.click(excerpt);
    expect(screen.getByRole('dialog', { name: '保存 PDF 摘录' })).toBeTruthy();
    expect(copyTextToClipboard).not.toHaveBeenCalled();
  });

  it('supports PDF text layer copy without offering a body note or duplicate menu', async () => {
    const { onNotice } = mount(true);
    select('.textLayer');
    await settle();
    expect(screen.queryByText('批注')).toBeNull();
    await fireEvent.click(screen.getByText('复制'));
    expect(copyTextToClipboard).toHaveBeenCalledWith('hello');
    expect(onNotice).toHaveBeenCalledWith('已复制选中文本');
    expect(screen.queryByRole('toolbar')).toBeNull();
  });

  it('omits lookup for long text and handles Back before navigating away', async () => {
    const { component } = mount();
    select('.md-prose', 85);
    await settle();
    expect(screen.queryByText('查词')).toBeNull();
    expect(component.dismiss()).toBe(true);
    await settle();
    expect(component.dismiss()).toBe(false);
    expect(screen.queryByRole('toolbar')).toBeNull();
  });

  it('releases on backgrounding or unmount, and handles a late native menu on resume', async () => {
    const { unmount } = mount();
    vi.mocked(invoke).mockResolvedValueOnce(false);
    select();
    await settle();
    expect(screen.getByRole('toolbar')).toBeTruthy();
    expect(screen.queryByText('更多')).toBeNull();
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    document.dispatchEvent(new Event('visibilitychange'));
    await settle();
    expect(screen.queryByRole('toolbar')).toBeNull();
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event('visibilitychange'));
    await settle();
    expect(screen.getByText('更多')).toBeTruthy();
    unmount();
    await vi.advanceTimersByTimeAsync(3000);
    expect(invoke).toHaveBeenLastCalledWith('android_set_selection_toolbar', { visible: false });
    expect(invoke).toHaveBeenCalledTimes(4);
  });
});
