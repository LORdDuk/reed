import type { BookCustomMeta, RecentEntry } from './types';

function normalizeCatalogKey(path: string): string {
  return path.replace(/\\/g, '/').toLowerCase();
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
