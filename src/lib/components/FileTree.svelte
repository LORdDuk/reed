<script lang="ts">
  import type { RecentEntry, WorkspaceNode, WorkspaceSnapshot } from '../types';

  const COLLAPSED_STORAGE_KEY = 'md-reader:collapsed-dirs';

  interface Props {
    workspace: WorkspaceSnapshot | null;
    activeFilePath: string | null;
    recentFiles: RecentEntry[];
    overlay?: boolean;
    onClose?: () => void;
    onSelectFile: (path: string) => void;
    onSelectRecent: (path: string) => void;
  }

  let {
    workspace,
    activeFilePath,
    recentFiles,
    overlay = false,
    onClose,
    onSelectFile,
    onSelectRecent,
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

  const trimmedQuery = $derived(filterQuery.trim().toLowerCase());

  const filteredTree = $derived.by(() => {
    if (!workspace) return [];
    if (!trimmedQuery) return workspace.tree;
    return filterNodes(workspace.tree, trimmedQuery);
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
          </button>
        </li>
      {/if}
    {/each}
  </ul>
{/snippet}

<aside class="sidebar" class:overlay aria-label="文档与最近阅读">
  <div class="sidebar-section tree-section">
    <div class="section-header">
      <span class="section-title" title={workspace?.rootPath ?? ''}>
        {workspace ? workspace.displayName : '未打开工作区'}
      </span>
      <div class="header-actions">
        {#if workspace}
          <span class="count">{workspace.fileCount}</span>
        {/if}
        {#if overlay && onClose}
          <button type="button" class="close-btn" onclick={onClose} aria-label="关闭文件栏">
            <svg class="close-icon" viewBox="0 0 14 14" aria-hidden="true">
              <path d="M3.5 3.5l7 7M10.5 3.5l-7 7" />
            </svg>
          </button>
        {/if}
      </div>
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
          目录层级或条目数已达上限，当前仅展示前 {workspace.fileCount} 篇 Markdown。
        </p>
      {/if}
      {#if workspace && filteredTree.length > 0}
        {@render renderNodes(filteredTree, 0)}
      {:else if workspace && trimmedQuery}
        <p class="empty-hint">未找到匹配 “{filterQuery.trim()}” 的文档。</p>
      {:else if workspace}
        <p class="empty-hint">该文件夹下未找到 Markdown 文件。</p>
      {:else}
        <p class="empty-hint">点击上方“打开文件”或“打开文件夹”开始阅读。</p>
      {/if}
    </div>
  </div>

  {#if recentFiles.length > 0}
    <div class="sidebar-section recent-section">
      <button
        type="button"
        class="section-header clickable-header"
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
                <span class="recent-file">{item.fileName}</span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  {/if}
</aside>

<style>
  .sidebar {
    width: 252px;
    flex-shrink: 0;
    background: var(--bg-sidebar);
    border-right: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .sidebar.overlay {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    z-index: 40;
    box-shadow: 8px 0 28px rgba(0, 0, 0, 0.16);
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
    border-top: 1px solid var(--border-subtle);
    max-height: 36%;
  }

  .section-header {
    height: 34px;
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

  .header-actions,
  .recent-meta {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-shrink: 0;
  }

  .close-btn {
    width: 22px;
    height: 22px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border-radius: var(--radius-sm);
    border: none;
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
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
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-paper);
    color: var(--text-primary);
    font-size: 12px;
  }

  .filter-input::placeholder {
    color: var(--text-muted);
  }

  .filter-input:focus {
    outline: none;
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
    padding: 2px 0 8px;
  }

  .tree-list,
  .recent-list {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .recent-list {
    overflow-y: auto;
    padding: 2px 0 8px;
  }

  .tree-row,
  .recent-row {
    width: calc(100% - 12px);
    margin: 1px 6px;
    border: none;
    border-radius: var(--radius-sm);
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
    box-shadow: inset 2px 0 0 var(--text-accent);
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
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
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
</style>
