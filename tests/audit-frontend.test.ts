import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const searchWorkspaceMock = vi.hoisted(() => vi.fn());
const invokeMock = vi.hoisted(() => vi.fn());
const hitTestMock = vi.hoisted(() => vi.fn(() => null as { id: string; rect: DOMRect } | null));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: invokeMock,
}));

vi.mock('../src/lib/api', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../src/lib/api')>();
  const mocked: Record<string, unknown> = {};
  for (const key of Object.keys(actual)) mocked[key] = vi.fn();
  mocked.getDictionaryInfo = actual.getDictionaryInfo;
  return mocked;
});

vi.mock('../src/lib/annotations', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../src/lib/annotations')>();
  return { ...actual, hitTestAnnotationAtPoint: hitTestMock };
});

import App from '../src/App.svelte';
import * as api from '../src/lib/api';
import MarkdownView from '../src/lib/components/MarkdownView.svelte';
import WorkspaceSearchModal from '../src/lib/components/WorkspaceSearchModal.svelte';
import { parseAndSanitizeMermaidSvg } from '../src/lib/enhancers/mermaid';
import { sanitizeRenderedHtml } from '../src/lib/htmlSanitizer';
import LibraryHome from '../src/lib/components/LibraryHome.svelte';
import * as LibraryHomeMod from '../src/lib/components/LibraryHome.svelte';
const clearBookCoverCache = (
  LibraryHomeMod as unknown as { clearBookCoverCache: () => void }
).clearBookCoverCache;
import { validateSafeExternalUrl } from '../src/lib/urlSafety';
import { DEFAULT_READER_PREFERENCES } from '../src/lib/typography';
import type {
  BootstrapPayload,
  RenderedDocument,
  WorkspaceSearchResponse,
  WorkspaceSnapshot,
} from '../src/lib/types';

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const readRepoFile = (relativePath: string): string =>
  readFileSync(resolve(REPO_ROOT, relativePath), 'utf8').replace(/\r\n/g, '\n');

const appSrc = readRepoFile('src/App.svelte');
const markdownSrc = readRepoFile('src/lib/components/MarkdownView.svelte');
const workspaceSearchSrc = readRepoFile('src/lib/components/WorkspaceSearchModal.svelte');

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeSearchResponse(query: string, snippets: string[] = []): WorkspaceSearchResponse {
  const hits = snippets.map((snippet, index) => ({
    path: 'C:\\vault\\note.md',
    fileName: 'note.md',
    title: 'note',
    format: 'markdown' as const,
    line: index + 1,
    snippet,
    snippetBefore: '',
    snippetMatch: snippet,
    snippetAfter: '',
  }));
  const groups = hits.length
    ? [
        {
          path: 'C:\\vault\\note.md',
          fileName: 'note.md',
          workspaceRoot: 'C:\\vault',
          workspaceName: 'vault',
          relativePath: 'note.md',
          title: 'note',
          format: 'markdown' as const,
          totalMatches: hits.length,
          hits,
        },
      ]
    : [];
  return {
    query,
    groups,
    totalHits: hits.length,
    matchedFiles: groups.length,
    searchedFiles: 1,
    skippedPdfFiles: 0,
    skippedLargeFiles: 0,
    truncated: false,
    elapsedMs: 1,
  };
}

const workspaceList: WorkspaceSnapshot[] = [
  {
    kind: 'folder',
    rootPath: 'C:\\vault',
    displayName: 'vault',
    tree: [],
    fileCount: 0,
    truncated: false,
    initialFile: null,
  },
];

function searchProps(overrides: Record<string, unknown> = {}) {
  return {
    open: true,
    workspaces: workspaceList,
    initialQuery: '',
    initialRootFilter: null,
    onSelectHit: vi.fn(),
    onClose: vi.fn(),
    ...overrides,
  } as never;
}

