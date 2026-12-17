<script lang="ts">
  import { tick } from 'svelte';
  import { runRenderPipeline } from '../renderPipeline';
  import type { ReadingPosition, RenderedDocument } from '../types';

  interface Props {
    document: RenderedDocument | null;
    initialPosition: ReadingPosition | null;
    focusMode?: boolean;
    busy?: boolean;
    onPositionChange: (path: string, position: ReadingPosition) => void;
    onActiveHeadingChange: (headingId: string | null) => void;
    onProgressChange: (ratio: number) => void;
    onOpenFile: () => void;
    onOpenFolder: () => void;
    onOpenRelativeFile?: (relativeHref: string) => void;
  }

  let {
    document: doc,
    initialPosition,
    focusMode = false,
    busy = false,
    onPositionChange,
    onActiveHeadingChange,
    onProgressChange,
    onOpenFile,
    onOpenFolder,
    onOpenRelativeFile,
  }: Props = $props();

  let viewportEl = $state<HTMLDivElement | null>(null);
  let articleEl = $state<HTMLElement | null>(null);
  let linkNotice = $state<string | null>(null);

  let saveTimer: ReturnType<typeof setTimeout> | null = null;
  let jumpSaveTimer: ReturnType<typeof setTimeout> | null = null;
  let noticeTimer: ReturnType<typeof setTimeout> | null = null;
  let suppressScrollUntil = 0;

  function clearPendingTimers() {
    if (saveTimer) {
      clearTimeout(saveTimer);
      saveTimer = null;
    }
    if (jumpSaveTimer) {
      clearTimeout(jumpSaveTimer);
      jumpSaveTimer = null;
    }
  }

  function resolveHeadingElement(id: string): HTMLElement | null {
    if (!articleEl) return null;
    const anchor = globalThis.document.getElementById(id);
    if (!anchor || !articleEl.contains(anchor)) return null;
    return (anchor.closest('h1, h2, h3, h4, h5, h6') as HTMLElement | null) ?? anchor;
  }

  function computeCurrentState(): {
    scrollTop: number;
    scrollRatio: number;
    activeHeadingId: string | null;
  } {
    if (!viewportEl || !doc) {
      return { scrollTop: 0, scrollRatio: 0, activeHeadingId: null };
    }

    const scrollTop = viewportEl.scrollTop;
    const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
    const scrollRatio = maxScroll > 0 ? Math.min(1, Math.max(0, scrollTop / maxScroll)) : 0;

    const viewportTop = viewportEl.getBoundingClientRect().top;
    let activeHeadingId: string | null = doc.toc[0]?.id ?? null;

    for (const item of doc.toc) {
      const headingEl = resolveHeadingElement(item.id);
      if (!headingEl) continue;
      const offsetFromTop = headingEl.getBoundingClientRect().top - viewportTop;
      if (offsetFromTop <= 48) {
        activeHeadingId = item.id;
      } else {
        break;
      }
    }

    return { scrollTop, scrollRatio, activeHeadingId };
  }

  export function captureCurrentPosition(): ReadingPosition | null {
    if (!viewportEl || !doc) return null;
    const current = computeCurrentState();
    return {
      scrollTop: current.scrollTop,
      scrollRatio: current.scrollRatio,
      activeHeadingId: current.activeHeadingId,
      updatedAt: Math.floor(Date.now() / 1000),
    };
  }

  export function jumpToHeading(id: string): void {
    const headingEl = resolveHeadingElement(id);
    if (!headingEl || !viewportEl) return;

    headingEl.scrollIntoView({ behavior: 'smooth', block: 'start' });
    onActiveHeadingChange(id);

    if (doc?.path) {
      const docPath = doc.path;
      if (jumpSaveTimer) {
        clearTimeout(jumpSaveTimer);
      }
      jumpSaveTimer = setTimeout(() => {
        jumpSaveTimer = null;
        if (doc?.path !== docPath) return;
        const snapshot = captureCurrentPosition();
        if (snapshot) {
          onProgressChange(snapshot.scrollRatio);
          onPositionChange(docPath, { ...snapshot, activeHeadingId: id });
        }
      }, 280);
    }
  }

  function restoreScrollPosition(pos: ReadingPosition | null) {
    if (!viewportEl || !doc) return;

    suppressScrollUntil = Date.now() + 180;
    const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);

    if (pos) {
      if (maxScroll > 0 && pos.scrollRatio > 0) {
        viewportEl.scrollTop = pos.scrollRatio * maxScroll;
      } else if (pos.scrollTop > 0) {
        viewportEl.scrollTop = Math.min(pos.scrollTop, maxScroll);
      } else if (pos.activeHeadingId) {
        const headingEl = resolveHeadingElement(pos.activeHeadingId);
        headingEl?.scrollIntoView({ behavior: 'auto', block: 'start' });
      } else {
        viewportEl.scrollTop = 0;
      }
    } else {
      viewportEl.scrollTop = 0;
    }

    const current = computeCurrentState();
    onProgressChange(current.scrollRatio);
    onActiveHeadingChange(pos?.activeHeadingId ?? current.activeHeadingId);
  }

  $effect(() => {
    const currentDoc = doc;
    const pos = initialPosition;

    if (!currentDoc) {
      onProgressChange(0);
      onActiveHeadingChange(null);
      return;
    }

    let cancelled = false;
    (async () => {
      await tick();
      if (cancelled || !articleEl) return;
      await runRenderPipeline(articleEl, currentDoc);
      if (cancelled) return;
      requestAnimationFrame(() => {
        if (!cancelled) {
          restoreScrollPosition(pos);
        }
      });
    })();

    return () => {
      cancelled = true;
      clearPendingTimers();
    };
  });

  function handleScroll() {
    if (!doc || !viewportEl) return;
    const current = computeCurrentState();
    onProgressChange(current.scrollRatio);
    onActiveHeadingChange(current.activeHeadingId);

    if (Date.now() < suppressScrollUntil) {
      return;
    }

    const docPath = doc.path;
    if (!docPath) return;

    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      saveTimer = null;
      if (doc?.path !== docPath) return;
      onPositionChange(docPath, {
        scrollTop: current.scrollTop,
        scrollRatio: current.scrollRatio,
        activeHeadingId: current.activeHeadingId,
        updatedAt: Math.floor(Date.now() / 1000),
      });
    }, 300);
  }

  function showNotice(text: string) {
    linkNotice = text;
    if (noticeTimer) clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => {
      linkNotice = null;
    }, 2800);
  }

  function handleArticleClick(event: MouseEvent) {
    const target = event.target as HTMLElement | null;
    const anchor = target?.closest('a') as HTMLAnchorElement | null;
    if (!anchor) return;

    const href = anchor.getAttribute('href');
    if (!href) return;

    if (href.startsWith('#')) {
      event.preventDefault();
      const id = decodeURIComponent(href.slice(1));
      jumpToHeading(id);
      return;
    }

    event.preventDefault();

    const hasScheme = /^[a-zA-Z][a-zA-Z\d+\-.]*:/.test(href);
    const pathPart = href.split('#')[0].split('?')[0];
    if (!hasScheme && /\.(md|markdown|mdown|mkd)$/i.test(pathPart)) {
      onOpenRelativeFile?.(href);
      return;
    }

    showNotice(`已拦截外部或非文档链接，保持阅读视图: ${href}`);
  }
