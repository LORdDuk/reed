import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import GlobalAnnotationsModal from '../src/lib/components/GlobalAnnotationsModal.svelte';
import type {
  Annotation,
  GlobalAnnotationDocumentGroup,
  GlobalAnnotationsResponse,
} from '../src/lib/types';

function makeAnnotation(overrides: Partial<Annotation> = {}): Annotation {
  return {
    id: 'ann-1',
    color: 'yellow',
    note: '',
    createdAt: 1700000000000,
    updatedAt: 1700000000000,
    anchor: {
      exact: '第一段原文',
      prefix: '',
      suffix: '',
      sourceLine: 3,
      sectionIndex: 0,
      headingId: null,
      headingTitle: '快速开始',
    },
    ...overrides,
  };
}

const guideAnnotations: Annotation[] = [
  makeAnnotation({
    id: 'ann-guide-1',
    color: 'yellow',
    note: '这是第一条笔记',
    anchor: {
      exact: '第一段原文',
      prefix: '',
      suffix: '',
      sourceLine: 3,
      sectionIndex: 0,
      headingId: null,
      headingTitle: '快速开始',
    },
  }),
  makeAnnotation({
    id: 'ann-guide-2',
    color: 'green',
    note: '',
    anchor: {
      exact: '第二段原文',
      prefix: '',
      suffix: '',
      sourceLine: 9,
      sectionIndex: 1,
      headingId: null,
      headingTitle: null,
    },
  }),
];

const paperAnnotations: Annotation[] = [
  makeAnnotation({
    id: 'ann-paper-1',
    color: 'blue',
    note: 'PDF 笔记',
    anchor: {
      exact: 'PDF 引文',
      prefix: '',
      suffix: '',
      sourceLine: 2,
      sectionIndex: null,
      headingId: null,
      headingTitle: null,
    },
  }),
];

function makeGroups(): GlobalAnnotationDocumentGroup[] {
  return [
    {
      docPath: 'C:\\vault\\guide.md',
      docTitle: 'guide.md',
      fileName: 'guide.md',
      workspaceRoot: 'C:\\vault',
      workspaceName: 'Vault',
      storageSource: 'portable',
      annotations: guideAnnotations,
    },
    {
      docPath: 'C:\\vault\\paper.pdf',
      docTitle: 'paper.pdf',
      fileName: 'paper.pdf',
      workspaceRoot: 'C:\\vault',
      workspaceName: 'Vault',
      storageSource: 'workspace',
      annotations: paperAnnotations,
    },
  ];
}

function makeResponse(): GlobalAnnotationsResponse {
  const groups = makeGroups();
  return {
    groups,
    totalAnnotations: groups.reduce((sum, g) => sum + g.annotations.length, 0),
    totalDocuments: groups.length,
  };
}

const listAllAnnotations = vi.fn(
  async (_color: string | null, _query: string | null) => makeResponse(),
);
const saveAllAnnotationsMarkdown = vi.fn(
  async (_color: string | null, _query: string | null) => 'C:\\vault\\annotations.md',
);
const exportAllAnnotationsMarkdown = vi.fn(
  async (_color: string | null, _query: string | null) => '# 全部批注',
);

vi.mock('../src/lib/api', () => ({
  listAllAnnotations: (color: string | null, query: string | null) =>
    listAllAnnotations(color, query),
  saveAllAnnotationsMarkdown: (color: string | null, query: string | null) =>
    saveAllAnnotationsMarkdown(color, query),
  exportAllAnnotationsMarkdown: (color: string | null, query: string | null) =>
    exportAllAnnotationsMarkdown(color, query),
}));

function renderModal() {
  const onClose = vi.fn();
  const onJumpToAnnotation = vi.fn();
  const onCopied = vi.fn();
  const onExported = vi.fn();
  render(GlobalAnnotationsModal, {
    props: {
      open: true,
      onClose,
      onJumpToAnnotation,
      onCopied,
      onExported,
    },
  });
  return { onClose, onJumpToAnnotation, onCopied, onExported };
}

