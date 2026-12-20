import type { Annotation, AnnotationAnchor, HighlightColor, RenderedDocument } from './types';

export const HIGHLIGHT_COLORS: { id: HighlightColor; label: string }[] = [
  { id: 'yellow', label: '暖黄' },
  { id: 'green', label: '苔绿' },
  { id: 'blue', label: '靛蓝' },
  { id: 'pink', label: '绛粉' },
];

const HIGHLIGHT_NAME_PREFIX = 'reed-ann-';
const HIGHLIGHT_ACTIVE_NAME = 'reed-ann-active';
const MAX_EXACT_CHARS = 4000;
const CONTEXT_WINDOW_CHARS = 48;

const SKIP_SELECTOR =
  '.reed-code-header, .reed-copy-btn, .reed-mermaid-toolbar, .reed-mermaid-canvas, .reed-mermaid-zoom-btn, .reed-mermaid-error-banner, .katex-mathml, script, style, noscript, [aria-hidden="true"]';

const BLOCK_BOUNDARY_TAGS = new Set([
  'ADDRESS',
  'ARTICLE',
  'ASIDE',
  'BLOCKQUOTE',
  'DD',
  'DETAILS',
  'DIV',
  'DL',
  'DT',
  'FIGCAPTION',
  'FIGURE',
  'FOOTER',
  'H1',
  'H2',
  'H3',
  'H4',
  'H5',
  'H6',
  'HEADER',
  'HR',
  'LI',
  'MAIN',
  'NAV',
  'OL',
  'P',
  'PRE',
  'SECTION',
  'SUMMARY',
  'TABLE',
  'TBODY',
  'TD',
  'TH',
  'THEAD',
  'TR',
  'UL',
]);

interface HighlightLike {
  clear(): void;
  add(range: Range): void;
  priority?: number;
}

interface HighlightRegistryLike {
  set(name: string, highlight: HighlightLike): void;
  delete(name: string): void;
}

type HighlightConstructor = new (...ranges: Range[]) => HighlightLike;

function getHighlightApi(): {
  registry: HighlightRegistryLike;
  HighlightCtor: HighlightConstructor;
} | null {
  if (typeof globalThis === 'undefined') return null;
  const cssObj = (globalThis as { CSS?: { highlights?: HighlightRegistryLike } }).CSS;
  const ctor = (globalThis as { Highlight?: HighlightConstructor }).Highlight;
  if (!cssObj?.highlights || typeof ctor !== 'function') {
    return null;
  }
  return { registry: cssObj.highlights, HighlightCtor: ctor };
}

export interface TextSegment {
  node: Text;
  start: number;
  end: number;
}

export interface ArticleTextIndex {
  fullText: string;
  segments: TextSegment[];
}

function isSkippedNode(node: Node): boolean {
  const el = node instanceof HTMLElement ? node : node.parentElement;
  if (!el) return true;
  return el.closest(SKIP_SELECTOR) !== null;
}

function nearestBlockAncestor(node: Node, container: HTMLElement): HTMLElement {
  let el = node instanceof HTMLElement ? node : node.parentElement;
  while (el && el !== container) {
    if (BLOCK_BOUNDARY_TAGS.has(el.tagName)) {
      return el;
    }
    el = el.parentElement;
  }
  return container;
}

function findSegmentIndex(segments: TextSegment[], offset: number): number {
  let lo = 0;
  let hi = segments.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const seg = segments[mid];
    if (offset < seg.start) {
      hi = mid - 1;
    } else if (offset >= seg.end) {
      lo = mid + 1;
    } else {
      return mid;
    }
  }
  return -1;
}

export function parseSourcePos(el: Element | null): { startLine: number; endLine: number } | null {
  let cur: Element | null = el;
  while (cur) {
    const raw = cur.getAttribute('data-sourcepos');
    if (raw) {
      const m = /^(\d+):\d+-(\d+):\d+$/.exec(raw.trim());
      if (m) {
        const startLine = Number.parseInt(m[1], 10);
        const endLine = Number.parseInt(m[2], 10);
        if (Number.isFinite(startLine) && Number.isFinite(endLine)) {
          return { startLine, endLine };
        }
      }
    }
    cur = cur.parentElement;
  }
  return null;
}

