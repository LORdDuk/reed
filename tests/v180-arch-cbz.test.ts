import { render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { buildReadingStatsBookTitles } from '../src/lib/bookCatalog';
import { getFormatBadge, isSupportedDocumentPath } from '../src/lib/formats';
import {
  keepOnlyOpenTab,
  loadInitialOpenTabs,
  MAX_OPEN_TABS,
  OPEN_TABS_STORAGE_KEY,
  persistOpenTabs,
  removeOpenTab,
  upsertOpenTab,
} from '../src/lib/tabSession';
import type { OpenDocumentTab, WorkspaceSnapshot } from '../src/lib/types';

vi.mock('../src/lib/api', () => ({
  getBookCover: vi.fn().mockResolvedValue({ dataUrl: 'data:image/png;base64,AAAA' }),
}));

import { getBookCover } from '../src/lib/api';
import LibraryHome from '../src/lib/components/LibraryHome.svelte';

function createMemoryStorage() {
  const store = new Map<string, string>();
  return {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => {
      store.set(key, value);
    },
  };
}

describe('v1.8.0 extracted helpers and CBZ support', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('manages open tab session state with caps, dedup, and adjacent fallback', () => {
    const storage = createMemoryStorage();
    const tabA: OpenDocumentTab = { path: 'C:\\vault\\a.md', title: 'A', fileName: 'a.md', format: 'markdown' };
    const tabB: OpenDocumentTab = { path: 'C:\\vault\\b.pdf', title: 'B', fileName: 'b.pdf', format: 'pdf' };
    const tabC: OpenDocumentTab = { path: 'C:\\vault\\c.cbz', title: 'C', fileName: 'c.cbz', format: 'cbz' };

    expect(loadInitialOpenTabs(storage)).toEqual([]);
    let tabs = upsertOpenTab([], tabA)!;
    tabs = upsertOpenTab(tabs, tabB)!;
    tabs = upsertOpenTab(tabs, tabC)!;
    expect(upsertOpenTab(tabs, { ...tabB })).toBeNull();
    const renamedB = upsertOpenTab(tabs, { ...tabB, title: 'B2' })!;
    expect(renamedB[1].title).toBe('B2');

    persistOpenTabs(renamedB, storage);
    expect(storage.getItem(OPEN_TABS_STORAGE_KEY)).toBeTruthy();
    expect(loadInitialOpenTabs(storage)).toHaveLength(3);

    const closedActive = removeOpenTab(renamedB, 'c:/vault/b.pdf', 'C:\\vault\\b.pdf');
    expect(closedActive.changed).toBe(true);
    expect(closedActive.tabs.map((t) => t.fileName)).toEqual(['a.md', 'c.cbz']);
    expect(closedActive.nextActivePath).toBe('C:\\vault\\c.cbz');

    const kept = keepOnlyOpenTab(renamedB, 'c:/vault/c.cbz');
    expect(kept).toEqual([tabC]);

    let many: OpenDocumentTab[] = [];
    for (let i = 0; i < MAX_OPEN_TABS + 4; i++) {
      many = upsertOpenTab(many, {
        path: `C:\\vault\\doc-${i}.md`,
        title: `Doc ${i}`,
        fileName: `doc-${i}.md`,
        format: 'markdown',
      })!;
    }
    expect(many).toHaveLength(MAX_OPEN_TABS);
    expect(many[0].fileName).toBe('doc-4.md');
  });

  it('normalizes paths and lets custom metadata override recent titles in book catalog', () => {
    const titles = buildReadingStatsBookTitles(
      [
        {
          path: 'C:\\Books\\Guide.MD',
          title: 'Raw Title',
          fileName: 'Guide.MD',
          lastOpenedAt: 100,
        },
      ],
      {
        'c:/books/guide.md': { title: 'Custom Title' },
      },
    );
    expect(titles['c:/books/guide.md']).toBe('Custom Title');
  });

  it('surfaces CBZ comic archives with CBZ chip and requests cover extraction', async () => {
    expect(getFormatBadge('cbz', 'vol-1.CBZ')).toEqual({ label: 'CBZ', tone: 'is-cbz' });
    expect(isSupportedDocumentPath('comics/chapter-1.cbz')).toBe(true);

    const workspace: WorkspaceSnapshot = {
      kind: 'folder',
      rootPath: 'C:\\comics',
      displayName: 'Comics',
      fileCount: 1,
      truncated: false,
      initialFile: 'C:\\comics\\vol1.cbz',
      tree: [
        {
          name: 'vol1.cbz',
          path: 'C:\\comics\\vol1.cbz',
          isDir: false,
          format: 'cbz',
          children: [],
        },
      ],
    };

    render(LibraryHome, {
      props: {
        workspaces: [workspace],
        recentFiles: [],
        favoriteFiles: [],
        readingProgress: {},
        bookTags: {},
        bookMetadata: {},
        samplesAvailable: false,
        loading: false,
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onBrowseFile: vi.fn(),
        onBrowseFolder: vi.fn(),
        onOpenSample: vi.fn(),
        onOpenRecent: vi.fn(),
        onOpenFavorite: vi.fn(),
        onOpenWorkspaceFile: vi.fn(),
        onToggleFavorite: vi.fn(),
        onRemoveRecent: vi.fn(),
        onPruneRecent: vi.fn(),
        onClearRecent: vi.fn(),
        onRemoveLibraryItem: vi.fn(),
        onBatchRemoveItems: vi.fn(),
        onClearLibraryRecords: vi.fn(),
        onAddToShelf: vi.fn(),
        onResetReadingPosition: vi.fn(),
        onUpdateBookTags: vi.fn(),
        onUpdateBookMeta: vi.fn(),
        onBatchUpdateTags: vi.fn(),
        onOpenSearch: vi.fn(),
        onOpenAnnotations: vi.fn(),
        onOpenStats: vi.fn(),
        onOpenSettings: vi.fn(),
        onCloseWorkspace: vi.fn(),
        onResumeReading: vi.fn(),
        hasActiveDocument: false,
      },
    });

    expect(screen.getAllByText('CBZ').length).toBeGreaterThanOrEqual(1);
    await waitFor(() => {
      expect(getBookCover).toHaveBeenCalledWith('C:\\comics\\vol1.cbz');
    });
  });
});
