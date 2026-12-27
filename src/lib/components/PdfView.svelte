<script module lang="ts">
  import type { PdfExtractPagePayload as PdfExtractPayload } from '../types';

  export type MobilePdfAction = 'in' | 'out' | 'width' | 'rotate' | 'thumbs' | 'crop' | 'filter' | 'dual';

  export interface MobilePdfControls {
    zoom: number;
    filter: string;
    canDual: boolean;
    active: Partial<Record<MobilePdfAction, boolean>>;
  }

  export interface ParsedPdfDestination {
    mode: string | null;
    named: string | null;
    ref: { num: number; gen: number } | null;
    pageIndex: number | null;
    left: number | null;
    top: number | null;
  }

  export interface PdfDestDocumentLike {
    getDestination(name: string): Promise<unknown>;
    getPageIndex(ref: unknown): Promise<number>;
  }

  export interface ResolvedPdfDestTarget {
    pageNumber: number;
    mode: string | null;
    left: number | null;
    top: number | null;
  }

  export interface PdfPageBoxLike {
    rotation: number;
    viewBoxXMin: number;
    viewBoxXMax: number;
    viewBoxYMin: number;
    viewBoxYMax: number;
  }

  export interface PdfExtractRenderTaskLike {
    promise: Promise<void>;
    cancel?: () => void;
  }

  export interface PdfExtractViewportLike {
    width: number;
    height: number;
  }

  export interface PdfExtractPageLike {
    rotate?: number | null;
    getViewport: (params: { scale?: number; rotation?: number }) => PdfExtractViewportLike;
    render: (params: { canvasContext: unknown; viewport: unknown }) => PdfExtractRenderTaskLike;
  }

  export interface PdfExtractCanvasLike {
    width: number;
    height: number;
    getContext: (
      contextId: '2d',
    ) => { fillStyle?: string; fillRect?: (x: number, y: number, w: number, h: number) => void } | null;
    toDataURL: (type?: string, quality?: number) => string;
  }

  export interface PdfExtractPageLease {
    page: PdfExtractPageLike;
    release?: () => void;
  }

  export interface PdfExtractRenderOptions {
    pageNumbers: number[];
    scale: number;
    userRotation: number;
    acquirePage: (pageNum: number) => Promise<PdfExtractPageLease>;
    createCanvas: () => PdfExtractCanvasLike;
    onProgress: (done: number, total: number) => void;
    isCancelled: () => boolean;
    pollIntervalMs?: number;
  }

  function toFiniteNumber(value: unknown): number | null {
    return typeof value === 'number' && Number.isFinite(value) ? value : null;
  }

  function normalizeQuarterRotation(rotation: unknown): number {
    const n = typeof rotation === 'number' && Number.isFinite(rotation) ? Math.round(rotation) : 0;
    return ((n % 360) + 360) % 360;
  }

  /**
   * PDF pages may carry a built-in /Rotate (page.rotate). The main canvas combines
   * it with the user's clockwise rotation, so thumbnails, the page-extract renderer
   * and every render key must use this exact same effective rotation.
   */
  export function effectivePdfRotation(
    pageRotate: number | null | undefined,
    userRotation: number,
  ): number {
    return (normalizeQuarterRotation(pageRotate) + normalizeQuarterRotation(userRotation)) % 360;
  }

  /**
   * Parse the shapes `annotation.dest` / `getDestination()` can take in pdf.js:
   * a named destination string, a 0-based page index, or an explicit destination
   * array `[pageRef | pageIndex, { name: 'XYZ' | 'FitH' | ... }, ...args]`
   * (pdf.js clones the PDF Name into `{ name }`; some producers instead expose
   * the coordinates directly on the second object).
   */
  export function parsePdfDestination(dest: unknown): ParsedPdfDestination | null {
    if (dest === null || dest === undefined) return null;
    if (typeof dest === 'string') {
      const named = dest.trim();
      return named ? { mode: null, named, ref: null, pageIndex: null, left: null, top: null } : null;
    }
    if (typeof dest === 'number') {
      if (!Number.isFinite(dest)) return null;
      return { mode: null, named: null, ref: null, pageIndex: Math.trunc(dest), left: null, top: null };
    }
    if (Array.isArray(dest)) {
      if (dest.length === 0) return null;
      const head = dest[0];
      let ref: { num: number; gen: number } | null = null;
      let pageIndex: number | null = null;
      let named: string | null = null;
      if (typeof head === 'number' && Number.isFinite(head)) {
        pageIndex = Math.trunc(head);
      } else if (typeof head === 'string') {
        named = head.trim() || null;
      } else if (head && typeof head === 'object') {
        const obj = head as Record<string, unknown>;
        const num = toFiniteNumber(obj.num);
        if (num !== null) {
          ref = { num, gen: toFiniteNumber(obj.gen) ?? 0 };
        } else if (typeof obj.name === 'string' && obj.name.trim()) {
          named = obj.name.trim();
        } else {
          return null;
        }
      } else {
        return null;
      }

      let mode: string | null = null;
      let left: number | null = null;
      let top: number | null = null;
      const second = dest[1];
      if (typeof second === 'string') {
        mode = second;
      } else if (second && typeof second === 'object') {
        const obj = second as Record<string, unknown>;
        if (typeof obj.name === 'string') mode = obj.name;
        left = toFiniteNumber(obj.left);
        top = toFiniteNumber(obj.top);
      }
      const args = dest.slice(2);
      const arg = (idx: number) => toFiniteNumber(args[idx]);
      switch ((mode ?? '').toUpperCase()) {
        case 'XYZ':
          if (left === null) left = arg(0);
          if (top === null) top = arg(1);
          break;
        case 'FITH':
        case 'FITBH':
          if (top === null) top = arg(0);
          break;
        case 'FITV':
        case 'FITBV':
          if (left === null) left = arg(0);
          break;
        case 'FITR':
          if (left === null) left = arg(0);
          if (top === null) top = arg(3);
          break;
        default:
          break;
      }
      return { mode, named, ref, pageIndex, left, top };
    }
    if (typeof dest === 'object') {
      const obj = dest as Record<string, unknown>;
      const pageIndex = toFiniteNumber(obj.pageIndex) ?? toFiniteNumber(obj.page);
      if (pageIndex !== null) {
        return {
          mode: null,
          named: null,
          ref: null,
          pageIndex: Math.trunc(pageIndex),
          left: toFiniteNumber(obj.left),
          top: toFiniteNumber(obj.top),
        };
      }
      if (typeof obj.name === 'string' && obj.name.trim()) {
        return {
          mode: null,
          named: obj.name.trim(),
          ref: null,
          pageIndex: null,
          left: toFiniteNumber(obj.left),
          top: toFiniteNumber(obj.top),
        };
      }
    }
    return null;
  }

  /**
   * Resolve a named destination or an indirect page reference into a 1-based page
   * number plus optional in-page PDF coordinates.
   */
  export async function resolvePdfDestinationTarget(
    docProxy: PdfDestDocumentLike,
    rawDest: unknown,
  ): Promise<ResolvedPdfDestTarget | null> {
    let parsed = parsePdfDestination(rawDest);
    if (!parsed) return null;
    if (parsed.pageIndex === null && parsed.ref === null && parsed.named) {
      let resolved: unknown = null;
      try {
        resolved = await docProxy.getDestination(parsed.named);
      } catch {
        return null;
      }
      const fromName = parsePdfDestination(resolved);
      if (!fromName || fromName.named) return null;
      parsed = fromName;
    }
    let pageIndex = parsed.pageIndex;
    if (pageIndex === null && parsed.ref !== null) {
      try {
        pageIndex = await docProxy.getPageIndex(parsed.ref);
      } catch {
        return null;
      }
    }
    if (pageIndex === null || !Number.isFinite(pageIndex)) return null;
    const idx = Math.trunc(pageIndex);
    if (idx < 0) return null;
    return { pageNumber: idx + 1, mode: parsed.mode, left: parsed.left, top: parsed.top };
  }

  /**
   * Convert PDF user-space destination coordinates into a 0..1 vertical offset
   * within the target page, taking the page's built-in /Rotate and the viewer's
   * user rotation into account. This mirrors pdf.js PageViewport maths at scale 1:
   *   rot 0:   viewportY = viewBoxYMax - y
   *   rot 180: viewportY = y - viewBoxYMin
   *   rot 90:  viewportY = x - viewBoxXMin
   *   rot 270: viewportY = viewBoxXMax - x
   */
  export function computePdfDestinationVerticalRatio(
    dest: { mode?: string | null; left?: number | null; top?: number | null },
    page: PdfPageBoxLike,
    userRotation: number,
  ): number {
    const effective = effectivePdfRotation(page.rotation, userRotation);
    const spanX = page.viewBoxXMax - page.viewBoxXMin;
    const spanY = page.viewBoxYMax - page.viewBoxYMin;
    const left = toFiniteNumber(dest.left);
    const top = toFiniteNumber(dest.top);
    const mode = (dest.mode ?? '').toUpperCase();
    let x: number | null = null;
    let y: number | null = null;
    switch (mode) {
      case 'XYZ':
        x = left;
        y = top;
        break;
      case 'FITH':
      case 'FITBH':
        y = top;
        break;
      case 'FITV':
      case 'FITBV':
        x = left;
        break;
      case 'FITR':
        x = left;
        y = top;
        break;
      default:
        // Normalised destination objects without an explicit mode behave like XYZ.
        x = left;
        y = top;
        break;
    }
    let ratio = 0;
    if (effective === 0) {
      if (y !== null && spanY > 0) ratio = (page.viewBoxYMax - y) / spanY;
    } else if (effective === 180) {
      if (y !== null && spanY > 0) ratio = (y - page.viewBoxYMin) / spanY;
    } else if (effective === 90) {
      if (x !== null && spanX > 0) ratio = (x - page.viewBoxXMin) / spanX;
    } else if (effective === 270) {
      if (x !== null && spanX > 0) ratio = (page.viewBoxXMax - x) / spanX;
    }
    if (!Number.isFinite(ratio)) return 0;
    return Math.min(1, Math.max(0, ratio));
  }

  /**
   * Render the requested pages to JPEG payloads for the "extract pages" feature.
   * Every page uses `page.rotate + userRotation` (identical to the main canvas),
   * checks `isCancelled` before/after each async step and polls it while pdf.js is
   * rendering so the active RenderTask is cancelled promptly; once cancelled no
   * progress is reported and no payloads are returned.
   */
  export async function renderPdfPagesForExtract(
    options: PdfExtractRenderOptions,
  ): Promise<PdfExtractPayload[]> {
    const { pageNumbers, scale, userRotation, acquirePage, createCanvas, onProgress, isCancelled } =
      options;
    const pollIntervalMs = options.pollIntervalMs ?? 32;
    const cancelledError = () => new Error('已取消页面提取。');
    const throwIfCancelled = () => {
      if (isCancelled()) throw cancelledError();
    };
    const results: PdfExtractPayload[] = [];
    const total = pageNumbers.length;
    for (let i = 0; i < total; i += 1) {
      throwIfCancelled();
      const pageNum = pageNumbers[i];
      let release: (() => void) | undefined;
      let canvas: PdfExtractCanvasLike | null = null;
      let renderTask: PdfExtractRenderTaskLike | null = null;
      let cancelPoll: ReturnType<typeof setInterval> | null = null;
      try {
        const lease = await acquirePage(pageNum);
        release = lease.release;
        const page = lease.page;
        throwIfCancelled();
        const effectiveRot = effectivePdfRotation(page.rotate, userRotation);
        const vpBase = page.getViewport({ scale: 1, rotation: effectiveRot });
        const clampedScale = Math.min(3.5, Math.max(1.0, scale));
        const vp = page.getViewport({ scale: clampedScale, rotation: effectiveRot });
        canvas = createCanvas();
        canvas.width = Math.max(1, Math.round(vp.width));
        canvas.height = Math.max(1, Math.round(vp.height));
        const ctx = canvas.getContext('2d');
        if (!ctx) {
          throw new Error('无法创建离屏画布上下文。');
        }
        ctx.fillStyle = '#ffffff';
        ctx.fillRect?.(0, 0, canvas.width, canvas.height);
        throwIfCancelled();
        const task = page.render({ canvasContext: ctx, viewport: vp });
        renderTask = task;
        cancelPoll = setInterval(() => {
          if (!isCancelled()) return;
          try {
            task.cancel?.();
          } catch {
            // Ignore already-settled render tasks.
          }
        }, pollIntervalMs);
        try {
          await task.promise;
        } catch (err) {
          if (isCancelled()) throw cancelledError();
          throw err;
        } finally {
          if (cancelPoll !== null) {
            clearInterval(cancelPoll);
            cancelPoll = null;
          }
          renderTask = null;
        }
        // Drop the image as soon as cancellation is observed: before the expensive
        // synchronous JPEG encoding and again before reporting progress/returning.
        throwIfCancelled();
        const dataUrl = canvas.toDataURL('image/jpeg', 0.92);
        throwIfCancelled();
        const commaIdx = dataUrl.indexOf(',');
        const jpegBase64 = commaIdx >= 0 ? dataUrl.slice(commaIdx + 1) : '';
        if (!jpegBase64) {
          throw new Error(`第 ${pageNum} 页图像编码失败。`);
        }
        results.push({
          widthPt: vpBase.width,
          heightPt: vpBase.height,
          jpegBase64,
        });
        onProgress(i + 1, total);
      } finally {
        if (cancelPoll !== null) {
          clearInterval(cancelPoll);
          cancelPoll = null;
        }
        if (renderTask) {
          try {
            renderTask.cancel?.();
          } catch {
            // Ignore already-settled render tasks.
          }
          renderTask = null;
        }
        if (canvas) {
          canvas.width = 0;
          canvas.height = 0;
        }
        try {
          release?.();
        } catch {
          // Ignore page cleanup errors.
        }
      }
    }
    throwIfCancelled();
    return results;
  }
</script>

