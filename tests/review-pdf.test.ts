import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import PdfExtractDialog from '../src/lib/components/PdfExtractDialog.svelte';
import * as PdfViewModule from '../src/lib/components/PdfView.svelte';
import WorkspaceSearchModal from '../src/lib/components/WorkspaceSearchModal.svelte';

// The ambient `*.svelte` declaration only types the default export, so the pure
// helpers exported from PdfView's `<script module>` are typed locally here.
interface ParsedPdfDestination {
  mode: string | null;
  named: string | null;
  ref: { num: number; gen: number } | null;
  pageIndex: number | null;
  left: number | null;
  top: number | null;
}
interface PdfDestDocumentLike {
  getDestination(name: string): Promise<unknown>;
  getPageIndex(ref: unknown): Promise<number>;
}
interface ResolvedPdfDestTarget {
  pageNumber: number;
  mode: string | null;
  left: number | null;
  top: number | null;
}
interface PdfPageBoxLike {
  rotation: number;
  viewBoxXMin: number;
  viewBoxXMax: number;
  viewBoxYMin: number;
  viewBoxYMax: number;
}
interface PdfExtractRenderTaskLike {
  promise: Promise<void>;
  cancel?: () => void;
}
interface PdfExtractPageLike {
  rotate?: number | null;
  getViewport: (params: { scale?: number; rotation?: number }) => { width: number; height: number };
  render: (params: {
    canvasContext: unknown;
    viewport: unknown;
  }) => PdfExtractRenderTaskLike;
}
interface PdfExtractCanvasLike {
  width: number;
  height: number;
  getContext: (
    contextId: '2d',
  ) => { fillStyle?: string; fillRect?: (x: number, y: number, w: number, h: number) => void } | null;
  toDataURL: (type?: string, quality?: number) => string;
}
interface PdfExtractPageLease {
  page: PdfExtractPageLike;
  release?: () => void;
}
interface PdfExtractRenderOptions {
  pageNumbers: number[];
  scale: number;
  userRotation: number;
  acquirePage: (pageNum: number) => Promise<PdfExtractPageLease>;
  createCanvas: () => PdfExtractCanvasLike;
  onProgress: (done: number, total: number) => void;
  isCancelled: () => boolean;
  pollIntervalMs?: number;
}
interface PdfViewModuleExports {
  default: unknown;
  effectivePdfRotation(pageRotate: number | null | undefined, userRotation: number): number;
  parsePdfDestination(dest: unknown): ParsedPdfDestination | null;
  resolvePdfDestinationTarget(
    docProxy: PdfDestDocumentLike,
    rawDest: unknown,
  ): Promise<ResolvedPdfDestTarget | null>;
  computePdfDestinationVerticalRatio(
    dest: { mode?: string | null; left?: number | null; top?: number | null },
    page: PdfPageBoxLike,
    userRotation: number,
  ): number;
  renderPdfPagesForExtract(
    options: PdfExtractRenderOptions,
  ): Promise<Array<{ widthPt: number; heightPt: number; jpegBase64: string }>>;
}
const pdfViewModule = PdfViewModule as unknown as PdfViewModuleExports;
const PdfView = pdfViewModule;
const {
  computePdfDestinationVerticalRatio,
  effectivePdfRotation,
  parsePdfDestination,
  renderPdfPagesForExtract,
  resolvePdfDestinationTarget,
} = pdfViewModule;

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const readRepoFile = (relativePath: string): string =>
  readFileSync(resolve(REPO_ROOT, relativePath), 'utf8');

const appCss = readRepoFile('src/app.css');
const pdfViewSrc = readRepoFile('src/lib/components/PdfView.svelte');
const pdfExtractSrc = readRepoFile('src/lib/components/PdfExtractDialog.svelte');
const workspaceSearchSrc = readRepoFile('src/lib/components/WorkspaceSearchModal.svelte');

/** Extract the declaration body of the first `selector { ... }` rule in a CSS text. */
function ruleBody(css: string, selector: string): string {
  const needle = `${selector} {`;
  const idx = css.indexOf(needle);
  if (idx < 0) return '';
  const open = css.indexOf('{', idx + needle.length - 1);
  if (open < 0) return '';
  let depth = 0;
  for (let i = open; i < css.length; i += 1) {
    const ch = css[i];
    if (ch === '{') depth += 1;
    else if (ch === '}') {
      depth -= 1;
      if (depth === 0) return css.slice(open + 1, i);
    }
  }
  return '';
}

function deferred() {
  let resolveFn!: () => void;
  let rejectFn!: (reason?: unknown) => void;
  const promise = new Promise<void>((res, rej) => {
    resolveFn = res;
    rejectFn = rej;
  });
  return { promise, resolve: resolveFn, reject: rejectFn };
}

interface FakeCanvas extends PdfExtractCanvasLike {
  encoded: number;
}

