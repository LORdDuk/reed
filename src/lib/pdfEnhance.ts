import { collectTextRanges } from './findInDocument';
import type { Annotation } from './types';

export type PdfColorFilter = 'original' | 'sepia' | 'eyecare' | 'dark';

export interface PdfFilterOption {
  id: PdfColorFilter;
  label: string;
  title: string;
}

export const PDF_FILTER_OPTIONS: PdfFilterOption[] = [
  { id: 'original', label: '原色', title: '原始页面色彩' },
  { id: 'sepia', label: '暖纸', title: '暖纸阅读滤镜' },
  { id: 'eyecare', label: '护眼', title: '淡绿护眼滤镜' },
  { id: 'dark', label: '反色', title: '柔和反色（夜间护眼）' },
];

export function nextPdfColorFilter(current: PdfColorFilter): PdfColorFilter {
  const idx = PDF_FILTER_OPTIONS.findIndex((opt) => opt.id === current);
  if (idx < 0) return 'sepia';
  return PDF_FILTER_OPTIONS[(idx + 1) % PDF_FILTER_OPTIONS.length].id;
}

export interface PdfCropBox {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface DetectCropOptions {
  whiteThreshold?: number;
  padRatio?: number;
  minSavedMargin?: number;
}

export function detectCanvasCropBox(
  data: Uint8ClampedArray,
  width: number,
  height: number,
  options: DetectCropOptions = {},
): PdfCropBox | null {
  if (!width || !height || data.length < width * height * 4) return null;

  const whiteThreshold = options.whiteThreshold ?? 244;
  const padRatio = options.padRatio ?? 0.025;
  const minSavedMargin = options.minSavedMargin ?? 0.06;
  const stride = Math.max(1, Math.floor(Math.min(width, height) / 180));

  let minX = width;
  let minY = height;
  let maxX = -1;
  let maxY = -1;

  for (let y = 0; y < height; y += stride) {
    const rowOffset = y * width * 4;
    for (let x = 0; x < width; x += stride) {
      const idx = rowOffset + x * 4;
      const a = data[idx + 3];
      if (a < 16) continue;
      const r = data[idx];
      const g = data[idx + 1];
      const b = data[idx + 2];
      if (r < whiteThreshold || g < whiteThreshold || b < whiteThreshold) {
        if (x < minX) minX = x;
        if (x > maxX) maxX = x;
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
      }
    }
  }

  if (maxX <= minX || maxY <= minY) return null;

  const left = Math.max(0, minX / width - padRatio);
  const top = Math.max(0, minY / height - padRatio);
  const right = Math.min(1, (maxX + stride) / width + padRatio);
  const bottom = Math.min(1, (maxY + stride) / height + padRatio);

  const contentW = right - left;
  const contentH = bottom - top;

  if (contentW < 0.1 || contentH < 0.08) return null;
  if (1 - contentW < minSavedMargin && 1 - contentH < minSavedMargin) return null;

  return { left, top, right, bottom };
}

export interface CropTransform {
  scale: number;
  txPct: number;
  tyPct: number;
  active: boolean;
}

export function computeCropTransform(box: PdfCropBox | null): CropTransform {
  if (!box) {
    return { scale: 1, txPct: 0, tyPct: 0, active: false };
  }
  const contentW = Math.max(0.05, box.right - box.left);
  const contentH = Math.max(0.05, box.bottom - box.top);
  const scale = Math.min(1 / contentW, 1 / contentH, 1.55);
  const txPct = ((1 - contentW * scale) / 2 - box.left * scale) * 100;
  const tyPct = ((1 - contentH * scale) / 2 - box.top * scale) * 100;
  return { scale, txPct, tyPct, active: true };
}

export function getPdfAnnotationPage(ann: Annotation): number {
  const raw =
    ann.anchor.sourceLine > 0 ? ann.anchor.sourceLine : (ann.anchor.sectionIndex ?? 0) + 1;
  return Math.max(1, Math.floor(raw));
}

function escapeRegExp(str: string): string {
  return str.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function collectWhitespaceNormalizedRanges(container: HTMLElement, needle: string): Range[] {
  const trimmed = needle.trim();
  if (!trimmed || !/\s/.test(trimmed)) return [];

  const textNodes: Text[] = [];
  const starts: number[] = [];
  let combined = '';

  // PDF.js separates physical lines with <br>. A reflowed excerpt uses a space there.
  const walker = container.ownerDocument.createTreeWalker(container, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
  let node: Node | null;
  while ((node = walker.nextNode())) {
    if (node.nodeType === Node.ELEMENT_NODE) {
      if (node.nodeName === 'BR') combined += ' ';
      continue;
    }
    const textNode = node as Text;
    const len = textNode.nodeValue?.length ?? 0;
    if (len === 0) continue;
    textNodes.push(textNode);
    starts.push(combined.length);
    combined += textNode.nodeValue ?? '';
  }

  if (!combined) return [];

  const pattern = trimmed
    .split(/\s+/)
    .map((part) => escapeRegExp(part))
    .join('\\s+');
  const re = new RegExp(pattern, 'gi');
  const ranges: Range[] = [];

  const locate = (offset: number, isEnd = false): { node: Text; offset: number } | null => {
    for (let i = 0; i < textNodes.length; i += 1) {
      const start = starts[i];
      const end = start + (textNodes[i].nodeValue?.length ?? 0);
      const hit = isEnd ? offset >= start && offset <= end : offset >= start && offset < end;
      if (hit) {
        return { node: textNodes[i], offset: offset - start };
      }
    }
    return null;
  };

  let match: RegExpExecArray | null;
  while ((match = re.exec(combined)) !== null) {
    if (match[0].length === 0) {
      re.lastIndex += 1;
      continue;
    }
    const startPos = locate(match.index, false);
    const endPos = locate(match.index + match[0].length, true);
    if (!startPos || !endPos) continue;
    const range = container.ownerDocument.createRange();
    range.setStart(startPos.node, startPos.offset);
    range.setEnd(endPos.node, endPos.offset);
    ranges.push(range);
    if (ranges.length >= 32) break;
  }

  return ranges;
}

function scoreRangeContext(
  container: HTMLElement,
  range: Range,
  prefix: string,
  suffix: string,
): number {
  let score = 0;
  const fullText = (container.textContent ?? '').replace(/\s+/g, ' ');
  const prefixNorm = prefix.trim().replace(/\s+/g, ' ').toLowerCase();
  const suffixNorm = suffix.trim().replace(/\s+/g, ' ').toLowerCase();
  if (!prefixNorm && !suffixNorm) return 0;

  try {
    const preRange = container.ownerDocument.createRange();
    preRange.setStart(container, 0);
    preRange.setEnd(range.startContainer, range.startOffset);
    const before = preRange.toString().replace(/\s+/g, ' ').trimEnd().toLowerCase();
    if (prefixNorm) {
      const tail = prefixNorm.slice(-Math.min(prefixNorm.length, 24));
      if (before.endsWith(tail)) score += 100 + tail.length;
      else if (before.slice(-64).includes(tail)) score += 40;
    }

    const postRange = container.ownerDocument.createRange();
    postRange.setStart(range.endContainer, range.endOffset);
    postRange.setEnd(container, container.childNodes.length);
    const after = postRange.toString().replace(/\s+/g, ' ').trimStart().toLowerCase();
    if (suffixNorm) {
      const head = suffixNorm.slice(0, Math.min(suffixNorm.length, 24));
      if (after.startsWith(head)) score += 100 + head.length;
      else if (after.slice(0, 64).includes(head)) score += 40;
    }
  } catch {
    // Fall back to coarse document text check
    if (prefixNorm && fullText.toLowerCase().includes(prefixNorm)) score += 1;
    if (suffixNorm && fullText.toLowerCase().includes(suffixNorm)) score += 1;
  }

  return score;
}

export function findPdfAnnotationRange(textEl: HTMLElement, ann: Annotation): Range | null {
  const exact = ann.anchor.exact;
  if (!exact || !exact.trim()) return null;

  let candidates: Range[] = [];
  if (/\s/.test(exact.trim())) {
    candidates = collectWhitespaceNormalizedRanges(textEl, exact);
  }
  if (candidates.length === 0) {
    candidates = collectTextRanges(textEl, exact, false);
  }
  if (candidates.length === 0) return null;
  if (candidates.length === 1) return candidates[0];

  let best = candidates[0];
  let bestScore = scoreRangeContext(textEl, best, ann.anchor.prefix, ann.anchor.suffix);
  for (let i = 1; i < candidates.length; i += 1) {
    const sc = scoreRangeContext(textEl, candidates[i], ann.anchor.prefix, ann.anchor.suffix);
    if (sc > bestScore) {
      bestScore = sc;
      best = candidates[i];
    }
  }
  return best;
}
