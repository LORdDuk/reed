import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { recordReadingTime, saveReadingPosition } from '../src/lib/api';
import { createPositionSync } from '../src/lib/reader/positionSync.svelte';
import type { ReadingStats } from '../src/lib/types';

vi.mock('../src/lib/api', () => ({ recordReadingTime: vi.fn(), saveReadingPosition: vi.fn() }));
const save = vi.mocked(saveReadingPosition);
const record = vi.mocked(recordReadingTime);
const a = 'C:/Books/A.md';
const b = '/books/B.pdf';
const pos = (ratio: number) => ({
  scrollTop: 42, scrollRatio: ratio, activeHeadingId: null, updatedAt: 12,
});
const stats = (totalSeconds: number): ReadingStats => ({ totalSeconds, dailySeconds: {}, documentSeconds: {} });

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((ok, fail) => { resolve = ok; reject = fail; });
  return { promise, resolve, reject };
}

describe('reader position synchronization', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    save.mockReset().mockResolvedValue(undefined);
    record.mockReset().mockResolvedValue(stats(0));
  });
  afterEach(() => { vi.useRealTimers(); });

  it('normalizes bootstrap progress and preserves a newer section capture over a shelf scan', () => {
    const sync = createPositionSync();
    sync.initialize({ readingProgress: { [a]: 2, [b]: NaN }, activeDocument: null, activePosition: null });
    expect(sync.progress).toEqual({ 'c:/books/a.md': 1 });
    const p = pos(0.5);
    sync.record(a, p, { index: 2, total: 4, title: '', hasPrev: true, hasNext: true });
    sync.mergeShelf({ 'c:/books/a.md': 0.1, [b]: 0.7 });
    expect(sync.progress).toEqual({ 'c:/books/a.md': 0.625, [b]: 0.7 });
    expect(save).toHaveBeenCalledWith(a, p, false);
  });

  it('ignores a late failure even across Windows path aliases', async () => {
    const sync = createPositionSync();
    const old = deferred<void>();
    save.mockReturnValueOnce(old.promise);
    sync.record(a, pos(0.8), null);
    await sync.flush('c:/books/a.md', pos(0.2), null);
    old.reject(new Error('old'));
    await vi.advanceTimersByTimeAsync(0);
    await sync.retry();
    expect(sync.error).toBeNull();
    expect(save).toHaveBeenCalledTimes(2);
  });

  it('retries independent failed snapshots once and keeps a newer failure over a late retry', async () => {
    const sync = createPositionSync();
    const retry = deferred<void>();
    save.mockRejectedValueOnce('disk').mockRejectedValueOnce('offline');
    sync.record(a, pos(0.1), null);
    sync.record(b, pos(0.6), null);
    await vi.advanceTimersByTimeAsync(0);
    expect(sync.error).toContain('2 篇');
    save.mockReturnValueOnce(retry.promise);
    const pending = sync.retry();
    expect(sync.retrying).toBe(true);
    expect(sync.retry()).toBe(pending);
    expect(save.mock.calls.slice(2)).toEqual([[a, pos(0.1), true], [b, pos(0.6), true]]);
    save.mockRejectedValueOnce('latest');
    sync.record(a, pos(0.9), null);
    retry.resolve();
    await pending;
    expect(sync.error).toBe('1 篇阅读进度未保存（A.md）：latest');
    expect(sync.retrying).toBe(false);
    await sync.flush(null, null, null);
    expect(save).toHaveBeenLastCalledWith(a, pos(0.9), true);
    expect(sync.error).toBeNull();
  });

  it('invalidates pending writes on reset and restore while retaining unrelated failures', async () => {
    const sync = createPositionSync();
    const pending = deferred<void>();
    save.mockReturnValueOnce(pending.promise).mockRejectedValueOnce('pdf');
    sync.record(a, pos(0.3), null);
    sync.record(b, pos(0.4), null);
    sync.reset('c:/books/a.md');
    pending.reject(new Error('old'));
    await vi.advanceTimersByTimeAsync(0);
    expect(sync.error).toContain('1 篇阅读进度未保存（B.pdf）');
    sync.restore([a], { [a]: 0.8 }, stats(42));
    expect(sync.progress['c:/books/a.md']).toBe(0.8);
    expect(sync.error).toContain('B.pdf');
    sync.restore([b], {}, stats(55));
    await sync.retry();
    expect(save).toHaveBeenCalledTimes(2);
    expect(sync.error).toBeNull();
  });

  it('flushes the current snapshot in place of a failed one and retries only other books', async () => {
    const sync = createPositionSync();
    save.mockRejectedValueOnce('offline').mockRejectedValueOnce('full');
    sync.record(a, pos(0.1), null);
    sync.record(b, pos(0.5), null);
    await vi.advanceTimersByTimeAsync(0);
    expect(await sync.flush(a, pos(0.7), null)).toBeNull();
    expect(save.mock.calls.slice(2)).toEqual([[a, pos(0.7), true], [b, pos(0.5), true]]);
  });

  it('does not requeue a write that failed after the same book was restored', async () => {
    const sync = createPositionSync();
    const pending = deferred<void>();
    save.mockReturnValueOnce(pending.promise);
    sync.record(a, pos(0.8), null);
    sync.restore(['c:/books/a.md'], { [a]: 0.2 }, stats(10));
    pending.reject(new Error('obsolete'));
    await vi.advanceTimersByTimeAsync(0);
    await sync.retry();
    expect(sync.progress['c:/books/a.md']).toBe(0.2);
    expect(sync.error).toBeNull();
    expect(save).toHaveBeenCalledOnce();
  });

  it('waits for an ongoing retry instead of returning the stale error on exit', async () => {
    const sync = createPositionSync();
    const pending = deferred<void>();
    save.mockRejectedValueOnce('disk').mockReturnValueOnce(pending.promise);
    await sync.flush(a, pos(0.2), null);
    const retry = sync.retry();
    const flushed = vi.fn();
    const exiting = sync.flush(null, null, null).then(flushed);
    await vi.advanceTimersByTimeAsync(0);
    expect(flushed).not.toHaveBeenCalled();
    pending.resolve();
    await Promise.all([retry, exiting]);
    expect(flushed).toHaveBeenCalledWith(null);
    expect(save).toHaveBeenCalledTimes(2);
  });

  it.each([a, b])('flush waits for a failed newer snapshot of %s during another retry', async path => {
    const sync = createPositionSync();
    const old = deferred<void>();
    const newer = deferred<void>();
    save.mockRejectedValueOnce('old failure').mockReturnValueOnce(old.promise)
      .mockRejectedValueOnce('new failure').mockReturnValueOnce(newer.promise);
    await sync.flush(a, pos(0.1), null);
    const retry = sync.retry();
    sync.record(path, pos(0.9), null);
    await vi.advanceTimersByTimeAsync(0);
    const finished = vi.fn();
    const closing = sync.flush(null, null, null).then(finished);
    const backup = sync.flush(null, null, null).then(finished);
    old.resolve();
    await retry;
    await vi.advanceTimersByTimeAsync(0);
    expect(save.mock.calls.slice(2)).toEqual([[path, pos(0.9), false], [path, pos(0.9), true]]);
    expect(finished).not.toHaveBeenCalled();
    newer.resolve();
    await Promise.all([closing, backup]);
    expect(finished.mock.calls).toEqual([[null], [null]]);
    expect(save).toHaveBeenCalledTimes(4);
  });

  it('does not retry a failed forced write twice or revive a restored snapshot', async () => {
    const sync = createPositionSync();
    const old = deferred<void>();
    save.mockRejectedValueOnce('a').mockReturnValueOnce(old.promise)
      .mockRejectedValueOnce('gone').mockRejectedValueOnce('new').mockRejectedValueOnce('offline');
    await sync.flush(a, pos(0.1), null);
    const retry = sync.retry();
    const closing = sync.flush(null, null, null);
    sync.record(b, pos(0.2), null);
    sync.record('/new.md', pos(0.3), null);
    await vi.advanceTimersByTimeAsync(0);
    sync.restore([b], {}, stats(0));
    sync.rename('/new.md', '/renamed.md');
    old.reject(new Error('disk full'));
    await retry;
    expect(await closing).toContain('2 篇');
    expect(save.mock.calls.slice(4)).toEqual([['/renamed.md', pos(0.3), true]]);
    expect(sync.hasFailure(b)).toBe(false);
    expect(sync.hasFailure(a)).toBe(true);
    expect(sync.retrying).toBe(false);
  });

  it('returns the current failure when an in-flight scroll save fails during exit', async () => {
    const sync = createPositionSync();
    const pending = deferred<void>();
    save.mockReturnValueOnce(pending.promise);
    sync.record(a, pos(0.5), null);
    const exiting = sync.flush(null, null, null);
    await vi.advanceTimersByTimeAsync(0);
    pending.reject(new Error('disk full'));
    expect(await exiting).toContain('disk full');
  });

  it('drops both failed and pending writes on removal, including the old timer', async () => {
    const sync = createPositionSync();
    const pending = deferred<void>();
    const stop = sync.trackTime(a, () => false);
    save.mockRejectedValueOnce('gone').mockReturnValueOnce(pending.promise);
    sync.record(a, pos(0.7), null);
    sync.record(b, pos(0.2), null);
    await vi.advanceTimersByTimeAsync(5000);
    sync.remove('c:/books/a.md');
    sync.remove(b);
    pending.reject(new Error('deleted'));
    await vi.advanceTimersByTimeAsync(30000);
    stop?.();
    await sync.retry();
    expect(sync.progress).toEqual({});
    expect(sync.error).toBeNull();
    expect(save).toHaveBeenCalledTimes(2);
    expect(record).not.toHaveBeenCalled();
  });

  it('uses the actual new spelling for failed writes, case-only renames and time', async () => {
    const sync = createPositionSync();
    const stop = sync.trackTime(a, () => false);
    save.mockRejectedValueOnce('offline');
    sync.record(a, pos(0.7), null);
    await vi.advanceTimersByTimeAsync(5000);
    sync.rename(a, 'C:/Books/Next.md');
    sync.rename('c:/books/next.md', 'C:/Books/NEXT.md');
    expect(sync.progress).toEqual({ 'c:/books/next.md': 0.7 });
    expect(sync.error).toContain('NEXT.md');
    stop?.();
    await sync.retry();
    expect(save).toHaveBeenLastCalledWith('C:/Books/NEXT.md', pos(0.7), true);
    expect(record).toHaveBeenCalledWith('C:/Books/NEXT.md', expect.any(String), 5);
    expect(sync.error).toBeNull();
  });

  it('re-saves a pending snapshot at the new path without reviving a late failure', async () => {
    const sync = createPositionSync();
    const pending = deferred<void>();
    save.mockReturnValueOnce(pending.promise);
    sync.record(a, pos(0.3), null);
    sync.rename(a, b);
    pending.reject(new Error('renamed'));
    await vi.advanceTimersByTimeAsync(0);
    await sync.retry();
    expect(save.mock.calls).toEqual([[a, pos(0.3), false], [b, pos(0.3), true]]);
    expect(sync.error).toBeNull();
  });

  it('retains a newer failed snapshot at the rename destination', async () => {
    const sync = createPositionSync();
    save.mockRejectedValueOnce('stale').mockRejectedValueOnce('latest');
    sync.record(a, pos(0.1), null);
    sync.record(b, pos(0.9), null);
    await vi.advanceTimersByTimeAsync(0);
    sync.rename(a, b);
    expect(sync.error).toContain('latest');
    await sync.retry();
    expect(save.mock.calls.slice(2)).toEqual([[b, pos(0.9), true]]);
    expect(sync.progress).toEqual({ [b]: 0.9 });
  });

  it('counts active five-second ticks, sends at thirty seconds and flushes the remainder on cleanup', async () => {
    const sync = createPositionSync();
    let paused = true;
    const stop = sync.trackTime(a, () => paused);
    await vi.advanceTimersByTimeAsync(10000);
    paused = false;
    await vi.advanceTimersByTimeAsync(29999);
    expect(record).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(5001);
    stop?.();
    await vi.advanceTimersByTimeAsync(30000);
    expect(record.mock.calls).toEqual([[a, expect.any(String), 30], [a, expect.any(String), 5]]);
  });

  it.each(['newer write', 'bootstrap', 'restore'])('ignores stale statistics after %s', async (source) => {
    const sync = createPositionSync();
    const pending = deferred<ReadingStats>();
    record.mockReturnValueOnce(pending.promise).mockResolvedValueOnce(stats(99));
    const stop = sync.trackTime(a, () => false);
    await vi.advanceTimersByTimeAsync(30000);
    if (source === 'newer write') await vi.advanceTimersByTimeAsync(30000);
    if (source === 'bootstrap') sync.initialize({ activeDocument: null, activePosition: null, readingStats: stats(99) });
    if (source === 'restore') sync.restore([], {}, stats(99));
    pending.resolve(stats(8));
    await vi.advanceTimersByTimeAsync(0);
    stop?.();
    expect(sync.stats.totalSeconds).toBe(99);
  });
});
