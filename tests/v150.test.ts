import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import DictionaryPopover from '../src/lib/components/DictionaryPopover.svelte';
import ExternalLinkBar from '../src/lib/components/ExternalLinkBar.svelte';
import MarkdownView from '../src/lib/components/MarkdownView.svelte';
import PdfExtractDialog from '../src/lib/components/PdfExtractDialog.svelte';
import TocSidebar from '../src/lib/components/TocSidebar.svelte';
import { MAX_PDF_EXTRACT_PAGES, parsePdfPageRangeInput } from '../src/lib/pdfPageRange';
import type { BacklinkEntry, RenderedDocument, TocItem } from '../src/lib/types';

describe('parsePdfPageRangeInput', () => {
  it('parses single pages, ranges, CJK delimiters, deduplicates, and enforces limits', () => {
    expect(parsePdfPageRangeInput('1-3, 5，2-4; 8', 10)).toEqual({
      ok: true,
      pages: [1, 2, 3, 5, 4, 8],
      label: '1-8',
    });
    expect(parsePdfPageRangeInput('4～4', 10)).toEqual({
      ok: true,
      pages: [4],
      label: '4',
    });
    expect(parsePdfPageRangeInput('', 10).ok).toBe(false);
    expect(parsePdfPageRangeInput('0', 10).ok).toBe(false);
    expect(parsePdfPageRangeInput('11', 10).ok).toBe(false);
    expect(parsePdfPageRangeInput('5-2', 10).ok).toBe(false);
    expect(parsePdfPageRangeInput(`1-${MAX_PDF_EXTRACT_PAGES + 1}`, 100).ok).toBe(false);
  });
});

describe('TocSidebar.svelte v1.5.0 filter & backlinks', () => {
  const sampleToc: TocItem[] = [
    { id: 'intro', level: 1, title: '简介与目标', line: 1 },
    { id: 'arch', level: 2, title: '系统架构设计', line: 12 },
    { id: 'perf', level: 2, title: '性能与安全', line: 34 },
  ];
  const sampleBacklinks: BacklinkEntry[] = [
    {
      sourcePath: 'C:\\vault\\notes.md',
      sourceTitle: '学习笔记',
      sourceFileName: 'notes.md',
      workspaceRoot: 'C:\\vault',
      workspaceName: 'vault',
      relativePath: 'notes.md',
      line: 7,
      snippet: '参考 [[guide#arch|架构设计]]',
      linkKind: 'wikilink',
    },
  ];

  it('filters TOC headings by keyword, shows match count, and clears', async () => {
    render(TocSidebar, {
      props: {
        toc: sampleToc,
        activeHeadingId: null,
        documentPath: 'C:\\vault\\guide.md',
        backlinks: sampleBacklinks,
        onJump: vi.fn(),
      },
    });

    const filterInput = screen.getByLabelText('筛选目录') as HTMLInputElement;
    await fireEvent.input(filterInput, { target: { value: '架构' } });
    expect(screen.getByText('匹配 1 / 3')).toBeTruthy();
    expect(screen.getByRole('button', { name: '系统架构设计' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '简介与目标' })).toBeNull();

    await fireEvent.click(screen.getByLabelText('清空目录筛选'));
    expect(screen.getByRole('button', { name: '简介与目标' })).toBeTruthy();
  });

  it('renders backlinks and emits onOpenBacklink when clicked', async () => {
    const onOpenBacklink = vi.fn();
    render(TocSidebar, {
      props: {
        toc: sampleToc,
        activeHeadingId: null,
        documentPath: 'C:\\vault\\guide.md',
        backlinks: sampleBacklinks,
        onJump: vi.fn(),
        onOpenBacklink,
      },
    });

    const blBtn = screen.getByRole('button', { name: /学习笔记/ });
    await fireEvent.click(blBtn);
    expect(onOpenBacklink).toHaveBeenCalledWith(sampleBacklinks[0]);
  });
});

