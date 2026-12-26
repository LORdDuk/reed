import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import TabBar from '../src/lib/components/TabBar.svelte';
import * as WikilinkPreviewModule from '../src/lib/components/WikilinkPreviewPopover.svelte';
import type { OpenDocumentTab, WikilinkPreview } from '../src/lib/types';

const WikilinkPreviewPopover = WikilinkPreviewModule.default;
const { clampPreviewPosition } = WikilinkPreviewModule as unknown as {
  clampPreviewPosition: (
    anchorRect: Pick<DOMRect, 'left' | 'top' | 'bottom' | 'right'>,
    viewportW: number,
    viewportH: number,
    boxW?: number,
    boxH?: number,
  ) => { x: number; y: number };
};

describe('v1.7.0 TabBar', () => {
  const sampleTabs: OpenDocumentTab[] = [
    { path: 'C:\\vault\\a.md', title: '文档 A', fileName: 'a.md', format: 'markdown' },
    { path: 'C:\\vault\\b.pdf', title: '论文 B', fileName: 'b.pdf', format: 'pdf' },
    { path: 'C:\\vault\\c.epub', title: '电子书 C', fileName: 'c.epub', format: 'epub' },
  ];

  it('renders open tabs, marks active tab, and fires select/close/closeOthers callbacks', async () => {
    const onSelectTab = vi.fn();
    const onCloseTab = vi.fn();
    const onCloseOtherTabs = vi.fn();

    render(TabBar, {
      props: {
        tabs: sampleTabs,
        activePath: 'c:\\vault\\b.pdf',
        onSelectTab,
        onCloseTab,
        onCloseOtherTabs,
      },
    });

    const tabs = screen.getAllByRole('tab');
    expect(tabs).toHaveLength(3);
    expect(tabs[0].getAttribute('aria-selected')).toBe('false');
    expect(tabs[1].getAttribute('aria-selected')).toBe('true');

    await fireEvent.click(tabs[0]);
    expect(onSelectTab).toHaveBeenCalledWith('C:\\vault\\a.md');

    const closeBtn = screen.getByRole('button', { name: '关闭标签 论文 B' });
    await fireEvent.click(closeBtn);
    expect(onCloseTab).toHaveBeenCalledWith('C:\\vault\\b.pdf');

    const closeOthers = screen.getByRole('button', { name: '关闭其他' });
    await fireEvent.click(closeOthers);
    expect(onCloseOtherTabs).toHaveBeenCalledWith('c:\\vault\\b.pdf');
  });

  it('closes tab on middle click (button === 1)', async () => {
    const onCloseTab = vi.fn();
    render(TabBar, {
      props: {
        tabs: sampleTabs.slice(0, 2),
        activePath: sampleTabs[0].path,
        onSelectTab: vi.fn(),
        onCloseTab,
      },
    });

    const firstTabWrap = screen.getAllByRole('tab')[0].closest('.reed-tab')!;
    await fireEvent(
      firstTabWrap,
      new MouseEvent('auxclick', { button: 1, bubbles: true, cancelable: true }),
    );
    expect(onCloseTab).toHaveBeenCalledWith('C:\\vault\\a.md');
    expect(screen.queryByRole('button', { name: '关闭其他' })).toBeNull();
  });
});

describe('v1.7.0 WikilinkPreviewPopover', () => {
  it('clamps preview position cleanly inside viewport edges', () => {
    expect(
      clampPreviewPosition({ left: 100, top: 80, right: 180, bottom: 100 }, 1280, 720, 360, 240),
    ).toEqual({ x: 100, y: 108 });

    // Near bottom-right corner flips above anchor and clamps horizontally
    expect(
      clampPreviewPosition({ left: 1200, top: 650, right: 1260, bottom: 670 }, 1280, 720, 360, 240),
    ).toEqual({ x: 908, y: 402 });

    // Near left edge clamps to padding
    expect(
      clampPreviewPosition({ left: -20, top: 4, right: 40, bottom: 20 }, 800, 600, 360, 240),
    ).toEqual({ x: 12, y: 28 });
  });

  it('renders preview title, anchor badge, excerpt, and triggers onOpenTarget', async () => {
    const preview: WikilinkPreview = {
      targetPath: 'C:\\vault\\guide.md',
      title: '使用指南',
      fileName: 'guide.md',
      excerpt: '前缀缓存命中率是核心指标。',
      fragment: null,
      blockId: 'cache-tip',
      format: 'markdown',
    };
    const onOpenTarget = vi.fn();

    render(WikilinkPreviewPopover, {
      props: {
        open: true,
        preview,
        anchorRect: {
          left: 100,
          top: 120,
          right: 220,
          bottom: 140,
          width: 120,
          height: 20,
          x: 100,
          y: 120,
          toJSON: () => ({}),
        } as DOMRect,
        onOpenTarget,
        onClose: vi.fn(),
      },
    });

    expect(screen.getByRole('dialog', { name: '双链预览' })).toBeTruthy();
    expect(screen.getByText('使用指南')).toBeTruthy();
    expect(screen.getByText('^cache-tip')).toBeTruthy();
    expect(screen.getByText('前缀缓存命中率是核心指标。')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: '打开文档' }));
    expect(onOpenTarget).toHaveBeenCalledTimes(1);
  });
});
