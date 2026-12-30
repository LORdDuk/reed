import type { PdfExtractPagePayload as PdfExtractPayload } from '../types';

export type MobilePdfAction = 'in' | 'out' | 'width' | 'rotate' | 'thumbs' | 'crop' | 'filter' | 'dual' | 'reflow';

export interface MobilePdfControls {
  zoom: number;
  filter: string;
  canDual: boolean;
  canReflow?: boolean;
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
