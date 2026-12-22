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
