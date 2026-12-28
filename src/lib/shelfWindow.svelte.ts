import { tick, untrack } from 'svelte';
import {
  getCachedCover, getCoverCacheEpoch, normalizeCoverKey, releaseCoverRequests, scheduleCoverFetch,
} from './bookCovers';
import type { LibraryBookItem, LibraryViewMode } from './types';

const FULL_LIST_LIMIT = 48;
const BUFFER_ROWS = 2;
const MAX_SAVED_VIEWS = 12;

type ShelfPosition = { top: number; path?: string; rowOffset?: number };
export type ShelfScrollPositions = Map<string, ShelfPosition>;

// The parent keeps its full filtered array for selection, counts and sorting.
// Only the rows intersecting the viewport and a small buffer mount book cards.
export function createShelfWindow<T extends LibraryBookItem>(
  getBooks: () => T[],
  getMode: () => LibraryViewMode,
  getFilters: () => unknown[],
  getPositions: () => ShelfScrollPositions,
) {
  const elements = $state<{ viewport?: HTMLElement; container?: HTMLElement }>({});
  const all = $derived(getBooks());
  let start = $state(0);
  let end = $state(FULL_LIST_LIMIT);
  let before = $state(0);
  let after = $state(0);
  const books = $derived(all.length <= FULL_LIST_LIMIT ? all : all.slice(start, end));

  $effect(() => {
    if (!elements.viewport) return;
    const viewport = elements.viewport;
    const mode = getMode();
    const key = JSON.stringify([mode, ...getFilters()]);
    const items = all;
    const count = items.length;
    const positions = getPositions();
    const saved = positions.get(key);
    function savePosition(position: ShelfPosition) {
      positions.delete(key);
      positions.set(key, position);
      if (positions.size > MAX_SAVED_VIEWS) positions.delete(positions.keys().next().value!);
    }
    if (!elements.container || count <= FULL_LIST_LIMIT) {
      start = before = after = 0;
      end = FULL_LIST_LIMIT;
      viewport.scrollTop = saved?.top ?? 0;
      const save = () => savePosition({ top: viewport.scrollTop });
      viewport.addEventListener('scroll', save, { passive: true });
      return () => viewport.removeEventListener('scroll', save);
    }

    const container = elements.container;
    let disposed = false;
    let columns = 1;
    let gap = 0;
    let width = 0;
    let estimate = 0;
    let origin = 0;
    let anchor = saved?.path ? items.findIndex((item) => item.path === saved.path) : -1;
    let offsets: number[] = [];
    const heights = new Map<number, number>();
    const rows = () => Math.ceil(count / columns);

    function rowAt(pixel: number) {
      let low = 0;
      let high = rows();
      while (low + 1 < high) {
        const mid = Math.floor((low + high) / 2);
        if (offsets[mid] <= pixel) low = mid;
        else high = mid;
      }
      return low;
    }

    function remember(top: number) {
      if (top <= origin) {
        anchor = -1;
        savePosition({ top });
        return;
      }
      const row = rowAt(top - origin);
      // Preserve the same book even if a resize moves it to a different
      // column within the first visible row.
      if (Math.floor(anchor / columns) !== row) anchor = row * columns;
      savePosition({ top, path: items[anchor].path, rowOffset: top - origin - offsets[row] });
    }

    function focusBook(index: number) {
      const card = container.children[index - start] as HTMLElement | undefined;
      const primary = card?.matches('[role="button"]') ? card : card?.querySelector<HTMLElement>('[role="button"]');
      primary?.focus({ preventScroll: true });
    }

    function atBottom() {
      return viewport.clientHeight > 0 &&
        viewport.scrollTop + viewport.clientHeight >= viewport.scrollHeight - 1;
    }

    function renderAt(scrollTop: number, seek = false, focusIndex?: number) {
      const y = scrollTop - origin;
      const first = rowAt(y);
      const last = rowAt(y + (viewport.clientHeight || 800));
      const lo = Math.max(0, first - BUFFER_ROWS);
      const hi = Math.min(rows(), last + BUFFER_ROWS + 1);
      const nextStart = lo * columns;
      const nextEnd = Math.min(count, hi * columns);
      before = offsets[lo];
      after = offsets[rows()] - offsets[hi];
      const changed = start !== nextStart || end !== nextEnd;
      if (!changed && !seek) return;
      const focused = document.activeElement;
      const hadFocus = !!focused && container.contains(focused);
      const pinBottom = !seek && end < count && nextEnd === count && atBottom();
      start = nextStart;
      end = nextEnd;
      void tick().then(() => {
        if (disposed || start !== nextStart || end !== nextEnd) return;
        // Apply a jump after padding and rows have mounted, before measuring
        // again. Otherwise the old scrollTop can undo the jump in this tick.
        if (seek) {
          viewport.scrollTop = scrollTop;
          remember(viewport.scrollTop);
        }
        // The desktop import button may occupy a new row at the end.
        if (pinBottom) {
          viewport.scrollTop = viewport.scrollHeight;
          remember(viewport.scrollTop);
        }
        if (focusIndex !== undefined) {
          focusBook(focusIndex);
        } else if (hadFocus && !focused?.isConnected && document.activeElement === document.body) {
          focusBook(first * columns);
        }
        if (changed) measure();
      });
    }

    // Use the actual CSS tracks, card heights and header offset. A list row
    // with tags or a description can be taller than an ordinary book.
    function measure(restore?: ShelfPosition) {
      if (disposed) return;
      const style = getComputedStyle(container);
      const tracks = style.gridTemplateColumns?.match(/[\d.]+px/g);
      const cols = mode === 'list' ? 1 : tracks?.length || 3;
      const rowGap = parseFloat(style.rowGap) || 0;
      const y = restore?.top ?? viewport.scrollTop;
      const top = viewport.getBoundingClientRect().top;
      const offset = container.clientHeight ? container.getBoundingClientRect().top - top + viewport.scrollTop : 0;
      const oldRow = offsets.length ? rowAt(y - origin) : 0;
      const oldTop = offsets[oldRow] ?? 0;
      const oldIndex = Math.floor(anchor / columns) === oldRow ? anchor : oldRow * columns;
      const resize = columns !== cols || gap !== rowGap || width !== container.clientWidth;
      if (resize) {
        heights.clear();
        columns = cols;
        gap = rowGap;
        width = container.clientWidth;
        estimate = 0;
      }
      origin = offset;
      let changed = resize || !offsets.length;
      const children = container.children;
      const mounted = Math.min(children.length, count - start, end - start);
      if (start % columns === 0) {
        for (let i = 0; i < mounted; i += columns) {
          let height = 0;
          for (let j = i; j < Math.min(i + columns, mounted); j++) {
            height = Math.max(height, children[j].getBoundingClientRect().height);
          }
          const row = (start + i) / columns;
          if (height && heights.get(row) !== height) {
            heights.set(row, height);
            estimate ||= height;
            changed = true;
          }
        }
      }
      if (changed) {
        const fallback = estimate || (mode === 'grid' ? 260 : 80);
        offsets = [0];
        for (let row = 0; row < rows(); row++) {
          offsets.push(offsets[row] + (heights.get(row) ?? fallback) + gap);
        }
      }
      // Retain the first visible book when a preceding row's actual height
      // replaces an estimate, or when a resize changes the column count.
      let target = y;
      if (restore && anchor >= 0) {
        const row = Math.floor(anchor / columns);
        const intraRow = Math.min(restore.rowOffset ?? 0, offsets[row + 1] - offsets[row] - 1);
        target = origin + offsets[row] + intraRow;
      } else if (!restore && oldIndex && (resize || !atBottom())) {
        const row = Math.floor(oldIndex / columns);
        const height = offsets[row + 1] - offsets[row];
        const intraRow = Math.min(y - origin - oldTop, height - 1);
        target = origin + offsets[row] + intraRow;
      }
      renderAt(target, restore !== undefined || target !== y);
    }

    function onScroll() {
      remember(viewport.scrollTop);
      renderAt(viewport.scrollTop);
    }
    function onKeyDown(event: KeyboardEvent) {
      if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
      if (event.key !== 'Home' && event.key !== 'End') return;
      event.preventDefault();
      const index = event.key === 'Home' ? 0 : count - 1;
      const target = index === 0 ? 0 : origin + offsets[rows()] - viewport.clientHeight;
      renderAt(Math.max(0, target), true, index);
    }

    untrack(() => measure(saved ?? { top: 0 }));
    const observer = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(() => measure()) : null;
    observer?.observe(viewport);
    observer?.observe(container);
    viewport.addEventListener('scroll', onScroll, { passive: true });
    container.addEventListener('keydown', onKeyDown);
    return () => {
      disposed = true;
      observer?.disconnect();
      viewport.removeEventListener('scroll', onScroll);
      container.removeEventListener('keydown', onKeyDown);
    };
  });

  return {
    elements,
    get books() { return books; },
    get before() { return before; },
    get after() { return after; },
    get atEnd() { return end >= all.length; },
  };
}

const coverFormats = new Set(['epub', 'mobi', 'cbz', 'docx', 'pptx']);

export function useBookCovers(getBooks: () => LibraryBookItem[]) {
  let value = $state.raw<Record<string, string | null>>({});
  $effect(() => {
    const epoch = getCoverCacheEpoch();
    let cancelled = false;
    const stale = () => cancelled || epoch !== getCoverCacheEpoch();
    const current = untrack(() => value);
    const next: Record<string, string | null> = {};
    const seen = new Set<string>();
    for (const book of getBooks()) {
      if (!book.format || !coverFormats.has(book.format)) continue;
      const key = normalizeCoverKey(book.path, book.modifiedAt);
      if (seen.has(key)) continue;
      seen.add(key);
      const cached = getCachedCover(key);
      if (cached !== undefined) next[key] = cached;
      else if (current[key] !== undefined) next[key] = current[key];
      else {
        void scheduleCoverFetch(key, book.path, stale)
          .then((url) => {
            if (!stale()) value = { ...value, [key]: url };
          })
          .catch(() => { /* Retry transient IPC failures on the next visit. */ });
      }
    }
    value = next;
    return () => {
      cancelled = true;
      releaseCoverRequests(stale);
    };
  });
  return { get value() { return value; } };
}
