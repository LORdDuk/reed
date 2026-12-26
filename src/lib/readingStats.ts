import type { ReadingStats } from './types';

export function getLocalDateKey(date = new Date()): string {
  const y = date.getFullYear();
  const m = String(date.getMonth() + 1).padStart(2, '0');
  const d = String(date.getDate()).padStart(2, '0');
  return `${y}-${m}-${d}`;
}

export function formatReadingDuration(totalSeconds: number): string {
  const secs = Math.max(0, Math.floor(Number.isFinite(totalSeconds) ? totalSeconds : 0));
  if (secs < 60) {
    return secs === 0 ? '0 分钟' : '不足 1 分钟';
  }
  const minutes = Math.floor(secs / 60);
  if (minutes < 60) {
    return `${minutes} 分钟`;
  }
  const hours = Math.floor(minutes / 60);
  const remMinutes = minutes % 60;
  return remMinutes > 0 ? `${hours} 小时 ${remMinutes} 分钟` : `${hours} 小时`;
}

export function getTodayReadingSeconds(stats: ReadingStats | null | undefined, date = new Date()): number {
  if (!stats?.dailySeconds) return 0;
  return stats.dailySeconds[getLocalDateKey(date)] ?? 0;
}

export function getRecentDaysReadingSeconds(
  stats: ReadingStats | null | undefined,
  days = 7,
  date = new Date(),
): number {
  if (!stats?.dailySeconds || days <= 0) return 0;
  let sum = 0;
  for (let i = 0; i < days; i++) {
    const d = new Date(date.getFullYear(), date.getMonth(), date.getDate() - i);
    sum += stats.dailySeconds[getLocalDateKey(d)] ?? 0;
  }
  return sum;
}

export interface HeatmapCell {
  dateKey: string;
  seconds: number;
  level: 0 | 1 | 2 | 3 | 4;
  weekday: number;
}

export function secondsToHeatmapLevel(seconds: number): 0 | 1 | 2 | 3 | 4 {
  const s = Math.max(0, Number.isFinite(seconds) ? seconds : 0);
  if (s <= 0) return 0;
  if (s < 900) return 1;
  if (s < 2700) return 2;
  if (s < 5400) return 3;
  return 4;
}

export function buildReadingHeatmap(
  stats: ReadingStats | null | undefined,
  weeks = 16,
  endDate = new Date(),
): HeatmapCell[] {
  const safeWeeks = Math.max(1, Math.min(52, Math.floor(weeks)));
  const totalDays = safeWeeks * 7;
  const end = new Date(endDate.getFullYear(), endDate.getMonth(), endDate.getDate());
  // Align grid end to Saturday (6) so every column is a complete Sun..Sat week
  const daysToSat = 6 - end.getDay();
  const gridEnd = new Date(end.getFullYear(), end.getMonth(), end.getDate() + daysToSat);
  const gridStart = new Date(
    gridEnd.getFullYear(),
    gridEnd.getMonth(),
    gridEnd.getDate() - (totalDays - 1),
  );

  const daily = stats?.dailySeconds ?? {};
  const cells: HeatmapCell[] = [];
  for (let i = 0; i < totalDays; i++) {
    const d = new Date(gridStart.getFullYear(), gridStart.getMonth(), gridStart.getDate() + i);
    const key = getLocalDateKey(d);
    const isFuture = d.getTime() > end.getTime();
    const secs = isFuture ? 0 : Math.max(0, Math.floor(daily[key] ?? 0));
    cells.push({
      dateKey: key,
      seconds: secs,
      level: secondsToHeatmapLevel(secs),
      weekday: d.getDay(),
    });
  }
  return cells;
}

export function computeReadingStreak(
  stats: ReadingStats | null | undefined,
  today = new Date(),
): { current: number; longest: number; activeDays: number } {
  const daily = stats?.dailySeconds ?? {};
  const activeKeys = Object.entries(daily)
    .filter(([key, secs]) => /^\d{4}-\d{2}-\d{2}$/.test(key) && Number.isFinite(secs) && secs >= 60)
    .map(([key]) => key)
    .sort();

  const activeSet = new Set(activeKeys);
  const activeDays = activeKeys.length;
  if (activeDays === 0) {
    return { current: 0, longest: 0, activeDays: 0 };
  }

  let longest = 0;
  let run = 0;
  let prevTime: number | null = null;
  for (const key of activeKeys) {
    const [y, m, d] = key.split('-').map(Number);
    const time = Date.UTC(y, m - 1, d);
    if (prevTime !== null && time - prevTime === 86_400_000) {
      run += 1;
    } else {
      run = 1;
    }
    if (run > longest) longest = run;
    prevTime = time;
  }

  const todayKey = getLocalDateKey(today);
  const startOffset = activeSet.has(todayKey) ? 0 : 1;
  let current = 0;
  for (let i = startOffset; i < activeDays + startOffset; i++) {
    const d = new Date(today.getFullYear(), today.getMonth(), today.getDate() - i);
    const k = getLocalDateKey(d);
    if (!activeSet.has(k)) break;
    current += 1;
  }

  return { current, longest, activeDays };
}

export function getTopDocumentReadingStats(
  stats: ReadingStats | null | undefined,
  limit = 10,
): Array<{ path: string; seconds: number }> {
  const docs = stats?.documentSeconds ?? {};
  return Object.entries(docs)
    .filter(([, secs]) => Number.isFinite(secs) && secs >= 1)
    .map(([path, secs]) => ({ path, seconds: Math.floor(secs) }))
    .sort((a, b) => b.seconds - a.seconds)
    .slice(0, Math.max(1, limit));
}