describe('F-01 Mermaid CSS backslash escapes', () => {
  it('removes a <style> that hides @import behind a CSS escape', () => {
    const escapedImport =
      '<svg xmlns="http://www.w3.org/2000/svg"><style>@\\69 mport "https://evil.example/a.css";</style><rect width="10" height="10"/></svg>';
    const sanitized = parseAndSanitizeMermaidSvg(escapedImport);
    const out = new XMLSerializer().serializeToString(sanitized);
    expect(sanitized.querySelector('style')).toBeNull();
    expect(out).not.toContain('evil.example');
  });

  it('removes a style attribute whose url() is CSS-escaped', () => {
    const escapedUrl =
      '<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10" style="fill: \\75 rl(https://evil.example/bg.png)"/><path d="M0 0" fill="url(#ok)"/></svg>';
    const sanitized = parseAndSanitizeMermaidSvg(escapedUrl);
    expect(sanitized.querySelector('rect')?.hasAttribute('style')).toBe(false);
    expect(new XMLSerializer().serializeToString(sanitized)).not.toContain('evil.example');
    expect(sanitized.querySelector('path')?.getAttribute('fill')).toBe('url(#ok)');
  });

  it('keeps the non-escaped style allowlist behaviour', () => {
    const safe =
      '<svg xmlns="http://www.w3.org/2000/svg"><style>#mmd-1{marker-end:url(#arr);}</style><path d="M0 0" fill="url(#arr)"/></svg>';
    const sanitized = parseAndSanitizeMermaidSvg(safe);
    expect(sanitized.querySelector('style')).toBeTruthy();
    expect(sanitized.querySelector('path')?.getAttribute('fill')).toBe('url(#arr)');
  });
});

describe('F-05 external URL validation parity with Rust', () => {
  it('rejects raw UTF-8 input longer than 4096 bytes before trimming', () => {
    const url = 'https://example.com/ok';
    const exact = ' '.repeat(4096 - url.length) + url;
    expect(new TextEncoder().encode(exact).length).toBe(4096);
    expect(validateSafeExternalUrl(exact)).toBe(url);
    const padded = ' '.repeat(4096 - url.length + 1) + url;
    expect(new TextEncoder().encode(padded).length).toBe(4097);
    expect(validateSafeExternalUrl(padded)).toBeNull();
  });

  it('rejects http(s) URLs without an explicit authority after the scheme', () => {
    expect(validateSafeExternalUrl('http:///example.com')).toBeNull();
    expect(validateSafeExternalUrl('https:///example.com')).toBeNull();
    expect(validateSafeExternalUrl('https:////example.com')).toBeNull();
    expect(validateSafeExternalUrl('http:/example.com')).toBeNull();
    expect(validateSafeExternalUrl('http:example.com')).toBeNull();
    expect(validateSafeExternalUrl('https://')).toBeNull();
    expect(validateSafeExternalUrl('https://\\example.com')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/ok')).toBe('https://example.com/ok');
    expect(validateSafeExternalUrl('HTTPS://EXAMPLE.COM/ok')).toBe('HTTPS://EXAMPLE.COM/ok');
  });
});

describe('F-03 WorkspaceSearchModal stale response', () => {
  beforeEach(() => {
    searchWorkspaceMock.mockReset();
    vi.mocked(api.searchWorkspace).mockImplementation(searchWorkspaceMock);
  });

  it('clears the old response when reopened with a non-empty initialQuery', async () => {
    searchWorkspaceMock.mockResolvedValueOnce(makeSearchResponse('foo', ['foo-hit']));
    const view = render(WorkspaceSearchModal, { props: searchProps({ initialQuery: 'foo' }) });
    await waitFor(() => expect(screen.getByText('foo-hit')).toBeTruthy());

    await view.rerender(searchProps({ open: false }));
    const pending = deferred<WorkspaceSearchResponse>();
    searchWorkspaceMock.mockReturnValueOnce(pending.promise);
    await view.rerender(searchProps({ open: true, initialQuery: 'bar' }));

    await waitFor(() => expect(searchWorkspaceMock).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.getByText('正在检索工作区...')).toBeTruthy());
    expect(screen.queryByText('foo-hit')).toBeNull();
    expect(screen.queryByText(/没有找到包含「foo」/)).toBeNull();

    pending.resolve(makeSearchResponse('bar'));
    await waitFor(() => expect(screen.getByText(/没有找到包含「bar」/)).toBeTruthy());
  });

  it('does not keep the old response after a cancelled follow-up request', async () => {
    searchWorkspaceMock.mockResolvedValueOnce(makeSearchResponse('foo', ['foo-hit']));
    const view = render(WorkspaceSearchModal, { props: searchProps({ initialQuery: 'foo' }) });
    await waitFor(() => expect(screen.getByText('foo-hit')).toBeTruthy());

    await view.rerender(searchProps({ open: false }));
    searchWorkspaceMock.mockRejectedValueOnce(new Error('search cancelled'));
    await view.rerender(searchProps({ open: true, initialQuery: 'bar' }));
    await waitFor(() => expect(searchWorkspaceMock).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.queryByText('foo-hit')).toBeNull());
    expect(screen.queryByText(/没有找到包含「foo」/)).toBeNull();
  });

  it('ignores a response whose query no longer matches the input', async () => {
    const pending = deferred<WorkspaceSearchResponse>();
    searchWorkspaceMock.mockReturnValueOnce(pending.promise);
    searchWorkspaceMock.mockResolvedValue(makeSearchResponse('beta'));
    render(WorkspaceSearchModal, { props: searchProps({ initialQuery: 'alpha' }) });
    await waitFor(() => expect(searchWorkspaceMock).toHaveBeenCalledTimes(1));

    const input = screen.getByLabelText('工作区搜索关键字') as HTMLInputElement;
    await fireEvent.input(input, { target: { value: 'beta' } });
    expect(input.value).toBe('beta');
    pending.resolve(makeSearchResponse('alpha', ['alpha-hit']));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByText('alpha-hit')).toBeNull();
  });
});

