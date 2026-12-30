import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const readRepoFile = (relativePath: string): string =>
  readFileSync(resolve(REPO_ROOT, relativePath), 'utf8').replace(/\r\n/g, '\n');

const hitTestMock = vi.hoisted(() => vi.fn(() => null as { id: string; rect: DOMRect } | null));
vi.mock('../src/lib/annotations', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../src/lib/annotations')>();
  return { ...actual, hitTestAnnotationAtPoint: hitTestMock };
});

const invokeMock = vi.hoisted(() => vi.fn());
const intent = vi.hoisted(() => ({
  back: () => {},
  volume: (_direction: 'up' | 'down') => {},
  paging: vi.fn(),
  receive: (_event: { action: string; uris: string[] }) => {},
  consume: vi.fn(),
  stage: vi.fn(),
}));
vi.mock('../src/lib/androidBridge', async (original) => ({
  ...(await original<typeof import('../src/lib/androidBridge')>()),
  listenAndroidBack: async (cb: () => void) => {
    intent.back = cb;
    return () => {};
  },
  listenAndroidIntent: async (cb: typeof intent.receive) => {
    intent.receive = cb;
    return () => {};
  },
  androidConsumePendingIntents: intent.consume,
  androidSetVolumeKeyPaging: intent.paging,
  androidSelectionToolbar: async () => true,
  listenAndroidVolumeKey: async (cb: typeof intent.volume) => {
    intent.volume = cb;
    return () => { intent.volume = () => {}; };
  },
  importIncomingContentUris: intent.stage,
}));

const watcher = vi.hoisted(() => ({
  emit: (_event: { treeChanged: boolean; activeDocumentChanged: boolean }) => {},
}));
vi.mock('../src/lib/window', async (original) => ({
  ...(await original<typeof import('../src/lib/window')>()),
  subscribeWorkspaceChanged: async (cb: typeof watcher.emit) => {
    watcher.emit = cb;
    return () => {};
  },
}));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: invokeMock,
  addPluginListener: vi.fn(async () => ({ unregister: async () => {} })),
}));

vi.mock('../src/lib/api', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../src/lib/api')>();
  const mocked: Record<string, unknown> = {};
  for (const key of Object.keys(actual)) mocked[key] = vi.fn();
  // Keep the real forwarding wrapper so `invoke('get_dictionary_info')` is exercised.
  mocked.getDictionaryInfo = actual.getDictionaryInfo;
  return mocked;
});

import App from '../src/App.svelte';
import * as AppModule from '../src/App.svelte';
import * as api from '../src/lib/api';
import DictionaryPopover from '../src/lib/components/DictionaryPopover.svelte';
import * as DictionaryPopoverModule from '../src/lib/components/DictionaryPopover.svelte';
import ExternalLinkBar from '../src/lib/components/ExternalLinkBar.svelte';
import MarkdownView from '../src/lib/components/MarkdownView.svelte';
import TocSidebar from '../src/lib/components/TocSidebar.svelte';
import { DEFAULT_READER_PREFERENCES } from '../src/lib/typography';
import type {
  BacklinkEntry,
  BootstrapPayload,
  DictionaryInfo,
  RenderedDocument,
  TocItem,
  WorkspaceSnapshot,
} from '../src/lib/types';

const isStaleBacklinksError = (
  AppModule as unknown as { isStaleBacklinksError: (err: unknown) => boolean }
).isStaleBacklinksError;

const clampDictPopoverPosition = (
  DictionaryPopoverModule as unknown as {
    clampDictPopoverPosition: (
      rect: { left: number; top: number; bottom: number; width: number; height: number },
      viewport: { width: number; height: number },
      size?: { width: number; height: number } | null,
    ) => { x: number; y: number };
  }
).clampDictPopoverPosition;

const appSrc = readRepoFile('src/App.svelte');
const markdownSrc = readRepoFile('src/lib/components/MarkdownView.svelte');
const dictionarySrc = readRepoFile('src/lib/components/DictionaryPopover.svelte');
const externalBarSrc = readRepoFile('src/lib/components/ExternalLinkBar.svelte');

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const emptyBacklinks = () => ({ targetPath: '', items: [] as BacklinkEntry[], searchedFiles: 0, truncated: false });

const sampleToc: TocItem[] = [
  { id: 'intro', level: 1, title: '简介', line: 1 },
  { id: 'arch', level: 2, title: '架构设计', line: 12 },
];

function makeBacklink(title: string, path = 'C:\\vault\\ref.md'): BacklinkEntry {
  return {
    sourcePath: path,
    sourceTitle: title,
    sourceFileName: 'ref.md',
    workspaceRoot: 'C:\\vault',
    workspaceName: 'vault',
    relativePath: 'ref.md',
    line: 3,
    snippet: `参考 ${title}`,
    linkKind: 'wikilink',
  };
}

