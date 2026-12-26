import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import BookCoverCard from '../src/lib/components/BookCoverCard.svelte';
import LibraryHome from '../src/lib/components/LibraryHome.svelte';
import MobileKnowledgePanel from '../src/lib/components/MobileKnowledgePanel.svelte';
import type { LibraryBookItem, ReadingStats, WorkspaceSnapshot } from '../src/lib/types';

function makeLocalDateKey(date: Date): string {
  const y = date.getFullYear();
  const m = String(date.getMonth() + 1).padStart(2, '0');
  const d = String(date.getDate()).padStart(2, '0');
  return `${y}-${m}-${d}`;
}

function makeBook(overrides: Partial<LibraryBookItem> = {}): LibraryBookItem {
  return {
    path: '/books/reed-guide.md',
    fileName: 'reed-guide.md',
    title: '留白使用指南',
    format: 'markdown',
    source: 'workspace',
    progress: 0.42,
    isFavorite: false,
    tags: [],
    ...overrides,
  };
}

describe('MobileKnowledgePanel.svelte', () => {
  it('renders 12-week heatmap matching aria-label and triggers tile actions', async () => {
    const todayKey = makeLocalDateKey(new Date());
    const stats: ReadingStats = {
      dailySeconds: { [todayKey]: 1200 },
      documentSeconds: { '/books/reed-guide.md': 1200 },
      totalSeconds: 1200,
    };
    const onOpenWorkspaceSearch = vi.fn();
    const onOpenGlobalAnnotations = vi.fn();
    const onOpenReadingStats = vi.fn();

    const { container } = render(MobileKnowledgePanel, {
      props: {
        readingStats: stats,
        shelfCount: 4,
        onOpenWorkspaceSearch,
        onOpenGlobalAnnotations,
        onOpenReadingStats,
      },
    });

    const heatmapBtn = screen.getByRole('button', { name: '12 周阅读热力图' });
    expect(heatmapBtn.textContent).toContain('连续 1 天');
    expect(container.querySelectorAll('.mk-cell').length).toBe(84);

    await fireEvent.click(heatmapBtn);
    expect(onOpenReadingStats).toHaveBeenCalledTimes(1);

    await fireEvent.click(screen.getByRole('button', { name: '跨文档全文检索' }));
    expect(onOpenWorkspaceSearch).toHaveBeenCalledTimes(1);

    await fireEvent.click(screen.getByRole('button', { name: '全局批注汇总' }));
    expect(onOpenGlobalAnnotations).toHaveBeenCalledTimes(1);
  });
});

describe('BookCoverCard.svelte Scheme D visual states', () => {
  it('renders cover progress overlay with real cover image', () => {
    const { container } = render(BookCoverCard, {
      props: {
        item: makeBook({ progress: 0.65 }),
        viewMode: 'grid',
        coverUrl: 'data:image/png;base64,AAAA',
        onOpen: vi.fn(),
      },
    });
    const overlayFill = container.querySelector<HTMLElement>('.cover-progress-overlay-fill');
    expect(overlayFill).toBeTruthy();
    expect(overlayFill?.style.width).toBe('65%');
  });

  it('renders index card top band and status dot without cover image', () => {
    const { container } = render(BookCoverCard, {
      props: {
        item: makeBook({ progress: 0.25 }),
        viewMode: 'grid',
        coverUrl: null,
        onOpen: vi.fn(),
      },
    });
    expect(container.querySelector('.index-top-band')).toBeTruthy();
    const dot = container.querySelector('.index-status-dot');
    expect(dot?.classList.contains('is-started')).toBe(true);
  });
});

describe('LibraryHome.svelte Bento & mobile stats visibility', () => {
  const sampleWs: WorkspaceSnapshot = {
    rootPath: '/books',
    displayName: '书架',
    kind: 'folder',
    fileCount: 1,
    truncated: false,
    initialFile: null,
    tree: [
      {
        name: 'reed-guide.md',
        path: '/books/reed-guide.md',
        isDir: false,
        format: 'markdown',
        modifiedAt: 1700000000,
        children: [],
      },
    ],
  };

  function renderLibrary(overrides: Record<string, unknown> = {}) {
    return render(LibraryHome, {
      props: {
        workspaces: [sampleWs],
        recentFiles: [],
        favoriteFiles: [],
        readingProgress: {},
        samplesAvailable: false,
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onOpenSamples: vi.fn(),
        onOpenBook: vi.fn(),
        onToggleFavorite: vi.fn(),
        onOpenWorkspaceSearch: vi.fn(),
        onOpenAppSettings: vi.fn(),
        onMinimize: vi.fn(),
        onToggleMaximize: vi.fn(),
        onCloseWindow: vi.fn(),
        ...overrides,
      },
    });
  }

  it('shows dynamic cumulative label when today reading < 60s on desktop bento card', () => {
    const stats: ReadingStats = {
      dailySeconds: { '2020-01-01': 3600 },
      documentSeconds: { '/books/reed-guide.md': 3600 },
      totalSeconds: 3600,
    };
    const { container } = renderLibrary({ readingStats: stats });
    const label = container.querySelector('.bento-stats-label');
    expect(label?.textContent?.trim()).toBe('累计阅读时长');
  });

  it('hides empty bento-strip on mobile without continueBook while keeping lib-stats-badge', () => {
    const stats: ReadingStats = {
      dailySeconds: { '2020-01-01': 1800 },
      documentSeconds: { '/books/reed-guide.md': 1800 },
      totalSeconds: 1800,
    };
    const { container } = renderLibrary({
      mobileMode: true,
      forcedTab: 'all',
      readingStats: stats,
    });
    expect(container.querySelector('.bento-strip')).toBeNull();
    expect(container.querySelector('.lib-stats-badge')).toBeTruthy();
  });
});