function makeDoc(overrides: Partial<RenderedDocument> = {}): RenderedDocument {
  return {
    path: 'C:\\vault\\A.md',
    fileName: 'A.md',
    title: 'Doc A',
    format: 'markdown',
    dialect: { id: 'markdown', name: 'Markdown', rawHtmlPolicy: 'sanitized', extensions: ['md'] },
    html: '<h1 id="intro">Intro</h1><p>Hello world from A.</p>',
    toc: [{ id: 'intro', level: 1, title: 'Intro', line: 1 }],
    stats: { lines: 2, words: 6, chars: 30 },
    section: null,
    ...overrides,
  };
}

function makeTabularDoc(overrides: Partial<RenderedDocument> = {}): RenderedDocument {
  return {
    path: 'C:\\docs\\report.xlsx',
    fileName: 'report.xlsx',
    title: 'report',
    format: 'xlsx',
    dialect: { id: 'xlsx', name: 'XLSX', rawHtmlPolicy: 'omit', extensions: ['xlsx'] },
    html: [
      '<div class="reed-tabular-wrap"><table class="reed-tabular-table">',
      '<thead><tr><th data-col-index="0">Name</th><th data-col-index="1">City</th></tr></thead>',
      '<tbody>',
      '<tr data-row-index="0"><td data-col-index="0">Reed</td><td data-col-index="1">Paris</td></tr>',
      '<tr data-row-index="1"><td data-col-index="0">Alice</td><td data-col-index="1">Berlin</td></tr>',
      '</tbody></table></div>',
    ].join(''),
    toc: [],
    stats: { lines: 3, words: 4, chars: 20 },
    section: null,
    ...overrides,
  };
}

function viewProps(doc: RenderedDocument | null, extra: Record<string, unknown> = {}) {
  return {
    document: doc,
    initialPosition: null,
    theme: 'light',
    onPositionChange: vi.fn(),
    onActiveHeadingChange: vi.fn(),
    onProgressChange: vi.fn(),
    onOpenFile: vi.fn(),
    onOpenFolder: vi.fn(),
    onOpenExternalUrl: vi.fn().mockResolvedValue(undefined),
    ...extra,
  } as never;
}

