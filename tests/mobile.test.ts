import { fireEvent, render, screen } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import MobileChrome from '../src/lib/components/MobileChrome.svelte';
import {
  classifyHorizontalSwipe,
  detectMobileMode,
  isCenterTapZone,
} from '../src/lib/platform';

describe('platform helpers', () => {
  it('detects mobile mode from host flag or narrow viewport', () => {
    expect(detectMobileMode(true, 1280)).toBe(true);
    expect(detectMobileMode(false, 390)).toBe(true);
    expect(detectMobileMode(false, 640)).toBe(true);
    expect(detectMobileMode(false, 840)).toBe(false);
  });

  it('classifies horizontal swipes accurately and ignores vertical/slow drags', () => {
    expect(classifyHorizontalSwipe(-120, 10, 220)).toBe('next');
    expect(classifyHorizontalSwipe(95, -15, 300)).toBe('prev');
    expect(classifyHorizontalSwipe(-40, 5, 200)).toBeNull();
    expect(classifyHorizontalSwipe(-90, 80, 200)).toBeNull();
    expect(classifyHorizontalSwipe(-120, 0, 900)).toBeNull();
  });

  it('identifies center tap zone safely', () => {
    expect(isCenterTapZone(200, 400, 400, 800)).toBe(true);
    expect(isCenterTapZone(20, 400, 400, 800)).toBe(false);
    expect(isCenterTapZone(200, 60, 400, 800)).toBe(false);
    expect(isCenterTapZone(200, 400, 0, 800)).toBe(false);
  });
});

describe('MobileChrome.svelte', () => {
  it('renders 4 bottom actions, quick day/night toggle, toc sheet, and closes via backdrop', async () => {
    const onOpenSheet = vi.fn();
    const onOpenFind = vi.fn();
    const onToggleFavorite = vi.fn();
    const onToggleReadingLayout = vi.fn();
    const onToggleDayNight = vi.fn();

    const tocSnippet = createRawSnippet(() => ({
      render: () => `<div data-testid="toc-slot">第一章 序言</div>`,
    }));

    const { rerender } = render(MobileChrome, {
      props: {
        title: '测试文档',
        hasDocument: true,
        isFavorite: false,
        progress: 0.42,
        annotationCount: 2,
        readingLayout: 'paged',
        visible: true,
        activeSheet: 'toc',
        onOpenSheet,
        onOpenFind,
        onToggleFavorite,
        onToggleReadingLayout,
        onToggleDayNight,
        tocSheet: tocSnippet,
      },
    });

    expect(screen.getByText('测试文档')).toBeTruthy();
    expect(screen.getByText('42%')).toBeTruthy();
    expect(screen.getByText('目录')).toBeTruthy();
    expect(screen.getByRole('button', { name: '批注(2)' })).toBeTruthy();
    expect(screen.getByText('排版')).toBeTruthy();
    expect(screen.getByText('翻页')).toBeTruthy();
    expect(screen.queryByRole('button', { name: '书架' })).toBeNull();
    expect(screen.getByTestId('toc-slot').textContent).toBe('第一章 序言');

    await fireEvent.click(screen.getByRole('button', { name: '切换日夜主题' }));
    expect(onToggleDayNight).toHaveBeenCalledTimes(1);

    await fireEvent.click(screen.getByRole('button', { name: '文内查找' }));
    expect(onOpenFind).toHaveBeenCalledTimes(1);

    await fireEvent.click(screen.getByRole('button', { name: '翻页' }));
    expect(onToggleReadingLayout).toHaveBeenCalledTimes(1);

    await fireEvent.click(screen.getByRole('button', { name: '更多选项' }));
    expect(onOpenSheet).toHaveBeenCalledWith('more');

    await fireEvent.click(screen.getByRole('button', { name: '关闭底部面板' }));
    expect(onOpenSheet).toHaveBeenCalledWith(null);

    await rerender({
      title: '测试文档',
      hasDocument: true,
      isFavorite: false,
      progress: 0.42,
      annotationCount: 2,
      readingLayout: 'paged',
      visible: true,
      activeSheet: 'more',
      onOpenSheet,
      onOpenFind,
      onToggleFavorite,
      onToggleReadingLayout,
      onToggleDayNight,
      tocSheet: tocSnippet,
    });

    await fireEvent.click(screen.getByRole('button', { name: '收藏文档' }));
    expect(onToggleFavorite).toHaveBeenCalledTimes(1);
  });
});
