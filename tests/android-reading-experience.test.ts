import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import * as api from '../src/lib/api';
import MobileChrome from '../src/lib/components/MobileChrome.svelte';
import MobileKnowledgePanel from '../src/lib/components/MobileKnowledgePanel.svelte';
import MobileLibraryView from '../src/lib/mobile/MobileLibraryView.svelte';
import type { Annotation, GlobalAnnotationsResponse, SearchHit, WorkspaceSnapshot } from '../src/lib/types';

function toolbar() {
  return {
    title: '雾中来信', hasDocument: true, visible: true, activeSheet: null,
    progress: 0.4, onSeekProgress: vi.fn(), onOpenSheet: vi.fn(), onOpenFind: vi.fn(),
    onToggleFavorite: vi.fn(), onToggleReadingLayout: vi.fn(), onPdfPage: vi.fn(),
    onPdfAction: vi.fn(), onNextSection: vi.fn(), canNextSection: true,
  };
}

describe('Mobile reader controls', () => {
  it('distinguishes chapter progress from the book total and seeks within the chapter', async () => {
    const props = toolbar();
    render(MobileChrome, { props: {
      ...props,
      section: { index: 7, total: 20, title: '雨夜', hasPrev: true, hasNext: true },
    } });
    expect(screen.getByText('第 8 / 20 章')).toBeTruthy();
    expect(screen.getByText('本章 40%').parentElement).toBe(screen.getByLabelText('本章进度').parentElement);
    expect(screen.getByText('全书 37%')).toBeTruthy();
    await fireEvent.input(screen.getByLabelText('本章进度'), { target: { value: '75' } });
    expect(props.onSeekProgress).toHaveBeenCalledWith(0.75);
    expect(props.onPdfPage).not.toHaveBeenCalled();
  });

  it('keeps progress in the slider row and all four actions accessible in compact mode', async () => {
    const props = toolbar();
    const { rerender } = render(MobileChrome, { props: {
      ...props, onNextSection: undefined, annotationCount: 265,
    } });
    const slider = screen.getByLabelText('阅读进度');
    expect(screen.getByText('全文 40%').parentElement).toBe(slider.parentElement);
    expect(screen.getByText('99+').getAttribute('aria-hidden')).toBe('true');
    for (const [name, action] of [['目录', 'toc'], ['批注(265)', 'annotations'], ['排版', 'appearance']]) {
      await fireEvent.click(screen.getByRole('button', { name }));
      expect(props.onOpenSheet).toHaveBeenLastCalledWith(action);
    }
    await fireEvent.click(screen.getByRole('button', { name: '滚动' }));
    expect(props.onToggleReadingLayout).toHaveBeenCalledOnce();
    await fireEvent.input(slider, { target: { value: '95' } });
    expect(props.onSeekProgress).toHaveBeenCalledWith(0.95);
    await rerender({ visible: false });
    expect(screen.queryByLabelText('移动端阅读底栏')).toBeNull();
  });

  it('keeps chapter navigation named and distinct from the local slider in long serials', async () => {
    const props = toolbar();
    const onPrevSection = vi.fn();
    render(MobileChrome, { props: {
      ...props, onPrevSection, canPrevSection: true, canNextSection: false,
      section: { index: 2999, total: 3000, title: '尾声', hasPrev: true, hasNext: false },
    } });
    expect(screen.getByText('第 3000 / 3000 章')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: '上一章' }));
    expect(onPrevSection).toHaveBeenCalledOnce();
    expect((screen.getByRole('button', { name: '下一章' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByLabelText('本章进度').getAttribute('aria-valuetext')).toBe('40%');
  });

  it('shares one paginated strip with exact page seeking, turning and chapter jumps', async () => {
    const props = toolbar();
    const onStepPage = vi.fn();
    const onPrevSection = vi.fn();
    const { rerender } = render(MobileChrome, { props: {
      ...props, onStepPage, onPrevSection, canPrevSection: true, readingLayout: 'paged',
      pages: { page: 20, total: 251 },
      section: { index: 5, total: 12, title: '雨后', hasPrev: true, hasNext: true },
    } });
    const slider = screen.getByLabelText('本章页码') as HTMLInputElement;
    expect([slider.min, slider.max, slider.value]).toEqual(['1', '251', '20']);
    expect(screen.getByText('第 20 / 251 页').parentElement).toBe(slider.parentElement);
    expect(screen.getByText('全书 42%')).toBeTruthy();
    await fireEvent.input(slider, { target: { value: '176' } });
    expect(props.onSeekProgress).toHaveBeenCalledWith(0.7);
    await fireEvent.click(screen.getByRole('button', { name: '上一页' }));
    await fireEvent.click(screen.getByRole('button', { name: '下一页' }));
    expect(onStepPage.mock.calls).toEqual([[-1], [1]]);
    expect(props.onNextSection).not.toHaveBeenCalled();
    await rerender({ pages: { page: 251, total: 251 } });
    expect(screen.getByText('全书 50%')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: '下一章' }));
    expect(onStepPage).toHaveBeenLastCalledWith(1);
    await rerender({ pages: { page: 20, total: 251 }, activeSheet: 'more' });
    await fireEvent.click(screen.getByRole('button', { name: '上一章' }));
    expect(onPrevSection).toHaveBeenCalledOnce();
    expect(props.onOpenSheet).toHaveBeenCalledWith(null);
    await rerender({ activeSheet: null, pages: { page: 1, total: 1 } });
    expect(slider.disabled).toBe(true);
  });

  it('keeps the thumb and announced page in sync when the page count arrives after the position', async () => {
    const props = toolbar();
    const view = render(MobileChrome, { props: { ...props, pdf: { page: 8, total: 0 } } });
    const slider = screen.getByLabelText('PDF 页码') as HTMLInputElement;
    expect(slider.disabled).toBe(true);
    expect(slider.getAttribute('aria-valuetext')).toBe('正在读取页数…');
    for (const [page, total, displayed] of [[8, 12, 8], [173, 350, 173], [173, 3, 3], [173, 350, 173]]) {
      await view.rerender({ pdf: { page, total } });
      expect(slider.valueAsNumber).toBe(displayed);
      expect(slider.getAttribute('aria-valuetext')).toBe(`第 ${displayed} 页`);
      expect(screen.getByText(`第 ${displayed} / ${total} 页`)).toBeTruthy();
    }
    expect(props.onPdfPage).not.toHaveBeenCalled();
    view.unmount();
  });

  it('addresses every PDF page directly, including documents longer than 100 pages', async () => {
    const props = toolbar();
    const { rerender } = render(MobileChrome, { props: { ...props, pdf: { page: 42, total: 350 } } });
    expect(screen.getByText('第 42 / 350 页')).toBeTruthy();
    const range = screen.getByLabelText('PDF 页码') as HTMLInputElement;
    expect([range.min, range.max, range.value]).toEqual(['1', '350', '42']);
    await fireEvent.input(range, { target: { value: '173' } });
    expect(props.onPdfPage).toHaveBeenCalledWith(173);
    expect(props.onSeekProgress).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByRole('button', { name: '下一页' }));
    expect(props.onNextSection).toHaveBeenCalledOnce();
    await fireEvent.click(screen.getByText('缩略图'));
    expect(props.onPdfAction).toHaveBeenCalledWith('thumbs');
    await fireEvent.click(screen.getByText('缩放'));
    expect(props.onOpenSheet).toHaveBeenCalledWith('appearance');
    await rerender({
      activeSheet: 'appearance',
      pdf: {
        page: 173, total: 350,
        controls: { zoom: 125, filter: '原色', canDual: false, active: { crop: true } },
      },
    });
    expect(screen.getByText('缩放与页面 · 125%')).toBeTruthy();
    expect(screen.getByText('切换裁白边').getAttribute('aria-pressed')).toBe('true');
    expect(screen.queryByText('切换双页')).toBeNull();
    await fireEvent.click(screen.getByRole('button', { name: '放大' }));
    expect(props.onPdfAction).toHaveBeenCalledWith('in');
    // Repeatable tools keep the sheet open so users can adjust continuously.
    expect(props.onOpenSheet).toHaveBeenCalledTimes(1);
    await fireEvent.click(screen.getByRole('button', { name: '适合宽度' }));
    expect(props.onPdfAction).toHaveBeenCalledWith('width');
    expect(props.onOpenSheet).toHaveBeenLastCalledWith(null);
    await rerender({ activeSheet: null, pdf: { page: 1, total: 1 } });
    expect(range.disabled).toBe(true);
  });

  it('keeps full reading settings accessible via a second tab in PDF mode', async () => {
    const props = toolbar();
    const appearanceSheet = createRawSnippet(() => ({
      render: () => '<div data-testid="pdf-reader-settings">亮度与常亮</div>',
    }));
    render(MobileChrome, {
      props: {
        ...props,
        activeSheet: 'appearance',
        pdf: {
          page: 3,
          total: 20,
          controls: { zoom: 100, filter: '原色', canDual: false, active: {} },
        },
        appearanceSheet,
      },
    });
    expect(screen.getByRole('tab', { name: '缩放与页面' }).getAttribute('aria-selected')).toBe('true');
    expect(screen.queryByTestId('pdf-reader-settings')).toBeNull();
    await fireEvent.click(screen.getByRole('tab', { name: '阅读设置' }));
    expect(screen.getByRole('tab', { name: '阅读设置' }).getAttribute('aria-selected')).toBe('true');
    expect(screen.getByTestId('pdf-reader-settings')).toBeTruthy();
  });

  it('renders the continue-reading illustration inline so dark mode follows .mobile-dark', () => {
    const ws: WorkspaceSnapshot = {
      rootPath: '/books',
      displayName: '书库',
      kind: 'folder',
      fileCount: 1,
      truncated: false,
      initialFile: null,
      tree: [
        {
          name: 'demo.md',
          path: '/books/demo.md',
          isDir: false,
          format: 'markdown',
          modifiedAt: 1700000200,
          children: [],
        },
      ],
    };
    const { container } = render(MobileLibraryView, {
      props: {
        mode: 'shelf',
        workspaces: [ws],
        recentFiles: [],
        favoriteFiles: [],
        readingProgress: { '/books/demo.md': 0.4 },
        samplesAvailable: false,
        onOpenFile: vi.fn(),
        onOpenFolder: vi.fn(),
        onOpenSamples: vi.fn(),
        onOpenBook: vi.fn(),
      },
    });
    const svg = container.querySelector('.ml-continue-card svg.ml-resume-art');
    expect(svg).toBeTruthy();
    expect(svg?.querySelector('.sky')).toBeNull();
  });
});