describe('F-04 MarkdownView Escape ordering', () => {
  beforeEach(() => {
    hitTestMock.mockReset();
    hitTestMock.mockReturnValue(null);
  });

  it('does not close the annotation popover while a higher data-popover-layer exists', async () => {
    const annotation = {
      id: 'ann-1',
      anchor: {
        exact: 'Reed',
        prefix: '',
        suffix: '',
        sourceLine: 1,
        sectionIndex: null,
        headingId: null,
        headingTitle: null,
      },
      color: 'yellow' as const,
      note: 'my note',
      createdAt: 1,
      updatedAt: 1,
    };
    hitTestMock.mockReturnValue({ id: 'ann-1', rect: new DOMRect(10, 10, 40, 16) });
    render(MarkdownView, {
      props: viewProps(makeTabularDoc(), { annotations: [annotation], onCreateAnnotation: vi.fn() }),
    });
    await waitFor(() => expect(screen.getByText('2 / 2 行')).toBeTruthy());
    await fireEvent.click(screen.getByText('Reed'));
    expect(screen.getByRole('region', { name: '编辑批注' })).toBeTruthy();

    const layer = document.createElement('div');
    layer.setAttribute('data-popover-layer', 'dictionary');
    document.body.appendChild(layer);
    try {
      await fireEvent.keyDown(window, { key: 'Escape' });
      expect(screen.getByRole('region', { name: '编辑批注' })).toBeTruthy();
    } finally {
      layer.remove();
    }
    await fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('region', { name: '编辑批注' })).toBeNull());
  });

  it('checks data-popover-layer in the same escape guard as PdfView', () => {
    const guardStart = markdownSrc.indexOf(
      "if (event.key === 'Escape' && (selectionPill || annotationPopover))",
    );
    expect(guardStart).toBeGreaterThan(-1);
    const guard = markdownSrc.slice(
      guardStart,
      markdownSrc.indexOf('closeAnnotationOverlays();', guardStart) + 24,
    );
    expect(guard).toContain('[role="dialog"][aria-modal="true"], [data-popover-layer]');
    expect(markdownSrc).toContain(
      'document.querySelector(\'[role="dialog"][aria-modal="true"], [data-popover-layer]\') !== null',
    );
  });
});

function makeLogDoc(entries: string[], overrides: Partial<RenderedDocument> = {}): RenderedDocument {
  return {
    path: 'C:\\logs\\service.log',
    fileName: 'service.log',
    title: 'service',
    format: 'plain-text',
    dialect: { id: 'plain-text', name: 'log', rawHtmlPolicy: 'omit', extensions: ['log'] },
    html: entries
      .map(
        (entry) =>
          `<div class="reed-log-line" data-log-level="${entry.split(' ')[1].toLowerCase()}">${entry}</div>`,
      )
      .join(''),
    toc: [],
    stats: { lines: entries.length, words: entries.length * 3, chars: 80 },
    section: null,
    ...overrides,
  };
}

function makeWorkspace(): WorkspaceSnapshot {
  return {
    kind: 'folder',
    rootPath: 'C:\\vault',
    displayName: 'vault',
    fileCount: 2,
    truncated: false,
    initialFile: 'C:\\vault\\A.md',
    tree: [],
  };
}

function makeBootstrap(overrides: Partial<BootstrapPayload> = {}): BootstrapPayload {
  return {
    sessionEpoch: 1,
    theme: 'light',
    preferences: { ...DEFAULT_READER_PREFERENCES },
    closeBehavior: 'ask',
    rawHtmlPolicy: 'omit',
    annotationStorage: 'app-data',
    autoCheckUpdates: false,
    rememberWindowBounds: true,
    dictionaryInfo: null,
    appVersion: '1.5.1',
    installKind: 'dev',
    isMobile: false,
    trayAvailable: false,
    recentFiles: [],
    favoriteFiles: [],
    readingProgress: {},
    bookTags: {},
    readingStats: { totalSeconds: 0, dailySeconds: {}, documentSeconds: {} },
    activeBookmarks: [],
    workspace: makeWorkspace(),
    workspaces: [makeWorkspace()],
    activeDocument: null,
    activePosition: null,
    samplesAvailable: false,
    consumedLaunchToken: 1,
    ...overrides,
  };
}

async function mountReader(overrides: Partial<BootstrapPayload> = {}) {
  vi.mocked(api.bootstrapSession).mockResolvedValue(makeBootstrap(overrides));
  return render(App);
}