function makeMarkdownDoc(overrides: Partial<RenderedDocument> = {}): RenderedDocument {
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

function makeLogDoc(entries: string[], overrides: Partial<RenderedDocument> = {}): RenderedDocument {
  return {
    path: 'C:\\logs\\service.log',
    fileName: 'service.log',
    title: 'service',
    format: 'plain-text',
    dialect: { id: 'plain-text', name: '日志', rawHtmlPolicy: 'omit', extensions: ['log'] },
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

function makeTabularDoc(overrides: Partial<RenderedDocument> = {}): RenderedDocument {
  return {
    path: 'C:\\docs\\report.xlsx',
    fileName: 'report.xlsx',
    title: 'report',
    format: 'xlsx',
    dialect: { id: 'xlsx', name: 'Excel · XLSX', rawHtmlPolicy: 'omit', extensions: ['xlsx'] },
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

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

function makeWorkspace(): WorkspaceSnapshot {
  return {
    kind: 'folder',
    rootPath: 'C:\\vault',
    displayName: 'vault',
    fileCount: 2,
    truncated: false,
    initialFile: 'C:\\vault\\A.md',
    tree: [
      {
        name: 'A.md',
        path: 'C:\\vault\\A.md',
        isDir: false,
        format: 'markdown',
        modifiedAt: 200,
        children: [],
      },
      {
        name: 'B.md',
        path: 'C:\\vault\\B.md',
        isDir: false,
        format: 'markdown',
        modifiedAt: 150,
        children: [],
      },
    ],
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
    appVersion: '1.5.0',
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
    openedFileExplicitly: false,
    consumedLaunchToken: 1,
    ...overrides,
  };
}

beforeEach(() => {
  Object.defineProperty(window, 'innerWidth', { configurable: true, writable: true, value: 1280 });
  Object.defineProperty(window, 'innerHeight', { configurable: true, writable: true, value: 800 });
  invokeMock.mockReset();
  invokeMock.mockResolvedValue(null);
  intent.consume.mockResolvedValue({ items: [], overflow: false });
  intent.stage.mockResolvedValue(22);
  vi.mocked(api.saveReadingPosition).mockResolvedValue(undefined);
  vi.mocked(api.getBookCover).mockResolvedValue({ dataUrl: null });
  vi.mocked(api.bootstrapSession).mockResolvedValue(makeBootstrap());
  vi.mocked(api.listBacklinks).mockResolvedValue(emptyBacklinks());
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
  hitTestMock.mockReset();
  hitTestMock.mockReturnValue(null);
});

async function mountReader(overrides: Partial<BootstrapPayload> = {}) {
  const doc = makeMarkdownDoc();
  vi.mocked(api.bootstrapSession).mockResolvedValue(
    makeBootstrap({ activeDocument: doc, openedFileExplicitly: true, consumedLaunchToken: 1, ...overrides }),
  );
  return render(App);
}

describe('Reader session regression checks', () => {
  it.each([true, false])('waits for desktop bootstrap before deciding to show the welcome page (empty=%s)', async empty => {
    const boot = deferred<BootstrapPayload>();
    vi.mocked(api.bootstrapSession).mockReturnValueOnce(boot.promise);
    const { container } = render(App);
    await screen.findByText('正在加载书架…');
    expect(container.querySelector('.lib-welcome')).toBeNull();
    boot.resolve(makeBootstrap(empty ? { workspaces: [], workspace: null } : {}));
    await waitFor(() => expect(screen.queryByText('正在加载书架…')).toBeNull());
    expect(!!container.querySelector('.lib-welcome')).toBe(empty);
  });

  it('pauses both native and queued volume turns while editing a PDF excerpt and resumes on close', async () => {
    vi.doMock('../src/lib/components/PdfView.svelte', () => import('./fixtures/PdfSelectionStub.svelte'));
    window.innerWidth = 395;
    localStorage.setItem('reed.mobileReaderPrefs.v1', JSON.stringify({ volumeKeyPaging: true }));
    const step = vi.fn();
    window.addEventListener('pdf-page-step', step);
    try {
      const ui = await mountReader({
        isMobile: true, activeDocument: makeMarkdownDoc({ path: '/a.pdf', fileName: 'a.pdf', format: 'pdf' }),
      });
      const node = (await screen.findByText('正文段落')).firstChild!;
      await waitFor(() => expect(intent.paging).toHaveBeenLastCalledWith(true));
      const selection = window.getSelection()!;
      const range = document.createRange();
      range.setStart(node, 0);
      range.setEnd(node, 2);
      selection.removeAllRanges();
      selection.addRange(range);
      vi.spyOn(selection.getRangeAt(0), 'getBoundingClientRect').mockReturnValue(new DOMRect(10, 190, 50, 20));
      document.dispatchEvent(new Event('selectionchange'));
      await fireEvent.click(await screen.findByRole('button', { name: '摘录' }));
      const draft = await screen.findByLabelText('摘录笔记') as HTMLTextAreaElement;
      await fireEvent.input(draft, { target: { value: '保留这段草稿' } });
      expect(intent.paging).toHaveBeenLastCalledWith(false);
      intent.volume('down');
      expect(step).not.toHaveBeenCalled();
      expect(draft.closest('dialog')?.open).toBe(true);
      expect(draft.value).toBe('保留这段草稿');
      intent.back();
      await waitFor(() => expect(intent.paging).toHaveBeenLastCalledWith(true));
      expect(ui.container.querySelector('dialog[open]')).toBeNull();
      intent.volume('down');
      expect(step).toHaveBeenCalledOnce();
    } finally {
      vi.doUnmock('../src/lib/components/PdfView.svelte');
      window.removeEventListener('pdf-page-step', step);
      localStorage.removeItem('reed.mobileReaderPrefs.v1');
      window.getSelection()?.removeAllRanges();
    }
  });

  it.each([true, false])('limits the Android remove-copy action to managed files (managed=%s)', async (managed) => {
    const root = managed ? '/app/library' : '/app/synced/vault';
    const path = root + '/Book.md';
    const ws: WorkspaceSnapshot = {
      ...makeWorkspace(), kind: managed ? 'single-file' : 'folder',
      rootPath: managed ? path : root, initialFile: path, fileCount: 1,
      tree: [{ ...makeWorkspace().tree[0], name: 'Book.md', path }],
    };
    await mountReader({
      workspace: ws, workspaces: [ws], isMobile: true, mobileLibraryRoot: '/app/library',
      activeDocument: null, consumedLaunchToken: null,
    });
    const more = await screen.findByRole('button', { name: '更多操作 Book' });
    await waitFor(() => expect(more.hasAttribute('disabled')).toBe(false));
    await fireEvent.click(more);
    await screen.findByText('打开阅读');
    expect(!!screen.queryByText('移除本地副本…')).toBe(managed);
  });

  it.each([0.5, 0.95, 0.999, 1])('prioritizes the last unfinished book at progress %s on desktop', async (progress) => {
    const recentFiles = ['B', 'A'].map((name, i) => ({
      path: 'C:\\vault\\' + name + '.md', title: 'Doc ' + name, fileName: name + '.md',
      lastOpenedAt: 1760000000 - i * 400,
    }));
    const { container } = await mountReader({
      recentFiles, activeDocument: null, consumedLaunchToken: null,
      readingProgress: { 'c:/vault/a.md': progress === 1 ? 1 : 0.3, 'c:/vault/b.md': progress },
    });
    await screen.findByRole('button', { name: '批量管理' });
    if (progress === 1) {
      expect(container.querySelector('.bento-continue-title')).toBeNull();
    } else {
      expect(container.querySelector('.bento-continue-title')?.textContent?.trim()).toBe('Doc B');
      if (progress === 0.999) expect(container.querySelector('[aria-label="Doc B 阅读进度"]')?.getAttribute('aria-valuenow')).toBe('99');
    }
  });

  it.each([false, true])('reconnects a shelf even when every root is offline (mobile=%s)', async (isMobile) => {
    const ws = makeWorkspace();
    vi.mocked(api.refreshActiveWorkspace).mockResolvedValueOnce({
      workspace: ws, workspaces: [ws], unavailableTargets: [], readingProgress: { 'c:/vault/a.md': 0.63 },
    });
    await mountReader({
      workspace: null, workspaces: [], activeDocument: null, consumedLaunchToken: null, isMobile,
      unavailableTargets: [{ path: ws.rootPath, kind: 'folder' }],
    });
    await fireEvent.click(await screen.findByText('1 项暂时不可用'));
    expect(document.body.textContent).toContain(ws.rootPath);
    await fireEvent.click(screen.getByRole('button', { name: '重新连接' }));
    await waitFor(() => expect(api.refreshActiveWorkspace).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByText('1 项暂时不可用')).toBeNull());
    expect(screen.queryByText('已刷新工作区')).toBeTruthy();
  });

  it('removes an offline entry without opening or deleting its file', async () => {
    const path = 'C:\\offline\\book.md';
    vi.mocked(api.closeWorkspaceRoot).mockResolvedValueOnce({
      workspace: null, workspaces: [], activeChanged: false, document: null, position: null,
      recentFiles: [], favoriteFiles: [],
    });
    await mountReader({
      workspace: null, workspaces: [], activeDocument: null, consumedLaunchToken: null,
      unavailableTargets: [{ path, kind: 'single-file' }],
    });
    await fireEvent.click(await screen.findByText('1 项暂时不可用'));
    await fireEvent.click(screen.getByRole('button', { name: '移出书架' }));
    await waitFor(() => expect(api.closeWorkspaceRoot).toHaveBeenCalledWith(path, null, 1, expect.any(Number)));
    await waitFor(() => expect(screen.queryByText('1 项暂时不可用')).toBeNull());
    expect(api.readMarkdownFile).not.toHaveBeenCalled();
  });

  it('reads an explicit desktop file on cold launch without an event token', async () => {
    await mountReader({ openedFileExplicitly: true, consumedLaunchToken: null });
    await screen.findByText(/Hello world from A/);
  });

  it('keeps a restored document on the shelf when a failed event was consumed', async () => {
    const { container } = await mountReader({ openedFileExplicitly: false, consumedLaunchToken: 7 });
    await waitFor(() => expect(container.querySelector('.library-shell')).not.toBeNull());
    expect(screen.queryByText(/Hello world from A/)).toBeNull();
  });

  it('starts on the Android shelf even if the host restores the last document', async () => {
    window.innerWidth = 390;
    await mountReader({ isMobile: true, openedFileExplicitly: false, consumedLaunchToken: null });
    await screen.findByRole('button', { name: '更多操作 A' });
    expect(screen.queryByText(/Hello world from A/)).toBeNull();
    expect(api.saveReadingPosition).not.toHaveBeenCalled();
  });

  it('opens the last Android book only after tapping Continue on the shelf', async () => {
    const doc = makeMarkdownDoc();
    const recentFiles = [{ path: doc.path!, fileName: 'A.md', title: doc.title, lastOpenedAt: 200 }];
    const position = { scrollTop: 120, scrollRatio: 0.63, activeHeadingId: null, updatedAt: 200 };
    vi.mocked(api.readMarkdownFile).mockResolvedValueOnce({
      workspace: makeWorkspace(), document: doc, position, recentFiles,
    });
    await mountReader({
      isMobile: true, activeDocument: null, consumedLaunchToken: null,
      recentFiles, readingProgress: { 'c:/vault/a.md': 0.63 },
    });
    const resume = await screen.findByRole('button', { name: /继续阅读.*Doc A.*63%/ });
    await waitFor(() => expect(resume.hasAttribute('disabled')).toBe(false));
    expect(api.readMarkdownFile).not.toHaveBeenCalled();
    await fireEvent.click(resume);
    await screen.findByText(/Hello world from A/);
    expect(api.readMarkdownFile).toHaveBeenCalledWith(doc.path, 1, expect.any(Number));
  });

  it.each(['cold', 'running'])('opens the shelf Continue card from the Android widget (%s)', async (when) => {
    const doc = makeMarkdownDoc();
    const recentFiles = [{ path: doc.path!, fileName: 'A.md', title: doc.title, lastOpenedAt: 200 }];
    const event = { action: 'continue', uris: [] };
    vi.mocked(api.readMarkdownFile).mockResolvedValueOnce({
      workspace: makeWorkspace(), document: doc, position: null, recentFiles,
    });
    if (when === 'cold') intent.consume.mockResolvedValueOnce({ items: [event], overflow: false });
    await mountReader({
      isMobile: true, activeDocument: null, consumedLaunchToken: null, recentFiles,
      readingProgress: { 'c:/vault/a.md': 0.63 },
    });
    if (when === 'running') {
      await screen.findByRole('button', { name: /继续阅读.*Doc A/ });
      intent.receive(event);
    }
    await screen.findByText(/Hello world from A/);
    expect(api.readMarkdownFile).toHaveBeenCalledTimes(1);
    expect(intent.stage).not.toHaveBeenCalled();
  });

  it.each(['success', 'failure'])('discards an outdated Android Continue result (%s)', async outcome => {
    const doc = makeMarkdownDoc();
    const recentFiles = [{ path: doc.path!, fileName: 'A.md', title: doc.title, lastOpenedAt: 200 }];
    const first = deferred<Awaited<ReturnType<typeof api.readMarkdownFile>>>();
    const response = { workspace: makeWorkspace(), document: doc, position: null, recentFiles };
    vi.mocked(api.readMarkdownFile).mockReturnValueOnce(first.promise).mockResolvedValueOnce(response);
    await mountReader({
      isMobile: true, activeDocument: null, consumedLaunchToken: null, recentFiles,
      readingProgress: { 'c:/vault/a.md': 0.63 },
    });
    await screen.findByRole('button', { name: /继续阅读.*Doc A/ });
    intent.receive({ action: 'continue', uris: [] });
    await waitFor(() => expect(api.readMarkdownFile).toHaveBeenCalledTimes(1));
    intent.receive({ action: 'recent', uris: [] });
    await waitFor(() => expect(document.querySelector('.mobile-home-nav [aria-current="page"]')?.textContent).toMatch(/最近/));
    if (outcome === 'failure') first.reject(new Error('过期的打开失败'));
    else first.resolve(response);
    await waitFor(() => expect(screen.queryByText(/正在切换文档/)).toBeNull());
    expect(screen.queryByText(/过期的打开失败|Hello world from A/)).toBeNull();
    intent.receive({ action: 'continue', uris: [] });
    await screen.findByText(/Hello world from A/);
    expect(api.readMarkdownFile).toHaveBeenCalledTimes(2);
  });

  it('keeps the shelf visible when no Android book can be resumed', async () => {
    intent.consume.mockResolvedValueOnce({ items: [{ action: 'continue', uris: [] }], overflow: false });
    await mountReader({ isMobile: true, activeDocument: null, consumedLaunchToken: null });
    await screen.findByText('暂无可继续阅读的书籍，已打开书架');
    expect(api.readMarkdownFile).not.toHaveBeenCalled();
    expect(intent.stage).not.toHaveBeenCalled();
  });

  it('routes cold and live Android shortcuts without importing files or replaying startup', async () => {
    intent.consume.mockResolvedValueOnce({ items: [{ action: 'recent', uris: [] }], overflow: false });
    await mountReader({ isMobile: true, activeDocument: null, consumedLaunchToken: null });
    const active = () => document.querySelector('.mobile-home-nav [aria-current="page"]')?.textContent?.trim();
    await waitFor(() => expect(active()).toBe('最近'));
    intent.receive({ action: 'annotations', uris: [] });
    await screen.findByRole('dialog', { name: '全局批注汇总' });
    expect(active()).toBe('知识');
    intent.receive({ action: 'shelf', uris: [] });
    await waitFor(() => expect(active()).toBe('书架'));
    expect(screen.queryByRole('dialog', { name: '全局批注汇总' })).toBeNull();
    expect(intent.stage).not.toHaveBeenCalled();
  });

  it('ignores an old shortcut when an external document already won startup', async () => {
    const startup = deferred<{ action: string; uris: string[] }>();
    intent.consume.mockReturnValueOnce(startup.promise.then(request => ({ items: [request], overflow: false })));
    vi.mocked(api.openAuthorizedTarget).mockResolvedValueOnce(openedAndroidBook('C'));
    await mountReader({ isMobile: true });
    await screen.findByText(/Hello world from A/);
    intent.receive({ action: 'view', uris: ['content://docs/C.md'] });
    await screen.findByText('New body C');
    startup.resolve({ action: 'shelf', uris: [] });
    await wait(0);
    expect(screen.getByText('New body C')).toBeTruthy();
  });

  it.each(['cold', 'running'])('opens the requested Android VIEW document (%s)', async (when) => {
    const payload = { action: 'view', uris: ['content://docs/B.md'] };
    const b = makeMarkdownDoc({
      path: 'C:\\vault\\B.md', fileName: 'B.md', title: 'Doc B', html: '<p>Body B</p>',
    });
    vi.mocked(api.openAuthorizedTarget).mockResolvedValue({
      workspace: makeWorkspace(), workspaces: [makeWorkspace()], document: b,
      position: null, recentFiles: [], openedFileExplicitly: true,
    });
    if (when === 'cold') intent.consume.mockResolvedValueOnce({ items: [payload], overflow: false });
    await mountReader(when === 'cold'
      ? { isMobile: true, activeDocument: null, consumedLaunchToken: null }
      : { isMobile: true });
    if (when === 'running') {
      await screen.findByText(/Hello world from A/);
      intent.receive(payload);
    }
    await screen.findByText('Body B');
    expect(intent.stage).toHaveBeenCalledWith(payload.uris, 'browse');
    expect(api.openAuthorizedTarget).toHaveBeenCalledWith(22, 1, expect.any(Number), 'browse');
    expect(screen.queryByText(/Hello world from A/)).toBeNull();
  });

  function openedAndroidBook(name: string) {
    const document = makeMarkdownDoc({
      path: 'C:\\vault\\' + name + '.md', fileName: name + '.md',
      title: 'Doc ' + name, html: '<p>New body ' + name + '</p>',
    });
    return {
      workspace: makeWorkspace(), workspaces: [makeWorkspace()], document,
      position: null, recentFiles: [], openedFileExplicitly: true,
    };
  }

  it('ignores a startup VIEW received after a live VIEW already opened', async () => {
    const startup = deferred<{ action: string; uris: string[] }>();
    intent.consume.mockReturnValueOnce(startup.promise.then(request => ({ items: [request], overflow: false })));
    vi.mocked(api.openAuthorizedTarget).mockResolvedValueOnce(openedAndroidBook('C'));
    await mountReader({ isMobile: true });
    await screen.findByText(/Hello world from A/);
    intent.receive({ action: 'view', uris: ['content://docs/C.md'] });
    await screen.findByText('New body C');
    startup.resolve({ action: 'view', uris: ['content://docs/B.md'] });
    await wait(0);
    expect(intent.stage.mock.calls).toEqual([[['content://docs/C.md'], 'browse']]);
    expect(screen.getByText('New body C')).toBeTruthy();
  });

  it('ignores a slow Android VIEW after a later document has opened', async () => {
    const slow = deferred<number>();
    intent.stage.mockImplementationOnce(() => slow.promise).mockResolvedValueOnce(32);
    vi.mocked(api.openAuthorizedTarget).mockImplementation(async (token) =>
      openedAndroidBook(token === 31 ? 'B' : 'C'),
    );
    await mountReader({ isMobile: true });
    await screen.findByText(/Hello world from A/);
    intent.receive({ action: 'view', uris: ['content://docs/B.md'] });
    intent.receive({ action: 'view', uris: ['content://docs/C.md'] });
    await screen.findByText('New body C');
    slow.resolve(31);
    await wait(0);
    expect(screen.queryByText('New body B')).toBeNull();
    expect(screen.queryByText('New body C')).toBeTruthy();
    expect(vi.mocked(api.openAuthorizedTarget).mock.calls.map(c => c[0])).toEqual([32]);
  });

  it.each(['success', 'error'])('ignores an older VIEW %s while the newer file is being copied', async (outcome) => {
    const openingB = deferred<Awaited<ReturnType<typeof api.openAuthorizedTarget>>>();
    const copyingC = deferred<number>();
    intent.stage.mockResolvedValueOnce(31).mockImplementationOnce(() => copyingC.promise);
    vi.mocked(api.openAuthorizedTarget)
      .mockImplementationOnce(() => openingB.promise)
      .mockResolvedValueOnce(openedAndroidBook('C'));
    await mountReader({ isMobile: true });
    await screen.findByText(/Hello world from A/);
    intent.receive({ action: 'view', uris: ['content://docs/B.md'] });
    await waitFor(() => expect(api.openAuthorizedTarget).toHaveBeenCalledTimes(1));
    intent.receive({ action: 'view', uris: ['content://docs/C.md'] });
    if (outcome === 'error') openingB.reject(new Error('B 打开失败'));
    else openingB.resolve(openedAndroidBook('B'));
    await wait(0);
    expect(screen.queryByText('B 打开失败')).toBeNull();
    expect(screen.queryByText('New body B')).toBeNull();
    expect(screen.queryByText(/Hello world from A/)).toBeTruthy();
    copyingC.resolve(32);
    await screen.findByText('New body C');
  });

  it('keeps the manual selection when a pending Android VIEW finishes', async () => {
    const slow = deferred<number>();
    intent.stage.mockImplementationOnce(() => slow.promise);
    vi.mocked(api.openAuthorizedTarget).mockResolvedValue(openedAndroidBook('B'));
    await mountReader({ isMobile: true, openedFileExplicitly: false, consumedLaunchToken: null });
    await waitFor(() => expect(intent.consume).toHaveBeenCalledTimes(1));
    const [book] = await screen.findAllByRole('button', { name: /^打开 (Doc )?A(\.md)?$/i });
    intent.receive({ action: 'view', uris: ['content://docs/B.md'] });
    await fireEvent.click(book);
    await screen.findByText(/Hello world from A/);
    slow.resolve(31);
    await wait(0);
    expect(api.openAuthorizedTarget).not.toHaveBeenCalled();
    expect(screen.queryByText(/Hello world from A/)).toBeTruthy();
  });

  it('keeps the newest listener result when two document refreshes finish in reverse order', async () => {
    const slow = deferred<RenderedDocument>();
    vi.mocked(api.refreshActiveDocument)
      .mockReturnValueOnce(slow.promise)
      .mockResolvedValueOnce(makeMarkdownDoc({ html: '<p>Newest revision</p>' }));
    await mountReader();
    await screen.findByText(/Hello world from A/);
    watcher.emit({ treeChanged: false, activeDocumentChanged: true });
    watcher.emit({ treeChanged: false, activeDocumentChanged: true });
    await screen.findByText('Newest revision');
    slow.resolve(makeMarkdownDoc({ html: '<p>Earlier revision</p>' }));
    await wait(0);
    expect(api.refreshActiveDocument).toHaveBeenCalledTimes(2);
    expect(screen.queryByText('Earlier revision')).toBeNull();
    expect(screen.getByText('Newest revision')).toBeTruthy();
  });

  it('labels a cached page when an offline document cannot be read again', async () => {
    vi.mocked(api.refreshActiveDocument).mockRejectedValueOnce(new Error('not found'));
    await mountReader();
    await screen.findByText(/Hello world from A/);
    watcher.emit({ treeChanged: false, activeDocumentChanged: true });
    await screen.findByText(/重新读取失败，当前显示的是缓存内容/);
    expect(screen.queryByText(/Hello world from A/)).toBeTruthy();
  });

  it.each([false, true])('reads the replacement document after reconnecting (saved progress=%s)', async (saved) => {
    const file = makeWorkspace().tree[0];
    const ws: WorkspaceSnapshot = {
      kind: 'single-file', rootPath: file.path, displayName: file.name, initialFile: file.path,
      fileCount: 1, truncated: false, tree: [file],
    };
    const updated = { ...ws, tree: [{ ...file, modifiedAt: 901 }] };
    vi.mocked(api.refreshActiveWorkspace).mockResolvedValueOnce({
      workspace: null, workspaces: [], unavailableTargets: [{ path: ws.rootPath, kind: ws.kind }], readingProgress: {},
    }).mockResolvedValueOnce({
      workspace: updated, workspaces: [updated], unavailableTargets: [], readingProgress: {},
    });
    vi.mocked(api.refreshActiveDocument).mockRejectedValueOnce(new Error('not found'));
    vi.mocked(api.readMarkdownFile).mockResolvedValue({
      document: makeMarkdownDoc({ html: '<p>Replacement A.</p>' }),
      position: saved ? { scrollTop: 51, scrollRatio: 0.63, activeHeadingId: null, updatedAt: 99 } : null,
      recentFiles: [], workspace: updated,
    });
    await mountReader({ workspace: ws, workspaces: [ws] });
    await screen.findByText(/Hello world from A/);
    await fireEvent.click(await screen.findByRole('button', { name: '返回书架' }));
    await waitFor(() => expect(screen.queryByText(/Hello world from A/)).toBeNull());
    watcher.emit({ treeChanged: true, activeDocumentChanged: true });
    await fireEvent.click(await screen.findByText('1 项暂时不可用'));
    await fireEvent.click(await screen.findByRole('button', { name: '重新连接' }));
    await screen.findByText('已刷新工作区');
    const cards = await screen.findAllByRole('button', { name: /^打开 (Doc )?A(\.md)?$/i });
    await fireEvent.click(cards[0]);
    if (saved) {
      await screen.findByRole('dialog', { name: '确认文件是否仍是同一本书' });
      expect(screen.queryByText('Replacement A.')).toBeNull();
      await fireEvent.click(screen.getByRole('button', { name: '取消打开' }));
      expect(screen.queryByText('Replacement A.')).toBeNull();
      await fireEvent.click(cards[0]);
      await fireEvent.click(await screen.findByRole('button', { name: '是同一本书，继续打开' }));
    }
    await screen.findByText('Replacement A.');
    expect(api.refreshActiveWorkspace).toHaveBeenCalledTimes(2);
    expect(api.refreshActiveDocument).toHaveBeenCalledTimes(1);
    expect(api.readMarkdownFile).toHaveBeenCalledTimes(saved ? 2 : 1);
    expect(screen.queryByText(/Hello world from A/)).toBeNull();
  });

  it('returns progress with an Android share and imports consecutive shares in order', async () => {
    const first = deferred<number>();
    intent.stage.mockImplementationOnce(() => first.promise).mockResolvedValueOnce(51);
    vi.mocked(api.openAuthorizedTarget).mockResolvedValue({
      workspace: makeWorkspace(), workspaces: [makeWorkspace()], document: null, position: null, recentFiles: [],
      shelfImport: { requested: 1, added: 1, covered: 0, failed: 0, readingProgress: { 'c:/vault/a.md': 0.63 } },
    });
    await mountReader({ isMobile: true, consumedLaunchToken: null, activeDocument: null });
    await screen.findByRole('button', { name: '更多操作 A' });
    intent.receive({ action: 'send', uris: ['content://docs/A.md'] });
    intent.receive({ action: 'send', uris: ['content://docs/B.md'] });
    await waitFor(() => expect(intent.stage).toHaveBeenCalledTimes(1));
    first.resolve(50);
    await screen.findByRole('button', { name: /继续阅读.*63%/ });
    await waitFor(() => expect(vi.mocked(api.openAuthorizedTarget).mock.calls.map(c => c[0])).toEqual([50, 51]));
    expect(screen.queryByText(/Hello world from A/)).toBeNull();
  });

  it('keeps the original document when an Android VIEW target fails to open', async () => {
    vi.mocked(api.openAuthorizedTarget).mockRejectedValueOnce(new Error('目标不可读'));
    await mountReader({ isMobile: true });
    await screen.findByText(/Hello world from A/);
    intent.receive({ action: 'view', uris: ['content://docs/B.md'] });
    await screen.findByText('目标不可读');
    expect(screen.queryByText(/Hello world from A/)).toBeTruthy();
    expect(screen.queryByText('已导入书架')).toBeNull();
  });

  it('imports shared Android files without replacing the current document', async () => {
    vi.mocked(api.openAuthorizedTarget).mockResolvedValue({
      workspace: makeWorkspace(), workspaces: [makeWorkspace()], document: null,
      position: null, recentFiles: [], shelfImport: { requested: 2, added: 1, covered: 1, failed: 0 },
    });
    await mountReader({ isMobile: true });
    await screen.findByText(/Hello world from A/);
    intent.receive({ action: 'send_multiple', uris: ['content://docs/B.md', 'content://docs/C.md'] });
    await screen.findByText(/已选 2 项，新增 1 项，已包含 1 项/);
    expect(api.openAuthorizedTarget).toHaveBeenCalledWith(22, 1, expect.any(Number), 'import');
    expect(screen.queryByText(/Hello world from A/)).toBeTruthy();
  });

  it('keeps a failed position visible and retries the exact snapshot from the shelf', async () => {
    vi.mocked(api.saveReadingPosition).mockRejectedValue(new Error('disk full'));
    await mountReader({ isMobile: true });
    await screen.findByText(/Hello world from A/);
    await fireEvent.click(await screen.findByRole('button', { name: '返回书架' }));
    await screen.findByText(/阅读进度未保存.*disk full/);
    await waitFor(() => expect(screen.queryByText(/Hello world from A/)).toBeNull());
    const call = vi.mocked(api.saveReadingPosition).mock.calls.find((args) => args[2] === true);
    expect(call).toBeTruthy();
    vi.mocked(api.saveReadingPosition).mockResolvedValue(undefined);
    await fireEvent.click(screen.getByRole('button', { name: '重试保存' }));
    expect(api.saveReadingPosition).toHaveBeenLastCalledWith(...call!);
    await waitFor(() => expect(screen.queryByText(/阅读进度未保存/)).toBeNull());
  });

  it('submits only visible books when filtering a desktop batch selection', async () => {
    const files = ['paper.pdf', 'guide.md'].map((name) => ({
      name, path: 'C:\\in\\' + name, format: name.endsWith('.pdf') ? 'pdf' as const : 'markdown' as const,
      isDir: false, children: [],
    }));
    const workspaces: WorkspaceSnapshot[] = files.map((f) => ({
      kind: 'single-file', rootPath: f.path, displayName: f.name, initialFile: f.path,
      tree: [f], fileCount: 1, truncated: false,
    }));
    vi.mocked(api.batchRemoveLibraryItems).mockResolvedValue({
      workspaces: [], activeChanged: false, workspace: null, document: null, position: null,
      recentFiles: [], favoriteFiles: [],
    });
    await mountReader({ workspaces, activeDocument: null, consumedLaunchToken: null });
    await fireEvent.click(await screen.findByRole('button', { name: '批量管理' }));
    await fireEvent.click(screen.getByRole('button', { name: '全选当前' }));
    await fireEvent.click(screen.getByRole('button', { name: 'PDF' }));
    expect(screen.getByText('已选 1 项')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: '批量移出书架' }));
    expect(vi.mocked(api.batchRemoveLibraryItems).mock.calls[0][0]).toEqual([files[0].path]);
  });
  it('does not restore a closed active tab during the next asynchronous read', async () => {
    const a = makeMarkdownDoc();
    const b = makeMarkdownDoc({
      path: 'C:\\vault\\B.md', fileName: 'B.md', title: 'Doc B', html: '<p>Body B</p>',
    });
    const key = 'reed:open-tabs';
    const savedTabs = [a, b].map(({ path, fileName, title, format }) => ({ path, fileName, title, format }));
    localStorage.setItem(key, JSON.stringify(savedTabs));
    try {
      const next = deferred<Awaited<ReturnType<typeof api.readMarkdownFile>>>();
      vi.mocked(api.readMarkdownFile).mockImplementationOnce(() => next.promise);
      vi.mocked(api.saveReadingPosition).mockResolvedValue(undefined);
      await mountReader();
      await screen.findByText(/Hello world from A/);
      await fireEvent.click(await screen.findByRole('button', { name: '关闭标签 Doc A' }));
      await waitFor(() => expect(api.readMarkdownFile).toHaveBeenCalled());
      next.resolve({ document: b, workspace: makeWorkspace(), position: null, recentFiles: [] });
      await screen.findByText(/Body B/);
      expect(JSON.parse(localStorage.getItem(key) ?? '[]')).toEqual([savedTabs[1]]);
    } finally {
      localStorage.removeItem(key);
    }
  });

  it('keeps the active tab when opening its replacement fails', async () => {
    const a = makeMarkdownDoc();
    const b = makeMarkdownDoc({ path: 'C:\\vault\\gone.md', fileName: 'gone.md', title: 'Gone' });
    const key = 'reed:open-tabs';
    const saved = [a, b].map(({ path, fileName, title, format }) => ({ path, fileName, title, format }));
    localStorage.setItem(key, JSON.stringify(saved));
    try {
      vi.mocked(api.saveReadingPosition).mockResolvedValue(undefined);
      vi.mocked(api.readMarkdownFile).mockRejectedValueOnce(new Error('替代文件读取失败'));
      await mountReader();
      await screen.findByText(/Hello world from A/);
      await fireEvent.click(await screen.findByRole('button', { name: '关闭标签 Doc A' }));
      await screen.findByText(/替代文件读取失败/);
      expect(screen.queryByText(/Hello world from A/)).toBeTruthy();
      await waitFor(() => expect(JSON.parse(localStorage.getItem(key) ?? '[]')).toEqual(saved));
    } finally {
      localStorage.removeItem(key);
    }
  });

  it('refreshes the active chapter, bookmarks and annotations without saving the pre-restore chapter again', async () => {
    const doc = makeMarkdownDoc({
      section: { index: 7, total: 10, title: 'Chapter 8', hasPrev: true, hasNext: true },
    });
    const path = doc.path!;
    const next = makeMarkdownDoc({
      html: '<p>RESTORED CHAPTER</p>',
      section: { index: 2, total: 10, title: 'Chapter 3', hasPrev: true, hasNext: true },
    });
    const ws = makeWorkspace();
    const restored = { scrollRatio: 0.5, scrollTop: 50, sectionIndex: 2, activeHeadingId: null, updatedAt: 200 };
    vi.mocked(api.previewSyncBackup).mockResolvedValueOnce({
      token: 40, version: 2, sections: ['positions', 'bookmarks'], targets: [path],
      documents: [{
        index: 0, sourcePath: path, bookId: 'a', sample: null, kind: 'exact', target: 0,
        candidates: [0], parts: ['positions', 'bookmarks'], conflicts: ['positions'],
        existingParts: ['positions'], addedAnnotations: 0, conflictCopies: 0, issue: null,
      }],
    });
    vi.mocked(api.applySyncBackupSelection).mockResolvedValueOnce({
      theme: 'dark', preferences: { ...DEFAULT_READER_PREFERENCES }, restoredDocuments: 1,
      mergedAnnotations: 0, conflictCopies: 0, skippedAnnotations: 0, unmatchedDocuments: 0,
      shelf: { workspace: ws, workspaces: [ws], readingProgress: { [path]: 0.25 } },
      favoriteFiles: [], bookTags: {}, bookMetadata: {}, changedPositions: [path],
      readingStats: { totalSeconds: 42, dailySeconds: {}, documentSeconds: {} },
    });
    vi.mocked(api.readMarkdownFile).mockResolvedValueOnce({
      document: next, workspace: ws, position: restored, recentFiles: [],
    });
    await mountReader({ activeDocument: doc });
    await screen.findByText(/Hello world from A/);
    await openAppSettings();
    await fireEvent.click(await screen.findByRole('button', { name: '导入' }));
    await fireEvent.click(await screen.findByText('采用备份'));
    vi.mocked(api.saveReadingPosition).mockClear();
    vi.mocked(api.listAnnotations).mockClear();
    vi.mocked(api.listBookmarks).mockClear();
    await fireEvent.click(screen.getByText('确认恢复（1 本）'));
    await screen.findByText('恢复完成');
    await screen.findByText('RESTORED CHAPTER');
    expect(api.listAnnotations).toHaveBeenCalledWith(path);
    expect(api.listBookmarks).toHaveBeenCalledWith(path);
    expect(api.bootstrapSession).toHaveBeenCalledOnce();
    expect(api.importSyncBackup).not.toHaveBeenCalled();
    window.dispatchEvent(new Event('beforeunload'));
    expect(api.saveReadingPosition).not.toHaveBeenCalled();
    await fireEvent.click(await screen.findByText('完成'));
    window.dispatchEvent(new Event('beforeunload'));
    await waitFor(() => expect(api.saveReadingPosition).toHaveBeenCalledWith(
      path, expect.objectContaining({ sectionIndex: 2 }), true,
    ));
    expect(vi.mocked(api.saveReadingPosition).mock.calls.some(([, p]) => p.sectionIndex === 7)).toBe(false);
  });

  it.each(['closed', 'changed', 'failure'])('resets only a successfully removed active Android font (%s)', async state => {
    const remove = deferred<void>();
    const font = { name: '正文.ttf', id: '123456789abcdef0'.repeat(2) };
    invokeMock.mockImplementation(async command => {
      if (command === 'android_list_fonts') return [font];
      if (command === 'android_remove_font') return remove.promise;
      if (command === 'android_read_font') return new ArrayBuffer(0);
      return null;
    });
    vi.mocked(api.setReaderPreferences).mockImplementation(async prefs => prefs);
    await mountReader({
      isMobile: true, consumedLaunchToken: 1,
      preferences: { ...DEFAULT_READER_PREFERENCES, fontFamily: 'serif', customFontFamily: 'ReedFont_' + font.id },
    });
    await screen.findByText(/Hello world from A/);
    await fireEvent.click(await screen.findByText('排版'));
    await fireEvent.click(await screen.findByRole('button', { name: '删除 正文.ttf' }));
    await fireEvent.click(await screen.findByText('确认删除'));
    expect(invokeMock).toHaveBeenCalledWith('android_remove_font', { id: font.id });
    if (state === 'failure') {
      remove.reject(new Error('字体正在使用'));
      await screen.findByText(/字体正在使用/);
      expect(api.setReaderPreferences).not.toHaveBeenCalled();
      expect(screen.getByText(font.name).getAttribute('aria-pressed')).toBe('true');
      return;
    }
    if (state === 'changed') await fireEvent.click(screen.getByText('楷体'));
    intent.back();
    await waitFor(() => expect(screen.queryByText(font.name)).toBeNull());
    remove.resolve();
    await waitFor(() => expect(api.setReaderPreferences).toHaveBeenCalledTimes(1));
    expect(api.setReaderPreferences).toHaveBeenLastCalledWith(expect.objectContaining({
      customFontFamily: '', fontFamily: state === 'changed' ? 'kai' : 'serif',
    }));
  });

  it('keeps the Android source editor above the shelf until both Back steps complete', async () => {
    invokeMock.mockImplementation(async command => {
      if (command === 'list_sources') return { sources: [], warning: null };
      if (command === 'list_serial_books') return [];
      return null;
    });
    const push = vi.spyOn(history, 'pushState');
    try {
      await mountReader({ isMobile: true, consumedLaunchToken: null, activeDocument: null, workspaces: [], workspace: null });
      const open = await screen.findByRole('button', { name: /远程书库.*连接书源/ });
      await waitFor(() => expect(open.hasAttribute('disabled')).toBe(false));
      await fireEvent.click(open);
      await screen.findByText('连接你的第一座书库');
      expect(push).toHaveBeenCalledWith({ reedMobileLayer: true }, '');
      await fireEvent.click(screen.getByText('＋ 添加书库'));
      await screen.findByRole('heading', { name: '添加书库' });
      intent.receive({ action: 'recent', uris: [] });
      await screen.findByText('请先完成当前操作');
      push.mockClear();
      await fireEvent(window, new PopStateEvent('popstate'));
      await screen.findByText('连接你的第一座书库');
      expect(push).toHaveBeenCalledWith({ reedMobileLayer: true }, '');
      push.mockClear();
      await fireEvent(window, new PopStateEvent('popstate'));
      expect(document.querySelector('dialog[open]')).toBeNull();
      expect(push).not.toHaveBeenCalled();
      expect(document.querySelector('.mobile-home-nav [aria-current="page"]')?.textContent).toMatch(/书架/);
    } finally { push.mockRestore(); }
  });

  it.each(['hardware', 'history'])('handles Android %s back inside backup before leaving settings and refreshes capacity', async mode => {
    const back = async () => {
      if (mode === 'hardware') intent.back();
      else await fireEvent(window, new PopStateEvent('popstate'));
    };
    window.innerWidth = 390;
    vi.mocked(api.getStorageUsage).mockResolvedValue({
      folders: { used: 1, limit: 20 }, files: { used: 0, limit: 1000 },
      bookmarks: { used: 20, limit: 500 }, bookTags: { used: 0, limit: 1000 },
      bookMetadata: { used: 0, limit: 1000 }, stateBytes: { used: 8192, limit: 16777216 },
      readOnlyReason: null,
    });
    vi.mocked(api.previewSyncBackup).mockResolvedValueOnce({
      token: 55, version: 1, sections: ['preferences'], targets: [], documents: [],
    });
    vi.mocked(api.cancelSyncBackupPreview).mockResolvedValueOnce(true);
    await mountReader({ isMobile: true, openedFileExplicitly: false, consumedLaunchToken: null });
    await fireEvent.click(await screen.findByRole('button', { name: '设置' }));
    await screen.findByText('20 / 500');
    await fireEvent.click(screen.getByText('导出备份'));
    await screen.findByText('导出备份（8 项）');
    await back();
    await screen.findByText('导出备份');
    await fireEvent.click(screen.getByText('导入备份'));
    await screen.findByText('v1');
    await back();
    await waitFor(() => expect(api.cancelSyncBackupPreview).toHaveBeenCalledWith(55));
    expect(api.applySyncBackupSelection).not.toHaveBeenCalled();
    await screen.findByText('20 / 500');
    expect(api.getStorageUsage).toHaveBeenCalledTimes(3);
    expect(screen.getByRole('heading', { name: '设置' })).toBeTruthy();
  });

  it('reloads chapter one and never saves the cached chapter after resetting progress', async () => {
    const path = 'C:\\docs\\alpha.txt';
    const fileName = 'alpha.txt';
    const section = { index: 7, total: 10, title: 'Chapter 8', hasPrev: true, hasNext: true };
    const doc = makeMarkdownDoc({
      path, fileName, title: 'Alpha Book', format: 'plain-text', html: '<p>OLD SECTION EIGHT</p>', section,
    });
    const single: WorkspaceSnapshot = {
      kind: 'single-file', rootPath: path, displayName: fileName, fileCount: 1, truncated: false,
      initialFile: path, tree: [{ name: fileName, path, isDir: false, format: doc.format, children: [] }],
    };
    const first = {
      ...doc, html: '<p>FIRST SECTION</p>',
      section: { ...section, index: 0, title: 'Chapter 1', hasPrev: false },
    };
    const res = { document: first, workspace: single, position: null, recentFiles: [], workspaces: [single] };
    vi.mocked(api.resetReadingPosition).mockResolvedValue(true);
    vi.mocked(api.saveReadingPosition).mockResolvedValue(undefined);
    vi.mocked(api.readMarkdownFile).mockResolvedValue(res);
    vi.mocked(api.openRecentFile).mockResolvedValue(res);
    await mountReader({
      workspace: single, workspaces: [single], activeDocument: doc,
      activePosition: { scrollRatio: 0.3, scrollTop: 100, sectionIndex: 7, activeHeadingId: null, updatedAt: 100 },
      openedFileExplicitly: false, consumedLaunchToken: null,
      recentFiles: [{ path, title: doc.title, fileName, lastOpenedAt: 200 }],
    });
    const card = () => screen.findByRole('button', { name: '打开 Alpha Book' });
    await fireEvent.contextMenu(await card());
    await fireEvent.click(await screen.findByRole('menuitem', { name: '重置阅读进度' }));
    await waitFor(() => expect(api.resetReadingPosition).toHaveBeenCalledWith(path));
    await fireEvent.click(await card());
    await screen.findByText('FIRST SECTION');
    await fireEvent.keyDown(window, { key: 'Home', altKey: true });
    await waitFor(() => expect(api.saveReadingPosition).toHaveBeenCalledWith(
      path, expect.objectContaining({ sectionIndex: 0, sectionTotal: 10 }), true,
    ));
    expect(vi.mocked(api.saveReadingPosition).mock.calls.map((c) => c[1].sectionIndex)).not.toContain(7);
  });

  it('keeps the reader visible after importing a folder', async () => {
    vi.mocked(api.saveReadingPosition).mockResolvedValue(undefined);
    vi.mocked(api.pickWorkspaceFolder).mockResolvedValue(301);
    const other = { ...makeWorkspace(), rootPath: 'C:\\other', displayName: 'other', tree: [], fileCount: 0, initialFile: null };
    vi.mocked(api.openAuthorizedTarget).mockResolvedValue({
      workspace: other, workspaces: [other, makeWorkspace()], document: null, position: null, recentFiles: [],
    });
    await mountReader();
    await screen.findByText(/Hello world from A/);
    await fireEvent.keyDown(window, { key: 'O', ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(api.openAuthorizedTarget).toHaveBeenCalledWith(301, 1, expect.any(Number), 'import'));
    expect(screen.queryByText(/Hello world from A/)).toBeTruthy();
  });
});

async function openAppSettings() {
  await fireEvent.click(await screen.findByRole('button', { name: '更多操作' }));
  const item = await screen.findByRole('menuitem', { name: /外观与应用设置/ });
  await fireEvent.click(item);
}

describe('clampDictPopoverPosition (#38)', () => {
  it('centers horizontally on the anchor and clamps to viewport edges', () => {
    const mid = clampDictPopoverPosition(
      { left: 300, top: 100, bottom: 120, width: 100, height: 20 },
      { width: 1000, height: 800 },
      { width: 340, height: 200 },
    );
    expect(mid).toEqual({ x: 180, y: 130 });

    const nearRight = clampDictPopoverPosition(
      { left: 460, top: 100, bottom: 120, width: 40, height: 20 },
      { width: 500, height: 700 },
      { width: 340, height: 200 },
    );
    expect(nearRight.x).toBe(148);
    expect(nearRight.x + 340).toBeLessThanOrEqual(500 - 12);

    const nearLeft = clampDictPopoverPosition(
      { left: 0, top: 100, bottom: 120, width: 20, height: 20 },
      { width: 1000, height: 800 },
      { width: 340, height: 200 },
    );
    expect(nearLeft.x).toBe(12);
  });

  it('uses the measured height so short popovers stay below and tall ones flip above', () => {
    const anchor = { left: 300, top: 500, bottom: 520, width: 100, height: 20 };
    const viewport = { width: 1000, height: 800 };

    const short = clampDictPopoverPosition(anchor, viewport, { width: 340, height: 200 });
    expect(short.y).toBe(530);
    expect(short.y + 200).toBeLessThanOrEqual(800 - 12);

    const tall = clampDictPopoverPosition(anchor, viewport, { width: 340, height: 420 });
    expect(tall.y).toBe(70);
    expect(tall.y).toBeGreaterThanOrEqual(48);
    expect(tall.y + 420).toBeLessThanOrEqual(800 - 12);
  });

  it('keeps an oversized popover fully inside a small viewport (never clips off-screen)', () => {
    const pos = clampDictPopoverPosition(
      { left: 190, top: 150, bottom: 170, width: 20, height: 20 },
      { width: 400, height: 360 },
      { width: 340, height: 500 },
    );
    expect(pos.x).toBeGreaterThanOrEqual(0);
    expect(pos.x + 340).toBeLessThanOrEqual(400);
    expect(pos.y).toBeGreaterThanOrEqual(0);
    expect(pos.y + 336).toBeLessThanOrEqual(360);
  });

  it('falls back to a compact estimate before the first measurement', () => {
    const pos = clampDictPopoverPosition(
      { left: 200, top: 520, bottom: 540, width: 120, height: 20 },
      { width: 800, height: 600 },
      null,
    );
    // Would have overflowed with the old fixed popH=340 above-placement; compact
    // fallback (240px) flips above and still fits inside the viewport.
    expect(pos.y).toBeGreaterThanOrEqual(48);
    expect(pos.y + 240).toBeLessThanOrEqual(600 - 12);
  });
});

describe('DictionaryPopover / ExternalLinkBar guards & print styles (#32 #38)', () => {
  async function escapeFromNativeDialog() {
    const modal = document.createElement('dialog');
    const button = document.createElement('button');
    modal.appendChild(button);
    document.body.appendChild(modal);
    try {
      modal.showModal();
      button.focus();
      expect(await fireEvent.keyDown(button, { key: 'Escape' })).toBe(true);
    } finally {
      modal.close();
      modal.remove();
    }
  }

  const response = {
    configured: true,
    dictionaryName: 'MiniDict',
    query: 'reed',
    entries: [{ word: 'reed', phonetic: '/riːd/', definition: '芦苇' }],
    suggestions: [],
  };

  it('DictionaryPopover Escape yields to a higher modal layer and stays open', async () => {
    const onClose = vi.fn();
    render(DictionaryPopover, {
      props: {
        open: true,
        x: 20,
        y: 20,
        query: 'reed',
        response,
        onClose,
        onSearch: vi.fn(),
        onConfigureDictionary: vi.fn(),
      },
    });
    await escapeFromNativeDialog();
    expect(onClose).not.toHaveBeenCalled();
    const modal = document.createElement('div');
    modal.setAttribute('data-modal-layer', 'pdf-extract-dialog');
    modal.setAttribute('role', 'dialog');
    modal.setAttribute('aria-modal', 'true');
    document.body.appendChild(modal);
    try {
      await fireEvent.keyDown(window, { key: 'Escape' });
      expect(onClose).not.toHaveBeenCalled();
    } finally {
      modal.remove();
    }
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('DictionaryPopover ignores close/search/save while dialogPending is true', async () => {
    const onClose = vi.fn();
    const onSearch = vi.fn();
    const onSaveAsAnnotation = vi.fn();
    render(DictionaryPopover, {
      props: {
        open: true,
        x: 20,
        y: 20,
        query: 'reed',
        response,
        canSaveAsAnnotation: true,
        dialogPending: true,
        onClose,
        onSearch,
        onConfigureDictionary: vi.fn(),
        onSaveAsAnnotation,
      },
    });
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose).not.toHaveBeenCalled();
    const closeBtn = screen.getByLabelText('关闭查词窗口') as HTMLButtonElement;
    expect(closeBtn.disabled).toBe(true);
    await fireEvent.click(closeBtn);
    expect(onClose).not.toHaveBeenCalled();
    const saveBtn = screen.getByRole('button', { name: '存为批注' }) as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);
    await fireEvent.click(saveBtn);
    expect(onSaveAsAnnotation).not.toHaveBeenCalled();
    const input = screen.getByLabelText('离线词典查询词') as HTMLInputElement;
    expect(input.disabled).toBe(true);
    // Outside mousedown must not dismiss while a native dialog is pending.
    await fireEvent.mouseDown(document.body);
    expect(onClose).not.toHaveBeenCalled();
    expect(onSearch).not.toHaveBeenCalled();
  });

  it('ExternalLinkBar ignores Escape/actions while dialogPending and yields to modal layers', async () => {
    const onConfirm = vi.fn();
    const onDismiss = vi.fn();
    const { rerender } = render(ExternalLinkBar, {
      props: {
        url: 'https://example.com/docs',
        dialogPending: true,
        onConfirm,
        onDismiss,
      },
    });
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(onDismiss).not.toHaveBeenCalled();
    const confirmBtn = screen.getByRole('button', { name: '在浏览器打开' }) as HTMLButtonElement;
    expect(confirmBtn.disabled).toBe(true);
    await fireEvent.click(confirmBtn);
    expect(onConfirm).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByLabelText('取消并关闭链接提示'));
    expect(onDismiss).not.toHaveBeenCalled();

    await rerender({ url: 'https://example.com/docs', dialogPending: false, onConfirm, onDismiss });
    await escapeFromNativeDialog();
    expect(onDismiss).not.toHaveBeenCalled();
    const modal = document.createElement('div');
    modal.setAttribute('data-modal-layer', 'workspace-search');
    document.body.appendChild(modal);
    try {
      await fireEvent.keyDown(window, { key: 'Escape' });
      expect(onDismiss).not.toHaveBeenCalled();
    } finally {
      modal.remove();
    }
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });

  it('hides both floating layers when printing via scoped @media print rules', () => {
    const dictPrint = dictionarySrc.slice(dictionarySrc.indexOf('@media print'));
    expect(dictPrint).toMatch(/\.dict-popover\s*\{[^}]*display:\s*none\s*!important/);
    const barPrint = externalBarSrc.slice(externalBarSrc.indexOf('@media print'));
    expect(barPrint).toMatch(/\.ext-link-bar\s*\{[^}]*display:\s*none\s*!important/);
  });
});

describe('TocSidebar backlinks auto-collapse (#30)', () => {
  const backlink = makeBacklink('学习笔记');

  it('collapses while loading or empty and expands when settled results arrive', async () => {
    const { rerender } = render(TocSidebar, {
      props: {
        toc: sampleToc,
        activeHeadingId: null,
        documentPath: 'C:\\vault\\A.md',
        backlinks: [],
        backlinksLoading: true,
        onJump: vi.fn(),
      },
    });
    const toggle = () => screen.getByRole('button', { name: /反链/ });
    expect(toggle().getAttribute('aria-expanded')).toBe('false');

    await rerender({
      toc: sampleToc,
      activeHeadingId: null,
      documentPath: 'C:\\vault\\A.md',
      backlinks: [backlink],
      backlinksLoading: false,
      onJump: vi.fn(),
    });
    expect(toggle().getAttribute('aria-expanded')).toBe('true');
    expect(screen.getByRole('button', { name: /学习笔记/ })).toBeTruthy();

    // Switching document with a fresh scan collapses even if stale items linger.
    await rerender({
      toc: sampleToc,
      activeHeadingId: null,
      documentPath: 'C:\\vault\\B.md',
      backlinks: [backlink],
      backlinksLoading: true,
      onJump: vi.fn(),
    });
    expect(toggle().getAttribute('aria-expanded')).toBe('false');

    // Empty settled result keeps the dock collapsed.
    await rerender({
      toc: sampleToc,
      activeHeadingId: null,
      documentPath: 'C:\\vault\\B.md',
      backlinks: [],
      backlinksLoading: false,
      onJump: vi.fn(),
    });
    expect(toggle().getAttribute('aria-expanded')).toBe('false');

    // Non-empty result arriving for the same document auto-expands again.
    await rerender({
      toc: sampleToc,
      activeHeadingId: null,
      documentPath: 'C:\\vault\\B.md',
      backlinks: [makeBacklink('另一篇')],
      backlinksLoading: false,
      onJump: vi.fn(),
    });
    expect(toggle().getAttribute('aria-expanded')).toBe('true');
    expect(screen.getByRole('button', { name: /另一篇/ })).toBeTruthy();
  });
});

describe('MarkdownView #13 renderReadyForDoc identity (LOG / tabular effects)', () => {
  it('runs LOG statistics/filter effects for a plain (non-$state) document', async () => {
    const doc = makeLogDoc([
      '2026-01-01 ERROR boom',
      '2026-01-01 WARN careful',
      '2026-01-01 INFO ok',
    ]);
    render(MarkdownView, { props: viewProps(doc, { logTailEnabled: true }) });

    await waitFor(() => expect(screen.getByText('3 / 3 行')).toBeTruthy());
    expect(screen.getByRole('button', { name: '全部 3' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'ERROR 1' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'WARN 1' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'INFO 1' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'ERROR 1' }));
    await waitFor(() => expect(screen.getByText('1 / 3 行')).toBeTruthy());
  });

  it('runs tabular header/row count effects and keyword filtering for a plain document', async () => {
    render(MarkdownView, { props: viewProps(makeTabularDoc()) });

    await waitFor(() => expect(screen.getByText('2 / 2 行')).toBeTruthy());
    const select = screen.getByLabelText('筛选列') as HTMLSelectElement;
    expect(Array.from(select.options).map((o) => o.textContent)).toEqual(['全部列', 'Name', 'City']);

    const input = screen.getByLabelText('筛选表格当前页');
    await fireEvent.input(input, { target: { value: 'Paris' } });
    await waitFor(() => expect(screen.getByText('1 / 2 行')).toBeTruthy());
    await fireEvent.input(input, { target: { value: 'nowhere' } });
    await waitFor(() => expect(screen.getByText('0 / 2 行')).toBeTruthy());
  });
});

describe('MarkdownView LOG tail scrolling (#14)', () => {
  function mockViewportMetrics(container: HTMLElement, scrollHeight = 1200, clientHeight = 300) {
    const viewport = container.querySelector('.reader-scroll') as HTMLElement;
    Object.defineProperty(viewport, 'scrollHeight', { configurable: true, get: () => scrollHeight });
    Object.defineProperty(viewport, 'clientHeight', { configurable: true, get: () => clientHeight });
    return viewport;
  }

  it('captures a heading and paragraph inside nested details before the queued toggle event', async () => {
    const doc = makeMarkdownDoc({
      html: '<h2 id="first">前文</h2><details><summary>外</summary><details><summary>内</summary>' +
        '<h2 id="target">折叠标题</h2></details></details><h2 id="last">后文</h2>',
      toc: ['first', 'target', 'last'].map((id, i) => ({ id, level: 2, title: id, line: i + 1 })),
    });
    const onRenderReady = vi.fn();
    const { component, container } = render(MarkdownView, { props: viewProps(doc, { onRenderReady }) });
    const viewport = mockViewportMetrics(container);
    await waitFor(() => expect(onRenderReady).toHaveBeenCalled());
    const article: HTMLElement = component.getArticleElement()!;
    const details = Array.from(article.querySelectorAll('details'));
    const headings = Array.from(article.querySelectorAll('h2'));
    headings.forEach((el, index) => {
      el.getBoundingClientRect = () => {
        const open = details.every(row => row.open);
        if (!open && index === 1) return new DOMRect();
        return new DOMRect(0, (open ? index : Math.min(1, index)) * 100 - viewport.scrollTop, 300, 100);
      };
    });
    headings[1].scrollIntoView = () => { viewport.scrollTop = 105; };
    expect(component.captureCurrentPosition()).toMatchObject({ activeHeadingId: 'first', locator: { exact: '前文' } });
    component.jumpToHeading('target', true);
    expect(details.map(row => row.open)).toEqual([true, true]);
    expect(component.captureCurrentPosition()).toMatchObject({ activeHeadingId: 'target', locator: { exact: '折叠标题' } });
  });

  it('restores a paragraph before the ratio and keeps it through a typography change', async () => {
    const doc = makeMarkdownDoc({ html: '<p>前文</p><p>目标段落</p><p>后文</p>', toc: [] });
    const props = {
      typographyKey: 'small',
      initialPosition: { scrollTop: 90, scrollRatio: .1, activeHeadingId: null, updatedAt: 1,
        locator: { exact: '目标段落', prefix: '前文', suffix: '后文', offsetRatio: .25, bookRatio: .1 } },
    };
    const result = render(MarkdownView, { props: viewProps(doc, props) });
    const viewport = mockViewportMetrics(result.container);
    let size = 200;
    const rect = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      if (this.tagName !== 'P') return new DOMRect(0, 0, 500, 300);
      const index = ['前文', '目标段落', '后文'].indexOf(this.textContent ?? '');
      return new DOMRect(0, index * size - viewport.scrollTop, 500, size);
    });
    try {
      await waitFor(() => expect(viewport.scrollTop).toBe(250));
      size = 320;
      await result.rerender(viewProps(doc, { ...props, typographyKey: 'large' }));
      await waitFor(() => expect(viewport.scrollTop).toBe(400));
    } finally {
      rect.mockRestore();
    }
  });

  it('keeps the live paragraph through script conversion without storing the display spelling', async () => {
    const doc = makeMarkdownDoc({ html: '<p>开头</p><p>发现目标</p><p>最后</p>', toc: [] });
    const ready = vi.fn();
    const props = { onRelocate: vi.fn(), onRenderReady: ready, typographyKey: 'original' };
    const result = render(MarkdownView, { props: viewProps(doc, props) });
    const viewport = mockViewportMetrics(result.container);
    let size = 200;
    const rect = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      if (this.tagName !== 'P') return new DOMRect(0, 0, 500, 300);
      const index = Array.from(this.parentElement!.children).indexOf(this);
      return new DOMRect(0, index * size - viewport.scrollTop, 500, size);
    });
    try {
      await waitFor(() => expect(ready).toHaveBeenCalledOnce());
      viewport.scrollTop = 250;
      await fireEvent.scroll(viewport);
      await new Promise(requestAnimationFrame);
      size = 320;
      await result.rerender(viewProps(doc, { ...props, chineseVariant: 'traditional', typographyKey: 'traditional' }));
      await waitFor(() => expect(ready).toHaveBeenCalledTimes(2));
      expect(result.container.querySelector('article')?.textContent).toContain('發現');
      expect(viewport.scrollTop).toBe(400);
      expect(result.component.captureCurrentPosition()?.locator?.exact).toBe('发现目标');
      expect(result.queryByText('重新定位')).toBeNull();
    } finally {
      rect.mockRestore();
    }
  });

  it('opens details for an explicit saved quote but does not flag ambiguous text on internal reflow', async () => {
    const doc = makeMarkdownDoc({ html: '<details><summary>更多</summary><p>折叠目标</p></details>' + '<p>相同</p>'.repeat(6), toc: [] });
    const props = {
      onRelocate: vi.fn(), typographyKey: 'small',
      initialPosition: { scrollTop: 0, scrollRatio: 0, activeHeadingId: null, updatedAt: 1,
        locator: { exact: '折叠目标', prefix: '', suffix: '', offsetRatio: 0, bookRatio: 0 } },
    };
    const result = render(MarkdownView, { props: viewProps(doc, props) });
    const viewport = mockViewportMetrics(result.container);
    let size = 100;
    const rect = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      if (this.tagName !== 'P') return new DOMRect(0, 0, 500, 300);
      const index = Array.from(result.container.querySelectorAll('article p')).indexOf(this);
      return new DOMRect(0, index * size - viewport.scrollTop, 500, size);
    });
    try {
      await waitFor(() => expect(result.container.querySelector('details')?.open).toBe(true));
      viewport.scrollTop = 325;
      await fireEvent.scroll(viewport);
      await new Promise(requestAnimationFrame);
      size = 160;
      await result.rerender(viewProps(doc, { ...props, typographyKey: 'large' }));
      await waitFor(() => expect(viewport.scrollTop).toBe(520));
      expect(result.queryByText('重新定位')).toBeNull();
    } finally {
      rect.mockRestore();
    }
  });

  it('offers relocation when the saved quote disappeared', async () => {
    const onRelocate = vi.fn();
    const result = render(MarkdownView, { props: viewProps(makeMarkdownDoc(), {
      onRelocate,
      initialPosition: { scrollTop: 0, scrollRatio: .5, activeHeadingId: null, updatedAt: 1,
        locator: { exact: '已删除的段落', prefix: '', suffix: '', offsetRatio: 0, bookRatio: .5 } },
    }) });
    const viewport = mockViewportMetrics(result.container);
    await waitFor(() => expect(viewport.scrollTop).toBe(450));
    await fireEvent.click(result.getByText('重新定位'));
    expect(onRelocate).toHaveBeenCalledWith('已删除的段落');
  });

  it('does not let restoreScrollPosition(null) reset a pending tail scroll to the top', async () => {
    const first = makeLogDoc(['line 1', 'line 2']);
    const second = makeLogDoc(['line 1', 'line 2', 'line 3 appended']);
    const result = render(MarkdownView, {
      props: viewProps(first, { logTailEnabled: true, logTailPaused: false }),
    });
    const viewport = mockViewportMetrics(result.container);
    await wait(40);

    await result.rerender(
      viewProps(second, { logTailEnabled: true, logTailPaused: false, initialPosition: null }),
    );
    // Called before the async render pipeline / rAF restore has finished.
    (result.component as unknown as { scrollToBottom: () => void }).scrollToBottom();
    await wait(120);
    expect(viewport.scrollTop).toBe(900);

    // Calling it again after the render settled also lands at the bottom.
    viewport.scrollTop = 0;
    (result.component as unknown as { scrollToBottom: () => void }).scrollToBottom();
    expect(viewport.scrollTop).toBe(900);
  });

  it('still restores a saved position for a new document when tail is not requested', async () => {
    const first = makeLogDoc(['line 1']);
    const second = makeLogDoc(['line 1', 'line 2']);
    const result = render(MarkdownView, { props: viewProps(first) });
    const viewport = mockViewportMetrics(result.container);
    await wait(40);

    await result.rerender(
      viewProps(second, {
        initialPosition: {
          scrollTop: 0,
          scrollRatio: 0.25,
          activeHeadingId: null,
          sectionIndex: null,
          updatedAt: 1,
        },
      }),
    );
    await wait(100);
    expect(viewport.scrollTop).toBe(225);
  });

  it('scrolls to the last spread in paged/dual layouts instead of no-oping', async () => {
    const first = makeLogDoc(['line 1']);
    const second = makeLogDoc(['line 1', 'line 2', 'line 3']);
    const result = render(MarkdownView, {
      props: viewProps(first, { readingLayout: 'paged', logTailEnabled: true }),
    });
    await wait(30);
    const viewport = mockViewportMetrics(result.container);
    void viewport;
    await result.rerender(
      viewProps(second, {
        readingLayout: 'paged',
        logTailEnabled: true,
        logTailPaused: false,
        initialPosition: null,
      }),
    );
    const track = result.container.querySelector('.paged-track') as HTMLElement;
    Object.defineProperty(track, 'scrollWidth', { configurable: true, get: () => 2400 });
    (result.component as unknown as { scrollToBottom: () => void }).scrollToBottom();
    await waitFor(() => expect(screen.getByText('第 1 / 9 页')).toBeTruthy());
  });
});

