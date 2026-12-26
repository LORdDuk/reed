import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { sanitizeRenderedHtml } from '../src/lib/htmlSanitizer';

vi.mock('../src/lib/api', () => ({
  listAllAnnotations: vi.fn().mockResolvedValue({
    groups: [],
    totalDocuments: 0,
    totalAnnotations: 0,
  }),
  exportAllAnnotationsMarkdown: vi.fn().mockResolvedValue(''),
  saveAllAnnotationsMarkdown: vi.fn().mockResolvedValue(null),
}));

import { listAllAnnotations } from '../src/lib/api';
import GlobalAnnotationsModal from '../src/lib/components/GlobalAnnotationsModal.svelte';
import ReadingStatsModal from '../src/lib/components/ReadingStatsModal.svelte';
import WikilinkPreviewPopover from '../src/lib/components/WikilinkPreviewPopover.svelte';

describe('v1.8.0 audit fixes regression tests', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('strips inline styles bypassing position/url guards via CSS comments, var(), or image-set()', () => {
    const cases = [
      '<div style="position:/*x*/fixed;inset:0;z-index:9999">x</div>',
      '<div style="--p:fixed;position:var(--p)">x</div>',
      '<div style="background-image:image-set(\'https://evil.example/a.png\' 1x)">x</div>',
      '<div style="position: var(--x)">x</div>',
    ];
    for (const html of cases) {
      const sanitized = sanitizeRenderedHtml(html);
      expect(sanitized).not.toMatch(/style\s*=/i);
    }
    const safe = sanitizeRenderedHtml('<span style="color: #333; font-weight: bold">ok</span>');
    expect(safe).toMatch(/style=/i);
  });

  it('fires listAllAnnotations once per filter/query change and restores focus on close', async () => {
    const opener = document.createElement('button');
    opener.textContent = 'Open';
    document.body.appendChild(opener);
    opener.focus();

    const onClose = vi.fn();
    const { unmount } = render(GlobalAnnotationsModal, {
      props: {
        open: true,
        onClose,
        onJumpToAnnotation: vi.fn(),
      },
    });

    await waitFor(() => expect(listAllAnnotations).toHaveBeenCalledTimes(1));

    const input = screen.getByLabelText('搜索全部批注');
    await fireEvent.input(input, { target: { value: 'cache' } });
    await waitFor(() => expect(listAllAnnotations).toHaveBeenCalledTimes(2));

    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);

    unmount();
    expect(document.activeElement).toBe(opener);
    opener.remove();
  });

  it('traps Tab and restores focus in ReadingStatsModal', async () => {
    const opener = document.createElement('button');
    opener.textContent = 'Stats';
    document.body.appendChild(opener);
    opener.focus();

    const { unmount } = render(ReadingStatsModal, {
      props: {
        open: true,
        readingStats: { totalSeconds: 120, dailySeconds: {}, documentSeconds: {} },
        onClose: vi.fn(),
      },
    });

    const closeBtn = await screen.findByLabelText('关闭阅读统计');
    await waitFor(() => expect(document.activeElement).toBe(closeBtn));

    const tabEvt = new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, cancelable: true });
    window.dispatchEvent(tabEvt);
    expect(tabEvt.defaultPrevented).toBe(true);

    unmount();
    expect(document.activeElement).toBe(opener);
    opener.remove();
  });

  it('dismisses WikilinkPreviewPopover on window Escape even when unfocused', async () => {
    const onClose = vi.fn();
    render(WikilinkPreviewPopover, {
      props: {
        open: true,
        preview: {
          targetPath: 'C:\\vault\\note.md',
          title: 'Note',
          fileName: 'note.md',
          excerpt: 'Excerpt',
          fragment: null,
          blockId: null,
          format: 'markdown',
        },
        anchorRect: new DOMRect(100, 100, 80, 20),
        onOpenTarget: vi.fn(),
        onClose,
      },
    });

    expect(document.querySelector('[data-popover-layer="wikilink-preview"]')).toBeTruthy();
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
