import { normalizePathKey as normalizeCatalogKey } from './pathKey';
import type { BookCustomMeta, LibraryBookItem, LibraryStatusFilter, RecentEntry } from './types';

export function readingStatus(progress: number): Exclude<LibraryStatusFilter, 'all'> {
  if (!Number.isFinite(progress) || progress <= 0) return 'unread';
  return progress >= 1 ? 'finished' : 'reading';
}

export function progressPercent(value: number | null | undefined): number {
  const progress = value ?? 0;
  switch (readingStatus(progress)) {
    case 'finished': return 100;
    case 'unread': return 0;
    case 'reading': return Math.max(1, Math.min(99, Math.round(progress * 100)));
  }
}

// Prefer a real reading timestamp to a file modification date. A freshly
// copied file may have a newer mtime than the book the reader just closed.
export function selectContinueBook(
  shelf: readonly LibraryBookItem[],
  history: readonly LibraryBookItem[],
): LibraryBookItem | null {
  let best: LibraryBookItem | null = null;
  for (const pool of [shelf, history]) {
    for (const book of pool) {
      if (readingStatus(book.progress) !== 'reading') continue;
      if (!best || (book.lastOpenedAt ?? 0) > (best.lastOpenedAt ?? 0) ||
        (!book.lastOpenedAt && !best.lastOpenedAt && (book.modifiedAt ?? 0) > (best.modifiedAt ?? 0))) {
        best = book;
      }
    }
  }
  return best ?? history.find((book) => readingStatus(book.progress) === 'unread') ?? null;
}

export function buildReadingStatsBookTitles(
  recentFiles: RecentEntry[],
  bookMetadata: Record<string, BookCustomMeta>,
): Record<string, string> {
  const map: Record<string, string> = {};
  for (const r of recentFiles) {
    map[normalizeCatalogKey(r.path)] = r.title || r.fileName;
  }
  for (const [k, meta] of Object.entries(bookMetadata)) {
    if (meta?.title?.trim()) {
      map[normalizeCatalogKey(k)] = meta.title.trim();
    }
  }
  return map;
}