describe('MarkdownView pendingJumpTarget / suppressScrollUntil (#17)', () => {
  it('leaves scroll suppression finite when a jump line cannot be resolved', async () => {
    const onLogScrollAwayFromBottom = vi.fn();
    const onPendingJumpHandled = vi.fn();
    const doc = makeLogDoc(['line 1', 'line 2']);
    render(MarkdownView, {
      props: viewProps(doc, {
        pendingJumpTarget: { line: 99999, token: 42 },
        logTailEnabled: true,
        logTailPaused: false,
        onLogScrollAwayFromBottom,
        onPendingJumpHandled,
      }),
    });
    await waitFor(() => expect(onPendingJumpHandled).toHaveBeenCalledWith(42));
    const viewport = document.querySelector('.reader-scroll') as HTMLElement;
    Object.defineProperty(viewport, 'scrollHeight', { configurable: true, get: () => 1000 });
    Object.defineProperty(viewport, 'clientHeight', { configurable: true, get: () => 300 });
    // Wait out the finite suppression window that replaces the old Infinity.
    await wait(260);
    viewport.scrollTop = 0;
    await fireEvent.scroll(viewport);
    expect(onLogScrollAwayFromBottom).toHaveBeenCalledTimes(1);
  });

  it('leaves a finite window after jumping to a heading too', async () => {
    const onLogScrollAwayFromBottom = vi.fn();
    const onPendingJumpHandled = vi.fn();
    const doc = makeLogDoc(['line 1', 'line 2']);
    render(MarkdownView, {
      props: viewProps(doc, {
        pendingJumpTarget: { id: 'intro', token: 7 },
        logTailEnabled: true,
        logTailPaused: false,
        onLogScrollAwayFromBottom,
        onPendingJumpHandled,
      }),
    });
    await waitFor(() => expect(onPendingJumpHandled).toHaveBeenCalledWith(7));
    const viewport = document.querySelector('.reader-scroll') as HTMLElement;
    Object.defineProperty(viewport, 'scrollHeight', { configurable: true, get: () => 1000 });
    Object.defineProperty(viewport, 'clientHeight', { configurable: true, get: () => 300 });
    await wait(320);
    viewport.scrollTop = 0;
    await fireEvent.scroll(viewport);
    expect(onLogScrollAwayFromBottom).toHaveBeenCalledTimes(1);
  });
});

