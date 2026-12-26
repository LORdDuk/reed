import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import ReadingStatsModal from '../src/lib/components/ReadingStatsModal.svelte';
import {
  buildReadingHeatmap,
  computeReadingStreak,
  getLocalDateKey,
  getTopDocumentReadingStats,
} from '../src/lib/readingStats';
import { applyPaperTheme, sanitizeHexColor } from '../src/lib/themePresets';
import type { ReadingStats } from '../src/lib/types';

describe('v1.7.0 themePresets', () => {
  it('sanitizes hex colors strictly against CSS injection', () => {
    expect(sanitizeHexColor('#AABBCC')).toBe('#aabbcc');
    expect(sanitizeHexColor(' #2b5998 ')).toBe('#2b5998');
    expect(sanitizeHexColor('#fff')).toBeNull();
    expect(sanitizeHexColor('red; background:url(evil)')).toBeNull();
    expect(sanitizeHexColor(null)).toBeNull();
  });

  it('applies preset attribute and custom CSS variables safely', () => {
    const el = document.createElement('div');
    applyPaperTheme(el, 'xuanzhi', null);
    expect(el.getAttribute('data-paper-preset')).toBe('xuanzhi');
    expect(el.style.getPropertyValue('--bg-paper')).toBe('');

    applyPaperTheme(el, 'custom', {
      bgApp: '#112233',
      bgPaper: 'invalid!',
      textPrimary: '#EEEEEE',
      textAccent: '#44AA88',
    });
    expect(el.getAttribute('data-paper-preset')).toBe('custom');
    expect(el.style.getPropertyValue('--bg-app')).toBe('#112233');
    expect(el.style.getPropertyValue('--bg-sidebar')).toBe('#112233');
    expect(el.style.getPropertyValue('--bg-paper')).toBe('');
    expect(el.style.getPropertyValue('--text-primary')).toBe('#eeeeee');
    expect(el.style.getPropertyValue('--text-accent')).toBe('#44aa88');

    applyPaperTheme(el, 'default', { bgApp: '#112233' });
    expect(el.hasAttribute('data-paper-preset')).toBe(false);
    expect(el.style.getPropertyValue('--bg-app')).toBe('');
  });
});

describe('v1.7.0 readingStats heatmap and streaks', () => {
  const sampleStats: ReadingStats = {
    totalSeconds: 10800,
    dailySeconds: {
      '2026-12-23': 600, // level 1
      '2026-12-24': 1800, // level 2
      '2026-12-25': 3600, // level 3
      '2026-12-26': 6000, // level 4
      '2026-12-20': 30, // < 60s ignored by streak
    },
    documentSeconds: {
      'C:\\books\\a.md': 4200,
      'C:\\books\\b.pdf': 6600,
      'C:\\books\\c.epub': 0,
    },
  };

  it('builds a complete week-aligned heatmap grid with 0-4 intensity levels', () => {
    const cells = buildReadingHeatmap(sampleStats, 4, new Date(2026, 11, 26));
    expect(cells).toHaveLength(28);
    expect(cells[0].weekday).toBe(0);
    expect(cells[cells.length - 1].weekday).toBe(6);

    const byKey = new Map(cells.map((c) => [c.dateKey, c]));
    expect(byKey.get('2026-12-23')?.level).toBe(1);
    expect(byKey.get('2026-12-24')?.level).toBe(2);
    expect(byKey.get('2026-12-25')?.level).toBe(3);
    expect(byKey.get('2026-12-26')?.level).toBe(4);
    expect(byKey.get('2026-12-22')?.level).toBe(0);
  });

  it('covers all 16 weeks across New Year and retains the longest streak after a break', () => {
    const end = new Date(2027, 0, 2);
    const dailySeconds: Record<string, number> = {};
    for (let i = 0; i < 112; i++) {
      dailySeconds[getLocalDateKey(new Date(2027, 0, 2 - i))] = 60;
    }
    const stats = { ...sampleStats, dailySeconds };
    expect(buildReadingHeatmap(stats, 16, end).filter((c) => c.seconds === 60)).toHaveLength(112);
    expect(computeReadingStreak(stats, end)).toEqual({ current: 112, longest: 112, activeDays: 112 });
    dailySeconds['2027-01-04'] = 60;
    expect(computeReadingStreak(stats, new Date(2027, 0, 4))).toEqual({
      current: 1, longest: 112, activeDays: 113,
    });
  });

  it('computes current/longest reading streaks and top ranked books', () => {
    expect(computeReadingStreak(sampleStats, new Date(2026, 11, 26))).toEqual({
      current: 4,
      longest: 4,
      activeDays: 4,
    });
    expect(computeReadingStreak(sampleStats, new Date(2026, 11, 27))).toEqual({
      current: 4,
      longest: 4,
      activeDays: 4,
    });
    expect(getTopDocumentReadingStats(sampleStats, 5)).toEqual([
      { path: 'C:\\books\\b.pdf', seconds: 6600 },
      { path: 'C:\\books\\a.md', seconds: 4200 },
    ]);
  });

  it('renders ReadingStatsModal KPIs, heatmap cells, and click-to-open book ranking', async () => {
    const onOpenBookPath = vi.fn();
    render(ReadingStatsModal, {
      props: {
        open: true,
        readingStats: sampleStats,
        bookTitles: { 'c:\\books\\b.pdf': '深度学习论文' },
        onOpenBookPath,
        onClose: vi.fn(),
      },
    });

    expect(screen.getByRole('dialog', { name: '阅读统计与热力图' })).toBeTruthy();
    expect(screen.getByText('深度学习论文')).toBeTruthy();
    expect(document.querySelectorAll('.rs-heatmap .rs-cell')).toHaveLength(112);

    await fireEvent.click(screen.getByText('深度学习论文'));
    expect(onOpenBookPath).toHaveBeenCalledWith('C:\\books\\b.pdf');
  });
});