describe('DictionaryPopover.svelte', () => {
  it('shows configure CTA when unconfigured', async () => {
    const onConfigureDictionary = vi.fn();
    render(DictionaryPopover, {
      props: {
        open: true,
        x: 20,
        y: 20,
        query: 'reed',
        response: {
          configured: false,
          query: 'reed',
          entries: [],
          suggestions: [],
        },
        onClose: vi.fn(),
        onSearch: vi.fn(),
        onConfigureDictionary,
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: /导入本地离线词典/ }));
    expect(onConfigureDictionary).toHaveBeenCalledTimes(1);
  });

  it('renders entries, triggers save-as-annotation, and shows clickable suggestions on miss', async () => {
    const onSaveAsAnnotation = vi.fn();
    const onSearch = vi.fn();
    const entry = { word: 'serene', phonetic: '/səˈriːn/', definition: '宁静的\n平静的' };
    const { rerender } = render(DictionaryPopover, {
      props: {
        open: true,
        x: 20,
        y: 20,
        query: 'serene',
        canSaveAsAnnotation: true,
        response: {
          configured: true,
          dictionaryName: 'MiniDict',
          query: 'serene',
          entries: [entry],
          suggestions: [],
        },
        onClose: vi.fn(),
        onSearch,
        onConfigureDictionary: vi.fn(),
        onSaveAsAnnotation,
      },
    });

    expect(screen.getByText('serene')).toBeTruthy();
    expect(screen.getByText('/səˈriːn/')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: '存为批注' }));
    expect(onSaveAsAnnotation).toHaveBeenCalledWith(entry);

    await rerender({
      open: true,
      x: 20,
      y: 20,
      query: 'ser',
      canSaveAsAnnotation: false,
      response: {
        configured: true,
        dictionaryName: 'MiniDict',
        query: 'ser',
        entries: [],
        suggestions: ['serene', 'series'],
      },
      onClose: vi.fn(),
      onSearch,
      onConfigureDictionary: vi.fn(),
    });
    await fireEvent.click(screen.getByRole('button', { name: 'series' }));
    expect(onSearch).toHaveBeenCalledWith('series');
  });
});

describe('PdfExtractDialog.svelte', () => {
  it('validates custom ranges and submits extracted page parameters', async () => {
    const onExtract = vi.fn();
    render(PdfExtractDialog, {
      props: {
        open: true,
        docTitle: 'Manual',
        currentPage: 2,
        totalPages: 12,
        onClose: vi.fn(),
        onExtract,
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: '自定义范围' }));
    const input = screen.getByLabelText('自定义提取页码范围') as HTMLInputElement;
    await fireEvent.input(input, { target: { value: '99' } });
    expect((screen.getByRole('button', { name: '选择位置并导出' }) as HTMLButtonElement).disabled).toBe(true);

    await fireEvent.input(input, { target: { value: '1-3, 5' } });
    const submitBtn = screen.getByRole('button', { name: '选择位置并导出' }) as HTMLButtonElement;
    expect(submitBtn.disabled).toBe(false);
    await fireEvent.click(submitBtn);
    expect(onExtract).toHaveBeenCalledWith({
      pages: [1, 2, 3, 5],
      label: '1-5',
      scale: 3.0,
    });
  });
});

describe('ExternalLinkBar.svelte', () => {
  it('shows host confirmation, confirms open, and dismisses on Escape or close button', async () => {
    const onConfirm = vi.fn();
    const onDismiss = vi.fn();
    render(ExternalLinkBar, {
      props: {
        url: 'https://github.com/LORdDuk/reed',
        onConfirm,
        onDismiss,
      },
    });

    expect(screen.getByText(/即将前往 github\.com/)).toBeTruthy();
    expect(screen.getByText('https://github.com/LORdDuk/reed')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: '在浏览器打开' }));
    expect(onConfirm).toHaveBeenCalledWith('https://github.com/LORdDuk/reed');

    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(onDismiss).toHaveBeenCalledTimes(1);

    await fireEvent.click(screen.getByLabelText('取消并关闭链接提示'));
    expect(onDismiss).toHaveBeenCalledTimes(2);
  });
});