describe('MarkdownView table cells & annotations (#33)', () => {
  it('uses the reader pane width for spreadsheet documents while keeping prose at its reading width', async () => {
    const { container, rerender } = render(MarkdownView, { props: viewProps(makeTabularDoc()) });
    await waitFor(() => expect(screen.getByText('2 / 2 行')).toBeTruthy());

    const reader = container.querySelector('.reader-container');
    expect(reader?.classList.contains('is-wide-tabular')).toBe(true);
    expect(markdownSrc).toMatch(
      /\.reader-container\.is-wide-tabular\s*\{[^}]*width:\s*100%[^}]*max-width:\s*none/s,
    );

    await rerender(viewProps(makeMarkdownDoc()));
    expect(container.querySelector('.reader-container')?.classList.contains('is-wide-tabular')).toBe(
      false,
    );
  });

  it('keeps annotation hit-testing active when clicking a table cell and preserves the active cell', async () => {
    const doc = makeTabularDoc();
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
      props: viewProps(doc, { annotations: [annotation], onCreateAnnotation: vi.fn() }),
    });
    await waitFor(() => expect(screen.getByText('2 / 2 行')).toBeTruthy());
    const cell = screen.getByText('Reed');
    await fireEvent.click(cell);
    expect(cell.classList.contains('is-active-cell')).toBe(true);
    expect(screen.getByRole('button', { name: '复制单元格' })).toBeTruthy();
    // The edit popover for the annotation under the cell was opened (not truncated).
    expect(screen.getByRole('region', { name: '编辑批注' })).toBeTruthy();
  });

  it('clears a stale active cell and clamps filter/sort state after an in-place table refresh', async () => {
    const first = makeTabularDoc();
    const { rerender, container } = render(MarkdownView, { props: viewProps(first) });
    await waitFor(() => expect(screen.getByText('2 / 2 行')).toBeTruthy());

    // Filter by column 1, sort by column 1 and activate a cell.
    const select = screen.getByLabelText('筛选列') as HTMLSelectElement;
    await fireEvent.change(select, { target: { value: '1' } });
    const cityHeader = container.querySelector('thead th[data-col-index="1"]') as HTMLElement;
    await fireEvent.click(cityHeader);
    const cell = screen.getByText('Paris');
    await fireEvent.click(cell);
    expect(screen.getByRole('button', { name: '复制单元格' })).toBeTruthy();

    // Same path/section but new HTML with only one column: active cell is detached
    // and both the sort column and filter column are out of range.
    const refreshed = makeTabularDoc({
      html: [
        '<div class="reed-tabular-wrap"><table class="reed-tabular-table">',
        '<thead><tr><th data-col-index="0">Only</th></tr></thead>',
        '<tbody><tr data-row-index="0"><td data-col-index="0">Solo</td></tr></tbody>',
        '</table></div>',
      ].join(''),
    });
    await rerender(viewProps(refreshed));
    await waitFor(() => expect(screen.getByText('1 / 1 行')).toBeTruthy());
    expect(screen.queryByRole('button', { name: '复制单元格' })).toBeNull();
    const nextSelect = screen.getByLabelText('筛选列') as HTMLSelectElement;
    expect(nextSelect.value).toBe('all');
    expect(screen.queryByRole('button', { name: /已按列排序/ })).toBeNull();
    expect(document.querySelectorAll('.is-active-cell').length).toBe(0);
  });
});

