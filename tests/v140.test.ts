import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import BookmarksPanel from '../src/lib/components/BookmarksPanel.svelte';
import LibraryHome from '../src/lib/components/LibraryHome.svelte';
import ReaderSettingsPopover from '../src/lib/components/ReaderSettingsPopover.svelte';
import TagEditorModal from '../src/lib/components/TagEditorModal.svelte';
import {
  applyChineseVariantToElement,
  CHINESE_CHAR_PAIRS,
  convertChineseText,
} from '../src/lib/chineseVariant';
import {
  formatReadingDuration,
  getLocalDateKey,
  getRecentDaysReadingSeconds,
  getTodayReadingSeconds,
} from '../src/lib/readingStats';
import { createTtsController, extractReadableBlocks } from '../src/lib/tts';
import { DEFAULT_READER_PREFERENCES } from '../src/lib/typography';
import { DEFAULT_WINDOW_MODE } from '../src/lib/windowMode';
import type { BookmarkEntry, WorkspaceSnapshot } from '../src/lib/types';

vi.mock('../src/lib/api', () => ({
  getBookCover: vi.fn().mockResolvedValue({ dataUrl: null }),
}));

import { getBookCover } from '../src/lib/api';

describe('chineseVariant', () => {
  it('converts simplified <-> traditional with phrase overrides and skips code/math/mermaid', () => {
    expect(CHINESE_CHAR_PAIRS.length).toBeGreaterThan(300);
    expect(convertChineseText('阅读书籍与软件系统', 'original')).toBe('阅读书籍与软件系统');
    expect(convertChineseText('发现后面的头发很干净', 'traditional')).toBe('發現後面的頭髮很乾淨');
    expect(convertChineseText('發現後面的頭髮很乾淨', 'simplified')).toBe('发现后面的头发很干净');
    expect(convertChineseText('皇后站在平台上', 'traditional')).toBe('皇后站在平台上');

    const root = document.createElement('div');
    root.innerHTML =
      '<p>阅读软件</p><pre><code>阅读软件</code></pre><span class="katex">阅读</span><div class="reed-mermaid-block">系统</div>';
    applyChineseVariantToElement(root, 'traditional');
    expect(root.querySelector('p')?.textContent).toBe('閱讀軟體');
    expect(root.querySelector('code')?.textContent).toBe('阅读软件');
    expect(root.querySelector('.katex')?.textContent).toBe('阅读');
    expect(root.querySelector('.reed-mermaid-block')?.textContent).toBe('系统');
  });
});

describe('readingStats', () => {
  it('formats durations and aggregates today & recent 7 days locally', () => {
    expect(formatReadingDuration(0)).toBe('0 分钟');
    expect(formatReadingDuration(42)).toBe('不足 1 分钟');
    expect(formatReadingDuration(125)).toBe('2 分钟');
    expect(formatReadingDuration(3660)).toBe('1 小时 1 分钟');
    expect(formatReadingDuration(7200)).toBe('2 小时');

    const ref = new Date(2026, 11, 22);
    expect(getLocalDateKey(ref)).toBe('2026-12-22');
    const stats = {
      totalSeconds: 1000,
      dailySeconds: {
        '2026-12-22': 180,
        '2026-12-20': 120,
        '2026-12-10': 500,
      },
      documentSeconds: {},
    };
    expect(getTodayReadingSeconds(stats, ref)).toBe(180);
    expect(getRecentDaysReadingSeconds(stats, 7, ref)).toBe(300);
  });
});

