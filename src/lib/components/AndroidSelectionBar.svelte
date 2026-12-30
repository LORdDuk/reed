<script lang="ts">
  import { onMount } from 'svelte';
  import { androidSelectionToolbar } from '../androidBridge';
  import { HIGHLIGHT_COLORS } from '../annotations';
  import { copyTextToClipboard } from '../clipboard';
  import { hasNativeDialog } from '../modal';
  import type { AnnotationAnchor, HighlightColor } from '../types';

  interface Props {
    pdf: boolean;
    readAnchor: () => AnnotationAnchor | null;
    onHighlight: (anchor: AnnotationAnchor, color: HighlightColor) => void;
    onLookup: (term: string, rect: DOMRect, anchor: AnnotationAnchor) => void;
    onNote: (anchor: AnnotationAnchor, rect: DOMRect) => void;
    onExcerpt?: (anchor: AnnotationAnchor, note: string) => Promise<boolean>;
    onNotice: (message: string) => void;
  }

  let { pdf, readAnchor, onHighlight, onLookup, onNote, onNotice, onExcerpt }: Props = $props();
  interface Snapshot {
    range: Range;
    anchor: AnnotationAnchor;
    text: string;
    rect: DOMRect;
    nativeMenu: boolean;
  }

  let excerpt = $state.raw<AnnotationAnchor | null>(null);
  let dialog = $state<HTMLDialogElement>();
  let note = $state('');
  let saving = $state(false);

  export function isExcerptOpen() {
    return excerpt !== null;
  }

  async function saveExcerpt() {
    if (!excerpt || !onExcerpt || saving) return;
    saving = true;
    try {
      if (await onExcerpt(excerpt, note.trim())) dialog?.close();
      else onNotice('摘录保存失败，请重试');
    } finally {
      saving = false;
    }
  }

  let current = $state.raw<Snapshot | null>(null);
  let bar = $state<HTMLElement>();
  let revision = 0;
  let pending: ReturnType<typeof setTimeout> | undefined;
  let renewal: ReturnType<typeof setTimeout> | undefined;
  let claimed = false;
  let useSystem = false;

  const editor = 'input, textarea, select, [contenteditable]:not([contenteditable="false"]), [role="textbox"]';

  function readerRange(): Range | null {
    if (excerpt || document.hidden || document.activeElement?.closest(editor)) return null;
    const selection = window.getSelection();
    if (!selection || selection.isCollapsed || selection.rangeCount !== 1) return null;
    const range = selection.getRangeAt(0);
    const container = (node: Node) => node instanceof Element ? node : node.parentElement;
    const start = container(range.startContainer);
    const end = container(range.endContainer);
    if (!start || !end || start.closest(editor) || end.closest(editor)) return null;
    const selector = pdf ? '.pdf-scroll .textLayer, .pdf-reflow[data-page]' : '.reader-scroll article.md-prose';
    const root = start.closest(selector);
    return root && root.isConnected && root === end.closest(selector) ? range : null;
  }

  function reset() {
    revision++;
    clearTimeout(pending);
    clearTimeout(renewal);
    pending = undefined;
    current = null;
    if (claimed) {
      claimed = false;
      void androidSelectionToolbar(false);
    }
  }

  export function dismiss(): boolean {
    if (dialog?.open) {
      if (!saving) dialog?.close();
      return true;
    }
    if (!current && !claimed && !pending) return false;
    const range = readerRange();
    reset();
    if (range) window.getSelection()?.removeAllRanges();
    return true;
  }

  async function present(snapshot: Snapshot, token: number) {
    claimed = true;
    const hidden = await androidSelectionToolbar(true);
    if (token !== revision) return;
    if (hidden === null || readerRange() !== snapshot.range) {
      reset();
      return;
    }
    if (!current || current.nativeMenu !== hidden) current = { ...snapshot, nativeMenu: hidden };
    // ActionMode.hide is time-limited. Renew only for this live, visible selection.
    renewal = setTimeout(() => {
      if (revision !== token) return;
      if (readerRange() !== snapshot.range) reset();
      else void present(snapshot, token);
    }, 1200);
  }

  function changed() {
    const range = readerRange();
    if (!range) {
      useSystem = false;
      reset();
      return;
    }
    if (useSystem) return;
    clearTimeout(pending);
    clearTimeout(renewal);
    current = null;
    const token = ++revision;
    // Wait for selection handles to settle before indexing the article.
    pending = setTimeout(() => {
      pending = undefined;
      if (token !== revision || readerRange() !== range) return reset();
      const text = window.getSelection()?.toString() ?? '';
      const rect = range.getBoundingClientRect();
      if (!text.trim() || (!rect.width && !rect.height)) return reset();
      const anchor = readAnchor();
      if (!anchor) return reset();
      void present({ text, rect, anchor, range, nativeMenu: false }, token);
    }, 70);
  }

  function take(): Snapshot | null {
    const snapshot = current;
    const valid = snapshot && readerRange() === snapshot.range;
    dismiss();
    return valid ? snapshot : null;
  }

  function highlight(color: HighlightColor) {
    const selected = take();
    if (selected) onHighlight(selected.anchor, color);
  }

  async function copy() {
    const selected = take();
    if (!selected) return;
    const ok = await copyTextToClipboard(selected.text);
    onNotice(ok ? '已复制选中文本' : '复制失败');
  }

  onMount(() => {
    function onFocus(event: FocusEvent) {
      if (event.target instanceof Element && event.target.closest(editor)) reset();
    }
    function onOutside(event: Event) {
      if (event.target instanceof Node && bar?.contains(event.target)) return;
      if (current || claimed || pending) reset();
    }
    function onScroll(event: Event) {
      if ((current || claimed) && event.target instanceof Element &&
          event.target.matches('.reader-scroll, .pdf-scroll, .pdf-reflow')) changed();
    }
    function onKey(event: KeyboardEvent) {
      if (hasNativeDialog() && (!dialog?.open || (event.target instanceof Element && !dialog.contains(event.target)))) return;
      if (event.key === 'Escape' && dismiss()) {
        event.preventDefault();
        event.stopImmediatePropagation();
      }
    }
    document.addEventListener('selectionchange', changed);
    document.addEventListener('visibilitychange', changed);
    document.addEventListener('focusin', onFocus);
    document.addEventListener('pointerdown', onOutside, true);
    document.addEventListener('scroll', onScroll, true);
    document.addEventListener('keydown', onKey, true);
    window.addEventListener('resize', changed);
    return () => {
      document.removeEventListener('selectionchange', changed);
      document.removeEventListener('visibilitychange', changed);
      document.removeEventListener('focusin', onFocus);
      document.removeEventListener('pointerdown', onOutside, true);
      document.removeEventListener('scroll', onScroll, true);
      document.removeEventListener('keydown', onKey, true);
      window.removeEventListener('resize', changed);
      reset();
    };
  });