describe('MarkdownView dead code & details toggle (#39)', () => {
  it('removed the legacy externalPromptUrl confirmation bar', () => {
    expect(markdownSrc).not.toContain('externalPromptUrl');
    expect(markdownSrc).not.toContain('showExternalPrompt');
    expect(markdownSrc).not.toContain('closeExternalPrompt');
    expect(markdownSrc).not.toContain('copyExternalUrl');
    expect(markdownSrc).not.toContain('notice-btn');
  });

  it('falls back to onOpenExternalUrl directly when no request-confirmation callback exists', async () => {
    const onOpenExternalUrl = vi.fn().mockResolvedValue(undefined);
    const doc = makeMarkdownDoc({
      html: '<p><a href="https://example.com/docs">External Docs</a></p>',
    });
    render(MarkdownView, { props: viewProps(doc, { onOpenExternalUrl }) });
    await fireEvent.click(screen.getByRole('link', { name: 'External Docs' }));
    expect(onOpenExternalUrl).toHaveBeenCalledWith('https://example.com/docs');
    expect(screen.queryByRole('button', { name: '在浏览器打开' })).toBeNull();
  });

  it('does not misreport a bare wikilink as a restricted link when no wikilink handler is bound', async () => {
    const doc = makeMarkdownDoc({
      html: '<p><a data-wikilink="true" href="notes">notes</a></p>',
    });
    render(MarkdownView, { props: viewProps(doc) });
    await fireEvent.click(screen.getByRole('link', { name: 'notes' }));
    expect(screen.queryByText(/已拦截受限链接/)).toBeNull();
    expect(screen.getByText(/当前视图暂不支持打开双链/)).toBeTruthy();
  });

  it('re-measures paged spreads when PPTX speaker notes expand', async () => {
    const doc = makeMarkdownDoc({
      path: 'C:\\docs\\deck.pptx',
      fileName: 'deck.pptx',
      title: 'deck',
      format: 'pptx',
      dialect: { id: 'pptx', name: 'PowerPoint · PPTX', rawHtmlPolicy: 'omit', extensions: ['pptx'] },
      html: [
        '<section id="pptx-slide-1" class="reed-pptx-slide">',
        '<h2 class="reed-pptx-slide-title">Intro</h2>',
        '<details class="reed-pptx-notes"><summary>演讲者备注</summary>',
        '<div class="reed-pptx-notes-body"><p>Talk slowly and expand these notes.</p></div>',
        '</details></section>',
      ].join(''),
    });
    const result = render(MarkdownView, {
      props: viewProps(doc, { readingLayout: 'paged' }),
    });
    await waitFor(() => expect(screen.getByText('演讲者备注')).toBeTruthy());
    const track = result.container.querySelector('.paged-track') as HTMLElement;
    let notesOpen = false;
    Object.defineProperty(track, 'scrollWidth', { configurable: true, get: () => (notesOpen ? 2400 : 860) });
    const details = result.container.querySelector('details.reed-pptx-notes') as HTMLDetailsElement;
    // Let the render pipeline settle so the toggle listener is attached.
    await wait(60);
    notesOpen = true;
    details.open = true;
    details.dispatchEvent(new Event('toggle'));
    await waitFor(() => expect(screen.getByText('第 1 / 9 页')).toBeTruthy());
  });
});