describe('tts', () => {
  it('extracts readable blocks excluding code/math/mermaid and degrades gracefully without SpeechSynthesis', () => {
    const root = document.createElement('div');
    root.innerHTML =
      '<h1>标题</h1><p>正文段落</p><pre><code>const x = 1;</code></pre><div class="reed-mermaid-block"><p>图表内部</p></div><blockquote><p>引用正文</p></blockquote>';
    const blocks = extractReadableBlocks(root);
    expect(blocks.map((b) => b.textContent?.trim())).toEqual(['标题', '正文段落', '引用正文']);

    const ctrl = createTtsController(() => {});
    expect(typeof ctrl.getState().supported).toBe('boolean');
    ctrl.destroy();
  });

  it('resets speaking state and clears the speaking highlight when speech synthesis throws', () => {
    const utteranceDesc = Object.getOwnPropertyDescriptor(window, 'SpeechSynthesisUtterance');
    const synthDesc = Object.getOwnPropertyDescriptor(window, 'speechSynthesis');
    const synth = {
      speaking: false,
      pending: false,
      getVoices: () => [],
      cancel: vi.fn(),
      pause: vi.fn(),
      resume: vi.fn(),
      speak: vi.fn(),
    };
    const restoreWindow = () => {
      if (utteranceDesc) {
        Object.defineProperty(window, 'SpeechSynthesisUtterance', utteranceDesc);
      } else {
        delete (window as unknown as Record<string, unknown>).SpeechSynthesisUtterance;
      }
      if (synthDesc) {
        Object.defineProperty(window, 'speechSynthesis', synthDesc);
      } else {
        delete (window as unknown as Record<string, unknown>).speechSynthesis;
      }
    };

    try {
      Object.defineProperty(window, 'speechSynthesis', {
        configurable: true,
        writable: true,
        value: synth,
      });

      // Case 1: the SpeechSynthesisUtterance constructor throws.
      Object.defineProperty(window, 'SpeechSynthesisUtterance', {
        configurable: true,
        writable: true,
        value: class {
          constructor() {
            throw new Error('constructor boom');
          }
        },
      });
      const root1 = document.createElement('div');
      root1.innerHTML = '<p>第一段</p>';
      const ctrl1 = createTtsController(() => {});
      try {
        ctrl1.start(root1);
        expect(ctrl1.getState().speaking).toBe(false);
        expect(root1.querySelector('p')?.classList.contains('reed-tts-speaking')).toBe(false);
      } finally {
        ctrl1.destroy();
      }

      // Case 2: speechSynthesis.speak throws.
      Object.defineProperty(window, 'SpeechSynthesisUtterance', {
        configurable: true,
        writable: true,
        value: class {
          rate = 1;
          voice: unknown = null;
          onend: (() => void) | null = null;
          onerror: (() => void) | null = null;
          constructor(public text: string) {}
        },
      });
      synth.speak.mockImplementation(() => {
        throw new Error('speak boom');
      });
      const root2 = document.createElement('div');
      root2.innerHTML = '<p>第二段</p>';
      const ctrl2 = createTtsController(() => {});
      try {
        ctrl2.start(root2);
        expect(ctrl2.getState().speaking).toBe(false);
        expect(root2.querySelector('p')?.classList.contains('reed-tts-speaking')).toBe(false);
      } finally {
        ctrl2.destroy();
      }
    } finally {
      restoreWindow();
    }
  });

  it('suppresses onStateChange callbacks after destroy() for an active session and a later stop()', () => {
    const utteranceDesc = Object.getOwnPropertyDescriptor(window, 'SpeechSynthesisUtterance');
    const synthDesc = Object.getOwnPropertyDescriptor(window, 'speechSynthesis');
    const synth = {
      speaking: false,
      pending: false,
      getVoices: () => [],
      cancel: vi.fn(),
      pause: vi.fn(),
      resume: vi.fn(),
      speak: vi.fn(),
    };
    const restoreWindow = () => {
      if (utteranceDesc) {
        Object.defineProperty(window, 'SpeechSynthesisUtterance', utteranceDesc);
      } else {
        delete (window as unknown as Record<string, unknown>).SpeechSynthesisUtterance;
      }
      if (synthDesc) {
        Object.defineProperty(window, 'speechSynthesis', synthDesc);
      } else {
        delete (window as unknown as Record<string, unknown>).speechSynthesis;
      }
    };

    try {
      Object.defineProperty(window, 'speechSynthesis', {
        configurable: true,
        writable: true,
        value: synth,
      });
      Object.defineProperty(window, 'SpeechSynthesisUtterance', {
        configurable: true,
        writable: true,
        value: class {
          rate = 1;
          voice: unknown = null;
          onend: (() => void) | null = null;
          onerror: (() => void) | null = null;
          constructor(public text: string) {}
        },
      });

      const onStateChange = vi.fn();
      const ctrl = createTtsController(onStateChange);
      const root = document.createElement('div');
      root.innerHTML = '<p>正在朗读的段落</p>';
      ctrl.start(root);
      expect(ctrl.getState().speaking).toBe(true);
      expect(onStateChange).toHaveBeenCalled();
      expect(root.querySelector('p')?.classList.contains('reed-tts-speaking')).toBe(true);

      onStateChange.mockClear();
      ctrl.destroy();
      expect(onStateChange).not.toHaveBeenCalled();
      expect(root.querySelector('p')?.classList.contains('reed-tts-speaking')).toBe(false);

      ctrl.stop();
      expect(onStateChange).not.toHaveBeenCalled();
    } finally {
      restoreWindow();
    }
  });

  it('syncs voiceURI to the fallback voice when the configured voiceURI is unavailable', () => {
    const utteranceDesc = Object.getOwnPropertyDescriptor(window, 'SpeechSynthesisUtterance');
    const synthDesc = Object.getOwnPropertyDescriptor(window, 'speechSynthesis');
    const fallbackVoice = {
      voiceURI: 'voice-fallback',
      name: 'Fallback Voice',
      lang: 'zh-CN',
      default: true,
    };
    const synth = {
      speaking: false,
      pending: false,
      getVoices: () => [fallbackVoice],
      cancel: vi.fn(),
      pause: vi.fn(),
      resume: vi.fn(),
      speak: vi.fn(),
    };
    const restoreWindow = () => {
      if (utteranceDesc) {
        Object.defineProperty(window, 'SpeechSynthesisUtterance', utteranceDesc);
      } else {
        delete (window as unknown as Record<string, unknown>).SpeechSynthesisUtterance;
      }
      if (synthDesc) {
        Object.defineProperty(window, 'speechSynthesis', synthDesc);
      } else {
        delete (window as unknown as Record<string, unknown>).speechSynthesis;
      }
    };

    try {
      Object.defineProperty(window, 'speechSynthesis', {
        configurable: true,
        writable: true,
        value: synth,
      });
      Object.defineProperty(window, 'SpeechSynthesisUtterance', {
        configurable: true,
        writable: true,
        value: class {
          rate = 1;
          voice: unknown = null;
          onend: (() => void) | null = null;
          onerror: (() => void) | null = null;
          constructor(public text: string) {}
        },
      });

      const ctrl = createTtsController(vi.fn());
      ctrl.setVoice('missing-voice-uri');
      const root = document.createElement('div');
      root.innerHTML = '<p>测试回退语音</p>';
      ctrl.start(root);
      expect(ctrl.getState().voiceURI).toBe('voice-fallback');
      ctrl.destroy();
    } finally {
      restoreWindow();
    }
  });
});

