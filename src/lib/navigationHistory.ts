import { normalizePathKey } from './pathKey';
import type { ReadingPosition } from './types';

export interface HistoryCheckpoint {
  path: string;
  sectionIndex: number | null;
  headingId: string | null;
  scrollTop: number;
  scrollRatio: number;
  pageOffsetRatio?: number | null;
  locator?: ReadingPosition['locator'];
}

export interface HistorySnapshot {
  backStack: HistoryCheckpoint[];
  forwardStack: HistoryCheckpoint[];
}

const MAX_HISTORY_ENTRIES = 50;
const SCROLL_TOLERANCE_PX = 24;

function isUnderRoot(path: string, rootPath: string): boolean {
  const p = normalizePathKey(path);
  const r = normalizePathKey(rootPath);
  if (!r) return false;
  return p === r || p.startsWith(r.endsWith('/') ? r : r + '/');
}

function isSameCheckpoint(a: HistoryCheckpoint, b: HistoryCheckpoint): boolean {
  return (
    normalizePathKey(a.path) === normalizePathKey(b.path) &&
    (a.sectionIndex ?? null) === (b.sectionIndex ?? null) &&
    (a.headingId ?? null) === (b.headingId ?? null) &&
    Math.abs(a.scrollTop - b.scrollTop) <= SCROLL_TOLERANCE_PX &&
    Math.abs(a.scrollRatio - b.scrollRatio) <= 0.005
  );
}

export function checkpointToReadingPosition(entry: HistoryCheckpoint): ReadingPosition {
  return {
    scrollTop: entry.scrollTop,
    scrollRatio: entry.scrollRatio,
    activeHeadingId: entry.headingId,
    sectionIndex: entry.sectionIndex,
    pageOffsetRatio: entry.pageOffsetRatio ?? null,
    locator: entry.locator,
    updatedAt: Math.floor(Date.now() / 1000),
  };
}

export class NavigationHistory {
  private backStack: HistoryCheckpoint[] = [];
  private forwardStack: HistoryCheckpoint[] = [];

  snapshot(): HistorySnapshot {
    return {
      backStack: this.backStack.map((e) => ({ ...e })),
      forwardStack: this.forwardStack.map((e) => ({ ...e })),
    };
  }

  restore(snap: HistorySnapshot): void {
    this.backStack = snap.backStack.map((e) => ({ ...e }));
    this.forwardStack = snap.forwardStack.map((e) => ({ ...e }));
  }

  push(entry: HistoryCheckpoint): void {
    const prev = this.backStack[this.backStack.length - 1];
    if (prev && isSameCheckpoint(prev, entry)) {
      return;
    }
    this.backStack.push({ ...entry });
    if (this.backStack.length > MAX_HISTORY_ENTRIES) {
      this.backStack.shift();
    }
    this.forwardStack = [];
  }

  canGoBack(): boolean {
    return this.backStack.length > 0;
  }

  canGoForward(): boolean {
    return this.forwardStack.length > 0;
  }

  goBack(current: HistoryCheckpoint | null): HistoryCheckpoint | null {
    const target = this.backStack.pop();
    if (!target) return null;
    if (current && !isSameCheckpoint(current, target)) {
      this.forwardStack.push({ ...current });
      if (this.forwardStack.length > MAX_HISTORY_ENTRIES) {
        this.forwardStack.shift();
      }
    }
    return target;
  }

  goForward(current: HistoryCheckpoint | null): HistoryCheckpoint | null {
    const target = this.forwardStack.pop();
    if (!target) return null;
    if (current && !isSameCheckpoint(current, target)) {
      this.backStack.push({ ...current });
      if (this.backStack.length > MAX_HISTORY_ENTRIES) {
        this.backStack.shift();
      }
    }
    return target;
  }

  renamePath(oldPath: string, newPath: string): void {
    const oldKey = normalizePathKey(oldPath);
    const update = (list: HistoryCheckpoint[]) =>
      list.map((entry) =>
        normalizePathKey(entry.path) === oldKey ? { ...entry, path: newPath } : entry,
      );
    this.backStack = update(this.backStack);
    this.forwardStack = update(this.forwardStack);
  }

  removePath(path: string): void {
    const key = normalizePathKey(path);
    this.backStack = this.backStack.filter((entry) => normalizePathKey(entry.path) !== key);
    this.forwardStack = this.forwardStack.filter((entry) => normalizePathKey(entry.path) !== key);
  }

  removeUnderRoot(rootPath: string): void {
    this.backStack = this.backStack.filter((entry) => !isUnderRoot(entry.path, rootPath));
    this.forwardStack = this.forwardStack.filter((entry) => !isUnderRoot(entry.path, rootPath));
  }

  clear(): void {
    this.backStack = [];
    this.forwardStack = [];
  }
}
