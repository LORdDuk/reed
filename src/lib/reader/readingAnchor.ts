import { sourceText } from '../chineseVariant';
import type { Annotation, AnnotationAnchor, DocumentSectionInfo, ParagraphLocator, ReadingPosition, TocItem } from '../types';

function fraction(value: number) {
  return Number.isFinite(value) ? Math.max(0, Math.min(1, value)) : 0;
}

export function pdfPageTop(top: number, height: number, offset: number | null, maxScroll: number) {
  return Math.min(maxScroll, Math.max(0, top + Math.round(fraction(offset ?? 0) * height)));
}

export function pdfTarget(position: ReadingPosition | null, total: number) {
  const index = position?.sectionIndex;
  const valid = index != null && Number.isInteger(index) && index >= 0 && index < total;
  const ratio = fraction(position?.scrollRatio ?? 0);
  return {
    page: valid ? index + 1 : Math.min(total, 1 + Math.floor(ratio * total)),
    offset: valid ? fraction(position?.pageOffsetRatio ?? 0) : 0,
    missing: index != null && !valid,
    usePage: valid,
  };
}

export function checkpointSection(pos: ReadingPosition, section?: DocumentSectionInfo | null) {
  if (!section) return pos.sectionIndex ?? null;
  const key = pos.locator?.sectionId;
  const ids = section.sectionIds ?? [];
  if (key) {
    const index = ids.indexOf(key);
    if (index >= 0 && index === ids.lastIndexOf(key)) return index;
  }
  const original = pos.sectionIndex;
  if (original != null && original >= 0 && original < section.total) return original;
  if (!pos.locator) return original ?? null;
  return Math.min(section.total - 1, Math.floor(fraction(pos.locator.bookRatio) * section.total));
}

// A missing or repeated ID must never redirect a note by stale ordinal alone.
export function annotationSection(anchor: AnnotationAnchor, section?: DocumentSectionInfo | null) {
  if (!anchor.sectionId) return anchor.sectionIndex ?? null;
  const ids = section?.sectionIds ?? [];
  const index = ids.indexOf(anchor.sectionId);
  return index >= 0 && index === ids.lastIndexOf(anchor.sectionId) ? index : -1;
}

export function mapAnnotations(notes: Annotation[], section?: DocumentSectionInfo | null) {
  return notes.map((note) => {
    if (!note.anchor.sectionId) return note;
    const sectionIndex = annotationSection(note.anchor, section);
    if (sectionIndex === note.anchor.sectionIndex) return note;
    return { ...note, anchor: { ...note.anchor, sectionIndex } };
  });
}

const selector = 'p, h1, h2, h3, h4, h5, h6, pre, li, tr, .reed-log-line, div';
const normalize = (text: string) => text.replace(/\s+/gu, ' ').trim();
const textAt = (blocks: ArrayLike<HTMLElement>, i: number) => blocks[i] ? normalize(sourceText(blocks[i])) : '';

export function paragraphBlocks(article: HTMLElement) {
  return Array.from(article.querySelectorAll<HTMLElement>(selector)).filter((el) =>
    (el.tagName !== 'DIV' || !el.childElementCount) && !el.closest('[aria-hidden="true"], script, style, .epub-book-meta') &&
    !el.parentElement?.closest('li, pre, tr') && el.textContent?.trim(),
  );
}

export interface PageGeometry {
  track: HTMLElement;
  stride: number;
  index: number;
}

// The DOM list includes collapsed text for search and explicit jumps. If a
// zero box breaks document order, build a layout-only projection once.
const layoutIndices = new WeakMap<HTMLElement[], number[]>();
const capturedIndex = new WeakMap<ParagraphLocator, number>();

export function invalidateBlockLayout(blocks?: HTMLElement[]) {
  if (blocks) layoutIndices.delete(blocks);
}

function measurable(rect: DOMRect) {
  return rect.width > 0 && rect.height > 0;
}

function layoutIndex(
  blocks: HTMLElement[], limit: number, edge: 'left' | 'right' | 'top' | 'bottom', previous = false,
) {
  let order = layoutIndices.get(blocks);
  let rebuilt = false;
  let lo = 0;
  let hi = order?.length ?? blocks.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    const rect = blocks[order?.[mid] ?? mid].getBoundingClientRect();
    if (!measurable(rect)) {
      if (rebuilt) return -1;
      rebuilt = true;
      order = [];
      for (let i = 0; i < blocks.length; i++) {
        if (measurable(blocks[i].getBoundingClientRect())) order.push(i);
      }
      // A WebView may not have completed its first layout yet.
      if (!order.length && !blocks.every(el => el.closest('details:not([open]), [hidden]'))) return -1;
      layoutIndices.set(blocks, order);
      lo = 0;
      hi = order.length;
      continue;
    }
    if (rect[edge] <= limit) lo = mid + 1;
    else hi = mid;
  }
  const found = previous ? lo - 1 : lo;
  return order ? order[found] ?? -1 : found < blocks.length ? found : -1;
}