describe('BookmarksPanel.svelte', () => {
  it('adds, jumps to, and deletes bookmarks', async () => {
    const onAddBookmark = vi.fn();
    const onJumpBookmark = vi.fn();
    const onDeleteBookmark = vi.fn();
    const bm: BookmarkEntry = {
      id: 'bm-1',
      label: '第一章要点',
      scrollTop: 200,
      scrollRatio: 0.4,
      sectionIndex: 0,
      createdAt: 1700000000,
    };

    render(BookmarksPanel, {
      props: {
        documentPath: 'C:\\vault\\book.md',
        documentFormat: 'markdown',
        bookmarks: [bm],
        defaultLabel: '默认书签',
        onAddBookmark,
        onJumpBookmark,
        onDeleteBookmark,
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: /\+ 添加当前书签/ }));
    const input = screen.getByLabelText('书签名称') as HTMLInputElement;
    await fireEvent.input(input, { target: { value: '自定义位置' } });
    await fireEvent.click(screen.getByRole('button', { name: '保存' }));
    expect(onAddBookmark).toHaveBeenCalledWith('自定义位置');

    await fireEvent.click(screen.getByRole('button', { name: /^第一章要点/ }));
    expect(onJumpBookmark).toHaveBeenCalledWith(bm);

    await fireEvent.click(screen.getByRole('button', { name: '删除书签 第一章要点' }));
    expect(onDeleteBookmark).toHaveBeenCalledWith('bm-1');
  });
});

describe('TagEditorModal.svelte', () => {
  it('adds tags, toggles existing tags, guards IME Escape, and saves', async () => {
    const onSave = vi.fn();
    const onClose = vi.fn();

    render(TagEditorModal, {
      props: {
        open: true,
        bookTitle: 'Rust 设计之道',
        currentTags: ['系统'],
        allExistingTags: ['系统', '架构'],
        onSave,
        onClose,
      },
    });

    const input = screen.getByLabelText('新标签名称') as HTMLInputElement;
    await fireEvent.input(input, { target: { value: '性能优化' } });
    await fireEvent.keyDown(input, { key: 'Escape', isComposing: true });
    expect(onClose).not.toHaveBeenCalled();

    await fireEvent.keyDown(input, { key: 'Enter' });
    await fireEvent.click(screen.getByRole('button', { name: '架构' }));
    await fireEvent.click(screen.getByRole('button', { name: '保存' }));
    expect(onSave).toHaveBeenCalledWith(['系统', '性能优化', '架构']);
  });
});