<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import * as pdfjsLib from 'pdfjs-dist/legacy/build/pdf.mjs';
  import pdfWorkerUrl from 'pdfjs-dist/legacy/build/pdf.worker.min.mjs?url';
  import type {
    PDFDocumentLoadingTask,
    PDFDocumentProxy,
    PDFPageProxy,
    RenderTask,
  } from 'pdfjs-dist';

  import {
    clearDocumentFind,
    collectTextRanges,
    MAX_FIND_MATCHES,
    scrollRangeIntoCenter,
    setHighlightRanges,
    wrapMatchIndex,
  } from '../findInDocument';
  import { HIGHLIGHT_COLORS } from '../annotations';
  import {
    computeCropTransform,
    detectCanvasCropBox,
    findPdfAnnotationRange,
    getPdfAnnotationPage,
    nextPdfColorFilter,
    PDF_FILTER_OPTIONS,
    type PdfColorFilter,
    type PdfCropBox,
  } from '../pdfEnhance';
  import { clampPinchScale, isCenterTapZone } from '../platform';
  import { validateSafeExternalUrl } from '../urlSafety';
  import type {
    Annotation,
    AnnotationAnchor,
    HighlightColor,
    PdfExtractPagePayload,
    ReadingPosition,
    RenderedDocument,
    TocItem,
  } from '../types';

  if (typeof window !== 'undefined' && !pdfjsLib.GlobalWorkerOptions.workerSrc) {
    pdfjsLib.GlobalWorkerOptions.workerSrc = pdfWorkerUrl;
  }

  const SMALL_PDF_THRESHOLD = 2 * 1024 * 1024;
  const MAX_RENDERED_PAGES = 10;
  const MIN_PDF_SCALE = 0.25;
  const MAX_PDF_SCALE = 3.0;
  const FIT_MAX_PDF_SCALE = 2.4;

  interface Props {
    document: RenderedDocument;
    initialPosition: ReadingPosition | null;
    annotations?: Annotation[];
    activeAnnotationId?: string | null;
    focusMode?: boolean;
    mobileMode?: boolean;
    isSecondary?: boolean;
    busy?: boolean;
    onTapCenter?: () => void;
    onUserManualScroll?: () => void;
    onPositionChange: (path: string, position: ReadingPosition) => void;
    onActiveHeadingChange: (headingId: string | null) => void;
    onProgressChange: (ratio: number) => void;
    onOutlineLoaded: (items: TocItem[]) => void;
    onCurrentPageChange?: (page: number) => void;
    onSelectAnnotation?: (id: string) => void;
    onCreateAnnotation?: (
      anchor: AnnotationAnchor,
      color: HighlightColor,
      note: string,
    ) => Promise<Annotation | null> | void;
    onLookupDictionary?: (term: string, rect: DOMRect, anchor?: AnnotationAnchor | null) => void;
    onRequestExternalUrl?: (url: string) => void;
    onOpenExtractPages?: (currentPage: number, totalPages: number) => void;
    onDocumentReady?: () => void;
    onReaderContextMenu?: (
      event: MouseEvent,
      info: {
        selectionText: string;
        linkUrl: string | null;
        imageMedia: null;
      },
    ) => void;
  }

  interface PageLayoutMeta {
    widthPt: number;
    heightPt: number;
    rotation: number;
    viewBoxXMin: number;
    viewBoxXMax: number;
    viewBoxYMin: number;
    viewBoxYMax: number;
    measured: boolean;
  }

  interface PdfOutlineTarget {
    id: string;
    pageNum: number;
    topPt: number | null;
  }

  let {
    document: doc,
    initialPosition,
    annotations = [],
    activeAnnotationId = null,
    focusMode = false,
    mobileMode = false,
    isSecondary = false,
    busy = false,
    onTapCenter,
    onUserManualScroll,
    onPositionChange,
    onActiveHeadingChange,
    onProgressChange,
    onOutlineLoaded,
    onCurrentPageChange,
    onSelectAnnotation,
    onCreateAnnotation,
    onLookupDictionary,
    onRequestExternalUrl,
    onOpenExtractPages,
    onDocumentReady,
    onReaderContextMenu,
  }: Props = $props();

  class ScopedPdfRangeTransport extends pdfjsLib.PDFDataRangeTransport {
    private readonly url: string;
    private readonly controller: AbortController;
    private readonly onFatalError: (err: Error) => void;
    private reportedError = false;

    constructor(length: number, url: string, onFatalError: (err: Error) => void) {
      super(length, null);
      this.url = url;
      this.controller = new AbortController();
      this.onFatalError = onFatalError;
    }

    override requestDataRange(begin: number, end: number): void {
      if (end <= begin) return;
      const inclusiveEnd = Math.max(begin, end - 1);
      fetch(this.url, {
        method: 'GET',
        headers: {
          Range: `bytes=${begin}-${inclusiveEnd}`,
        },
        signal: this.controller.signal,
      })
        .then(async (res) => {
          if (!res.ok && res.status !== 206) {
            throw new Error(`PDF range request failed: ${res.status}`);
          }
          const buf = await res.arrayBuffer();
          if (this.controller.signal.aborted) return;
          this.onDataRange(begin, new Uint8Array(buf));
        })
        .catch((err) => {
          if (this.controller.signal.aborted || (err instanceof Error && err.name === 'AbortError')) {
            return;
          }
          if (!this.reportedError) {
            this.reportedError = true;
            this.abort();
            this.onFatalError(err instanceof Error ? err : new Error(String(err)));
          }
        });
    }

    override abort(): void {
      this.controller.abort();
    }
  }

  let viewportEl = $state<HTMLDivElement | null>(null);
  let viewportWidth = $state(760);

  let pdfLoading = $state(true);
  let pdfError = $state<string | null>(null);
  let totalPages = $state(0);
  let currentPage = $state(1);
  let pageInput = $state('1');

  let zoomMode = $state<'fit-width' | 'custom'>('fit-width');
  let customScale = $state(1.0);
  let userRotation = $state<0 | 90 | 180 | 270>(0);
  let colorFilter = $state<PdfColorFilter>('original');
  let cropMargins = $state(false);
  let pageCropBoxes = $state<Record<number, PdfCropBox | null>>({});
  let pendingAnnotationHighlightId = $state<string | null>(null);
  const currentFilterOption = $derived(
    PDF_FILTER_OPTIONS.find((opt) => opt.id === colorFilter) ?? PDF_FILTER_OPTIONS[0],
  );
  let dualPage = $state(false);
  let pageMetas = $state<PageLayoutMeta[]>([]);
  let pdfSelectionPill = $state<{
    x: number;
    y: number;
    rect: DOMRect;
    anchor: AnnotationAnchor;
  } | null>(null);
  let pdfMouseUpTimer: ReturnType<typeof setTimeout> | null = null;

  // Thumbnail drawer state (v1.5.0)
  const MAX_RENDERED_THUMBS = 32;
  let showThumbs = $state(false);
  let thumbScrollEl = $state<HTMLDivElement | null>(null);
  let thumbObserver: IntersectionObserver | null = null;
  const thumbCanvasEls = new Map<number, HTMLCanvasElement>();
  const thumbItemEls = new Map<number, HTMLButtonElement>();
  const visibleThumbPages = new Set<number>();
  const renderedThumbPages = new Set<number>();
  // Cache key per rendered thumbnail: includes the effective rotation so a stale
  // render can never satisfy a newer rotation. `activeThumbTasks` tracks the
  // in-flight pdf.js RenderTask per page and `pendingThumbTasks` lets a new queue
  // wait for a cancelled task to settle before touching the same canvas again.
  const thumbRenderedKeys = new Map<number, string>();
  const activeThumbTasks = new Map<number, RenderTask>();
  const pendingThumbTasks = new Map<number, Promise<void>>();
  let thumbQueueRunning = false;
  let thumbEpoch = 0;

  function cancelThumbRender(pageNum: number) {
    const task = activeThumbTasks.get(pageNum);
    if (!task) return;
    activeThumbTasks.delete(pageNum);
    try {
      task.cancel();
    } catch {
      // Ignore already-completed cancellation
    }
  }

  function cancelAllThumbRenders() {
    for (const pageNum of Array.from(activeThumbTasks.keys())) {
      cancelThumbRender(pageNum);
    }
    activeThumbTasks.clear();
  }

  function clearThumbState() {
    thumbEpoch += 1;
    // Invalidate the queue generation and cancel every in-flight thumbnail
    // RenderTask (rotation change, document reload, drawer close, doc cleanup).
    cancelAllThumbRenders();
    if (thumbObserver) {
      thumbObserver.disconnect();
      thumbObserver = null;
    }
    visibleThumbPages.clear();
    for (const pageNum of renderedThumbPages) {
      const c = thumbCanvasEls.get(pageNum);
      if (c) {
        c.width = 0;
        c.height = 0;
      }
    }
    renderedThumbPages.clear();
    thumbRenderedKeys.clear();
    thumbQueueRunning = false;
  }

  function registerThumbItem(node: HTMLButtonElement, pageNum: number) {
    thumbItemEls.set(pageNum, node);
    thumbObserver?.observe(node);
    return {
      destroy() {
        thumbObserver?.unobserve(node);
        thumbItemEls.delete(pageNum);
      },
    };
  }

  function registerThumbCanvas(node: HTMLCanvasElement, pageNum: number) {
    thumbCanvasEls.set(pageNum, node);
    return {
      destroy() {
        cancelThumbRender(pageNum);
        node.width = 0;
        node.height = 0;
        renderedThumbPages.delete(pageNum);
        thumbRenderedKeys.delete(pageNum);
        thumbCanvasEls.delete(pageNum);
      },
    };
  }

  function pumpThumbQueue() {
    if (thumbQueueRunning || !showThumbs || !pdfDoc) return;
    thumbQueueRunning = true;
    const myEpoch = thumbEpoch;
    const myDoc = pdfDoc;
    const myRotation = userRotation;
    void (async () => {
      try {
        while (showThumbs && myEpoch === thumbEpoch && pdfDoc === myDoc) {
          let nextPage: number | null = null;
          for (const p of visibleThumbPages) {
            if (!renderedThumbPages.has(p) && thumbCanvasEls.has(p)) {
              nextPage = p;
              break;
            }
          }
          if (nextPage === null) break;
          const canvas = thumbCanvasEls.get(nextPage);
          if (!canvas) continue;
          let tempProxy: PDFPageProxy | null = null;
          try {
            const page = pageProxies.get(nextPage) ?? (tempProxy = await myDoc.getPage(nextPage));
            if (myEpoch !== thumbEpoch || pdfDoc !== myDoc || !showThumbs) break;
            if (thumbCanvasEls.get(nextPage) !== canvas) continue;
            // If a previous (cancelled) task is still settling on this canvas, wait
            // for it before starting a new render so two tasks never race.
            const prior = pendingThumbTasks.get(nextPage);
            if (prior) {
              await prior;
              if (myEpoch !== thumbEpoch || pdfDoc !== myDoc || !showThumbs) break;
              if (thumbCanvasEls.get(nextPage) !== canvas) continue;
            }
            const effectiveRot = effectivePdfRotation(page.rotate, myRotation);
            const targetW = 108;
            const dpr = Math.min(window.devicePixelRatio || 1, 2);
            const renderKey = `${effectiveRot}|${dpr}|${targetW}`;
            if (renderedThumbPages.has(nextPage) && thumbRenderedKeys.get(nextPage) === renderKey) {
              continue;
            }
            // Anything previously cached for this canvas is now stale.
            cancelThumbRender(nextPage);
            renderedThumbPages.delete(nextPage);
            thumbRenderedKeys.delete(nextPage);
            const vpBase = page.getViewport({ scale: 1, rotation: effectiveRot });
            const scale = targetW / Math.max(1, vpBase.width);
            const vp = page.getViewport({ scale: scale * dpr, rotation: effectiveRot });
            canvas.width = Math.max(1, Math.round(vp.width));
            canvas.height = Math.max(1, Math.round(vp.height));
            canvas.style.width = `${targetW}px`;
            canvas.style.height = `${Math.max(1, Math.round(vpBase.height * scale))}px`;
            const ctx = canvas.getContext('2d');
            if (ctx) {
              ctx.fillStyle = '#ffffff';
              ctx.fillRect(0, 0, canvas.width, canvas.height);
              const task = page.render({ canvasContext: ctx, viewport: vp });
              activeThumbTasks.set(nextPage, task);
              const settled: Promise<void> = task.promise.then(
                () => undefined,
                () => undefined,
              );
              pendingThumbTasks.set(nextPage, settled);
              let renderedOk = false;
              try {
                await task.promise;
                renderedOk = true;
              } catch {
                // Cancelled (rotation/reload/drawer close) or failed: leave the
                // page unrendered so a later queue can try again.
                renderedOk = false;
              } finally {
                if (activeThumbTasks.get(nextPage) === task) {
                  activeThumbTasks.delete(nextPage);
                }
                if (pendingThumbTasks.get(nextPage) === settled) {
                  pendingThumbTasks.delete(nextPage);
                }
              }
              if (!renderedOk) continue;
              // Only the latest generation may publish pixels/cache entries.
              if (myEpoch !== thumbEpoch || pdfDoc !== myDoc || !showThumbs) break;
              if (thumbCanvasEls.get(nextPage) !== canvas) continue;
              renderedThumbPages.add(nextPage);
              thumbRenderedKeys.set(nextPage, renderKey);
            }
            // Evict distant rendered thumbnails when cap exceeded
            if (renderedThumbPages.size > MAX_RENDERED_THUMBS) {
              const candidates = Array.from(renderedThumbPages)
                .filter((p) => !visibleThumbPages.has(p))
                .sort((a, b) => Math.abs(b - currentPage) - Math.abs(a - currentPage));
              while (renderedThumbPages.size > MAX_RENDERED_THUMBS && candidates.length > 0) {
                const evict = candidates.shift()!;
                const c = thumbCanvasEls.get(evict);
                if (c) {
                  c.width = 0;
                  c.height = 0;
                }
                renderedThumbPages.delete(evict);
                thumbRenderedKeys.delete(evict);
              }
            }
          } catch {
            // Skip individual thumbnail error
          } finally {
            if (tempProxy && !pageProxies.has(nextPage)) {
              try {
                tempProxy.cleanup();
              } catch {
                // ignore
              }
            }
          }
        }
      } finally {
        if (myEpoch === thumbEpoch) {
          thumbQueueRunning = false;
        }
      }
    })();
  }

  $effect(() => {
    const active = showThumbs && !pdfLoading && totalPages > 0;
    const rot = userRotation;
    void rot;
    const rootEl = thumbScrollEl;
    if (!active || !rootEl) {
      clearThumbState();
      return;
    }
    clearThumbState();
    const obs = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const p = Number.parseInt((entry.target as HTMLElement).dataset.thumbPage ?? '', 10);
          if (Number.isNaN(p)) continue;
          if (entry.isIntersecting) visibleThumbPages.add(p);
          else visibleThumbPages.delete(p);
        }
        pumpThumbQueue();
      },
      { root: rootEl, rootMargin: '160px 0px', threshold: 0.01 },
    );
    thumbObserver = obs;
    for (const [, el] of thumbItemEls) {
      obs.observe(el);
    }
    return () => {
      clearThumbState();
    };
  });

  $effect(() => {
    if (!showThumbs) return;
    const btn = thumbItemEls.get(currentPage);
    btn?.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
  });

  export async function renderPagesForExtract(
    pageNumbers: number[],
    scale: number,
    onProgress: (done: number, total: number) => void,
    isCancelled: () => boolean,
  ): Promise<PdfExtractPagePayload[]> {
    const docProxy = pdfDoc;
    if (!docProxy) {
      throw new Error('PDF 文档尚未加载完成。');
    }
    const activeDoc = docProxy;
    return renderPdfPagesForExtract({
      pageNumbers,
      scale,
      userRotation,
      acquirePage: async (pageNum) => {
        const cached = pageProxies.get(pageNum);
        if (cached) {
          return { page: cached as unknown as PdfExtractPageLike };
        }
        const tempProxy = await activeDoc.getPage(pageNum);
        return {
          page: tempProxy as unknown as PdfExtractPageLike,
          release: () => {
            if (!pageProxies.has(pageNum)) {
              try {
                tempProxy.cleanup();
              } catch {
                // ignore
              }
            }
          },
        };
      },
      createCanvas: () => document.createElement('canvas') as unknown as PdfExtractCanvasLike,
      onProgress,
      isCancelled,
    });
  }

  export function getCurrentPage(): number {
    return currentPage;
  }

  export function getTotalPages(): number {
    return totalPages;
  }

  export function getMobileControls(): MobilePdfControls {
    return {
      zoom: displayZoomPercent,
      filter: currentFilterOption.label,
      canDual: canShowDual,
      active: {
        width: zoomMode === 'fit-width',
        thumbs: showThumbs,
        crop: cropMargins,
        dual: effectiveDual,
      },
    };
  }

  export function runMobileAction(action: MobilePdfAction) {
    if (!mobileMode || pdfLoading || !totalPages) return;
    switch (action) {
      case 'in': return zoomIn();
      case 'out': return zoomOut();
      case 'width': return setFitWidth();
      case 'rotate': return rotateClockwise();
      case 'dual': return toggleDualPage();
      case 'thumbs': showThumbs = !showThumbs; break;
      case 'crop': cropMargins = !cropMargins; break;
      case 'filter': colorFilter = nextPdfColorFilter(colorFilter); break;
    }
  }

  export function stepPage(delta: 1 | -1): void {
    if (totalPages === 0) return;
    const next = Math.min(totalPages, Math.max(1, currentPage + delta));
    if (next !== currentPage) {
      jumpToPage(next);
    }
  }

  export function scrollByPixels(dy: number): boolean {
    if (!viewportEl) return false;
    const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
    if (maxScroll <= 0) return false;
    const next = Math.min(maxScroll, Math.max(0, viewportEl.scrollTop + dy));
    if (next <= viewportEl.scrollTop + 0.01 && dy > 0 && viewportEl.scrollTop >= maxScroll - 1) {
      return false;
    }
    viewportEl.scrollTop = next;
    return next < maxScroll - 1;
  }

  export function extractSelectionPageAnchor(): AnnotationAnchor | null {
    if (!viewportEl) return null;
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) return null;
    const exact = sel.toString().replace(/\s+/g, ' ').trim();
    if (!exact) return null;
    const range = sel.getRangeAt(0);
    const node = range.commonAncestorContainer;
    const el = node instanceof Element ? node : node.parentElement;
    if (!el || !viewportEl.contains(el)) return null;
    const slot = el.closest('.pdf-page-slot[data-page]') as HTMLElement | null;
    const rawPage = slot?.dataset.page;
    const pageNum = rawPage ? Number.parseInt(rawPage, 10) : currentPage;
    const safePage = Number.isFinite(pageNum) && pageNum >= 1 ? pageNum : Math.max(1, currentPage);
    return {
      exact: exact.slice(0, 4000),
      prefix: '',
      suffix: '',
      sourceLine: safePage,
      sectionIndex: safePage - 1,
      headingId: `pdf-page-${safePage}`,
      headingTitle: `第 ${safePage} 页`,
    };
  }

  function handlePdfMouseUp(event: MouseEvent) {
    if (event.button !== 0 || !viewportEl || !onCreateAnnotation) return;
    const target = event.target instanceof Element ? event.target : null;
    if (target?.closest('.pdf-sel-pill')) return;
    if (pdfMouseUpTimer) clearTimeout(pdfMouseUpTimer);
    pdfMouseUpTimer = setTimeout(() => {
      pdfMouseUpTimer = null;
      const anchor = extractSelectionPageAnchor();
      const sel = window.getSelection();
      if (!anchor || !sel || sel.isCollapsed || sel.rangeCount === 0) {
        pdfSelectionPill = null;
        return;
      }
      const rect = sel.getRangeAt(0).getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) {
        pdfSelectionPill = null;
        return;
      }
      const x = Math.min(Math.max(12, rect.left + rect.width / 2 - 84), window.innerWidth - 180);
      const y =
        rect.top > 52
          ? Math.max(12, rect.top - 42)
          : Math.max(12, Math.min(rect.bottom + 8, window.innerHeight - 48));
      pdfSelectionPill = { x, y, rect, anchor };
    }, 12);
  }

  function handleQuickPdfAnnotate(color: HighlightColor) {
    const pending = pdfSelectionPill;
    if (!pending || !onCreateAnnotation) return;
    pdfSelectionPill = null;
    window.getSelection()?.removeAllRanges();
    void onCreateAnnotation(pending.anchor, color, '');
  }

  let pdfTouchStart: { x: number; y: number; time: number } | null = null;
  let pdfPinchState: { startDist: number; startScale: number; lastScale: number } | null = null;
  let pdfPinchPreviewRatio = $state(1);
  let lastPdfTap: { x: number; y: number; time: number } | null = null;

  function touchPairDistance(touches: TouchList): number {
    const dx = touches[0].clientX - touches[1].clientX;
    const dy = touches[0].clientY - touches[1].clientY;
    return Math.hypot(dx, dy);
  }

  function handlePdfTouchStart(event: TouchEvent) {
    if (!mobileMode) return;
    if (event.touches.length === 2 && totalPages > 0) {
      pdfTouchStart = null;
      const dist = touchPairDistance(event.touches);
      if (dist > 10) {
        const startScale = pageDisplaySize(currentPage).scale;
        pdfPinchState = { startDist: dist, startScale, lastScale: startScale };
        pdfPinchPreviewRatio = 1;
      }
      return;
    }
    if (event.touches.length !== 1) {
      pdfTouchStart = null;
      return;
    }
    const target = event.target instanceof Element ? event.target : null;
    if (target?.closest('button, input, textarea, select, a, .pdf-sel-pill, .pdf-controls')) {
      pdfTouchStart = null;
      return;
    }
    const t = event.touches[0];
    pdfTouchStart = { x: t.clientX, y: t.clientY, time: Date.now() };
  }

  function handlePdfTouchMove(event: TouchEvent) {
    if (!mobileMode || !pdfPinchState || event.touches.length !== 2) return;
    const dist = touchPairDistance(event.touches);
    const nextScale = clampPinchScale(
      pdfPinchState.startScale,
      pdfPinchState.startDist,
      dist,
      MIN_PDF_SCALE,
      MAX_PDF_SCALE,
    );
    pdfPinchState.lastScale = nextScale;
    pdfPinchPreviewRatio = nextScale / Math.max(0.01, pdfPinchState.startScale);
    event.preventDefault();
  }

  function handlePdfTouchEnd(event: TouchEvent) {
    if (pdfPinchState && event.touches.length < 2) {
      const committed = pdfPinchState.lastScale;
      const changed = Math.abs(committed - pdfPinchState.startScale) >= 0.04;
      pdfPinchState = null;
      pdfPinchPreviewRatio = 1;
      if (changed) {
        applyZoomScale(committed);
      }
      return;
    }
    const start = pdfTouchStart;
    pdfTouchStart = null;
    if (!mobileMode || !start || event.changedTouches.length !== 1) return;
    const sel = window.getSelection();
    if (sel && !sel.isCollapsed) return;
    const t = event.changedTouches[0];
    const dx = t.clientX - start.x;
    const dy = t.clientY - start.y;
    const now = Date.now();
    if (Math.abs(dx) < 12 && Math.abs(dy) < 12 && now - start.time < 300) {
      if (
        lastPdfTap &&
        now - lastPdfTap.time < 280 &&
        Math.hypot(t.clientX - lastPdfTap.x, t.clientY - lastPdfTap.y) < 28
      ) {
        lastPdfTap = null;
        if (zoomMode === 'custom') {
          setFitWidth();
        } else {
          applyZoomScale(Math.min(MAX_PDF_SCALE, pageDisplaySize(currentPage).scale * 1.6));
        }
        return;
      }
      lastPdfTap = { x: t.clientX, y: t.clientY, time: now };
      if (isCenterTapZone(t.clientX, t.clientY, window.innerWidth, window.innerHeight)) {
        onTapCenter?.();
      }
    }
  }

  const canShowDual = $derived(viewportWidth >= 900 && totalPages >= 2);
  const effectiveDual = $derived(dualPage && canShowDual);

  let pdfDoc: PDFDocumentProxy | null = null;
  let loadingTask: PDFDocumentLoadingTask | null = null;
  let activeRangeTransport: ScopedPdfRangeTransport | null = null;
  let fetchAbort: AbortController | null = null;

  let loadEpoch = 0;
  let renderEpoch = 0;
  let pdfSearchEpoch = 0;
  let saveTimer: ReturnType<typeof setTimeout> | null = null;
  let scrollRafId: number | null = null;
  let suppressScrollUntil = 0;
  let skipNextBlurCommit = false;

  interface PdfFindMatch {
    pageNum: number;
    indexInPage: number;
  }

  let jumpEpoch = 0;
  let pdfStepEpoch = 0;
  let pendingScrollToActiveMatch = false;
  let activeFindQuery = '';
  let activeFindCaseSensitive = false;
  let pdfFindMatches: PdfFindMatch[] = [];
  let activePdfFindIndex = -1;
  const pageTextCache = new Map<number, string>();

  function applyPdfFindHighlights(): void {
    if (!activeFindQuery || pdfFindMatches.length === 0) {
      clearDocumentFind();
      return;
    }
    const allRanges: Range[] = [];
    let activeRange: Range | null = null;
    const activeMatch = activePdfFindIndex >= 0 ? pdfFindMatches[activePdfFindIndex] : null;

    for (const [pageNum, textEl] of textEls.entries()) {
      const pageRanges = collectTextRanges(textEl, activeFindQuery, activeFindCaseSensitive);
      for (let i = 0; i < pageRanges.length; i += 1) {
        const range = pageRanges[i];
        allRanges.push(range);
        if (activeMatch && activeMatch.pageNum === pageNum && i === activeMatch.indexInPage) {
          activeRange = range;
        }
      }
    }
    setHighlightRanges(allRanges, activeRange);
  }

  function spreadStartPage(pageNum: number): number {
    return pageNum - ((pageNum - 1) % 2);
  }

  async function focusActivePdfMatch(shouldScroll = true): Promise<void> {
    if (activePdfFindIndex < 0 || !pdfFindMatches[activePdfFindIndex]) return;
    const match = pdfFindMatches[activePdfFindIndex];
    const mySearch = pdfSearchEpoch;
    const myStep = ++pdfStepEpoch;
    pendingScrollToActiveMatch = shouldScroll;

    const spreadStart = spreadStartPage(currentPage);
    const isAlreadyInView = effectiveDual
      ? match.pageNum >= spreadStart && match.pageNum <= spreadStart + 1
      : currentPage === match.pageNum;
    if (!isAlreadyInView) {
      await jumpToPageAsync(match.pageNum);
      if (mySearch !== pdfSearchEpoch || myStep !== pdfStepEpoch) return;
      await tick();
      if (mySearch !== pdfSearchEpoch || myStep !== pdfStepEpoch) return;
    }
    applyPdfFindHighlights();
    const textEl = textEls.get(match.pageNum);
    if (textEl && viewportEl && shouldScroll) {
      const pageRanges = collectTextRanges(textEl, activeFindQuery, activeFindCaseSensitive);
      const targetRange = pageRanges[match.indexInPage];
      if (targetRange) {
        pendingScrollToActiveMatch = false;
        scrollRangeIntoCenter(viewportEl, targetRange);
      }
    }
  }

  export function clearFind(): void {
    pdfSearchEpoch += 1;
    pdfStepEpoch += 1;
    pendingScrollToActiveMatch = false;
    activeFindQuery = '';
    activeFindCaseSensitive = false;
    pdfFindMatches = [];
    activePdfFindIndex = -1;
    clearDocumentFind();
  }

  export async function runFind(
    query: string,
    caseSensitive: boolean,
    shouldScroll = true,
  ): Promise<{ total: number; current: number }> {
    const mySearch = ++pdfSearchEpoch;
    pdfStepEpoch += 1;
    pendingScrollToActiveMatch = false;
    activeFindQuery = query;
    activeFindCaseSensitive = caseSensitive;
    pdfFindMatches = [];
    activePdfFindIndex = -1;
    clearDocumentFind();
    if (!pdfDoc || !query || totalPages === 0) {
      return { total: 0, current: -1 };
    }
    const needle = caseSensitive ? query : query.toLowerCase();
    const docProxy = pdfDoc;
    const found: PdfFindMatch[] = [];

    for (let pageNum = 1; pageNum <= totalPages && found.length < MAX_FIND_MATCHES; pageNum += 1) {
      let text = pageTextCache.get(pageNum);
      if (text === undefined) {
        let fetchedPage: PDFPageProxy | null = null;
        try {
          const page = await docProxy.getPage(pageNum);
          fetchedPage = page;
          if (mySearch !== pdfSearchEpoch || pdfDoc !== docProxy) {
            return { total: 0, current: -1 };
          }
          const content = await page.getTextContent();
          if (mySearch !== pdfSearchEpoch || pdfDoc !== docProxy) {
            return { total: 0, current: -1 };
          }
          text = content.items
            .map((item) => ('str' in item ? item.str : ''))
            .join('');
          pageTextCache.set(pageNum, text);
        } catch {
          if (mySearch !== pdfSearchEpoch || pdfDoc !== docProxy) {
            return { total: 0, current: -1 };
          }
          // Do not permanently cache empty string on transient errors.
          text = '';
        } finally {
          if (fetchedPage && !pageProxies.has(pageNum)) {
            try {
              fetchedPage.cleanup();
            } catch {
              // Ignore cleanup errors
            }
          }
        }
      }
      const haystack = caseSensitive ? text : text.toLowerCase();
      let from = 0;
      let idxInPage = 0;
      while (found.length < MAX_FIND_MATCHES) {
        const pos = haystack.indexOf(needle, from);
        if (pos === -1) break;
        found.push({ pageNum, indexInPage: idxInPage });
        idxInPage += 1;
        from = pos + Math.max(1, needle.length);
      }
    }

    if (mySearch !== pdfSearchEpoch || pdfDoc !== docProxy) {
      return { total: 0, current: -1 };
    }
    pdfFindMatches = found;
    if (found.length === 0) {
      return { total: 0, current: -1 };
    }
    activePdfFindIndex = 0;
    await focusActivePdfMatch(shouldScroll);
    if (mySearch !== pdfSearchEpoch) {
      return { total: 0, current: -1 };
    }
    return { total: found.length, current: 0 };
  }

  export async function stepFind(delta: 1 | -1): Promise<{ total: number; current: number }> {
    if (pdfFindMatches.length === 0) {
      return { total: 0, current: -1 };
    }
    const mySearch = pdfSearchEpoch;
    activePdfFindIndex = wrapMatchIndex(activePdfFindIndex, delta, pdfFindMatches.length);
    const chosen = activePdfFindIndex;
    await focusActivePdfMatch(true);
    if (mySearch !== pdfSearchEpoch) {
      return { total: pdfFindMatches.length, current: activePdfFindIndex };
    }
    return { total: pdfFindMatches.length, current: chosen };
  }

  export function jumpToCheckpoint(pageNumber: number, pageOffsetRatio: number | null): void {
    const clamped = Math.min(Math.max(1, pageNumber), totalPages || 1);
    const epochAtStart = loadEpoch;
    const myJump = ++jumpEpoch;
    void (async () => {
      await ensurePageMeta(clamped);
      await tick();
      if (myJump !== jumpEpoch || epochAtStart !== loadEpoch || !viewportEl) return;
      const slot = slotEls.get(clamped);
      if (!slot) {
        jumpToPage(clamped);
        return;
      }
      const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
      const offsetPx =
        pageOffsetRatio !== null && Number.isFinite(pageOffsetRatio)
          ? Math.round(Math.min(1, Math.max(0, pageOffsetRatio)) * slot.offsetHeight)
          : 0;
      suppressScrollUntil = Date.now() + 260;
      viewportEl.scrollTop = Math.min(maxScroll, Math.max(0, slotTopInScroll(slot) + offsetPx));
      currentPage = clamped;
      pageInput = String(clamped);
      onCurrentPageChange?.(clamped);
      syncScrollState(true);
      scheduleVisibleRenders();
    })();
  }

  const slotEls = new Map<number, HTMLDivElement>();
  const canvasEls = new Map<number, HTMLCanvasElement>();
  const textEls = new Map<number, HTMLDivElement>();
  const pageProxies = new Map<number, PDFPageProxy>();
  const activeRenderTasks = new Map<number, RenderTask>();
  const activeTextLayers = new Map<number, InstanceType<typeof pdfjsLib.TextLayer>>();
  const renderedKeys = new Map<number, string>();
  const queuedPages = new Map<number, number>();
  const visiblePages = new Set<number>();
  const outlineTargets = new Map<string, PdfOutlineTarget>();
  let outlineOrder: PdfOutlineTarget[] = [];
  let observer: IntersectionObserver | null = null;
  let cleanupChain: Promise<void> = Promise.resolve();

  function pageDisplaySize(pageNum: number): { width: number; height: number; scale: number } {
    const meta = pageMetas[pageNum - 1] ?? {
      widthPt: 595,
      heightPt: 842,
      rotation: 0,
      viewBoxXMin: 0,
      viewBoxXMax: 595,
      viewBoxYMin: 0,
      viewBoxYMax: 842,
      measured: false,
    };
    const effectiveRot = (meta.rotation + userRotation) % 360;
    const baseW = effectiveRot === 90 || effectiveRot === 270 ? meta.heightPt : meta.widthPt;
    const baseH = effectiveRot === 90 || effectiveRot === 270 ? meta.widthPt : meta.heightPt;
    const availableW = effectiveDual
      ? Math.max(240, (viewportWidth - 88) / 2)
      : Math.max(320, viewportWidth - 64);
    const scale =
      zoomMode === 'fit-width'
        ? Math.min(FIT_MAX_PDF_SCALE, Math.max(MIN_PDF_SCALE, availableW / Math.max(1, baseW)))
        : customScale;
    return {
      width: Math.round(baseW * scale),
      height: Math.round(baseH * scale),
      scale,
    };
  }

  function slotTopInScroll(slot: HTMLDivElement): number {
    if (!viewportEl) return slot.offsetTop;
    return (
      slot.getBoundingClientRect().top -
      viewportEl.getBoundingClientRect().top +
      viewportEl.scrollTop
    );
  }

  async function applyMeasuredPageMeta(
    pageNum: number,
    widthPt: number,
    heightPt: number,
    rotation: number,
    viewBoxXMin: number,
    viewBoxXMax: number,
    viewBoxYMin: number,
    viewBoxYMax: number,
  ): Promise<void> {
    const idx = pageNum - 1;
    const prevMeta = pageMetas[idx];
    if (!prevMeta) return;

    const dimsChanged =
      Math.abs(prevMeta.widthPt - widthPt) > 1 ||
      Math.abs(prevMeta.heightPt - heightPt) > 1 ||
      prevMeta.rotation !== rotation ||
      Math.abs(prevMeta.viewBoxXMin - viewBoxXMin) > 1 ||
      Math.abs(prevMeta.viewBoxXMax - viewBoxXMax) > 1 ||
      Math.abs(prevMeta.viewBoxYMin - viewBoxYMin) > 1 ||
      Math.abs(prevMeta.viewBoxYMax - viewBoxYMax) > 1;

    if (!dimsChanged && prevMeta.measured) {
      return;
    }

    const oldHeight = pageDisplaySize(pageNum).height;
    const slot = slotEls.get(pageNum);
    const aboveViewport =
      Boolean(viewportEl && slot) &&
      slotTopInScroll(slot!) + oldHeight <= viewportEl!.scrollTop + 2;

    pageMetas[idx] = {
      widthPt,
      heightPt,
      rotation,
      viewBoxXMin,
      viewBoxXMax,
      viewBoxYMin,
      viewBoxYMax,
      measured: true,
    };

    if (!effectiveDual && dimsChanged && aboveViewport && viewportEl) {
      const newHeight = pageDisplaySize(pageNum).height;
      const deltaPx = newHeight - oldHeight;
      if (deltaPx !== 0) {
        await tick();
        if (viewportEl) {
          suppressScrollUntil = Date.now() + 120;
          viewportEl.scrollTop = Math.max(0, viewportEl.scrollTop + deltaPx);
        }
      }
    }
  }

  async function ensurePageMeta(pageNum: number): Promise<void> {
    if (!pdfDoc || pageNum < 1 || pageNum > totalPages) return;
    if (pageMetas[pageNum - 1]?.measured) return;
    const activeDoc = pdfDoc;
    try {
      const page = await activeDoc.getPage(pageNum);
      if (pdfDoc !== activeDoc) {
        try {
          page.cleanup();
        } catch {
          // Ignore cleanup errors
        }
        return;
      }
      pageProxies.set(pageNum, page);
      const rawVp = page.getViewport({ scale: 1, rotation: 0 });
      const vb = rawVp.viewBox;
      const hasBox = Array.isArray(vb) && vb.length >= 4;
      const xMin = hasBox ? vb[0] : 0;
      const yMin = hasBox ? vb[1] : 0;
      const xMax = hasBox ? vb[2] : rawVp.width;
      const yMax = hasBox ? vb[3] : rawVp.height;
      await applyMeasuredPageMeta(
        pageNum,
        rawVp.width,
        rawVp.height,
        page.rotate,
        xMin,
        xMax,
        yMin,
        yMax,
      );
    } catch {
      // Ignore measurement errors on aborted loads
    }
  }

  const displayZoomPercent = $derived.by(() => {
    if (totalPages === 0) return 100;
    return Math.round(pageDisplaySize(currentPage).scale * 100);
  });

  function clearSaveTimer() {
    if (saveTimer) {
      clearTimeout(saveTimer);
      saveTimer = null;
    }
  }

  function clearScrollRaf() {
    if (scrollRafId !== null) {
      cancelAnimationFrame(scrollRafId);
      scrollRafId = null;
    }
  }

  function cancelPageRender(pageNum: number) {
    const renderTask = activeRenderTasks.get(pageNum);
    if (renderTask) {
      try {
        renderTask.cancel();
      } catch {
        // Ignore already-completed cancellation
      }
      activeRenderTasks.delete(pageNum);
    }
    const textLayer = activeTextLayers.get(pageNum);
    if (textLayer) {
      try {
        textLayer.cancel();
      } catch {
        // Ignore text layer cancel errors
      }
      activeTextLayers.delete(pageNum);
    }
  }

  function evictPage(pageNum: number) {
    cancelPageRender(pageNum);
    renderedKeys.delete(pageNum);
    queuedPages.delete(pageNum);
    const proxy = pageProxies.get(pageNum);
    if (proxy) {
      try {
        proxy.cleanup();
      } catch {
        // Ignore page cleanup errors
      }
      pageProxies.delete(pageNum);
    }
    const canvas = canvasEls.get(pageNum);
    if (canvas) {
      canvas.width = 0;
      canvas.height = 0;
    }
    const textEl = textEls.get(pageNum);
    if (textEl) {
      textEl.replaceChildren();
    }
    const linkEl = linkEls.get(pageNum);
    if (linkEl) {
      linkEl.replaceChildren();
    }
  }

  function resetAllPageTasks() {
    renderEpoch += 1;
    for (const pageNum of Array.from(activeRenderTasks.keys())) {
      cancelPageRender(pageNum);
    }
    renderedKeys.clear();
    queuedPages.clear();
    for (const pageNum of Array.from(canvasEls.keys())) {
      evictPage(pageNum);
    }
  }

  function cleanupDocument(): Promise<void> {
    jumpEpoch += 1;
    clearSaveTimer();
    clearScrollRaf();
    if (!isSecondary) {
      clearFind();
    }
    pdfSelectionPill = null;
    clearThumbState();
    pageTextCache.clear();
    visiblePages.clear();
    outlineTargets.clear();
    outlineOrder = [];
    resetAllPageTasks();

    if (observer) {
      observer.disconnect();
      observer = null;
    }
    if (fetchAbort) {
      fetchAbort.abort();
      fetchAbort = null;
    }
    if (activeRangeTransport) {
      activeRangeTransport.abort();
      activeRangeTransport = null;
    }

    const taskToDestroy = loadingTask;
    loadingTask = null;
    const docToDestroy = pdfDoc;
    pdfDoc = null;

    const proxiesToClean = Array.from(pageProxies.values());
    pageProxies.clear();
    for (const proxy of proxiesToClean) {
      try {
        proxy.cleanup();
      } catch {
        // Ignore page cleanup errors
      }
    }

    const next = cleanupChain.then(async () => {
      if (taskToDestroy) {
        try {
          await taskToDestroy.destroy();
        } catch {
          // Ignore destroy errors during rapid switches
        }
      }
      if (docToDestroy) {
        try {
          await docToDestroy.destroy();
        } catch {
          // Ignore destroy errors
        }
      }
    });
    cleanupChain = next.catch(() => {});
    return next;
  }

  function registerSlot(node: HTMLDivElement, pageNum: number) {
    slotEls.set(pageNum, node);
    observer?.observe(node);
    return {
      destroy() {
        observer?.unobserve(node);
        slotEls.delete(pageNum);
      },
    };
  }

  function registerCanvas(node: HTMLCanvasElement, pageNum: number) {
    canvasEls.set(pageNum, node);
    return {
      destroy() {
        cancelPageRender(pageNum);
        canvasEls.delete(pageNum);
      },
    };
  }

  function registerTextLayer(node: HTMLDivElement, pageNum: number) {
    textEls.set(pageNum, node);
    return {
      destroy() {
        const layer = activeTextLayers.get(pageNum);
        layer?.cancel();
        activeTextLayers.delete(pageNum);
        textEls.delete(pageNum);
      },
    };
  }

  const linkEls = new Map<number, HTMLDivElement>();
  const annotEls = new Map<number, HTMLDivElement>();
  const cropInnerEls = new Map<number, HTMLDivElement>();

  function registerLinkLayer(node: HTMLDivElement, pageNum: number) {
    linkEls.set(pageNum, node);
    return {
      destroy() {
        node.replaceChildren();
        linkEls.delete(pageNum);
      },
    };
  }

  function registerAnnotLayer(node: HTMLDivElement, pageNum: number) {
    annotEls.set(pageNum, node);
    return {
      destroy() {
        node.replaceChildren();
        annotEls.delete(pageNum);
      },
    };
  }

  function registerCropInner(node: HTMLDivElement, pageNum: number) {
    cropInnerEls.set(pageNum, node);
    return {
      destroy() {
        cropInnerEls.delete(pageNum);
      },
    };
  }

  function cropStyleForPage(pageNum: number): string {
    if (!cropMargins) return '';
    const t = computeCropTransform(pageCropBoxes[pageNum] ?? null);
    if (!t.active) return '';
    return `transform: translate(${t.txPct.toFixed(3)}%, ${t.tyPct.toFixed(3)}%) scale(${t.scale.toFixed(4)});`;
  }

  function renderPageAnnotationHighlights(pageNum: number): void {
    const annotEl = annotEls.get(pageNum);
    if (!annotEl) return;
    annotEl.replaceChildren();
    if (isSecondary || !annotations.length) return;

    const textEl = textEls.get(pageNum);
    const cropInnerEl = cropInnerEls.get(pageNum);
    if (!textEl || !cropInnerEl) return;

    const pageAnns = annotations.filter((ann) => getPdfAnnotationPage(ann) === pageNum);
    if (pageAnns.length === 0) return;

    const baseRect = cropInnerEl.getBoundingClientRect();
    if (baseRect.width <= 0 || baseRect.height <= 0) return;
    const cropScale = cropMargins
      ? computeCropTransform(pageCropBoxes[pageNum] ?? null).scale
      : 1;
    const safeScale = cropScale > 0.01 ? cropScale : 1;

    for (const ann of pageAnns) {
      const range = findPdfAnnotationRange(textEl, ann);
      if (!range) continue;
      const clientRects = Array.from(range.getClientRects()).filter(
        (r) => r.width >= 1 && r.height >= 1,
      );
      if (clientRects.length === 0) continue;

      const isActive = activeAnnotationId === ann.id;
      const titleText = ann.note?.trim() || ann.anchor.exact;
      for (const rect of clientRects) {
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = `pdf-annot-rect color-${ann.color}${isActive ? ' is-active' : ''}`;
        btn.dataset.annotationId = ann.id;
        btn.title = titleText;
        btn.setAttribute('aria-label', '查看批注');
        btn.style.left = `${(rect.left - baseRect.left) / safeScale}px`;
        btn.style.top = `${(rect.top - baseRect.top) / safeScale}px`;
        btn.style.width = `${rect.width / safeScale}px`;
        btn.style.height = `${rect.height / safeScale}px`;
        btn.onclick = (event) => {
          event.stopPropagation();
          onSelectAnnotation?.(ann.id);
        };
        annotEl.appendChild(btn);
      }
    }
  }

  function renderAllVisibleAnnotationHighlights(): void {
    for (const pageNum of annotEls.keys()) {
      renderPageAnnotationHighlights(pageNum);
    }
  }

  function tryScrollToPendingAnnotationHighlight(pageNum: number): void {
    const targetId = pendingAnnotationHighlightId;
    if (!targetId || !viewportEl) return;
    const annotEl = annotEls.get(pageNum);
    if (!annotEl) return;
    const hit = Array.from(annotEl.querySelectorAll<HTMLElement>('.pdf-annot-rect')).find(
      (el) => el.dataset.annotationId === targetId,
    );
    if (hit) {
      pendingAnnotationHighlightId = null;
      hit.scrollIntoView({ behavior: 'smooth', block: 'center' });
    }
  }

  export function jumpToAnnotation(annotationId: string): boolean {
    const target = annotations.find((ann) => ann.id === annotationId);
    if (!target) return false;
    const pageNum = getPdfAnnotationPage(target);
    const epochAtStart = loadEpoch;
    pendingAnnotationHighlightId = annotationId;
    void jumpToPageAsync(pageNum).then(async () => {
      if (epochAtStart !== loadEpoch) return;
      await tick();
      if (epochAtStart !== loadEpoch) return;
      renderPageAnnotationHighlights(pageNum);
      tryScrollToPendingAnnotationHighlight(pageNum);
    });
    return true;
  }

  $effect(() => {
    void annotations;
    void activeAnnotationId;
    void cropMargins;
    void pageCropBoxes;
    void tick().then(() => {
      renderAllVisibleAnnotationHighlights();
    });
  });

  async function jumpToPdfInternalTarget(
    docProxy: PDFDocumentProxy,
    target: ResolvedPdfDestTarget,
    epochAtStart: number,
  ): Promise<void> {
    if (totalPages === 0 || !viewportEl) return;
    if (pdfDoc !== docProxy || loadEpoch !== epochAtStart) return;
    const pageNum = Math.min(totalPages, Math.max(1, target.pageNumber));
    // If the destination page was recycled (evicted) while the link destination
    // was resolving, re-load and re-measure it first, then jump through the normal
    // page navigation path so the page gets rendered again from its slot.
    await ensurePageMeta(pageNum);
    if (pdfDoc !== docProxy || loadEpoch !== epochAtStart) return;
    let ratio = 0;
    const meta = pageMetas[pageNum - 1];
    if (meta && (target.left !== null || target.top !== null)) {
      const pageRotate = pageProxies.get(pageNum)?.rotate ?? meta.rotation;
      ratio = computePdfDestinationVerticalRatio(
        { mode: target.mode, left: target.left, top: target.top },
        { ...meta, rotation: pageRotate },
        userRotation,
      );
    }
    jumpToCheckpoint(pageNum, ratio);
  }

  async function renderPdfLinkLayer(
    page: PDFPageProxy,
    pageNum: number,
    viewport: ReturnType<PDFPageProxy['getViewport']>,
    epoch: number,
  ): Promise<void> {
    const linkEl = linkEls.get(pageNum);
    if (!linkEl || !pdfDoc || epoch !== renderEpoch) return;
    try {
      const annotations = await page.getAnnotations({ intent: 'display' });
      if (epoch !== renderEpoch || !pdfDoc || linkEls.get(pageNum) !== linkEl) return;
      linkEl.replaceChildren();
      const docProxy = pdfDoc;
      for (const ann of annotations) {
        if (ann.subtype !== 'Link' || !Array.isArray(ann.rect) || ann.rect.length < 4) continue;
        const rawUrl = typeof ann.url === 'string'
          ? ann.url
          : typeof ann.unsafeUrl === 'string'
            ? ann.unsafeUrl
            : null;
        const safeUrl = rawUrl ? validateSafeExternalUrl(rawUrl) : null;
        const hasDest = ann.dest != null;
        if (!safeUrl && !hasDest) continue;

        const rect = viewport.convertToViewportRectangle(ann.rect);
        const left = Math.min(rect[0], rect[2]);
        const top = Math.min(rect[1], rect[3]);
        const width = Math.abs(rect[2] - rect[0]);
        const height = Math.abs(rect[3] - rect[1]);
        if (!Number.isFinite(left) || !Number.isFinite(top) || width < 2 || height < 2) continue;

        if (safeUrl) {
          const anchor = document.createElement('a');
          anchor.className = 'pdf-link-hotspot';
          anchor.href = safeUrl;
          anchor.title = safeUrl;
          anchor.setAttribute('aria-label', `外部链接：${safeUrl}`);
          anchor.dataset.pdfLinkUrl = safeUrl;
          anchor.style.left = `${left}px`;
          anchor.style.top = `${top}px`;
          anchor.style.width = `${width}px`;
          anchor.style.height = `${height}px`;
          const requestOpenExternal = (ev: Event) => {
            ev.preventDefault();
            ev.stopPropagation();
            const sel = window.getSelection();
            if (sel && !sel.isCollapsed) return;
            onRequestExternalUrl?.(safeUrl);
          };
          // Left click / keyboard activation always goes through the in-app
          // confirmation bar; never navigate the WebView directly.
          anchor.addEventListener('click', requestOpenExternal);
          // Middle click must not fall through to the WebView's default
          // "open link in new window" behaviour (which would bypass confirmation).
          anchor.addEventListener('auxclick', (ev) => {
            ev.preventDefault();
            ev.stopPropagation();
            if (ev.button === 1) {
              const sel = window.getSelection();
              if (sel && !sel.isCollapsed) return;
              onRequestExternalUrl?.(safeUrl);
            }
          });
          anchor.addEventListener('mousedown', (ev) => {
            // Suppress middle-button autoscroll so it does not interfere with the
            // confirmation flow triggered on auxclick.
            if (ev.button === 1) ev.preventDefault();
          });
          anchor.addEventListener('contextmenu', (ev) => {
            ev.preventDefault();
            ev.stopPropagation();
            const selectionText = window.getSelection()?.toString().trim() ?? '';
            onReaderContextMenu?.(ev, { selectionText, linkUrl: safeUrl, imageMedia: null });
          });
          linkEl.appendChild(anchor);
        } else if (hasDest) {
          const btn = document.createElement('button');
          btn.type = 'button';
          btn.className = 'pdf-link-hotspot is-internal';
          btn.title = '跳转至文档内部位置';
          btn.setAttribute('aria-label', '跳转至文档内部位置');
          btn.style.left = `${left}px`;
          btn.style.top = `${top}px`;
          btn.style.width = `${width}px`;
          btn.style.height = `${height}px`;
          const destVal = ann.dest;
          btn.addEventListener('click', (ev) => {
            ev.preventDefault();
            ev.stopPropagation();
            const sel = window.getSelection();
            if (sel && !sel.isCollapsed) return;
            void (async () => {
              try {
                const epochAtStart = loadEpoch;
                const target = await resolvePdfDestinationTarget(docProxy, destVal);
                if (!target) return;
                await jumpToPdfInternalTarget(docProxy, target, epochAtStart);
              } catch {
                // Ignore malformed internal link destination
              }
            })();
          });
          btn.addEventListener('auxclick', (ev) => {
            ev.preventDefault();
            ev.stopPropagation();
          });
          btn.addEventListener('contextmenu', (ev) => {
            if (!onReaderContextMenu) return;
            ev.preventDefault();
            ev.stopPropagation();
            const selectionText = window.getSelection()?.toString().trim() ?? '';
            onReaderContextMenu(ev, { selectionText, linkUrl: null, imageMedia: null });
          });
          linkEl.appendChild(btn);
        }
      }
    } catch {
      // Ignore transient annotation read errors
    }
  }

  function computeDesiredRenderSet(): number[] {
    if (totalPages === 0) return [];
    const want = new Set<number>();
    const anchors = visiblePages.size > 0 ? Array.from(visiblePages) : [currentPage];
    for (const p of anchors) {
      for (let delta = -1; delta <= 1; delta += 1) {
        const candidate = p + delta;
        if (candidate >= 1 && candidate <= totalPages) {
          want.add(candidate);
        }
      }
    }
    return Array.from(want).sort((a, b) => Math.abs(a - currentPage) - Math.abs(b - currentPage));
  }

  function evictDistantPages(keepSet: Set<number>) {
    const cap = effectiveDual ? 14 : MAX_RENDERED_PAGES;
    const allPages = new Set<number>([...renderedKeys.keys(), ...pageProxies.keys()]);
    if (allPages.size <= cap) return;
    const candidates = Array.from(allPages)
      .filter((p) => !keepSet.has(p) && !activeRenderTasks.has(p))
      .sort((a, b) => Math.abs(b - currentPage) - Math.abs(a - currentPage));
    let remaining = allPages.size;
    for (const p of candidates) {
      if (remaining <= cap) break;
      evictPage(p);
      remaining -= 1;
    }
  }

  function scheduleVisibleRenders() {
    if (!pdfDoc || totalPages === 0) return;
    const ordered = computeDesiredRenderSet();
    const keepSet = new Set(ordered);
    evictDistantPages(keepSet);

    for (const pageNum of ordered) {
      void renderPage(pageNum, renderEpoch);
    }
  }

  async function renderPage(pageNum: number, epoch: number) {
    if (!pdfDoc || epoch !== renderEpoch) return;
    const canvas = canvasEls.get(pageNum);
    const textEl = textEls.get(pageNum);
    if (!canvas || !textEl) return;

    const { scale } = pageDisplaySize(pageNum);
    const dpr = Math.min(typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1, 2.5);
    const metaRotate = pageMetas[pageNum - 1]?.rotation ?? 0;
    const renderKey = `${scale.toFixed(4)}|${effectivePdfRotation(metaRotate, userRotation)}|${dpr.toFixed(2)}`;
    if (renderedKeys.get(pageNum) === renderKey || queuedPages.get(pageNum) === epoch) {
      return;
    }

    queuedPages.set(pageNum, epoch);
    cancelPageRender(pageNum);

    let myTask: RenderTask | null = null;
    let myTextLayer: InstanceType<typeof pdfjsLib.TextLayer> | null = null;
    const activeDoc = pdfDoc;
    try {
      const page = await activeDoc.getPage(pageNum);
      if (epoch !== renderEpoch || pdfDoc !== activeDoc) {
        try {
          page.cleanup();
        } catch {
          // Ignore page cleanup errors
        }
        return;
      }
      pageProxies.set(pageNum, page);

      const rawViewport = page.getViewport({ scale: 1, rotation: 0 });
      const vb = rawViewport.viewBox;
      const hasBox = Array.isArray(vb) && vb.length >= 4;
      const xMin = hasBox ? vb[0] : 0;
      const yMin = hasBox ? vb[1] : 0;
      const xMax = hasBox ? vb[2] : rawViewport.width;
      const yMax = hasBox ? vb[3] : rawViewport.height;
      await applyMeasuredPageMeta(
        pageNum,
        rawViewport.width,
        rawViewport.height,
        page.rotate,
        xMin,
        xMax,
        yMin,
        yMax,
      );
      if (epoch !== renderEpoch || !pdfDoc) return;

      const finalScale = pageDisplaySize(pageNum).scale;
      const effectiveRot = effectivePdfRotation(page.rotate, userRotation);
      const finalRenderKey = `${finalScale.toFixed(4)}|${effectiveRot}|${dpr.toFixed(2)}`;
      const viewport = page.getViewport({ scale: finalScale, rotation: effectiveRot });

      canvas.width = Math.max(1, Math.floor(viewport.width * dpr));
      canvas.height = Math.max(1, Math.floor(viewport.height * dpr));
      canvas.style.width = `${Math.floor(viewport.width)}px`;
      canvas.style.height = `${Math.floor(viewport.height)}px`;

      const ctx = canvas.getContext('2d');
      if (!ctx) return;

      const task = page.render({
        canvasContext: ctx,
        viewport,
        transform: dpr !== 1 ? [dpr, 0, 0, dpr, 0, 0] : undefined,
      });
      myTask = task;
      activeRenderTasks.set(pageNum, task);
      await task.promise;

      if (epoch !== renderEpoch) return;

      textEl.replaceChildren();
      textEl.style.setProperty('--scale-factor', String(viewport.scale));
      textEl.style.setProperty('--scale-round-x', '1px');
      textEl.style.setProperty('--scale-round-y', '1px');
      pdfjsLib.setLayerDimensions(textEl, viewport);
      const textLayer = new pdfjsLib.TextLayer({
        textContentSource: page.streamTextContent(),
        container: textEl,
        viewport,
      });
      myTextLayer = textLayer;
      activeTextLayers.set(pageNum, textLayer);
      await textLayer.render();

      if (epoch === renderEpoch) {
        if (canvas.width > 0 && canvas.height > 0 && !(pageNum in pageCropBoxes)) {
          try {
            const imgData = ctx.getImageData(0, 0, canvas.width, canvas.height);
            const detected = detectCanvasCropBox(imgData.data, canvas.width, canvas.height);
            pageCropBoxes = { ...pageCropBoxes, [pageNum]: detected };
          } catch {
            // Skip auto-crop if canvas pixels are unavailable
          }
        }
        void renderPdfLinkLayer(page, pageNum, viewport, epoch);
        renderPageAnnotationHighlights(pageNum);
        tryScrollToPendingAnnotationHighlight(pageNum);
        renderedKeys.set(pageNum, finalRenderKey);
        if (activeFindQuery && pdfFindMatches.length > 0) {
          applyPdfFindHighlights();
          const activeMatch = activePdfFindIndex >= 0 ? pdfFindMatches[activePdfFindIndex] : null;
          if (pendingScrollToActiveMatch && activeMatch?.pageNum === pageNum && viewportEl) {
            const pageRanges = collectTextRanges(textEl, activeFindQuery, activeFindCaseSensitive);
            const targetRange = pageRanges[activeMatch.indexInPage];
            if (targetRange) {
              pendingScrollToActiveMatch = false;
              scrollRangeIntoCenter(viewportEl, targetRange);
            }
          }
        }
      }
    } catch (err) {
      if (
        err instanceof pdfjsLib.RenderingCancelledException ||
        (err instanceof Error && err.name === 'AbortException')
      ) {
        return;
      }
    } finally {
      if (myTask && activeRenderTasks.get(pageNum) === myTask) {
        activeRenderTasks.delete(pageNum);
      }
      if (myTextLayer && activeTextLayers.get(pageNum) === myTextLayer) {
        activeTextLayers.delete(pageNum);
      }
      if (queuedPages.get(pageNum) === epoch) {
        queuedPages.delete(pageNum);
      }
    }
  }

  function outlineTopFraction(target: PdfOutlineTarget): number {
    if (target.topPt === null || !Number.isFinite(target.topPt)) return 0;
    const meta = pageMetas[target.pageNum - 1];
    if (!meta) return 0;
    const effectiveRot = (meta.rotation + userRotation) % 360;
    const span = Math.max(1, meta.viewBoxYMax - meta.viewBoxYMin);
    if (effectiveRot === 0) {
      return Math.min(0.98, Math.max(0, (meta.viewBoxYMax - target.topPt) / span));
    }
    if (effectiveRot === 180) {
      return Math.min(0.98, Math.max(0, (target.topPt - meta.viewBoxYMin) / span));
    }
    return 0;
  }

  function resolveOutlineTopPx(target: PdfOutlineTarget): number | null {
    const slot = slotEls.get(target.pageNum);
    if (!slot) return null;
    const frac = outlineTopFraction(target);
    return slotTopInScroll(slot) + Math.round(frac * slot.offsetHeight);
  }

  function resolveActiveOutlineId(scrollTop: number, fallbackPage: number): string {
    if (outlineOrder.length === 0) {
      return `pdf-page-${fallbackPage}`;
    }
    let bestId = outlineOrder[0].id;
    let bestY = -1;
    for (const target of outlineOrder) {
      const y = resolveOutlineTopPx(target);
      if (y !== null && y <= scrollTop + 48 && y >= bestY) {
        bestY = y;
        bestId = target.id;
      }
    }
    return bestId;
  }

  function computePageOffsetRatio(pageNum: number, scrollTop: number): number {
    const slot = slotEls.get(pageNum);
    if (!slot || slot.offsetHeight <= 0) return 0;
    const rel = scrollTop - slotTopInScroll(slot);
    return Math.min(0.99, Math.max(0, rel / slot.offsetHeight));
  }

  async function extractOutlineItems(
    documentProxy: PDFDocumentProxy,
    expectedEpoch: number,
  ): Promise<TocItem[]> {
    const rawOutline = await documentProxy.getOutline();
    if (!rawOutline || rawOutline.length === 0 || expectedEpoch !== loadEpoch) return [];

    const localTargets = new Map<string, PdfOutlineTarget>();
    const localOrder: PdfOutlineTarget[] = [];
    const out: TocItem[] = [];
    let outlineCounter = 0;

    const walk = async (nodes: typeof rawOutline, level: number) => {
      for (const node of nodes) {
        if (expectedEpoch !== loadEpoch) return;
        let pageIndex: number | null = null;
        let topPt: number | null = null;

        try {
          let destArray: unknown[] | null = null;
          if (typeof node.dest === 'string') {
            destArray = await documentProxy.getDestination(node.dest);
          } else if (Array.isArray(node.dest)) {
            destArray = node.dest;
          }
          if (destArray && destArray[0] !== undefined && destArray[0] !== null) {
            if (typeof destArray[0] === 'number' && Number.isInteger(destArray[0])) {
              pageIndex = destArray[0];
            } else {
              pageIndex = await documentProxy.getPageIndex(destArray[0] as never);
            }
            const modeName = (destArray[1] as { name?: string } | null)?.name ?? '';
            if (modeName === 'XYZ' && typeof destArray[3] === 'number') {
              topPt = destArray[3];
            } else if ((modeName === 'FitH' || modeName === 'FitBH') && typeof destArray[2] === 'number') {
              topPt = destArray[2];
            } else if (modeName === 'FitR' && typeof destArray[5] === 'number') {
              topPt = destArray[5];
            }
          }
        } catch {
          pageIndex = null;
          topPt = null;
        }

        if (pageIndex !== null && pageIndex >= 0) {
          const pageNum = pageIndex + 1;
          const id = `pdf-outline-${outlineCounter++}`;
          const target: PdfOutlineTarget = {
            id,
            pageNum,
            topPt: topPt !== null && Number.isFinite(topPt) ? topPt : null,
          };
          localTargets.set(id, target);
          localOrder.push(target);

          out.push({
            id,
            level: Math.min(6, Math.max(1, level)),
            title: node.title?.trim() || `第 ${pageNum} 页`,
            line: pageNum,
            sectionIndex: pageIndex,
          });
        }

        if (node.items && node.items.length > 0) {
          await walk(node.items, level + 1);
        }
      }
    };

    await walk(rawOutline, 1);
    if (expectedEpoch !== loadEpoch) return [];
    outlineTargets.clear();
    outlineOrder = localOrder;
    for (const [k, v] of localTargets) {
      outlineTargets.set(k, v);
    }
    return out;
  }

  function syncScrollState(shouldPersist: boolean) {
    if (!viewportEl || totalPages === 0) return;
    const vpRect = viewportEl.getBoundingClientRect();
    const vpMid = vpRect.top + vpRect.height * 0.35;

    const findBestPage = (): number => {
      if (slotEls.size === 0) return currentPage;
      let lo = 1;
      let hi = totalPages;
      let candidate = 1;
      while (lo <= hi) {
        const mid = (lo + hi) >> 1;
        const el = slotEls.get(mid);
        if (!el) {
          let fallbackPage = currentPage;
          let bestDist = Number.POSITIVE_INFINITY;
          for (const [pageNum, slotEl] of slotEls.entries()) {
            const rect = slotEl.getBoundingClientRect();
            const dist = Math.abs(rect.top - vpRect.top);
            if (rect.top <= vpMid && rect.bottom >= vpRect.top) {
              return pageNum;
            }
            if (dist < bestDist) {
              bestDist = dist;
              fallbackPage = pageNum;
            }
          }
          return fallbackPage;
        }
        const rect = el.getBoundingClientRect();
        if (rect.top <= vpMid) {
          candidate = mid;
          lo = mid + 1;
        } else {
          hi = mid - 1;
        }
      }
      if (effectiveDual && candidate > 1) {
        const curEl = slotEls.get(candidate);
        const prevEl = slotEls.get(candidate - 1);
        if (curEl && prevEl && Math.abs(curEl.getBoundingClientRect().top - prevEl.getBoundingClientRect().top) <= 2) {
          candidate -= 1;
        }
      }
      const el = slotEls.get(candidate);
      if (el) {
        const rect = el.getBoundingClientRect();
        if (rect.bottom < vpRect.top && candidate < totalPages) {
          const nextEl = slotEls.get(candidate + 1);
          if (nextEl && nextEl.getBoundingClientRect().top <= vpRect.bottom) {
            return candidate + 1;
          }
        }
      }
      return candidate;
    };
    const bestPage = findBestPage();

    const activeId = resolveActiveOutlineId(viewportEl.scrollTop, bestPage);

    if (bestPage !== currentPage) {
      currentPage = bestPage;
      pageInput = String(bestPage);
      onCurrentPageChange?.(bestPage);
    }
    onActiveHeadingChange(activeId);

    const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
    const ratio =
      maxScroll > 0
        ? Math.min(1, Math.max(0, viewportEl.scrollTop / maxScroll))
        : totalPages > 1
          ? (currentPage - 1) / (totalPages - 1)
          : 0;
    onProgressChange(ratio);

    if (!shouldPersist || Date.now() < suppressScrollUntil) return;
    const docPath = doc.path;
    if (!docPath) return;

    clearSaveTimer();
    const savedPage = bestPage;
    const savedTop = viewportEl.scrollTop;
    const savedPageOffset = computePageOffsetRatio(bestPage, savedTop);
    const savedId = activeId;
    saveTimer = setTimeout(() => {
      saveTimer = null;
      if (doc.path !== docPath) return;
      onPositionChange(docPath, {
        scrollTop: savedTop,
        scrollRatio: ratio,
        activeHeadingId: savedId,
        sectionIndex: savedPage - 1,
        pageOffsetRatio: savedPageOffset,
        updatedAt: Math.floor(Date.now() / 1000),
      });
    }, 300);
  }

  function handleScroll() {
    if (pdfSelectionPill) pdfSelectionPill = null;
    if (Date.now() >= suppressScrollUntil) {
      pendingScrollToActiveMatch = false;
    }
    if (scrollRafId !== null) return;
    scrollRafId = requestAnimationFrame(() => {
      scrollRafId = null;
      syncScrollState(Date.now() >= suppressScrollUntil);
    });
  }

  export function captureCurrentPosition(): ReadingPosition | null {
    if (!viewportEl || totalPages === 0) return null;
    const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
    const scrollTop = viewportEl.scrollTop;
    const scrollRatio = maxScroll > 0 ? Math.min(1, Math.max(0, scrollTop / maxScroll)) : 0;
    return {
      scrollTop,
      scrollRatio,
      activeHeadingId: resolveActiveOutlineId(scrollTop, currentPage),
      sectionIndex: currentPage - 1,
      pageOffsetRatio: computePageOffsetRatio(currentPage, scrollTop),
      updatedAt: Math.floor(Date.now() / 1000),
    };
  }

  async function jumpToPageAsync(pageNumber: number): Promise<void> {
    if (totalPages === 0 || !viewportEl) return;
    const clamped = Math.min(totalPages, Math.max(1, Math.round(pageNumber)));
    const epochAtStart = loadEpoch;
    const myJump = ++jumpEpoch;
    await ensurePageMeta(clamped);
    await tick();
    if (myJump !== jumpEpoch || epochAtStart !== loadEpoch || !viewportEl) return;

    const slot = slotEls.get(clamped);
    const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
    const targetTop = slot ? Math.min(maxScroll, Math.max(0, slotTopInScroll(slot))) : 0;
    const activeId = resolveActiveOutlineId(targetTop, clamped);

    clearSaveTimer();
    clearScrollRaf();
    suppressScrollUntil = Date.now() + 220;
    currentPage = clamped;
    pageInput = String(clamped);
    onCurrentPageChange?.(clamped);
    onActiveHeadingChange(activeId);
    viewportEl.scrollTop = targetTop;

    if (doc.path) {
      const docPath = doc.path;
      const ratio =
        maxScroll > 0
          ? targetTop / maxScroll
          : totalPages > 1
            ? (clamped - 1) / (totalPages - 1)
            : 0;
      onProgressChange(ratio);
      onPositionChange(docPath, {
        scrollTop: targetTop,
        scrollRatio: ratio,
        activeHeadingId: activeId,
        sectionIndex: clamped - 1,
        pageOffsetRatio: 0,
        updatedAt: Math.floor(Date.now() / 1000),
      });
    }
    scheduleVisibleRenders();
  }

  export function jumpToPage(pageNumber: number): void {
    void jumpToPageAsync(pageNumber);
  }

  async function jumpToOutlineAsync(item: TocItem): Promise<void> {
    if (totalPages === 0 || !viewportEl) {
      const fallbackPage = (item.sectionIndex ?? Math.max(0, item.line - 1)) + 1;
      jumpToPage(fallbackPage);
      return;
    }

    const target = outlineTargets.get(item.id);
    const pageNum = Math.min(
      totalPages,
      Math.max(1, target?.pageNum ?? (item.sectionIndex ?? Math.max(0, item.line - 1)) + 1),
    );
    const epochAtStart = loadEpoch;
    const myJump = ++jumpEpoch;
    await ensurePageMeta(pageNum);
    await tick();
    if (myJump !== jumpEpoch || epochAtStart !== loadEpoch || !viewportEl) return;

    const slot = slotEls.get(pageNum);
    const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
    const rawTop =
      target && slot
        ? (resolveOutlineTopPx(target) ?? slotTopInScroll(slot))
        : (slot ? slotTopInScroll(slot) : 0);
    const targetTop = Math.min(maxScroll, Math.max(0, rawTop));
    const pageOffset = slot ? computePageOffsetRatio(pageNum, targetTop) : 0;

    clearSaveTimer();
    clearScrollRaf();
    suppressScrollUntil = Date.now() + 220;
    currentPage = pageNum;
    pageInput = String(pageNum);
    onCurrentPageChange?.(pageNum);
    onActiveHeadingChange(item.id);
    viewportEl.scrollTop = targetTop;

    if (doc.path) {
      const docPath = doc.path;
      const ratio =
        maxScroll > 0
          ? targetTop / maxScroll
          : totalPages > 1
            ? (pageNum - 1) / (totalPages - 1)
            : 0;
      onProgressChange(ratio);
      onPositionChange(docPath, {
        scrollTop: targetTop,
        scrollRatio: ratio,
        activeHeadingId: item.id,
        sectionIndex: pageNum - 1,
        pageOffsetRatio: pageOffset,
        updatedAt: Math.floor(Date.now() / 1000),
      });
    }
    scheduleVisibleRenders();
  }

  export function jumpToOutline(item: TocItem): void {
    void jumpToOutlineAsync(item);
  }

  function applyZoomScale(nextScale: number) {
    pdfSelectionPill = null;
    const savedPage = currentPage;
    zoomMode = 'custom';
    customScale = Math.min(MAX_PDF_SCALE, Math.max(MIN_PDF_SCALE, Math.round(nextScale * 100) / 100));
    resetAllPageTasks();
    void tick().then(() => {
      if (totalPages > 0) jumpToPage(savedPage);
      else scheduleVisibleRenders();
    });
  }

  function zoomIn() {
    applyZoomScale(pageDisplaySize(currentPage).scale * 1.15);
  }

  function zoomOut() {
    applyZoomScale(pageDisplaySize(currentPage).scale / 1.15);
  }

  function setFitWidth() {
    pdfSelectionPill = null;
    const savedPage = currentPage;
    zoomMode = 'fit-width';
    resetAllPageTasks();
    void tick().then(() => {
      if (totalPages > 0) jumpToPage(savedPage);
      else scheduleVisibleRenders();
    });
  }

  function rotateClockwise() {
    pdfSelectionPill = null;
    const savedPage = currentPage;
    userRotation = ((userRotation + 90) % 360) as 0 | 90 | 180 | 270;
    pageCropBoxes = {};
    resetAllPageTasks();
    void tick().then(() => {
      if (totalPages > 0) jumpToPage(savedPage);
      else scheduleVisibleRenders();
    });
  }

  function toggleDualPage() {
    pdfSelectionPill = null;
    const savedPage = currentPage;
    dualPage = !dualPage;
    resetAllPageTasks();
    void tick().then(() => {
      jumpToPage(savedPage);
    });
  }

  function commitPageInput() {
    const parsed = Number.parseInt(pageInput.trim(), 10);
    if (Number.isNaN(parsed)) {
      pageInput = String(currentPage);
      return;
    }
    const clamped = Math.min(totalPages, Math.max(1, Math.round(parsed)));
    if (clamped === currentPage) {
      pageInput = String(currentPage);
      return;
    }
    jumpToPage(clamped);
  }

  onMount(() => {
    let resizeTimer: ReturnType<typeof setTimeout> | null = null;
    const updateViewportWidth = () => {
      if (!viewportEl) return;
      const next = viewportEl.clientWidth;
      if (next > 0 && Math.abs(next - viewportWidth) > 2) {
        const prevDual = dualPage && viewportWidth >= 900 && totalPages >= 2;
        viewportWidth = next;
        const nextDual = dualPage && next >= 900 && totalPages >= 2;
        if ((zoomMode === 'fit-width' || prevDual !== nextDual) && totalPages > 0) {
          resetAllPageTasks();
          void tick().then(() => scheduleVisibleRenders());
        }
      }
    };

    const resizeObserver = new ResizeObserver(() => {
      if (resizeTimer) clearTimeout(resizeTimer);
      resizeTimer = setTimeout(() => {
        resizeTimer = null;
        updateViewportWidth();
      }, 150);
    });
    if (viewportEl) {
      resizeObserver.observe(viewportEl);
      viewportWidth = viewportEl.clientWidth || 760;
    }

    const onDocMouseDown = (event: MouseEvent) => {
      const target = event.target instanceof Element ? event.target : null;
      if (!target?.closest('.pdf-sel-pill') && pdfSelectionPill) {
        pdfSelectionPill = null;
      }
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Escape' && pdfSelectionPill) {
        if (document.querySelector('[role="dialog"][aria-modal="true"], [data-popover-layer]') === null) {
          event.preventDefault();
          event.stopImmediatePropagation();
          pdfSelectionPill = null;
          return;
        }
      }
      if (event.defaultPrevented) return;
      if (document.querySelector('[role="dialog"][aria-modal="true"], [data-popover-layer]') !== null) return;
      const target = event.target as HTMLElement | null;
      const isEditing =
        target !== null &&
        (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable);
      if (document.querySelector('[role="menu"], [role="dialog"][aria-modal="true"], [data-popover-layer]') !== null) {
        return;
      }
      if (!event.ctrlKey && !event.metaKey && !event.altKey && !isEditing && totalPages > 0) {
        const curSpread = effectiveDual ? spreadStartPage(currentPage) : currentPage;
        if (event.key === 'ArrowRight' || event.key === 'PageDown') {
          event.preventDefault();
          const atLastSpread = effectiveDual
            ? curSpread + 1 >= totalPages
            : currentPage >= totalPages;
          if (!atLastSpread) {
            jumpToPage(effectiveDual ? Math.min(totalPages, curSpread + 2) : currentPage + 1);
          }
          return;
        }
        if (event.key === 'ArrowLeft' || event.key === 'PageUp') {
          event.preventDefault();
          if (currentPage > 1) {
            jumpToPage(effectiveDual ? Math.max(1, curSpread - 2) : currentPage - 1);
          }
          return;
        }
      }
      if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
      if (event.key === '=' || event.key === '+') {
        event.preventDefault();
        zoomIn();
      } else if (event.key === '-') {
        event.preventDefault();
        zoomOut();
      } else if (event.key === '0') {
        event.preventDefault();
        setFitWidth();
      }
    };
    window.addEventListener('mousedown', onDocMouseDown);
    if (!isSecondary) {
      window.addEventListener('keydown', onKeyDown, true);
    }

    return () => {
      loadEpoch += 1;
      clearScrollRaf();
      if (resizeTimer) {
        clearTimeout(resizeTimer);
        resizeTimer = null;
      }
      resizeObserver.disconnect();
      window.removeEventListener('mousedown', onDocMouseDown);
      if (!isSecondary) {
        window.removeEventListener('keydown', onKeyDown, true);
      }
      void cleanupDocument();
    };
  });

  $effect(() => {
    void doc;
    const resourceUrl = doc.resourceUrl;
    const knownSize = doc.fileSizeBytes ?? null;
    const pos = untrack(() => initialPosition);
    const myEpoch = ++loadEpoch;

    pdfLoading = true;
    pdfError = null;
    totalPages = 0;
    pageMetas = [];
    pageCropBoxes = {};
    pendingAnnotationHighlightId = null;
    currentPage = 1;
    pageInput = '1';
    onProgressChange(0);
    onActiveHeadingChange(null);
    onOutlineLoaded([]);

    if (!resourceUrl) {
      pdfLoading = false;
      pdfError = '当前 PDF 缺少可流式读取的资源地址。';
      return;
    }

    (async () => {
      await cleanupDocument();
      pageTextCache.clear();
      if (!isSecondary) {
        clearFind();
      }
      if (myEpoch !== loadEpoch) return;

      try {
        let byteLength = knownSize;
        const controller = new AbortController();
        fetchAbort = controller;

        if (byteLength === null || byteLength <= 0) {
          const headRes = await fetch(resourceUrl, { method: 'HEAD', signal: controller.signal });
          if (!headRes.ok) {
            throw new Error(`无法读取 PDF 头信息 (${headRes.status})`);
          }
          const lenHdr = headRes.headers.get('Content-Length');
          byteLength = lenHdr ? Number.parseInt(lenHdr, 10) : 0;
        }

        if (myEpoch !== loadEpoch) return;

        if (!byteLength || byteLength <= 0) {
          throw new Error('PDF 文件为空或无法读取文件大小');
        }

        let task: PDFDocumentLoadingTask;
        if (byteLength <= SMALL_PDF_THRESHOLD) {
          const fullRes = await fetch(resourceUrl, { method: 'GET', signal: controller.signal });
          if (!fullRes.ok) {
            throw new Error(`读取 PDF 文件失败 (${fullRes.status})`);
          }
          const buf = await fullRes.arrayBuffer();
          if (myEpoch !== loadEpoch) return;
          task = pdfjsLib.getDocument({
            data: new Uint8Array(buf),
            cMapUrl: '/pdfjs/cmaps/',
            cMapPacked: true,
            standardFontDataUrl: '/pdfjs/standard_fonts/',
            isEvalSupported: false,
          });
        } else {
          const transport = new ScopedPdfRangeTransport(byteLength, resourceUrl, (err) => {
            if (myEpoch !== loadEpoch) return;
            pdfError = err.message;
            pdfLoading = false;
            void loadingTask?.destroy().catch(() => {});
          });
          activeRangeTransport = transport;
          task = pdfjsLib.getDocument({
            length: byteLength,
            range: transport,
            rangeChunkSize: 65536,
            disableAutoFetch: true,
            cMapUrl: '/pdfjs/cmaps/',
            cMapPacked: true,
            standardFontDataUrl: '/pdfjs/standard_fonts/',
            isEvalSupported: false,
          });
        }

        loadingTask = task;
        const loadedDoc = await task.promise;
        if (myEpoch !== loadEpoch) {
          await loadedDoc.destroy();
          return;
        }

        pdfDoc = loadedDoc;
        const page1 = await loadedDoc.getPage(1);
        if (myEpoch !== loadEpoch) {
          try {
            page1.cleanup();
          } catch {
            // Ignore cleanup errors
          }
          return;
        }
        pageProxies.set(1, page1);

        const vp1 = page1.getViewport({ scale: 1, rotation: 0 });
        const vb1 = vp1.viewBox;
        const hasBox1 = Array.isArray(vb1) && vb1.length >= 4;
        const xMin1 = hasBox1 ? vb1[0] : 0;
        const yMin1 = hasBox1 ? vb1[1] : 0;
        const xMax1 = hasBox1 ? vb1[2] : vp1.width;
        const yMax1 = hasBox1 ? vb1[3] : vp1.height;
        const initialMeta: PageLayoutMeta = {
          widthPt: vp1.width,
          heightPt: vp1.height,
          rotation: page1.rotate,
          viewBoxXMin: xMin1,
          viewBoxXMax: xMax1,
          viewBoxYMin: yMin1,
          viewBoxYMax: yMax1,
          measured: false,
        };
        pageMetas = Array.from({ length: loadedDoc.numPages }, (_, idx) => ({
          ...initialMeta,
          measured: idx === 0,
        }));
        totalPages = loadedDoc.numPages;

        const targetPage =
          pos?.sectionIndex != null
            ? Math.min(loadedDoc.numPages, Math.max(1, pos.sectionIndex + 1))
            : 1;
        if (targetPage > 1) {
          await ensurePageMeta(targetPage);
          if (myEpoch !== loadEpoch) return;
        }

        const outline = await extractOutlineItems(loadedDoc, myEpoch);
        if (myEpoch !== loadEpoch) return;
        if (outline.length > 0) {
          onOutlineLoaded(outline);
        } else {
          const fallbackItems: TocItem[] = Array.from({ length: loadedDoc.numPages }, (_, i) => ({
            id: `pdf-page-${i + 1}`,
            level: 1,
            title: `第 ${i + 1} 页`,
            line: i + 1,
            sectionIndex: i,
          }));
          outlineTargets.clear();
          outlineOrder = [];
          for (const item of fallbackItems) {
            outlineTargets.set(item.id, {
              id: item.id,
              pageNum: item.line,
              topPt: null,
            });
          }
          onOutlineLoaded(fallbackItems);
        }

        pdfLoading = false;
        await tick();
        if (myEpoch !== loadEpoch || !viewportEl) return;

        viewportWidth = viewportEl.clientWidth || 760;
        observer = new IntersectionObserver(
          (entries) => {
            let changed = false;
            for (const entry of entries) {
              const rawPage = (entry.target as HTMLElement).dataset.page;
              const pageNum = rawPage ? Number.parseInt(rawPage, 10) : NaN;
              if (Number.isNaN(pageNum)) continue;
              if (entry.isIntersecting) {
                if (!visiblePages.has(pageNum)) {
                  visiblePages.add(pageNum);
                  changed = true;
                }
              } else if (visiblePages.delete(pageNum)) {
                changed = true;
              }
            }
            if (changed) {
              scheduleVisibleRenders();
            }
          },
          {
            root: viewportEl,
            rootMargin: '480px 0px',
            threshold: 0.01,
          },
        );

        for (const [, el] of slotEls) {
          observer.observe(el);
        }

        suppressScrollUntil = Date.now() + 260;
        pdfSelectionPill = null;
        currentPage = targetPage;
        pageInput = String(targetPage);
        onCurrentPageChange?.(targetPage);

        const maxScroll = Math.max(0, viewportEl.scrollHeight - viewportEl.clientHeight);
        const targetSlot = slotEls.get(targetPage);
        if (pos && pos.pageOffsetRatio != null && targetSlot) {
          const targetTop =
            slotTopInScroll(targetSlot) + Math.round(pos.pageOffsetRatio * targetSlot.offsetHeight);
          viewportEl.scrollTop = Math.min(maxScroll, Math.max(0, targetTop));
        } else if (targetPage > 1 && targetSlot) {
          viewportEl.scrollTop = Math.min(maxScroll, Math.max(0, slotTopInScroll(targetSlot)));
        } else if (pos && pos.scrollRatio > 0 && maxScroll > 0) {
          viewportEl.scrollTop = Math.min(maxScroll, Math.max(0, pos.scrollRatio * maxScroll));
        } else if (pos && pos.scrollTop > 0 && maxScroll > 0) {
          viewportEl.scrollTop = Math.min(maxScroll, pos.scrollTop);
        } else {
          viewportEl.scrollTop = 0;
        }

        syncScrollState(false);
        scheduleVisibleRenders();
        onDocumentReady?.();
      } catch (err) {
        if (myEpoch !== loadEpoch) return;
        if (err instanceof Error && err.name === 'AbortError') return;
        pdfError = err instanceof Error ? err.message : String(err);
        pdfLoading = false;
      }
    })();

    return () => {
      loadEpoch += 1;
      if (pdfMouseUpTimer) {
        clearTimeout(pdfMouseUpTimer);
        pdfMouseUpTimer = null;
      }
      pdfSelectionPill = null;
      void cleanupDocument();
    };
  });
