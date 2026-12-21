<script lang="ts">
  import AppearancePopover from './AppearancePopover.svelte';
  import OpenMenu from './OpenMenu.svelte';
  import type {
    AnnotationStorageMode,
    CloseBehavior,
    RawHtmlPolicy,
    ReaderPreferences,
    ThemeMode,
  } from '../types';

  interface Props {
    title: string;
    hasDocument: boolean;
    isFavorite?: boolean;
    activeDocumentIsPdf?: boolean;
    hasWorkspaces?: boolean;
    annotationCount?: number;
    rightTab?: 'toc' | 'annotations';
    progress: number;
    theme: ThemeMode;
    preferences: ReaderPreferences;
    closeBehavior: CloseBehavior;
    rawHtmlPolicy: RawHtmlPolicy;
    annotationStorage?: AnnotationStorageMode;
    backupBusy?: boolean;
    autoCheckUpdates: boolean;
    appVersion: string;
    updateAvailableVersion: string | null;
    checkingUpdate: boolean;
    trayAvailable: boolean;
    showFiles: boolean;
    showToc: boolean;
    showCompactOpen?: boolean;
    canGoBack?: boolean;
    canGoForward?: boolean;
    splitOpen?: boolean;
    focusMode: boolean;
    samplesAvailable: boolean;
    busyLabel: string | null;
    dialogPending: boolean;
    disabled?: boolean;
    isMaximized?: boolean;
    onOpenFile: () => void;
    onOpenFolder: () => void;
    onOpenSamples: () => void;
    onToggleFiles: () => void;
    onToggleToc: () => void;
    onToggleSplit?: () => void;
    onToggleFocusMode: () => void;
    onGoBack: () => void;
    onGoForward: () => void;
    onOpenFind: () => void;
    onOpenWorkspaceSearch?: () => void;
    onToggleAnnotations?: () => void;
    onOpenExportPdf?: () => void;
    onToggleFavorite?: () => void;
    onOpenExternalEditor?: () => void;
    onOpenShortcuts: () => void;
    onChangeTheme: (theme: ThemeMode) => void;
    onChangePreferences: (prefs: ReaderPreferences) => void;
    onChangeCloseBehavior: (behavior: CloseBehavior) => void;
    onChangeRawHtmlPolicy: (policy: RawHtmlPolicy) => void;
    onChangeAnnotationStorage?: (mode: AnnotationStorageMode) => void;
    onExportBackup?: () => void;
    onImportBackup?: () => void;
    onChangeAutoCheckUpdates: (enabled: boolean) => void;
    onCheckUpdates: () => void;
    onMinimize: () => void;
    onToggleMaximize: () => void;
    onCloseWindow: () => void;
  }

  let {
    title,
    hasDocument,
    isFavorite = false,
    activeDocumentIsPdf = false,
    hasWorkspaces = false,
    annotationCount = 0,
    rightTab = 'toc',
    progress,
    theme,
    preferences,
    closeBehavior,
    rawHtmlPolicy,
    annotationStorage = 'app-data',
    backupBusy = false,
    autoCheckUpdates,
    appVersion,
    updateAvailableVersion,
    checkingUpdate,
    trayAvailable,
    showFiles,
    showToc,
    showCompactOpen = false,
    canGoBack = false,
    canGoForward = false,
    splitOpen = false,
    focusMode,
    samplesAvailable,
    busyLabel,
    dialogPending,
    disabled = false,
    isMaximized = false,
    onOpenFile,
    onOpenFolder,
    onOpenSamples,
    onToggleFiles,
    onToggleToc,
    onToggleSplit,
    onToggleFocusMode,
    onGoBack,
    onGoForward,
    onOpenFind,
    onOpenWorkspaceSearch,
    onToggleAnnotations,
    onOpenExportPdf,
    onToggleFavorite,
    onOpenExternalEditor,
    onOpenShortcuts,
    onChangeTheme,
    onChangePreferences,
    onChangeCloseBehavior,
    onChangeRawHtmlPolicy,
    onChangeAnnotationStorage,
    onExportBackup,
    onImportBackup,
    onChangeAutoCheckUpdates,
    onCheckUpdates,
    onMinimize,
    onToggleMaximize,
    onCloseWindow,
  }: Props = $props();

  let appearanceOpen = $state(false);
  let openMenuOpen = $state(false);
  let appearanceWrap = $state<HTMLDivElement | null>(null);
  let openMenuWrap = $state<HTMLDivElement | null>(null);

  const progressPercent = $derived(Math.round(Math.min(1, Math.max(0, progress)) * 100));

  $effect(() => {
    if (disabled || dialogPending) {
      appearanceOpen = false;
      openMenuOpen = false;
    }
  });

  $effect(() => {
    if (!showCompactOpen) {
      openMenuOpen = false;
    }
  });

  $effect(() => {
    if (!appearanceOpen && !openMenuOpen) return;

    const handleDocPointerDown = (event: MouseEvent) => {
      const target = event.target as Node;
      if (appearanceOpen && appearanceWrap && !appearanceWrap.contains(target)) {
        appearanceOpen = false;
      }
      if (openMenuOpen && openMenuWrap && !openMenuWrap.contains(target)) {
        openMenuOpen = false;
      }
    };

    const handleKeyDown = (event: KeyboardEvent) => {
      if (document.querySelector('[role="dialog"][aria-modal="true"]') !== null) {
        return;
      }
      if (event.key === 'Escape') {
        if (event.target instanceof Element && event.target.closest('[data-escape-local]')) {
          return;
        }
        event.preventDefault();
        event.stopImmediatePropagation();
        appearanceOpen = false;
        openMenuOpen = false;
      }
    };

    window.addEventListener('mousedown', handleDocPointerDown);
    window.addEventListener('keydown', handleKeyDown, true);
    return () => {
      window.removeEventListener('mousedown', handleDocPointerDown);
      window.removeEventListener('keydown', handleKeyDown, true);
    };
  });

  function handleHeaderDoubleClick(event: MouseEvent) {
    const target = event.target as HTMLElement | null;
    if (target?.closest('button, input, select, [role="menu"], [role="dialog"]')) {
      return;
    }
    onToggleMaximize();
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<header class="titlebar" data-tauri-drag-region ondblclick={handleHeaderDoubleClick}>
  <div class="titlebar-left" data-tauri-drag-region>
    <div class="brand" data-tauri-drag-region title="留白 · Reed">
      <svg class="brand-glyph" viewBox="0 0 1024 1024" aria-hidden="true">
        <path
          d="M 82 68 C 198 68, 304 94, 386 148 L 386 956 L 82 956 Z"
          fill="var(--brand-mark)"
        />
        <path
          d="M 502 148 C 600 94, 734 68, 892 68 L 892 372 C 892 518, 824 614, 728 652 L 948 956 L 774 956 L 594 696 C 564 706, 532 712, 502 718 L 502 574 C 638 552, 748 488, 748 364 L 748 224 C 660 224, 568 258, 502 318 Z"
          fill="var(--brand-mark)"
        />
        <circle cx="642" cy="408" r="64" fill="var(--brand-dot)" />
      </svg>
      <span class="brand-name">留白</span>
    </div>

    <button
      type="button"
      class="icon-btn"
      class:active={showFiles}
      {disabled}
      onclick={onToggleFiles}
      title="切换文件栏 (Ctrl+B)"
      aria-label="切换文件栏"
    >
      <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
        <rect x="2" y="2.5" width="12" height="11" rx="2" />
        <line x1="6.2" y1="2.5" x2="6.2" y2="13.5" />
      </svg>
    </button>

    <button
      type="button"
      class="icon-btn"
      disabled={disabled || !canGoBack}
      onclick={onGoBack}
      title="后退 (Alt+←)"
      aria-label="阅读历史后退"
    >
      <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M9.8 3.8L5.6 8l4.2 4.2" />
      </svg>
    </button>

    <button
      type="button"
      class="icon-btn"
      disabled={disabled || !canGoForward}
      onclick={onGoForward}
      title="前进 (Alt+→)"
      aria-label="阅读历史前进"
    >
      <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M6.2 3.8L10.4 8l-4.2 4.2" />
      </svg>
    </button>

    {#if showCompactOpen}
      <div class="popover-wrap" bind:this={openMenuWrap}>
        <button
          type="button"
          class="compact-open-btn"
          class:active={openMenuOpen}
          disabled={disabled || dialogPending}
          onclick={() => {
            appearanceOpen = false;
            openMenuOpen = !openMenuOpen;
          }}
          aria-expanded={openMenuOpen}
          title="打开文件、文件夹或示例文档 (Ctrl+O)"
          aria-label="打开文档或文件夹"
        >
          <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
            <path d="M8 3.2v9.6M3.2 8h9.6" />
          </svg>
          <span class="compact-open-label">打开</span>
        </button>

        {#if openMenuOpen}
          <OpenMenu
            {samplesAvailable}
            disabled={disabled || dialogPending}
            placement="bottom-start"
            {onOpenFile}
            {onOpenFolder}
            {onOpenSamples}
            onClose={() => (openMenuOpen = false)}
          />
        {/if}
      </div>
    {/if}
  </div>

  <div class="titlebar-center" data-tauri-drag-region>
    <span class="doc-title" {title}>{title || '留白 · Reed'}</span>
    {#if busyLabel}
      <span class="busy-pill" role="status">{busyLabel}</span>
    {:else if hasDocument}
      <span class="progress-text" title="当前阅读进度">· {progressPercent}%</span>
    {/if}
  </div>

  <div class="titlebar-right" data-tauri-drag-region>
    <div class="tool-icons">
      <div class="popover-wrap" bind:this={appearanceWrap}>
        <button
          type="button"
          class="icon-btn icon-btn-badged"
          class:active={appearanceOpen}
          {disabled}
          onclick={() => {
            openMenuOpen = false;
            appearanceOpen = !appearanceOpen;
          }}
          aria-expanded={appearanceOpen}
          title={updateAvailableVersion
            ? `外观与排版设置（发现新版本 v${updateAvailableVersion}）`
            : '外观与排版设置'}
          aria-label="外观与排版设置"
        >
          <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
            <path d="M2.5 11.8L5.6 4.2l3.1 7.6" />
            <path d="M3.5 9.5h4.2" />
            <path d="M10.4 7.5a2.1 2.1 0 0 1 3.1 1.4v2.9" />
            <path d="M13.5 9.6c-1.7 0-3.1.5-3.1 1.5s1 1.1 1.8 1.1c.8 0 1.3-.4 1.3-1.1" />
          </svg>
          {#if updateAvailableVersion}
            <span class="update-dot" aria-hidden="true"></span>
          {/if}
        </button>

        {#if appearanceOpen}
          <AppearancePopover
            {theme}
            {preferences}
            {closeBehavior}
            {rawHtmlPolicy}
            {annotationStorage}
            {backupBusy}
            {autoCheckUpdates}
            {appVersion}
            {updateAvailableVersion}
            {checkingUpdate}
            {trayAvailable}
            placement="bottom-end"
            {disabled}
            {onChangeTheme}
            {onChangePreferences}
            {onChangeCloseBehavior}
            {onChangeRawHtmlPolicy}
            {onChangeAnnotationStorage}
            onExportBackup={() => {
              appearanceOpen = false;
              onExportBackup?.();
            }}
            onImportBackup={() => {
              appearanceOpen = false;
              onImportBackup?.();
            }}
            {onChangeAutoCheckUpdates}
            onCheckUpdates={() => {
              appearanceOpen = false;
              onCheckUpdates();
            }}
            onOpenShortcuts={() => {
              appearanceOpen = false;
              onOpenShortcuts();
            }}
          />
        {/if}
      </div>

      <button
        type="button"
        class="icon-btn"
        disabled={disabled || !hasDocument}
        onclick={onOpenFind}
        title="文内查找 (Ctrl+F)"
        aria-label="文内查找"
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="7" cy="7" r="4.3" />
          <path d="M10.4 10.4L13.5 13.5" />
        </svg>
      </button>

      <button
        type="button"
        class="icon-btn"
        disabled={disabled || !hasWorkspaces}
        onclick={() => onOpenWorkspaceSearch?.()}
        title="工作区全文搜索 (Ctrl+Shift+F)"
        aria-label="工作区全文搜索"
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M2.2 3.5h6M2.2 6.8h4.5M2.2 10.1h3.5" />
          <circle cx="10.4" cy="9.6" r="2.8" />
          <path d="M12.5 11.7l1.8 1.8" />
        </svg>
      </button>

      <button
        type="button"
        class="icon-btn icon-btn-badged"
        class:active={showToc && rightTab === 'annotations'}
        disabled={disabled || !hasDocument}
        onclick={() => onToggleAnnotations?.()}
        title={annotationCount > 0
          ? `批注笔记（${annotationCount} 条 · Ctrl+Shift+A）`
          : '批注笔记 (Ctrl+Shift+A)'}
        aria-label="打开批注笔记"
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M3 11.2l7.9-7.9 1.8 1.8L4.8 13H3v-1.8z" />
          <path d="M2.5 13.8h11" />
        </svg>
        {#if annotationCount > 0}
          <span class="update-dot" aria-hidden="true"></span>
        {/if}
      </button>

      <button
        type="button"
        class="icon-btn"
        class:active={isFavorite}
        disabled={disabled || !hasDocument}
        onclick={() => onToggleFavorite?.()}
        title={isFavorite ? '取消收藏 (Ctrl+D)' : '收藏当前文档 (Ctrl+D)'}
        aria-label={isFavorite ? '取消收藏当前文档' : '收藏当前文档'}
        aria-pressed={isFavorite}
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <path
            d="M8 2.4l1.7 3.45 3.8.55-2.75 2.68.65 3.78L8 11.08l-3.4 1.78.65-3.78L2.5 6.4l3.8-.55z"
            fill={isFavorite ? 'var(--brand-dot, #c86a3b)' : 'none'}
            stroke={isFavorite ? 'var(--brand-dot, #c86a3b)' : 'currentColor'}
          />
        </svg>
      </button>

      <button
        type="button"
        class="icon-btn"
        disabled={disabled || !hasDocument}
        onclick={() => onOpenExternalEditor?.()}
        title="在外部编辑器中打开 (Ctrl+E)"
        aria-label="在外部编辑器中打开"
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M9.5 2.8h3.7v3.7M13.2 2.8L7.4 8.6" />
          <path d="M12.2 9.4v2.7a1.2 1.2 0 0 1-1.2 1.2H3.9a1.2 1.2 0 0 1-1.2-1.2V5a1.2 1.2 0 0 1 1.2-1.2h2.7" />
        </svg>
      </button>

      <button
        type="button"
        class="icon-btn"
        disabled={disabled || !hasDocument || activeDocumentIsPdf}
        onclick={() => onOpenExportPdf?.()}
        title={activeDocumentIsPdf ? 'PDF 文档暂不支持再次导出' : '导出为 PDF / 打印 (Ctrl+Shift+P)'}
        aria-label="导出为 PDF 或打印"
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M4 6V2.5h8V6" />
          <rect x="2.5" y="6" width="11" height="5.5" rx="1.4" />
          <path d="M4.5 9.5h7v4h-7z" />
        </svg>
      </button>

      <button
        type="button"
        class="icon-btn"
        class:active={splitOpen}
        disabled={disabled || !hasDocument}
        onclick={() => onToggleSplit?.()}
        title={splitOpen ? '关闭分屏对照 (Ctrl+\\)' : '分屏对照阅读 (Ctrl+\\)'}
        aria-label={splitOpen ? '关闭分屏对照' : '开启分屏对照'}
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <rect x="2" y="2.5" width="12" height="11" rx="2" />
          <line x1="8" y1="2.5" x2="8" y2="13.5" />
        </svg>
      </button>

      <button
        type="button"
        class="icon-btn"
        class:active={focusMode}
        {disabled}
        onclick={onToggleFocusMode}
        title={focusMode ? '退出专注阅读 (Esc)' : '进入专注阅读模式'}
        aria-label={focusMode ? '退出专注阅读模式' : '进入专注阅读模式'}
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M2.8 5.8V2.8h3M10.2 2.8h3v3M13.2 10.2v3h-3M5.8 13.2h-3v-3" />
        </svg>
      </button>

      <button
        type="button"
        class="icon-btn"
        class:active={showToc && rightTab === 'toc'}
        {disabled}
        onclick={onToggleToc}
        title="切换目录大纲"
        aria-label="切换目录大纲"
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <rect x="2" y="2.5" width="12" height="11" rx="2" />
          <line x1="9.8" y1="2.5" x2="9.8" y2="13.5" />
        </svg>
      </button>
    </div>

    <span class="caption-divider" aria-hidden="true"></span>

    <div class="window-controls">
      <button
        type="button"
        class="caption-btn"
        onclick={onMinimize}
        title="最小化"
        aria-label="最小化窗口"
      >
        <svg class="caption-icon" viewBox="0 0 10 10" aria-hidden="true">
          <line x1="1" y1="5" x2="9" y2="5" />
        </svg>
      </button>

      <button
        type="button"
        class="caption-btn"
        onclick={onToggleMaximize}
        title={isMaximized ? '向下还原' : '最大化'}
        aria-label={isMaximized ? '向下还原窗口' : '最大化窗口'}
      >
        {#if isMaximized}
          <svg class="caption-icon" viewBox="0 0 10 10" aria-hidden="true">
            <rect x="1.5" y="3" width="5.5" height="5.5" rx="0.5" />
            <path d="M3 3V1.5h5.5V7H7" />
          </svg>
        {:else}
          <svg class="caption-icon" viewBox="0 0 10 10" aria-hidden="true">
            <rect x="1.5" y="1.5" width="7" height="7" rx="0.6" />
          </svg>
        {/if}
      </button>

      <button
        type="button"
        class="caption-btn close-btn"
        onclick={onCloseWindow}
        title="关闭"
        aria-label="关闭窗口"
      >
        <svg class="caption-icon" viewBox="0 0 10 10" aria-hidden="true">
          <path d="M1.8 1.8l6.4 6.4M8.2 1.8L1.8 8.2" />
        </svg>
      </button>
    </div>
  </div>
</header>

<style>
  .titlebar {
    height: 40px;
    padding-left: 12px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    background: var(--bg-app);
    flex-shrink: 0;
    position: relative;
    z-index: 60;
    user-select: none;
  }

  .titlebar-left,
  .titlebar-right {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .titlebar-right {
    height: 100%;
    gap: 4px;
  }

  .brand {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding-right: 4px;
    color: var(--text-primary);
    pointer-events: none;
  }

  .brand-glyph {
    width: 16px;
    height: 16px;
    display: block;
    flex-shrink: 0;
  }

  .brand-name {
    font-size: 12.5px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--text-secondary);
  }

  .titlebar-center {
    min-width: 0;
    flex: 1;
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 0 8px;
  }

  .doc-title,
  .progress-text {
    pointer-events: none;
  }

  .doc-title {
    font-size: 12.5px;
    font-weight: 500;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .progress-text {
    font-size: 11.5px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
  }

  .busy-pill {
    font-size: 11px;
    padding: 2px 8px;
    border-radius: 999px;
    color: var(--text-accent);
    background: var(--bg-active);
    flex-shrink: 0;
    pointer-events: none;
  }

  .tool-icons {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .popover-wrap {
    position: relative;
  }

  .icon-btn {
    width: 28px;
    height: 28px;
    padding: 0;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition: background-color 0.13s ease, color 0.13s ease;
  }

  .icon-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .icon-btn.active {
    background: var(--bg-active);
    color: var(--text-accent);
  }

  .icon-btn-badged {
    position: relative;
  }

  .update-dot {
    position: absolute;
    top: 4px;
    right: 4px;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--text-accent);
    pointer-events: none;
  }

  .compact-open-btn {
    height: 26px;
    padding: 0 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: color-mix(in srgb, var(--bg-paper) 60%, transparent);
    color: var(--text-primary);
    font-size: 12px;
    font-weight: 500;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    transition: background-color 0.13s ease, border-color 0.13s ease;
  }

  .compact-open-btn:not(:disabled):hover,
  .compact-open-btn.active {
    background: var(--bg-elevated);
    border-color: var(--border-strong);
  }

  .icon {
    width: 15px;
    height: 15px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
    flex-shrink: 0;
  }

  button:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .caption-divider {
    width: 1px;
    height: 14px;
    margin: 0 2px 0 4px;
    background: var(--border-subtle);
  }

  .window-controls {
    display: flex;
    align-items: stretch;
    height: 100%;
  }

  .caption-btn {
    width: 44px;
    height: 40px;
    padding: 0;
    border: none;
    border-radius: 0;
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .caption-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .caption-btn.close-btn:hover {
    background: var(--window-close-hover);
    color: #ffffff;
  }

  .caption-icon {
    width: 10px;
    height: 10px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.15;
    stroke-linecap: square;
    stroke-linejoin: miter;
  }

  @media (max-width: 900px) {
    .brand-name,
    .compact-open-label {
      display: none;
    }

    .compact-open-btn {
      width: 28px;
      height: 28px;
      padding: 0;
      justify-content: center;
      border-color: transparent;
      background: transparent;
    }
  }
</style>
