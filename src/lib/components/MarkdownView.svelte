<script lang="ts">
  import { SPEAKING_CLASS } from '../reader/speechFollow';
  import { hasOpenModal } from '../modal';
  import { onMount, tick, untrack } from 'svelte';
  import { animatePageTurn, startsInBackGesture } from '../reader/androidPageTurn';
  import type { AndroidReaderMetrics } from '../androidBridge';
  import {
    captureLocator, fallbackRatio, findParagraph, indexHeadings, invalidateBlockLayout,
    paragraphBlocks, paragraphOffset, reflowParagraph,
  } from '../reader/readingAnchor';
  import MediaLightbox from './MediaLightbox.svelte';
  import {
    applyAnnotationHighlights,
    clearAnnotationHighlights,
    extractSelectionAnchor,
    findElementForSourceLine,
    HIGHLIGHT_COLORS,
    hitTestAnnotationAtPoint,
    parseSourcePos,
  } from '../annotations';
  import { copyTextToClipboard } from '../clipboard';
  import { isLogFileName, isSupportedDocumentPath } from '../formats';
  import { rerenderMermaidForTheme } from '../enhancers/mermaid';
  import {
    classifyHorizontalSwipe,
    classifyTapZone,
    clampPinchScale,
    computeEdgeBrightness,
    isLeftEdgeBrightnessZone,
    type CbzReadingMode,
    type PageTurnMode,
    type TapZoneMode,
  } from '../platform';
  import {
    clearDocumentFind,
    collectTextRanges,
    openAncestorDetails,
    scrollRangeIntoCenter,
    setHighlightRanges,
    wrapMatchIndex,
  } from '../findInDocument';
  import { runRenderPipeline } from '../renderPipeline';
  import { validateSafeExternalUrl } from '../urlSafety';
  import { sanitizeRenderedHtml } from '../htmlSanitizer';
  import type {
    Annotation,
    AnnotationAnchor,
    ChineseVariant,
    HighlightColor,
    LightboxMedia,
    ReadingLayout,
    ReadingPosition,
    RenderedDocument,
    ThemeMode,
  } from '../types';

  interface Props {
    document: RenderedDocument | null;
    initialPosition: ReadingPosition | null;
    pendingJumpTarget?: {
      id?: string | null;
      line?: number | null;
      blockId?: string | null;
      token: number;
    } | null;
    annotations?: Annotation[];
    activeAnnotationId?: string | null;
    theme: ThemeMode;
    chineseVariant?: ChineseVariant;
    readingLayout?: ReadingLayout;
    contentWidth?: number;
    typographyKey?: string;
    printing?: boolean;
    focusMode?: boolean;
    mobileMode?: boolean;
    androidSelection?: boolean;
    androidTurnMode?: PageTurnMode;
    readerMetrics?: AndroidReaderMetrics | null;
    tapZoneMode?: TapZoneMode;
    cbzReadingMode?: CbzReadingMode;
    comicScale?: number;
    onComicScale?: (scale: number) => void;
    edgeBrightnessGesture?: boolean;
    currentBrightness?: number | null;
    onAdjustBrightness?: (brightness: number) => void;
    isSecondary?: boolean;
    busy?: boolean;
    logTailEnabled?: boolean;
    logTailPaused?: boolean;
    onToggleLogTail?: () => void;
    onResumeLogTail?: () => void;
    onLogScrollAwayFromBottom?: () => void;
    onPendingJumpHandled?: (token: number) => void;
    onTapCenter?: () => void;
    onUserManualScroll?: () => void;
    onPositionChange: (path: string, position: ReadingPosition) => void;
    onActiveHeadingChange: (headingId: string | null) => void;
    onProgressChange: (ratio: number) => void;
    onOpenFile: () => void;
    onOpenFolder: () => void;
    onOpenRelativeFile?: (relativeHref: string) => void;
    onOpenWikilink?: (target: string) => void;
    onHoverWikilink?: (target: string, rect: DOMRect) => void;
    onLeaveWikilink?: () => void;
    onLookupDictionary?: (term: string, rect: DOMRect, anchor?: AnnotationAnchor | null) => void;
    onRequestExternalUrl?: (url: string) => void;
    onOpenExternalUrl: (url: string) => Promise<void>;
    onExportMermaidDiagram?: (
      format: 'svg' | 'png',
      svgHtml: string,
      source: string,
    ) => Promise<void> | void;
    onSelectSection?: (
      sectionIndex: number,
      targetHeadingId?: string | null,
      edge?: 'start' | 'end',
    ) => void;
    onRenderReady?: () => void;
    onCreateAnnotation?: (
      anchor: AnnotationAnchor,
      color: HighlightColor,
      note: string,
    ) => Promise<Annotation | null> | void;
    onUpdateAnnotation?: (id: string, color: HighlightColor | null, note: string | null) => void;
    onDeleteAnnotation?: (id: string) => void;
    onSelectAnnotation?: (id: string | null) => void;
    onRelocate?: (text: string) => void;
    onOrphanedAnnotationsChange?: (orphaned: Set<string>) => void;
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
    annotations = [],
    activeAnnotationId = null,
    theme,
    chineseVariant = 'original',
    readingLayout = 'scroll',
    contentWidth = 760,
    typographyKey = '',
    printing = false,
    focusMode = false,
    mobileMode = false,
    androidSelection = false,
    androidTurnMode,
    readerMetrics,
    tapZoneMode = 'standard',
    cbzReadingMode = 'vertical-strip',
    comicScale = 1,
    onComicScale,
    edgeBrightnessGesture = false,
    currentBrightness = null,
    onAdjustBrightness,
    isSecondary = false,
    busy = false,
    logTailEnabled = false,
    logTailPaused = false,
    onToggleLogTail,
    onResumeLogTail,
    onLogScrollAwayFromBottom,
    onPendingJumpHandled,
    onTapCenter,
    onUserManualScroll,
    onPositionChange,
    onActiveHeadingChange,
    onProgressChange,
    onOpenFile,
    onOpenFolder,
    onOpenRelativeFile,
    onOpenWikilink,
    onHoverWikilink,
    onLeaveWikilink,
    onLookupDictionary,
    onRequestExternalUrl,
    onOpenExternalUrl,
    onExportMermaidDiagram,
    onSelectSection,
    onRenderReady,
    onCreateAnnotation,
    onUpdateAnnotation,
    onDeleteAnnotation,
    onSelectAnnotation,
    onRelocate,
    onOrphanedAnnotationsChange,
    onReaderContextMenu,
  }: Props = $props();

  let paneEl = $state<HTMLElement | null>(null);
  let viewportEl = $state<HTMLDivElement | null>(null);
  let trackEl = $state<HTMLDivElement | null>(null);
  let sentinelEl = $state<HTMLSpanElement | null>(null);
  let articleEl = $state<HTMLElement | null>(null);
  let linkNotice = $state<string | null>(null);
  let lightboxMedia = $state<LightboxMedia | null>(null);
  let lightboxGallery = $state<LightboxMedia[]>([]);
  let lightboxIndex = $state(0);
  let frontMatterExpanded = $state(false);

  let pagedViewportW = $state(760);
  let pagedViewportH = $state(600);
  let currentSpreadIndex = $state(0);
  let totalSpreads = $state(1);
  let lastWheelFlipAt = 0;
  let lastRatioBeforeLayout = 0;
  let retained: ReadingPosition | null = null;
  let renderedBook: RenderedDocument | null = null;
  let missingQuote = $state<string | null>(null);
  let blocks: HTMLElement[] | undefined;
  let headings: ReturnType<typeof indexHeadings> | undefined;

  function invalidateLayout() {
    invalidateBlockLayout(blocks);
    headings?.invalidate();
  }

  function revealTarget(node: Node) {
    // The browser queues 'toggle', but a jump can save its new location synchronously.
    if (openAncestorDetails(node)) invalidateLayout();
  }

  function pageGeometry() {
    return isPaginated && trackEl ? { track: trackEl, stride: pageStride, index: currentSpreadIndex } : null;
  }

  function readingBlocks() {
    if (!articleEl || !doc || !['epub', 'plain-text', 'markdown', 'html'].includes(doc.format)) return [];
    return blocks ??= paragraphBlocks(articleEl);
  }

  let locationFrame: number | null = null;
  function scheduleLocationCapture() {
    if (locationFrame !== null) return;
    locationFrame = requestAnimationFrame(() => {
      locationFrame = null;
      rememberLocation();
    });
  }

  function rememberLocation() {
    if (doc && renderReadyForDoc === doc && !printing) retained = captureCurrentPosition();
  }
  let prevTypographyKey = '';
  let prevReadingLayout: ReadingLayout = 'scroll';

  const isCbz = $derived(doc?.format === 'cbz');
  const isPaginated = $derived(
    isCbz ? cbzReadingMode !== 'vertical-strip' : readingLayout !== 'scroll',
  );
  const androidComic = $derived(isCbz && androidSelection && !printing);
  const effectiveColumns = $derived(readingLayout === 'dual' && (androidComic || pagedViewportW >= 960) ? 2 : 1);
  const colGap = $derived(androidComic ? 4 : effectiveColumns === 2 ? 48 : 40);
  const stageWidth = $derived.by(() => {
    const availW = Math.max(240, Math.floor(pagedViewportW));
    if (androidComic) return availW - (availW % effectiveColumns);
    if (effectiveColumns === 2) {
      const target = Math.min(availW, Math.max(960, Math.min(1320, Math.round(contentWidth * 1.55))));
      const evenTarget = target - (target % 2);
      return Math.max(960 - (960 % 2), evenTarget);
    }
    return Math.max(240, Math.min(availW, Math.floor(contentWidth)));
  });
  const colWidth = $derived(
    effectiveColumns === 2 ? Math.max(1, Math.floor((stageWidth - colGap) / 2)) : stageWidth,
  );
  const pageStride = $derived(stageWidth + colGap);
  // A landscape phone can have less than 260 CSS px left after system bars
  // and controls. Never lay out a page taller than the visible reading pane.
  const minStageHeight = $derived(mobileMode ? 80 : 260);
  const stageHeight = $derived(Math.max(minStageHeight, Math.floor(pagedViewportH)));

  let selectionPill = $state<{
    x: number;
    y: number;
    rect: DOMRect;
    anchor: AnnotationAnchor;
    text: string;
  } | null>(null);
  let annotationPopover = $state<{
    mode: 'create' | 'edit';
    x: number;
    y: number;
    annotationId: string | null;
    anchor: AnnotationAnchor;
    color: HighlightColor;
    note: string;
  } | null>(null);
  let popoverNoteEl = $state<HTMLTextAreaElement | null>(null);
  let annotationRanges = new Map<string, Range>();
  // Use raw state: `RenderedDocument` objects come from external (possibly non-proxied)
  // sources and are compared by identity in several effects. Deep `$state` proxies
  // would break `renderReadyForDoc === doc` and silently skip those effects.
  let renderReadyForDoc = $state.raw<RenderedDocument | null>(null);
  let mouseUpTimer: ReturnType<typeof setTimeout> | null = null;
  let lastAppliedArticleEl: HTMLElement | null = null;
  let lastAppliedAnnotationsRef: Annotation[] | null = null;
  let lastAppliedActiveId: string | null = null;
  let pagedMeasureToken = 0;
  let restoreScrollToken = 0;
  // The document for which a pending "scroll to end" request (LOG tail) should be
  // honored once its render pipeline finishes. Keyed by identity so a stale request
  // can never force a later, different document to the bottom.
  let pendingBottomDoc: RenderedDocument | null = null;

  // LOG & Tabular interactive state (v1.5.0)
  const isLogDoc = $derived(Boolean(doc && doc.format === 'plain-text' && isLogFileName(doc.fileName)));
  const isTabularDoc = $derived(
    Boolean(doc && (doc.format === 'tabular' || doc.format === 'xlsx')),
  );
  let logLevelFilter = $state<'all' | 'error' | 'warn' | 'info' | 'debug'>('all');
  let logKeyword = $state('');
  let logCounts = $state({ total: 0, error: 0, warn: 0, info: 0, debug: 0, visible: 0 });

  let tabColFilter = $state<number | 'all'>('all');
  let tabKeyword = $state('');
  let tabHeaders = $state<{ index: number; label: string }[]>([]);
  let tabSortCol = $state<number | null>(null);
  let tabSortDir = $state<'none' | 'asc' | 'desc'>('none');
  let tabCounts = $state({ total: 0, visible: 0 });
  let activeCellText = $state<string | null>(null);
  let activeCellEl: HTMLTableCellElement | null = null;
  let flashTimer: ReturnType<typeof setTimeout> | null = null;
  let prevInteractiveDocKey = '';
  let prevInteractiveArticleEl: HTMLElement | null = null;

  let saveTimer: ReturnType<typeof setTimeout> | null = null;
  let jumpSaveTimer: ReturnType<typeof setTimeout> | null = null;
  let noticeTimer: ReturnType<typeof setTimeout> | null = null;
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

  export async function preparePrintMermaid(targetTheme: ThemeMode): Promise<boolean> {
    if (!articleEl) return false;
    const hasMermaid =
      articleEl.querySelector('.reed-mermaid-block[data-mermaid-source]') !== null;
    if (!hasMermaid) return false;
    const targetArticle = articleEl;
    const token = ++themeRenderToken;
    await rerenderMermaidForTheme(
      targetArticle,
      targetTheme,
      () => token !== themeRenderToken || targetArticle !== articleEl,
      (media, element) => {
        openLightboxWithGallery(media, element);
      },
      onExportMermaidDiagram ? handleMermaidExportClick : undefined,
    );
    return true;
  }

  export async function restorePrintMermaid(originalTheme: ThemeMode): Promise<void> {
    if (!articleEl) return;
    const hasMermaid =
      articleEl.querySelector('.reed-mermaid-block[data-mermaid-source]') !== null;
    if (!hasMermaid) return;
    renderedForTheme = originalTheme;
    const targetArticle = articleEl;
    const token = ++themeRenderToken;
    await rerenderMermaidForTheme(
      targetArticle,
      originalTheme,
      () => token !== themeRenderToken || targetArticle !== articleEl,
      (media, element) => {
        openLightboxWithGallery(media, element);
      },
      onExportMermaidDiagram ? handleMermaidExportClick : undefined,
    );
  }

  function updatePagedViewportSize(): boolean {
    if (!viewportEl || printing) return false;
    const style = getComputedStyle(viewportEl);
    const padX =
      (Number.parseFloat(style.paddingLeft) || 0) + (Number.parseFloat(style.paddingRight) || 0);
    const padY =
      (Number.parseFloat(style.paddingTop) || 0) + (Number.parseFloat(style.paddingBottom) || 0);
    const nextW = Math.max(240, Math.floor(viewportEl.clientWidth - padX));
    const nextH = Math.max(minStageHeight, Math.floor(viewportEl.clientHeight - padY));
    if (Math.abs(nextW - pagedViewportW) > 1 || Math.abs(nextH - pagedViewportH) > 1) {
      pagedViewportW = nextW;
      pagedViewportH = nextH;
      return true;
    }
    return false;
  }

  async function syncPagedLayoutAndMeasure(preserveRatio = true): Promise<boolean> {
    if (!isPaginated || printing) return false;
    const token = ++pagedMeasureToken;
    const resized = updatePagedViewportSize();
    if (resized) {
      await tick();
      if (token !== pagedMeasureToken || !isPaginated || printing || !trackEl) {
        return false;
      }
    }
    measureSpreadCount(preserveRatio);
    // A bare resize (no quote locator) can change the number of pages without
    // a scroll event. Keep both the status text and the progress line in sync.
    if (preserveRatio && mobileMode && trackEl && doc) {
      onProgressChange(lastRatioBeforeLayout);
    }
    return true;
  }

  function measureSpreadCount(preserveRatio = true) {
    if (!isPaginated || !trackEl || !doc || printing) {
      if (!isPaginated) {
        totalSpreads = 1;
        currentSpreadIndex = 0;
      }
      return;
    }
    const stride = Math.max(1, pageStride);
    const prevRatio =
      preserveRatio && totalSpreads > 1
        ? currentSpreadIndex / Math.max(1, totalSpreads - 1)
        : lastRatioBeforeLayout;

    const trackRect = trackEl.getBoundingClientRect();
    let maxRight = trackEl.scrollWidth;
    if (sentinelEl) {
      const sentRelRight = sentinelEl.getBoundingClientRect().right - trackRect.left;
      if (Number.isFinite(sentRelRight) && sentRelRight > maxRight) {
        maxRight = sentRelRight;
      }
    }
    const nextTotal = androidComic
      ? Math.max(1, Math.ceil(trackEl.querySelectorAll('figure.cbz-page').length / effectiveColumns))
      : Math.max(1, Math.ceil((maxRight + colGap - 2) / stride));
    totalSpreads = nextTotal;
    const nextIndex = preserveRatio
      ? Math.min(nextTotal - 1, Math.max(0, Math.round(prevRatio * Math.max(0, nextTotal - 1))))
      : Math.min(nextTotal - 1, Math.max(0, currentSpreadIndex));
    currentSpreadIndex = nextIndex;
    lastRatioBeforeLayout = nextTotal > 1 ? nextIndex / (nextTotal - 1) : 0;
  }

  function scheduleMeasureSpreads(preserveRatio = true) {
    if (!isPaginated || printing) return;
    requestAnimationFrame(() => {
      if (!isPaginated || !trackEl || printing) return;
      measureSpreadCount(preserveRatio);
      const current = computeCurrentState();
      onProgressChange(current.scrollRatio);
      onActiveHeadingChange(current.activeHeadingId);
    });
  }

  let cancelTurn: (() => void) | undefined;

  function interruptTurn() {
    cancelTurn?.();
    cancelTurn = undefined;
  }

  $effect(() => {
    // A pending native snapshot belongs to this document, layout and mode only.
    void [doc, trackEl, androidTurnMode, cbzReadingMode, readingLayout, printing, pageStride, stageHeight];
    return interruptTurn;
  });

  function goToSpread(index: number, persist = true) {
    interruptTurn();
    applySpread(index, persist);
  }

  function applySpread(index: number, persist: boolean) {
    if (!isPaginated || !doc) return;
    // Explicit navigation supersedes the previous speech target. A speech
    // jump installs its new target after committing this spread.
    spokenBlock = null;
    restoreScrollToken += 1;
    const clamped = Math.min(Math.max(0, totalSpreads - 1), Math.max(0, Math.round(index)));
    currentSpreadIndex = clamped;
    // Track-relative coordinates already describe the destination, even before
    // Svelte updates the transform. Don't wait for a frame that can be cancelled.
    if (locationFrame !== null) cancelAnimationFrame(locationFrame);
    locationFrame = null;
    lastRatioBeforeLayout = totalSpreads > 1 ? clamped / (totalSpreads - 1) : 0;
    if (selectionPill) selectionPill = null;
    if (annotationPopover) annotationPopover = null;

    const current = computeCurrentState();
    onProgressChange(current.scrollRatio);
    onActiveHeadingChange(current.activeHeadingId);

    retained = positionFrom(current);
    if (!persist || !doc.path) return;
    const docPath = doc.path;
    const activeSectionIdx = doc.section?.index ?? null;
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      saveTimer = null;
      if (doc?.path !== docPath || (doc.section?.index ?? null) !== activeSectionIdx) return;
      const position = captureCurrentPosition();
      if (position) {
        retained = position;
        onPositionChange(docPath, position);
      }
    }, 240);
  }

  export function getMobilePages(): { page: number; total: number } | null {
    return mobileMode && isPaginated && doc && !printing
      ? { page: currentSpreadIndex + 1, total: totalSpreads }
      : null;
  }

  export function turnPage(delta: 1 | -1): void {
    stepPage(delta);
  }

  let touchStartInfo: {
    x: number;
    y: number;
    time: number;
    inScrollable: boolean;
    inLeftEdge: boolean;
    startBrightness: number;
    draggingBrightness: boolean;
  } | null = null;
  let cbzPinchState: { startDist: number; startScale: number; lastScale: number } | null = null;
  let cbzZoomScale = $state(1);
  let comicTapTimer: ReturnType<typeof setTimeout> | undefined;

  function clearComicTap() {
    clearTimeout(comicTapTimer);
    lastCbzTap = null;
  }

  $effect(() => {
    void [doc, cbzReadingMode, readingLayout, tapZoneMode];
    cbzPinchState = null;
    cbzZoomScale = androidComic ? comicScale : 1;
    return clearComicTap;
  });

  function zoomComic(scale: number, event: TouchEvent) {
    const target = event.target instanceof Element ? event.target : null;
    const scroller = isPaginated ? target?.closest('figure.cbz-page') : viewportEl;
    if (androidComic && scroller) {
      const rect = scroller.getBoundingClientRect();
      const a = event.touches[0] ?? event.changedTouches[0];
      const b = event.touches[1] ?? a;
      const dx = (a.clientX + b.clientX) / 2 - rect.left;
      const dy = (a.clientY + b.clientY) / 2 - rect.top;
      const factor = scale / cbzZoomScale;
      const left = (scroller.scrollLeft + dx) * factor - dx;
      const top = (scroller.scrollTop + dy) * factor - dy;
      void tick().then(() => {
        if (scroller.isConnected) {
          scroller.scrollLeft = left;
          scroller.scrollTop = top;
        }
      });
    }
    cbzZoomScale = scale;
  }

  function watchTouchMove(node: HTMLElement) {
    node.addEventListener('touchmove', handleTouchMove, { passive: false });
    return { destroy: () => node.removeEventListener('touchmove', handleTouchMove) };
  }
  let lastCbzTap: { x: number; y: number; time: number } | null = null;
  let brightnessHud = $state<string | null>(null);
  let brightnessHudTimer: ReturnType<typeof setTimeout> | null = null;

  function showBrightnessHud(val: number) {
    brightnessHud = `亮度 ${Math.round(val * 100)}%`;
    if (brightnessHudTimer) clearTimeout(brightnessHudTimer);
    brightnessHudTimer = setTimeout(() => {
      brightnessHud = null;
      brightnessHudTimer = null;
    }, 900);
  }

  $effect(() => () => {
    if (brightnessHudTimer) {
      clearTimeout(brightnessHudTimer);
      brightnessHudTimer = null;
    }
    clearMouseUpTimer();
  });

  function handleTouchStart(event: TouchEvent) {
    if (androidTurnMode && event.touches.length === 1 &&
        startsInBackGesture(event.touches[0].clientX, window.innerWidth, readerMetrics)) {
      touchStartInfo = null;
      return;
    }
    onUserManualScroll?.();
    if (mobileMode && isCbz && event.touches.length === 2) {
      clearComicTap();
      interruptTurn();
      touchStartInfo = null;
      const dist = Math.hypot(
        event.touches[0].clientX - event.touches[1].clientX,
        event.touches[0].clientY - event.touches[1].clientY,
      );
      if (dist > 10) {
        cbzPinchState = { startDist: dist, startScale: cbzZoomScale, lastScale: cbzZoomScale };
      }
      return;
    }
    if (!mobileMode && !isPaginated) return;
    if (event.touches.length !== 1) {
      touchStartInfo = null;
      return;
    }
    const touch = event.touches[0];
    const target = event.target instanceof Element ? event.target : null;
    const inScrollable =
      target?.closest('pre, table, .reed-mermaid-canvas, .reed-math-block, input, textarea, button, a, summary') !==
      null;
    const inLeftEdge =
      mobileMode &&
      edgeBrightnessGesture &&
      Boolean(onAdjustBrightness) &&
      !inScrollable &&
      isLeftEdgeBrightnessZone(touch.clientX, window.innerWidth);
    touchStartInfo = {
      x: touch.clientX,
      y: touch.clientY,
      time: Date.now(),
      inScrollable,
      inLeftEdge,
      startBrightness: currentBrightness ?? 0.6,
      draggingBrightness: false,
    };
  }

  function handleTouchMove(event: TouchEvent) {
    if (mobileMode && isCbz && cbzPinchState && event.touches.length === 2) {
      const dist = Math.hypot(
        event.touches[0].clientX - event.touches[1].clientX,
        event.touches[0].clientY - event.touches[1].clientY,
      );
      const next = clampPinchScale(
        cbzPinchState.startScale,
        cbzPinchState.startDist,
        dist,
        1.0,
        2.8,
      );
      cbzPinchState.lastScale = next;
      zoomComic(next, event);
      if (event.cancelable) event.preventDefault();
      return;
    }
    if (!touchStartInfo || !touchStartInfo.inLeftEdge || event.touches.length !== 1) return;
    const touch = event.touches[0];
    const dx = touch.clientX - touchStartInfo.x;
    const dy = touch.clientY - touchStartInfo.y;
    if (!touchStartInfo.draggingBrightness) {
      if (Math.abs(dy) > 16 && Math.abs(dy) > Math.abs(dx) * 1.5) {
        touchStartInfo.draggingBrightness = true;
      } else {
        return;
      }
    }
    const nextBrightness = computeEdgeBrightness(
      touchStartInfo.startBrightness,
      dy,
      window.innerHeight,
    );
    onAdjustBrightness?.(nextBrightness);
    showBrightnessHud(nextBrightness);
    event.preventDefault();
  }

  function handleTouchEnd(event: TouchEvent) {
    if (cbzPinchState && event.touches.length < 2) {
      cbzZoomScale = cbzPinchState.lastScale;
      cbzPinchState = null;
      if (androidComic) onComicScale?.(cbzZoomScale);
      return;
    }
    const start = touchStartInfo;
    touchStartInfo = null;
    if (!start || start.draggingBrightness || event.changedTouches.length !== 1) return;
    const sel = window.getSelection();
    if (sel && !sel.isCollapsed) return;

    const touch = event.changedTouches[0];
    const dx = touch.clientX - start.x;
    const dy = touch.clientY - start.y;
    const elapsed = Date.now() - start.time;
    const rtl = isCbz && cbzReadingMode === 'paged-rtl';

    if (!start.inScrollable && isPaginated && cbzZoomScale <= 1.05) {
      const swipe = classifyHorizontalSwipe(dx, dy, elapsed);
      if (swipe === 'next') {
        stepPage(rtl ? -1 : 1);
        return;
      }
      if (swipe === 'prev') {
        stepPage(rtl ? 1 : -1);
        return;
      }
    }

    if (mobileMode && Math.abs(dx) < 12 && Math.abs(dy) < 12 && elapsed < 300) {
      const target = event.target instanceof Element ? event.target : null;
      // A full-page table or code block may cover every point in the center zone.
      // Keep its drags and interactive cells local, but let a plain tap show the toolbar.
      if (start.inScrollable && (isTabularDoc || !target?.closest('table, pre'))) return;
      const zone = classifyTapZone(touch.clientX, touch.clientY, window.innerWidth, window.innerHeight, tapZoneMode);
      // Both sides advance in one-handed mode. Mirror only directional tap zones.
      const mirrorTap = rtl && tapZoneMode === 'standard';
      const turnByTap = () => {
        if (zone === 'next' || zone === 'prev') stepPage((zone === 'next') !== mirrorTap ? 1 : -1);
      };
      if (isCbz) {
        const now = Date.now();
        if (
          lastCbzTap &&
          now - lastCbzTap.time < 280 &&
          Math.hypot(touch.clientX - lastCbzTap.x, touch.clientY - lastCbzTap.y) < 28
        ) {
          clearComicTap();
          zoomComic(cbzZoomScale > 1.1 ? 1 : 1.8, event);
          if (androidComic) onComicScale?.(cbzZoomScale);
          return;
        }
        clearComicTap();
        lastCbzTap = { x: touch.clientX, y: touch.clientY, time: now };
        if (androidComic) {
          comicTapTimer = setTimeout(() => {
            if (zone === 'center') onTapCenter?.();
            else if (zone === 'next' || zone === 'prev') {
              if (isPaginated) turnByTap();
              else onTapCenter?.();
            }
            lastCbzTap = null;
          }, 280);
          return;
        }
      }
      if (target?.closest('a, button, input, textarea, select, summary, img, .reed-mermaid-canvas, .ann-float-pill, .ann-popover')) {
        return;
      }
      if (!isSecondary && hitTestAnnotationAtPoint(annotationRanges, touch.clientX, touch.clientY)) {
        return;
      }
      if (zone === 'center') {
        onTapCenter?.();
      } else if (!start.inScrollable && isPaginated) {
        turnByTap();
      }
    }
  }

  function stepPage(delta: 1 | -1) {
    if (!isPaginated || !doc) return;
    interruptTurn();
    const target = currentSpreadIndex + delta;
    if (target >= 0 && target < totalSpreads) {
      if (androidTurnMode && trackEl && !printing) {
        const book = doc;
        const from = currentSpreadIndex;
        cancelTurn = animatePageTurn({
          track: trackEl, mode: androidTurnMode, from, to: target, stride: pageStride,
          rtl: isCbz && cbzReadingMode === 'paged-rtl',
          commit: () => {
            if (doc === book && from === currentSpreadIndex && isPaginated && !printing) {
              applySpread(target, true);
            }
          },
        });
      } else {
        goToSpread(target, true);
      }
      return;
    }
    if (doc.section) {
      if (delta > 0 && doc.section.hasNext) {
        onSelectSection?.(doc.section.index + 1, null, 'start');
      } else if (delta < 0 && doc.section.hasPrev) {
        onSelectSection?.(doc.section.index - 1, null, 'end');
      }
    }
  }

  let spokenBlock: HTMLElement | null = null;

  function onCurrentSpread(target: Element | Range, trackLeft: number) {
    const left = trackLeft + currentSpreadIndex * pageStride;
    return Array.from(target.getClientRects()).some(rect =>
      rect.width > 0 && rect.height > 0 && rect.right > left && rect.left < left + stageWidth,
    );
  }

  function firstSpreadOf(target: Element | Range, trackLeft: number) {
    const relative = target.getBoundingClientRect().left - trackLeft;
    return Math.floor(Math.max(0, relative + 2) / Math.max(1, pageStride));
  }

  export function followSpeech(block: HTMLElement, behavior: ScrollBehavior) {
    if (!doc || printing || isSecondary || !articleEl?.contains(block)) return;
    scrollTargetToView(block, behavior);
    spokenBlock = isPaginated ? block : null;
  }

  function scrollTargetToView(rangeOrEl: Range | Element, speechBehavior?: ScrollBehavior) {
    if (!viewportEl) return;
    revealTarget(rangeOrEl instanceof Range ? rangeOrEl.startContainer : rangeOrEl);
    if (isPaginated && trackEl) {
      measureSpreadCount(false);
      const trackRect = trackEl.getBoundingClientRect();
      if (speechBehavior) {
        interruptTurn();
        // Do not jump back to the start of a long paragraph that already
        // has a fragment on the current spread.
        if (onCurrentSpread(rangeOrEl, trackRect.left)) return;
      }
      goToSpread(firstSpreadOf(rangeOrEl, trackRect.left), true);
      return;
    }
    restoreScrollToken += 1;
    if (rangeOrEl instanceof Range) {
      scrollRangeIntoCenter(viewportEl, rangeOrEl);
    } else {
      rangeOrEl.scrollIntoView({ behavior: speechBehavior ?? 'smooth', block: 'center' });
    }
  }

  function handlePagedScrollReset(event: Event) {
    if (!isPaginated) return;
    const el = event.currentTarget as HTMLElement | null;
    if (!el) return;
    if (el.scrollLeft !== 0) {
      el.scrollLeft = 0;
    }
    if (el.scrollTop !== 0) {
      el.scrollTop = 0;
    }
  }

  function canScrollInner(el: HTMLElement | null, deltaX: number, deltaY: number): boolean {
    let cur: HTMLElement | null = el;
    while (cur && cur !== articleEl && cur !== trackEl) {
      const style = getComputedStyle(cur);
      const overflowX = style.overflowX;
      const overflowY = style.overflowY;
      if (
        (overflowX === 'auto' || overflowX === 'scroll') &&
        cur.scrollWidth > cur.clientWidth + 1 &&
        Math.abs(deltaX) > Math.abs(deltaY)
      ) {
        if (deltaX > 0 && cur.scrollLeft + cur.clientWidth < cur.scrollWidth - 1) return true;
        if (deltaX < 0 && cur.scrollLeft > 1) return true;
      }
      if (
        (overflowY === 'auto' || overflowY === 'scroll') &&
        cur.scrollHeight > cur.clientHeight + 1 &&
        Math.abs(deltaY) >= Math.abs(deltaX)
      ) {
        if (deltaY > 0 && cur.scrollTop + cur.clientHeight < cur.scrollHeight - 1) return true;
        if (deltaY < 0 && cur.scrollTop > 1) return true;
      }
      cur = cur.parentElement;
    }
    return false;
  }

  function handlePagedWheel(event: WheelEvent) {
    if (Math.abs(event.deltaY) >= 4 || Math.abs(event.deltaX) >= 4) {
      onUserManualScroll?.();
    }
    if (!isPaginated || !doc || printing || event.ctrlKey || event.metaKey) return;
    const target = event.target instanceof HTMLElement ? event.target : null;
    if (target?.closest('.ann-popover, .ann-float-pill')) return;
    if (canScrollInner(target, event.deltaX, event.deltaY)) return;
    const primary = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
    if (Math.abs(primary) < 8) return;
    event.preventDefault();
    const now = Date.now();
    if (now - lastWheelFlipAt < 180) return;
    lastWheelFlipAt = now;
    stepPage(primary > 0 ? 1 : -1);
  }

  function collectArticleGallery(): { items: LightboxMedia[]; elements: Element[] } {
    if (!articleEl) return { items: [], elements: [] };
    const nodes = Array.from(articleEl.querySelectorAll('img[src], .reed-mermaid-block'));
    const items: LightboxMedia[] = [];
    const elements: Element[] = [];

    for (const node of nodes) {
      if (node instanceof HTMLImageElement && node.currentSrc) {
        items.push({
          kind: 'image',
          src: node.currentSrc,
          alt: node.alt || '图片预览',
        });
        elements.push(node);
      } else if (node.classList.contains('reed-mermaid-block')) {
        const svgEl = node.querySelector('svg');
        if (!svgEl) continue;
        let svgHtml = svgEl.outerHTML;
        const origId = svgEl.getAttribute('id');
        if (origId) {
          svgHtml = svgHtml.replaceAll(origId, `${origId}-lb`);
        }
        items.push({
          kind: 'svg',
          svgHtml,
          title: 'Mermaid 图表',
          source: (node as HTMLElement).dataset.mermaidSource ?? undefined,
        });
        elements.push(node);
      }
    }
    return { items, elements };
  }

  function openLightboxWithGallery(media: LightboxMedia, originEl?: Element | null): void {
    const { items, elements } = collectArticleGallery();
    let idx = originEl ? elements.indexOf(originEl) : -1;
    if (idx < 0) {
      idx = items.findIndex((item) =>
        item.kind === 'image' && media.kind === 'image'
          ? item.src === media.src
          : item.kind === 'svg' &&
            media.kind === 'svg' &&
            item.source !== undefined &&
            item.source === media.source,
      );
    }
    if (idx >= 0 && items.length > 0) {
      lightboxGallery = items;
      lightboxIndex = idx;
      lightboxMedia = items[idx];
    } else {
      lightboxGallery = [media];
      lightboxIndex = 0;
      lightboxMedia = media;
    }
  }

  function handleMermaidExportClick(format: 'svg' | 'png', svgHtml: string, source: string): void {
    if (!onExportMermaidDiagram) return;
    void onExportMermaidDiagram(format, svgHtml, source);
  }

  export function openImageLightbox(media: LightboxMedia): void {
    openLightboxWithGallery(media, null);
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
      scrollTargetToView(findRanges[0]);
    }
    return { total: findRanges.length, current: 0 };
  }

  export function restoreScrollToCheckpoint(pos: ReadingPosition): void {
    void restoreScrollPosition(pos).then(rememberLocation);
  }

  export function seekToProgress(ratio: number): void {
    const safe = Math.min(1, Math.max(0, Number.isFinite(ratio) ? ratio : 0));
    if (isPaginated && trackEl) {
      measureSpreadCount(false);
      const targetSpread = Math.round(safe * Math.max(0, totalSpreads - 1));
      goToSpread(targetSpread, true);
      return;
    }
    if (!viewportEl) return;
    const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
    viewportEl.scrollTop = Math.round(safe * maxScroll);
    onProgressChange(safe);
  }

  export function stepFind(delta: 1 | -1): { total: number; current: number } {
    if (!viewportEl || findRanges.length === 0) {
      return { total: 0, current: -1 };
    }
    activeFindIndex = wrapMatchIndex(activeFindIndex, delta, findRanges.length);
    const activeRange = findRanges[activeFindIndex];
    setHighlightRanges(findRanges, activeRange);
    scrollTargetToView(activeRange);
    return { total: findRanges.length, current: activeFindIndex };
  }

  export function jumpToSearchHit(
    line: number,
    query: string,
    caseSensitive: boolean,
  ): { total: number; current: number } {
    if (!articleEl || !viewportEl) {
      return { total: 0, current: -1 };
    }
    if (query) {
      findRanges = collectTextRanges(articleEl, query, caseSensitive);
      if (findRanges.length > 0) {
        let bestIdx = 0;
        let bestDist = Number.POSITIVE_INFINITY;
        for (let i = 0; i < findRanges.length; i += 1) {
          const container = findRanges[i].startContainer;
          const el = container instanceof Element ? container : container.parentElement;
          const pos = parseSourcePos(el);
          if (pos) {
            const dist =
              line >= pos.startLine && line <= pos.endLine
                ? 0
                : Math.min(Math.abs(line - pos.startLine), Math.abs(line - pos.endLine));
            if (dist < bestDist) {
              bestDist = dist;
              bestIdx = i;
            }
          }
        }
        activeFindIndex = bestIdx;
        setHighlightRanges(findRanges, findRanges[bestIdx]);
        scrollTargetToView(findRanges[bestIdx]);
        return { total: findRanges.length, current: bestIdx };
      }
    }
    clearFind();
    const targetEl = findElementForSourceLine(articleEl, line);
    if (targetEl) {
      scrollTargetToView(targetEl);
    }
    return { total: 0, current: -1 };
  }

  export function extractCurrentSelectionAnchor(): AnnotationAnchor | null {
    if (!articleEl || !doc) return null;
    const sel = window.getSelection();
    if (!sel) return null;
    return extractSelectionAnchor(articleEl, sel, doc);
  }

  function clampFloatingPos(
    rect: DOMRect,
    width: number,
    height: number,
    preferBelow = false,
  ): { x: number; y: number } {
    if (!paneEl) {
      return { x: Math.max(8, rect.left), y: Math.max(8, rect.bottom + 8) };
    }
    const paneRect = paneEl.getBoundingClientRect();
    let x = rect.left - paneRect.left + rect.width / 2 - width / 2;
    x = Math.max(10, Math.min(x, Math.max(10, paneRect.width - width - 10)));
    let y = preferBelow
      ? rect.bottom - paneRect.top + 8
      : rect.top - paneRect.top - height - 8;
    if (!preferBelow && y < 10) {
      y = rect.bottom - paneRect.top + 8;
    }
    if (preferBelow && y + height > paneRect.height - 10) {
      y = Math.max(10, rect.top - paneRect.top - height - 8);
    }
    const maxY = Math.max(10, paneRect.height - height - 10);
    return { x, y: Math.max(10, Math.min(y, maxY)) };
  }

  export function openNoteComposerForSelection(
    preAnchor?: AnnotationAnchor,
    preRect?: DOMRect,
  ): void {
    if (!articleEl || !doc) return;
    let anchor = preAnchor ?? null;
    let rect = preRect ?? null;
    if (!anchor || !rect) {
      const sel = window.getSelection();
      if (!sel || sel.isCollapsed || sel.rangeCount === 0) return;
      anchor = anchor ?? extractSelectionAnchor(articleEl, sel, doc);
      rect = rect ?? sel.getRangeAt(0).getBoundingClientRect();
    }
    if (!anchor) return;
    const pos = clampFloatingPos(rect, 286, 196, true);
    selectionPill = null;
    annotationPopover = {
      mode: 'create',
      x: pos.x,
      y: pos.y,
      annotationId: null,
      anchor,
      color: 'yellow',
      note: '',
    };
    void tick().then(() => popoverNoteEl?.focus());
  }

  export function jumpToAnnotation(annotationId: string): boolean {
    if (!viewportEl) return false;
    const range = annotationRanges.get(annotationId);
    if (!range) return false;
    scrollTargetToView(range);
    return true;
  }

  function clearMouseUpTimer() {
    if (mouseUpTimer) {
      clearTimeout(mouseUpTimer);
      mouseUpTimer = null;
    }
  }

  function closeAnnotationOverlays() {
    clearMouseUpTimer();
    selectionPill = null;
    annotationPopover = null;
  }

  async function quickHighlightSelection(color: HighlightColor) {
    if (!selectionPill) return;
    const { anchor } = selectionPill;
    selectionPill = null;
    window.getSelection()?.removeAllRanges();
    await onCreateAnnotation?.(anchor, color, '');
  }

  function openComposerFromPill() {
    if (!selectionPill) return;
    const anchor = selectionPill.anchor;
    const pos = clampFloatingPos(selectionPill.rect, 286, 196, true);
    selectionPill = null;
    annotationPopover = {
      mode: 'create',
      x: pos.x,
      y: pos.y,
      annotationId: null,
      anchor,
      color: 'yellow',
      note: '',
    };
    void tick().then(() => popoverNoteEl?.focus());
  }

  async function savePopover() {
    if (!annotationPopover) return;
    const current = annotationPopover;
    annotationPopover = null;
    if (current.mode === 'create') {
      window.getSelection()?.removeAllRanges();
      await onCreateAnnotation?.(current.anchor, current.color, current.note);
    } else if (current.annotationId) {
      onUpdateAnnotation?.(current.annotationId, current.color, current.note);
    }
  }

  function handlePopoverKeyDown(event: KeyboardEvent) {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      annotationPopover = null;
      return;
    }
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      void savePopover();
    }
  }

  function handleArticleMouseUp(event: MouseEvent) {
    if (androidSelection) return;
    if (event.button !== 0 || !articleEl || !doc || !onCreateAnnotation) return;
    const target = event.target instanceof Element ? event.target : null;
    if (target?.closest('.ann-float-pill, .ann-popover')) return;
    clearMouseUpTimer();
    mouseUpTimer = setTimeout(() => {
      mouseUpTimer = null;
      if (!articleEl || !doc) return;
      const sel = window.getSelection();
      if (!sel || sel.isCollapsed || sel.rangeCount === 0) {
        selectionPill = null;
        return;
      }
      const anchor = extractSelectionAnchor(articleEl, sel, doc);
      if (!anchor) {
        selectionPill = null;
        return;
      }
      const rect = sel.getRangeAt(0).getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) {
        selectionPill = null;
        return;
      }
      const pos = clampFloatingPos(rect, 218, 36, false);
      annotationPopover = null;
      selectionPill = {
        x: pos.x,
        y: pos.y,
        rect,
        anchor,
        text: sel.toString(),
      };
    }, 10);
  }

  function clearPendingTimers() {
    if (locationFrame !== null) cancelAnimationFrame(locationFrame);
    locationFrame = null;
    if (saveTimer) {
      clearTimeout(saveTimer);
      saveTimer = null;
    }
    if (jumpSaveTimer) {
      clearTimeout(jumpSaveTimer);
      jumpSaveTimer = null;
    }
    if (blockFlashTimer !== null) {
      clearTimeout(blockFlashTimer);
      blockFlashTimer = null;
    }
    if (flashTimer !== null) {
      clearTimeout(flashTimer);
      flashTimer = null;
    }
  }

  function articleHeadings() {
    if (!articleEl || !doc) return;
    return headings ??= indexHeadings(articleEl, doc.toc, doc.section?.index);
  }

  function resolveHeadingElement(id: string): HTMLElement | null {
    return id ? articleHeadings()?.resolve(id) ?? null : null;
  }

  function applyScrollToBottom(): void {
    if (!viewportEl || !doc || printing) return;
    if (isPaginated) {
      if (!trackEl) return;
      const myToken = ++restoreScrollToken;
      void (async () => {
        const ok = await syncPagedLayoutAndMeasure(false);
        if (!ok || myToken !== restoreScrollToken || !trackEl || !isPaginated || !doc) return;
        goToSpread(Math.max(0, totalSpreads - 1), true);
      })();
      return;
    }
    suppressScrollUntil = Date.now() + 180;
    viewportEl.scrollTop = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
    const current = computeCurrentState();
    onProgressChange(current.scrollRatio);
    onActiveHeadingChange(current.activeHeadingId);
  }

  export function scrollToBottom(): void {
    if (!doc || printing) return;
    // Remember the intent for this document so a still-running render pipeline
    // consumes it after the render settles instead of resetting to the top.
    pendingBottomDoc = doc;
    if (renderReadyForDoc === doc) {
      applyScrollToBottom();
    }
  }

  export function jumpToSourceLine(line: number, instant = false): void {
    if (!articleEl || !viewportEl || !Number.isFinite(line) || line < 1) return;
    const el = findElementForSourceLine(articleEl, Math.round(line));
    if (!el) return;
    restoreScrollToken += 1;
    clearPendingTimers();
    revealTarget(el);
    if (isPaginated && trackEl) {
      scrollTargetToView(el);
    } else if (instant) {
      suppressScrollUntil = Date.now() + 260;
      el.scrollIntoView({ behavior: 'auto', block: 'center' });
    } else {
      el.scrollIntoView({ behavior: 'smooth', block: 'center' });
    }
    el.classList.remove('reed-line-flash');
    void (el as HTMLElement).offsetWidth;
    el.classList.add('reed-line-flash');
    if (flashTimer) clearTimeout(flashTimer);
    flashTimer = setTimeout(() => {
      el.classList.remove('reed-line-flash');
      flashTimer = null;
    }, 1800);
  }

  function computeCurrentState(): {
    scrollTop: number;
    scrollRatio: number;
    activeHeadingId: string | null;
  } {
    if (!viewportEl || !doc) {
      return { scrollTop: 0, scrollRatio: 0, activeHeadingId: null };
    }

    const index = doc.toc.length ? articleHeadings() : undefined;

    if (isPaginated && trackEl) {
      const scrollRatio =
        totalSpreads > 1
          ? Math.min(1, Math.max(0, currentSpreadIndex / (totalSpreads - 1)))
          : 0;
      const trackRect = trackEl.getBoundingClientRect();
      const spreadRightLimit = (currentSpreadIndex + 1) * pageStride - colGap / 2;
      const activeHeadingId = index?.at(trackRect.left + spreadRightLimit, true) ?? null;
      return { scrollTop: 0, scrollRatio, activeHeadingId };
    }

    const scrollTop = viewportEl.scrollTop;
    const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
    const scrollRatio = maxScroll > 0 ? Math.min(1, Math.max(0, scrollTop / maxScroll)) : 0;

    const viewportTop = viewportEl.getBoundingClientRect().top;
    const activeHeadingId = index?.at(viewportTop + 48, false) ?? null;
    return { scrollTop, scrollRatio, activeHeadingId };
  }

  export function captureCurrentPosition(): ReadingPosition | null {
    if (!viewportEl || !doc) return null;
    return positionFrom(computeCurrentState());
  }

  function positionFrom(current: ReturnType<typeof computeCurrentState>): ReadingPosition | null {
    if (!viewportEl || !doc) return null;
    return {
      locator: captureLocator(readingBlocks(), viewportEl, pageGeometry(), doc.section, current.scrollRatio),
      scrollTop: current.scrollTop,
      scrollRatio: current.scrollRatio,
      activeHeadingId: current.activeHeadingId,
      sectionIndex: doc.section?.index ?? null,
      sectionTotal: doc.section?.total ?? null,
      updatedAt: Math.floor(Date.now() / 1000),
    };
  }

  export function getArticleElement(): HTMLElement | null {
    return articleEl;
  }

  export function scrollByPixels(dy: number): boolean {
    if (!viewportEl || isPaginated || printing || !doc) return false;
    const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
    if (maxScroll <= 0) return false;
    const next = Math.min(maxScroll, Math.max(0, viewportEl.scrollTop + dy));
    if (next <= viewportEl.scrollTop + 0.01 && dy > 0 && viewportEl.scrollTop >= maxScroll - 1) {
      return false;
    }
    viewportEl.scrollTop = next;
    return next < maxScroll - 1;
  }

  let blockFlashTimer: ReturnType<typeof setTimeout> | null = null;

  function resolveBlockElement(blockId: string): HTMLElement | null {
    if (!articleEl || !blockId) return null;
    const candidates = articleEl.querySelectorAll<HTMLElement>('[data-block-id]');
    for (const el of candidates) {
      if (el.getAttribute('data-block-id') === blockId) {
        return el;
      }
    }
    return null;
  }

  export function jumpToBlock(blockId: string, instant = false): boolean {
    const el = resolveBlockElement(blockId);
    if (!el || !viewportEl) return false;

    restoreScrollToken += 1;
    clearPendingTimers();
    revealTarget(el);

    if (isPaginated && trackEl) {
      void (async () => {
        const ok = await syncPagedLayoutAndMeasure(false);
        if (!ok || !trackEl || !isPaginated) return;
        const trackRect = trackEl.getBoundingClientRect();
        const relLeft = el.getBoundingClientRect().left - trackRect.left;
        const spreadIdx = Math.floor(Math.max(0, relLeft + 2) / Math.max(1, pageStride));
        goToSpread(spreadIdx, true);
      })();
    } else if (instant) {
      suppressScrollUntil = Date.now() + 260;
      el.scrollIntoView({ behavior: 'auto', block: 'center' });
    } else {
      el.scrollIntoView({ behavior: 'smooth', block: 'center' });
    }

    el.classList.remove('reed-block-flash');
    void el.offsetWidth;
    el.classList.add('reed-block-flash');
    if (blockFlashTimer !== null) clearTimeout(blockFlashTimer);
    blockFlashTimer = setTimeout(() => {
      el.classList.remove('reed-block-flash');
      blockFlashTimer = null;
    }, 2000);
    return true;
  }

  export function jumpToHeading(id: string, instant = false): void {
    const headingEl = resolveHeadingElement(id);
    if (!headingEl || !viewportEl) return;

    restoreScrollToken += 1;
    clearPendingTimers();
    revealTarget(headingEl);
    if (isPaginated && trackEl) {
      void (async () => {
        const ok = await syncPagedLayoutAndMeasure(false);
        if (!ok || !trackEl || !isPaginated) return;
        const trackRect = trackEl.getBoundingClientRect();
        const relLeft = headingEl.getBoundingClientRect().left - trackRect.left;
        const spreadIdx = Math.floor(Math.max(0, relLeft + 2) / Math.max(1, pageStride));
        goToSpread(spreadIdx, true);
        onActiveHeadingChange(id);
      })();
      return;
    }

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

  function restoreScrollPosition(pos: ReadingPosition | null, toBottom = false, reflow = false): Promise<void> {
    if (!viewportEl || !doc) return Promise.resolve();

    clearPendingTimers();
    suppressScrollUntil = Date.now() + 180;
    const sameSection =
      !doc.section ||
      pos?.sectionIndex == null ||
      pos.sectionIndex === doc.section.index;
    const locator = toBottom ? null : pos?.locator;
    const target = locator?.exact
      ? (reflow ? reflowParagraph : findParagraph)(readingBlocks(), locator)
      : null;
    const ratio = pos && (sameSection || locator) ? fallbackRatio(pos, doc.section) : 0;
    if (!reflow || toBottom || !isPaginated) spokenBlock = null;
    if (!reflow || toBottom) {
      const lostSection = !!locator?.sectionId && !doc.section?.sectionIds?.includes(locator.sectionId);
      missingQuote = locator && !target && (locator.exact || lostSection) && !isSecondary
        ? locator.exact : null;
    }
    if (target) revealTarget(target);

    if (isPaginated && trackEl) {
      // Reflow can separate a spoken paragraph from the top of its old page.
      // Never pull the reader back if they have paged away from the highlight.
      const speaking = spokenBlock && articleEl?.contains(spokenBlock) &&
        onCurrentSpread(spokenBlock, trackEl.getBoundingClientRect().left) ? spokenBlock : null;
      const myRestore = ++restoreScrollToken;
      return (async () => {
        const ok = await syncPagedLayoutAndMeasure(false);
        if (!ok || myRestore !== restoreScrollToken || !trackEl || !isPaginated || !doc) return;
        if (toBottom) {
          currentSpreadIndex = Math.max(0, totalSpreads - 1);
        } else if (target && locator && viewportEl) {
          currentSpreadIndex = Math.min(totalSpreads - 1, paragraphOffset(target, locator, viewportEl, pageGeometry()));
        } else {
          currentSpreadIndex = Math.round(ratio * Math.max(0, totalSpreads - 1));
        }
        if (speaking && speaking === spokenBlock) {
          const left = trackEl.getBoundingClientRect().left;
          if (!onCurrentSpread(speaking, left)) {
            currentSpreadIndex = Math.min(totalSpreads - 1, firstSpreadOf(speaking, left));
          }
          // Stop removes the highlight before the dock disappears. Commit
          // the page containing that last fragment once, then release it.
          if (!speaking.classList.contains(SPEAKING_CLASS)) {
            goToSpread(currentSpreadIndex);
            return;
          }
        }
        lastRatioBeforeLayout = totalSpreads > 1 ? currentSpreadIndex / (totalSpreads - 1) : 0;
        const current = computeCurrentState();
        onProgressChange(current.scrollRatio);
        onActiveHeadingChange(toBottom || target ? current.activeHeadingId : (pos?.activeHeadingId ?? current.activeHeadingId));
      })();
    }

    const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);

    if (toBottom) {
      viewportEl.scrollTop = maxScroll;
    } else if (target && locator) {
      viewportEl.scrollTop = Math.min(maxScroll, paragraphOffset(target, locator, viewportEl, null));
    } else if (pos && (sameSection || locator)) {
      if (maxScroll > 0 && (ratio > 0 || locator)) {
        viewportEl.scrollTop = ratio * maxScroll;
      } else if (pos.scrollTop > 0) {
        viewportEl.scrollTop = Math.min(pos.scrollTop, maxScroll);
      } else {
        viewportEl.scrollTop = 0;
      }
    } else {
      viewportEl.scrollTop = 0;
    }

    const current = computeCurrentState();
    onProgressChange(current.scrollRatio);
    onActiveHeadingChange(toBottom || target ? current.activeHeadingId : (pos?.activeHeadingId ?? current.activeHeadingId));
    return Promise.resolve();
  }

  // A font, layout or variant change can rebuild the article before a
  // debounced turn is saved. Flush that turn while the old DOM is still live.
  $effect.pre(() => {
    void [typographyKey, readingLayout, chineseVariant];
    const book = doc;
    untrack(() => {
      if (!book || book !== renderedBook || printing) return;
      if (locationFrame !== null && prevReadingLayout === readingLayout) rememberLocation();
      if (saveTimer && retained && book.path) {
        clearTimeout(saveTimer);
        saveTimer = null;
        onPositionChange(book.path, retained);
      }
    });
  });

  $effect(() => {
    const currentDoc = doc;
    const activeVariant = chineseVariant;
    return untrack(() => renderArticle(currentDoc, activeVariant));
  });

  function renderArticle(currentDoc: RenderedDocument | null, activeVariant: ChineseVariant) {
    const reflow = currentDoc !== null && currentDoc === renderedBook && !!retained;
    const pos = reflow ? retained : initialPosition;
    renderedBook = currentDoc;
    spokenBlock = null;
    if (!reflow) {
      retained = null;
      missingQuote = null;
    }
    blocks = headings = undefined;
    const activeTheme = untrack(() => theme);

    clearPendingTimers();
    lightboxMedia = null;
    lightboxGallery = [];
    lightboxIndex = 0;
    frontMatterExpanded = false;
    closeAnnotationOverlays();
    annotationRanges = new Map();
    renderReadyForDoc = null;
    if (pendingBottomDoc && pendingBottomDoc !== currentDoc) {
      pendingBottomDoc = null;
    }
    lastAppliedArticleEl = null;
    lastAppliedAnnotationsRef = null;
    lastAppliedActiveId = null;
    if (!currentDoc) {
      suppressScrollUntil = 0;
      renderedForTheme = null;
      if (!isSecondary) {
        clearAnnotationHighlights();
      }
      onProgressChange(0);
      onActiveHeadingChange(null);
      return;
    }

    suppressScrollUntil = Number.POSITIVE_INFINITY;
    let cancelled = false;
    const cleanups: (() => void)[] = [];
    renderedForTheme = activeTheme;
    (async () => {
      try {
        await tick();
        if (cancelled || !articleEl) return;
        await runRenderPipeline(articleEl, currentDoc, {
        isCancelled: () => cancelled,
        theme: activeTheme,
        chineseVariant: activeVariant,
        annotations: isSecondary ? undefined : untrack(() => annotations),
        activeAnnotationId: isSecondary ? null : untrack(() => activeAnnotationId),
        onAnnotationsResolved: isSecondary
          ? undefined
          : (res) => {
              if (cancelled) return;
              annotationRanges = res.rangeMap;
              lastAppliedArticleEl = articleEl;
              lastAppliedAnnotationsRef = untrack(() => annotations);
              lastAppliedActiveId = untrack(() => activeAnnotationId);
              onOrphanedAnnotationsChange?.(res.orphanedIds);
            },
        onInspectMedia: (media, element) => {
          openLightboxWithGallery(media, element);
        },
        onExportMermaid: onExportMermaidDiagram ? handleMermaidExportClick : undefined,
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
          (media, element) => {
            openLightboxWithGallery(media, element);
          },
          onExportMermaidDiagram ? handleMermaidExportClick : undefined,
        );
        if (cancelled) return;
      }

      const imgs = Array.from(articleEl.querySelectorAll('img'));
      for (const img of imgs) {
        if (!img.complete) {
          const onImgDone = () => {
            if (!cancelled && isPaginated) {
              scheduleMeasureSpreads(true);
            }
          };
          img.addEventListener('load', onImgDone, { once: true });
          img.addEventListener('error', onImgDone, { once: true });
          cleanups.push(() => {
            img.removeEventListener('load', onImgDone);
            img.removeEventListener('error', onImgDone);
          });
        }
      }

        // Early scroll/resize events may have queried the unfinished DOM.
        blocks = headings = undefined;
        renderReadyForDoc = currentDoc;
        requestAnimationFrame(() => {
          if (cancelled) {
            if (!Number.isFinite(suppressScrollUntil)) suppressScrollUntil = 0;
            return;
          }
          // Any jump/restore path must leave a finite suppression window behind.
          if (!Number.isFinite(suppressScrollUntil)) {
            suppressScrollUntil = Date.now() + 180;
          }
          const jump = isSecondary ? null : untrack(() => pendingJumpTarget);
          if (jump) {
            onPendingJumpHandled?.(jump.token);
            if (jump.blockId && jumpToBlock(jump.blockId, true)) {
              if (!isSecondary) onRenderReady?.();
              return;
            }
            if (jump.id && resolveHeadingElement(jump.id)) {
              if (viewportEl) {
                viewportEl.scrollTop = 0;
              }
              jumpToHeading(jump.id, true);
              if (!isSecondary) onRenderReady?.();
              return;
            }
            if (jump.line && jump.line >= 1) {
              jumpToSourceLine(jump.line, true);
              if (!isSecondary) onRenderReady?.();
              return;
            }
          }
          const wantBottom = pendingBottomDoc === currentDoc;
          if (wantBottom) pendingBottomDoc = null;
          void restoreScrollPosition(pos, wantBottom, reflow).then(() => {
            if (!cancelled) rememberLocation();
            if (!cancelled && !isSecondary) {
              onRenderReady?.();
            }
          });
        });
      } finally {
        // Never leave the scroll suppression locked at Infinity, even when the
        // pipeline exits early or a jump target cannot be resolved.
        if (!Number.isFinite(suppressScrollUntil)) {
          suppressScrollUntil = Date.now() + 180;
        }
      }
    })();

    return () => {
      cancelled = true;
      themeRenderToken += 1;
      clearMouseUpTimer();
      clearPendingTimers();
      if (!isSecondary) {
        clearFind();
      }
      suppressScrollUntil = 0;
      for (const cleanup of cleanups) {
        cleanup();
      }
    };
  }

  // A toggle changes layout order without changing the full-text index.
  $effect(() => {
    const el = articleEl;
    const readyDoc = renderReadyForDoc;
    if (!el || !readyDoc || readyDoc !== doc) return;
    const onToggle = () => {
      invalidateLayout();
      if (!isPaginated || printing) return;
      void tick().then(() => {
        if (isPaginated && !printing) {
          scheduleMeasureSpreads(true);
        }
      });
    };
    el.addEventListener('toggle', onToggle, true);
    return () => el.removeEventListener('toggle', onToggle, true);
  });

  $effect(() => {
    if (isSecondary) return;
    const currentDoc = doc;
    const list = annotations;
    const activeId = activeAnnotationId;
    const el = articleEl;
    if (!currentDoc || renderReadyForDoc !== currentDoc || !el) return;
    if (
      el === lastAppliedArticleEl &&
      list === lastAppliedAnnotationsRef &&
      activeId === lastAppliedActiveId
    ) {
      return;
    }
    const res = applyAnnotationHighlights(
      el,
      list,
      currentDoc.section?.index ?? null,
      activeId,
    );
    lastAppliedArticleEl = el;
    lastAppliedAnnotationsRef = list;
    lastAppliedActiveId = activeId;
    annotationRanges = res.rangeMap;
    onOrphanedAnnotationsChange?.(res.orphanedIds);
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
      (media, element) => {
        openLightboxWithGallery(media, element);
      },
      onExportMermaidDiagram ? handleMermaidExportClick : undefined,
    ).then(() => {
      if (token === themeRenderToken && isPaginated && !printing) {
        scheduleMeasureSpreads(true);
      }
    });
  });

  $effect(() => {
    const nextKey = typographyKey;
    const nextLayout = readingLayout;
    const currentDoc = doc;
    const isReady = currentDoc !== null && renderReadyForDoc === currentDoc;
    if (!isReady || printing) {
      prevTypographyKey = nextKey;
      prevReadingLayout = nextLayout;
      return;
    }
    if (nextKey === prevTypographyKey && nextLayout === prevReadingLayout) return;
    invalidateLayout();

    const savedRatio = untrack(() => {
      if (prevReadingLayout !== 'scroll') {
        return totalSpreads > 1 ? currentSpreadIndex / (totalSpreads - 1) : 0;
      }
      if (viewportEl) {
        const maxS = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
        return maxS > 0 ? viewportEl.scrollTop / maxS : 0;
      }
      return 0;
    });
    prevTypographyKey = nextKey;
    prevReadingLayout = nextLayout;
    lastRatioBeforeLayout = savedRatio;

    if (retained?.locator) {
      const saved = retained;
      const token = ++restoreScrollToken;
      annotationPopover = null;
      void tick().then(() => {
        if (!printing && currentDoc === doc && token === restoreScrollToken) void restoreScrollPosition(saved, false, true);
      });
      return;
    }

    if (nextLayout === 'scroll') {
      totalSpreads = 1;
      currentSpreadIndex = 0;
      if (annotationPopover) annotationPopover = null;
      void tick().then(() => {
        if (!viewportEl || printing) return;
        const maxS = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
        viewportEl.scrollTop = savedRatio * maxS;
        const cur = computeCurrentState();
        onProgressChange(cur.scrollRatio);
        onActiveHeadingChange(cur.activeHeadingId);
      });
    } else {
      if (annotationPopover) annotationPopover = null;
      void tick().then(async () => {
        if (printing) return;
        const ok = await syncPagedLayoutAndMeasure(true);
        if (!ok || printing) return;
        const cur = computeCurrentState();
        onProgressChange(cur.scrollRatio);
        onActiveHeadingChange(cur.activeHeadingId);
      });
    }
  });

  // Attach ResizeObserver whenever `viewportEl` mounts/changes (e.g. empty start or PDF -> Markdown).
  $effect(() => {
    const el = viewportEl;
    if (!el || typeof ResizeObserver === 'undefined') return;
    let resizeRaf: number | null = null;
    let width = el.clientWidth;
    let height = el.clientHeight;
    const resizeObserver = new ResizeObserver(() => {
      if (printing || !el.clientWidth || !el.clientHeight) return;
      if (width === el.clientWidth && height === el.clientHeight) return;
      width = el.clientWidth;
      height = el.clientHeight;
      interruptTurn();
      const currentDoc = doc;
      const token = restoreScrollToken;
      if (resizeRaf !== null) cancelAnimationFrame(resizeRaf);
      resizeRaf = requestAnimationFrame(() => {
        resizeRaf = null;
        if (printing || currentDoc !== doc || token !== restoreScrollToken) return;
        const saved = retained;
        if (saved && (saved.locator || (isPaginated && spokenBlock))) {
          // Restoring clears the debounce timer. Flush an actual page turn first
          // so toggling the toolbar immediately afterwards cannot lose that turn.
          if (saveTimer && currentDoc?.path) onPositionChange(currentDoc.path, saved);
          invalidateLayout();
          void restoreScrollPosition(saved, false, true);
        } else if (isPaginated) void syncPagedLayoutAndMeasure(true);
      });
    });
    resizeObserver.observe(el);
    if (isPaginated && !printing) {
      // The observer follows the viewport, not the dimensions it writes. A second
      // ratio-based measurement during tick() would cancel the paragraph restore.
      untrack(() => void syncPagedLayoutAndMeasure(true));
    }
    return () => {
      if (resizeRaf !== null) cancelAnimationFrame(resizeRaf);
      resizeObserver.disconnect();
    };
  });

  // Re-measure spreads after print/export finishes.
  let wasPrinting = false;
  $effect(() => {
    const nowPrinting = printing;
    if (wasPrinting && !nowPrinting && isPaginated && doc) {
      updatePagedViewportSize();
      scheduleMeasureSpreads(true);
    }
    wasPrinting = nowPrinting;
  });

  onMount(() => {
    const onDocKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Escape' && (selectionPill || annotationPopover)) {
        if (hasOpenModal('[data-popover-layer]')) {
          return;
        }
        event.preventDefault();
        event.stopImmediatePropagation();
        closeAnnotationOverlays();
        return;
      }
      if (
        !isPaginated ||
        !doc ||
        printing ||
        lightboxMedia !== null ||
        event.ctrlKey ||
        event.metaKey ||
        event.altKey ||
        event.defaultPrevented
      ) {
        return;
      }
      if (hasOpenModal('[role="menu"], [data-popover-layer]')) {
        return;
      }
      const target = event.target instanceof HTMLElement ? event.target : null;
      if (
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT' ||
          target.isContentEditable)
      ) {
        return;
      }
      const isInteractive = Boolean(target?.closest('button, a, summary'));
      if (event.key === 'ArrowRight' || event.key === 'PageDown') {
        if (isInteractive) return;
        event.preventDefault();
        stepPage(1);
      } else if (event.key === 'ArrowLeft' || event.key === 'PageUp') {
        if (isInteractive) return;
        event.preventDefault();
        stepPage(-1);
      } else if (event.key === ' ' && !isInteractive) {
        event.preventDefault();
        stepPage(event.shiftKey ? -1 : 1);
      } else if (event.key === 'Home' && !isInteractive) {
        event.preventDefault();
        goToSpread(0, true);
      } else if (event.key === 'End' && !isInteractive) {
        event.preventDefault();
        goToSpread(totalSpreads - 1, true);
      }
    };
    const onDocMouseDown = (event: MouseEvent) => {
      const target = event.target instanceof Element ? event.target : null;
      if (target && target.closest('.ann-float-pill, .ann-popover')) {
        return;
      }
      if (target && viewportEl && target === viewportEl) {
        const vpRect = viewportEl.getBoundingClientRect();
        if (
          event.clientX >= vpRect.left + viewportEl.clientWidth ||
          event.clientY >= vpRect.top + viewportEl.clientHeight
        ) {
          return;
        }
      }
      if (selectionPill) selectionPill = null;
      if (annotationPopover) annotationPopover = null;
    };
    if (!isSecondary) {
      window.addEventListener('keydown', onDocKeyDown, true);
    }
    window.addEventListener('mousedown', onDocMouseDown);

    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
      return () => {
        clearMouseUpTimer();
        window.removeEventListener('keydown', onDocKeyDown, true);
        window.removeEventListener('mousedown', onDocMouseDown);
        if (noticeTimer) clearTimeout(noticeTimer);
      };
    }
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onSchemeChange = () => {
      if (printing || theme !== 'system' || !doc || !articleEl) return;
      const token = ++themeRenderToken;
      const targetArticle = articleEl;
      void rerenderMermaidForTheme(
        targetArticle,
        'system',
        () => token !== themeRenderToken || targetArticle !== articleEl,
        (media, element) => {
          openLightboxWithGallery(media, element);
        },
        onExportMermaidDiagram ? handleMermaidExportClick : undefined,
      ).then(() => {
        if (token === themeRenderToken && isPaginated && !printing) {
          scheduleMeasureSpreads(true);
        }
      });
    };
    mq.addEventListener('change', onSchemeChange);
    return () => {
      clearMouseUpTimer();
      window.removeEventListener('keydown', onDocKeyDown, true);
      window.removeEventListener('mousedown', onDocMouseDown);
      mq.removeEventListener('change', onSchemeChange);
      if (noticeTimer) clearTimeout(noticeTimer);
    };
  });

  function handleScroll() {
    if (!doc || !viewportEl || isPaginated) return;
    if (selectionPill) selectionPill = null;
    const current = computeCurrentState();
    onProgressChange(current.scrollRatio);
    onActiveHeadingChange(current.activeHeadingId);

    scheduleLocationCapture();
    if (Date.now() < suppressScrollUntil) {
      return;
    }

    const docPath = doc.path;
    if (logTailEnabled && !logTailPaused) {
      const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
      if (maxScroll - viewportEl.scrollTop > 48) {
        onLogScrollAwayFromBottom?.();
      }
    }
    if (!docPath) return;

    if (saveTimer) clearTimeout(saveTimer);
    const activeSectionIdx = doc.section?.index ?? null;
    saveTimer = setTimeout(() => {
      saveTimer = null;
      if (doc?.path !== docPath || (doc.section?.index ?? null) !== activeSectionIdx) return;
      const position = captureCurrentPosition();
      if (position) {
        retained = position;
        onPositionChange(docPath, position);
      }
    }, 300);
  }

  function showNotice(text: string) {
    linkNotice = text;
    if (noticeTimer) clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => {
      linkNotice = null;
    }, 2800);
  }

  function clearActiveTableCell() {
    if (activeCellEl) {
      activeCellEl.classList.remove('is-active-cell');
      activeCellEl = null;
    }
    activeCellText = null;
  }

  function setActiveTableCell(td: HTMLTableCellElement) {
    if (activeCellEl && activeCellEl !== td) {
      activeCellEl.classList.remove('is-active-cell');
    }
    td.classList.add('is-active-cell');
    activeCellEl = td;
    activeCellText = td.textContent ?? '';
  }

  function resetInteractiveFiltersIfDocChanged(
    currentDoc: RenderedDocument | null,
    article: HTMLElement | null,
  ) {
    const key = `${currentDoc?.path ?? ''}|${currentDoc?.section?.index ?? ''}`;
    const docChanged = key !== prevInteractiveDocKey;
    const articleChanged = article !== prevInteractiveArticleEl;
    if (docChanged) {
      prevInteractiveDocKey = key;
      logLevelFilter = 'all';
      logKeyword = '';
      tabColFilter = 'all';
      tabKeyword = '';
      tabSortCol = null;
      tabSortDir = 'none';
      clearActiveTableCell();
    } else if (articleChanged) {
      // In-place refresh / re-render replaced the table DOM: the old active cell
      // node is detached, so drop the selection instead of keeping a stale pointer.
      clearActiveTableCell();
    }
    prevInteractiveArticleEl = article;
  }

  $effect(() => {
    const currentDoc = doc;
    const el = articleEl;
    resetInteractiveFiltersIfDocChanged(currentDoc, el);
    if (!currentDoc || renderReadyForDoc !== currentDoc || !el || !isLogDoc) {
      logCounts = { total: 0, error: 0, warn: 0, info: 0, debug: 0, visible: 0 };
      return;
    }
    const level = logLevelFilter;
    const kw = logKeyword.trim().toLowerCase();
    const lines = Array.from(el.querySelectorAll<HTMLElement>('.reed-log-line'));
    let errC = 0;
    let warnC = 0;
    let infoC = 0;
    let debugC = 0;
    let visC = 0;
    for (const line of lines) {
      const lvl = line.dataset.logLevel ?? '';
      if (lvl === 'error') errC += 1;
      else if (lvl === 'warn') warnC += 1;
      else if (lvl === 'info') infoC += 1;
      else if (lvl === 'debug') debugC += 1;

      const matchLvl = level === 'all' || lvl === level;
      const matchKw = !kw || (line.textContent ?? '').toLowerCase().includes(kw);
      const show = matchLvl && matchKw;
      line.classList.toggle('is-filtered-out', !show);
      if (show) visC += 1;
    }
    invalidateLayout();
    logCounts = {
      total: lines.length,
      error: errC,
      warn: warnC,
      info: infoC,
      debug: debugC,
      visible: visC,
    };
    if (isPaginated && !printing) {
      scheduleMeasureSpreads(false);
    }
  });

  function getRowCellTextForCol(row: HTMLTableRowElement, colIdx: number): string {
    const direct = row.querySelector<HTMLTableCellElement>(`td[data-col-index="${colIdx}"]`);
    if (direct) return direct.textContent?.trim() ?? '';
    for (const td of Array.from(row.querySelectorAll<HTMLTableCellElement>('td[data-col-span]'))) {
      const start = Number.parseInt(td.dataset.colIndex ?? '-1', 10);
      const span = Number.parseInt(td.dataset.colSpan ?? '1', 10);
      if (start >= 0 && span > 1 && colIdx >= start && colIdx < start + span) {
        return td.textContent?.trim() ?? '';
      }
    }
    return '';
  }

  function applyTabularSortAndFilter() {
    if (!articleEl || !isTabularDoc) return;
    const table = articleEl.querySelector<HTMLTableElement>('table.reed-tabular-table');
    if (!table) return;
    const ths = Array.from(table.querySelectorAll<HTMLTableCellElement>('thead th[data-col-index]'));
    const headers = ths.map((th) => ({
      index: Number.parseInt(th.dataset.colIndex ?? '0', 10),
      label: (th.textContent ?? '').trim(),
    }));
    tabHeaders = headers;
    // Drop an active cell whose node is no longer part of the live table.
    if (activeCellEl && (!articleEl.contains(activeCellEl) || !activeCellEl.isConnected)) {
      clearActiveTableCell();
    }
    const headerIndexes = new Set(headers.map((h) => h.index));
    if (tabColFilter !== 'all' && !headerIndexes.has(tabColFilter)) {
      tabColFilter = 'all';
    }
    if (tabSortCol !== null && !headerIndexes.has(tabSortCol)) {
      tabSortCol = null;
      tabSortDir = 'none';
    }
    for (const th of ths) {
      const idx = Number.parseInt(th.dataset.colIndex ?? '-1', 10);
      if (tabSortCol === idx && tabSortDir !== 'none') {
        th.dataset.sort = tabSortDir;
        th.setAttribute('aria-sort', tabSortDir === 'asc' ? 'ascending' : 'descending');
      } else {
        delete th.dataset.sort;
        th.setAttribute('aria-sort', 'none');
      }
    }

    const tbody = table.querySelector('tbody');
    if (!tbody) return;
    const rows = Array.from(tbody.querySelectorAll<HTMLTableRowElement>('tr'));

    const numPattern = /^[+-]?(\d{1,3}(,\d{3})+|\d+)(\.\d+)?%?$/;
    const collator = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });
    rows.sort((a, b) => {
      if (tabSortCol === null || tabSortDir === 'none') {
        return (
          Number.parseInt(a.dataset.rowIndex ?? '0', 10) -
          Number.parseInt(b.dataset.rowIndex ?? '0', 10)
        );
      }
      const cellA = getRowCellTextForCol(a, tabSortCol);
      const cellB = getRowCellTextForCol(b, tabSortCol);
      if (!cellA && !cellB) return 0;
      if (!cellA) return 1;
      if (!cellB) return -1;
      const pctA = cellA.endsWith('%');
      const pctB = cellB.endsWith('%');
      let cmp: number;
      if (pctA === pctB && numPattern.test(cellA) && numPattern.test(cellB)) {
        const numA = Number(cellA.replace(/[,%]/g, ''));
        const numB = Number(cellB.replace(/[,%]/g, ''));
        cmp = Number.isFinite(numA) && Number.isFinite(numB) ? numA - numB : collator.compare(cellA, cellB);
      } else {
        cmp = collator.compare(cellA, cellB);
      }
      return tabSortDir === 'asc' ? cmp : -cmp;
    });
    for (const row of rows) {
      tbody.appendChild(row);
    }

    const kw = tabKeyword.trim().toLowerCase();
    const colFilter = tabColFilter;
    let visC = 0;
    for (const row of rows) {
      let show = true;
      if (kw) {
        if (colFilter === 'all') {
          show = Array.from(row.querySelectorAll<HTMLTableCellElement>('td[data-col-index]')).some(
            (td) => (td.textContent ?? '').toLowerCase().includes(kw),
          );
        } else {
          show = getRowCellTextForCol(row, colFilter).toLowerCase().includes(kw);
        }
      }
      row.classList.toggle('is-filtered-out', !show);
      if (show) visC += 1;
    }
    if (activeCellEl) {
      const activeRow = activeCellEl.closest('tr');
      if (
        !activeRow ||
        activeRow.parentElement !== tbody ||
        activeRow.classList.contains('is-filtered-out')
      ) {
        clearActiveTableCell();
      }
    }
    tabCounts = { total: rows.length, visible: visC };
    if (isPaginated && !printing) {
      scheduleMeasureSpreads(false);
    }
  }

  $effect(() => {
    const currentDoc = doc;
    const el = articleEl;
    void tabColFilter;
    void tabKeyword;
    void tabSortCol;
    void tabSortDir;
    if (!currentDoc || renderReadyForDoc !== currentDoc || !el || !isTabularDoc) {
      tabHeaders = [];
      tabCounts = { total: 0, visible: 0 };
      if (activeCellEl && (!activeCellEl.isConnected || !el?.contains(activeCellEl))) {
        clearActiveTableCell();
      }
      return;
    }
    applyTabularSortAndFilter();
  });

  function resetTabularSort() {
    tabSortCol = null;
    tabSortDir = 'none';
  }

  function handleTabularCopyKey(event: KeyboardEvent) {
    if (!isTabularDoc || !activeCellText) return;
    if ((event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === 'c') {
      const sel = window.getSelection();
      if (!sel || sel.isCollapsed) {
        const target = event.target as HTMLElement | null;
        if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable)) {
          return;
        }
        event.preventDefault();
        void copyTextToClipboard(activeCellText).then((ok) => {
          showNotice(ok ? '已复制单元格内容' : '复制单元格失败');
        });
      }
    }
  }

  $effect(() => {
    if (!isTabularDoc) return;
    window.addEventListener('keydown', handleTabularCopyKey);
    return () => {
      window.removeEventListener('keydown', handleTabularCopyKey);
      if (flashTimer) {
        clearTimeout(flashTimer);
        flashTimer = null;
      }
    };
  });

  function handleLinkNavigation(rawHref: string, isWikilink = false) {
    const href = rawHref.trim();
    if (!href) return;

    if (isWikilink) {
      if (href.startsWith('#')) {
        const rawId = href.slice(1);
        let id = rawId;
        try {
          id = decodeURIComponent(rawId);
        } catch {
          // keep literal
        }
        jumpToHeading(id);
        return;
      }
      if (onOpenWikilink) {
        onOpenWikilink(href);
        return;
      }
      // No wikilink handler in this pane: never misreport a bare `[[note]]`
      // target as a restricted external link.
      const wikilinkPathPart = href.split('#')[0].split('?')[0];
      if (/^[a-zA-Z][a-zA-Z\d+\-.]*:/.test(href) || href.startsWith('//')) {
        showNotice(`已拦截受限链接，保持阅读视图: ${href}`);
        return;
      }
      if (isSupportedDocumentPath(wikilinkPathPart)) {
        onOpenRelativeFile?.(href);
        return;
      }
      showNotice(`当前视图暂不支持打开双链：${href}`);
      return;
    }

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
          } else if (isPaginated) {
            goToSpread(0, true);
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
    if (!hasScheme && isSupportedDocumentPath(pathPart)) {
      onOpenRelativeFile?.(href);
      return;
    }

    const safeExternal = validateSafeExternalUrl(href);
    if (safeExternal) {
      if (onRequestExternalUrl) {
        onRequestExternalUrl(safeExternal);
      } else {
        void onOpenExternalUrl(safeExternal);
      }
      return;
    }

    showNotice(`已拦截受限链接，保持阅读视图: ${href}`);
  }

  const safeDocHtml = $derived(doc ? sanitizeRenderedHtml(doc.html) : '');

  let hoveredWikilinkEl: HTMLAnchorElement | null = null;

  function clearHoveredWikilink() {
    if (hoveredWikilinkEl) {
      hoveredWikilinkEl = null;
      onLeaveWikilink?.();
    }
  }

  function handleArticleMouseOver(event: MouseEvent) {
    if (isSecondary || !onHoverWikilink) return;
    const target = event.target instanceof Element ? event.target : null;
    const anchor = target?.closest<HTMLAnchorElement>('a[data-wikilink="true"]');
    if (!anchor || !articleEl?.contains(anchor)) return;
    const href = anchor.getAttribute('href')?.trim();
    if (!href || anchor === hoveredWikilinkEl) return;
    hoveredWikilinkEl = anchor;
    onHoverWikilink(href, anchor.getBoundingClientRect());
  }

  function handleArticleMouseOut(event: MouseEvent) {
    if (!hoveredWikilinkEl) return;
    const related = event.relatedTarget instanceof Node ? event.relatedTarget : null;
    if (related && hoveredWikilinkEl.contains(related)) return;
    clearHoveredWikilink();
  }

  function handleArticleClick(event: MouseEvent) {
    if (androidComic && event.target instanceof Element && event.target.closest('figure.cbz-page img')) return;
    const target = event.target as HTMLElement | null;
    const anchor = target?.closest('a') as HTMLAnchorElement | null;
    if (!anchor) {
      if (isTabularDoc) {
        const th = target?.closest('thead th[data-col-index]') as HTMLTableCellElement | null;
        if (th) {
          const idx = Number.parseInt(th.dataset.colIndex ?? '', 10);
          if (!Number.isNaN(idx)) {
            if (tabSortCol !== idx) {
              tabSortCol = idx;
              tabSortDir = 'asc';
            } else if (tabSortDir === 'asc') {
              tabSortDir = 'desc';
            } else {
              tabSortCol = null;
              tabSortDir = 'none';
            }
          }
          return;
        }
        const td = target?.closest('tbody td[data-col-index]') as HTMLTableCellElement | null;
        if (td) {
          setActiveTableCell(td);
          if (event.altKey) {
            event.preventDefault();
            void copyTextToClipboard(td.textContent ?? '').then((ok) => {
              showNotice(ok ? '已复制单元格内容' : '复制单元格失败');
            });
          }
          // Do not return here: an annotation highlight inside a table cell must
          // still be able to open its edit popover below.
        }
      }
      const img = target?.closest('img') as HTMLImageElement | null;
      if (img && img.currentSrc) {
        openLightboxWithGallery(
          {
            kind: 'image',
            src: img.currentSrc,
            alt: img.alt || '图片预览',
          },
          img,
        );
        return;
      }
      if (!target?.closest('button, .reed-code-header, .reed-mermaid-toolbar')) {
        const sel = window.getSelection();
        if (!sel || sel.isCollapsed) {
          const hit = hitTestAnnotationAtPoint(annotationRanges, event.clientX, event.clientY);
          if (hit) {
            const ann = annotations.find((item) => item.id === hit.id);
            if (ann) {
              const pos = clampFloatingPos(hit.rect, 286, 178, true);
              selectionPill = null;
              onSelectAnnotation?.(ann.id);
              annotationPopover = {
                mode: 'edit',
                x: pos.x,
                y: pos.y,
                annotationId: ann.id,
                anchor: ann.anchor,
                color: ann.color,
                note: ann.note,
              };
            }
          }
        }
      }
      return;
    }

    const href = anchor.getAttribute('href') ?? anchor.getAttribute('xlink:href');
    if (href === null) return;
    event.preventDefault();
    handleLinkNavigation(href, anchor.getAttribute('data-wikilink') === 'true');
  }

  function handleArticleAuxClick(event: MouseEvent) {
    const target = event.target as HTMLElement | null;
    const anchor = target?.closest('a') as HTMLAnchorElement | null;
    if (!anchor) return;
    const href = anchor.getAttribute('href') ?? anchor.getAttribute('xlink:href');
    if (href === null) return;
    event.preventDefault();
    if (event.button === 1) {
      handleLinkNavigation(href, anchor.getAttribute('data-wikilink') === 'true');
    }
  }

  function handlePaneContextMenu(event: MouseEvent) {
    if (!onReaderContextMenu || !doc) return;
    // WebView can target the margin around the selected word, including outside
    // the article. Only explicit link/image actions need Reed's menu on Android.
    const target = event.target instanceof Element ? event.target : null;
    if (androidSelection && !target?.closest('a, img, .reed-mermaid-block')) return;
    closeAnnotationOverlays();
    if (
      target &&
      (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' ||
        (target instanceof HTMLElement && target.isContentEditable))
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
        let svgHtml = svgEl.outerHTML;
        const origId = svgEl.getAttribute('id');
        if (origId) {
          svgHtml = svgHtml.replaceAll(origId, `${origId}-lb`);
        }
        imageMedia = {
          kind: 'svg',
          svgHtml,
          title: 'Mermaid 图表预览',
          source: mermaidBlock?.dataset.mermaidSource ?? undefined,
        };
      }
    }
    onReaderContextMenu(event, { selectionText, linkUrl, imageMedia });
  }
