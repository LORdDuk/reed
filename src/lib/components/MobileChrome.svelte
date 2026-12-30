<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { tick } from 'svelte';
  import type { Snippet } from 'svelte';
  import type { DocumentSectionInfo, ReadingLayout } from '../types';
  import { progressPercent as percent } from '../mobile/mobileLibraryModel';
  import type { MobilePdfAction, MobilePdfControls } from './PdfView.svelte';

  export type MobileSheetKind = 'library' | 'toc' | 'annotations' | 'appearance' | 'more' | null;

  interface Props {
    title: string;
    hasDocument: boolean;
    isFavorite?: boolean;
    isDarkTheme?: boolean;
    progress: number;
    section?: DocumentSectionInfo | null;
    pdf?: { page: number; total: number; controls?: MobilePdfControls } | null;
    onPdfAction?: (action: MobilePdfAction) => void;
    onPdfPage?: (page: number) => void;
    pages?: { page: number; total: number } | null;
    onStepPage?: (delta: -1 | 1) => void;
    backLabel?: string;
    topHeight?: number;
    bottomHeight?: number;
    annotationCount?: number;
    readingLayout?: ReadingLayout;
    visible: boolean;
    activeSheet: MobileSheetKind;
    busyLabel?: string | null;
    canSeekProgress?: boolean;
    canPrevSection?: boolean;
    canNextSection?: boolean;
    ttsSupported?: boolean;
    ttsActive?: boolean;
    onOpenSheet: (sheet: MobileSheetKind) => void;
    onBackToLibrary?: () => void;
    onSeekProgress?: (ratio: number) => void;
    onPrevSection?: () => void;
    onNextSection?: () => void;
    onToggleDayNight?: () => void;
    onAddBookmark?: () => void;
    onToggleTts?: () => void;
    onOpenFind: () => void;
    onToggleFavorite: () => void;
    onToggleReadingLayout: () => void;
    librarySheet?: Snippet;
    tocSheet?: Snippet;
    annotationsSheet?: Snippet;
    appearanceSheet?: Snippet;
  }

  let {
    title,
    hasDocument,
    isFavorite = false,
    isDarkTheme = false,
    progress,
    section = null,
    pdf = null,
    onPdfAction,
    onPdfPage,
    pages = null,
    onStepPage,
    backLabel = '返回书架',
    topHeight = $bindable(0),
    bottomHeight = $bindable(0),
    annotationCount = 0,
    readingLayout = 'scroll',
    visible,
    activeSheet,
    busyLabel = null,
    canSeekProgress = true,
    canPrevSection = false,
    canNextSection = false,
    ttsSupported = false,
    ttsActive = false,
    onOpenSheet,
    onBackToLibrary,
    onSeekProgress,
    onPrevSection,
    onNextSection,
    onToggleDayNight,
    onAddBookmark,
    onToggleTts,
    onOpenFind,
    onToggleFavorite,
    onToggleReadingLayout,
    librarySheet,
    tocSheet,
    annotationsSheet,
    appearanceSheet,
  }: Props = $props();

  const chapter = $derived(!pdf && section && section.total > 1 ? section : null);
  const paged = $derived(!pdf && onStepPage ? pages : null);
  // The saved page can arrive before the page count. Reflect the browser's
  // clamped value so increasing max also writes the restored thumb position.
  const pageRange = $derived.by(() => {
    const range = pdf ?? paged;
    if (!range) return null;
    return { page: Math.max(1, Math.min(range.page, range.total)), total: range.total };
  });
  // While repaginating the page count arrives before the next scroll callback.
  const localProgress = $derived(paged && pageRange
    ? (pageRange.page - 1) / Math.max(1, pageRange.total - 1)
    : progress);
  const progressPercent = $derived(percent(localProgress));
  const prevLabel = $derived(pdf || (paged && (paged.page > 1 || !chapter)) ? '上一页' : '上一章');
  const nextLabel = $derived(pdf || (paged && (paged.page < paged.total || !chapter)) ? '下一页' : '下一章');
  const sliderPercent = $derived(pageRange
    ? Math.min(100, Math.max(0, ((pageRange.page - 1) * 100) / Math.max(1, pageRange.total - 1)))
    : progressPercent);
  const overall = $derived(chapter
    ? percent((chapter.index + Math.min(1, Math.max(0, localProgress))) / chapter.total)
    : progressPercent);
  const pdfTools: { action: MobilePdfAction; title: string }[] = [
    { action: 'reflow', title: '文字重排' },
    { action: 'out', title: '缩小' },
    { action: 'in', title: '放大' },
    { action: 'width', title: '适合宽度' },
    { action: 'rotate', title: '顺时针旋转' },
    { action: 'crop', title: '切换裁白边' },
    { action: 'filter', title: '切换护眼滤镜' },
    { action: 'dual', title: '切换双页' },
  ];

  const isPaged = $derived(readingLayout !== 'scroll');
  let pdfSheetTab = $state<'pdf' | 'settings'>('pdf');
  let sheetEl = $state<HTMLDivElement | null>(null);
  let closeBtnEl = $state<HTMLButtonElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;
  let sheetDragStartY = $state<number | null>(null);
  let sheetDragOffsetY = $state(0);

  const isSheetOpen = $derived(activeSheet !== null);

  $effect(() => {
    if (activeSheet !== 'appearance') {
      pdfSheetTab = 'pdf';
    }
  });

  $effect(() => {
    if (!isSheetOpen) {
      sheetDragStartY = null;
      sheetDragOffsetY = 0;
      return;
    }
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    void tick().then(() => {
      if (!isSheetOpen) return;
      closeBtnEl?.focus();
    });

    const handleKeyDown = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Escape') {
        if (
          document.querySelector(
            '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"], [data-modal-layer="rename-dialog"], [data-modal-layer="export-pdf-dialog"], [data-modal-layer="pdf-extract-dialog"], [data-modal-layer="app-settings-modal"], [data-modal-layer="global-annotations-modal"], [data-modal-layer="reading-stats-modal"], [data-modal-layer="book-meta-modal"], [data-modal-layer="tag-editor-modal"], [data-modal-layer="mobile-action-sheet"], [data-modal-layer="workspace-search"], [data-modal-layer="quick-switcher"], [data-modal-layer="shortcuts-dialog"]',
          ) !== null ||
          (event.target instanceof Element && event.target.closest('[data-escape-local]') !== null) ||
          document.activeElement?.closest('[data-escape-local]') !== null
        ) {
          return;
        }
        event.preventDefault();
        event.stopImmediatePropagation();
        onOpenSheet(null);
        return;
      }
      if (event.key === 'Tab' && sheetEl) {
        const focusables = Array.from(
          sheetEl.querySelectorAll<HTMLElement>(
            'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])',
          ),
        );
        if (focusables.length === 0) {
          event.preventDefault();
          return;
        }
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        const active = document.activeElement;
        if (event.shiftKey) {
          if (active === first || !sheetEl.contains(active)) {
            event.preventDefault();
            last.focus();
          }
        } else if (active === last || !sheetEl.contains(active)) {
          event.preventDefault();
          first.focus();
        }
      }
    };

    window.addEventListener('keydown', handleKeyDown, true);
    return () => {
      window.removeEventListener('keydown', handleKeyDown, true);
      if (previouslyFocused && document.contains(previouslyFocused)) {
        previouslyFocused.focus();
      }
      previouslyFocused = null;
    };
  });

  function handleSheetDragStart(event: PointerEvent) {
    if ((event.target as Element | null)?.closest('button')) return;
    sheetDragStartY = event.clientY;
    sheetDragOffsetY = 0;
    (event.currentTarget as HTMLElement | null)?.setPointerCapture?.(event.pointerId);
  }

  function handleSheetDragMove(event: PointerEvent) {
    if (sheetDragStartY === null) return;
    sheetDragOffsetY = Math.max(0, event.clientY - sheetDragStartY);
  }

  function handleSheetDragEnd() {
    if (sheetDragStartY === null) return;
    const shouldClose = sheetDragOffsetY >= 80;
    sheetDragStartY = null;
    sheetDragOffsetY = 0;
    if (shouldClose) {
      onOpenSheet(null);
    }
  }

  const sheetTitle = $derived.by(() => {
    switch (activeSheet) {
      case 'library':
        return '书架与最近阅读';
      case 'toc':
        return '目录大纲';
      case 'annotations':
        return annotationCount > 0 ? `批注笔记（${annotationCount}）` : '批注笔记';
      case 'appearance':
        if (!pdf) return '阅读设置';
        if (pdfSheetTab === 'settings' && appearanceSheet) return '阅读设置';
        return pdf.controls ? `缩放与页面 · ${pdf.controls.zoom}%` : '缩放与页面';
      case 'more':
        return '阅读操作';
      default:
        return '';
    }
  });