// Build the DOM lookup once, including text fragments used by wikilinks. The
// heading and paragraph lookups share the same collapsed-layout rules.
export function indexHeadings(article: HTMLElement, toc: TocItem[], section?: number) {
  const heading = 'h1, h2, h3, h4, h5, h6';
  const anchors = new Map<string, HTMLElement>();
  const titles = new Map<string, HTMLElement>();
  const key = (text: string) => normalize(text).toLowerCase();
  for (const node of article.querySelectorAll<HTMLElement>('[id], ' + heading)) {
    if (node.id && !anchors.has(node.id)) anchors.set(node.id, node.closest<HTMLElement>(heading) ?? node);
    if (node.matches(heading)) {
      const title = key(node.textContent ?? '');
      if (title && !titles.has(title)) titles.set(title, node);
    }
  }
  function resolve(id: string) {
    return anchors.get(id) ?? titles.get(key(id)) ?? null;
  }
  const blocks: HTMLElement[] = [];
  const ids: string[] = [];
  let first: string | null = null;
  for (const item of toc) {
    if (section != null && item.sectionIndex !== section) continue;
    first ??= item.id;
    const block = resolve(item.id);
    if (!block) continue;
    blocks.push(block);
    ids.push(item.id);
  }
  return {
    resolve,
    invalidate() { invalidateBlockLayout(blocks); },
    at(limit: number, paged: boolean) {
      return ids[layoutIndex(blocks, limit, paged ? 'left' : 'top', true)] ?? first;
    },
  };
}

// This index never crosses the persistence boundary. Only use it for a
// reflow of the same document, where identical paragraphs are unambiguous.
export function reflowParagraph(blocks: HTMLElement[], locator: ParagraphLocator) {
  const index = capturedIndex.get(locator);
  return index == null ? null : blocks[index] ?? null;
}

export function captureLocator(
  blocks: HTMLElement[], viewport: HTMLElement, pages: PageGeometry | null,
  section: DocumentSectionInfo | null | undefined, localRatio: number,
): ParagraphLocator | undefined {
  const frame = pages ? pages.track.getBoundingClientRect() : viewport.getBoundingClientRect();
  const origin = pages ? frame.left + pages.index * pages.stride : frame.top;
  const end = pages ? origin + pages.stride : frame.bottom;
  const index = layoutIndex(blocks, origin + 1, pages ? 'right' : 'bottom');
  let rect: DOMRect | undefined = blocks[index]?.getBoundingClientRect();
  if (rect && end > origin && (pages ? rect.left : rect.top) >= end) rect = undefined;
  const sectionId = section?.sectionIds?.[section.index];
  if (!rect && !sectionId) return undefined;
  const offset = !rect ? 0 : pages
    ? (origin - rect.left) / Math.max(1, rect.width)
    : (origin - rect.top) / Math.max(1, rect.height);
  const locator: ParagraphLocator = {
    sectionId, exact: rect ? Array.from(textAt(blocks, index).slice(0, 256)).slice(0, 128).join('') : '',
    prefix: rect ? Array.from(textAt(blocks, index - 1).slice(-128)).slice(-48).join('') : '',
    suffix: rect ? Array.from(textAt(blocks, index + 1).slice(0, 128)).slice(0, 48).join('') : '',
    offsetRatio: fraction(offset),
    bookRatio: section?.total ? fraction((section.index + localRatio) / section.total) : fraction(localRatio),
  };
  if (rect) capturedIndex.set(locator, index);
  return locator;
}

export function findParagraph(blocks: HTMLElement[], locator: ParagraphLocator) {
  if (!locator.exact) return null;
  // Older clients stored the displayed variant. Prefer canonical source text,
  // and only try displayed text if no source paragraph matched at all.
  const source = matchParagraph(blocks, locator, textAt);
  if (source !== undefined) return source;
  return matchParagraph(blocks, locator, (items, i) => normalize(items[i]?.textContent ?? '')) ?? null;
}

function matchParagraph(blocks: HTMLElement[], locator: ParagraphLocator, at: typeof textAt) {
  let best: HTMLElement | undefined;
  let bestScore = -1;
  let tied = false;
  for (let i = 0; i < blocks.length; i++) {
    const text = at(blocks, i);
    if (!text.includes(locator.exact)) continue;
    const score = Number(text === locator.exact) +
      2 * Number(!!locator.prefix && at(blocks, i - 1).endsWith(locator.prefix)) +
      2 * Number(!!locator.suffix && at(blocks, i + 1).startsWith(locator.suffix));
    if (score > bestScore) {
      bestScore = score;
      best = blocks[i];
      tied = false;
    } else if (score === bestScore) tied = true;
  }
  return tied ? null : best;
}

export function paragraphOffset(
  block: HTMLElement, locator: ParagraphLocator, viewport: HTMLElement, pages: PageGeometry | null,
): number {
  const rect = block.getBoundingClientRect();
  const offset = fraction(locator.offsetRatio);
  if (pages) {
    const x = rect.left - pages.track.getBoundingClientRect().left + offset * rect.width;
    return Math.max(0, Math.floor((x + 1) / Math.max(1, pages.stride)));
  }
  return Math.max(0, viewport.scrollTop + rect.top - viewport.getBoundingClientRect().top + offset * rect.height);
}

export function fallbackRatio(pos: ReadingPosition, section?: DocumentSectionInfo | null) {
  if (pos.locator && !section && pos.sectionIndex != null) return fraction(pos.locator.bookRatio);
  if (!pos.locator || !section || pos.sectionIndex === section.index ||
      (pos.locator.sectionId && section.sectionIds?.[section.index] === pos.locator.sectionId)) return fraction(pos.scrollRatio);
  return fraction(pos.locator.bookRatio * section.total - section.index);
}