function createFakeCanvas(onEncode?: () => void): FakeCanvas {
  const canvas: FakeCanvas = {
    width: 0,
    height: 0,
    encoded: 0,
    getContext: () => ({ fillStyle: '', fillRect: () => {} }),
    toDataURL: () => {
      canvas.encoded += 1;
      onEncode?.();
      return 'data:image/jpeg;base64,ZmFrZUpwZWc=';
    },
  };
  return canvas;
}

function createFakePage(
  rotate: number | null | undefined,
  viewportCalls: Array<{ scale?: number; rotation?: number }>,
  onRender?: (params: { canvasContext: unknown; viewport: unknown }) => PdfExtractRenderTaskLike,
  dims: { width: number; height: number } = { width: 100, height: 200 },
): PdfExtractPageLike {
  return {
    rotate,
    getViewport: (params) => {
      viewportCalls.push(params);
      const scale = params.scale ?? 1;
      return { width: dims.width * scale, height: dims.height * scale };
    },
    render: (params) => onRender?.(params) ?? { promise: Promise.resolve() },
  };
}

describe('PdfView #15 effectivePdfRotation helper', () => {
  it('adds page.rotate and the user rotation modulo 360', () => {
    expect(effectivePdfRotation(0, 0)).toBe(0);
    expect(effectivePdfRotation(90, 0)).toBe(90);
    expect(effectivePdfRotation(90, 90)).toBe(180);
    expect(effectivePdfRotation(90, 180)).toBe(270);
    expect(effectivePdfRotation(90, 270)).toBe(0);
    expect(effectivePdfRotation(270, 270)).toBe(180);
    expect(effectivePdfRotation(180, 180)).toBe(0);
  });

  it('is defensive about missing / out-of-range rotations', () => {
    expect(effectivePdfRotation(null, 90)).toBe(90);
    expect(effectivePdfRotation(undefined, 270)).toBe(270);
    expect(effectivePdfRotation(450, 0)).toBe(90);
    expect(effectivePdfRotation(-90, 0)).toBe(270);
    expect(effectivePdfRotation(0, -90)).toBe(270);
    expect(effectivePdfRotation(Number.NaN, 90)).toBe(90);
  });
});

describe('PdfView #15 renderPdfPagesForExtract rotation', () => {
  it('renders extracted pages with (page.rotate + userRotation) % 360 for every viewport', async () => {
    const cases = [
      { rotate: 90, user: 180, expected: 270 },
      { rotate: 270, user: 270, expected: 180 },
      { rotate: 0, user: 90, expected: 90 },
      { rotate: null, user: 90, expected: 90 },
    ];
    for (const { rotate, user, expected } of cases) {
      const viewportCalls: Array<{ scale?: number; rotation?: number }> = [];
      const renderedViewports: Array<{ width?: number; height?: number }> = [];
      const page = createFakePage(rotate, viewportCalls, ({ viewport }) => {
        renderedViewports.push(viewport as { width?: number; height?: number });
        return { promise: Promise.resolve() };
      });
      const canvas = createFakeCanvas();
      const progress: Array<[number, number]> = [];
      const payloads = await renderPdfPagesForExtract({
        pageNumbers: [1],
        scale: 2.5,
        userRotation: user,
        acquirePage: async () => ({ page }),
        createCanvas: () => canvas,
        onProgress: (done, total) => progress.push([done, total]),
        isCancelled: () => false,
      });

      expect(viewportCalls).toEqual([
        { scale: 1, rotation: expected },
        { scale: 2.5, rotation: expected },
      ]);
      expect(renderedViewports).toHaveLength(1);
      expect(renderedViewports[0]).toEqual({ width: 250, height: 500 });
      // The offscreen canvas is reset after encoding; its size at render time
      // matches the rotated viewport (checked through the captured viewport).
      expect(canvas.encoded).toBe(1);
      expect(canvas.width).toBe(0);
      expect(canvas.height).toBe(0);
      expect(payloads).toEqual([
        { widthPt: 100, heightPt: 200, jpegBase64: 'ZmFrZUpwZWc=' },
      ]);
      expect(progress).toEqual([[1, 1]]);
    }
  });

  it('clamps the render scale to 1.0..3.5 while keeping the rotation', async () => {
    const viewportCalls: Array<{ scale?: number; rotation?: number }> = [];
    const page = createFakePage(180, viewportCalls);
    await renderPdfPagesForExtract({
      pageNumbers: [1],
      scale: 0.2,
      userRotation: 0,
      acquirePage: async () => ({ page }),
      createCanvas: () => createFakeCanvas(),
      onProgress: () => {},
      isCancelled: () => false,
    });
    expect(viewportCalls).toEqual([
      { scale: 1, rotation: 180 },
      { scale: 1, rotation: 180 },
    ]);
  });

  it('cancels nothing and reports sequential progress for multiple pages', async () => {
    const acquired: number[] = [];
    const progress: number[] = [];
    const options: PdfExtractRenderOptions = {
      pageNumbers: [2, 5],
      scale: 2,
      userRotation: 90,
      acquirePage: async (pageNum) => {
        acquired.push(pageNum);
        return { page: createFakePage(0, [], undefined, { width: 10, height: pageNum }) };
      },
      createCanvas: () => createFakeCanvas(),
      onProgress: (done) => progress.push(done),
      isCancelled: () => false,
    };
    const payloads = await renderPdfPagesForExtract(options);
    expect(acquired).toEqual([2, 5]);
    expect(progress).toEqual([1, 2]);
    expect(payloads).toHaveLength(2);
    expect(payloads[0].jpegBase64).toBe('ZmFrZUpwZWc=');
  });
});

