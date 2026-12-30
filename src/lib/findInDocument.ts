const HIGHLIGHT_ALL = 'reed-find-all';
const HIGHLIGHT_ACTIVE = 'reed-find-active';
export const MAX_FIND_MATCHES = 2000;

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

export function hasCssHighlights(): boolean {
  return getHighlightApi() !== null;
}

export function clearDocumentFind(): void {
  const api = getHighlightApi();
  if (api) {
    api.registry.delete(HIGHLIGHT_ALL);
    api.registry.delete(HIGHLIGHT_ACTIVE);
  }
}

export function setHighlightRanges(allRanges: Range[], activeRange: Range | null): void {
  const api = getHighlightApi();
  if (api) {
    if (allRanges.length > 0) {
      const allHighlight = new api.HighlightCtor(...allRanges);
      allHighlight.priority = 10;
      api.registry.set(HIGHLIGHT_ALL, allHighlight);
    } else {
      api.registry.delete(HIGHLIGHT_ALL);
    }
    if (activeRange) {
      const activeHighlight = new api.HighlightCtor(activeRange);
      activeHighlight.priority = 20;
      api.registry.set(HIGHLIGHT_ACTIVE, activeHighlight);
    } else {
      api.registry.delete(HIGHLIGHT_ACTIVE);
    }
    return;
  }
  // Fallback when CSS Custom Highlight API is unavailable.
  if (typeof window !== 'undefined' && activeRange) {
    const sel = window.getSelection();
    if (sel) {
      sel.removeAllRanges();
      sel.addRange(activeRange);
    }
  }
}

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

function isSkippedTextNode(node: Text): boolean {
  const parent = node.parentElement;
  if (!parent) return true;
  return parent.closest(SKIP_SELECTOR) !== null;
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

interface TextSegment {
  node: Text;
  start: number;
  end: number;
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

export function collectTextRanges(
  container: HTMLElement,
  query: string,
  caseSensitive: boolean,
  maxMatches = MAX_FIND_MATCHES,
): Range[] {
  if (!query) return [];
  const needle = caseSensitive ? query : query.toLowerCase();
  if (!needle) return [];

  const isPdfTextLayer = container.classList.contains('textLayer');
  const segments: TextSegment[] = [];
  let fullText = '';
  let prevBlock: HTMLElement | null = null;

  const walker = document.createTreeWalker(container, NodeFilter.SHOW_TEXT, {
    acceptNode(node) {
      const text = node as Text;
      if (!text.nodeValue || text.nodeValue.length === 0) {
        return NodeFilter.FILTER_REJECT;
      }
      if (isSkippedTextNode(text)) {
        return NodeFilter.FILTER_REJECT;
      }
      return NodeFilter.FILTER_ACCEPT;
    },
  });

  let currentNode = walker.nextNode();
  while (currentNode) {
    const textNode = currentNode as Text;
    const raw = textNode.nodeValue ?? '';
    if (!isPdfTextLayer) {
      const block = nearestBlockAncestor(textNode, container);
      if (prevBlock !== null && block !== prevBlock) {
        fullText += '\u0000';
      }
      prevBlock = block;
    }
    const start = fullText.length;
    fullText += raw;
    segments.push({ node: textNode, start, end: start + raw.length });
    currentNode = walker.nextNode();
  }

  if (segments.length === 0) return [];

  const isAscii = !/[^\x00-\x7f]/.test(fullText);
  let haystack: string;
  let lowerToOrigStart: number[] | null = null;
  let lowerToOrigEnd: number[] | null = null;

  if (caseSensitive) {
    haystack = fullText;
  } else if (isAscii) {
    haystack = fullText.toLowerCase();
  } else {
    // Map folded UTF-16 indices back to original UTF-16 code-unit spans so
    // length-expanding characters (e.g. İ -> i\u0307) never throw IndexSizeError.
    const parts: string[] = [];
    const starts: number[] = [];
    const ends: number[] = [];
    let i = 0;
    while (i < fullText.length) {
      const cp = fullText.codePointAt(i)!;
      const charLen = cp > 0xffff ? 2 : 1;
      const origCh = fullText.slice(i, i + charLen);
      const lowered = origCh.toLowerCase();
      parts.push(lowered);
      for (let k = 0; k < lowered.length; k += 1) {
        starts.push(i);
        ends.push(i + charLen);
      }
      i += charLen;
    }
    haystack = parts.join('');
    lowerToOrigStart = starts;
    lowerToOrigEnd = ends;
  }

  const ranges: Range[] = [];
  let fromIndex = 0;

  while (ranges.length < maxMatches) {
    const found = haystack.indexOf(needle, fromIndex);
    if (found === -1) break;
    const matchEnd = found + needle.length;
    let origStart = found;
    let origEnd = matchEnd;
    if (lowerToOrigStart && lowerToOrigEnd) {
      const startsInsideExpansion =
        found > 0 && lowerToOrigStart[found] === lowerToOrigStart[found - 1];
      const endsInsideExpansion =
        matchEnd < lowerToOrigEnd.length &&
        lowerToOrigEnd[matchEnd - 1] === lowerToOrigEnd[matchEnd];
      if (startsInsideExpansion || endsInsideExpansion) {
        fromIndex = found + 1;
        continue;
      }
      origStart = lowerToOrigStart[found];
      origEnd = lowerToOrigEnd[matchEnd - 1];
    }
    const startSegIdx = findSegmentIndex(segments, origStart);
    const endSegIdx = findSegmentIndex(segments, origEnd - 1);
    if (startSegIdx !== -1 && endSegIdx !== -1) {
      const startSeg = segments[startSegIdx];
      const endSeg = segments[endSegIdx];
      const range = document.createRange();
      range.setStart(startSeg.node, origStart - startSeg.start);
      range.setEnd(endSeg.node, origEnd - endSeg.start);
      ranges.push(range);
    }
    fromIndex = found + Math.max(1, needle.length);
  }

  return ranges;
}

export function openAncestorDetails(node: Node): boolean {
  let changed = false;
  let el: HTMLElement | null = node instanceof HTMLElement ? node : node.parentElement;
  while (el) {
    if (el.tagName === 'DETAILS' && !(el as HTMLDetailsElement).open) {
      (el as HTMLDetailsElement).open = true;
      changed = true;
    }
    el = el.parentElement;
  }
  return changed;
}

export function scrollRangeIntoCenter(viewport: HTMLElement, range: Range): void {
  openAncestorDetails(range.startContainer);
  const vpRect = viewport.getBoundingClientRect();
  const rect = range.getBoundingClientRect();
  if (rect.width === 0 && rect.height === 0) {
    const el =
      range.startContainer instanceof HTMLElement
        ? range.startContainer
        : range.startContainer.parentElement;
    el?.scrollIntoView({ behavior: 'smooth', block: 'center' });
    return;
  }
  const topOffset = rect.top - vpRect.top;
  const targetScrollTop = viewport.scrollTop + topOffset - viewport.clientHeight * 0.35;
  viewport.scrollTo({
    top: Math.max(0, targetScrollTop),
    behavior: 'smooth',
  });
}

export function wrapMatchIndex(current: number, delta: number, total: number): number {
  if (total <= 0) return -1;
  if (current < 0) return delta >= 0 ? 0 : total - 1;
  return (current + delta + total) % total;
}
