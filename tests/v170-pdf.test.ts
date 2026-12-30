import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  computeCropTransform,
  detectCanvasCropBox,
  findPdfAnnotationRange,
  getPdfAnnotationPage,
  nextPdfColorFilter,
  PDF_FILTER_OPTIONS,
} from '../src/lib/pdfEnhance';
import type { Annotation } from '../src/lib/types';

function makeCanvasBuffer(width: number, height: number, fill = [255, 255, 255, 255]): Uint8ClampedArray {
  const buf = new Uint8ClampedArray(width * height * 4);
  for (let i = 0; i < buf.length; i += 4) {
    buf[i] = fill[0];
    buf[i + 1] = fill[1];
    buf[i + 2] = fill[2];
    buf[i + 3] = fill[3];
  }
  return buf;
}

function paintRect(
  buf: Uint8ClampedArray,
  width: number,
  x0: number,
  y0: number,
  x1: number,
  y1: number,
  color = [20, 20, 20, 255],
) {
  for (let y = y0; y < y1; y += 1) {
    for (let x = x0; x < x1; x += 1) {
      const idx = (y * width + x) * 4;
      buf[idx] = color[0];
      buf[idx + 1] = color[1];
      buf[idx + 2] = color[2];
      buf[idx + 3] = color[3];
    }
  }
}

function makeAnnotation(overrides: Partial<Annotation['anchor']> = {}, id = 'ann-1'): Annotation {
  return {
    id,
    color: 'yellow',
    note: '',
    createdAt: 1,
    updatedAt: 1,
    anchor: {
      exact: 'target phrase',
      prefix: '',
      suffix: '',
      sourceLine: 2,
      sectionIndex: 1,
      headingId: null,
      headingTitle: null,
      ...overrides,
    },
  };
}

describe('v1.7.0 pdfEnhance helpers', () => {
  it('cycles PDF eye-care color filters in order', () => {
    expect(PDF_FILTER_OPTIONS.map((o) => o.label)).toEqual(['原色', '暖纸', '护眼', '反色']);
    expect(nextPdfColorFilter('original')).toBe('sepia');
    expect(nextPdfColorFilter('sepia')).toBe('eyecare');
    expect(nextPdfColorFilter('eyecare')).toBe('dark');
    expect(nextPdfColorFilter('dark')).toBe('original');
  });

  it('detects wide PDF white margins with breathing padding and enforces guardrails', () => {
    const w = 100;
    const h = 100;

    // Blank white page -> null
    expect(detectCanvasCropBox(makeCanvasBuffer(w, h), w, h)).toBeNull();

    // Already fills nearly entire page -> null
    const full = makeCanvasBuffer(w, h);
    paintRect(full, w, 1, 1, 99, 99);
    expect(detectCanvasCropBox(full, w, h)).toBeNull();

    // Tiny speck -> null
    const speck = makeCanvasBuffer(w, h);
    paintRect(speck, w, 48, 48, 52, 52);
    expect(detectCanvasCropBox(speck, w, h)).toBeNull();

    // Wide margins on all sides -> returns normalized crop box with padding
    const wide = makeCanvasBuffer(w, h);
    paintRect(wide, w, 20, 15, 80, 85);
    const box = detectCanvasCropBox(wide, w, h);
    expect(box).not.toBeNull();
    expect(box!.left).toBeCloseTo(0.175, 2);
    expect(box!.top).toBeCloseTo(0.125, 2);
    expect(box!.right).toBeCloseTo(0.825, 2);
    expect(box!.bottom).toBeCloseTo(0.875, 2);
  });

  it('computes centered crop transform and caps scale at 1.55x', () => {
    expect(computeCropTransform(null)).toEqual({
      scale: 1,
      txPct: 0,
      tyPct: 0,
      active: false,
    });

    const box = { left: 0.2, top: 0.15, right: 0.8, bottom: 0.85 };
    const t = computeCropTransform(box);
    expect(t.active).toBe(true);
    expect(t.scale).toBeCloseTo(1 / 0.7, 4);
    // Top-left mapped coordinate matches bottom-right padding symmetrically
    const mappedLeft = box.left * t.scale + t.txPct / 100;
    const mappedRight = box.right * t.scale + t.txPct / 100;
    expect(mappedLeft).toBeCloseTo(1 - mappedRight, 4);

    // Very narrow content box caps at 1.55
    const capped = computeCropTransform({ left: 0.35, top: 0.35, right: 0.65, bottom: 0.65 });
    expect(capped.scale).toBe(1.55);
  });

  it('resolves PDF annotation page from sourceLine or sectionIndex fallback', () => {
    expect(getPdfAnnotationPage(makeAnnotation({ sourceLine: 7, sectionIndex: 0 }))).toBe(7);
    expect(getPdfAnnotationPage(makeAnnotation({ sourceLine: 0, sectionIndex: 4 }))).toBe(5);
    expect(getPdfAnnotationPage(makeAnnotation({ sourceLine: 0, sectionIndex: null }))).toBe(1);
  });

  it('relocates reflow excerpts that span a PDF.js line break', () => {
    const layer = document.createElement('div');
    layer.innerHTML = '<span>A physical</span><br><span>line break.</span>';
    const hit = findPdfAnnotationRange(layer, makeAnnotation({ exact: 'physical line' }));
    expect(hit?.toString()).toBe('physicalline');
  });

  it('finds annotation ranges with multi-span whitespace collapse and prefix/suffix disambiguation', () => {
    const container = document.createElement('div');
    const s1 = document.createElement('span');
    s1.textContent = 'First context ';
    const s2 = document.createElement('span');
    s2.textContent = 'alpha  \n beta';
    const s3 = document.createElement('span');
    s3.textContent = ' after first. Second context ';
    const s4 = document.createElement('span');
    s4.textContent = 'alpha beta';
    const s5 = document.createElement('span');
    s5.textContent = ' after second.';
    container.append(s1, s2, s3, s4, s5);

    const exactSecond = findPdfAnnotationRange(
      container,
      makeAnnotation({ exact: 'alpha beta', prefix: 'Second context', suffix: 'after second' }),
    );
    expect(exactSecond?.toString()).toBe('alpha beta');
    expect(exactSecond?.startContainer).toBe(s4.firstChild);

    const collapsed = findPdfAnnotationRange(
      container,
      makeAnnotation({ exact: 'alpha beta', prefix: 'First context', suffix: 'after first' }),
    );
    expect(collapsed).not.toBeNull();
    expect(collapsed?.startContainer).toBe(s2.firstChild);
    expect(collapsed?.toString().replace(/\s+/g, ' ')).toBe('alpha beta');
  });

  it('wires native annotation overlay, auto-crop toggle, and eye-care filter controls in PdfView.svelte', () => {
    const src = readFileSync(
      resolve(process.cwd(), 'src/lib/components/PdfView.svelte'),
      'utf8',
    );
    expect(src).toContain('pdf-annot-layer');
    expect(src).toContain('data-pdf-filter');
    expect(src).toContain('裁白边');
  });
});