</script>

{#if visible || !hasDocument}
  <header class="mobile-top-bar" aria-label="移动端阅读顶栏" bind:clientHeight={topHeight}>
    {#if onBackToLibrary}
      <button
        type="button"
        class="mob-icon-btn"
        onclick={onBackToLibrary}
        aria-label={backLabel}
        title={backLabel}
      >
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path d="M10.2 3.2L5.4 8l4.8 4.8" />
        </svg>
      </button>
    {:else}
      <button
        type="button"
        class="mob-icon-btn"
        onclick={() => onOpenSheet('library')}
        aria-label="打开书架"
        title="书架"
      >
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path d="M2.5 3.5h11M2.5 8h11M2.5 12.5h7" />
        </svg>
      </button>
    {/if}

    <div class="mob-title-wrap">
      <span class="mob-title" {title}>{title || '留白 · Reed'}</span>
      {#if busyLabel}
        <span class="mob-sub" role="status">{busyLabel}</span>
      {:else if backLabel === '返回知识'}
        <span class="mob-sub">{backLabel}</span>
      {:else if chapter && canSeekProgress && onSeekProgress}
        <span class="mob-sub mob-book-position">
          <span>第 {chapter.index + 1} / {chapter.total} 章</span>
          <span>全书 {overall}%</span>
        </span>
      {:else if paged}
        <span class="mob-sub">全文 {progressPercent}%</span>
      {:else if hasDocument && !onSeekProgress && !pdf}
        <span class="mob-sub">{progressPercent}%</span>
      {/if}
    </div>

    <div class="mob-top-actions">
      {#if onToggleDayNight}
        <button
          type="button"
          class="mob-icon-btn"
          onclick={onToggleDayNight}
          aria-label="切换日夜主题"
          title={isDarkTheme ? '切换至浅色' : '切换至深色'}
        >
          {#if isDarkTheme}
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <circle cx="12" cy="12" r="4.2" />
              <path d="M12 2.5v2.2M12 19.3v2.2M4.9 4.9l1.6 1.6M17.5 17.5l1.6 1.6M2.5 12h2.2M19.3 12h2.2M4.9 19.1l1.6-1.6M17.5 6.5l1.6-1.6" />
            </svg>
          {:else}
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M20 14.5A8 8 0 0 1 9.5 4a7 7 0 1 0 10.5 10.5z" />
            </svg>
          {/if}
        </button>
      {/if}

      <button
        type="button"
        class="mob-icon-btn"
        disabled={!hasDocument}
        onclick={onOpenFind}
        aria-label="文内查找"
        title="查找"
      >
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="7" cy="7" r="4.3" />
          <path d="M10.4 10.4L13.5 13.5" />
        </svg>
      </button>

      <button
        type="button"
        class="mob-icon-btn"
        class:is-active={activeSheet === 'more'}
        class:is-tts-active={ttsActive}
        disabled={!hasDocument}
        onclick={() => onOpenSheet(activeSheet === 'more' ? null : 'more')}
        aria-label="更多选项"
        title="更多选项"
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="12" cy="5.5" r="1.8" fill="currentColor" stroke="none" />
          <circle cx="12" cy="12" r="1.8" fill="currentColor" stroke="none" />
          <circle cx="12" cy="18.5" r="1.8" fill="currentColor" stroke="none" />
        </svg>
      </button>
    </div>
  </header>

  <nav class="mobile-bottom-bar" aria-label="移动端阅读底栏" bind:clientHeight={bottomHeight}>
    {#if hasDocument && canSeekProgress && (pdf ? onPdfPage : onSeekProgress)}
      <div class="mob-progress-strip">
        {#if paged || onPrevSection}
          <button type="button" class="mob-chapter-btn"
            disabled={!!busyLabel || (!canPrevSection && (!paged || paged.page <= 1))}
            onclick={() => paged ? onStepPage?.(-1) : onPrevSection?.()}
            aria-label={prevLabel} title={prevLabel}>
            <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 3v10M12 3.5 7.5 8l4.5 4.5" /></svg>
          </button>
        {/if}
        <input
          type="range"
          min={pageRange ? 1 : 0}
          max={pageRange ? Math.max(1, pageRange.total) : 100}
          step="1"
          disabled={!!busyLabel || (!!pageRange && pageRange.total <= 1)}
          value={pageRange ? pageRange.page : progressPercent}
          aria-label={pdf ? 'PDF 页码' : paged ? (chapter ? '本章页码' : '阅读页码') : chapter ? '本章进度' : '阅读进度'}
          aria-valuetext={pageRange
            ? (pageRange.total ? `第 ${pageRange.page} 页` : '正在读取页数…')
            : `${progressPercent}%`}
          class="mob-progress-slider reed-mobile-slider"
          style={`--slider-pct: ${sliderPercent}%`}
          oninput={(e) => {
            const value = e.currentTarget.valueAsNumber;
            if (!Number.isFinite(value)) return;
            if (pdf) onPdfPage?.(value);
            else if (paged) onSeekProgress?.((value - 1) / Math.max(1, paged.total - 1));
            else onSeekProgress?.(value / 100);
          }}
        />
        <span class="mob-progress-meta" class:has-pages={!!pageRange}>
          {#if pageRange}
            {pageRange.total ? `第 ${pageRange.page} / ${pageRange.total} 页` : '正在读取页数…'}
          {:else if chapter}
            本章 {progressPercent}%
          {:else}
            全文 {progressPercent}%
          {/if}
        </span>
        {#if paged || onNextSection}
          <button type="button" class="mob-chapter-btn"
            disabled={!!busyLabel || (!canNextSection && (!paged || paged.page >= paged.total))}
            onclick={() => paged ? onStepPage?.(1) : onNextSection?.()}
            aria-label={nextLabel} title={nextLabel}>
            <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M12 3v10M4 3.5 8.5 8 4 12.5" /></svg>
          </button>
        {/if}
      </div>
    {/if}

    <div class="mob-nav-row">
      <button
        type="button"
        class="mob-nav-btn"
        class:active={activeSheet === 'toc'}
        disabled={!hasDocument}
        onclick={() => onOpenSheet(activeSheet === 'toc' ? null : 'toc')}
      >
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path d="M3 4h10M3 8h7.5M3 12h9" />
        </svg>
        <span>目录</span>
      </button>

      <button
        type="button"
        class="mob-nav-btn"
        class:active={activeSheet === 'annotations'}
        aria-label={annotationCount ? `批注(${annotationCount})` : '批注'}
        disabled={!hasDocument}
        onclick={() => onOpenSheet(activeSheet === 'annotations' ? null : 'annotations')}
      >
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path d="M3 11.2l7.9-7.9 1.8 1.8L4.8 13H3v-1.8z" />
          <path d="M2.5 13.8h11" />
        </svg>
        <span>批注</span>
        {#if annotationCount > 0}
          <small class="mob-note-count" aria-hidden="true">{annotationCount > 99 ? '99+' : annotationCount}</small>
        {/if}
      </button>

      <button
        type="button"
        class="mob-nav-btn"
        class:active={activeSheet === 'appearance'}
        onclick={() => onOpenSheet(activeSheet === 'appearance' ? null : 'appearance')}
      >
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path d="M2.5 11.8L5.6 4.2l3.1 7.6M3.5 9.5h4.2" />
          <path d="M10.4 7.5a2.1 2.1 0 0 1 3.1 1.4v2.9" />
        </svg>
        <span>{pdf ? '缩放' : '排版'}</span>
      </button>

      <button
        type="button"
        class="mob-nav-btn"
        class:active={pdf ? pdf.controls?.active.thumbs : isPaged}
        aria-pressed={pdf?.controls?.active.thumbs}
        disabled={!hasDocument || (!!pdf && !pdf.total)}
        onclick={() => pdf ? onPdfAction?.('thumbs') : onToggleReadingLayout()}
      >
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <rect x="2.2" y="2.8" width="11.6" height="10.4" rx="1.6" />
          <line x1="8" y1="2.8" x2="8" y2="13.2" />
        </svg>
        <span>{pdf ? '缩略图' : isPaged ? '翻页' : '滚动'}</span>
      </button>
    </div>
  </nav>
{/if}

{#if activeSheet !== null}
  <button
    type="button"
    class="mobile-sheet-backdrop"
    aria-label="关闭底部面板"
    onclick={() => onOpenSheet(null)}
  ></button>

  <div
    bind:this={sheetEl}
    class="mobile-sheet"
    class:with-preview={activeSheet === 'appearance' && !pdf}
    role="dialog"
    aria-modal="true"
    aria-label={sheetTitle}
    data-modal-layer="mobile-sheet"
    style={sheetDragOffsetY > 0
      ? `transform: translateY(${sheetDragOffsetY}px); transition: none;`
      : undefined}
  >
    <div
      class="sheet-drag-zone"
      role="presentation"
      onpointerdown={handleSheetDragStart}
      onpointermove={handleSheetDragMove}
      onpointerup={handleSheetDragEnd}
      onpointercancel={handleSheetDragEnd}
    >
      <div class="sheet-handle-wrap" aria-hidden="true">
        <span class="sheet-handle"></span>
      </div>
      <div class="sheet-header">
        <h2 class="sheet-title">{sheetTitle}</h2>
        <button
          bind:this={closeBtnEl}
          type="button"
          class="sheet-close-btn"
          aria-label="收起面板"
          onclick={() => onOpenSheet(null)}
        >
          完成
        </button>
      </div>
    </div>
    <div class="sheet-body">
      {#if activeSheet === 'library' && librarySheet}
        {@render librarySheet()}
      {:else if activeSheet === 'toc' && tocSheet}
        {@render tocSheet()}
      {:else if activeSheet === 'annotations' && annotationsSheet}
        {@render annotationsSheet()}
      {:else if activeSheet === 'appearance' && pdf}
        {#if appearanceSheet}
          <div class="mob-pdf-tabs" role="tablist" aria-label="PDF 面板切换">
            <button
              id="mob-pdf-tab-tools"
              type="button"
              role="tab"
              class="mob-pdf-tab-btn"
              class:active={pdfSheetTab === 'pdf'}
              aria-selected={pdfSheetTab === 'pdf'}
              aria-controls="mob-pdf-panel-tools"
              onclick={() => (pdfSheetTab = 'pdf')}
            >
              缩放与页面
            </button>
            <button
              id="mob-pdf-tab-settings"
              type="button"
              role="tab"
              class="mob-pdf-tab-btn"
              class:active={pdfSheetTab === 'settings'}
              aria-selected={pdfSheetTab === 'settings'}
              aria-controls="mob-pdf-panel-settings"
              onclick={() => (pdfSheetTab = 'settings')}
            >
              阅读设置
            </button>
          </div>
        {/if}
        {#if pdfSheetTab === 'settings' && appearanceSheet}
          <div
            id="mob-pdf-panel-settings"
            role="tabpanel"
            aria-labelledby="mob-pdf-tab-settings"
          >
            {@render appearanceSheet()}
          </div>
        {:else}
          <div
            id="mob-pdf-panel-tools"
            class="pdf-tools"
            role="tabpanel"
            aria-labelledby={appearanceSheet ? 'mob-pdf-tab-tools' : undefined}
          >
            <form onsubmit={(event) => {
              event.preventDefault();
              const page = Number(new FormData(event.currentTarget).get('page'));
              if (pdf && Number.isInteger(page) && page >= 1 && page <= pdf.total) {
                onPdfPage?.(page);
                onOpenSheet(null);
              }
            }}>
              <input
                type="number"
                name="page"
                aria-label="目标页码"
                required
                min="1"
                max={Math.max(1, pdf.total)}
                disabled={!pdf.total}
                value={pdf.page}
              />
              <span>/ {pdf.total} 页</span>
              <button disabled={!pdf.total} type="submit">跳转</button>
            </form>
            {#each pdfTools as tool (tool.action)}
              {#if tool.action === 'reflow' ? pdf.controls?.canReflow
                : !pdf.controls?.active.reflow && (tool.action !== 'dual' || pdf.controls?.canDual)}
                <button
                  type="button"
                  disabled={!pdf.total}
                  aria-pressed={pdf.controls?.active[tool.action]}
                  onclick={() => {
                    onPdfAction?.(tool.action);
                    if (tool.action === 'width' || tool.action === 'dual' || tool.action === 'reflow') {
                      onOpenSheet(null);
                    }
                  }}
                >
                  {tool.action === 'reflow' && pdf.controls?.active.reflow ? '返回原版'
                    : tool.action === 'filter' && pdf.controls ? `滤镜 · ${pdf.controls.filter}` : tool.title}
                </button>
              {/if}
            {/each}
          </div>
        {/if}
      {:else if activeSheet === 'appearance' && appearanceSheet}
        {@render appearanceSheet()}
      {:else if activeSheet === 'more'}
        <div class="mob-more-list">
          <button
            type="button"
            class="mob-more-item"
            onclick={() => {
              onOpenSheet(null);
              onToggleFavorite();
            }}
          >
            <span>{isFavorite ? '取消收藏' : '收藏文档'}</span>
          </button>
          {#if paged && chapter && onPrevSection && onNextSection}
            <div class="mob-chapter-actions">
              <button type="button" class="mob-more-item" disabled={!canPrevSection || !!busyLabel}
                onclick={() => { onOpenSheet(null); onPrevSection?.(); }}>上一章</button>
              <button type="button" class="mob-more-item" disabled={!canNextSection || !!busyLabel}
                onclick={() => { onOpenSheet(null); onNextSection?.(); }}>下一章</button>
            </div>
          {/if}
          {#if ttsSupported && onToggleTts}
            <button
              type="button"
              class="mob-more-item"
              class:is-accent={ttsActive}
              onclick={() => {
                onOpenSheet(null);
                onToggleTts();
              }}
            >
              <span>{ttsActive ? '停止朗读' : '开始听书'}</span>
            </button>
          {/if}
          {#if onAddBookmark}
            <button
              type="button"
              class="mob-more-item"
              onclick={() => {
                onOpenSheet(null);
                onAddBookmark();
              }}
            >
              <span>添加当前位置书签</span>
            </button>
          {/if}
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  .mobile-top-bar {
    position: fixed;
    top: 0;
    left: 0;
    right: 0;
    z-index: 70;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: calc(env(safe-area-inset-top, 0px) + 1px) max(4px, env(safe-area-inset-right, 0px))
      1px max(4px, env(safe-area-inset-left, 0px));
    background: var(--surface-glass, color-mix(in srgb, var(--bg-paper) 90%, transparent));
    backdrop-filter: blur(16px);
    -webkit-backdrop-filter: blur(16px);
    border-bottom: 1px solid var(--border-hairline);
    animation: mob-bar-in-top 0.18s ease-out;
  }

  @keyframes mob-bar-in-top {
    from {
      opacity: 0;
      transform: translateY(-6px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }

  @keyframes mob-bar-in-bottom {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }

  .mob-title-wrap {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    line-height: 1.2;
  }

  .mob-title {
    max-width: 100%;
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mob-sub {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .mob-book-position {
    display: flex;
    gap: 6px;
  }

  .mob-book-position > span:first-child {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .mob-book-position > span:last-child {
    flex: none;
    color: var(--text-accent);
  }

  .mob-top-actions {
    display: flex;
    align-items: center;
    gap: 0;
  }

  .mob-icon-btn {
    width: 44px;
    height: 44px;
    padding: 0;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-primary);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    -webkit-tap-highlight-color: transparent;
  }

  .mob-icon-btn.is-active {
    color: var(--text-accent);
  }

  .mob-icon-btn:disabled {
    opacity: 0.38;
  }

  .mob-icon-btn.is-tts-active {
    color: var(--text-accent);
  }

  .mob-icon-btn svg,
  .mob-chapter-btn svg,
  .mob-nav-btn svg {
    flex: none;
    width: 17px;
    height: 17px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.75;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .mobile-bottom-bar {
    position: fixed;
    inset: auto 0 0;
    z-index: 70;
    display: flex;
    flex-direction: column;
    padding: 0 max(8px, env(safe-area-inset-right, 0px))
      env(safe-area-inset-bottom, 0px) max(8px, env(safe-area-inset-left, 0px));
    background: var(--bg-paper);
    border-top: 1px solid var(--border-hairline);
    animation: mob-bar-in-bottom 0.18s ease-out;
  }

  .mob-pdf-tabs {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 4px;
    margin: 12px 18px 0;
    padding: 4px;
    border-radius: 999px;
    background: var(--bg-elevated);
  }

  .mob-pdf-tab-btn {
    min-height: 44px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .mob-pdf-tab-btn.active {
    background: var(--text-accent);
    color: var(--bg-paper);
    box-shadow: var(--shadow-sm);
    font-weight: 600;
  }

  .pdf-tools {
    padding: 14px 18px 24px;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
  }

  .pdf-tools form {
    display: flex;
    align-items: center;
    gap: 12px;
    grid-column: 1 / -1;
  }

  .pdf-tools button, .pdf-tools input {
    background: var(--bg-active);
    color: var(--text-accent);
    border: none;
    min-height: 48px;
    border-radius: 12px;
    padding: 8px 14px;
  }

  .pdf-tools button[aria-pressed='true'] {
    background: var(--text-accent);
    color: var(--bg-paper);
  }

  .pdf-tools input { flex: 1; min-width: 0; }
  .mob-progress-meta {
    flex: none;
    min-width: 5.4em;
    text-align: right;
    color: var(--text-secondary);
    font-size: calc(11px * var(--ui-font-scale, 1));
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    user-select: none;
  }

  .mob-progress-meta.has-pages {
    min-width: 0;
    max-width: 46%;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  @media (prefers-reduced-motion: reduce) {
    .mobile-top-bar,
    .mobile-bottom-bar {
      animation: none;
    }
  }

  .mob-progress-strip {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .mob-progress-strip:not(:has(.mob-chapter-btn)) {
    padding: 0 10px;
  }

  .mob-progress-slider {
    flex: 1;
    min-width: 0;
    --slider-track-height: 2px;
    --slider-thumb-size: 14px;
    --slider-thumb-border: 2px;
    --slider-thumb-shadow: 0 1px 3px rgb(0 0 0 / 14%);
  }

  .mob-chapter-btn {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    padding: 0;
    border: none;
    border-radius: 10px;
    background: transparent;
    color: var(--text-secondary);
    flex-shrink: 0;
  }

  .mob-chapter-btn:disabled {
    opacity: 0.35;
  }

  .mob-nav-row {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 2px;
  }

  .mob-nav-btn {
    position: relative;
    border: none;
    background: transparent;
    color: var(--text-secondary);
    min-height: 44px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    padding: 0 2px;
    border-radius: 10px;
    -webkit-tap-highlight-color: transparent;
  }

  .mob-nav-btn svg {
    width: 16px;
    height: 16px;
  }

  .mob-nav-btn span {
    white-space: nowrap;
  }

  .mob-note-count {
    position: absolute;
    top: 2px;
    right: 4px;
    font-size: 9px;
    line-height: 1;
    font-variant-numeric: tabular-nums;
    color: var(--text-accent);
  }

  .mob-icon-btn:active:not(:disabled),
  .mob-nav-btn:active:not(:disabled),
  .mob-chapter-btn:active:not(:disabled) {
    background: var(--bg-active);
    color: var(--text-accent);
  }

  @media (max-width: 300px) {
    .mob-nav-btn {
      flex-direction: column;
      gap: 1px;
    }
  }

  @media (orientation: landscape) and (min-width: 600px) {
    .mobile-bottom-bar {
      display: grid;
      grid-template-columns: 1fr 1fr;
      gap: 8px;
    }

    .mob-nav-row:only-child {
      grid-column: 1 / -1;
    }
  }

  .mob-nav-btn.active {
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 600;
  }

  .mob-nav-btn:disabled {
    opacity: 0.38;
  }

  .mob-more-list {
    padding: 14px 16px 20px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .mob-chapter-actions {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .mob-chapter-actions button:disabled { opacity: 0.45; }

  .mob-more-item {
    min-height: 48px;
    padding: 0 16px;
    border: 1px solid var(--border-hairline);
    border-radius: 14px;
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 500;
    text-align: left;
  }

  .mob-more-item.is-accent {
    color: var(--text-accent);
    font-weight: 600;
  }

  .mobile-sheet-backdrop {
    position: fixed;
    inset: 0;
    z-index: 120;
    border: none;
    padding: 0;
    margin: 0;
    background: rgba(12, 31, 25, 0.22);
  }

  .mobile-sheet {
    position: fixed;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 130;
    max-height: min(76vh, 650px);
    display: flex;
    flex-direction: column;
    background: var(--bg-paper);
    border-top-left-radius: 22px;
    border-top-right-radius: 22px;
    border-top: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-floating);
    padding-bottom: env(safe-area-inset-bottom, 0px);
    transition: transform 0.18s ease-out;
  }

  .mobile-sheet.with-preview {
    max-height: min(63vh, 620px);
  }

  .sheet-drag-zone {
    touch-action: none;
  }

  .sheet-handle-wrap {
    display: flex;
    justify-content: center;
    padding: 8px 0 2px;
  }

  .sheet-handle {
    width: 36px;
    height: 4px;
    border-radius: 999px;
    background: var(--border-strong);
  }

  .sheet-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 4px 16px 10px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .sheet-title {
    margin: 0;
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
  }

  .sheet-close-btn {
    min-height: 44px;
    min-width: 44px;
    border: none;
    background: transparent;
    color: var(--text-accent);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
    padding: 0 10px;
  }

  .sheet-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    -webkit-overflow-scrolling: touch;
    display: flex;
    flex-direction: column;
  }

  .sheet-body :global(.sidebar) {
    width: 100% !important;
    position: static !important;
    box-shadow: none !important;
    border-right: none !important;
  }

  .sheet-body :global(.toc-sidebar) {
    width: 100% !important;
    position: static !important;
    box-shadow: none !important;
    border-left: none !important;
  }

  .sheet-body :global(.appearance-popover) {
    position: static !important;
    width: 100% !important;
    max-height: none !important;
    border: none !important;
    box-shadow: none !important;
  }
</style>