describe('App backlinks (#30)', () => {
  it('classifies backend STALE errors without treating them as empty results', () => {
    expect(isStaleBacklinksError(new Error('Superseded by a newer navigation request.'))).toBe(true);
    expect(isStaleBacklinksError(new Error('STALE_REQUEST'))).toBe(true);
    expect(isStaleBacklinksError(new Error('permission denied'))).toBe(false);
    expect(isStaleBacklinksError(null)).toBe(false);
  });

  it('clears the previous document backlinks immediately on switch and ignores stale scans', async () => {
    const docA = makeMarkdownDoc();
    const docB = makeMarkdownDoc({
      path: 'C:\\vault\\B.md',
      fileName: 'B.md',
      title: 'Doc B',
      html: '<h1 id="b">B heading</h1><p>Body B</p>',
      toc: [{ id: 'b', level: 1, title: 'B heading', line: 1 }],
    });
    const backlinksA = deferred<ReturnType<typeof emptyBacklinks>>();
    const backlinksB = deferred<ReturnType<typeof emptyBacklinks>>();
    vi.mocked(api.listBacklinks).mockImplementation((path: string) =>
      path.endsWith('A.md') ? backlinksA.promise : backlinksB.promise,
    );
    vi.mocked(api.readMarkdownFile).mockResolvedValue({
      workspace: makeWorkspace(),
      document: docB,
      position: null,
      recentFiles: [],
    });
    await mountReader({ activeDocument: docA });
    await waitFor(() => expect(api.listBacklinks).toHaveBeenCalledWith('C:\\vault\\A.md', 1));

    // Old document's backlinks appear and auto-expand.
    backlinksA.resolve({ targetPath: docA.path!, items: [makeBacklink('Alpha Ref')], searchedFiles: 1, truncated: false });
    await screen.findByRole('button', { name: /Alpha Ref/ });

    // First request for B is still pending: A's items must vanish immediately.
    await fireEvent.click(screen.getByText('B.md'));
    await waitFor(() => expect(api.readMarkdownFile).toHaveBeenCalled());
    await waitFor(() => expect(screen.queryByRole('button', { name: /Alpha Ref/ })).toBeNull());
    expect(screen.queryByRole('button', { name: /Alpha Ref/ })).toBeNull();

    // B resolves first, then A's older scan rejects with STALE: state stays B's.
    backlinksB.resolve({ targetPath: docB.path!, items: [makeBacklink('Beta Ref')], searchedFiles: 1, truncated: false });
    await screen.findByRole('button', { name: /Beta Ref/ });
    await wait(20);
    expect(screen.queryByRole('button', { name: /Alpha Ref/ })).toBeNull();
    expect(screen.getByRole('button', { name: /Beta Ref/ })).toBeTruthy();
  });

  it('passes backlinks/bookmarks props to the mobile TocSidebar drawers', async () => {
    const doc = makeMarkdownDoc();
    vi.mocked(api.listBacklinks).mockResolvedValue({
      targetPath: doc.path!,
      items: [makeBacklink('Mobile Ref')],
      searchedFiles: 1,
      truncated: false,
    });
    await mountReader({ activeDocument: doc, isMobile: true });
    const tocBtn = await screen.findByRole('button', { name: '目录' });
    await fireEvent.click(tocBtn);
    await screen.findByRole('button', { name: /Mobile Ref/ });
    expect(screen.getByRole('button', { name: /反链/ })).toBeTruthy();
  });

  it('opens wikilinks clicked in the secondary pane through the primary resolution flow', async () => {
    const docA = makeMarkdownDoc();
    const docB = makeMarkdownDoc({
      path: 'C:\\vault\\B.md',
      fileName: 'B.md',
      title: 'Doc B',
      html: '<p><a data-wikilink="true" href="notes/guide">Target Note</a></p>',
      toc: [],
    });
    const docC = makeMarkdownDoc({
      path: 'C:\\vault\\notes\\guide.md',
      fileName: 'guide.md',
      title: 'Guide Doc',
      html: '<p>Guide body</p>',
      toc: [],
    });
    vi.mocked(api.readSecondaryDocument).mockResolvedValue(docB);
    vi.mocked(api.openWikilink).mockResolvedValue({
      status: 'opened',
      workspace: makeWorkspace(),
      document: docC,
      position: null,
      recentFiles: [],
      fragment: null,
    });
    await mountReader({ activeDocument: docA });
    await screen.findByText(/Hello world from A/);
    await fireEvent.keyDown(window, { key: '\\', code: 'Backslash', ctrlKey: true });
    const link = await screen.findByRole('link', { name: 'Target Note' });
    await fireEvent.click(link);
    await waitFor(() =>
      expect(api.openWikilink).toHaveBeenCalledWith(
        'C:\\vault\\B.md',
        'notes/guide',
        1,
        expect.any(Number),
      ),
    );
    await screen.findByText(/Guide body/);
    expect(screen.queryByText(/已拦截受限链接/)).toBeNull();
  });
});