describe('v1.6.0 GlobalAnnotationsModal', () => {
  beforeEach(() => {
    listAllAnnotations.mockClear();
    saveAllAnnotationsMarkdown.mockClear();
    exportAllAnnotationsMarkdown.mockClear();
  });

  it('calls listAllAnnotations(null, null) on open and renders two document groups', async () => {
    renderModal();

    await waitFor(() => expect(listAllAnnotations).toHaveBeenCalledWith(null, null));
    expect(listAllAnnotations.mock.calls[0]).toEqual([null, null]);

    expect(await screen.findByText('共 2 篇文档 · 3 条批注')).toBeTruthy();

    const titles = Array.from(document.querySelectorAll('.ga-doc-title')).map((el) =>
      el.textContent?.trim(),
    );
    expect(titles).toEqual(['guide.md', 'paper.pdf']);

    const heads = Array.from(document.querySelectorAll('button.ga-group-head'));
    expect(heads).toHaveLength(2);
    expect(heads[0].querySelector('.ga-badge')?.textContent?.trim()).toBe('便携');
    expect(heads[1].querySelector('.ga-badge')).toBeNull();

    const counts = Array.from(document.querySelectorAll('.ga-count')).map((el) =>
      el.textContent?.trim(),
    );
    expect(counts).toEqual(['2', '1']);

    expect(screen.getByText('第一段原文')).toBeTruthy();
    expect(screen.getByText('这是第一条笔记')).toBeTruthy();
    expect(screen.getByText('PDF 引文')).toBeTruthy();
    expect(screen.getByText('PDF 笔记')).toBeTruthy();
  });

  it('re-queries listAllAnnotations("yellow", null) when clicking the 黄 color chip', async () => {
    renderModal();
    await waitFor(() => expect(listAllAnnotations).toHaveBeenCalledWith(null, null));

    const colorGroup = screen.getByRole('group', { name: '按高亮颜色筛选' });
    const yellowChip = colorGroup.querySelector('button[data-color="yellow"]') as HTMLButtonElement;
    expect(yellowChip).toBeTruthy();
    expect(yellowChip.textContent).toContain('黄');

    await fireEvent.click(yellowChip);

    await waitFor(() => expect(listAllAnnotations).toHaveBeenCalledWith('yellow', null));
    expect(yellowChip.getAttribute('aria-pressed')).toBe('true');
  });

  it('calls listAllAnnotations(colorFilter, query) when typing in the search box', async () => {
    renderModal();
    await waitFor(() => expect(listAllAnnotations).toHaveBeenCalledWith(null, null));

    const yellowChip = screen
      .getByRole('group', { name: '按高亮颜色筛选' })
      .querySelector('button[data-color="yellow"]') as HTMLButtonElement;
    await fireEvent.click(yellowChip);
    await waitFor(() => expect(listAllAnnotations).toHaveBeenCalledWith('yellow', null));

    const search = screen.getByLabelText('搜索全部批注') as HTMLInputElement;
    await fireEvent.input(search, { target: { value: '  笔记  ' } });

    await waitFor(() => expect(listAllAnnotations).toHaveBeenCalledWith('yellow', '笔记'));
    expect(listAllAnnotations).toHaveBeenLastCalledWith('yellow', '笔记');
  });

  it('collapses and expands a document group via the header button', async () => {
    renderModal();
    await screen.findByText('第一段原文');

    const guideHead = document.querySelectorAll('button.ga-group-head')[0] as HTMLButtonElement;
    expect(guideHead.getAttribute('aria-expanded')).toBe('true');
    expect(screen.getByText('第一段原文')).toBeTruthy();

    await fireEvent.click(guideHead);

    expect(guideHead.getAttribute('aria-expanded')).toBe('false');
    expect(screen.queryByText('第一段原文')).toBeNull();
    expect(screen.queryByText('第二段原文')).toBeNull();
    // 另一个分组保持展开
    expect(screen.getByText('PDF 引文')).toBeTruthy();

    await fireEvent.click(guideHead);

    expect(guideHead.getAttribute('aria-expanded')).toBe('true');
    expect(screen.getByText('第一段原文')).toBeTruthy();
    expect(screen.getByText('第二段原文')).toBeTruthy();
  });

  it('calls onJumpToAnnotation(docPath, annotation) when clicking an annotation item', async () => {
    const { onJumpToAnnotation } = renderModal();

    const quote = await screen.findByText('第一段原文');
    const item = quote.closest('button.ga-item') as HTMLButtonElement;
    expect(item).toBeTruthy();
    expect(item.classList.contains('color-yellow')).toBe(true);

    await fireEvent.click(item);

    expect(onJumpToAnnotation).toHaveBeenCalledTimes(1);
    expect(onJumpToAnnotation).toHaveBeenCalledWith('C:\\vault\\guide.md', guideAnnotations[0]);
  });

  it('calls saveAllAnnotationsMarkdown with current filters and invokes onExported', async () => {
    const { onExported } = renderModal();
    await screen.findByText('第一段原文');

    const yellowChip = screen
      .getByRole('group', { name: '按高亮颜色筛选' })
      .querySelector('button[data-color="yellow"]') as HTMLButtonElement;
    await fireEvent.click(yellowChip);
    await waitFor(() => expect(listAllAnnotations).toHaveBeenCalledWith('yellow', null));

    const search = screen.getByLabelText('搜索全部批注') as HTMLInputElement;
    await fireEvent.input(search, { target: { value: '  笔记  ' } });
    await waitFor(() => expect(listAllAnnotations).toHaveBeenLastCalledWith('yellow', '笔记'));

    const exportBtn = screen.getByRole('button', { name: '导出 Markdown' }) as HTMLButtonElement;
    expect(exportBtn.disabled).toBe(false);

    await fireEvent.click(exportBtn);

    await waitFor(() =>
      expect(saveAllAnnotationsMarkdown).toHaveBeenCalledWith('yellow', '笔记'),
    );
    await waitFor(() =>
      expect(onExported).toHaveBeenCalledWith('已导出全部批注至 C:\\vault\\annotations.md'),
    );
  });
});
