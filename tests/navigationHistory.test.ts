import { describe, expect, it } from 'vitest';
import {
  NavigationHistory,
  checkpointToReadingPosition,
  type HistoryCheckpoint,
} from '../src/lib/navigationHistory';

function cp(
  path: string,
  scrollTop = 0,
  scrollRatio = 0,
  headingId: string | null = null,
): HistoryCheckpoint {
  return { path, sectionIndex: 0, headingId, scrollTop, scrollRatio };
}

describe('NavigationHistory', () => {
  it('supports push, deduplication, back, forward, and clearing forward on push', () => {
    const history = new NavigationHistory();
    expect(history.canGoBack()).toBe(false);
    expect(history.canGoForward()).toBe(false);

    history.push(cp('C:\\docs\\a.md', 100, 0.2, 'intro'));
    // Within scroll tolerance (24px) & same heading -> deduplicated
    history.push(cp('c:/docs/a.md', 110, 0.201, 'intro'));
    history.push(cp('C:\\docs\\b.md', 400, 0.5, 'sec-2'));
    expect(history.snapshot().backStack).toHaveLength(2);

    const back1 = history.goBack(cp('C:\\docs\\c.md', 800, 0.9, 'end'));
    expect(back1?.path).toBe('C:\\docs\\b.md');
    expect(history.canGoForward()).toBe(true);

    const fwd1 = history.goForward(back1);
    expect(fwd1?.path).toBe('C:\\docs\\c.md');

    history.goBack(fwd1);
    history.push(cp('C:\\docs\\d.md', 0, 0, null));
    expect(history.canGoForward()).toBe(false);
  });

  it('keeps Android navigation independent for files differing only in case', () => {
    const history = new NavigationHistory();
    history.push(cp('/storage/Book.md', 10, 0.1));
    history.push(cp('/storage/book.md', 10, 0.1));
    expect(history.snapshot().backStack).toHaveLength(2);
    history.removePath('/storage/book.md');
    expect(history.snapshot().backStack.map((entry) => entry.path)).toEqual(['/storage/Book.md']);
  });

  it('renames and removes Windows paths case-insensitively and under root', () => {
    const history = new NavigationHistory();
    history.push(cp('D:\\Vault\\sub\\note.md', 10, 0.1));
    history.push(cp('D:\\Vault\\other.md', 20, 0.2));
    history.push(cp('D:\\External\\keep.md', 30, 0.3));

    history.renamePath('d:/vault/sub/note.md', 'D:\\Vault\\sub\\renamed.md');
    expect(history.snapshot().backStack[0].path).toBe('D:\\Vault\\sub\\renamed.md');

    history.removePath('D:\\VAULT\\OTHER.MD');
    expect(history.snapshot().backStack).toHaveLength(2);

    history.removeUnderRoot('d:\\vault\\');
    const remaining = history.snapshot().backStack;
    expect(remaining).toHaveLength(1);
    expect(remaining[0].path).toBe('D:\\External\\keep.md');
  });

  it('restores snapshots and converts checkpoints to reading positions', () => {
    const history = new NavigationHistory();
    history.push(cp('C:\\a.md', 120, 0.3, 'h1'));
    const snap = history.snapshot();
    history.clear();
    expect(history.canGoBack()).toBe(false);

    history.restore(snap);
    expect(history.canGoBack()).toBe(true);

    const pos = checkpointToReadingPosition({
      path: 'C:\\a.md',
      sectionIndex: 2,
      headingId: 'p-3',
      scrollTop: 550,
      scrollRatio: 0.42,
      pageOffsetRatio: 0.65,
    });
    expect(pos.sectionIndex).toBe(2);
    expect(pos.activeHeadingId).toBe('p-3');
    expect(pos.pageOffsetRatio).toBe(0.65);
  });
});