describe('F-02 LOG tail handler failure guards', () => {
  beforeEach(() => {
    Object.defineProperty(window, 'innerWidth', { configurable: true, writable: true, value: 1280 });
    Object.defineProperty(window, 'innerHeight', { configurable: true, writable: true, value: 800 });
    vi.mocked(api.bootstrapSession).mockResolvedValue(makeBootstrap());
    vi.mocked(api.listBacklinks).mockResolvedValue({
      targetPath: '',
      items: [],
      searchedFiles: 0,
      truncated: false,
    });
    vi.mocked(api.listAnnotations).mockResolvedValue([]);
    vi.mocked(api.listBookmarks).mockResolvedValue([]);
    vi.mocked(api.lookupDictionary).mockResolvedValue({
      configured: false,
      query: '',
      entries: [],
      suggestions: [],
    });
    vi.mocked(api.listSystemFonts).mockResolvedValue([]);
    vi.mocked(api.recordReadingTime).mockResolvedValue({
      totalSeconds: 0,
      dailySeconds: {},
      documentSeconds: {},
    });
  });

  it('resets tail state when the trailing section load fails', async () => {
    const doc = makeLogDoc(['2026-01-01 INFO a', '2026-01-01 INFO b'], {
      section: { index: 0, total: 2, title: 'part 1', hasPrev: false, hasNext: true },
    });
    vi.mocked(api.readDocumentSection).mockRejectedValueOnce(new Error('boom'));
    await mountReader({ activeDocument: doc });
    await screen.findByText('2026-01-01 INFO a');

    const tail = screen.getByRole('button', { name: /Tail 跟踪/ });
    await fireEvent.click(tail);
    await waitFor(() => expect(api.readDocumentSection).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(screen.getByRole('button', { name: /Tail 跟踪/ }).classList.contains('active')).toBe(
        false,
      ),
    );
  });

  it('resets tail state when the document identity changes during the section load', async () => {
    const doc = makeLogDoc(['2026-01-01 INFO a'], {
      section: { index: 0, total: 2, title: 'part 1', hasPrev: false, hasNext: true },
    });
    const other = makeLogDoc(['2026-01-01 INFO other'], {
      path: 'C:\\logs\\other.log',
      fileName: 'other.log',
      title: 'other',
      section: { index: 1, total: 2, title: 'part 2', hasPrev: true, hasNext: false },
    });
    vi.mocked(api.readDocumentSection).mockResolvedValueOnce({
      workspace: makeWorkspace(),
      document: other,
      position: null,
      recentFiles: [],
    });
    await mountReader({ activeDocument: doc });
    await screen.findByText('2026-01-01 INFO a');

    await fireEvent.click(screen.getByRole('button', { name: /Tail 跟踪/ }));
    await waitFor(() => expect(api.readDocumentSection).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(screen.getByRole('button', { name: /Tail 跟踪/ }).classList.contains('active')).toBe(
        false,
      ),
    );
  });
});