describe('PdfView #32 renderPdfPagesForExtract cancellation', () => {
  it('throws before touching any page when already cancelled', async () => {
    const acquirePage = vi.fn(async () => ({ page: createFakePage(0, []) }));
    await expect(
      renderPdfPagesForExtract({
        pageNumbers: [1, 2],
        scale: 2,
        userRotation: 0,
        acquirePage,
        createCanvas: () => createFakeCanvas(),
        onProgress: () => {},
        isCancelled: () => true,
      }),
    ).rejects.toThrow('已取消页面提取。');
    expect(acquirePage).not.toHaveBeenCalled();
  });

  it('cancels the active RenderTask while rendering and returns no data', async () => {
    const started = deferred();
    const task = deferred();
    let cancelCalls = 0;
    const viewportCalls: Array<{ scale?: number; rotation?: number }> = [];
    const page = createFakePage(0, viewportCalls, () => ({
      promise: task.promise,
      cancel: () => {
        cancelCalls += 1;
        task.reject(new Error('RenderingCancelledException'));
      },
    }));
    const progress: number[] = [];
    const acquired: number[] = [];
    let cancelled = false;
    const promise = renderPdfPagesForExtract({
      pageNumbers: [1, 2],
      scale: 2,
      userRotation: 0,
      acquirePage: async (pageNum) => {
        acquired.push(pageNum);
        started.resolve();
        return { page };
      },
      createCanvas: () => createFakeCanvas(),
      onProgress: (done) => progress.push(done),
      isCancelled: () => cancelled,
      pollIntervalMs: 4,
    });
    await started.promise;
    // Let the loop advance into page.render() before cancelling.
    await new Promise((resolveTick) => setTimeout(resolveTick, 10));
    cancelled = true;
    await expect(promise).rejects.toThrow('已取消页面提取。');
    expect(cancelCalls).toBeGreaterThanOrEqual(1);
    expect(progress).toEqual([]);
    expect(acquired).toEqual([1]);
  });

  it('drops a page when cancellation happens before encoding or during toDataURL', async () => {
    let cancelled = false;
    const canvas = createFakeCanvas(() => {
      cancelled = true;
    });
    const progress: number[] = [];
    const released: number[] = [];
    await expect(
      renderPdfPagesForExtract({
        pageNumbers: [1],
        scale: 2,
        userRotation: 0,
        acquirePage: async () => ({
          page: createFakePage(0, []),
          release: () => released.push(1),
        }),
        createCanvas: () => canvas,
        onProgress: (done) => progress.push(done),
        isCancelled: () => cancelled,
      }),
    ).rejects.toThrow('已取消页面提取。');
    // Encoding may have started synchronously, but nothing is reported/returned.
    expect(canvas.encoded).toBe(1);
    expect(progress).toEqual([]);
    expect(released).toEqual([1]);
  });

  it('stops between pages without acquiring later pages', async () => {
    let cancelled = false;
    const acquired: number[] = [];
    const progress: number[] = [];
    await expect(
      renderPdfPagesForExtract({
        pageNumbers: [1, 2, 3],
        scale: 2,
        userRotation: 0,
        acquirePage: async (pageNum) => {
          acquired.push(pageNum);
          return { page: createFakePage(0, []) };
        },
        createCanvas: () => createFakeCanvas(),
        onProgress: (done) => {
          progress.push(done);
          if (done === 1) cancelled = true;
        },
        isCancelled: () => cancelled,
      }),
    ).rejects.toThrow('已取消页面提取。');
    expect(acquired).toEqual([1]);
    expect(progress).toEqual([1]);
  });
});

