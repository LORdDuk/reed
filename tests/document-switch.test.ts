import { beforeEach, expect, it, vi } from 'vitest';
import { readMarkdownFile } from '../src/lib/api';
import { switchDocument } from '../src/lib/reader/documentSwitch';
import { createReconnectGuard } from '../src/lib/reader/reconnectGuard';
import type { RenderedDocument } from '../src/lib/types';

vi.mock('../src/lib/api', () => ({
  openRecentFile: vi.fn(), openFavoriteFile: vi.fn(), readMarkdownFile: vi.fn(),
}));

const doc = { path: 'book.md', title: 'old', format: 'markdown' } as RenderedDocument;
const result = {
  document: doc, position: null, recentFiles: [],
  workspace: {
    kind: 'single-file' as const, rootPath: 'book.md', displayName: 'book.md',
    initialFile: doc.path, tree: [], fileCount: 1, truncated: false,
  },
};

function session() {
  return {
    start: vi.fn(() => 7), current: vi.fn((seq: number) => seq === 7), epoch: () => 2,
    flush: vi.fn(async () => null), allowReopen: vi.fn(async () => true),
    apply: vi.fn(), fail: vi.fn(), finish: vi.fn(),
  };
}

beforeEach(() => {
  vi.mocked(readMarkdownFile).mockReset().mockResolvedValue(result);
});

it.each(['before', 'flush', 'read', 'prompt', 'error', 'newer-navigation'])(
  'guards every document switch boundary when Continue expires at %s',
  async phase => {
    let current = phase !== 'before';
    const host = session();
    host.flush.mockImplementationOnce(async () => {
      if (phase === 'flush') current = false;
      return null;
    });
    vi.mocked(readMarkdownFile).mockImplementationOnce(async () => {
      if (phase === 'newer-navigation') host.current.mockReturnValue(false);
      if (phase === 'read' || phase === 'error') current = false;
      if (phase === 'error') throw new Error('stale read');
      return result;
    });
    host.allowReopen.mockImplementationOnce(async () => {
      if (phase === 'prompt') current = false;
      return true;
    });
    expect(await switchDocument(host, 'workspace', 'book.md', () => current)).toBe(false);
    expect(host.start).toHaveBeenCalledTimes(phase === 'before' ? 0 : 1);
    expect(readMarkdownFile).toHaveBeenCalledTimes(['before', 'flush'].includes(phase) ? 0 : 1);
    expect(host.allowReopen).toHaveBeenCalledTimes(phase === 'prompt' ? 1 : 0);
    expect(host.apply).not.toHaveBeenCalled();
    expect(host.fail).not.toHaveBeenCalled();
    expect(host.finish).toHaveBeenCalledTimes(['before', 'newer-navigation'].includes(phase) ? 0 : 1);
  },
);

it('does not invalidate annotation state after a stale reconnect confirmation', async () => {
  const reader = {
    active: doc, navigation: 7, hasRecords: true, inReader: false,
    invalidateSidecars: vi.fn(), showPrompt: vi.fn(),
  };
  const guard = createReconnectGuard(reader);
  guard.markStale(doc);
  let current = true;
  const pending = guard.allowReopen({ ...doc, title: 'replacement' }, null, 7, () => current);
  expect(reader.showPrompt).toHaveBeenCalledWith({ before: doc.title, after: 'replacement' });
  current = false;
  guard.finishReconnect(true);
  expect(await pending).toBe(false);
  expect(reader.invalidateSidecars).not.toHaveBeenCalled();
});
