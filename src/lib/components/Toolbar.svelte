<script lang="ts">
  import ReaderSettingsPopover from './ReaderSettingsPopover.svelte';
  import type {
    AnnotationStorageMode,
    CloseBehavior,
    RawHtmlPolicy,
    RightSidebarTab,
    ThemeMode,
    ReaderPreferences,
    WindowModePatch,
    WindowModeSnapshot,
  } from '../types';
  import { hasActiveWindowMode } from '../windowMode';

  interface Props {
    title: string;
    hasDocument: boolean;
    isFavorite?: boolean;
    isInShelf?: boolean;
    showAddToShelf?: boolean;
    onAddToShelf?: () => void;
    activeDocumentIsPdf?: boolean;
    hasWorkspaces?: boolean;
    annotationCount?: number;
    rightTab?: RightSidebarTab;
    progress: number;
    theme: ThemeMode;
    preferences: ReaderPreferences;
    windowMode: WindowModeSnapshot;
    systemFonts?: string[];
    autoScrollActive?: boolean;
    autoScrollSpeed?: number;
    ttsSupported?: boolean;
    ttsActive?: boolean;
    closeBehavior?: CloseBehavior;
    rawHtmlPolicy?: RawHtmlPolicy;
    annotationStorage?: AnnotationStorageMode;
    backupBusy?: boolean;
    autoCheckUpdates?: boolean;
    appVersion?: string;
    updateAvailableVersion: string | null;
    checkingUpdate?: boolean;
    trayAvailable?: boolean;
    showFiles: boolean;
    showToc: boolean;
    canGoBack?: boolean;
    canGoForward?: boolean;
    splitOpen?: boolean;
    focusMode: boolean;
    busyLabel: string | null;
    dialogPending: boolean;
    disabled?: boolean;
    isMaximized?: boolean;
    onGoHome?: () => void;
    onToggleFiles: () => void;
    onToggleToc: () => void;
    onToggleSplit?: () => void;
    onToggleFocusMode: () => void;
    onGoBack: () => void;
    onGoForward: () => void;
    onOpenFind: () => void;
    onOpenWorkspaceSearch?: () => void;
    onToggleAnnotations?: () => void;
    onOpenGlobalAnnotations?: () => void;
    onOpenExportPdf?: () => void;
    onToggleFavorite?: () => void;
    onOpenExternalEditor?: () => void;
    onOpenShortcuts: () => void;
    onOpenAppSettings?: () => void;
    onChangeTheme: (theme: ThemeMode) => void;
    onChangePreferences: (prefs: ReaderPreferences) => void;
    onRequestSystemFonts?: () => void;
    onToggleAutoScroll?: () => void;
    onChangeAutoScrollSpeed?: (speed: number) => void;
    onToggleTts?: () => void;
    onPreviewWindowMode: (patch: WindowModePatch) => void;
    onCommitWindowMode: (patch: WindowModePatch, persistRelaxed?: boolean) => void;
    onResetWindowMode: () => void;
    onChangeCloseBehavior?: (behavior: CloseBehavior) => void;
    onChangeRawHtmlPolicy?: (policy: RawHtmlPolicy) => void;
    onChangeAnnotationStorage?: (mode: AnnotationStorageMode) => void;
    onExportBackup?: () => void;
    onImportBackup?: () => void;
    onChangeAutoCheckUpdates?: (enabled: boolean) => void;
    onCheckUpdates?: () => void;
    onMinimize: () => void;
    onToggleMaximize: () => void;
    onCloseWindow: () => void;
  }

  let {
    title,
    hasDocument,
    isFavorite = false,
    isInShelf = false,
    showAddToShelf = false,
    onAddToShelf,
    activeDocumentIsPdf = false,
    hasWorkspaces = false,
    annotationCount = 0,
    rightTab = 'toc',
    progress,
    theme,
    preferences,
    windowMode,
    closeBehavior = 'ask',
    rawHtmlPolicy = 'omit',
    annotationStorage = 'app-data',
    backupBusy = false,
    autoCheckUpdates = true,
    appVersion = '1.4.1',
    updateAvailableVersion,
    checkingUpdate = false,
    trayAvailable = true,
    systemFonts = [],
    autoScrollActive = false,
    autoScrollSpeed = 3,
    ttsSupported = false,
    ttsActive = false,
    showFiles,
    showToc,
    canGoBack = false,
    canGoForward = false,
    splitOpen = false,
    focusMode,
    busyLabel,
    dialogPending,
    disabled = false,
    isMaximized = false,
    onGoHome,
    onToggleFiles,
    onToggleToc,
    onToggleSplit,
    onToggleFocusMode,
    onGoBack,
    onGoForward,
    onOpenFind,
    onOpenWorkspaceSearch,
    onToggleAnnotations,
    onOpenGlobalAnnotations,
    onOpenExportPdf,
    onToggleFavorite,
    onOpenExternalEditor,
    onOpenShortcuts,
    onOpenAppSettings,
    onChangeTheme,
    onChangePreferences,
    onRequestSystemFonts,
    onToggleAutoScroll,
    onChangeAutoScrollSpeed,
    onToggleTts,
    onPreviewWindowMode,
    onCommitWindowMode,
    onResetWindowMode,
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

  let settingsOpen = $state(false);
  let moreMenuOpen = $state(false);
  let settingsWrap = $state<HTMLDivElement | null>(null);
  let moreMenuWrap = $state<HTMLDivElement | null>(null);

  const progressPercent = $derived(Math.round(Math.min(1, Math.max(0, progress)) * 100));
  const windowModeActive = $derived(hasActiveWindowMode(windowMode));
  const hasHistory = $derived(canGoBack || canGoForward);
  const canAddToShelf = $derived(hasDocument && showAddToShelf && !isInShelf && !!onAddToShelf);

  $effect(() => {
    if (disabled || dialogPending) {
      settingsOpen = false;
      moreMenuOpen = false;
    }
  });

  $effect(() => {
    if (!settingsOpen && !moreMenuOpen) return;

    const handleDocPointerDown = (event: MouseEvent) => {
      const target = event.target as Node;
      if (settingsOpen && settingsWrap && !settingsWrap.contains(target)) {
        settingsOpen = false;
      }
      if (moreMenuOpen && moreMenuWrap && !moreMenuWrap.contains(target)) {
        moreMenuOpen = false;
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
        settingsOpen = false;
        moreMenuOpen = false;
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
<header
  class="titlebar"
  data-tauri-drag-region=""
  ondblclick={handleHeaderDoubleClick}
>
  <div class="titlebar-left" data-tauri-drag-region="">
    {#if onGoHome}
      <button
        type="button"
        class="icon-btn"
        {disabled}
        onclick={onGoHome}
        data-tip="返回书架 (Alt+Home)"
        data-tip-align="start"
        aria-label="返回书架"
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M9.8 3.6L5.4 8l4.4 4.4" />
          <line x1="6" y1="8" x2="12.8" y2="8" />
        </svg>
      </button>
    {/if}

    <button
      type="button"
      class="icon-btn"
      class:active={showFiles}
      {disabled}
      onclick={onToggleFiles}
      data-tip="切换文件栏 (Ctrl+B)"
      data-tip-align="start"
      aria-label="切换文件栏"
    >
      <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
        <line x1="2.5" y1="4" x2="13.5" y2="4" />
        <line x1="2.5" y1="8" x2="13.5" y2="8" />
        <line x1="2.5" y1="12" x2="13.5" y2="12" />
      </svg>
    </button>

    {#if hasHistory}
      <div class="history-group">
        <button
          type="button"
          class="icon-btn icon-btn-subtle"
          disabled={disabled || !canGoBack}
          onclick={onGoBack}
          data-tip="后退 (Alt+←)"
          aria-label="阅读历史后退"
        >
          <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
            <path d="M9.8 4L5.8 8l4 4" />
          </svg>
        </button>
        <button
          type="button"
          class="icon-btn icon-btn-subtle"
          disabled={disabled || !canGoForward}
          onclick={onGoForward}
          data-tip="前进 (Alt+→)"
          aria-label="阅读历史前进"
        >
          <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
            <path d="M6.2 4l4 4-4 4" />
          </svg>
        </button>
      </div>
    {/if}
  </div>

  <div class="titlebar-center" data-tauri-drag-region="">
    <span class="doc-title" {title}>{title || '留白 · Reed'}</span>
    {#if busyLabel}
      <span class="busy-pill" role="status">{busyLabel}</span>
    {:else if hasDocument}
      <span class="progress-text" title="当前阅读进度">{progressPercent}%</span>
    {/if}
  </div>

  <div class="titlebar-right" data-tauri-drag-region="">
    <div class="tool-icons">
      <!-- 1. 文内查找 -->
      <button
        type="button"
        class="icon-btn"
        disabled={disabled || !hasDocument}
        onclick={onOpenFind}
        data-tip="文内查找 (Ctrl+F)"
        aria-label="文内查找"
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="7" cy="7" r="4.3" />
          <path d="M10.4 10.4L13.5 13.5" />
        </svg>
      </button>

      <!-- 2. 排版与窗口设置 (Aa 双 Tab) -->
      <div class="popover-wrap" bind:this={settingsWrap}>
        <button
          type="button"
          class="icon-btn icon-btn-badged"
          class:active={settingsOpen || windowModeActive || focusMode}
          {disabled}
          onclick={() => {
            moreMenuOpen = false;
            settingsOpen = !settingsOpen;
          }}
          aria-expanded={settingsOpen}
          data-tip="排版、主题与窗口设置"
          aria-label="排版与窗口设置"
        >
          <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
            <path d="M2.5 11.8L5.6 4.2l3.1 7.6" />
            <path d="M3.5 9.5h4.2" />
            <path d="M10.4 7.5a2.1 2.1 0 0 1 3.1 1.4v2.9" />
            <path d="M13.5 9.6c-1.7 0-3.1.5-3.1 1.5s1 1.1 1.8 1.1c.8 0 1.3-.4 1.3-1.1" />
          </svg>
          {#if updateAvailableVersion || windowModeActive}
            <span class="update-dot" aria-hidden="true"></span>
          {/if}
        </button>

        {#if settingsOpen}
          <ReaderSettingsPopover
            {theme}
            {preferences}
            {windowMode}
            {focusMode}
            {closeBehavior}
            {rawHtmlPolicy}
            {annotationStorage}
            {backupBusy}
            {autoCheckUpdates}
            {appVersion}
            {updateAvailableVersion}
            {checkingUpdate}
            {trayAvailable}
            {disabled}
            {onChangeTheme}
            {onChangePreferences}
            {systemFonts}
            {onRequestSystemFonts}
            {autoScrollActive}
            {autoScrollSpeed}
            {onToggleAutoScroll}
            {onChangeAutoScrollSpeed}
            {ttsSupported}
            {ttsActive}
            {onToggleTts}
            isPdf={activeDocumentIsPdf}
            {onToggleFocusMode}
            {onPreviewWindowMode}
            {onCommitWindowMode}
            {onResetWindowMode}
            {onChangeCloseBehavior}
            {onChangeRawHtmlPolicy}
            {onChangeAnnotationStorage}
            {onExportBackup}
            {onImportBackup}
            {onChangeAutoCheckUpdates}
            {onCheckUpdates}
            {onOpenShortcuts}
            onClose={() => (settingsOpen = false)}
          />
        {/if}
      </div>

      <!-- 3. 目录与批注 -->
      <button
        type="button"
        class="icon-btn icon-btn-badged"
        class:active={showToc}
        {disabled}
        onclick={onToggleToc}
        data-tip={annotationCount > 0 ? `目录与批注（${annotationCount} 条批注）` : '目录与批注'}
        aria-label="切换目录与批注"
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <rect x="2" y="2.5" width="12" height="11" rx="2" />
          <line x1="9.8" y1="2.5" x2="9.8" y2="13.5" />
        </svg>
        {#if annotationCount > 0}
          <span class="update-dot" aria-hidden="true"></span>
        {/if}
      </button>

      <!-- 4. 更多操作 -->
      {#if canAddToShelf}
        <button
          type="button"
          class="shelf-add-btn"
          {disabled}
          onclick={() => onAddToShelf?.()}
          data-tip="加入书架"
          data-tip-align="end"
          aria-label="加入书架"
        >
          <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
            <path d="M3 3.5h4.2c.8 0 1.4.6 1.4 1.4v8c0-.6-.6-1.1-1.4-1.1H3z" />
            <path d="M13 3.5H8.8c-.8 0-1.4.6-1.4 1.4v8c0-.6.6-1.1 1.4-1.1H13z" />
            <path d="M8 5.2v4.2M6.2 7.4L8 9.2l1.8-1.8" />
          </svg>
          <span>加入书架</span>
        </button>
      {/if}

      <div class="popover-wrap" bind:this={moreMenuWrap}>
        <button
          type="button"
          class="icon-btn"
          class:active={moreMenuOpen}
          {disabled}
          onclick={() => {
            settingsOpen = false;
            moreMenuOpen = !moreMenuOpen;
          }}
          aria-expanded={moreMenuOpen}
          data-tip="更多操作"
          data-tip-align="end"
          aria-label="更多操作"
        >
          <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
            <circle cx="3.5" cy="8" r="1.15" fill="currentColor" stroke="none" />
            <circle cx="8" cy="8" r="1.15" fill="currentColor" stroke="none" />
            <circle cx="12.5" cy="8" r="1.15" fill="currentColor" stroke="none" />
          </svg>
        </button>

        {#if moreMenuOpen}
          <div class="more-menu" role="menu" aria-label="更多操作">
            {#if canAddToShelf}
              <button
                type="button"
                role="menuitem"
                class="more-menu-item"
                onclick={() => {
                  moreMenuOpen = false;
                  onAddToShelf?.();
                }}
              >
                <span>加入书架</span>
              </button>
              <div class="menu-divider" role="separator"></div>
            {/if}
            <button
              type="button"
              role="menuitem"
              class="more-menu-item"
              disabled={!hasDocument}
              onclick={() => {
                moreMenuOpen = false;
                onToggleFavorite?.();
              }}
            >
              <span>{isFavorite ? '取消收藏' : '收藏当前文档'}</span>
              <span class="menu-kbd">Ctrl+D</span>
            </button>
            <button
              type="button"
              role="menuitem"
              class="more-menu-item"
              disabled={!hasDocument}
              onclick={() => {
                moreMenuOpen = false;
                onToggleAnnotations?.();
              }}
            >
              <span>{showToc && rightTab === 'annotations' ? '查看目录大纲' : `批注笔记（${annotationCount}）`}</span>
              <span class="menu-kbd">Ctrl+Shift+A</span>
            </button>
            {#if onOpenGlobalAnnotations}
              <button
                type="button"
                role="menuitem"
                class="more-menu-item"
                onclick={() => {
                  moreMenuOpen = false;
                  onOpenGlobalAnnotations();
                }}
              >
                <span>全部批注</span>
              </button>
            {/if}
            <button
              type="button"
              role="menuitem"
              class="more-menu-item"
              disabled={!hasDocument}
              onclick={() => {
                moreMenuOpen = false;
                onToggleSplit?.();
              }}
            >
              <span>{splitOpen ? '关闭分屏对照' : '分屏对照阅读'}</span>
              <span class="menu-kbd">Ctrl+\</span>
            </button>
            <button
              type="button"
              role="menuitem"
              class="more-menu-item"
              onclick={() => {
                moreMenuOpen = false;
                onToggleFocusMode();
              }}
            >
              <span>{focusMode ? '退出专注阅读' : '专注阅读模式'}</span>
              {#if focusMode}
                <span class="menu-kbd">Esc</span>
              {/if}
            </button>

            <div class="menu-divider" role="separator"></div>

            <button
              type="button"
              role="menuitem"
              class="more-menu-item"
              disabled={!hasWorkspaces}
              onclick={() => {
                moreMenuOpen = false;
                onOpenWorkspaceSearch?.();
              }}
            >
              <span>工作区全文检索</span>
              <span class="menu-kbd">Ctrl+Shift+F</span>
            </button>
            <button
              type="button"
              role="menuitem"
              class="more-menu-item"
              disabled={!hasDocument}
              onclick={() => {
                moreMenuOpen = false;
                onOpenExternalEditor?.();
              }}
            >
              <span>在外部编辑器打开</span>
              <span class="menu-kbd">Ctrl+E</span>
            </button>
            <button
              type="button"
              role="menuitem"
              class="more-menu-item"
              disabled={!hasDocument || activeDocumentIsPdf}
              onclick={() => {
                moreMenuOpen = false;
                onOpenExportPdf?.();
              }}
            >
              <span>{activeDocumentIsPdf ? '导出为 PDF（暂不支持 PDF）' : '导出为 PDF / 打印'}</span>
              <span class="menu-kbd">Ctrl+Shift+P</span>
            </button>

            <div class="menu-divider" role="separator"></div>

            <button
              type="button"
              role="menuitem"
              class="more-menu-item"
              onclick={() => {
                moreMenuOpen = false;
                onOpenAppSettings?.();
              }}
            >
              <span>外观与应用设置</span>
            </button>
            <button
              type="button"
              role="menuitem"
              class="more-menu-item"
              disabled={checkingUpdate}
              onclick={() => {
                moreMenuOpen = false;
                onCheckUpdates?.();
              }}
            >
              <span>
                {checkingUpdate
                  ? '正在检查更新…'
                  : updateAvailableVersion
                    ? `发现新版本 v${updateAvailableVersion}`
                    : '检查更新'}
              </span>
            </button>
            <button
              type="button"
              role="menuitem"
              class="more-menu-item"
              onclick={() => {
                moreMenuOpen = false;
                onOpenShortcuts();
              }}
            >
              <span>快捷键说明</span>
              <span class="menu-kbd">F1</span>
            </button>
          </div>
        {/if}
      </div>
    </div>

    <div class="window-controls">
      <button
        type="button"
        class="caption-btn"
        onclick={onMinimize}
        data-tip="最小化"
        data-tip-align="end"
        aria-label="最小化窗口"
      >
        <svg class="caption-icon" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M3.5 8h9" />
        </svg>
      </button>

      <button
        type="button"
        class="caption-btn"
        onclick={onToggleMaximize}
        data-tip={isMaximized ? '向下还原' : '最大化'}
        data-tip-align="end"
        aria-label={isMaximized ? '向下还原窗口' : '最大化窗口'}
      >
        {#if isMaximized}
          <svg class="caption-icon" viewBox="0 0 16 16" aria-hidden="true">
            <rect x="3" y="5" width="7.5" height="7.5" rx="1.5" />
            <path d="M5.5 5V4.2A1.2 1.2 0 0 1 6.7 3h5.1A1.2 1.2 0 0 1 13 4.2v5.1a1.2 1.2 0 0 1-1.2 1.2h-.8" />
          </svg>
        {:else}
          <svg class="caption-icon" viewBox="0 0 16 16" aria-hidden="true">
            <rect x="3.5" y="3.5" width="9" height="9" rx="1.8" />
          </svg>
        {/if}
      </button>

      <button
        type="button"
        class="caption-btn close-btn"
        onclick={onCloseWindow}
        data-tip="关闭"
        data-tip-align="end"
        aria-label="关闭窗口"
      >
        <svg class="caption-icon" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" />
        </svg>
      </button>
    </div>
  </div>
</header>

<style>
  .titlebar {
    height: 42px;
    padding-left: 10px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    background: var(--surface-app-bg, var(--bg-app));
    flex-shrink: 0;
    position: relative;
    z-index: 115;
    user-select: none;
  }

  .titlebar-left,
  .titlebar-right {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .titlebar-right {
    height: 100%;
    gap: 6px;
  }

  .history-group {
    display: inline-flex;
    align-items: center;
    gap: 1px;
    margin-left: 2px;
  }

  .tool-icons {
    display: inline-flex;
    align-items: center;
    gap: 2px;
  }

  .titlebar-center {
    min-width: 0;
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 0 8px;
    pointer-events: none;
  }

  .doc-title {
    max-width: min(56vw, 520px);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 550;
    color: var(--text-primary);
    letter-spacing: 0.01em;
  }

  .progress-text {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
  }

  .busy-pill {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-accent);
    background: var(--bg-active);
    padding: 1px 8px;
    border-radius: 999px;
    flex-shrink: 0;
  }

  .popover-wrap {
    position: relative;
    display: inline-flex;
  }

  .icon-btn {
    position: relative;
    width: 28px;
    height: 28px;
    padding: 0;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--text-secondary);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .icon-btn-subtle {
    width: 24px;
    height: 24px;
    color: var(--text-muted);
  }

  .icon-btn:not(:disabled):hover,
  .icon-btn.active {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .icon-btn.active {
    background: var(--bg-pill);
  }

  .icon-btn:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .shelf-add-btn {
    height: 28px;
    padding: 0 9px;
    border: 1px solid color-mix(in srgb, var(--text-muted) 18%, transparent);
    border-radius: 8px;
    background: color-mix(in srgb, var(--bg-paper) 72%, transparent);
    color: var(--text-secondary);
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    white-space: nowrap;
    cursor: pointer;
    transition: background-color 0.12s ease, color 0.12s ease, border-color 0.12s ease;
  }

  .shelf-add-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
    border-color: color-mix(in srgb, var(--text-muted) 26%, transparent);
  }

  .shelf-add-btn:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .shelf-add-btn .icon {
    width: 13px;
    height: 13px;
  }

  @media (max-width: 900px) {
    .shelf-add-btn span {
      display: none;
    }

    .shelf-add-btn {
      width: 28px;
      padding: 0;
      justify-content: center;
    }
  }

  .icon {
    width: 15px;
    height: 15px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.55;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .update-dot {
    position: absolute;
    top: 4px;
    right: 4px;
    width: 6px;
    height: 6px;
    border-radius: 999px;
    background: var(--brand-dot, #c86a3b);
    pointer-events: none;
  }

  .more-menu {
    position: absolute;
    top: calc(100% + 8px);
    right: 0;
    z-index: 95;
    min-width: 230px;
    max-height: calc(100vh - 58px);
    overflow-y: auto;
    padding: 6px;
    border-radius: 12px;
    background: var(--bg-paper);
    border: 1px solid color-mix(in srgb, var(--text-muted) 16%, transparent);
    box-shadow: var(--shadow-popover);
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .more-menu-item {
    border: none;
    background: transparent;
    color: var(--text-primary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    padding: 7px 10px;
    border-radius: 7px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    text-align: left;
    cursor: pointer;
    transition: background-color 0.12s ease;
  }

  .more-menu-item:not(:disabled):hover {
    background: var(--bg-pill);
  }

  .more-menu-item:disabled {
    opacity: 0.42;
    cursor: default;
  }

  .menu-kbd {
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-family: ui-monospace, 'Cascadia Mono', monospace;
    flex-shrink: 0;
  }

  .menu-divider {
    height: 1px;
    background: color-mix(in srgb, var(--text-muted) 14%, transparent);
    margin: 4px 6px;
  }

  .window-controls {
    display: flex;
    align-items: center;
    gap: 3px;
    height: 100%;
    margin-left: 6px;
    margin-right: 6px;
  }

  .caption-btn {
    width: 32px;
    height: 28px;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--text-secondary);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    cursor: pointer;
    transition: background-color 0.14s ease, color 0.14s ease, transform 0.1s ease;
  }

  .caption-btn:hover {
    background: var(--bg-pill-hover);
    color: var(--text-primary);
  }

  .caption-btn:active {
    transform: scale(0.95);
  }

  .caption-btn.close-btn:hover {
    background: var(--window-close-hover-bg);
    color: var(--window-close-hover-text);
  }

  .caption-btn.close-btn:active {
    background: var(--window-close-active-bg);
    color: var(--window-close-hover-text);
  }

  .caption-icon {
    width: 13px;
    height: 13px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.45;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