</script>

<main class="reader-pane" class:focus-mode={focusMode} aria-busy={busy} bind:this={paneEl}>
  {#if missingQuote !== null && onRelocate}
    <div class="link-notice location-notice" role="status">
      原段落无法唯一定位，已恢复到附近位置。
      <button type="button" onclick={() => { onRelocate?.(Array.from(missingQuote ?? '').slice(0, 32).join('')); missingQuote = null; }}>重新定位</button>
      <button type="button" onclick={() => { missingQuote = null; }}>关闭</button>
    </div>
  {:else if linkNotice}
    <div class="link-notice" role="status">{linkNotice}</div>
  {/if}

  {#if isLogDoc && !printing && doc}
    <div class="reed-log-toolbar" role="toolbar" aria-label="日志筛选与跟踪">
      <div class="rt-chips">
        <button type="button" class="rt-chip" class:active={logLevelFilter === 'all'} onclick={() => (logLevelFilter = 'all')}>
          全部 {logCounts.total}
        </button>
        <button type="button" class="rt-chip is-error" class:active={logLevelFilter === 'error'} onclick={() => (logLevelFilter = 'error')}>
          ERROR {logCounts.error}
        </button>
        <button type="button" class="rt-chip is-warn" class:active={logLevelFilter === 'warn'} onclick={() => (logLevelFilter = 'warn')}>
          WARN {logCounts.warn}
        </button>
        <button type="button" class="rt-chip is-info" class:active={logLevelFilter === 'info'} onclick={() => (logLevelFilter = 'info')}>
          INFO {logCounts.info}
        </button>
        <button type="button" class="rt-chip is-debug" class:active={logLevelFilter === 'debug'} onclick={() => (logLevelFilter = 'debug')}>
          DEBUG {logCounts.debug}
        </button>
      </div>
      <div class="rt-right">
        <div class="rt-search-wrap">
          <input
            type="text"
            class="rt-search"
            bind:value={logKeyword}
            placeholder="过滤日志关键词..."
            aria-label="过滤日志关键词"
            data-escape-local="true"
            onkeydown={(e) => {
              if (e.isComposing || e.keyCode === 229) return;
              if (e.key === 'Escape' && logKeyword) {
                e.preventDefault();
                e.stopPropagation();
                logKeyword = '';
              }
            }}
          />
          {#if logKeyword}
            <button type="button" class="rt-clear" aria-label="清空日志过滤" onclick={() => (logKeyword = '')}>×</button>
          {/if}
        </div>
        <span class="rt-count">{logCounts.visible} / {logCounts.total} 行</span>
        {#if !isSecondary && !mobileMode && onToggleLogTail}
          <button
            type="button"
            class="rt-chip is-tail"
            class:active={logTailEnabled}
            onclick={() => onToggleLogTail?.()}
            title="监听文件新增日志并自动滚至底部"
          >
            <span class="rt-tail-dot" aria-hidden="true"></span>
            Tail 跟踪
          </button>
          {#if logTailEnabled && logTailPaused && onResumeLogTail}
            <button type="button" class="rt-chip" onclick={() => onResumeLogTail?.()}>
              ↓ 恢复底部
            </button>
          {/if}
        {/if}
      </div>
    </div>
  {:else if isTabularDoc && !printing && doc}
    <div class="reed-tabular-toolbar" role="toolbar" aria-label="表格排序与筛选">
      <div class="rt-chips">
        <select
          class="rt-select"
          aria-label="筛选列"
          value={tabColFilter === 'all' ? 'all' : String(tabColFilter)}
          onchange={(e) => {
            const val = (e.currentTarget as HTMLSelectElement).value;
            tabColFilter = val === 'all' ? 'all' : Number.parseInt(val, 10);
          }}
        >
          <option value="all">全部列</option>
          {#each tabHeaders as h (h.index)}
            <option value={String(h.index)}>{h.label || `列 ${h.index + 1}`}</option>
          {/each}
        </select>
        <div class="rt-search-wrap">
          <input
            type="text"
            class="rt-search"
            bind:value={tabKeyword}
            placeholder="筛选当前页..."
            aria-label="筛选表格当前页"
            data-escape-local="true"
            onkeydown={(e) => {
              if (e.isComposing || e.keyCode === 229) return;
              if (e.key === 'Escape' && tabKeyword) {
                e.preventDefault();
                e.stopPropagation();
                tabKeyword = '';
              }
            }}
          />
          {#if tabKeyword}
            <button type="button" class="rt-clear" aria-label="清空表格筛选" onclick={() => (tabKeyword = '')}>×</button>
          {/if}
        </div>
        <span class="rt-count">{tabCounts.visible} / {tabCounts.total} 行</span>
      </div>
      <div class="rt-right">
        {#if tabSortCol !== null && tabSortDir !== 'none'}
          <button type="button" class="rt-chip active" onclick={resetTabularSort} title="恢复原始行顺序">
            已按列排序 {tabSortDir === 'asc' ? '↑' : '↓'} · 重置
          </button>
        {/if}
        {#if activeCellText !== null}
          <button
            type="button"
            class="rt-chip"
            onclick={() => {
              if (activeCellText !== null) {
                void copyTextToClipboard(activeCellText).then((ok) => {
                  showNotice(ok ? '已复制单元格内容' : '复制单元格失败');
                });
              }
            }}
            title={`复制单元格：${activeCellText}`}
          >
            复制单元格
          </button>
        {/if}
      </div>
    </div>
  {/if}

  {#if doc}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="reader-scroll"
      class:is-busy={busy}
      class:is-paginated={isPaginated}
      class:android-comic={androidComic}
      class:reverse-pair={androidComic && effectiveColumns === 2 && cbzReadingMode === 'paged-rtl'}
      style:--comic-size={`${cbzZoomScale * 100}%`}
      style:--comic-width={`${colWidth}px`}
      style:--comic-gap={`${colGap}px`}
      bind:this={viewportEl}
      onscroll={handleScroll}
      onwheel={handlePagedWheel}
      onmouseup={handleArticleMouseUp}
      ontouchstart={handleTouchStart}
      use:watchTouchMove
      ontouchend={handleTouchEnd}
      ontouchcancel={() => {
        touchStartInfo = null;
        if (cbzPinchState) cbzZoomScale = cbzPinchState.startScale;
        cbzPinchState = null;
      }}
      oncontextmenu={handlePaneContextMenu}
    >
      <div
        class={isPaginated ? 'paged-stage' : 'reader-container'}
        class:is-wide-tabular={!isPaginated && (doc.format === 'xlsx' || doc.format === 'tabular')}
        style={isPaginated ? `width: ${stageWidth}px; height: ${stageHeight}px;` : undefined}
        onscroll={handlePagedScrollReset}
      >
        <div
          class={isPaginated ? 'paged-track' : 'scroll-track'}
          class:is-dual={isPaginated && effectiveColumns === 2}
          class:android-track={isPaginated && !!androidTurnMode}
          bind:this={trackEl}
          style={isPaginated
            ? `--paged-stage-height: ${stageHeight}px; width: ${stageWidth}px; height: ${stageHeight}px; column-width: ${colWidth}px; column-gap: ${colGap}px; transform: translateX(${-currentSpreadIndex * pageStride}px);`
            : undefined}
        >
          <div class="doc-meta" class:paged-meta={isPaginated}>
            <span class="meta-name" title={doc.path ?? ''}>{doc.fileName ?? doc.title}</span>
            <span class="meta-right">
              <span class="meta-dialect" title={`格式: ${doc.dialect.id}`}>
                {doc.dialect.name}
              </span>
              <span aria-hidden="true">·</span>
              <span
                title={`中文 ${doc.stats.cjkChars ?? 0} 字 · 英文 ${doc.stats.latinWords ?? 0} 词 · ${doc.stats.chars} 字符`}
              >
                {doc.stats.lines} 行 · {doc.stats.words} 词{#if (doc.stats.readingMinutes ?? 0) > 0} · 约 {doc.stats.readingMinutes} 分钟{/if}
              </span>
            </span>
          </div>

          {#if doc.frontMatter}
            {@const fm = doc.frontMatter}
            {@const hasExtra = (fm.extra?.length ?? 0) > 0 || Boolean(fm.raw?.trim())}
            <section class="doc-frontmatter" aria-label="文档元信息">
              <div class="fm-primary">
                {#if fm.author || fm.date}
                  <div class="fm-meta-row">
                    {#if fm.author}
                      <span class="fm-meta-item"><strong>作者</strong> {fm.author}</span>
                    {/if}
                    {#if fm.date}
                      <span class="fm-meta-item"><strong>日期</strong> {fm.date}</span>
                    {/if}
                  </div>
                {/if}
                {#if fm.description}
                  <p class="fm-desc">{fm.description}</p>
                {/if}
                {#if fm.tags && fm.tags.length > 0}
                  <div class="fm-tags">
                    {#each fm.tags as tag}
                      <span class="fm-tag">#{tag}</span>
                    {/each}
                  </div>
                {/if}
              </div>
              {#if hasExtra}
                <div class="fm-footer">
                  <button
                    type="button"
                    class="fm-toggle"
                    aria-expanded={frontMatterExpanded}
                    onclick={() => {
                      frontMatterExpanded = !frontMatterExpanded;
                      if (isPaginated) {
                        void tick().then(() => scheduleMeasureSpreads(true));
                      }
                    }}
                  >
                    {frontMatterExpanded ? '收起元信息' : '更多信息'}
                  </button>
                </div>
                {#if frontMatterExpanded}
                  <div class="fm-details">
                    {#if fm.extra && fm.extra.length > 0}
                      <dl class="fm-kv">
                        {#each fm.extra as field}
                          <div class="fm-kv-row">
                            <dt>{field.key}</dt>
                            <dd>{field.value}</dd>
                          </div>
                        {/each}
                      </dl>
                    {:else if fm.raw?.trim()}
                      <pre class="fm-raw">{fm.raw}</pre>
                    {/if}
                  </div>
                {/if}
              {/if}
            </section>
          {/if}

          {#key doc}
            {#key chineseVariant}
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
            <!-- svelte-ignore a11y_mouse_events_have_key_events -->
            <article
              class="md-prose"
              class:is-txt={doc.format === 'plain-text' && !isLogFileName(doc.fileName)}
              class:is-log={doc.format === 'plain-text' && isLogFileName(doc.fileName)}
              class:is-tabular={doc.format === 'tabular' || doc.format === 'xlsx'}
              class:is-xlsx={doc.format === 'xlsx'}
              class:is-html={doc.format === 'html'}
              class:is-docx={doc.format === 'docx'}
              class:is-pptx={doc.format === 'pptx'}
              class:is-epub={doc.format === 'epub'}
              class:is-mobi={doc.format === 'mobi'}
              class:is-cbz={doc.format === 'cbz'}
              class:cbz-strip={doc.format === 'cbz' && cbzReadingMode === 'vertical-strip'}
              style={!androidComic && doc.format === 'cbz' && cbzZoomScale > 1.01
                ? `transform: scale(${cbzZoomScale}); transform-origin: center top;`
                : undefined}
              bind:this={articleEl}
              onclick={handleArticleClick}
              onauxclick={handleArticleAuxClick}
              onmouseover={handleArticleMouseOver}
              onmouseout={handleArticleMouseOut}
            >
              {@html safeDocHtml}
            </article>
            {/key}
          {/key}

          {#if isPaginated}
            <span class="paged-end-sentinel" bind:this={sentinelEl} aria-hidden="true"></span>
          {:else if doc.section}
            {@const sec = doc.section}
            {@const unitLabel =
              doc.format === 'epub' || doc.format === 'mobi'
                ? '章'
                : doc.format === 'tabular' || doc.format === 'xlsx' || doc.format === 'pptx'
                  ? '页'
                  : '节'}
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
    </div>

    {#if isPaginated && !mobileMode}
      {@const sec = doc.section}
      {@const unitLabel =
        doc.format === 'epub' || doc.format === 'mobi'
          ? '章'
          : doc.format === 'tabular' || doc.format === 'xlsx' || doc.format === 'pptx'
            ? '页'
            : '节'}
      {@const atFirst = currentSpreadIndex <= 0}
      {@const atLast = currentSpreadIndex >= totalSpreads - 1}
      <nav class="page-flip-bar" aria-label="翻页控制">
        <button
          type="button"
          class="flip-btn"
          disabled={busy || (atFirst && !(sec?.hasPrev))}
          onclick={() => stepPage(-1)}
        >
          {atFirst && sec?.hasPrev ? `← 上一${unitLabel}` : '← 上一页'}
        </button>
        <div class="flip-status">
          <span>第 {currentSpreadIndex + 1} / {totalSpreads} 页</span>
          {#if effectiveColumns === 2}
            <span class="flip-badge">{androidComic ? '双页' : '双栏'}</span>
          {/if}
          {#if sec}
            <span class="flip-sec" title={sec.title}>
              · {sec.index + 1}/{sec.total}{unitLabel}
            </span>
          {/if}
        </div>
        <button
          type="button"
          class="flip-btn"
          disabled={busy || (atLast && !(sec?.hasNext))}
          onclick={() => stepPage(1)}
        >
          {atLast && sec?.hasNext ? `下一${unitLabel} →` : '下一页 →'}
        </button>
      </nav>
    {/if}
  {:else}
    <div class="empty-state">
      <h2>留白 · Reed</h2>
      <p>打开本地 Markdown、TXT、EPUB 或 PDF 文件/文件夹开始阅读。</p>
      <div class="empty-actions">
        <button type="button" onclick={onOpenFile}>打开文件</button>
        {#if !mobileMode}
          <button type="button" onclick={onOpenFolder}>打开文件夹</button>
        {/if}
      </div>
    </div>
  {/if}

  {#if brightnessHud}
    <div class="edge-brightness-hud" role="status" aria-live="polite">{brightnessHud}</div>
  {/if}

  {#if selectionPill}
    {@const pill = selectionPill}
    <div
      class="ann-float-pill"
      class:mobile-docked={mobileMode}
      style={mobileMode ? undefined : `left: ${pill.x}px; top: ${pill.y}px;`}
      role="toolbar"
      tabindex="-1"
      aria-label="高亮与批注"
      onmousedown={(event) => event.preventDefault()}
    >
      {#each HIGHLIGHT_COLORS as col (col.id)}
        <button
          type="button"
          class="pill-dot dot-{col.id}"
          title={`高亮为${col.label}`}
          aria-label={`高亮为${col.label}`}
          onclick={() => void quickHighlightSelection(col.id)}
        ></button>
      {/each}
      <span class="pill-sep" aria-hidden="true"></span>
      {#if !isSecondary && onLookupDictionary && pill.text.trim().length > 0 && pill.text.trim().length <= 80}
        <button
          type="button"
          class="pill-action"
          onclick={() => {
            const term = pill.text.trim();
            const rect = pill.rect;
            const anchor = pill.anchor;
            selectionPill = null;
            onLookupDictionary(term, rect, anchor);
          }}
        >
          查词
        </button>
      {/if}
      <button type="button" class="pill-action" onclick={openComposerFromPill}>批注</button>
      <button
        type="button"
        class="pill-action"
        onclick={async () => {
          const ok = await copyTextToClipboard(pill.text);
          selectionPill = null;
          showNotice(ok ? '已复制选中文本' : '复制失败');
        }}
      >
        复制
      </button>
    </div>
  {/if}

  {#if annotationPopover}
    {@const pop = annotationPopover}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div
      class="ann-popover"
      style={`left: ${pop.x}px; top: ${pop.y}px;`}
      role="region"
      aria-label={pop.mode === 'create' ? '添加批注' : '编辑批注'}
      onmousedown={(event) => event.stopPropagation()}
    >
      <div class="pop-quote">{pop.anchor.exact}</div>
      <div class="pop-colors">
        {#each HIGHLIGHT_COLORS as col (col.id)}
          <button
            type="button"
            class="pill-dot dot-{col.id}"
            class:active={pop.color === col.id}
            title={col.label}
            aria-label={`颜色：${col.label}`}
            onclick={() => {
              if (annotationPopover) {
                annotationPopover.color = col.id;
              }
            }}
          ></button>
        {/each}
      </div>
      <textarea
        bind:this={popoverNoteEl}
        rows="3"
        placeholder="输入批注笔记...（Ctrl+Enter 保存）"
        value={pop.note}
        oninput={(event) => {
          if (annotationPopover) {
            annotationPopover.note = (event.currentTarget as HTMLTextAreaElement).value;
          }
        }}
        onkeydown={handlePopoverKeyDown}
      ></textarea>
      <div class="pop-actions">
        <div class="pop-left">
          <button
            type="button"
            class="pop-btn"
            onclick={async () => {
              const ok = await copyTextToClipboard(pop.anchor.exact);
              showNotice(ok ? '已复制引文' : '复制失败');
            }}
          >
            复制
          </button>
          {#if pop.mode === 'edit' && pop.annotationId}
            <button
              type="button"
              class="pop-btn danger"
              onclick={() => {
                const id = pop.annotationId;
                annotationPopover = null;
                if (id) onDeleteAnnotation?.(id);
              }}
            >
              删除
            </button>
          {/if}
        </div>
        <div class="pop-right">
          <button
            type="button"
            class="pop-btn"
            onclick={() => (annotationPopover = null)}
          >
            取消
          </button>
          <button
            type="button"
            class="pop-btn primary"
            onclick={() => void savePopover()}
          >
            保存
          </button>
        </div>
      </div>
    </div>
  {/if}

  <MediaLightbox
    media={lightboxMedia}
    gallery={lightboxGallery}
    galleryIndex={lightboxIndex}
    onNavigate={(nextIdx) => {
      if (nextIdx >= 0 && nextIdx < lightboxGallery.length) {
        lightboxIndex = nextIdx;
        lightboxMedia = lightboxGallery[nextIdx];
      }
    }}
    onExportDiagram={onExportMermaidDiagram
      ? (format, svgMedia) =>
          onExportMermaidDiagram(format, svgMedia.svgHtml, svgMedia.source ?? '')
      : undefined}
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

  /* Spreadsheet-like documents benefit from the whole reader pane instead of
     the narrow editorial measure used for prose. The table still scrolls when
     its intrinsic width exceeds the available window. */
  .reader-container.is-wide-tabular {
    width: 100%;
    max-width: none;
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

  :global(.app-shell.borderless) .reader-scroll {
    padding: 18px clamp(14px, 4vw, 32px) 52px;
  }

  :global(.app-shell.borderless) .reader-container {
    padding: 4px 4px 28px;
  }

  :global(.app-shell.borderless) .doc-meta {
    display: none;
  }

  .doc-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 24px;
    padding-bottom: 12px;
    border-bottom: 1px solid color-mix(in srgb, var(--border-subtle) 70%, transparent);
    font-size: calc(12px * var(--ui-font-scale, 1));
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
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .doc-frontmatter {
    break-inside: avoid;
    margin: -8px 0 22px;
    padding: 10px 14px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: color-mix(in srgb, var(--bg-sidebar) 48%, var(--bg-paper));
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .fm-primary {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .fm-meta-row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 16px;
    color: var(--text-secondary);
  }

  .fm-meta-item strong {
    font-weight: 600;
    color: var(--text-muted);
    margin-right: 4px;
  }

  .fm-desc {
    margin: 0;
    line-height: 1.55;
    color: var(--text-primary);
  }

  .fm-tags {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .fm-tag {
    padding: 1px 8px;
    border-radius: 999px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    background: color-mix(in srgb, var(--bg-elevated) 75%, transparent);
    border: 1px solid color-mix(in srgb, var(--border-subtle) 85%, transparent);
  }

  .fm-footer {
    display: flex;
    justify-content: flex-end;
  }

  .fm-toggle {
    padding: 1px 6px;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .fm-toggle:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .fm-details {
    padding-top: 8px;
    border-top: 1px dashed var(--border-subtle);
  }

  .fm-kv {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .fm-kv-row {
    display: grid;
    grid-template-columns: minmax(84px, auto) 1fr;
    gap: 10px;
    font-size: calc(12px * var(--ui-font-scale, 1));
  }

  .fm-kv-row dt {
    color: var(--text-muted);
    font-weight: 500;
  }

  .fm-kv-row dd {
    margin: 0;
    color: var(--text-secondary);
    word-break: break-word;
  }

  .fm-raw {
    margin: 0;
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    background: var(--code-bg);
    font-family: 'Cascadia Code', 'JetBrains Mono', Consolas, monospace;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    line-height: 1.5;
    overflow-x: auto;
    white-space: pre-wrap;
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
    font-size: calc(12px * var(--ui-font-scale, 1));
    background: var(--bg-paper);
    color: var(--text-secondary);
    border: 1px solid var(--border-strong);
    box-shadow: var(--shadow-popover);
  }

  .location-notice { white-space: normal; pointer-events: auto; }
  .location-notice button { min-height: 44px; padding: 0 8px; border: 0; background: transparent; color: var(--text-accent); cursor: pointer; }

  .ann-float-pill {
    position: absolute;
    z-index: 28;
    display: flex;
    align-items: center;
    gap: 5px;
    padding: 5px 8px;
    border-radius: 999px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-popover);
  }

  .ann-float-pill.mobile-docked {
    position: fixed;
    left: 12px;
    right: 12px;
    top: auto;
    bottom: calc(env(safe-area-inset-bottom, 0px) + 14px);
    justify-content: center;
    padding: 8px 12px;
    gap: 8px;
    z-index: 95;
  }

  .edge-brightness-hud {
    position: fixed;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    z-index: 150;
    padding: 8px 16px;
    border-radius: 999px;
    background: rgba(15, 20, 26, 0.78);
    color: #fff;
    font-size: 13px;
    font-weight: 600;
    pointer-events: none;
    font-variant-numeric: tabular-nums;
  }

  .pill-dot {
    width: 14px;
    height: 14px;
    padding: 0;
    border-radius: 50%;
    border: 1.5px solid transparent;
    cursor: pointer;
    flex-shrink: 0;
  }

  .pill-dot.dot-yellow {
    background: var(--ann-yellow-dot);
  }
  .pill-dot.dot-green {
    background: var(--ann-green-dot);
  }
  .pill-dot.dot-blue {
    background: var(--ann-blue-dot);
  }
  .pill-dot.dot-pink {
    background: var(--ann-pink-dot);
  }

  .pill-dot.active {
    outline: 2px solid var(--text-primary);
    outline-offset: 1px;
  }

  .pill-sep {
    width: 1px;
    height: 13px;
    background: var(--border-subtle);
  }

  .pill-action {
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    padding: 2px 5px;
    border-radius: 4px;
    cursor: pointer;
  }

  .pill-action:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .ann-popover {
    position: absolute;
    z-index: 28;
    width: 286px;
    padding: 10px 11px;
    border-radius: 10px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-popover);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .pop-quote {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    line-height: 1.45;
    color: var(--text-secondary);
    padding-left: 8px;
    border-left: 2px solid var(--border-strong);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .pop-colors {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .ann-popover textarea {
    width: 100%;
    resize: vertical;
    padding: 6px 8px;
    border-radius: 6px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-primary);
    font: inherit;
    font-size: calc(12px * var(--ui-font-scale, 1));
    outline: none;
  }

  .ann-popover textarea:focus {
    border-color: color-mix(in srgb, var(--text-accent) 55%, var(--border-strong));
  }

  .pop-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .pop-left,
  .pop-right {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .pop-btn {
    height: 24px;
    padding: 0 8px;
    border-radius: 5px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .pop-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .pop-btn.primary {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 40%, transparent);
    font-weight: 500;
  }

  .pop-btn.danger:hover {
    color: var(--error-text);
    border-color: var(--error-border);
    background: var(--error-bg);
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
    font-size: calc(14px * var(--ui-font-scale, 1));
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
    font-size: calc(12.5px * var(--ui-font-scale, 1));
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
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .reader-scroll.is-paginated {
    overflow: hidden;
    padding: 20px 32px 14px;
    display: flex;
    align-items: stretch;
    justify-content: center;
  }

  .paged-stage {
    position: relative;
    overflow: hidden;
    margin: 0 auto;
    flex-shrink: 0;
  }

  .paged-track {
    position: relative;
    column-fill: auto;
    column-rule: none;
    transition: transform 0.22s cubic-bezier(0.22, 0.61, 0.36, 1);
    will-change: transform;
  }

  .paged-track.android-track {
    transition: none;
  }

  .paged-track.is-dual {
    column-rule: 1px solid color-mix(in srgb, var(--border-subtle) 65%, transparent);
  }

  .paged-meta {
    margin-bottom: 16px;
    padding-bottom: 8px;
  }

  .paged-track :global(pre),
  .paged-track :global(table),
  .paged-track :global(.reed-mermaid-canvas) {
    max-height: calc(var(--paged-stage-height, 560px) - 24px);
    overflow: auto;
  }

  /* Keep an adjacent heading with the table instead of leaving a mostly
     empty page before a tall, internally scrollable table on narrow phones. */
  :global(.mobile-shell) .paged-track :global(:is(h1, h2, h3, h4) + table) {
    margin-top: 0.5em;
    max-height: max(3em, calc(var(--paged-stage-height, 560px) - 6em));
  }

  .paged-track :global(img) {
    max-height: calc(var(--paged-stage-height, 560px) - 24px);
    object-fit: contain;
  }

  .paged-track :global(pre),
  .paged-track :global(blockquote),
  .paged-track :global(figure),
  .paged-track :global(.reed-code-block),
  .paged-track :global(.reed-mermaid-block),
  .paged-track :global(.reed-math-block) {
    break-inside: avoid;
  }

  .paged-track :global(h1),
  .paged-track :global(h2),
  .paged-track :global(h3),
  .paged-track :global(h4) {
    break-after: avoid;
  }

  .paged-end-sentinel {
    display: block;
    width: 0;
    height: 0;
    margin: 0;
    padding: 0;
    overflow: hidden;
    pointer-events: none;
  }

  .page-flip-bar {
    height: 40px;
    padding: 0 24px;
    border-top: 1px solid color-mix(in srgb, var(--border-subtle) 65%, transparent);
    background: color-mix(in srgb, var(--bg-paper) 92%, var(--bg-sidebar));
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-shrink: 0;
    user-select: none;
  }

  .flip-btn {
    height: 26px;
    padding: 0 11px;
    border-radius: var(--radius-sm);
    border: 1px solid transparent;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    cursor: pointer;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .flip-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .flip-btn:disabled {
    opacity: 0.35;
    cursor: not-allowed;
  }

  .flip-status {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .flip-badge {
    padding: 1px 6px;
    border-radius: 999px;
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    background: var(--bg-active);
    color: var(--text-accent);
  }

  .flip-sec {
    color: var(--text-muted);
  }

  :global(.reed-block-id) {
    margin-left: 0.45em;
    font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    font-size: 0.72em;
    color: var(--text-muted);
    opacity: 0.65;
    user-select: none;
  }

  :global(.reed-block-flash) {
    border-radius: 6px;
    animation: reed-block-flash-anim 2s ease-out;
  }

  @keyframes reed-block-flash-anim {
    0% {
      background-color: color-mix(in srgb, var(--text-accent) 26%, transparent);
    }
    100% {
      background-color: transparent;
    }
  }

  @media (max-width: 900px) {
    .reader-scroll {
      padding: 16px 14px 48px;
    }

    .reader-scroll.is-paginated {
      padding: 14px 16px 10px;
    }

    .reader-container {
      padding: 24px 20px 36px;
    }
  }

  .reader-scroll.android-comic {
    touch-action: pan-x pan-y;
    padding: 0;
    overscroll-behavior: contain;
  }
  .android-comic .reader-container { padding: 0; max-width: none; }
  .android-comic .doc-meta,
  .android-comic :global(.cbz-meta),
  .android-comic :global(.cbz-page-caption),
  .android-comic .paged-end-sentinel { display: none; }
  .android-comic .cbz-strip { width: var(--comic-size); }
  .android-comic .paged-track { column-width: auto !important; column-rule: none; }
  .android-comic.is-paginated :global(.md-prose.is-cbz .cbz-reader) {
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: var(--comic-width);
    gap: var(--comic-gap);
    height: var(--paged-stage-height);
  }
  .android-comic.is-paginated :global(figure.cbz-page) {
    height: var(--paged-stage-height);
    overflow: auto;
    overscroll-behavior: contain;
    touch-action: pan-x pan-y;
  }
  .android-comic.is-paginated.reverse-pair :global(figure.cbz-page:nth-of-type(odd)) {
    transform: translateX(calc(100% + var(--comic-gap)));
  }
  .android-comic.is-paginated.reverse-pair :global(figure.cbz-page:nth-of-type(even)) {
    transform: translateX(calc(-100% - var(--comic-gap)));
  }
  .android-comic.is-paginated :global(.md-prose.is-cbz figure.cbz-page img) {
    width: var(--comic-size);
    height: var(--comic-size);
    max-width: none;
    max-height: none;
    object-fit: contain;
    border-radius: 0;
    box-shadow: none;
  }
</style>