describe('S-04 frontend printing guard (source contract)', () => {
  it('guards loadAuthorizedTarget and queues open-authorized-target events during export', () => {
    const fnStart = appSrc.indexOf('async function loadAuthorizedTarget');
    expect(fnStart).toBeGreaterThan(-1);
    const fnBody = appSrc.slice(fnStart, fnStart + 500);
    expect(fnBody).toMatch(/if \(loading \|\| printingPdf\) \{\s*queuedAuthorizedTarget = \{ token, mode \};\s*return;/);
    expect(appSrc).toMatch(/subscribeOpenAuthorizedTarget\(\(token\) => \{[\s\S]{0,200}loadAuthorizedTarget\(token, viewStage === 'library' \? 'import' : 'browse'\)/);
    expect(appSrc).toContain('const { token, mode } = queuedAuthorizedTarget;');
    expect(appSrc).toContain('void loadAuthorizedTarget(token, mode);');
    expect(appSrc).toContain('function drainQueuedAuthorizedTarget()');
    expect(appSrc).toMatch(/printingPdf = false;\s*drainQueuedAuthorizedTarget\(\);/);
  });

  it('keeps a single queued authorized-token slot shared by bootstrap and export drains', () => {
    expect(appSrc.match(/let queuedAuthorizedTarget/g)?.length).toBe(1);
    expect(appSrc).toContain('drainQueuedAuthorizedTarget();');
  });
});

describe('F-02 / S-04 source structure', () => {
  it('guards the LOG tail scroll with success and same-document checks', () => {
    const toggleStart = appSrc.indexOf('async function handleToggleLogTail');
    const resumeStart = appSrc.indexOf('async function handleResumeLogTail');
    const toggleBody = appSrc.slice(toggleStart, resumeStart);
    const resumeBody = appSrc.slice(resumeStart, appSrc.indexOf('async function syncDictionaryInfo', resumeStart));

    for (const body of [toggleBody, resumeBody]) {
      expect(body).toMatch(/ok = await handleSelectSection\(/);
      expect(body).toMatch(/catch \{\s*ok = false;/);
      expect(body).toContain('samePathCI(activeDocument?.path, docPath)');
      expect(body).toContain('logTailEnabled = false;');
      expect(body).toContain('logTailPaused = false;');
      expect(body.indexOf('markdownView?.scrollToBottom()')).toBeGreaterThan(
        body.indexOf('samePathCI(activeDocument?.path, docPath)'),
      );
    }
  });
});

describe('P2-16 window mode & reading stats race guards (source contract)', () => {
  it('bumps windowModeSeq before assigning windowMode in applyIncomingWindowMode', () => {
    const fnStart = appSrc.indexOf('function applyIncomingWindowMode');
    expect(fnStart).toBeGreaterThan(-1);
    const fnBody = appSrc.slice(
      fnStart,
      appSrc.indexOf('function handlePreviewWindowMode', fnStart),
    );
    const seqIndex = fnBody.indexOf('windowModeSeq += 1;');
    const assignIndex = fnBody.indexOf('windowMode = nextMode;');
    expect(seqIndex).toBeGreaterThan(-1);
    expect(assignIndex).toBeGreaterThan(-1);
    expect(seqIndex).toBeLessThan(assignIndex);
    expect(fnBody).toMatch(/windowModeSeq \+= 1;\s*windowMode = nextMode;/);
  });

  it('bumps readingStatsSeq before recording and guards the readingStats assignment', () => {
    const fnStart = appSrc.indexOf('function flushReadingTimeDelta');
    expect(fnStart).toBeGreaterThan(-1);
    const fnBody = appSrc.slice(
      fnStart,
      appSrc.indexOf('async function ensureSystemFontsLoaded', fnStart),
    );
    const reqSeqIndex = fnBody.indexOf('const reqSeq = ++readingStatsSeq;');
    const recordIndex = fnBody.indexOf('recordReadingTime(');
    expect(reqSeqIndex).toBeGreaterThan(-1);
    expect(recordIndex).toBeGreaterThan(-1);
    expect(reqSeqIndex).toBeLessThan(recordIndex);
    expect(fnBody).toMatch(
      /if \(reqSeq === readingStatsSeq\) \{\s*readingStats = updated;\s*\}/,
    );
  });

  it('bumps readingStatsSeq when bootstrap assigns readingStats', () => {
    const bootstrapMatch = appSrc.match(
      /readingStatsSeq \+= 1;\s*readingStats = payload\.readingStats\b/,
    );
    expect(bootstrapMatch).not.toBeNull();
  });
});

describe('P2-8 Mermaid style scoping & positioning guards', () => {
  it('scopes unscoped selectors under the SVG id, drops global root selectors, and preserves #id and url(#arr)', () => {
    const raw =
      '<svg xmlns="http://www.w3.org/2000/svg" id="mmd-demo"><defs><marker id="arr"><path d="M0 0 L5 5"/></marker></defs><style>.toolbar { fill: red; } * { stroke: blue; } body { display: none; } html, :root { opacity: 0; } #mmd-demo .node { marker-end: url(#arr); }</style><rect class="node" width="10" height="10"/></svg>';
    const sanitized = parseAndSanitizeMermaidSvg(raw);
    const styleText = sanitized.querySelector('style')?.textContent ?? '';
    expect(styleText).toContain('#mmd-demo .toolbar{fill: red;}');
    expect(styleText).toContain('#mmd-demo *{stroke: blue;}');
    expect(styleText).not.toContain('body');
    expect(styleText).not.toContain('html');
    expect(styleText).not.toContain(':root');
    expect(styleText).toContain('#mmd-demo .node{marker-end: url(#arr);}');
    expect(styleText).not.toContain('#mmd-demo #mmd-demo');
  });

  it('assigns a scope id when <svg> lacks one and keeps surviving styles scoped', () => {
    const raw =
      '<svg xmlns="http://www.w3.org/2000/svg"><style>.edge { stroke: green; }</style><path class="edge" d="M0 0 L10 10"/></svg>';
    const sanitized = parseAndSanitizeMermaidSvg(raw, 'custom-mmd-1');
    expect(sanitized.getAttribute('id')).toBe('custom-mmd-1');
    expect(sanitized.querySelector('style')?.textContent).toBe(
      '#custom-mmd-1 .edge{stroke: green;}',
    );
  });

  it('blocks position: fixed and position: sticky in both <style> and inline style attributes', () => {
    const fixedStyle =
      '<svg xmlns="http://www.w3.org/2000/svg" id="mmd-pos"><style>.node { position: fixed; inset: 0; }</style><rect width="10" height="10" style="position: sticky; top: 0"/></svg>';
    const sanitized = parseAndSanitizeMermaidSvg(fixedStyle);
    expect(sanitized.querySelector('style')).toBeNull();
    expect(sanitized.querySelector('rect')?.hasAttribute('style')).toBe(false);
  });
});

describe('P2-7 openExternalUrl client-side validation', () => {
  it('rejects unsafe and loopback URLs without calling Tauri invoke', async () => {
    invokeMock.mockClear();
    const actualApi = await vi.importActual<typeof import('../src/lib/api')>('../src/lib/api');

    await expect(actualApi.openExternalUrl('javascript:alert(1)')).rejects.toThrow();
    await expect(actualApi.openExternalUrl('http://127.0.0.1:8080/')).rejects.toThrow();
    expect(invokeMock).not.toHaveBeenCalled();

    invokeMock.mockResolvedValueOnce(undefined);
    await actualApi.openExternalUrl('https://github.com/LORdDuk/reed');
    expect(invokeMock).toHaveBeenCalledWith('open_external_url', {
      url: 'https://github.com/LORdDuk/reed',
    });
  });
});

describe('P2-6 sanitizeRenderedHtml defense-in-depth', () => {
  it('strips active elements, event handlers, unsafe URIs, and dangerous styles while keeping safe reader markup', () => {
    const dirty = [
      '<h1>Title</h1>',
      '<ul><li><input type="checkbox" checked formaction="https://evil.example" onclick="alert(1)"/> Done</li></ul>',
      '<input type="text" value="secret"/>',
      '<details><summary>More</summary><p style="color: red">Safe</p></details>',
      '<script>alert(1)</script>',
      '<iframe src="https://evil.example"></iframe>',
      '<style>body{display:none}</style>',
      '<a href="javascript:alert(1)">bad</a>',
      '<a href="#reed-epub-sec:2:ch1">internal</a>',
      '<img src="data:image/svg+xml;base64,PHN2Zz4=" alt="svg"/>',
      '<img src="data:image/png;base64,iVBORw0KGgo=" alt="png"/>',
      '<img src="http://mdasset.localhost/pic.png" alt="local"/>',
      '<div style="position: fixed; inset: 0">overlay</div>',
      '<p onerror="alert(1)">ok</p>',
    ].join('');

    const clean = sanitizeRenderedHtml(dirty);
    expect(clean).toContain('<h1>Title</h1>');
    expect(clean).toContain('type="checkbox"');
    expect(clean).toContain('disabled=""');
    expect(clean).not.toContain('type="text"');
    expect(clean).not.toContain('formaction');
    expect(clean).not.toContain('<script');
    expect(clean).not.toContain('<iframe');
    expect(clean).not.toContain('<style');
    expect(clean).not.toContain('javascript:');
    expect(clean).not.toContain('onerror');
    expect(clean).not.toContain('onclick');
    expect(clean).not.toContain('data:image/svg+xml');
    expect(clean).not.toContain('position: fixed');
    expect(clean).toContain('#reed-epub-sec:2:ch1');
    expect(clean).toContain('data:image/png;base64,iVBORw0KGgo=');
    expect(clean).toContain('http://mdasset.localhost/pic.png');
    expect(clean).toContain('color: red');
  });
});

describe('P2-18 & P3 App.svelte lifecycle guards (source contract)', () => {
  it('registers Tauri event subscriptions independently without blocking bootstrapSession on Promise.all', () => {
    expect(appSrc).toContain('const registerSubscription = (');
    expect(appSrc).toMatch(/if \(!active\) \{\s*fn\(\);\s*return;\s*\}/);
    const mountStart = appSrc.indexOf('const registerSubscription = (');
    const bootstrapIdx = appSrc.indexOf('const payload = await bootstrapSession();', mountStart);
    expect(mountStart).toBeGreaterThan(-1);
    expect(bootstrapIdx).toBeGreaterThan(mountStart);
    const between = appSrc.slice(mountStart, bootstrapIdx);
    expect(between).not.toContain('Promise.all(');
  });

  it('guards refreshMaximized with a sequence counter, dedupes PdfView dynamic import, and flushes reading time on cleanup', () => {
    expect(appSrc).toMatch(/let maximizedSeq = 0;[\s\S]*const reqSeq = \+\+maximizedSeq;[\s\S]*if \(active && reqSeq === maximizedSeq\)/);
    expect(appSrc).toMatch(/if \(PdfViewComp \|\| pdfLoadFailed \|\| pdfLoadPromise\) return;/);
    expect(appSrc).toMatch(/clearInterval\(timer\);\s*void flushReadingTimeDelta\(currentPath\);/);
  });
});

describe('P2-19 & P2-20 LibraryHome global cover concurrency and cache epoch', () => {
  it('caps concurrent getBookCover calls globally at 4 across overlapping filter updates and ignores stale responses after clearBookCoverCache', async () => {
    clearBookCoverCache();
    let activeCalls = 0;
    let maxActiveCalls = 0;
    const resolvers: Array<(val: { dataUrl: string | null }) => void> = [];
    const getBookCoverMock = vi.mocked(api.getBookCover);
    getBookCoverMock.mockImplementation(() => {
      activeCalls += 1;
      maxActiveCalls = Math.max(maxActiveCalls, activeCalls);
      return new Promise((resolve) => {
        resolvers.push((val) => {
          activeCalls -= 1;
          resolve(val);
        });
      });
    });

    const makeWorkspace = (prefix: string): WorkspaceSnapshot => ({
      kind: 'folder',
      rootPath: `C:\\lib-${prefix}`,
      displayName: `lib-${prefix}`,
      fileCount: 6,
      truncated: false,
      initialFile: `C:\\lib-${prefix}\\${prefix}-0.epub`,
      tree: Array.from({ length: 6 }, (_, i) => ({
        name: `${prefix}-${i}.epub`,
        path: `C:\\lib-${prefix}\\${prefix}-${i}.epub`,
        isDir: false,
        format: 'epub' as const,
        children: [],
      })),
    });

    const baseProps = {
      workspaces: [makeWorkspace('a')],
      recentFiles: [],
      favoriteFiles: [],
      readingProgress: {},
      bookTags: {},
      readingStats: { totalSeconds: 0, dailySeconds: {}, documentSeconds: {} },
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
    };

    const view = render(LibraryHome, { props: baseProps });
    await waitFor(() => {
      expect(getBookCoverMock).toHaveBeenCalledTimes(4);
    });
    expect(maxActiveCalls).toBe(4);

    // Rerender with a brand new set of 6 EPUBs while the first 4 IPC calls are still pending.
    await view.rerender({ ...baseProps, workspaces: [makeWorkspace('b')] });
    expect(maxActiveCalls).toBe(4);

    // Clear cache while requests are in flight; stale completions must not exceed cap or throw.
    clearBookCoverCache();
    while (resolvers.length > 0) {
      resolvers.shift()!({ dataUrl: 'data:image/png;base64,AAAA' });
    }
    await Promise.resolve();
    expect(maxActiveCalls).toBeLessThanOrEqual(4);
    view.unmount();
    clearBookCoverCache();
  });
});