</script>

<main class="pdf-pane" class:focus-mode={focusMode} aria-busy={busy || pdfLoading}>
  {#if !mobileMode}
  <div class="pdf-controls">
    <div class="control-group">
      <button
        type="button"
        class="ctrl-btn"
        disabled={pdfLoading || currentPage <= 1}
        onclick={() =>
          jumpToPage(
            effectiveDual ? Math.max(1, spreadStartPage(currentPage) - 2) : currentPage - 1,
          )}
        title="上一页"
        aria-label="上一页"
      >
        ←
      </button>
      <div class="page-jump">
        <input
          type="text"
          class="page-input"
          bind:value={pageInput}
          disabled={pdfLoading || totalPages === 0}
          aria-label="当前页码"
          onkeydown={(e) => {
            if (e.isComposing || e.keyCode === 229) return;
            if (e.key === 'Enter') {
              skipNextBlurCommit = true;
              commitPageInput();
              (e.currentTarget as HTMLInputElement).blur();
            } else if (e.key === 'Escape') {
              e.preventDefault();
              e.stopPropagation();
              skipNextBlurCommit = true;
              pageInput = String(currentPage);
              (e.currentTarget as HTMLInputElement).blur();
            }
          }}
          onblur={() => {
            if (skipNextBlurCommit) {
              skipNextBlurCommit = false;
              return;
            }
            commitPageInput();
          }}
        />
        <span class="page-total">/ {totalPages || '-'}</span>
      </div>
      <button
        type="button"
        class="ctrl-btn"
        disabled={pdfLoading ||
          (effectiveDual ? spreadStartPage(currentPage) + 1 >= totalPages : currentPage >= totalPages)}
        onclick={() =>
          jumpToPage(
            effectiveDual
              ? Math.min(totalPages, spreadStartPage(currentPage) + 2)
              : currentPage + 1,
          )}
        title="下一页"
        aria-label="下一页"
      >
        →
      </button>
    </div>

    <div class="control-group">
      <button
        type="button"
        class="ctrl-btn"
        disabled={pdfLoading || totalPages === 0}
        onclick={zoomOut}
        title="缩小 (Ctrl+-)"
        aria-label="缩小"
      >
        −
      </button>
      <span class="zoom-readout">{displayZoomPercent}%</span>
      <button
        type="button"
        class="ctrl-btn"
        disabled={pdfLoading || totalPages === 0}
        onclick={zoomIn}
        title="放大 (Ctrl+=)"
        aria-label="放大"
      >
        +
      </button>
      <button
        type="button"
        class="ctrl-btn text-btn"
        class:active={zoomMode === 'fit-width'}
        disabled={pdfLoading || totalPages === 0}
        onclick={setFitWidth}
        title="适合页面宽度 (Ctrl+0)"
      >
        适合宽度
      </button>
    </div>

    <div class="control-group">
      <button
        type="button"
        class="ctrl-btn text-btn"
        class:active={showThumbs}
        disabled={pdfLoading || totalPages === 0}
        onclick={() => (showThumbs = !showThumbs)}
        title="显示或隐藏页面缩略图"
      >
        缩略图
      </button>
      <button
        type="button"
        class="ctrl-btn text-btn"
        class:active={dualPage && totalPages >= 2}
        disabled={pdfLoading || totalPages < 2}
        onclick={toggleDualPage}
        title="双页并排阅读（宽屏自动启用，窄屏回退单页）"
      >
        双页
      </button>
      <button
        type="button"
        class="ctrl-btn text-btn"
        disabled={pdfLoading || totalPages === 0}
        onclick={rotateClockwise}
        title="顺时针旋转 90°"
      >
        旋转
      </button>
      <button
        type="button"
        class="ctrl-btn text-btn"
        class:active={cropMargins}
        disabled={pdfLoading || totalPages === 0}
        onclick={() => (cropMargins = !cropMargins)}
        title="自动裁剪页面白边以增大阅读视野"
      >
        裁白边
      </button>
      <button
        type="button"
        class="ctrl-btn text-btn"
        class:active={colorFilter !== 'original'}
        data-pdf-filter={colorFilter}
        disabled={pdfLoading || totalPages === 0}
        onclick={() => (colorFilter = nextPdfColorFilter(colorFilter))}
        title={`切换页面护眼滤镜（当前：${currentFilterOption.label}）`}
      >
        {currentFilterOption.label}
      </button>
      {#if !isSecondary && !mobileMode && onOpenExtractPages}
        <button
          type="button"
          class="ctrl-btn text-btn"
          disabled={pdfLoading || totalPages === 0}
          onclick={() => onOpenExtractPages?.(currentPage, totalPages)}
          title="提取指定页码并另存为新 PDF"
        >
          提取页面
        </button>
      {/if}
    </div>
  </div>

  {/if}

  <div class="pdf-stage">
    {#if showThumbs && !pdfLoading && totalPages > 0}
      <aside class="pdf-thumb-drawer" aria-label="页面缩略图">
        {#if mobileMode}
          <div class="pdf-thumb-header">
            <span>缩略图</span>
            <button
              type="button"
              class="pdf-thumb-close"
              aria-label="关闭缩略图"
              onclick={() => (showThumbs = false)}
            >
              ×
            </button>
          </div>
        {/if}
        <div class="pdf-thumb-scroll" bind:this={thumbScrollEl}>
          {#each pageMetas as _, idx (idx)}
            {@const pNum = idx + 1}
            <button
              type="button"
              class="pdf-thumb-item"
              class:active={currentPage === pNum}
              data-thumb-page={pNum}
              use:registerThumbItem={pNum}
              onclick={() => jumpToPage(pNum)}
              aria-label={`跳转到第 ${pNum} 页`}
            >
              <div class="pdf-thumb-frame">
                <canvas class="pdf-thumb-canvas" use:registerThumbCanvas={pNum}></canvas>
              </div>
              <span class="pdf-thumb-num">{pNum}</span>
            </button>
          {/each}
        </div>
      </aside>
    {/if}

  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="pdf-scroll"
    bind:this={viewportEl}
    onscroll={handleScroll}
    onwheel={(e) => {
      if (Math.abs(e.deltaY) >= 4 || Math.abs(e.deltaX) >= 4) {
        onUserManualScroll?.();
      }
    }}
    onmouseup={handlePdfMouseUp}
    ontouchstart={(e) => {
      onUserManualScroll?.();
      handlePdfTouchStart(e);
    }}
    ontouchmove={handlePdfTouchMove}
    ontouchend={handlePdfTouchEnd}
    ontouchcancel={() => {
      pdfTouchStart = null;
      pdfPinchState = null;
      pdfPinchPreviewRatio = 1;
    }}
    onmousedown={(event) => {
      const target = event.target instanceof Element ? event.target : null;
      if (!target?.closest('.pdf-sel-pill') && pdfSelectionPill) {
        pdfSelectionPill = null;
      }
    }}
    oncontextmenu={(event) => {
      if (pdfSelectionPill) pdfSelectionPill = null;
      if (!onReaderContextMenu) return;
      const target = event.target instanceof Element ? event.target : null;
      if (
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          (target instanceof HTMLElement && target.isContentEditable))
      ) {
        return;
      }
      event.preventDefault();
      const selectionText = window.getSelection()?.toString().trim() ?? '';
      // External link hotspots handle their own contextmenu and stop propagation;
      // this lookup is a fallback so a PDF link is never reported as plain text.
      const linkHotspot = target?.closest<HTMLElement>('.pdf-link-hotspot[data-pdf-link-url]');
      const linkUrl = linkHotspot?.dataset.pdfLinkUrl ?? null;
      onReaderContextMenu(event, { selectionText, linkUrl, imageMedia: null });
    }}
  >
    {#if pdfError}
      <div class="pdf-status-box is-error" role="alert">
        <p>无法加载 PDF：{pdfError}</p>
      </div>
    {:else if pdfLoading}
      <div class="pdf-status-box">正在按需解析 PDF 页面与目录...</div>
    {:else}
      <div
        class="pdf-pages"
        class:inverted={colorFilter === 'dark'}
        data-pdf-filter={colorFilter}
        class:is-dual={effectiveDual}
        style={pdfPinchPreviewRatio !== 1
          ? `transform: scale(${pdfPinchPreviewRatio}); transform-origin: center top;`
          : undefined}
      >
        {#each pageMetas as _, idx (idx)}
          {@const pageNum = idx + 1}
          {@const dims = pageDisplaySize(pageNum)}
          <div
            class="pdf-page-slot"
            data-page={pageNum}
            style={`width:${dims.width}px;height:${dims.height}px`}
            use:registerSlot={pageNum}
          >
            <div class="pdf-page-sheet" style={`width:${dims.width}px;height:${dims.height}px`}>
              <div
                class="pdf-page-crop-inner"
                style={cropStyleForPage(pageNum)}
                use:registerCropInner={pageNum}
              >
                <canvas class="pdf-canvas" use:registerCanvas={pageNum}></canvas>
                <div class="textLayer" use:registerTextLayer={pageNum}></div>
                <div class="pdf-annot-layer" use:registerAnnotLayer={pageNum}></div>
                <div class="pdf-link-layer" use:registerLinkLayer={pageNum}></div>
              </div>
            </div>
          </div>
        {/each}
      </div>
    {/if}
  </div>
  </div>

  {#if pdfSelectionPill}
    <div
      class="pdf-sel-pill"
      style={`left:${pdfSelectionPill.x}px;top:${pdfSelectionPill.y}px`}
      role="toolbar"
      aria-label="PDF 文本摘录批注"
    >
      {#each HIGHLIGHT_COLORS as col (col.id)}
        <button
          type="button"
          class={`pdf-sel-dot dot-${col.id}`}
          title={`摘录为${col.label}批注`}
          aria-label={`摘录为${col.label}批注`}
          onmousedown={(e) => e.preventDefault()}
          onclick={() => handleQuickPdfAnnotate(col.id)}
        ></button>
      {/each}
      {#if !isSecondary && onLookupDictionary && pdfSelectionPill.anchor.exact.length <= 80}
        <button
          type="button"
          class="pdf-sel-action"
          onmousedown={(e) => e.preventDefault()}
          onclick={() => {
            const p = pdfSelectionPill;
            pdfSelectionPill = null;
            if (p) onLookupDictionary(p.anchor.exact, p.rect, p.anchor);
          }}
        >
          查词
        </button>
      {/if}
      <button
        type="button"
        class="pdf-sel-close"
        aria-label="关闭摘录条"
        onmousedown={(e) => e.preventDefault()}
        onclick={() => (pdfSelectionPill = null)}
      >
        ×
      </button>
    </div>
  {/if}
</main>

<style>
  .pdf-pane {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: transparent;
  }

  .pdf-controls {
    min-height: 38px;
    height: auto;
    padding: 4px 14px;
    border-bottom: 1px solid color-mix(in srgb, var(--border-subtle) 75%, transparent);
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 6px 10px;
    flex-shrink: 0;
    background: var(--surface-section-bar, color-mix(in srgb, var(--bg-paper) 82%, var(--bg-sidebar)));
  }

  .control-group {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
    min-width: 0;
    max-width: 100%;
  }

  .ctrl-btn {
    height: auto;
    min-height: 26px;
    min-width: 26px;
    padding: 2px 7px;
    line-height: 1.25;
    white-space: nowrap;
    flex-shrink: 0;
    border-radius: var(--radius-sm);
    border: 1px solid transparent;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition: background-color 0.12s ease, color 0.12s ease, border-color 0.12s ease;
  }

  .ctrl-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .ctrl-btn.active {
    background: var(--bg-active);
    color: var(--text-accent);
  }

  .ctrl-btn:disabled {
    opacity: 0.38;
    cursor: not-allowed;
  }

  .text-btn {
    font-size: calc(12px * var(--ui-font-scale, 1));
    padding: 2px 9px;
  }

  .page-jump {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-wrap: nowrap;
    flex-shrink: 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .page-input {
    width: 3.4em;
    min-width: 34px;
    max-width: 64px;
    height: auto;
    min-height: 24px;
    padding: 2px 4px;
    line-height: 1.2;
    border-radius: 5px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-paper);
    color: var(--text-primary);
    text-align: center;
    font-size: calc(12px * var(--ui-font-scale, 1));
  }

  .page-input:focus {
    outline: none;
    border-color: var(--text-accent);
  }

  .page-total,
  .zoom-readout {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
    min-width: 36px;
    text-align: center;
    white-space: nowrap;
  }

  .pdf-stage {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    overflow: hidden;
  }

  .pdf-thumb-drawer {
    width: 144px;
    flex-shrink: 0;
    background: var(--surface-sidebar-bg, var(--bg-sidebar));
    border-right: 1px solid color-mix(in srgb, var(--border-subtle) 65%, transparent);
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .pdf-thumb-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 4px 4px 4px 10px;
    border-bottom: 1px solid color-mix(in srgb, var(--border-subtle) 65%, transparent);
    font-size: 12px;
    font-weight: 600;
    color: var(--text-secondary);
    flex-shrink: 0;
  }

  .pdf-thumb-close {
    width: 44px;
    height: 44px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-primary);
    font-size: 20px;
    line-height: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    flex-shrink: 0;
  }

  .pdf-thumb-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 12px 10px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
  }

  .pdf-thumb-item {
    width: 100%;
    padding: 6px;
    border: 1.5px solid transparent;
    border-radius: 8px;
    background: transparent;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    cursor: pointer;
    transition: background-color 0.12s ease, border-color 0.12s ease;
  }

  .pdf-thumb-item:hover {
    background: var(--bg-hover);
  }

  .pdf-thumb-item.active {
    background: var(--bg-active);
    border-color: var(--text-accent);
  }

  .pdf-thumb-frame {
    width: 108px;
    min-height: 60px;
    border-radius: 4px;
    overflow: hidden;
    background: #fff;
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.14);
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .pdf-thumb-canvas {
    display: block;
  }

  @media print {
    .pdf-thumb-drawer,
    .pdf-controls,
    .pdf-sel-pill {
      display: none !important;
    }
  }

  @media (max-width: 640px) {
    .pdf-thumb-drawer {
      width: 112px;
    }

    .pdf-controls {
      overflow-x: auto;
      flex-wrap: nowrap;
      -webkit-overflow-scrolling: touch;
      gap: 6px;
      padding: 6px 8px;
    }

    .pdf-controls .control-group {
      flex-shrink: 0;
    }

    .pdf-scroll {
      padding: 12px 8px 64px;
    }
  }

  .pdf-thumb-num {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }

  .pdf-scroll {
    position: relative;
    flex: 1;
    overflow: auto;
    padding: 20px 24px 56px;
    background: var(--surface-paper-bg, color-mix(in srgb, var(--bg-app) 35%, var(--bg-paper)));
  }

  .pdf-pages {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 18px;
  }

  .pdf-pages.is-dual {
    display: grid;
    grid-template-columns: repeat(2, auto);
    justify-content: center;
    gap: 18px 16px;
  }

  .pdf-page-slot {
    position: relative;
    flex-shrink: 0;
  }

  .pdf-page-sheet {
    position: relative;
    background: #ffffff;
    border-radius: 4px;
    overflow: hidden;
    box-shadow: 0 2px 10px rgba(0, 0, 0, 0.12);
    transition: filter 0.18s ease;
  }

  .pdf-page-crop-inner {
    position: relative;
    width: 100%;
    height: 100%;
    transform-origin: 0 0;
    transition: transform 0.2s ease;
  }

  .pdf-pages[data-pdf-filter='sepia'] .pdf-page-sheet {
    filter: sepia(0.32) brightness(0.97) contrast(0.96);
  }

  .pdf-pages[data-pdf-filter='eyecare'] .pdf-page-sheet {
    filter: sepia(0.14) hue-rotate(48deg) saturate(0.85) brightness(0.96);
  }

  .pdf-pages[data-pdf-filter='dark'] .pdf-page-sheet,
  .pdf-pages.inverted .pdf-page-sheet {
    filter: invert(0.88) hue-rotate(180deg) contrast(0.95);
  }

  .pdf-annot-layer {
    position: absolute;
    inset: 0;
    z-index: 3;
    pointer-events: none;
  }

  :global(.pdf-annot-rect) {
    position: absolute;
    padding: 0;
    margin: 0;
    border: none;
    border-radius: 2px;
    pointer-events: auto;
    cursor: pointer;
    mix-blend-mode: multiply;
    transition: box-shadow 0.16s ease, opacity 0.16s ease;
  }

  :global(.pdf-annot-rect.color-yellow) {
    background: rgba(250, 204, 21, 0.36);
  }

  :global(.pdf-annot-rect.color-green) {
    background: rgba(74, 222, 128, 0.32);
  }

  :global(.pdf-annot-rect.color-blue) {
    background: rgba(96, 165, 250, 0.32);
  }

  :global(.pdf-annot-rect.color-pink) {
    background: rgba(244, 114, 182, 0.32);
  }

  :global(.pdf-annot-rect:hover) {
    opacity: 0.9;
  }

  :global(.pdf-annot-rect.is-active) {
    box-shadow: 0 0 0 2px var(--text-accent);
    z-index: 4;
  }

  .pdf-canvas {
    display: block;
  }

  .pdf-status-box {
    margin: 48px auto;
    max-width: 420px;
    padding: 16px 20px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-paper);
    color: var(--text-secondary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    text-align: center;
  }

  .pdf-status-box.is-error {
    color: var(--error-text);
    border-color: var(--error-border);
    background: var(--error-bg);
  }

  /* Aligned with pdfjs-dist 4.10.38 TextLayer layout */
  :global(.textLayer) {
    position: absolute;
    text-align: initial;
    inset: 0;
    overflow: clip;
    opacity: 1;
    line-height: 1;
    -webkit-text-size-adjust: none;
    text-size-adjust: none;
    forced-color-adjust: none;
    transform-origin: 0 0;
    z-index: 2;
  }

  :global(.textLayer :is(span, br)) {
    color: transparent;
    position: absolute;
    white-space: pre;
    cursor: text;
    transform-origin: 0% 0%;
  }

  :global(.textLayer ::selection) {
    background: rgba(47, 94, 158, 0.28);
  }

  .pdf-link-layer {
    position: absolute;
    inset: 0;
    pointer-events: none;
    z-index: 3;
  }

  :global(.pdf-link-hotspot) {
    position: absolute;
    pointer-events: auto;
    cursor: pointer;
    background: transparent;
    border: none;
    padding: 0;
    border-radius: 3px;
    transition: background-color 0.12s ease;
  }

  :global(.pdf-link-hotspot:hover),
  :global(.pdf-link-hotspot:focus-visible) {
    background: color-mix(in srgb, var(--text-accent) 16%, transparent);
    outline: 1px solid color-mix(in srgb, var(--text-accent) 45%, transparent);
  }

  .pdf-sel-pill {
    position: fixed;
    z-index: 110;
    height: 32px;
    padding: 0 8px;
    border-radius: 999px;
    background: var(--bg-paper);
    border: 1px solid var(--border-strong);
    box-shadow: var(--shadow-popover);
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .pdf-sel-dot {
    width: 16px;
    height: 16px;
    border-radius: 50%;
    border: 1px solid rgba(0, 0, 0, 0.14);
    cursor: pointer;
    padding: 0;
  }

  .pdf-sel-dot.dot-yellow {
    background: #e5c66c;
  }
  .pdf-sel-dot.dot-green {
    background: #88be96;
  }
  .pdf-sel-dot.dot-blue {
    background: #7ea8dc;
  }
  .pdf-sel-dot.dot-pink {
    background: #de92a4;
  }

  .pdf-sel-action {
    height: 22px;
    padding: 0 6px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(11px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .pdf-sel-action:hover {
    background: var(--bg-hover);
    color: var(--text-accent);
  }

  .pdf-sel-close {
    width: 18px;
    height: 18px;
    padding: 0;
    border: none;
    border-radius: 50%;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(14px * var(--ui-font-scale, 1));
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .pdf-sel-close:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }
</style>
