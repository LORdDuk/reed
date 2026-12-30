import { recordReadingTime, saveReadingPosition } from '../api';
import { normalizePathKey as normalizeProgressKey, sameDocumentPath } from '../pathKey';
import { getLocalDateKey } from '../readingStats';
import type { BootstrapPayload, DocumentSectionInfo, ReadingPosition, ReadingStats } from '../types';

/** One coordinator per reader session. Views already debounce ordinary scroll events. */
export function createPositionSync() {
  let readingProgress = $state<Record<string, number>>({});
  let positionSaveError = $state<string | null>(null);
  let retryTask = $state.raw<Promise<void> | null>(null);
  let readingStats = $state<ReadingStats>({
    totalSeconds: 0,
    dailySeconds: {},
    documentSeconds: {},
  });
  let readingClock: { path: string; seconds: number } | null = null;
  let readingStatsSeq = 0;

  function flushReadingTimeDelta(): Promise<void> {
    const clock = readingClock;
    if (!clock || clock.seconds <= 0) return Promise.resolve();
    const { path, seconds } = clock;
    clock.seconds = 0;
    const dateKey = getLocalDateKey();
    const reqSeq = ++readingStatsSeq;
    return recordReadingTime(path, dateKey, seconds)
      .then((updated) => {
        if (reqSeq === readingStatsSeq) readingStats = updated;
      })
      .catch(() => {
        // Ignore transient reading stats errors
      });
  }

  function trackTime(currentPath: string | null, paused: () => boolean) {
    void flushReadingTimeDelta();
    if (!currentPath) {
      readingClock = null;
      return;
    }
    const clock = { path: currentPath, seconds: 0 };
    readingClock = clock;
    const timer = setInterval(() => {
      if (readingClock !== clock || paused()) return;
      clock.seconds += 5;
      if (clock.seconds >= 30) void flushReadingTimeDelta();
    }, 5_000);
    return () => {
      clearInterval(timer);
      if (readingClock !== clock) return;
      void flushReadingTimeDelta();
      readingClock = null;
    };
  }

  function updateReadingProgress(
    path: string,
    scrollRatio: number,
    section?: DocumentSectionInfo | null,
  ) {
    const clamped = Number.isFinite(scrollRatio) ? Math.min(1, Math.max(0, scrollRatio)) : 0;
    const overall =
      section && section.total > 1
        ? Math.min(1, Math.max(0, (section.index + clamped) / section.total))
        : clamped;
    const key = normalizeProgressKey(path);
    readingProgress = { ...readingProgress, [key]: overall };
  }

  // Only the most recent attempt for a document may change its retry state.
  // The host also orders commits, including explicit progress resets.
  type Snapshot = { path: string; position: ReadingPosition };
  const positionAttempts = new Map<string, Snapshot & { done: Promise<void> }>();
  const failedPositions = new Map<string, Snapshot & { message: string; forcedAt: number }>();
  let forceSeq = 0;
  let retryStart = 0;

  function refreshPositionError() {
    const first = failedPositions.values().next().value;
    positionSaveError = first
      ? `${failedPositions.size} 篇阅读进度未保存（${first.path.split(/[\\/]/).pop()}）：${first.message}`
      : null;
  }

  function persistPosition(path: string, position: ReadingPosition, flush: boolean) {
    const key = normalizeProgressKey(path);
    const forcedAt = flush ? ++forceSeq : 0;
    const attempt = { path, position, done: Promise.resolve() };
    positionAttempts.set(key, attempt);
    failedPositions.delete(key);
    attempt.done = write();
    return attempt.done;

    async function write() {
      try {
        await saveReadingPosition(path, position, flush);
      } catch (err) {
        if (positionAttempts.get(key) === attempt) {
          const message = err instanceof Error ? err.message : String(err);
          failedPositions.set(key, { path, position, message, forcedAt });
        }
      } finally {
        if (positionAttempts.get(key) === attempt) {
          positionAttempts.delete(key);
          refreshPositionError();
        }
      }
    }
  }

  function retryFailedPositions(before = Infinity): Promise<void> {
    if (retryTask) return retryTask;
    const entries = [...failedPositions.values()].filter(entry => entry.forcedAt < before);
    if (!entries.length) return Promise.resolve();
    retryStart = forceSeq + 1;
    const writes = entries.map((entry) =>
      persistPosition(entry.path, entry.position, true),
    );
    retryTask = Promise.all(writes).then(() => {}).finally(() => { retryTask = null; });
    return retryTask;
  }

  async function flush(
    path: string | null | undefined,
    pos: ReadingPosition | null | undefined,
    section: DocumentSectionInfo | null,
  ): Promise<string | null> {
    const time = flushReadingTimeDelta();
    const before = retryTask ? retryStart : forceSeq + 1;
    if (path && pos) {
      updateReadingProgress(path, pos.scrollRatio, section);
      void persistPosition(path, pos, true);
    }
    // Starting a retry takes its failed entries out of the map. Join the
    // existing task as well as the latest scroll save for every other book.
    const retry = retryFailedPositions();
    const hadRetry = retryTask !== null;
    const pending = [...positionAttempts.values()].map((attempt) => attempt.done);
    await Promise.all([time, retry, ...pending]);
    if (hadRetry) {
      // Another document (or a newer scroll for the same document) may
      // have failed while the batch was busy. Re-read the live maps after
      // renames/resets, and never repeat a forced write from this flush.
      await Promise.all([...positionAttempts.values()].map(attempt => attempt.done));
      await retryFailedPositions(before);
    }
    return positionSaveError;
  }

  function setStats(stats: ReadingStats | undefined) {
    readingStatsSeq++;
    readingStats = stats ?? { totalSeconds: 0, dailySeconds: {}, documentSeconds: {} };
  }

  function initialize(payload: Pick<BootstrapPayload,
    'readingStats' | 'readingProgress' | 'activeDocument' | 'activePosition'>) {
    setStats(payload.readingStats);
    const normalizedProgress: Record<string, number> = {};
    for (const [key, value] of Object.entries(payload.readingProgress ?? {})) {
      if (typeof value === 'number' && Number.isFinite(value)) {
        normalizedProgress[normalizeProgressKey(key)] = Math.min(1, Math.max(0, value));
      }
    }
    readingProgress = normalizedProgress;
    if (payload.activeDocument?.path && payload.activePosition) {
      updateReadingProgress(
        payload.activeDocument.path,
        payload.activePosition.scrollRatio,
        payload.activeDocument.section ?? null,
      );
    }
  }

  function invalidate(key: string) {
    positionAttempts.delete(key);
    failedPositions.delete(key);
  }

  function reset(path: string) {
    const key = normalizeProgressKey(path);
    invalidate(key);
    refreshPositionError();
    if (key in readingProgress) {
      const next = { ...readingProgress };
      delete next[key];
      readingProgress = next;
    }
  }

  function rename(oldPath: string, newPath: string) {
    const from = normalizeProgressKey(oldPath);
    const to = normalizeProgressKey(newPath);
    const pending = positionAttempts.get(from);
    const failed = failedPositions.get(from);
    const keepTarget = from !== to && (positionAttempts.has(to) || failedPositions.has(to));
    invalidate(from);
    if (from !== to && from in readingProgress) {
      const next = { ...readingProgress };
      if (!keepTarget) next[to] = next[from];
      delete next[from];
      readingProgress = next;
    }
    if (readingClock && sameDocumentPath(readingClock.path, oldPath)) readingClock.path = newPath;
    // Keep the actual destination spelling for IPC, even on case-only renames.
    if (!keepTarget) {
      if (failed) failedPositions.set(to, { ...failed, path: newPath });
      if (pending) void persistPosition(newPath, pending.position, true);
    }
    refreshPositionError();
  }

  return {
    get progress() { return readingProgress; },
    get stats() { return readingStats; },
    get error() { return positionSaveError; },
    hasFailure(path: string) { return failedPositions.has(normalizeProgressKey(path)); },
    get retrying() { return retryTask !== null; },
    initialize,
    trackTime,
    flush,
    retry: () => retryFailedPositions(),
    record(path: string, position: ReadingPosition, section: DocumentSectionInfo | null) {
      const key = normalizeProgressKey(path);
      const previous = readingProgress[key] ?? 0;
      updateReadingProgress(path, position.scrollRatio, section);
      void persistPosition(path, position, false);
      return { key, previous, current: readingProgress[key] ?? 0 };
    },
    mergeShelf(progress?: Record<string, number>) {
      // Local captures can be newer than the scan.
      if (progress) readingProgress = { ...progress, ...readingProgress };
    },
    reset,
    remove(path: string) {
      reset(path);
      if (sameDocumentPath(readingClock?.path, path)) readingClock = null;
    },
    rename,
    restore(changed: string[], progress: Record<string, number> | undefined, stats?: ReadingStats) {
      if (stats) setStats(stats);
      const keys = new Set(changed.map(normalizeProgressKey));
      const next = { ...readingProgress };
      for (const key of keys) {
        invalidate(key);
        delete next[key];
      }
      for (const [path, value] of Object.entries(progress ?? {})) {
        const key = normalizeProgressKey(path);
        if (keys.has(key) || !(key in next)) next[key] = value;
      }
      readingProgress = next;
      refreshPositionError();
    },
  };
}