export function findElementForSourceLine(
  container: HTMLElement,
  targetLine: number,
): HTMLElement | null {
  if (targetLine <= 0) return null;
  const nodes = container.querySelectorAll<HTMLElement>('[data-sourcepos]');
  let bestCovering: HTMLElement | null = null;
  let bestCoveringSpan = Number.POSITIVE_INFINITY;
  let bestNearest: HTMLElement | null = null;
  let bestDistance = Number.POSITIVE_INFINITY;

  for (const el of nodes) {
    const pos = parseSourcePos(el);
    if (!pos) continue;
    if (targetLine >= pos.startLine && targetLine <= pos.endLine) {
      const span = pos.endLine - pos.startLine;
      if (span <= bestCoveringSpan) {
        bestCoveringSpan = span;
        bestCovering = el;
      }
    }
    const dist = Math.abs(pos.startLine - targetLine);
    if (dist < bestDistance) {
      bestDistance = dist;
      bestNearest = el;
    }
  }

  return bestCovering ?? bestNearest;
}

export function buildArticleTextIndex(container: HTMLElement): ArticleTextIndex {
  const segments: TextSegment[] = [];
  let fullText = '';
  let prevBlock: HTMLElement | null = null;

  const walker = document.createTreeWalker(container, NodeFilter.SHOW_TEXT, {
    acceptNode(node) {
      const text = node as Text;
      if (!text.nodeValue || text.nodeValue.length === 0) {
        return NodeFilter.FILTER_REJECT;
      }
      if (isSkippedNode(text)) {
        return NodeFilter.FILTER_REJECT;
      }
      return NodeFilter.FILTER_ACCEPT;
    },
  });

  let current = walker.nextNode();
  while (current) {
    const textNode = current as Text;
    const raw = textNode.nodeValue ?? '';
    const block = nearestBlockAncestor(textNode, container);
    if (prevBlock !== null && block !== prevBlock) {
      fullText += '\n';
    }
    prevBlock = block;
    const start = fullText.length;
    fullText += raw;
    segments.push({ node: textNode, start, end: start + raw.length });
    current = walker.nextNode();
  }

  return { fullText, segments };
}

function boundaryPointToOffset(
  segments: TextSegment[],
  node: Node,
  offset: number,
  isEnd: boolean,
): number | null {
  if (node.nodeType === Node.TEXT_NODE) {
    const found = segments.find((seg) => seg.node === node);
    if (found) {
      return found.start + Math.max(0, Math.min(offset, found.end - found.start));
    }
  }

  const probe = document.createRange();
  if (isEnd) {
    for (let i = segments.length - 1; i >= 0; i -= 1) {
      const seg = segments[i];
      try {
        probe.setStart(seg.node, 0);
        probe.setEnd(node, offset);
        if (!probe.collapsed) {
          const cmpEnd = probe.comparePoint(seg.node, seg.end - seg.start);
          if (cmpEnd <= 0) {
            return seg.end;
          }
          // Find exact offset within segment when boundary sits inside element wrapping this text.
          let len = seg.node.nodeValue?.length ?? 0;
          probe.setStart(seg.node, 0);
          const textLen = probe.toString().length;
          return seg.start + Math.min(len, textLen);
        }
      } catch {
        continue;
      }
    }
    return null;
  }

  for (let i = 0; i < segments.length; i += 1) {
    const seg = segments[i];
    try {
      const cmp = document.createRange();
      cmp.setStart(node, offset);
      cmp.setEnd(seg.node, seg.node.nodeValue?.length ?? 0);
      if (!cmp.collapsed) {
        return seg.start;
      }
    } catch {
      continue;
    }
  }
  return null;
}

