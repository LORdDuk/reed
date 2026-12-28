import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import WorkspaceSearchModal from '../src/lib/components/WorkspaceSearchModal.svelte';
import type {
  SearchHit,
  WorkspaceSearchResponse,
  WorkspaceSnapshot,
} from '../src/lib/types';

const markdownHit: SearchHit = {
  path: 'C:\\vault\\guide.md',
  fileName: 'guide.md',
  title: 'guide',
  format: 'markdown',
  line: 12,
  sectionIndex: 0,
  sectionTitle: '快速开始',
  snippet: 'alpha needle omega',
  snippetBefore: 'alpha ',
  snippetMatch: 'needle',
  snippetAfter: ' omega',
  contextBefore: ['上一行上下文：alpha'],
  contextAfter: ['下一行上下文：omega'],
};

const pdfHit: SearchHit = {
  path: 'C:\\vault\\paper.pdf',
  fileName: 'paper.pdf',
  title: 'paper',
  format: 'pdf',
  line: 1,
  page: 3,
  sectionTitle: '第 3 页',
  snippet: 'needle in pdf',
  snippetBefore: '',
  snippetMatch: 'needle',
  snippetAfter: ' in pdf',
  contextBefore: ['PDF 上文'],
  contextAfter: ['PDF 下文'],
};

function makeResponse(query: string): WorkspaceSearchResponse {
  return {
    query,
    groups: [
      {
        path: markdownHit.path,
        fileName: markdownHit.fileName,
        workspaceRoot: 'C:\\vault',
        workspaceName: 'Vault',
        relativePath: 'guide.md',
        title: markdownHit.title,
        format: 'markdown',
        totalMatches: 1,
        hits: [markdownHit],
      },
      {
        path: pdfHit.path,
        fileName: pdfHit.fileName,
        workspaceRoot: 'C:\\vault',
        workspaceName: 'Vault',
        relativePath: 'paper.pdf',
        title: pdfHit.title,
        format: 'pdf',
        totalMatches: 1,
        hits: [pdfHit],
      },
    ],
    totalHits: 2,
    matchedFiles: 2,
    searchedFiles: 2,
    skippedPdfFiles: 2,
    skippedLargeFiles: 0,
    truncated: false,
    elapsedMs: 5,
  };
}

const searchWorkspace = vi.fn(async (req: { query: string }) => makeResponse(req.query));

vi.mock('../src/lib/api', () => ({
  searchWorkspace: (req: { query: string }) => searchWorkspace(req),
}));

const workspaces: WorkspaceSnapshot[] = [
  {
    kind: 'folder',
    rootPath: 'C:\\vault',
    displayName: 'Vault',
    fileCount: 2,
    truncated: false,
    initialFile: 'C:\\vault\\guide.md',
    tree: [],
  },
];

function renderModal() {
  const onSelectHit = vi.fn();
  const onClose = vi.fn();
  render(WorkspaceSearchModal, {
    props: {
      open: true,
      workspaces,
      initialQuery: 'needle',
      onSelectHit,
      onClose,
    },
  });
  return { onSelectHit, onClose };
}

describe('v1.6.0 WorkspaceSearchModal Batch 3 features', () => {
  it('shows context lines by default and hides them after toggling 显示上下文', async () => {
    searchWorkspace.mockClear();
    renderModal();

    expect(await screen.findByText('上一行上下文：alpha')).toBeTruthy();
    expect(screen.getByText('下一行上下文：omega')).toBeTruthy();
    expect(screen.getByText('PDF 上文')).toBeTruthy();
    expect(screen.getByText('PDF 下文')).toBeTruthy();

    const toggle = screen.getByRole('button', { name: '显示上下文' });
    expect(toggle.getAttribute('aria-pressed')).toBe('true');
    await fireEvent.click(toggle);

    expect(toggle.getAttribute('aria-pressed')).toBe('false');
    expect(screen.queryByText('上一行上下文：alpha')).toBeNull();
    expect(screen.queryByText('下一行上下文：omega')).toBeNull();
    expect(screen.queryByText('PDF 上文')).toBeNull();
    expect(screen.queryByText('PDF 下文')).toBeNull();
  });

  it('renders the PDF page badge and skipped PDF notice', async () => {
    renderModal();

    expect(await screen.findByText('第 3 页')).toBeTruthy();
    expect(screen.getByText('跳过 2 个无法提取文本的 PDF')).toBeTruthy();
  });

  it('reports simultaneous scan and match limits without hiding skipped files', async () => {
    searchWorkspace.mockResolvedValueOnce({
      ...makeResponse('needle'), skippedLargeFiles: 3, truncated: true,
      truncationReasons: ['fileLimit', 'hitLimit'],
    });
    renderModal();
    const summary = (await screen.findByText(/扫描文件数上限/)).textContent;
    expect(summary).toContain('结果上限');
    expect(summary).toContain('跳过 3 个过大文件');
    expect(summary).toContain('跳过 2 个无法提取文本的 PDF');
  });

  it('shows parse failures and unsupported formats even with no matches', async () => {
    searchWorkspace.mockResolvedValueOnce({
      ...makeResponse('needle'), groups: [], matchedFiles: 0, totalHits: 0, skippedPdfFiles: 0,
      skippedUnreadableFiles: 1, skippedUnsupportedFiles: 2,
    });
    renderModal();
    const notes = (await screen.findByText(/读取或解析失败/)).textContent;
    expect(notes).toContain('跳过 1 个读取或解析失败的文件');
    expect(notes).toContain('跳过 2 个不支持正文检索的文件');
  });

  it('calls onSelectHit with page=3 when clicking the PDF hit', async () => {
    const { onSelectHit, onClose } = renderModal();

    const pageBadge = await screen.findByText('第 3 页');
    const pdfRow = pageBadge.closest('button.ws-hit-row');
    expect(pdfRow).toBeTruthy();
    await fireEvent.click(pdfRow!);

    await waitFor(() => expect(onSelectHit).toHaveBeenCalledTimes(1));
    const [hit, query, caseSensitive] = onSelectHit.mock.calls[0];
    expect(hit.format).toBe('pdf');
    expect(hit.page).toBe(3);
    expect(hit.path).toBe('C:\\vault\\paper.pdf');
    expect(query).toBe('needle');
    expect(caseSensitive).toBe(false);
    expect(onClose).toHaveBeenCalled();
  });

  it('includes PDF in the format filter options', async () => {
    renderModal();

    const formatGroup = screen.getByRole('group', { name: '文档格式筛选' });
    const labels = Array.from(formatGroup.querySelectorAll('button')).map((b) =>
      b.textContent?.trim(),
    );
    expect(labels).toContain('PDF');
  });
});
