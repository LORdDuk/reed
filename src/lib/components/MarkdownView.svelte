<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import MediaLightbox from './MediaLightbox.svelte';
  import { copyTextToClipboard } from '../clipboard';
  import { rerenderMermaidForTheme } from '../enhancers/mermaid';
  import {
    clearDocumentFind,
    collectTextRanges,
    scrollRangeIntoCenter,
    setHighlightRanges,
    wrapMatchIndex,
  } from '../findInDocument';
  import { runRenderPipeline } from '../renderPipeline';
  import { validateSafeExternalUrl } from '../urlSafety';
  import type { LightboxMedia, ReadingPosition, RenderedDocument, ThemeMode } from '../types';

  interface Props {
    document: RenderedDocument | null;
    initialPosition: ReadingPosition | null;
    pendingJumpTarget?: { id: string; token: number } | null;
    theme: ThemeMode;
    focusMode?: boolean;
    busy?: boolean;
    onPendingJumpHandled?: (token: number) => void;
    onPositionChange: (path: string, position: ReadingPosition) => void;
    onActiveHeadingChange: (headingId: string | null) => void;
    onProgressChange: (ratio: number) => void;
    onOpenFile: () => void;
    onOpenFolder: () => void;
    onOpenRelativeFile?: (relativeHref: string) => void;
    onOpenExternalUrl: (url: string) => Promise<void>;
    onSelectSection?: (sectionIndex: number, targetHeadingId?: string | null) => void;
    onRenderReady?: () => void;
    onReaderContextMenu?: (
      event: MouseEvent,
      info: {
        selectionText: string;
        linkUrl: string | null;
        imageMedia: LightboxMedia | null;
      },
    ) => void;
  }

  let {
    document: doc,
    initialPosition,
    pendingJumpTarget = null,
    theme,
    focusMode = false,
    busy = false,
    onPendingJumpHandled,
    onPositionChange,
    onActiveHeadingChange,
    onProgressChange,
    onOpenFile,
    onOpenFolder,
    onOpenRelativeFile,
    onOpenExternalUrl,
    onSelectSection,
    onRenderReady,
    onReaderContextMenu,
  }: Props = $props();

  let viewportEl = $state<HTMLDivElement | null>(null);
  let articleEl = $state<HTMLElement | null>(null);
  let linkNotice = $state<string | null>(null);
  let externalPromptUrl = $state<string | null>(null);
  let lightboxMedia = $state<LightboxMedia | null>(null);

  let saveTimer: ReturnType<typeof setTimeout> | null = null;
  let jumpSaveTimer: ReturnType<typeof setTimeout> | null = null;
  let noticeTimer: ReturnType<typeof setTimeout> | null = null;
  let externalTimer: ReturnType<typeof setTimeout> | null = null;
  let suppressScrollUntil = 0;
  let renderedForTheme: ThemeMode | null = null;
  let themeRenderToken = 0;
  let findRanges: Range[] = [];
  let activeFindIndex = -1;

  export function clearFind(): void {
    findRanges = [];
    activeFindIndex = -1;
    clearDocumentFind();
  }

  export function openImageLightbox(media: LightboxMedia): void {
    lightboxMedia = media;
  }

  export function runFind(
    query: string,
    caseSensitive: boolean,
    shouldScroll = true,
  ): { total: number; current: number } {
    if (!articleEl || !viewportEl || !query) {
      clearFind();
      return { total: 0, current: -1 };
    }
    findRanges = collectTextRanges(articleEl, query, caseSensitive);
    if (findRanges.length === 0) {
      activeFindIndex = -1;
      clearDocumentFind();
      return { total: 0, current: -1 };
    }
    activeFindIndex = 0;
    setHighlightRanges(findRanges, findRanges[0]);
    if (shouldScroll) {
      scrollRangeIntoCenter(viewportEl, findRanges[0]);
    }
    return { total: findRanges.length, current: 0 };
  }

  export function restoreScrollToCheckpoint(pos: ReadingPosition): void {
    restoreScrollPosition(pos);
  }

  export function stepFind(delta: 1 | -1): { total: number; current: number } {
    if (!viewportEl || findRanges.length === 0) {
      return { total: 0, current: -1 };
    }
    activeFindIndex = wrapMatchIndex(activeFindIndex, delta, findRanges.length);
    const activeRange = findRanges[activeFindIndex];
    setHighlightRanges(findRanges, activeRange);
    scrollRangeIntoCenter(viewportEl, activeRange);
    return { total: findRanges.length, current: activeFindIndex };
  }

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
    if (!articleEl || !id) return null;
    const escaped =
      typeof CSS !== 'undefined' && typeof CSS.escape === 'function'
        ? CSS.escape(id)
        : id.replace(/\\/g, '\\\\').replace(/"/g, '\\"');
    const anchor = articleEl.querySelector<HTMLElement>(`[id="${escaped}"]`);
    if (!anchor) return null;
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
    const sectionToc = doc.section
      ? doc.toc.filter((item) => item.sectionIndex === doc.section?.index)
      : doc.toc;
    let activeHeadingId: string | null = sectionToc[0]?.id ?? null;

    for (const item of sectionToc) {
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
      sectionIndex: doc.section?.index ?? null,
      updatedAt: Math.floor(Date.now() / 1000),
    };
  }

  export function jumpToHeading(id: string, instant = false): void {
    const headingEl = resolveHeadingElement(id);
    if (!headingEl || !viewportEl) return;

    clearPendingTimers();
    if (instant) {
      suppressScrollUntil = Date.now() + 260;
      headingEl.scrollIntoView({ behavior: 'auto', block: 'start' });
    } else {
      headingEl.scrollIntoView({ behavior: 'smooth', block: 'start' });
    }
    onActiveHeadingChange(id);

    if (doc?.path) {
      const docPath = doc.path;
      if (instant) {
        const snapshot = captureCurrentPosition();
        if (snapshot) {
          onProgressChange(snapshot.scrollRatio);
          onPositionChange(docPath, {
            ...snapshot,
            activeHeadingId: id,
            sectionIndex: doc?.section?.index ?? null,
          });
        }
        return;
      }
      jumpSaveTimer = setTimeout(() => {
        jumpSaveTimer = null;
        if (doc?.path !== docPath) return;
        const snapshot = captureCurrentPosition();
        if (snapshot) {
          onProgressChange(snapshot.scrollRatio);
          onPositionChange(docPath, {
            ...snapshot,
            activeHeadingId: id,
            sectionIndex: doc?.section?.index ?? null,
          });
        }
      }, 280);
    }
  }

  function restoreScrollPosition(pos: ReadingPosition | null) {
    if (!viewportEl || !doc) return;

    clearPendingTimers();
    suppressScrollUntil = Date.now() + 180;
    const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);

    const sameSection =
      !doc.section ||
      pos?.sectionIndex == null ||
      pos.sectionIndex === doc.section.index;

    if (pos && sameSection) {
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
    const activeTheme = untrack(() => theme);

    clearPendingTimers();
    externalPromptUrl = null;
    lightboxMedia = null;
    if (externalTimer) {
      clearTimeout(externalTimer);
      externalTimer = null;
    }

    if (!currentDoc) {
      suppressScrollUntil = 0;
      renderedForTheme = null;
      onProgressChange(0);
      onActiveHeadingChange(null);
      return;
    }

    suppressScrollUntil = Number.POSITIVE_INFINITY;
    let cancelled = false;
    const cleanups: (() => void)[] = [];
    renderedForTheme = activeTheme;
    (async () => {
      await tick();
      if (cancelled || !articleEl) return;
      await runRenderPipeline(articleEl, currentDoc, {
        isCancelled: () => cancelled,
        theme: activeTheme,
        onInspectMedia: (media) => {
          lightboxMedia = media;
        },
        onCleanup: (fn) => {
          cleanups.push(fn);
        },
      });
      if (cancelled || !articleEl) return;

      const latestTheme = untrack(() => theme);
      if (latestTheme !== activeTheme) {
        renderedForTheme = latestTheme;
        await rerenderMermaidForTheme(
          articleEl,
          latestTheme,
          () => cancelled,
          (media) => {
            lightboxMedia = media;
          },
        );
        if (cancelled) return;
      }

      requestAnimationFrame(() => {
        if (cancelled) return;
        const jump = untrack(() => pendingJumpTarget);
        if (jump) {
          onPendingJumpHandled?.(jump.token);
          if (resolveHeadingElement(jump.id)) {
            if (viewportEl) {
              viewportEl.scrollTop = 0;
            }
            jumpToHeading(jump.id, true);
            onRenderReady?.();
            return;
          }
        }
        restoreScrollPosition(pos);
        onRenderReady?.();
      });
    })();

    return () => {
      cancelled = true;
      themeRenderToken += 1;
      clearPendingTimers();
      clearFind();
      suppressScrollUntil = 0;
      for (const cleanup of cleanups) {
        cleanup();
      }
    };
  });

  $effect(() => {
    const activeTheme = theme;
    const currentDoc = doc;
    if (!currentDoc || !articleEl) return;
    if (renderedForTheme === null || renderedForTheme === activeTheme) return;

    renderedForTheme = activeTheme;
    const token = ++themeRenderToken;
    const targetArticle = articleEl;
    void rerenderMermaidForTheme(
      targetArticle,
      activeTheme,
      () => token !== themeRenderToken || targetArticle !== articleEl,
      (media) => {
        lightboxMedia = media;
      },
    );
  });

  onMount(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onSchemeChange = () => {
      if (theme !== 'system' || !doc || !articleEl) return;
      const token = ++themeRenderToken;
      const targetArticle = articleEl;
      void rerenderMermaidForTheme(
        targetArticle,
        'system',
        () => token !== themeRenderToken || targetArticle !== articleEl,
        (media) => {
          lightboxMedia = media;
        },
      );
    };
    mq.addEventListener('change', onSchemeChange);
    return () => {
      mq.removeEventListener('change', onSchemeChange);
      if (noticeTimer) clearTimeout(noticeTimer);
      if (externalTimer) clearTimeout(externalTimer);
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
    const activeSectionIdx = doc.section?.index ?? null;
    saveTimer = setTimeout(() => {
      saveTimer = null;
      if (doc?.path !== docPath) return;
      onPositionChange(docPath, {
        scrollTop: current.scrollTop,
        scrollRatio: current.scrollRatio,
        activeHeadingId: current.activeHeadingId,
        sectionIndex: activeSectionIdx,
        updatedAt: Math.floor(Date.now() / 1000),
      });
    }, 300);
  }

  function showNotice(text: string) {
    externalPromptUrl = null;
    if (externalTimer) {
      clearTimeout(externalTimer);
      externalTimer = null;
    }
    linkNotice = text;
    if (noticeTimer) clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => {
      linkNotice = null;
    }, 2800);
  }

  function showExternalPrompt(url: string) {
    linkNotice = null;
    if (noticeTimer) {
      clearTimeout(noticeTimer);
      noticeTimer = null;
    }
    externalPromptUrl = url;
    if (externalTimer) clearTimeout(externalTimer);
    externalTimer = setTimeout(() => {
      externalPromptUrl = null;
      externalTimer = null;
    }, 8000);
  }

  function closeExternalPrompt() {
    externalPromptUrl = null;
    if (externalTimer) {
      clearTimeout(externalTimer);
      externalTimer = null;
    }
  }

  async function copyExternalUrl(url: string) {
    const ok = await copyTextToClipboard(url);
    showNotice(ok ? '已复制链接到剪贴板' : '复制链接失败，请手动复制');
  }

  function handleLinkNavigation(rawHref: string) {
    const href = rawHref.trim();
    if (!href) return;

    if (href.startsWith('#reed-epub-sec:')) {
      const rest = href.slice('#reed-epub-sec:'.length);
      const colonIdx = rest.indexOf(':');
      const secStr = colonIdx >= 0 ? rest.slice(0, colonIdx) : rest;
      const rawFrag = colonIdx >= 0 ? rest.slice(colonIdx + 1) : '';
      const targetIdx = Number.parseInt(secStr, 10);
      if (!Number.isNaN(targetIdx) && targetIdx >= 0) {
        let targetId: string | null = null;
        if (rawFrag) {
          try {
            targetId = decodeURIComponent(rawFrag);
          } catch {
            targetId = rawFrag;
          }
        }
        if (doc?.section && targetIdx === doc.section.index) {
          if (targetId) {
            jumpToHeading(targetId);
          } else {
            viewportEl?.scrollTo({ top: 0, behavior: 'smooth' });
          }
        } else {
          onSelectSection?.(targetIdx, targetId);
        }
      }
      return;
    }

    if (href.startsWith('#')) {
      const rawId = href.slice(1);
      let id = rawId;
      try {
        id = decodeURIComponent(rawId);
      } catch {
        // Keep literal fragment when percent-encoding is malformed
      }
      jumpToHeading(id);
      return;
    }

    if (href.startsWith('//')) {
      showNotice(`已拦截受限链接，保持阅读视图: ${href}`);
      return;
    }

    const hasScheme = /^[a-zA-Z][a-zA-Z\d+\-.]*:/.test(href);
    const pathPart = href.split('#')[0].split('?')[0];
    if (!hasScheme && /\.(md|markdown|mdown|mkd|txt|epub|pdf)$/i.test(pathPart)) {
      onOpenRelativeFile?.(href);
      return;
    }

    const safeExternal = validateSafeExternalUrl(href);
    if (safeExternal) {
      showExternalPrompt(safeExternal);
      return;
    }

    showNotice(`已拦截受限链接，保持阅读视图: ${href}`);
  }

  function handleArticleClick(event: MouseEvent) {
    const target = event.target as HTMLElement | null;
    const anchor = target?.closest('a') as HTMLAnchorElement | null;
    if (!anchor) {
      const img = target?.closest('img') as HTMLImageElement | null;
      if (img && img.currentSrc) {
        lightboxMedia = {
          kind: 'image',
          src: img.currentSrc,
          alt: img.alt || '图片预览',
        };
      }
      return;
    }

    const href = anchor.getAttribute('href');
    if (href === null) return;
    event.preventDefault();
    handleLinkNavigation(href);
  }

  function handleArticleAuxClick(event: MouseEvent) {
    const target = event.target as HTMLElement | null;
    const anchor = target?.closest('a') as HTMLAnchorElement | null;
    if (!anchor) return;
    const href = anchor.getAttribute('href');
    if (href === null) return;
    event.preventDefault();
    if (event.button === 1) {
      handleLinkNavigation(href);
    }
  }

  function handlePaneContextMenu(event: MouseEvent) {
    if (!onReaderContextMenu || !doc) return;
    const target = event.target as HTMLElement | null;
    if (
      target &&
      (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable)
    ) {
      return;
    }
    event.preventDefault();
    const selectionText = window.getSelection()?.toString().trim() ?? '';
    const anchor = target?.closest('a') as Element | null;
    const rawHref =
      anchor?.getAttribute('href')?.trim() ||
      anchor?.getAttribute('xlink:href')?.trim() ||
      '';
    const linkUrl = rawHref ? validateSafeExternalUrl(rawHref) : null;
    const img = target?.closest('img') as HTMLImageElement | null;
    let imageMedia: LightboxMedia | null =
      img && img.currentSrc
        ? {
            kind: 'image',
            src: img.currentSrc,
            alt: img.alt || '图片预览',
          }
        : null;
    if (!imageMedia) {
      const mermaidBlock = target?.closest('.reed-mermaid-block') as HTMLElement | null;
      const svgEl = mermaidBlock?.querySelector('svg');
      if (svgEl) {
        imageMedia = {
          kind: 'svg',
          svgHtml: svgEl.outerHTML,
          title: 'Mermaid 图表预览',
        };
      }
    }
    onReaderContextMenu(event, { selectionText, linkUrl, imageMedia });
  }