describe('App dictionary info & overlays (#18 #35 #38)', () => {
  it('api.getDictionaryInfo forwards to the get_dictionary_info command', async () => {
    const info: DictionaryInfo = { name: 'AsyncDict', path: 'C:/dicts/async', format: 'json', entryCount: 42 };
    invokeMock.mockResolvedValueOnce(info);
    const result = await api.getDictionaryInfo();
    expect(invokeMock).toHaveBeenCalledWith('get_dictionary_info');
    expect(result).toEqual(info);
  });

  it('loads dictionary info asynchronously after bootstrap and shows it in settings', async () => {
    const info: DictionaryInfo = { name: 'AsyncDict', path: 'C:/dicts/async', format: 'json', entryCount: 42 };
    invokeMock.mockImplementation((cmd: string) =>
      cmd === 'get_dictionary_info' ? Promise.resolve(info) : Promise.resolve(null),
    );
    await mountReader();
    await openAppSettings();
    await screen.findByText(/AsyncDict · 42 词条/);
  });

  it('does not let an older dictionary-info response overwrite a newer pick or clear', async () => {
    const bootInfo: DictionaryInfo = { name: 'BootDict', path: 'C:/dicts/boot', format: 'tsv', entryCount: 10 };
    const pickedInfo: DictionaryInfo = { name: 'PickedDict', path: 'C:/dicts/picked', format: 'tsv', entryCount: 20 };
    const staleSync = deferred<DictionaryInfo | null>();
    invokeMock.mockImplementation((cmd: string) =>
      cmd === 'get_dictionary_info' ? staleSync.promise : Promise.resolve(null),
    );
    vi.mocked(api.pickDictionaryFile).mockResolvedValue(pickedInfo);
    vi.mocked(api.clearDictionary).mockResolvedValue(undefined);
    await mountReader({ dictionaryInfo: bootInfo });
    await openAppSettings();
    await screen.findByText(/BootDict · 10 词条/);

    // Pick starts (bumps dictInfoSeq) and resolves with the newly picked dictionary.
    await fireEvent.click(screen.getByRole('button', { name: '更换' }));
    await screen.findByText(/PickedDict · 20 词条/);
    // The stale bootstrap fetch now resolves: it must be ignored.
    staleSync.resolve(bootInfo);
    await wait(20);
    expect(screen.queryByText(/BootDict · 10 词条/)).toBeNull();
    expect(screen.getByText(/PickedDict · 20 词条/)).toBeTruthy();

    // Clear removes it, and a late sync response cannot resurrect the old info.
    const lateSync = deferred<DictionaryInfo | null>();
    invokeMock.mockImplementation((cmd: string) =>
      cmd === 'get_dictionary_info' ? lateSync.promise : Promise.resolve(null),
    );
    await fireEvent.click(screen.getByRole('button', { name: '移除' }));
    await waitFor(() => expect(screen.queryByText(/PickedDict/)).toBeNull());
    lateSync.resolve(pickedInfo);
    await wait(20);
    expect(screen.queryByText(/PickedDict/)).toBeNull();
    expect(screen.getByRole('button', { name: '选择词典' })).toBeTruthy();
  });

  it('closes the dictionary popover and external link bar on document switch and go-home', async () => {
    const docA = makeMarkdownDoc({
      html: '<h1 id="intro">Intro</h1><p>Hello world from A. <a href="https://example.com/docs">Docs Link</a></p>',
    });
    const docB = makeMarkdownDoc({
      path: 'C:\\vault\\B.md',
      fileName: 'B.md',
      title: 'Doc B',
      html: '<h1 id="b">B</h1><p>Body B <a href="https://example.com/b">B Docs</a></p>',
      toc: [{ id: 'b', level: 1, title: 'B', line: 1 }],
    });
    vi.mocked(api.lookupDictionary).mockResolvedValue({
      configured: true,
      dictionaryName: 'MiniDict',
      query: '',
      entries: [],
      suggestions: ['reed'],
    });
    vi.mocked(api.readMarkdownFile).mockResolvedValue({
      workspace: makeWorkspace(),
      document: docB,
      position: null,
      recentFiles: [],
    });
    await mountReader({ activeDocument: docA });
    await screen.findByText(/Hello world from A/);

    // Open dictionary popover with Ctrl+Shift+D and external link bar via link click.
    await fireEvent.keyDown(window, { key: 'D', ctrlKey: true, shiftKey: true });
    await screen.findByRole('dialog', { name: '离线词典查词' });
    await fireEvent.click(screen.getByRole('link', { name: 'Docs Link' }));
    await screen.findByRole('region', { name: '确认打开外部链接' });

    // Switching documents dismisses both reader overlays.
    await fireEvent.click(screen.getByText('B.md'));
    await waitFor(() =>
      expect(screen.queryByRole('dialog', { name: '离线词典查词' })).toBeNull(),
    );
    await waitFor(() =>
      expect(screen.queryByRole('region', { name: '确认打开外部链接' })).toBeNull(),
    );

    // Go home (Alt+Home) dismisses popover + external bar even without a doc swap.
    await screen.findByText(/Body B/);
    await fireEvent.keyDown(window, { key: 'D', ctrlKey: true, shiftKey: true });
    await screen.findByRole('dialog', { name: '离线词典查词' });
    await fireEvent.click(screen.getByRole('link', { name: 'B Docs' }));
    await screen.findByRole('region', { name: '确认打开外部链接' });
    window.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Home', altKey: true, bubbles: true, cancelable: true }),
    );
    await waitFor(() =>
      expect(screen.queryByRole('dialog', { name: '离线词典查词' })).toBeNull(),
    );
    await waitFor(() =>
      expect(screen.queryByRole('region', { name: '确认打开外部链接' })).toBeNull(),
    );
  });
});