function findNearestHeading(
  container: HTMLElement,
  anchorEl: Element | null,
  doc: RenderedDocument,
): { headingId: string | null; headingTitle: string | null } {
  const sectionToc = doc.section
    ? doc.toc.filter((item) => item.sectionIndex === doc.section?.index)
    : doc.toc;
  if (sectionToc.length === 0 || !anchorEl) {
    return { headingId: null, headingTitle: null };
  }

  let bestId: string | null = null;
  let bestTitle: string | null = null;
  for (const item of sectionToc) {
    const escaped =
      typeof CSS !== 'undefined' && typeof CSS.escape === 'function'
        ? CSS.escape(item.id)
        : item.id.replace(/\\/g, '\\\\').replace(/"/g, '\\"');
    const rawEl = container.querySelector(`[id="${escaped}"]`);
    if (!rawEl) continue;
    const headingEl = rawEl.closest('h1, h2, h3, h4, h5, h6') ?? rawEl;
    const pos = headingEl.compareDocumentPosition(anchorEl);
    if (pos & Node.DOCUMENT_POSITION_FOLLOWING || headingEl === anchorEl) {
      bestId = item.id;
      bestTitle = item.title;
    } else if (pos & Node.DOCUMENT_POSITION_PRECEDING) {
      break;
    }
  }
  return { headingId: bestId, headingTitle: bestTitle };
}

export function extractSelectionAnchor(
  container: HTMLElement,
  selection: Selection,
  doc: RenderedDocument,
): AnnotationAnchor | null {
  if (selection.rangeCount === 0 || selection.isCollapsed) return null;
  const range = selection.getRangeAt(0);
  if (range.collapsed) return null;
  if (!container.contains(range.commonAncestorContainer)) return null;

  const commonEl =
    range.commonAncestorContainer instanceof Element
      ? range.commonAncestorContainer
      : range.commonAncestorContainer.parentElement;
  if (commonEl?.closest(SKIP_SELECTOR)) {
    return null;
  }

  const index = buildArticleTextIndex(container);
  if (index.segments.length === 0) return null;

  let selStart = boundaryPointToOffset(index.segments, range.startContainer, range.startOffset, false);
  let selEnd = boundaryPointToOffset(index.segments, range.endContainer, range.endOffset, true);
  if (selStart === null || selEnd === null || selEnd <= selStart) {
    return null;
  }

  // Trim leading/trailing whitespace from anchored quote.
  const exactRaw = index.fullText.slice(selStart, selEnd);
  const leadingWs = exactRaw.length - exactRaw.trimStart().length;
  const trailingWs = exactRaw.length - exactRaw.trimEnd().length;
  selStart += leadingWs;
  selEnd -= trailingWs;
  if (selEnd <= selStart) return null;

  // Align suffix start to actual truncated exact end when selection exceeds MAX_EXACT_CHARS.
  let effectiveEnd = Math.min(selEnd, selStart + MAX_EXACT_CHARS);
  const boundedSlice = index.fullText.slice(selStart, effectiveEnd);
  const boundedTrimEnd = boundedSlice.trimEnd();
  if (!boundedTrimEnd) return null;
  effectiveEnd = selStart + boundedTrimEnd.length;

  const exact = boundedTrimEnd;
  const prefix = index.fullText.slice(Math.max(0, selStart - CONTEXT_WINDOW_CHARS), selStart);
  const suffix = index.fullText.slice(
    effectiveEnd,
    Math.min(index.fullText.length, effectiveEnd + CONTEXT_WINDOW_CHARS),
  );

  const startSegIdx = findSegmentIndex(index.segments, selStart);
  const resolvedStartEl =
    startSegIdx !== -1
      ? index.segments[startSegIdx].node.parentElement
      : range.startContainer instanceof Element
        ? range.startContainer
        : range.startContainer.parentElement;

  const sourcePos = parseSourcePos(resolvedStartEl);
  const heading = findNearestHeading(container, resolvedStartEl, doc);

  return {
    exact,
    prefix,
    suffix,
    sourceLine: sourcePos?.startLine ?? 0,
    sectionIndex: doc.section?.index ?? null,
    headingId: heading.headingId,
    headingTitle: heading.headingTitle,
  };
}

function commonSuffixLength(a: string, b: string): number {
  let len = 0;
  const maxLen = Math.min(a.length, b.length, 100);
  while (len < maxLen && a[a.length - 1 - len] === b[b.length - 1 - len]) {
    len += 1;
  }
  return len;
}

function commonPrefixLength(a: string, b: string): number {
  let len = 0;
  const maxLen = Math.min(a.length, b.length, 100);
  while (len < maxLen && a[len] === b[len]) {
    len += 1;
  }
  return len;
}

function buildRangeFromOffsets(
  segments: TextSegment[],
  start: number,
  end: number,
): Range | null {
  if (end <= start) return null;
  const startSegIdx = findSegmentIndex(segments, start);
  const endSegIdx = findSegmentIndex(segments, end - 1);
  if (startSegIdx === -1 || endSegIdx === -1) return null;
  const startSeg = segments[startSegIdx];
  const endSeg = segments[endSegIdx];
  try {
    const range = document.createRange();
    range.setStart(startSeg.node, start - startSeg.start);
    range.setEnd(endSeg.node, end - endSeg.start);
    return range;
  } catch {
    return null;
  }
}

function findWhitespaceCollapsedMatches(
  haystack: string,
  needle: string,
): { start: number; end: number }[] {
  const normNeedle = needle.replace(/\s+/g, ' ').trim();
  if (!normNeedle) return [];

  let normHay = '';
  const origIndices: number[] = [];
  let inWs = false;
  for (let i = 0; i < haystack.length; i += 1) {
    const ch = haystack[i];
    if (/\s/.test(ch)) {
      if (!inWs && normHay.length > 0) {
        normHay += ' ';
        origIndices.push(i);
        inWs = true;
      }
    } else {
      normHay += ch;
      origIndices.push(i);
      inWs = false;
    }
  }

  const matches: { start: number; end: number }[] = [];
  let from = 0;
  while (matches.length < 10_000) {
    const idx = normHay.indexOf(normNeedle, from);
    if (idx === -1) break;
    const origStart = origIndices[idx];
    const lastNormIdx = idx + normNeedle.length - 1;
    const origEnd = origIndices[lastNormIdx] + 1;
    matches.push({ start: origStart, end: origEnd });
    from = idx + 1;
  }
  return matches;
}

export function resolveAnnotationRange(
  index: ArticleTextIndex,
  annotation: Annotation,
  currentSectionIndex: number | null,
): Range | null {
  const { anchor } = annotation;
  if (
    anchor.sectionIndex != null &&
    currentSectionIndex != null &&
    anchor.sectionIndex !== currentSectionIndex
  ) {
    return null;
  }

  const exact = anchor.exact;
  if (!exact) return null;

  const candidates: { start: number; end: number }[] = [];
  let from = 0;
  while (candidates.length < 10_000) {
    const idx = index.fullText.indexOf(exact, from);
    if (idx === -1) break;
    candidates.push({ start: idx, end: idx + exact.length });
    from = idx + 1;
  }

  const finalCandidates =
    candidates.length > 0 ? candidates : findWhitespaceCollapsedMatches(index.fullText, exact);
  if (finalCandidates.length === 0) return null;

  if (finalCandidates.length === 1) {
    return buildRangeFromOffsets(index.segments, finalCandidates[0].start, finalCandidates[0].end);
  }

  let best = finalCandidates[0];
  let bestScore = -1;
  for (const cand of finalCandidates) {
    let score = 0;
    if (anchor.prefix) {
      const ctxBefore = index.fullText.slice(Math.max(0, cand.start - 128), cand.start);
      score += commonSuffixLength(ctxBefore, anchor.prefix);
    }
    if (anchor.suffix) {
      const ctxAfter = index.fullText.slice(
        cand.end,
        Math.min(index.fullText.length, cand.end + 128),
      );
      score += commonPrefixLength(ctxAfter, anchor.suffix);
    }
    if (anchor.sourceLine > 0) {
      const segIdx = findSegmentIndex(index.segments, cand.start);
      if (segIdx !== -1) {
        const el = index.segments[segIdx].node.parentElement;
        const pos = parseSourcePos(el);
        if (pos) {
          const dist = Math.abs(pos.startLine - anchor.sourceLine);
          if (dist === 0) score += 40;
          else if (dist <= 5) score += 20;
          else if (dist <= 20) score += 10;
        }
      }
    }
    if (score > bestScore) {
      bestScore = score;
      best = cand;
    }
  }

  return buildRangeFromOffsets(index.segments, best.start, best.end);
}

export function clearAnnotationHighlights(): void {
  const api = getHighlightApi();
  if (!api) return;
  for (const color of HIGHLIGHT_COLORS) {
    api.registry.delete(`${HIGHLIGHT_NAME_PREFIX}${color.id}`);
  }
  api.registry.delete(HIGHLIGHT_ACTIVE_NAME);
}

export function applyAnnotationHighlights(
  container: HTMLElement,
  annotations: Annotation[],
  currentSectionIndex: number | null,
  activeAnnotationId: string | null,
): { rangeMap: Map<string, Range>; orphanedIds: Set<string> } {
  clearAnnotationHighlights();
  const rangeMap = new Map<string, Range>();
  const orphanedIds = new Set<string>();

  if (annotations.length === 0) {
    return { rangeMap, orphanedIds };
  }

  const index = buildArticleTextIndex(container);
  const byColor: Record<HighlightColor, Range[]> = {
    yellow: [],
    green: [],
    blue: [],
    pink: [],
  };
  let activeRange: Range | null = null;

  for (const ann of annotations) {
    if (
      ann.anchor.sectionIndex != null &&
      currentSectionIndex != null &&
      ann.anchor.sectionIndex !== currentSectionIndex
    ) {
      continue;
    }
    const range = resolveAnnotationRange(index, ann, currentSectionIndex);
    if (!range) {
      orphanedIds.add(ann.id);
      continue;
    }
    rangeMap.set(ann.id, range);
    byColor[ann.color].push(range);
    if (activeAnnotationId && ann.id === activeAnnotationId) {
      activeRange = range;
    }
  }

  const api = getHighlightApi();
  if (api) {
    for (const color of HIGHLIGHT_COLORS) {
      const ranges = byColor[color.id];
      if (ranges.length > 0) {
        const hl = new api.HighlightCtor(...ranges);
        hl.priority = 1;
        api.registry.set(`${HIGHLIGHT_NAME_PREFIX}${color.id}`, hl);
      }
    }
    if (activeRange) {
      const activeHl = new api.HighlightCtor(activeRange);
      activeHl.priority = 2;
      api.registry.set(HIGHLIGHT_ACTIVE_NAME, activeHl);
    }
  }

  return { rangeMap, orphanedIds };
}

export function hitTestAnnotationAtPoint(
  rangeMap: Map<string, Range>,
  clientX: number,
  clientY: number,
): { id: string; rect: DOMRect } | null {
  let bestId: string | null = null;
  let bestRect: DOMRect | null = null;
  let bestArea = Number.POSITIVE_INFINITY;
  const pad = 2;

  for (const [id, range] of rangeMap.entries()) {
    let rects: DOMRectList;
    try {
      rects = range.getClientRects();
    } catch {
      continue;
    }
    for (let i = 0; i < rects.length; i += 1) {
      const r = rects[i];
      if (r.width <= 0 || r.height <= 0) continue;
      if (
        clientX >= r.left - pad &&
        clientX <= r.right + pad &&
        clientY >= r.top - pad &&
        clientY <= r.bottom + pad
      ) {
        const area = r.width * r.height;
        if (area < bestArea) {
          bestArea = area;
          bestId = id;
          bestRect = r;
        }
      }
    }
  }

  if (bestId && bestRect) {
    return { id: bestId, rect: bestRect };
  }
  return null;
}