describe('MarkdownView.svelte Office formats (XLSX & PPTX)', () => {
  const baseProps = {
    initialPosition: null,
    theme: 'light' as const,
    onPositionChange: vi.fn(),
    onActiveHeadingChange: vi.fn(),
    onProgressChange: vi.fn(),
    onOpenFile: vi.fn(),
    onOpenFolder: vi.fn(),
    onOpenExternalUrl: vi.fn().mockResolvedValue(undefined),
  };

  it('renders XLSX sheet tabs, enables tabular toolbar, and delegates external links', async () => {
    const onSelectSection = vi.fn();
    const onRequestExternalUrl = vi.fn();
    const doc: RenderedDocument = {
      path: 'C:/docs/report.xlsx',
      fileName: 'report.xlsx',
      title: 'report',
      format: 'xlsx',
      dialect: { id: 'xlsx', name: 'Excel · XLSX', rawHtmlPolicy: 'omit', extensions: ['xlsx'] },
      html: [
        '<div id="xlsx-sec-0" class="tabular-section-anchor"></div>',
        '<nav class="reed-xlsx-sheets"><a class="reed-xlsx-sheet-tab is-active" href="#xlsx-sec-0">Sheet1</a><a class="reed-xlsx-sheet-tab" href="#reed-epub-sec:1:xlsx-sec-1">Sheet2</a></nav>',
        '<div class="reed-tabular-meta">XLSX · Sheet1 · 共 2 行数据 · 2 列</div>',
        '<div class="reed-tabular-wrap"><table class="reed-tabular-table"><thead><tr><th class="reed-row-num">#</th><th data-col-index="0">Name</th><th data-col-index="1">Site</th></tr></thead><tbody>',
        '<tr data-row-index="0"><td class="reed-row-num">2</td><td data-col-index="0">Reed</td><td data-col-index="1"><a href="https://github.com/LORdDuk/reed">Repo</a></td></tr>',
        '<tr data-row-index="1"><td class="reed-row-num">3</td><td data-col-index="0" colspan="2" data-col-span="2">MergedBanner</td></tr>',
        '</tbody></table></div>',
      ].join('\n'),
      toc: [
        { id: 'xlsx-sec-0', level: 1, title: 'Sheet1', line: 1, sectionIndex: 0 },
        { id: 'xlsx-sec-1', level: 1, title: 'Sheet2', line: 1, sectionIndex: 1 },
      ],
      stats: { lines: 3, words: 4, chars: 20 },
      section: { index: 0, total: 2, title: 'Sheet1', hasPrev: false, hasNext: true },
    };

    render(MarkdownView, {
      props: { ...baseProps, document: doc, onSelectSection, onRequestExternalUrl },
    });

    expect(screen.getByRole('toolbar', { name: '表格排序与筛选' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('link', { name: 'Sheet2' }));
    expect(onSelectSection).toHaveBeenCalledWith(1, 'xlsx-sec-1');

    await fireEvent.click(screen.getByRole('link', { name: 'Repo' }));
    expect(onRequestExternalUrl).toHaveBeenCalledWith('https://github.com/LORdDuk/reed');
  });

  it('renders PPTX slide cards with speaker notes and routes external links to confirmation bar', async () => {
    const onRequestExternalUrl = vi.fn();
    const doc: RenderedDocument = {
      path: 'C:/docs/deck.pptx',
      fileName: 'deck.pptx',
      title: 'deck',
      format: 'pptx',
      dialect: { id: 'pptx', name: 'PowerPoint · PPTX', rawHtmlPolicy: 'omit', extensions: ['pptx'] },
      html: [
        '<section id="pptx-slide-1" class="reed-pptx-slide">',
        '<header class="reed-pptx-slide-header"><span class="reed-pptx-slide-num">SLIDE 01 / 01</span><h2 class="reed-pptx-slide-title">Intro</h2></header>',
        '<div class="reed-pptx-slide-body"><p><a href="https://example.com/docs">Docs</a></p></div>',
        '<details class="reed-pptx-notes"><summary>演讲者备注</summary><div class="reed-pptx-notes-body"><p>Talk slowly</p></div></details>',
        '</section>',
      ].join('\n'),
      toc: [{ id: 'pptx-slide-1', level: 1, title: '1. Intro', line: 1 }],
      stats: { lines: 2, words: 4, chars: 20 },
    };

    render(MarkdownView, {
      props: { ...baseProps, document: doc, onRequestExternalUrl },
    });

    expect(screen.getByText('SLIDE 01 / 01')).toBeTruthy();
    expect(screen.getByText('演讲者备注')).toBeTruthy();
    await fireEvent.click(screen.getByRole('link', { name: 'Docs' }));
    expect(onRequestExternalUrl).toHaveBeenCalledWith('https://example.com/docs');
  });
});