describe('App source guards (#18 #32 #38)', () => {
  it('binds save-as-annotation to the lookup document path and validates before saving', () => {
    expect(appSrc).toContain('docPath: activeDocument?.path ?? null');
    expect(appSrc).toMatch(/!samePathCI\(lookupDocPath, activeDocument\.path\)/);
    expect(appSrc).toContain('closeDictionaryPopover();');
    expect(appSrc).toContain('文档已切换，已取消保存批注');
    expect(appSrc).toContain('closeDictionaryPopover();\n    pendingExternalUrl = null;');
  });

  it('passes selection anchors through right-click/shortcut lookup and secondary wikilinks', () => {
    expect(appSrc).toContain('selectionAnchor,\n            );');
    expect(appSrc).toContain('void openDictionaryLookup(sel, rangeRect, lookupAnchor);');
    expect(appSrc).toContain('onOpenWikilink={(target) => void handleOpenSecondaryWikilink(target)}');
    expect(appSrc).toContain('handleOpenWikilinkFrom(secondaryDocument.path, wikilinkTarget)');
    expect(markdownSrc).toContain('onLookupDictionary(term, rect, anchor);');
  });

  it('keeps the native save picker locked and cancels extraction on close/switch', () => {
    const fnStart = appSrc.indexOf('async function handleExtractPdfPages');
    const fnBody = appSrc.slice(fnStart, fnStart + 3600);
    const pickIdx = fnBody.indexOf('pickPdfExtractTarget(');
    const lockIdx = fnBody.indexOf('pdfExtractPickPending = true;');
    expect(lockIdx).toBeGreaterThan(-1);
    expect(lockIdx).toBeLessThan(pickIdx);
    expect(fnBody).toMatch(/finally\s*\{\s*pdfExtractPickPending = false;\s*dialogPending = false;\s*\}/);
    expect(fnBody).toContain('if (pdfExtractCancelled || myRun !== pdfExtractRunSeq) return;');
    expect(fnBody.indexOf('exportExtractedPdfPages(')).toBeGreaterThan(
      fnBody.indexOf('renderPagesForExtract('),
    );
    expect(appSrc).toContain('busy={pdfExtractBusy}');
    expect(appSrc).toContain('pending={pdfExtractPickPending}');
    expect(appSrc).toContain('onCancelExtract={() => cancelPdfExtraction(false)}');
    expect(appSrc).toContain('cancelPdfExtraction(true);');
    expect(appSrc).toContain('dialogPending || !url');
  });

  it('measures the dictionary popover and repositions it on resize', () => {
    expect(dictionarySrc).toContain('bind:clientWidth={measuredW}');
    expect(dictionarySrc).toContain('bind:clientHeight={measuredH}');
    expect(dictionarySrc).toContain('onMeasure?.({ width: measuredW, height: measuredH })');
    expect(appSrc).toContain('onMeasure={repositionDictionaryPopover}');
    expect(appSrc).toContain('repositionDictionaryPopover();\n      prevWidth = nextWidth;');
    expect(appSrc).toMatch(/\{dialogPending\}\n\s+onMeasure=\{repositionDictionaryPopover\}/);
  });

  it('removes standalone single-file books completely via bookshelf context menu', async () => {
    const singleA: WorkspaceSnapshot = {
      kind: 'single-file',
      rootPath: 'C:\\docs\\alpha.md',
      displayName: 'alpha.md',
      fileCount: 1,
      truncated: false,
      initialFile: 'C:\\docs\\alpha.md',
      tree: [
        {
          name: 'alpha.md',
          path: 'C:\\docs\\alpha.md',
          isDir: false,
          format: 'markdown',
          children: [],
        },
      ],
    };
    const singleB: WorkspaceSnapshot = {
      kind: 'single-file',
      rootPath: 'C:\\docs\\beta.md',
      displayName: 'beta.md',
      fileCount: 1,
      truncated: false,
      initialFile: 'C:\\docs\\beta.md',
      tree: [
        {
          name: 'beta.md',
          path: 'C:\\docs\\beta.md',
          isDir: false,
          format: 'markdown',
          children: [],
        },
      ],
    };

    vi.mocked(api.bootstrapSession).mockResolvedValue(
      makeBootstrap({
        consumedLaunchToken: null,
        workspace: singleA,
        workspaces: [singleA, singleB],
        recentFiles: [
          {
            path: 'C:\\docs\\alpha.md',
            title: 'Alpha Book',
            fileName: 'alpha.md',
            lastOpenedAt: 200,
          },
          {
            path: 'C:\\docs\\beta.md',
            title: 'Beta Book',
            fileName: 'beta.md',
            lastOpenedAt: 100,
          },
        ],
        readingProgress: { 'C:\\docs\\alpha.md': 0.35 },
      }),
    );

    vi.mocked(api.removeLibraryItem).mockResolvedValue({
      workspace: singleB,
      workspaces: [singleB],
      recentFiles: [
        {
          path: 'C:\\docs\\beta.md',
          title: 'Beta Book',
          fileName: 'beta.md',
          lastOpenedAt: 100,
        },
      ],
      favoriteFiles: [],
      activeChanged: false,
      document: null,
      position: null,
      renamedPath: null,
    });

    render(App);

    const alphaCard = await screen.findByRole('button', { name: '打开 Alpha Book' });
    await fireEvent.contextMenu(alphaCard);

    expect(await screen.findByRole('menuitem', { name: '复制文件路径' })).toBeTruthy();
    expect(screen.getByRole('menuitem', { name: '重置阅读进度' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('menuitem', { name: '从书架移出' }));

    await waitFor(() => {
      expect(api.removeLibraryItem).toHaveBeenCalledWith(
        'C:\\docs\\alpha.md',
        null,
        expect.any(Number),
        expect.any(Number),
      );
      expect(screen.queryByRole('button', { name: '打开 Alpha Book' })).toBeNull();
    });
    expect(screen.getByRole('button', { name: '打开 Beta Book' })).toBeTruthy();
  });
});