</script>

<main class="reader-pane" class:focus-mode={focusMode} aria-busy={busy}>
  {#if externalPromptUrl}
    {@const pendingUrl = externalPromptUrl}
    <div class="link-notice is-external" role="status">
      <span class="notice-url" title={pendingUrl}>外链：{pendingUrl}</span>
      <div class="notice-actions">
        <button
          type="button"
          class="notice-btn primary"
          onclick={() => {
            closeExternalPrompt();
            void onOpenExternalUrl(pendingUrl);
          }}
        >
          在浏览器打开
        </button>
        <button
          type="button"
          class="notice-btn"
          onclick={() => void copyExternalUrl(pendingUrl)}
        >
          复制
        </button>
        <button
          type="button"
          class="notice-btn icon"
          onclick={closeExternalPrompt}
          aria-label="关闭外链提示"
        >
          ×
        </button>
      </div>
    </div>
  {:else if linkNotice}
    <div class="link-notice" role="status">{linkNotice}</div>
  {/if}

  {#if doc}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="reader-scroll"
      class:is-busy={busy}
      bind:this={viewportEl}
      onscroll={handleScroll}
      oncontextmenu={handlePaneContextMenu}
    >
      <div class="reader-container">
        <div class="doc-meta">
          <span class="meta-name" title={doc.path ?? ''}>{doc.fileName ?? doc.title}</span>
          <span class="meta-right">
            <span class="meta-dialect" title={`格式: ${doc.dialect.id}`}>
              {doc.dialect.name}
            </span>
            <span aria-hidden="true">·</span>
            <span>{doc.stats.lines} 行 · {doc.stats.words} 词</span>
          </span>
        </div>

        {#key doc}
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
          <article
            class="md-prose"
            class:is-txt={doc.format === 'plain-text'}
            class:is-epub={doc.format === 'epub'}
            bind:this={articleEl}
            onclick={handleArticleClick}
            onauxclick={handleArticleAuxClick}
          >
            {@html doc.html}
          </article>
        {/key}

        {#if doc.section}
          {@const sec = doc.section}
          {@const unitLabel = doc.format === 'epub' ? '章' : '节'}
          <nav class="section-pager" aria-label="章节翻页">
            <button
              type="button"
              class="pager-btn"
              disabled={!sec.hasPrev || busy}
              onclick={() => onSelectSection?.(sec.index - 1)}
            >
              ← 上一{unitLabel}
            </button>
            <span class="pager-status" title={sec.title}>
              第 {sec.index + 1} / {sec.total} {unitLabel} · {sec.title}
            </span>
            <button
              type="button"
              class="pager-btn"
              disabled={!sec.hasNext || busy}
              onclick={() => onSelectSection?.(sec.index + 1)}
            >
              下一{unitLabel} →
            </button>
          </nav>
        {/if}
      </div>
    </div>
  {:else}
    <div class="empty-state">
      <h2>留白 · Reed</h2>
      <p>打开本地 Markdown、TXT、EPUB 或 PDF 文件/文件夹开始阅读。</p>
      <div class="empty-actions">
        <button type="button" onclick={onOpenFile}>打开文件</button>
        <button type="button" onclick={onOpenFolder}>打开文件夹</button>
      </div>
    </div>
  {/if}

  <MediaLightbox
    media={lightboxMedia}
    onClose={() => (lightboxMedia = null)}
    onLinkClick={(href) => handleLinkNavigation(href)}
  />
</main>

<style>
  .reader-pane {
    flex: 1;
    min-width: 0;
    min-height: 0;
    position: relative;
    display: flex;
    flex-direction: column;
    background: transparent;
  }

  .reader-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 28px 36px 84px;
    transition: opacity 0.14s ease;
  }

  .reader-scroll.is-busy {
    opacity: 0.65;
  }

  .reader-container {
    max-width: var(--reader-max-width, 760px);
    margin: 0 auto;
    background: transparent;
    border: none;
    border-radius: 0;
    padding: 8px 12px 48px;
    box-shadow: none;
    transition: max-width 0.18s ease, padding 0.18s ease;
  }

  .reader-pane.focus-mode {
    background: transparent;
  }

  .reader-pane.focus-mode .reader-scroll {
    padding: 40px 36px 96px;
  }

  .reader-pane.focus-mode .reader-container {
    padding: 12px 16px 56px;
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
    max-width: min(520px, calc(100% - 40px));
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    padding: 6px 12px;
    border-radius: 8px;
    font-size: 12px;
    background: var(--bg-paper);
    color: var(--text-secondary);
    border: 1px solid var(--border-strong);
    box-shadow: var(--shadow-popover);
  }

  .link-notice.is-external {
    display: flex;
    align-items: center;
    gap: 10px;
    white-space: normal;
  }

  .notice-url {
    min-width: 0;
    max-width: 250px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .notice-actions {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .notice-btn {
    height: 24px;
    padding: 0 8px;
    border-radius: 5px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-primary);
    font-size: 11.5px;
    cursor: pointer;
  }

  .notice-btn.primary {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 42%, var(--border-subtle));
    font-weight: 500;
  }

  .notice-btn.icon {
    padding: 0 6px;
    border-color: transparent;
    background: transparent;
    color: var(--text-muted);
  }

  .notice-btn:hover {
    background: var(--bg-hover);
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

  .section-pager {
    margin-top: 40px;
    padding-top: 18px;
    border-top: 1px solid var(--border-subtle);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .pager-btn {
    height: 32px;
    padding: 0 13px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-primary);
    font-size: 12.5px;
    cursor: pointer;
    flex-shrink: 0;
    transition: background-color 0.13s ease, border-color 0.13s ease;
  }

  .pager-btn:not(:disabled):hover {
    background: var(--bg-hover);
    border-color: var(--border-strong);
  }

  .pager-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .pager-status {
    font-size: 12px;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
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
