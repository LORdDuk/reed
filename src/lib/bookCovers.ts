import { getBookCover } from './api';
import { normalizePathKey } from './pathKey';

// Bounded LRU cover cache + concurrency-capped queue
const MAX_COVER_CACHE_ENTRIES = 100;
const MAX_COVER_CONCURRENCY = 4;
const coverCache = new Map<string, string | null>();
const inFlightCovers = new Map<string, Promise<string | null>>();
const inFlightTasks = new Map<string, QueuedCoverTask>();
let coverCacheEpoch = 0;
let activeCoverFetches = 0;

interface QueuedCoverTask {
  key: string;
  inFlightKey: string;
  path: string;
  epoch: number;
  subscribers: Set<() => boolean>;
  resolve: (url: string | null) => void;
  reject: (err: unknown) => void;
  fetcher: (path: string) => Promise<{ dataUrl: string | null } | null | undefined>;
}

const pendingCoverQueue: QueuedCoverTask[] = [];

export function normalizeCoverKey(path: string, modifiedAt?: number | null): string {
  return `${normalizePathKey(path)}|${modifiedAt ?? ''}`;
}

export function getCachedCover(key: string): string | null | undefined {
  if (!coverCache.has(key)) return undefined;
  const val = coverCache.get(key) ?? null;
  coverCache.delete(key);
  coverCache.set(key, val);
  return val;
}

function setCachedCover(key: string, value: string | null) {
  if (coverCache.has(key)) {
    coverCache.delete(key);
  }
  coverCache.set(key, value);
  while (coverCache.size > MAX_COVER_CACHE_ENTRIES) {
    const oldest = coverCache.keys().next().value;
    if (oldest === undefined) break;
    coverCache.delete(oldest);
  }
}

function pumpCoverQueue() {
  while (activeCoverFetches < MAX_COVER_CONCURRENCY && pendingCoverQueue.length > 0) {
    const task = pendingCoverQueue.shift()!;
    const allCancelled = Array.from(task.subscribers).every((fn) => fn());
    if (task.epoch !== coverCacheEpoch || allCancelled) {
      inFlightCovers.delete(task.inFlightKey);
      inFlightTasks.delete(task.inFlightKey);
      task.resolve(null);
      continue;
    }
    activeCoverFetches += 1;
    void task
      .fetcher(task.path)
      .then((resp) => {
        const resolved = resp?.dataUrl ?? null;
        if (task.epoch === coverCacheEpoch) {
          setCachedCover(task.key, resolved);
        }
        task.resolve(resolved);
      })
      .catch((err) => {
        task.reject(err);
      })
      .finally(() => {
        activeCoverFetches -= 1;
        if (task.epoch === coverCacheEpoch) {
          inFlightCovers.delete(task.inFlightKey);
          inFlightTasks.delete(task.inFlightKey);
        }
        pumpCoverQueue();
      });
  }
}

export function scheduleCoverFetch(
  key: string,
  path: string,
  isCancelled: () => boolean,
  fetcher: QueuedCoverTask['fetcher'] = getBookCover,
): Promise<string | null> {
  const epoch = coverCacheEpoch;
  const inFlightKey = `${epoch}|${key}`;
  const existing = inFlightCovers.get(inFlightKey);
  const existingTask = inFlightTasks.get(inFlightKey);
  if (existing && existingTask) {
    existingTask.subscribers.add(isCancelled);
    return existing;
  }
  let task!: QueuedCoverTask;
  const promise = new Promise<string | null>((resolve, reject) => {
    task = {
      key,
      inFlightKey,
      path,
      epoch,
      subscribers: new Set([isCancelled]),
      resolve,
      reject,
      fetcher,
    };
    pendingCoverQueue.push(task);
  });
  inFlightCovers.set(inFlightKey, promise);
  inFlightTasks.set(inFlightKey, task);
  pumpCoverQueue();
  return promise;
}

// Drop obsolete queued requests immediately, even if all four IPC slots
// are busy. A task shared by another visible view must stay in the queue.
export function releaseCoverRequests(subscriber: () => boolean) {
  for (let i = pendingCoverQueue.length - 1; i >= 0; i--) {
    const task = pendingCoverQueue[i];
    if (!task.subscribers.delete(subscriber) || task.subscribers.size > 0) continue;
    pendingCoverQueue.splice(i, 1);
    inFlightCovers.delete(task.inFlightKey);
    inFlightTasks.delete(task.inFlightKey);
    task.resolve(null);
  }
}

export function clearCoverCache() {
  coverCacheEpoch += 1;
  coverCache.clear();
  inFlightCovers.clear();
  inFlightTasks.clear();
  while (pendingCoverQueue.length > 0) {
    pendingCoverQueue.shift()!.resolve(null);
  }
}

export function getCoverCacheEpoch(): number {
  return coverCacheEpoch;
}