function knowledge() {
  return {
    shelfCount: 2, onOpenWorkspaceSearch: vi.fn(), onOpenGlobalAnnotations: vi.fn(),
    onOpenReadingStats: vi.fn(), onJumpToAnnotation: vi.fn(), onSelectHit: vi.fn(), onMessage: vi.fn(),
  };
}

function note(exact: string, updatedAt: number): Annotation {
  return {
    id: String(updatedAt), color: 'green', createdAt: 1, updatedAt, note: '',
    anchor: { exact, prefix: '', suffix: '', sourceLine: 42, sectionIndex: 7 },
  };
}

const notes: GlobalAnnotationsResponse = {
  totalDocuments: 2, totalAnnotations: 3,
  groups: [
    { docPath: '/a.md', docTitle: '甲', fileName: 'a.md', storageSource: 'local',
      annotations: [note('最新摘录', 3), note('较早摘录', 1)] },
    { docPath: '/b.pdf', docTitle: '乙', fileName: 'b.pdf', storageSource: 'local',
      annotations: [note('另一篇摘录', 2)] },
  ],
};

describe('Mobile knowledge', () => {
  it('ranks excerpts across books, forwards exact anchors and exports all notes', async () => {
    const props = knowledge();
    vi.spyOn(api, 'listAllAnnotations').mockResolvedValue(notes);
    const save = vi.spyOn(api, 'saveAllAnnotationsMarkdown').mockResolvedValue('notes.md');
    render(MobileKnowledgePanel, { props });
    await screen.findByText('最新摘录');
    expect(screen.getByText('第 8 章')).toBeTruthy();
    expect(screen.getByText('第 42 页')).toBeTruthy();
    expect(screen.queryByText('较早摘录')).toBeNull();
    await fireEvent.click(screen.getByText('另一篇摘录'));
    expect(props.onJumpToAnnotation).toHaveBeenCalledWith('/b.pdf', notes.groups[1].annotations[0]);
    await fireEvent.click(screen.getByLabelText('导出全部批注为 Markdown'));
    expect(save).toHaveBeenCalledWith(null, null);
    expect(props.onMessage).toHaveBeenCalledWith('已导出全部批注');
  });

  it('keeps the query on scope changes and ignores responses for an earlier scope', async () => {
    let finishNotes!: (response: GlobalAnnotationsResponse) => void;
    const list = vi.spyOn(api, 'listAllAnnotations').mockImplementation(() =>
      new Promise((resolve) => { finishNotes = resolve; }),
    );
    const hit: SearchHit = {
      path: '/a.md', fileName: 'a.md', title: '甲', format: 'markdown', line: 4,
      snippet: '窗外的雨', snippetBefore: '窗外的', snippetMatch: '雨', snippetAfter: '',
    };
    const search = vi.spyOn(api, 'searchWorkspace').mockResolvedValue({
      query: '雨', totalHits: 1, matchedFiles: 1, searchedFiles: 2, skippedPdfFiles: 0,
      skippedLargeFiles: 0, truncated: false, elapsedMs: 10,
      groups: [{ ...hit, workspaceRoot: '/', workspaceName: '书', relativePath: 'a.md',
        totalMatches: 1, hits: [hit] }],
    });
    const props = knowledge();
    render(MobileKnowledgePanel, { props: { ...props, query: '雨' } });
    await waitFor(() => expect(list).toHaveBeenCalledWith(null, '雨'));
    await fireEvent.click(screen.getByText('正文'));
    const mark = await screen.findByText('雨');
    expect(search).toHaveBeenCalledWith({ query: '雨', limit: 20, request: { id: expect.any(String) } });
    finishNotes(notes);
    await fireEvent.click(mark);
    expect(props.onSelectHit).toHaveBeenCalledWith(hit, '雨');
    expect(screen.queryByText('最新摘录')).toBeNull();
    await fireEvent.click(screen.getByText(/高级检索/));
    expect(props.onOpenWorkspaceSearch).toHaveBeenCalledWith('雨');

    search.mockResolvedValueOnce({
      query: '雪', totalHits: 0, matchedFiles: 0, searchedFiles: 12, skippedPdfFiles: 2,
      skippedLargeFiles: 3, truncated: true, truncationReasons: ['byteLimit'], elapsedMs: 20,
      groups: [],
    });
    await fireEvent.input(screen.getByLabelText('搜索批注或正文'), { target: { value: '雪' } });
    expect(screen.queryByText('雨')).toBeNull();
    expect(screen.getByRole('status').textContent).toContain('正在查找');
    await screen.findByText(/已扫描 12 个文件/);
    const summary = screen.getByRole('status').textContent;
    expect(summary).toContain('读取量上限');
    expect(summary).toContain('跳过 2 个无法提取文本的 PDF');
    expect(summary).toContain('跳过 3 个过大文件');
    expect(summary).not.toContain('结果上限');
    expect(props.onSelectHit).toHaveBeenCalledTimes(1);
  });
});