</script>

{#if current}
  {@const term = current.text.trim()}
  {@const top = current.rect.top > 86 ? current.rect.top - 72 : current.rect.bottom + 34}
  <div
    bind:this={bar}
    class="reader-selection"
    class:reserve-system-menu={!current.nativeMenu}
    style:--selection-top={`${top}px`}
    role="toolbar"
    tabindex="-1"
    onpointerdown={(event) => event.preventDefault()}
    aria-label="选中文本操作"
    onmousedown={(event) => event.preventDefault()}
  >
    {#each HIGHLIGHT_COLORS as color (color.id)}
      <button type="button" aria-label={`高亮为${color.label}`} onclick={() => highlight(color.id)}>
        <span class="dot" style:background={`var(--ann-${color.id}-dot)`}></span>
      </button>
    {/each}
    <span class="divider" aria-hidden="true"></span>
    {#if term.length <= 80}
      <button type="button" onclick={() => {
        const selected = take();
        if (selected) onLookup(selected.text.trim(), selected.rect, selected.anchor);
      }}>查词</button>
    {/if}
    {#if pdf && onExcerpt}
      <button type="button" onclick={() => {
        const selected = take();
        if (!selected) return;
        excerpt = selected.anchor;
        note = '';
        dialog?.showModal();
      }}>摘录</button>
    {:else if !pdf}
      <button type="button" onclick={() => {
        const selected = take();
        if (selected) onNote(selected.anchor, selected.rect);
      }}>批注</button>
    {/if}
    <button type="button" onclick={copy}>复制</button>
    {#if current.nativeMenu}
      <button type="button" class="system-menu" aria-label="显示系统选区菜单" onclick={() => {
        useSystem = true;
        reset();
      }}>更多</button>
    {/if}
  </div>
{/if}

{#if pdf && onExcerpt}
  <dialog bind:this={dialog} aria-label="保存 PDF 摘录" oncancel={e => { if (saving) e.preventDefault(); }}
    onclose={() => { excerpt = null; note = ''; }}>
    {#if excerpt}
      <strong>摘录 · 第 {excerpt.sourceLine} 页</strong>
      <blockquote>{excerpt.exact}</blockquote>
      <textarea bind:value={note} rows="3" maxlength="4000" placeholder="写下想法（可选）" aria-label="摘录笔记"></textarea>
      <footer>
        <button disabled={saving} onclick={() => dialog?.close()}>取消</button>
        <button disabled={saving} onclick={saveExcerpt}>保存摘录</button>
      </footer>
    {/if}
  </dialog>
{/if}

<style>
  dialog {
    width: min(90vw, 420px); box-sizing: border-box; margin: auto; border-radius: 16px;
    background: var(--bg-paper); color: var(--text-primary); border: 1px solid var(--border-subtle);
  }
  dialog::backdrop { background: rgb(0 0 0 / .35); }
  blockquote { margin: 12px 0; max-height: 25dvh; overflow: auto; overflow-wrap: anywhere; }
  textarea { width: 100%; box-sizing: border-box; padding: 10px; font-size: 16px; background: transparent; color: inherit; }
  footer { display: flex; justify-content: flex-end; gap: 16px; }
  footer button:last-child { color: var(--text-accent); }
  .reader-selection {
    position: fixed;
    z-index: 118;
    top: clamp(8px, var(--selection-top), calc(100vh - 58px));
    top: clamp(calc(env(safe-area-inset-top, 0px) + 8px), var(--selection-top),
      calc(100dvh - env(safe-area-inset-bottom, 0px) - 58px));
    --system-menu-width: 40px;
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    width: max-content;
    max-width: calc(100vw - 16px);
    box-sizing: border-box;
    overflow-x: auto;
    padding: 2px 5px;
    border: 1px solid var(--border-subtle);
    border-radius: 24px;
    background: var(--bg-paper);
    box-shadow: var(--shadow-popover);
    user-select: none;
  }
  button {
    display: grid;
    place-items: center;
    min-width: 34px;
    height: 42px;
    padding: 0 6px;
    color: var(--text-primary);
    white-space: nowrap;
    font-size: 13px;
    border-radius: 20px;
    background: transparent;
    border: 0;
  }
  /* ActionMode may arrive on a later renewal. Anchor the first action at its
     final position, even when the full toolbar would fill a narrow screen. */
  .reader-selection.reserve-system-menu {
    transform: translateX(max(8px - 50vw, -50% - var(--system-menu-width) / 2));
  }
  .reader-selection button, .reader-selection .divider { flex: none; }
  .reader-selection .system-menu { box-sizing: border-box; width: var(--system-menu-width); }
  button:active { background: var(--bg-hover); }
  .dot { width: 20px; height: 20px; border-radius: 50%; }
  .divider { height: 18px; width: 1px; background: var(--border-subtle); }
</style>