describe('PdfView #31 PDF destination parsing helpers', () => {
  it('parses named destinations and numeric (0-based) page indexes', () => {
    expect(parsePdfDestination('chapter-2')).toEqual({
      mode: null,
      named: 'chapter-2',
      ref: null,
      pageIndex: null,
      left: null,
      top: null,
    });
    expect(parsePdfDestination(4)).toMatchObject({ pageIndex: 4, named: null, ref: null });
    expect(parsePdfDestination(0)).toMatchObject({ pageIndex: 0 });
    expect(parsePdfDestination('   ')).toBeNull();
    expect(parsePdfDestination(Number.NaN)).toBeNull();
  });

  it('parses explicit destinations with refs / indexes and each fit mode', () => {
    // pdf.js structured-clones the PDF Name into { name } and keeps args after it.
    expect(parsePdfDestination([{ num: 7, gen: 0 }, { name: 'XYZ' }, 12.5, 700, null])).toEqual({
      mode: 'XYZ',
      named: null,
      ref: { num: 7, gen: 0 },
      pageIndex: null,
      left: 12.5,
      top: 700,
    });
    expect(parsePdfDestination([3, { name: 'FitH' }, 500])).toMatchObject({
      ref: null,
      pageIndex: 3,
      mode: 'FitH',
      left: null,
      top: 500,
    });
    expect(parsePdfDestination([1, { name: 'FitV' }, 42])).toMatchObject({
      pageIndex: 1,
      mode: 'FitV',
      left: 42,
      top: null,
    });
    expect(parsePdfDestination([{ num: 1, gen: 0 }, { name: 'FitR' }, 10, 20, 100, 300])).toMatchObject({
      mode: 'FitR',
      left: 10,
      top: 300,
    });
    // Already-normalised coordinate objects (and fit modes starting from 0 left/top).
    expect(parsePdfDestination([2, { left: 5, top: 420, zoom: 0 }])).toMatchObject({
      pageIndex: 2,
      left: 5,
      top: 420,
    });
    expect(parsePdfDestination([{ num: 2, gen: 0 }, { name: 'XYZ', left: 8, top: 88 }])).toMatchObject({
      ref: { num: 2, gen: 0 },
      left: 8,
      top: 88,
    });
    expect(parsePdfDestination([0, { name: 'Fit' }])).toMatchObject({ pageIndex: 0, mode: 'Fit' });
  });

  it('rejects malformed destination shapes without throwing', () => {
    expect(parsePdfDestination(null)).toBeNull();
    expect(parsePdfDestination(undefined)).toBeNull();
    expect(parsePdfDestination([])).toBeNull();
    expect(parsePdfDestination([null, { name: 'XYZ' }])).toBeNull();
    expect(parsePdfDestination([{ foo: 1 }, { name: 'XYZ' }])).toBeNull();
    expect(parsePdfDestination([Number.NaN, { name: 'XYZ' }])).toBeNull();
  });

  it('resolves named destinations and indirect page refs through the document proxy', async () => {
    const getDestination = vi.fn(async (name: string) => {
      if (name === 'intro') return [{ num: 10, gen: 0 }, { name: 'XYZ' }, 0, 640, null];
      return null;
    });
    const getPageIndex = vi.fn(async (ref: unknown) => {
      const num = (ref as { num?: number }).num;
      if (typeof num === 'number') return num - 1;
      throw new Error('Invalid pageIndex request.');
    });
    const doc: PdfDestDocumentLike = { getDestination, getPageIndex };

    await expect(resolvePdfDestinationTarget(doc, 'intro')).resolves.toEqual({
      pageNumber: 10,
      mode: 'XYZ',
      left: 0,
      top: 640,
    });
    expect(getDestination).toHaveBeenCalledWith('intro');
    expect(getPageIndex).toHaveBeenCalledWith({ num: 10, gen: 0 });

    await expect(resolvePdfDestinationTarget(doc, 'missing')).resolves.toBeNull();
    await expect(resolvePdfDestinationTarget(doc, [{ num: 3, gen: 1 }, { name: 'Fit' }])).resolves.toEqual({
      pageNumber: 3,
      mode: 'Fit',
      left: null,
      top: null,
    });
    // Numeric page indexes are already 0-based and need no ref lookup.
    await expect(resolvePdfDestinationTarget(doc, [4, { name: 'FitH' }, 200])).resolves.toEqual({
      pageNumber: 5,
      mode: 'FitH',
      left: null,
      top: 200,
    });
    await expect(resolvePdfDestinationTarget(doc, [{ num: -1, gen: 0 }, { name: 'Fit' }])).resolves.toBeNull();
    await expect(resolvePdfDestinationTarget(doc, null)).resolves.toBeNull();
  });

  it('maps destination coordinates onto page-relative vertical offsets for every rotation', () => {
    const box = { rotation: 0, viewBoxXMin: 0, viewBoxXMax: 600, viewBoxYMin: 0, viewBoxYMax: 800 };
    // rotation 0: top is measured from the top edge (PDF y grows upwards).
    expect(computePdfDestinationVerticalRatio({ mode: 'XYZ', top: 700 }, box, 0)).toBeCloseTo(0.125);
    expect(computePdfDestinationVerticalRatio({ mode: 'XYZ', top: null }, box, 0)).toBe(0);
    // rotation 180: y grows downwards after rotation.
    expect(computePdfDestinationVerticalRatio({ mode: 'XYZ', top: 700 }, box, 180)).toBeCloseTo(0.875);
    // FitH / FitR carry top, FitV carries left.
    expect(computePdfDestinationVerticalRatio({ mode: 'FitH', top: 400 }, box, 0)).toBeCloseTo(0.5);
    expect(computePdfDestinationVerticalRatio({ mode: 'FitR', left: 10, top: 200 }, box, 0)).toBeCloseTo(0.75);
    // Page /Rotate 90: visual vertical axis follows PDF x.
    expect(computePdfDestinationVerticalRatio({ mode: 'XYZ', left: 200, top: 10 }, { ...box, rotation: 90 }, 0)).toBeCloseTo(
      200 / 600,
    );
    // Page /Rotate 270 + user rotation 180 => effective 90 again.
    expect(computePdfDestinationVerticalRatio({ mode: 'FitV', left: 300 }, { ...box, rotation: 270 }, 180)).toBeCloseTo(0.5);
    // User rotation 270 (page unrotated): visual top is near PDF xMax.
    expect(computePdfDestinationVerticalRatio({ mode: 'XYZ', left: 150, top: 10 }, box, 270)).toBeCloseTo(0.75);
    // Missing coordinate for the active axis => top of page.
    expect(computePdfDestinationVerticalRatio({ mode: 'XYZ', left: null, top: 10 }, { ...box, rotation: 90 }, 0)).toBe(0);
    expect(computePdfDestinationVerticalRatio({ mode: 'FitH', top: 10 }, { ...box, rotation: 90 }, 0)).toBe(0);
    // Clamping and non-finite safety.
    expect(computePdfDestinationVerticalRatio({ mode: 'XYZ', top: 9999 }, box, 0)).toBe(0);
    expect(computePdfDestinationVerticalRatio({ mode: 'XYZ', top: -50 }, box, 0)).toBe(1);
    expect(computePdfDestinationVerticalRatio({ mode: 'XYZ', top: null }, box, 0)).toBe(0);
    expect(
      computePdfDestinationVerticalRatio({ mode: 'XYZ', top: 100 }, { ...box, viewBoxYMin: 100, viewBoxYMax: 100 }, 0),
    ).toBe(0);
  });
});