describe('LibraryHome.svelte v1.4.0 features', () => {
  it('filters by reading status and tags, requests DOCX covers, and displays local reading stats', async () => {
    vi.mocked(getBookCover).mockClear();
    const ws: WorkspaceSnapshot = {
      kind: 'folder',
      rootPath: 'C:\\vault',
      displayName: 'vault',
      fileCount: 4,
      truncated: false,
      initialFile: 'C:\\vault\\alpha.md',
      tree: [
        { name: 'alpha.md', path: 'C:\\vault\\alpha.md', isDir: false, format: 'markdown', children: [] },
        { name: 'beta.docx', path: 'C:\\vault\\beta.docx', isDir: false, format: 'docx', children: [] },
        { name: 'gamma.txt', path: 'C:\\vault\\gamma.txt', isDir: false, format: 'plain-text', children: [] },
        { name: 'delta.txt', path: 'C:\\vault\\delta.txt', isDir: false, format: 'plain-text', children: [] },
      ],
    };

    const todayKey = getLocalDateKey();
    render(LibraryHome, {
      props: {
        workspaces: [ws],
        recentFiles: [],
        favoriteFiles: [],
        readingProgress: {
          'c:/vault/alpha.md': 0,
          'c:/vault/beta.docx': 0.5,
          'c:/vault/gamma.txt': 0.98,
          'c:/vault/delta.txt': 1,
        },
        bookTags: {
          'c:/vault/beta.docx': ['技术'],
        },
        readingStats: {
          totalSeconds: 600,
          dailySeconds: { [todayKey]: 180 },
          documentSeconds: {},
        },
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
      },
    });

    // Local reading duration badge shown
    expect(screen.getByText('今日 3 分钟')).toBeTruthy();

    // DOCX cover requested
    expect(getBookCover).toHaveBeenCalledWith('C:\\vault\\beta.docx');

    // Status filters
    await fireEvent.click(screen.getByRole('button', { name: '在读' }));
    expect(screen.getByRole('button', { name: '打开 beta' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '打开 alpha' })).toBeNull();
    expect(screen.getByRole('button', { name: '打开 gamma' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '打开 delta' })).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: '已读' }));
    expect(screen.queryByRole('button', { name: '打开 gamma' })).toBeNull();
    expect(screen.getByRole('button', { name: '打开 delta' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: '全部状态' }));
    await fireEvent.click(screen.getByRole('button', { name: '#技术' }));
    expect(screen.getByRole('button', { name: '打开 beta' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '打开 alpha' })).toBeNull();
  });
});

describe('ReaderSettingsPopover.svelte v1.4.0 features', () => {
  it('supports system font dropdown, paragraph indent, cjk spacing, chinese variant, auto-scroll & TTS', async () => {
    const onChangePreferences = vi.fn();
    const onRequestSystemFonts = vi.fn();
    const onToggleAutoScroll = vi.fn();
    const onToggleTts = vi.fn();

    render(ReaderSettingsPopover, {
      props: {
        theme: 'light',
        preferences: { ...DEFAULT_READER_PREFERENCES },
        windowMode: { ...DEFAULT_WINDOW_MODE },
        focusMode: false,
        systemFonts: ['LXGW WenKai', 'Microsoft YaHei'],
        autoScrollActive: false,
        autoScrollSpeed: 4,
        ttsSupported: true,
        ttsActive: false,
        isPdf: false,
        onChangeTheme: vi.fn(),
        onChangePreferences,
        onRequestSystemFonts,
        onToggleAutoScroll,
        onChangeAutoScrollSpeed: vi.fn(),
        onToggleTts,
        onPreviewWindowMode: vi.fn(),
        onCommitWindowMode: vi.fn(),
        onResetWindowMode: vi.fn(),
        onToggleFocusMode: vi.fn(),
      },
    });

    const fontInput = screen.getByLabelText('自定义字体名称');
    await fireEvent.focus(fontInput);
    expect(onRequestSystemFonts).toHaveBeenCalledTimes(1);
    await fireEvent.click(screen.getByRole('option', { name: 'LXGW WenKai' }));
    expect(onChangePreferences).toHaveBeenCalledWith(
      expect.objectContaining({ customFontFamily: 'LXGW WenKai' }),
    );

    await fireEvent.click(screen.getByRole('button', { name: '繁體' }));
    expect(onChangePreferences).toHaveBeenCalledWith(
      expect.objectContaining({ chineseVariant: 'traditional' }),
    );

    await fireEvent.click(screen.getByRole('tab', { name: '窗口' }));
    const autoScrollRow = screen.getByText('自动滚屏').closest('.rs-toggle-row') as HTMLElement;
    await fireEvent.click(within(autoScrollRow).getByRole('button', { name: '开启' }));
    expect(onToggleAutoScroll).toHaveBeenCalledTimes(1);
    await fireEvent.click(screen.getByRole('button', { name: '朗读' }));
    expect(onToggleTts).toHaveBeenCalledTimes(1);
  });
});
