<script lang="ts">
  import AppearancePopover from './AppearancePopover.svelte';
  import OpenMenu from './OpenMenu.svelte';
  import type {
    CloseBehavior,
    RawHtmlPolicy,
    ReaderPreferences,
    RecentEntry,
    ThemeMode,
    WorkspaceNode,
    WorkspaceSnapshot,
  } from '../types';

  const COLLAPSED_STORAGE_KEY = 'reed:collapsed-dirs';

  const themeLabels: Record<ThemeMode, string> = {
    system: '自动',
    light: '浅色',
    sepia: '护眼',
    dark: '深色',
  };

  interface Props {
    workspace: WorkspaceSnapshot | null;
    activeFilePath: string | null;
    recentFiles: RecentEntry[];
    samplesAvailable: boolean;
    theme: ThemeMode;
    preferences: ReaderPreferences;
    closeBehavior: CloseBehavior;
    rawHtmlPolicy: RawHtmlPolicy;
    autoCheckUpdates: boolean;
    appVersion: string;
    updateAvailableVersion: string | null;
    checkingUpdate: boolean;
    trayAvailable: boolean;
    dialogPending?: boolean;
    disabled?: boolean;
    overlay?: boolean;
    onClose?: () => void;
    onSelectFile: (path: string) => void;
    onSelectRecent: (path: string) => void;
    onOpenFile: () => void;
    onOpenFolder: () => void;
    onOpenSamples: () => void;
    onChangeTheme: (theme: ThemeMode) => void;
    onChangePreferences: (prefs: ReaderPreferences) => void;
    onChangeCloseBehavior: (behavior: CloseBehavior) => void;
    onChangeRawHtmlPolicy: (policy: RawHtmlPolicy) => void;
    onChangeAutoCheckUpdates: (enabled: boolean) => void;
    onCheckUpdates: () => void;
  }

  let {
    workspace,
    activeFilePath,
    recentFiles,
    samplesAvailable,
    theme,
    preferences,
    closeBehavior,
    rawHtmlPolicy,
    autoCheckUpdates,
    appVersion,
    updateAvailableVersion,
    checkingUpdate,
    trayAvailable,
    dialogPending = false,
    disabled = false,
    overlay = false,
    onClose,
    onSelectFile,
    onSelectRecent,
    onOpenFile,
    onOpenFolder,
    onOpenSamples,
    onChangeTheme,
    onChangePreferences,
    onChangeCloseBehavior,
    onChangeRawHtmlPolicy,
    onChangeAutoCheckUpdates,
    onCheckUpdates,
  }: Props = $props();

  function loadInitialCollapsed(): Record<string, boolean> {
    try {
      const raw = window.localStorage.getItem(COLLAPSED_STORAGE_KEY);
      if (!raw) return {};
      const parsed = JSON.parse(raw);
      return parsed && typeof parsed === 'object' ? (parsed as Record<string, boolean>) : {};
    } catch {
      return {};
    }
  }

  let collapsedDirs = $state<Record<string, boolean>>(loadInitialCollapsed());
  let recentExpanded = $state(true);
  let filterQuery = $state('');
  let lastWorkspaceRoot: string | null = null;
  let openMenuOpen = $state(false);
  let appearanceOpen = $state(false);
  let openWrap = $state<HTMLDivElement | null>(null);
  let appearanceWrap = $state<HTMLDivElement | null>(null);

  $effect(() => {
    const nextRoot = workspace?.rootPath ?? null;
    if (nextRoot !== lastWorkspaceRoot) {
      lastWorkspaceRoot = nextRoot;
      filterQuery = '';
    }
  });

  const trimmedQuery = $derived(filterQuery.trim().toLowerCase());

  const filteredTree = $derived.by(() => {
    if (!workspace) return [];
    if (!trimmedQuery) return workspace.tree;
    return filterNodes(workspace.tree, trimmedQuery);
  });

  const duplicateFileNames = $derived.by(() => {
    const counts = new Map<string, number>();
    for (const item of recentFiles) {
      const key = item.fileName.toLowerCase();
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    return counts;
  });

  $effect(() => {
    if (disabled || dialogPending) {
      openMenuOpen = false;
      appearanceOpen = false;
    }
  });

  $effect(() => {
    if (!openMenuOpen && !appearanceOpen) return;

    const handleDocPointerDown = (event: MouseEvent) => {
      const target = event.target as Node;
      if (openMenuOpen && openWrap && !openWrap.contains(target)) {
        openMenuOpen = false;
      }
      if (appearanceOpen && appearanceWrap && !appearanceWrap.contains(target)) {
        appearanceOpen = false;
      }
    };

    const handleKeyDown = (event: KeyboardEvent) => {
      if (document.querySelector('[role="dialog"][aria-modal="true"]') !== null) {
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopImmediatePropagation();
        openMenuOpen = false;
        appearanceOpen = false;
      }
    };

    window.addEventListener('mousedown', handleDocPointerDown);
    window.addEventListener('keydown', handleKeyDown, true);
    return () => {
      window.removeEventListener('mousedown', handleDocPointerDown);
      window.removeEventListener('keydown', handleKeyDown, true);
    };
  });

  function filterNodes(nodes: WorkspaceNode[], query: string): WorkspaceNode[] {
    const out: WorkspaceNode[] = [];
    for (const node of nodes) {
      if (node.isDir) {
        const children = filterNodes(node.children, query);
        if (children.length > 0) {
          out.push({ ...node, children });
        }
      } else if (node.name.toLowerCase().includes(query)) {
        out.push(node);
      }
    }
    return out;
  }

  function normalizeKey(path: string | null): string {
    return (path ?? '').replace(/\\/g, '/').toLowerCase();
  }

  function isActive(path: string): boolean {
    return normalizeKey(path) === normalizeKey(activeFilePath);
  }

  function formatRecentSubtitle(item: RecentEntry): string {
    const count = duplicateFileNames.get(item.fileName.toLowerCase()) ?? 0;
    if (count <= 1) return item.fileName;
    const parts = item.path.replace(/\\/g, '/').split('/').filter(Boolean);
    if (parts.length >= 2) {
      return `${parts[parts.length - 2]}/${item.fileName}`;
    }
    return item.fileName;
  }

  function toggleDir(path: string) {
    const next = {
      ...collapsedDirs,
      [path]: !collapsedDirs[path],
    };
    collapsedDirs = next;
    try {
      window.localStorage.setItem(COLLAPSED_STORAGE_KEY, JSON.stringify(next));
    } catch {
      // Ignore storage quota / privacy mode errors
    }
  }
</script>

{#snippet renderNodes(nodes: WorkspaceNode[], depth: number)}
  <ul class="tree-list" style={`--depth:${depth}`}>
    {#each nodes as node (node.path)}
      {#if node.isDir}
        {@const collapsed = trimmedQuery ? false : !!collapsedDirs[node.path]}
        <li>
          <button
            type="button"
            class="tree-row dir-row"
            aria-expanded={!collapsed}
            style={`padding-left: ${10 + depth * 13}px`}
            onclick={() => toggleDir(node.path)}
          >
            <svg class="row-icon chevron" class:rotated={!collapsed} viewBox="0 0 12 12" aria-hidden="true">
              <path d="M4.5 2.5L8 6l-3.5 3.5" />
            </svg>
            <span class="node-name">{node.name}</span>
          </button>
          {#if !collapsed}
            {@render renderNodes(node.children, depth + 1)}
          {/if}
        </li>
      {:else}
        <li>
          <button
            type="button"
            class="tree-row file-row"
            class:active={isActive(node.path)}
            style={`padding-left: ${22 + depth * 13}px`}
            onclick={() => onSelectFile(node.path)}
            title={node.path}
          >
            <svg class="row-icon file-icon" viewBox="0 0 14 14" aria-hidden="true">
              <path d="M3.5 2h4.4L10.5 4.6V12h-7z" />
            </svg>
            <span class="node-name">{node.name}</span>
            {#if node.format === 'plain-text'}
              <span class="format-badge">TXT</span>
            {:else if node.format === 'epub'}
              <span class="format-badge is-epub">EPUB</span>
            {:else if node.format === 'pdf'}
              <span class="format-badge is-pdf">PDF</span>
            {/if}
          </button>
        </li>
      {/if}
    {/each}
  </ul>
{/snippet}

<aside class="sidebar" class:overlay aria-label="文档与最近阅读">
  <div class="sidebar-top">
    <div class="open-wrap" bind:this={openWrap}>
      <button
        type="button"
        class="open-primary-btn"
        class:active={openMenuOpen}
        disabled={disabled || dialogPending}
        onclick={() => {
          appearanceOpen = false;
          openMenuOpen = !openMenuOpen;
        }}
        aria-expanded={openMenuOpen}
        title="打开文件、文件夹或内置示例 (Ctrl+O)"
      >
        <span class="open-primary-left">
          <svg class="open-plus-icon" viewBox="0 0 16 16" aria-hidden="true">
            <path d="M8 3.2v9.6M3.2 8h9.6" />
          </svg>
          <span>打开文档或文件夹</span>
        </span>
        <svg class="open-chevron" viewBox="0 0 12 12" aria-hidden="true">
          <path d="M3 4.5L6 7.5l3-3" />
        </svg>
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

    {#if overlay && onClose}
      <button type="button" class="close-btn" onclick={onClose} aria-label="关闭文件栏">
        <svg class="close-icon" viewBox="0 0 14 14" aria-hidden="true">
          <path d="M3.5 3.5l7 7M10.5 3.5l-7 7" />
        </svg>
      </button>
    {/if}
  </div>

  <div class="sidebar-section tree-section">
    <div class="section-header">
      <span class="section-title" title={workspace?.rootPath ?? ''}>
        {workspace ? workspace.displayName : '未打开工作区'}
      </span>
      {#if workspace}
        <span class="count">{workspace.fileCount}</span>
      {/if}
    </div>

    {#if workspace && workspace.fileCount > 1}
      <div class="filter-bar">
        <input
          type="text"
          class="filter-input"
          bind:value={filterQuery}
          placeholder="过滤文件名..."
          aria-label="过滤文件名"
        />
        {#if filterQuery}
          <button
            type="button"
            class="clear-filter-btn"
            onclick={() => (filterQuery = '')}
            aria-label="清空过滤"
          >
            <svg class="close-icon" viewBox="0 0 14 14" aria-hidden="true">
              <path d="M4 4l6 6M10 4l-6 6" />
            </svg>
          </button>
        {/if}
      </div>
    {/if}

    <div class="scroll-area">
      {#if workspace?.truncated}
        <p class="truncated-hint">
          目录层级或条目数已达上限，当前仅展示前 {workspace.fileCount} 篇文档。
        </p>
      {/if}
      {#if workspace && filteredTree.length > 0}
        {@render renderNodes(filteredTree, 0)}
      {:else if workspace && trimmedQuery}
        <p class="empty-hint">未找到匹配 “{filterQuery.trim()}” 的文档。</p>
      {:else if workspace}
        <p class="empty-hint">该文件夹下未找到 Markdown、TXT、EPUB 或 PDF 文件。</p>
      {:else}
        <p class="empty-hint">点击上方“打开文档或文件夹”开始阅读。</p>
      {/if}
    </div>
  </div>

  {#if recentFiles.length > 0}
    <div class="sidebar-section recent-section">
      <button
        type="button"
        class="section-header clickable-header"
        aria-expanded={recentExpanded}
        onclick={() => (recentExpanded = !recentExpanded)}
      >
        <span class="section-title">最近阅读</span>
        <span class="recent-meta">
          <span class="count">{recentFiles.length}</span>
          <svg
            class="row-icon chevron"
            class:rotated={recentExpanded}
            viewBox="0 0 12 12"
            aria-hidden="true"
          >
            <path d="M4.5 2.5L8 6l-3.5 3.5" />
          </svg>
        </span>
      </button>

      {#if recentExpanded}
        <ul class="recent-list">
          {#each recentFiles as item (item.path)}
            <li>
              <button
                type="button"
                class="recent-row"
                class:active={isActive(item.path)}
                onclick={() => onSelectRecent(item.path)}
                title={item.path}
              >
                <span class="recent-title">{item.title || item.fileName}</span>
                <span class="recent-file">{formatRecentSubtitle(item)}</span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  {/if}

  <div class="sidebar-footer" bind:this={appearanceWrap}>
    <button
      type="button"
      class="appearance-entry-btn"
      class:active={appearanceOpen}
      {disabled}
      onclick={() => {
        openMenuOpen = false;
        appearanceOpen = !appearanceOpen;
      }}
      aria-expanded={appearanceOpen}
      title="外观、排版与关闭行为设置"
    >
      <span class="appearance-entry-left">
        <svg class="footer-icon" viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="8" cy="8" r="2.2" />
          <path d="M8 2.2v1.3M8 12.5v1.3M2.2 8h1.3M12.5 8h1.3M3.9 3.9l.9.9M11.2 11.2l.9.9M12.1 3.9l-.9.9M4.8 11.2l-.9.9" />
        </svg>
        <span>外观与设置</span>
        {#if updateAvailableVersion}
          <span class="update-dot" title={`发现新版本 v${updateAvailableVersion}`} aria-hidden="true"></span>
        {/if}
      </span>
      <span class="theme-chip">{themeLabels[theme]}</span>
    </button>

    {#if appearanceOpen}
      <AppearancePopover
        {theme}
        {preferences}
        {closeBehavior}
        {rawHtmlPolicy}
        {autoCheckUpdates}
        {appVersion}
        {updateAvailableVersion}
        {checkingUpdate}
        {trayAvailable}
        placement="top-start"
        {disabled}
        {onChangeTheme}
        {onChangePreferences}
        {onChangeCloseBehavior}
        {onChangeRawHtmlPolicy}
        {onChangeAutoCheckUpdates}
        onCheckUpdates={() => {
          appearanceOpen = false;
          onCheckUpdates();
        }}
      />
    {/if}
  </div>
</aside>

<style>
  .sidebar {
    width: 244px;
    flex-shrink: 0;
    background: transparent;
    display: flex;
    flex-direction: column;
    min-height: 0;
    padding: 2px 0 8px;
  }

  .sidebar.overlay {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    z-index: 50;
    background: var(--bg-sidebar);
    border-right: 1px solid var(--border-subtle);
    box-shadow: 8px 0 28px rgba(0, 0, 0, 0.18);
  }

  .sidebar-top {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 10px 8px;
    flex-shrink: 0;
  }

  .open-wrap {
    position: relative;
    flex: 1;
    min-width: 0;
  }

  .open-primary-btn {
    width: 100%;
    height: 32px;
    padding: 0 10px;
    border-radius: 8px;
    border: 1px solid color-mix(in srgb, var(--border-strong) 55%, transparent);
    background: color-mix(in srgb, var(--bg-paper) 55%, var(--bg-elevated));
    color: var(--text-primary);
    font-size: 12.5px;
    font-weight: 500;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    transition: background-color 0.13s ease, border-color 0.13s ease;
  }

  .open-primary-btn:not(:disabled):hover,
  .open-primary-btn.active {
    background: var(--bg-paper);
    border-color: var(--border-strong);
  }

  .open-primary-btn:disabled {
    opacity: 0.48;
    cursor: not-allowed;
  }

  .open-primary-left {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .open-plus-icon,
  .open-chevron {
    width: 13px;
    height: 13px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.7;
    stroke-linecap: round;
    stroke-linejoin: round;
    flex-shrink: 0;
  }

  .open-chevron {
    width: 11px;
    height: 11px;
    opacity: 0.65;
  }

  .sidebar-section {
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .tree-section {
    flex: 1;
  }

  .recent-section {
    border-top: 1px solid color-mix(in srgb, var(--border-subtle) 75%, transparent);
    max-height: 34%;
    margin-top: 4px;
    padding-top: 2px;
  }

  .section-header {
    height: 32px;
    padding: 0 12px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 11.5px;
    font-weight: 600;
    letter-spacing: 0.01em;
    color: var(--text-muted);
    background: transparent;
    flex-shrink: 0;
  }

  .recent-meta {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-shrink: 0;
  }

  .close-btn {
    width: 26px;
    height: 26px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border-radius: var(--radius-sm);
    border: none;
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
    flex-shrink: 0;
  }

  .close-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .close-icon {
    width: 12px;
    height: 12px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.7;
    stroke-linecap: round;
  }

  .filter-bar {
    position: relative;
    padding: 2px 10px 8px;
    flex-shrink: 0;
  }

  .filter-input {
    width: 100%;
    height: 28px;
    padding: 0 26px 0 9px;
    border-radius: 7px;
    border: 1px solid var(--border-subtle);
    background: color-mix(in srgb, var(--bg-paper) 75%, transparent);
    color: var(--text-primary);
    font-size: 12px;
  }

  .filter-input::placeholder {
    color: var(--text-muted);
  }

  .filter-input:focus {
    outline: none;
    background: var(--bg-paper);
    border-color: color-mix(in srgb, var(--text-accent) 60%, var(--border-strong));
  }

  .clear-filter-btn {
    position: absolute;
    right: 14px;
    top: calc(50% - 3px);
    transform: translateY(-50%);
    width: 18px;
    height: 18px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
  }

  .clear-filter-btn:hover {
    color: var(--text-primary);
    background: var(--bg-hover);
  }

  .clickable-header {
    width: 100%;
    border: none;
    cursor: pointer;
    text-align: left;
    transition: background-color 0.12s ease;
  }

  .clickable-header:hover {
    background: var(--bg-hover);
  }

  .section-title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .count {
    font-size: 11px;
    font-weight: 500;
    color: var(--text-muted);
    flex-shrink: 0;
  }

  .scroll-area {
    flex: 1;
    overflow-y: auto;
    padding: 2px 0 6px;
  }

  .tree-list,
  .recent-list {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .recent-list {
    overflow-y: auto;
    padding: 2px 0 6px;
  }

  .tree-row,
  .recent-row {
    width: calc(100% - 14px);
    margin: 1px 7px;
    border: none;
    border-radius: 7px;
    background: transparent;
    text-align: left;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 10px;
    font-size: 12.5px;
    color: var(--text-secondary);
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .tree-row:hover,
  .recent-row:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .tree-row.active,
  .recent-row.active {
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 500;
  }

  .dir-row {
    color: var(--text-secondary);
    font-weight: 500;
  }

  .row-icon {
    width: 12px;
    height: 12px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
    flex-shrink: 0;
    opacity: 0.72;
  }

  .chevron {
    transition: transform 0.12s ease;
  }

  .chevron.rotated {
    transform: rotate(90deg);
  }

  .node-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .format-badge {
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.03em;
    padding: 1px 5px;
    border-radius: 4px;
    background: color-mix(in srgb, var(--bg-elevated) 75%, transparent);
    color: var(--text-muted);
    flex-shrink: 0;
  }

  .format-badge.is-epub {
    color: var(--text-accent);
    background: color-mix(in srgb, var(--text-accent) 11%, transparent);
  }

  .format-badge.is-pdf {
    color: var(--brand-dot, #c86a3b);
    background: color-mix(in srgb, var(--brand-dot, #c86a3b) 12%, transparent);
  }

  .recent-row {
    flex-direction: column;
    align-items: flex-start;
    gap: 1px;
    padding: 6px 10px;
  }

  .recent-title {
    width: 100%;
    font-size: 12.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .recent-file {
    width: 100%;
    font-size: 11px;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .empty-hint {
    margin: 14px 12px;
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--text-muted);
  }

  .truncated-hint {
    margin: 4px 10px 8px;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    font-size: 11.5px;
    line-height: 1.4;
    background: var(--bg-paper);
    color: var(--text-secondary);
    border: 1px solid var(--border-subtle);
  }

  .sidebar-footer {
    position: relative;
    margin-top: 4px;
    padding: 6px 8px 0;
    border-top: 1px solid color-mix(in srgb, var(--border-subtle) 75%, transparent);
    flex-shrink: 0;
  }

  .appearance-entry-btn {
    width: 100%;
    height: 32px;
    padding: 0 9px;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: var(--text-secondary);
    font-size: 12.5px;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .appearance-entry-btn:not(:disabled):hover,
  .appearance-entry-btn.active {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .appearance-entry-btn:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .appearance-entry-left {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  .update-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--text-accent);
    flex-shrink: 0;
  }

  .footer-icon {
    width: 14px;
    height: 14px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
    opacity: 0.8;
  }

  .theme-chip {
    font-size: 11px;
    padding: 1px 7px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--bg-elevated) 75%, transparent);
    color: var(--text-muted);
  }
</style>