describe('PdfView.svelte static invariants (#15 #16 #31 #32)', () => {
  it('never passes raw userRotation to pdf.js viewports (thumbnail, extract, canvas)', () => {
    expect(pdfViewSrc).not.toMatch(/getViewport\(\{[^}]*rotation:\s*userRotation/);
    expect(pdfViewSrc).not.toMatch(/getViewport\(\{[^}]*rotation:\s*myRotation/);
    expect(pdfViewSrc).toContain('const effectiveRot = effectivePdfRotation(page.rotate, myRotation);');
    expect(pdfViewSrc).toContain('const effectiveRot = effectivePdfRotation(page.rotate, userRotation);');
    expect(pdfViewSrc).toContain('effectivePdfRotation(page.rotate, userRotation)');
    // Main canvas render key reflects the effective rotation.
    expect(pdfViewSrc).toContain(
      'const renderKey = `${scale.toFixed(4)}|${effectivePdfRotation(metaRotate, userRotation)}|${dpr.toFixed(2)}`;',
    );
    expect(pdfViewSrc).toContain(
      'const finalRenderKey = `${finalScale.toFixed(4)}|${effectiveRot}|${dpr.toFixed(2)}`;',
    );
  });

  it('tracks and cancels thumbnail RenderTasks with cache keys that include rotation', () => {
    expect(pdfViewSrc).toContain('const activeThumbTasks = new Map<number, RenderTask>();');
    expect(pdfViewSrc).toContain('const pendingThumbTasks = new Map<number, Promise<void>>();');
    expect(pdfViewSrc).toContain('const thumbRenderedKeys = new Map<number, string>();');
    expect(pdfViewSrc).toMatch(
      /function cancelThumbRender\(pageNum: number\) \{[\s\S]*?task\.cancel\(\);/,
    );
    expect(pdfViewSrc).toMatch(
      /function cancelAllThumbRenders\(\) \{[\s\S]*?cancelThumbRender\(pageNum\);[\s\S]*?activeThumbTasks\.clear\(\);/,
    );
    expect(pdfViewSrc).toContain('cancelAllThumbRenders();');
    expect(pdfViewSrc).toContain('const renderKey = `${effectiveRot}|${dpr}|${targetW}`;');
    expect(pdfViewSrc).toContain('thumbRenderedKeys.set(nextPage, renderKey);');
    // Only the latest generation may publish a rendered thumbnail after awaiting.
    expect(pdfViewSrc).toMatch(
      /if \(!renderedOk\) continue;[\s\S]*?if \(myEpoch !== thumbEpoch \|\| pdfDoc !== myDoc \|\| !showThumbs\) break;[\s\S]*?renderedThumbPages\.add\(nextPage\);/,
    );
    // Stale task settling is awaited before a new render starts on the same canvas.
    expect(pdfViewSrc).toMatch(
      /const prior = pendingThumbTasks\.get\(nextPage\);[\s\S]*?await prior;/,
    );
  });

  it('intercepts auxclick and routes PDF link context menus with the link URL', () => {
    expect(pdfViewSrc).toContain("anchor.addEventListener('auxclick'");
    expect(pdfViewSrc).toContain("anchor.addEventListener('contextmenu'");
    expect(pdfViewSrc).toMatch(/if \(ev\.button === 1\) \{[\s\S]*?onRequestExternalUrl\?\.\(safeUrl\);/);
    expect(pdfViewSrc).toContain('anchor.dataset.pdfLinkUrl = safeUrl;');
    expect(pdfViewSrc).toContain(
      'onReaderContextMenu?.(ev, { selectionText, linkUrl: safeUrl, imageMedia: null });',
    );
    // The scroll fallback resolves the hotspot URL from the event target instead
    // of hardcoding linkUrl: null.
    expect(pdfViewSrc).toContain(
      "const linkHotspot = target?.closest<HTMLElement>('.pdf-link-hotspot[data-pdf-link-url]');",
    );
    expect(pdfViewSrc).toContain('const linkUrl = linkHotspot?.dataset.pdfLinkUrl ?? null;');
    expect(pdfViewSrc).toContain(
      'onReaderContextMenu(event, { selectionText, linkUrl, imageMedia: null });',
    );
  });

  it('jumps internal PDF links through the page navigation path with measured page metadata', () => {
    expect(pdfViewSrc).toContain('async function jumpToPdfInternalTarget(');
    expect(pdfViewSrc).toMatch(/await ensurePageMeta\(pageNum\);[\s\S]*?jumpToCheckpoint\(pageNum, ratio\);/);
    expect(pdfViewSrc).toContain('const target = await resolvePdfDestinationTarget(docProxy, destVal);');
    expect(pdfViewSrc).toContain('await jumpToPdfInternalTarget(docProxy, target, epochAtStart);');
    expect(pdfViewSrc).toContain('if (pdfDoc !== docProxy || loadEpoch !== epochAtStart) return;');
  });

  it('hides the PDF thumbnail drawer and toolbar in print styles', () => {
    const styleStart = pdfViewSrc.indexOf('<style>');
    const style = pdfViewSrc.slice(styleStart);
    expect(style).toMatch(/@media print\s*\{[\s\S]*?\.pdf-thumb-drawer[\s\S]*?display:\s*none\s*!important/);
    expect(style).toMatch(/@media print\s*\{[\s\S]*?\.pdf-controls[\s\S]*?display:\s*none\s*!important/);
  });

  it('wraps the PDF top toolbar and controls for narrow widths and enlarged fonts', () => {
    const style = pdfViewSrc.slice(pdfViewSrc.indexOf('<style>'));
    const controls = ruleBody(style, '.pdf-controls');
    expect(controls).toMatch(/height:\s*auto/);
    expect(controls).toMatch(/min-height:\s*38px/);
    expect(controls).toMatch(/flex-wrap:\s*wrap/);
    const group = ruleBody(style, '.control-group');
    expect(group).toMatch(/flex-wrap:\s*wrap/);
    expect(group).toMatch(/min-width:\s*0/);
    const btn = ruleBody(style, '.ctrl-btn');
    expect(btn).toMatch(/height:\s*auto/);
    expect(btn).toMatch(/min-height:\s*26px/);
    expect(btn).toMatch(/white-space:\s*nowrap/);
    expect(btn).not.toMatch(/(^|\s)height:\s*26px/);
    const input = ruleBody(style, '.page-input');
    expect(input).toMatch(/height:\s*auto/);
    expect(input).toMatch(/min-height:\s*24px/);
  });
});

describe('PdfExtractDialog #32 pending, Escape layering and cancellation', () => {
  function dialogProps() {
    return {
      open: true,
      docTitle: 'Manual',
      currentPage: 2,
      totalPages: 12,
      onClose: vi.fn(),
      onExtract: vi.fn(),
      onCancelExtract: vi.fn(),
    };
  }

  function forceBackdropZIndex(): HTMLElement {
    const backdrop = document.querySelector('.extract-backdrop') as HTMLElement;
    // In case component CSS is not injected by the test runner, mirror the
    // scoped z-index (210) on the element so the layer comparison is exercised.
    backdrop.style.zIndex = '210';
    return backdrop;
  }

  it('closes on Escape when topmost and yields to a higher overlay layer', async () => {
    const props = dialogProps();
    render(PdfExtractDialog, { props });
    const backdrop = forceBackdropZIndex();

    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(props.onClose).toHaveBeenCalledTimes(1);

    const higher = document.createElement('div');
    higher.dataset.modalLayer = 'higher-modal';
    higher.style.zIndex = '999';
    document.body.appendChild(higher);
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(props.onClose).toHaveBeenCalledTimes(1);
    higher.remove();

    // A lower layer does not steal Escape from the extract dialog.
    const lower = document.createElement('div');
    lower.dataset.popoverLayer = 'lower-popover';
    lower.style.zIndex = '100';
    document.body.appendChild(lower);
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(props.onClose).toHaveBeenCalledTimes(2);
    lower.remove();

    // Equal z-index: the layer later in DOM order is visually on top.
    const tie = document.createElement('div');
    tie.dataset.modalLayer = 'tie-modal';
    tie.style.zIndex = '210';
    document.body.appendChild(tie);
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(props.onClose).toHaveBeenCalledTimes(2);
    tie.remove();
    expect(backdrop.isConnected).toBe(true);
  });

  it('locks close / submit / cancel buttons, Escape and backdrop while pending', async () => {
    const props = dialogProps();
    render(PdfExtractDialog, { props: { ...props, pending: true } });
    const backdrop = forceBackdropZIndex();

    const closeBtn = screen.getByLabelText('关闭提取对话框') as HTMLButtonElement;
    const submitBtn = screen.getByRole('button', { name: '选择位置并导出' }) as HTMLButtonElement;
    const cancelBtn = screen.getByRole('button', { name: '取消' }) as HTMLButtonElement;
    expect(closeBtn.disabled).toBe(true);
    expect(submitBtn.disabled).toBe(true);
    expect(cancelBtn.disabled).toBe(true);

    await fireEvent.click(submitBtn);
    await fireEvent.click(closeBtn);
    await fireEvent.click(cancelBtn);
    await fireEvent.click(backdrop);
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(props.onExtract).not.toHaveBeenCalled();
    expect(props.onClose).not.toHaveBeenCalled();
    expect(props.onCancelExtract).not.toHaveBeenCalled();

    // The custom range input is disabled as well while pending.
    expect((screen.queryByLabelText('自定义提取页码范围') as HTMLInputElement | null)).toBeNull();
  });

  it('keeps cancel-extract usable while busy and disables it while pending', async () => {
    const props = dialogProps();
    const { rerender } = render(PdfExtractDialog, {
      props: { ...props, busy: true, progress: { done: 1, total: 3 } },
    });
    forceBackdropZIndex();
    const cancelBusy = screen.getByRole('button', { name: '取消提取' }) as HTMLButtonElement;
    expect(cancelBusy.disabled).toBe(false);
    await fireEvent.click(cancelBusy);
    expect(props.onCancelExtract).toHaveBeenCalledTimes(1);
    // Escape while busy must not close the dialog.
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(props.onClose).not.toHaveBeenCalled();

    await rerender({
      ...props,
      busy: true,
      pending: true,
      progress: { done: 1, total: 3 },
    });
    const cancelBusyPending = screen.getByRole('button', { name: '取消提取' }) as HTMLButtonElement;
    expect(cancelBusyPending.disabled).toBe(true);
    await fireEvent.click(cancelBusyPending);
    expect(props.onCancelExtract).toHaveBeenCalledTimes(1);
  });

  it('lets the custom-range input close on Escape only when unlocked and topmost', async () => {
    const props = dialogProps();
    render(PdfExtractDialog, { props });
    forceBackdropZIndex();
    await fireEvent.click(screen.getByRole('button', { name: '自定义范围' }));
    const input = screen.getByLabelText('自定义提取页码范围');
    await fireEvent.keyDown(input, { key: 'Escape' });
    expect(props.onClose).toHaveBeenCalledTimes(1);
  });

  it('supports pending as an optional prop and hides the backdrop in print CSS', () => {
    expect(pdfExtractSrc).toMatch(/pending\?: boolean;/);
    expect(pdfExtractSrc).toMatch(/pending = false/);
    const style = pdfExtractSrc.slice(pdfExtractSrc.indexOf('<style>'));
    expect(style).toMatch(/@media print\s*\{[\s\S]*?\.extract-backdrop[\s\S]*?display:\s*none\s*!important/);
  });
});

describe('WorkspaceSearchModal #34 format chips wrap safely', () => {
  it('renders all ten format chips inside the wrapping .format-chips container', () => {
    const { container } = render(WorkspaceSearchModal, {
      props: { open: true, workspaces: [], onSelectHit: vi.fn(), onClose: vi.fn() },
    });
    const chips = Array.from(container.querySelectorAll('.format-chips .chip-btn')).map((el) =>
      el.textContent?.trim(),
    );
    expect(chips).toEqual([
      '全部',
      'MD',
      'TXT',
      '表格',
      'HTML',
      'DOCX',
      'XLSX',
      'PPTX',
      'EPUB',
      'MOBI',
      'PDF',
    ]);
    expect(container.querySelectorAll('.format-chips')).toHaveLength(1);
  });

  it('wraps chips and lets buttons grow with the UI font scale instead of clipping', () => {
    const style = workspaceSearchSrc.slice(workspaceSearchSrc.indexOf('<style>'));
    const chips = ruleBody(style, '.format-chips');
    expect(chips).toMatch(/flex-wrap:\s*wrap/);
    expect(chips).toMatch(/min-width:\s*0/);
    expect(chips).toMatch(/max-width:\s*100%/);
    const btn = ruleBody(style, '.chip-btn');
    expect(btn).toMatch(/height:\s*auto/);
    expect(btn).toMatch(/min-height:\s*23px/);
    expect(btn).toMatch(/white-space:\s*nowrap/);
    expect(btn).toMatch(/flex-shrink:\s*0/);
    expect(btn).toMatch(/font-size:\s*calc\(11\.5px \* var\(--ui-font-scale, 1\)\)/);
  });
});

describe('app.css #32 + #34 layout, dark palette and print styles', () => {
  it('fills system-dark theme palette with --badge-xlsx and --badge-pptx', () => {
    const systemDark = ruleBody(appCss, ":root[data-theme='system']");
    expect(systemDark).toContain('--bg-app: #16181D;');
    expect(systemDark).toContain('--badge-xlsx: #63C492;');
    expect(systemDark).toContain('--badge-pptx: #EA8F6F;');
  });

  it('provides dark colours for LOG badges and active level chips in dark and system-dark', () => {
    for (const theme of ['dark', 'system']) {
      expect(appCss).toMatch(
        new RegExp(
          `:root\\[data-theme='${theme}'\\] \\.md-prose\\.is-log \\.reed-log-badge\\.is-error \\{\\s*color: #f87171;`,
        ),
      );
      expect(appCss).toMatch(
        new RegExp(
          `:root\\[data-theme='${theme}'\\] \\.md-prose\\.is-log \\.reed-log-badge\\.is-warn \\{\\s*color: #fbbf24;`,
        ),
      );
      expect(appCss).toMatch(
        new RegExp(
          `:root\\[data-theme='${theme}'\\] \\.md-prose\\.is-log \\.reed-log-badge\\.is-info \\{\\s*color: #60a5fa;`,
        ),
      );
      for (const level of ['error', 'warn', 'info']) {
        expect(appCss).toMatch(
          new RegExp(
            `:root\\[data-theme='${theme}'\\] \\.reed-log-toolbar \\.rt-chip\\.is-${level}\\.active \\{[\\s\\S]*?color: #`,
          ),
        );
      }
    }
    // The system-dark overrides must live inside a prefers-color-scheme: dark block.
    const darkMediaIdx = appCss.indexOf('@media (prefers-color-scheme: dark)');
    expect(darkMediaIdx).toBeGreaterThan(-1);
    expect(appCss).toMatch(
      /@media \(prefers-color-scheme: dark\) \{[\s\S]*?:root\[data-theme='system'\] \.md-prose\.is-log \.reed-log-badge\.is-error/,
    );
    expect(appCss).toMatch(
      /@media \(prefers-color-scheme: dark\) \{[\s\S]*?:root\[data-theme='system'\] \.reed-log-toolbar \.rt-chip\.is-error\.active/,
    );
  });

  it('keeps plain Markdown table horizontal scrolling while tabular/CSV/XLSX tables become real tables', () => {
    const plain = ruleBody(appCss, '.md-prose table');
    expect(plain).toMatch(/display:\s*block/);
    expect(plain).toMatch(/overflow-x:\s*auto/);

    const wrap = ruleBody(appCss, '.md-prose.is-tabular .reed-tabular-wrap');
    expect(wrap).toMatch(/overflow:\s*auto/);
    expect(wrap).toMatch(/max-height:\s*min\(72vh, 760px\)/);
    expect(wrap).toMatch(/width:\s*100%/);

    const table = ruleBody(appCss, '.md-prose.is-tabular .reed-tabular-table');
    expect(table).toMatch(/display:\s*table/);
    expect(table).toMatch(/overflow:\s*visible/);
    expect(table).toMatch(/width:\s*100%/);
    expect(table).toMatch(/min-width:\s*max-content/);

    const thead = ruleBody(appCss, '.md-prose.is-tabular .reed-tabular-table thead th');
    expect(thead).toMatch(/position:\s*sticky/);
    expect(thead).toMatch(/top:\s*0/);
    expect(thead).toMatch(/background:\s*var\(--bg-paper\)/);

    for (const selector of [
      '.md-prose.is-docx .reed-docx-table-wrap table',
      '.md-prose.is-pptx .reed-pptx-table-wrap table',
    ]) {
      const wrappedTable = ruleBody(appCss, selector);
      expect(wrappedTable).toMatch(/display:\s*table/);
      expect(wrappedTable).toMatch(/overflow:\s*visible/);
    }
  });

  it('hides every overlay / floating layer in @media print', () => {
    const printIdx = appCss.lastIndexOf('@media print {');
    expect(printIdx).toBeGreaterThan(-1);
    const printCss = appCss.slice(printIdx);
    for (const selector of [
      '.pdf-thumb-drawer',
      '.pdf-controls',
      '.pdf-sel-pill',
      '.pdf-link-layer',
      '.ext-link-bar',
      '.dict-popover',
      '.extract-backdrop',
      '.ws-backdrop',
      '[data-popover-layer]',
      '[data-modal-layer]',
    ]) {
      expect(printCss).toContain(selector);
    }
    expect(printCss).toMatch(/\[data-modal-layer\][\s\S]*?display:\s*none\s*!important/);
    // Printable tabular wrapper must release its scroll/max-height constraints.
    const printWrapRule = printCss.slice(
      printCss.indexOf('.md-prose.is-tabular .reed-tabular-wrap,'),
    );
    expect(printWrapRule).toMatch(/overflow:\s*visible\s*!important/);
    expect(printWrapRule).toMatch(/max-height:\s*none\s*!important/);
  });
});

describe('PdfView default export still loads (#15–#32 integration smoke)', () => {
  it('exposes a Svelte component', () => {
    expect(PdfView).toBeTruthy();
  });
});
