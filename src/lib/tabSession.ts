import type { OpenDocumentTab } from './types';

export const OPEN_TABS_STORAGE_KEY = 'reed:open-tabs';
export const MAX_OPEN_TABS = 16;

interface StorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

function defaultStorage(): StorageLike | null {
  try {
    return typeof window !== 'undefined' ? window.localStorage : null;
  } catch {
    return null;
  }
}

export function samePathCaseInsensitive(a: string | null | undefined, b: string | null | undefined): boolean {
  if (!a || !b) return false;
  return a.replace(/\\/g, '/').toLowerCase() === b.replace(/\\/g, '/').toLowerCase();
}

export function loadInitialOpenTabs(storage: StorageLike | null = defaultStorage()): OpenDocumentTab[] {
  if (!storage) return [];
  try {
    const raw = storage.getItem(OPEN_TABS_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter((t): t is OpenDocumentTab => t && typeof t.path === 'string' && t.path.trim().length > 0)
      .slice(0, MAX_OPEN_TABS);
  } catch {
    return [];
  }
}

export function persistOpenTabs(
  tabs: OpenDocumentTab[],
  storage: StorageLike | null = defaultStorage(),
): void {
  if (!storage) return;
  try {
    storage.setItem(OPEN_TABS_STORAGE_KEY, JSON.stringify(tabs.slice(0, MAX_OPEN_TABS)));
  } catch {
    // Ignore storage quota errors
  }
}

export function upsertOpenTab(
  tabs: OpenDocumentTab[],
  entry: OpenDocumentTab,
  maxTabs = MAX_OPEN_TABS,
): OpenDocumentTab[] | null {
  const existingIdx = tabs.findIndex((t) => samePathCaseInsensitive(t.path, entry.path));
  if (existingIdx >= 0) {
    const prev = tabs[existingIdx];
    if (prev.title === entry.title && prev.fileName === entry.fileName && prev.format === entry.format) {
      return null;
    }
    const next = tabs.slice();
    next[existingIdx] = entry;
    return next;
  }
  return [...tabs, entry].slice(-Math.max(1, maxTabs));
}

export function removeOpenTab(
  tabs: OpenDocumentTab[],
  path: string,
  activePath: string | null | undefined,
): { tabs: OpenDocumentTab[]; nextActivePath: string | null; changed: boolean } {
  const idx = tabs.findIndex((t) => samePathCaseInsensitive(t.path, path));
  if (idx < 0) {
    return { tabs, nextActivePath: null, changed: false };
  }
  const wasActive = samePathCaseInsensitive(activePath, path);
  const next = tabs.filter((_, i) => i !== idx);
  const nextActivePath =
    wasActive && next.length > 0 ? next[Math.min(idx, next.length - 1)].path : null;
  return { tabs: next, nextActivePath, changed: true };
}

export function keepOnlyOpenTab(tabs: OpenDocumentTab[], keepPath: string): OpenDocumentTab[] {
  return tabs.filter((t) => samePathCaseInsensitive(t.path, keepPath));
}