</script>

<main class="reader-pane" class:focus-mode={focusMode} aria-busy={busy}>
  {#if linkNotice}
    <div class="link-notice" role="status">{linkNotice}</div>
  {/if}

  {#if doc}
    <div class="reader-scroll" class:is-busy={busy} bind:this={viewportEl} onscroll={handleScroll}>
      <div class="reader-container">
        <div class="doc-meta">
          <span class="meta-name" title={doc.path ?? ''}>{doc.fileName ?? doc.title}</span>
          <span class="meta-right">
            <span class="meta-dialect" title={`方言: ${doc.dialect.id}`}>
              {doc.dialect.name}
            </span>
            <span aria-hidden="true">·</span>
            <span>{doc.stats.lines} 行 · {doc.stats.words} 词</span>
          </span>
        </div>

        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
        <article class="md-prose" bind:this={articleEl} onclick={handleArticleClick}>
          {@html doc.html}
        </article>
      </div>
    </div>
  {:else}
    <div class="empty-state">
      <h2>MD Reader</h2>
      <p>打开本地 Markdown 文件或文件夹开始阅读。</p>
      <div class="empty-actions">
        <button type="button" onclick={onOpenFile}>打开文件</button>
        <button type="button" onclick={onOpenFolder}>打开文件夹</button>
      </div>
    </div>
  {/if}
</main>

<style>
  .reader-pane {
    flex: 1;
    min-width: 0;
    min-height: 0;
    position: relative;
    display: flex;
    flex-direction: column;
    background: var(--bg-app);
  }

  .reader-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 24px 28px 80px;
    transition: opacity 0.14s ease;
  }

  .reader-scroll.is-busy {
    opacity: 0.65;
  }

  .reader-container {
    max-width: var(--reader-max-width, 760px);
    margin: 0 auto;
    background: var(--bg-paper);
    border: 1px solid color-mix(in srgb, var(--border-subtle) 65%, transparent);
    border-radius: var(--radius-md);
    padding: 40px 48px 56px;
    box-shadow: var(--shadow-sm);
    transition: max-width 0.18s ease, border-color 0.18s ease, box-shadow 0.18s ease;
  }

  .reader-pane.focus-mode {
    background: var(--bg-paper);
  }

  .reader-pane.focus-mode .reader-scroll {
    padding: 36px 28px 96px;
  }

  .reader-pane.focus-mode .reader-container {
    border-color: transparent;
    box-shadow: none;
    padding: 20px 24px 56px;
  }

  .doc-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 24px;
    padding-bottom: 12px;
    border-bottom: 1px solid color-mix(in srgb, var(--border-subtle) 70%, transparent);
    font-size: 12px;
    color: var(--text-muted);
    opacity: 0.88;
  }

  .meta-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta-right {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .meta-dialect {
    font-size: 11px;
    color: var(--text-muted);
  }

  .link-notice {
    position: absolute;
    top: 12px;
    right: 20px;
    z-index: 20;
    max-width: 440px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    padding: 6px 12px;
    border-radius: 6px;
    font-size: 12px;
    background: var(--bg-elevated);
    color: var(--text-secondary);
    border: 1px solid var(--border-strong);
    box-shadow: var(--shadow-sm);
  }

  .empty-state {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    color: var(--text-secondary);
  }

  .empty-state h2 {
    margin: 0;
    color: var(--text-primary);
  }

  .empty-state p {
    margin: 0 0 6px;
    font-size: 14px;
  }

  .empty-actions {
    display: flex;
    gap: 10px;
  }

  .empty-actions button {
    padding: 8px 16px;
    border-radius: 6px;
    border: 1px solid var(--border-strong);
    background: var(--bg-panel);
    cursor: pointer;
  }

  .empty-actions button:hover {
    background: var(--bg-hover);
  }

  @media (max-width: 900px) {
    .reader-scroll {
      padding: 16px 14px 48px;
    }

    .reader-container {
      padding: 24px 20px 36px;
    }
  }
</style>
