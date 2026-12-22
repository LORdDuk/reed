<script lang="ts">
  import AppearancePopover from './AppearancePopover.svelte';
  import OpenMenu from './OpenMenu.svelte';
  import { getFormatBadge } from '../formats';
  import type {
    AnnotationStorageMode,
    CloseBehavior,
    DocumentFormat,
    FavoriteEntry,
    RawHtmlPolicy,
    ReaderPreferences,
    RecentEntry,
    ThemeMode,
    TreeSortMode,
    WorkspaceNode,
    WorkspaceSnapshot,
  } from '../types';

  export type SidebarContextTarget =
    | { kind: 'workspace-folder'; workspace: WorkspaceSnapshot; collapsed: boolean }
    | { kind: 'workspace-file'; workspace: WorkspaceSnapshot; name: string; format?: DocumentFormat }
    | { kind: 'sub-dir'; node: WorkspaceNode; collapsed: boolean }
    | { kind: 'folder-file'; node: WorkspaceNode; workspace: WorkspaceSnapshot }
    | { kind: 'favorite'; entry: FavoriteEntry }
    | { kind: 'recent'; entry: RecentEntry }
    | { kind: 'empty' };

  const COLLAPSED_STORAGE_KEY = 'reed:collapsed-dirs';
  const SORT_STORAGE_KEY = 'reed:tree-sort';

  const SORT_CYCLE: TreeSortMode[] = ['name-asc', 'name-desc', 'mtime-desc', 'mtime-asc'];
  const SORT_LABELS: Record<TreeSortMode, string> = {
    'name-asc': '名称 A–Z',
    'name-desc': '名称 Z–A',
    'mtime-desc': '最近修改',
    'mtime-asc': '最早修改',
  };

  const themeLabels: Record<ThemeMode, string> = {
    system: '自动',
    light: '浅色',
    sepia: '护眼',
    dark: '深色',
  };

  interface Props {
    workspaces: WorkspaceSnapshot[];
    activeWorkspaceRoot: string | null;
    activeFilePath: string | null;
    favoriteFiles: FavoriteEntry[];
    recentFiles: RecentEntry[];
    width?: number;
    samplesAvailable: boolean;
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
    dialogPending?: boolean;
    disabled?: boolean;
    overlay?: boolean;
    mobileMode?: boolean;
    onClose?: () => void;
    onSelectFile: (path: string) => void;
    onSelectFavorite: (path: string) => void;
    onSelectRecent: (path: string) => void;
    onCloseWorkspaceRoot: (rootPath: string) => void;
    onNodeContextMenu: (event: MouseEvent, target: SidebarContextTarget) => void;
    onOpenFile: () => void;
    onOpenFolder: () => void;
    onOpenSamples: () => void;
    onChangeTheme: (theme: ThemeMode) => void;
    onChangePreferences: (prefs: ReaderPreferences) => void;
    onChangeCloseBehavior: (behavior: CloseBehavior) => void;
    onChangeRawHtmlPolicy: (policy: RawHtmlPolicy) => void;
    onChangeAnnotationStorage?: (mode: AnnotationStorageMode) => void;
    onExportBackup?: () => void;
    onImportBackup?: () => void;
    onChangeAutoCheckUpdates: (enabled: boolean) => void;
    onCheckUpdates: () => void;
    onOpenShortcuts: () => void;
  }

  let {
    workspaces,
    activeWorkspaceRoot,
    activeFilePath,
    favoriteFiles,
    recentFiles,
    width,
    samplesAvailable,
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
    dialogPending = false,
    disabled = false,
    overlay = false,
    mobileMode = false,
    onClose,
    onSelectFile,
    onSelectFavorite,
    onSelectRecent,
    onCloseWorkspaceRoot,
    onNodeContextMenu,
    onOpenFile,
    onOpenFolder,
    onOpenSamples,
    onChangeTheme,
    onChangePreferences,
    onChangeCloseBehavior,
    onChangeRawHtmlPolicy,
    onChangeAnnotationStorage,
    onExportBackup,
    onImportBackup,
    onChangeAutoCheckUpdates,
    onCheckUpdates,
    onOpenShortcuts,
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

  function loadInitialSortMode(): TreeSortMode {
    try {
      const raw = window.localStorage.getItem(SORT_STORAGE_KEY);
      if (raw && SORT_CYCLE.includes(raw as TreeSortMode)) {
        return raw as TreeSortMode;
      }
    } catch {
      // Ignore storage access errors
    }
    return 'name-asc';
  }

  let collapsedDirs = $state<Record<string, boolean>>(loadInitialCollapsed());
  let sortMode = $state<TreeSortMode>(loadInitialSortMode());
  let favoritesExpanded = $state(true);
  let recentExpanded = $state(true);
  let filterQuery = $state('');
  let openMenuOpen = $state(false);
  let appearanceOpen = $state(false);
  let openWrap = $state<HTMLDivElement | null>(null);
  let appearanceWrap = $state<HTMLDivElement | null>(null);

  const trimmedQuery = $derived(filterQuery.trim().toLowerCase());

  $effect(() => {
    if (workspaces.length === 0 && filterQuery) {
      filterQuery = '';
    }
  });

  const totalFileCount = $derived(
    workspaces.reduce((sum, ws) => sum + (ws.kind === 'single-file' ? 1 : ws.fileCount), 0),
  );

  const favoriteKeySet = $derived(
    new Set(favoriteFiles.map((item) => normalizeKey(item.path))),
  );

  function sortNodes(nodes: WorkspaceNode[], mode: TreeSortMode): WorkspaceNode[] {
    const sorted = [...nodes].map((node) =>
      node.isDir ? { ...node, children: sortNodes(node.children, mode) } : node,
    );
    sorted.sort((a, b) => {
      if (a.isDir !== b.isDir) return a.isDir ? -1 : 1;
      if (mode === 'mtime-desc' || mode === 'mtime-asc') {
        const ta = a.modifiedAt ?? 0;
        const tb = b.modifiedAt ?? 0;
        if (ta !== tb) {
          return mode === 'mtime-desc' ? tb - ta : ta - tb;
        }
      }
      const nameCmp = a.name.toLowerCase().localeCompare(b.name.toLowerCase());
      if (nameCmp !== 0) {
        return mode === 'name-desc' ? -nameCmp : nameCmp;
      }
      return a.name.localeCompare(b.name);
    });
    return sorted;
  }

  function cycleSortMode() {
    const idx = SORT_CYCLE.indexOf(sortMode);
    const next = SORT_CYCLE[(idx + 1) % SORT_CYCLE.length];
    sortMode = next;
    try {
      window.localStorage.setItem(SORT_STORAGE_KEY, next);
    } catch {
      // Ignore storage errors
    }
  }

  function sortWorkspaceItems(
    items: { workspace: WorkspaceSnapshot; nodes: WorkspaceNode[] }[],
    mode: TreeSortMode,
  ) {
    const folders = items.filter((it) => it.workspace.kind === 'folder');
    const singles = items.filter((it) => it.workspace.kind === 'single-file');
    singles.sort((a, b) => {
      if (mode === 'mtime-desc' || mode === 'mtime-asc') {
        const ma = a.workspace.tree[0]?.modifiedAt ?? 0;
        const mb = b.workspace.tree[0]?.modifiedAt ?? 0;
        if (ma !== mb) {
          return mode === 'mtime-desc' ? mb - ma : ma - mb;
        }
      }
      const cmp = a.workspace.displayName.localeCompare(b.workspace.displayName, 'zh-CN', {
        numeric: true,
        sensitivity: 'base',
      });
      return mode === 'name-desc' ? -cmp : cmp;
    });
    return [...folders, ...singles];
  }

  const filteredWorkspaces = $derived.by(() => {
    if (!trimmedQuery) {
      return sortWorkspaceItems(
        workspaces.map((ws) => ({
          workspace: ws,
          nodes: ws.kind === 'folder' ? sortNodes(ws.tree, sortMode) : ws.tree,
        })),
        sortMode,
      );
    }
    const out: { workspace: WorkspaceSnapshot; nodes: WorkspaceNode[] }[] = [];
    for (const ws of workspaces) {
      if (ws.kind === 'single-file') {
        const match =
          ws.displayName.toLowerCase().includes(trimmedQuery) ||
          ws.rootPath.toLowerCase().includes(trimmedQuery);
        if (match) {
          out.push({ workspace: ws, nodes: ws.tree });
        }
      } else {
        const nodes = sortNodes(filterNodes(ws.tree, trimmedQuery), sortMode);
        if (nodes.length > 0) {
          out.push({ workspace: ws, nodes });
        }
      }
    }
    return sortWorkspaceItems(out, sortMode);
  });

  const duplicateFavoriteFileNames = $derived.by(() => {
    const counts = new Map<string, number>();
    for (const item of favoriteFiles) {
      const key = item.fileName.toLowerCase();
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    return counts;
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
        if (event.target instanceof Element && event.target.closest('[data-escape-local]')) {
          return;
        }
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

  function isActiveRoot(path: string): boolean {
    return activeWorkspaceRoot !== null && normalizeKey(path) === normalizeKey(activeWorkspaceRoot);
  }

  function formatFavoriteSubtitle(item: FavoriteEntry): string {
    const count = duplicateFavoriteFileNames.get(item.fileName.toLowerCase()) ?? 0;
    if (count <= 1) return item.fileName;
    const parts = item.path.replace(/\\/g, '/').split('/').filter(Boolean);
    if (parts.length >= 2) {
      return `${parts[parts.length - 2]}/${item.fileName}`;
    }
    return item.fileName;
  }

  function isFavorited(path: string): boolean {
    return favoriteKeySet.has(normalizeKey(path));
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

  export function toggleDir(path: string) {
    if (trimmedQuery) return;
    const next: Record<string, boolean> = { ...collapsedDirs };
    if (next[path]) {
      delete next[path];
    } else {
      next[path] = true;
    }
    collapsedDirs = next;
    try {
      window.localStorage.setItem(COLLAPSED_STORAGE_KEY, JSON.stringify(next));
    } catch {
      // Ignore storage quota / privacy mode errors
    }
  }

  function handleEmptyContextMenu(event: MouseEvent) {
    const target = event.target as HTMLElement | null;
    if (target?.closest('.tree-row, .ws-root-wrap, .recent-row')) {
      return;
    }
    event.preventDefault();
    onNodeContextMenu(event, { kind: 'empty' });
  }
</script>

{#snippet renderNodes(nodes: WorkspaceNode[], depth: number, ws: WorkspaceSnapshot)}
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
            oncontextmenu={(event) => {
              event.preventDefault();
              event.stopPropagation();
              onNodeContextMenu(event, { kind: 'sub-dir', node, collapsed });
            }}
          >
            <svg class="row-icon chevron" class:rotated={!collapsed} viewBox="0 0 12 12" aria-hidden="true">
              <path d="M4.5 2.5L8 6l-3.5 3.5" />
            </svg>
            <span class="node-name">{node.name}</span>
          </button>
          {#if !collapsed}
            {@render renderNodes(node.children, depth + 1, ws)}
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
            oncontextmenu={(event) => {
              event.preventDefault();
              event.stopPropagation();
              onNodeContextMenu(event, { kind: 'folder-file', node, workspace: ws });
            }}
            title={node.path}
          >
            <svg class="row-icon file-icon" viewBox="0 0 14 14" aria-hidden="true">
              <path d="M3.5 2h4.4L10.5 4.6V12h-7z" />
            </svg>
            <span class="node-name">{node.name}</span>
            {#if isFavorited(node.path)}
              <span class="fav-dot" title="已收藏" aria-label="已收藏">★</span>
            {/if}
            {#if getFormatBadge(node.format, node.name)}
              {@const badge = getFormatBadge(node.format, node.name)!}
              <span class="format-badge {badge.tone}">{badge.label}</span>
            {/if}
          </button>
        </li>
      {/if}
    {/each}
  </ul>
{/snippet}

<aside
  class="sidebar"
  class:overlay
  class:mobile-embedded={mobileMode}
  style={!overlay && width ? `width: ${width}px;` : undefined}
  aria-label="文档与最近阅读"
>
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
        title={mobileMode ? '导入文档或内置示例' : '打开文件、文件夹或内置示例 (Ctrl+O)'}
      >
        <span class="open-primary-left">
          <svg class="open-plus-icon" viewBox="0 0 16 16" aria-hidden="true">
            <path d="M8 3.2v9.6M3.2 8h9.6" />
          </svg>
          <span>{mobileMode ? '导入文档' : '打开文档或文件夹'}</span>
        </span>
        <svg class="open-chevron" viewBox="0 0 12 12" aria-hidden="true">
          <path d="M3 4.5L6 7.5l3-3" />
        </svg>
      </button>

      {#if openMenuOpen}
        <OpenMenu
          {samplesAvailable}
          {mobileMode}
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
      <span class="section-title">
        {workspaces.length > 0 ? '已打开' : '未打开工作区'}
      </span>
      <span class="header-meta">
        {#if workspaces.length > 0}
          <button
            type="button"
            class="sort-btn"
            onclick={cycleSortMode}
            title={`当前排序：${SORT_LABELS[sortMode]}（点击切换）`}
            aria-label={`切换文件排序，当前为 ${SORT_LABELS[sortMode]}`}
          >
            {sortMode === 'name-asc'
              ? 'A-Z'
              : sortMode === 'name-desc'
                ? 'Z-A'
                : sortMode === 'mtime-desc'
                  ? '新→旧'
                  : '旧→新'}
          </button>
        {/if}
        {#if totalFileCount > 0}
          <span class="count">{totalFileCount}</span>
        {/if}
      </span>
    </div>

    {#if totalFileCount > 1 || workspaces.length > 1 || filterQuery.length > 0}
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

    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="scroll-area" oncontextmenu={handleEmptyContextMenu}>
      {#if workspaces.length === 0}
        <p class="empty-hint">点击上方“打开文档或文件夹”开始阅读。</p>
      {:else if filteredWorkspaces.length === 0 && trimmedQuery}
        <p class="empty-hint">未找到匹配 “{filterQuery.trim()}” 的文档。</p>
      {:else}
        {#each filteredWorkspaces as item (item.workspace.rootPath)}
          {@const ws = item.workspace}
          {#if ws.kind === 'folder'}
            {@const collapsed = trimmedQuery ? false : !!collapsedDirs[ws.rootPath]}
            <div class="ws-group">
              <div class="ws-root-wrap" class:is-active-root={isActiveRoot(ws.rootPath)}>
                <button
                  type="button"
                  class="tree-row ws-root-row"
                  aria-expanded={!collapsed}
                  title={ws.rootPath}
                  onclick={() => toggleDir(ws.rootPath)}
                  oncontextmenu={(event) => {
                    event.preventDefault();
                    event.stopPropagation();
                    onNodeContextMenu(event, { kind: 'workspace-folder', workspace: ws, collapsed });
                  }}
                >
                  <svg class="row-icon chevron" class:rotated={!collapsed} viewBox="0 0 12 12" aria-hidden="true">
                    <path d="M4.5 2.5L8 6l-3.5 3.5" />
                  </svg>
                  <svg class="row-icon folder-icon" viewBox="0 0 14 14" aria-hidden="true">
                    <path d="M2 4a1 1 0 0 1 1-1h2.4l1.1 1.4H11a1 1 0 0 1 1 1V10.5a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1z" />
                  </svg>
                  <span class="node-name root-name">{ws.displayName}</span>
                  <span class="root-count">{ws.fileCount}</span>
                </button>
                <button
                  type="button"
                  class="root-remove-btn"
                  title="从侧栏移除（不删除文件）"
                  aria-label={`从侧栏移除 ${ws.displayName}`}
                  onclick={(event) => {
                    event.stopPropagation();
                    onCloseWorkspaceRoot(ws.rootPath);
                  }}
                >
                  ×
                </button>
              </div>
              {#if !collapsed}
                {#if ws.truncated}
                  <p class="truncated-hint">
                    目录层级或条目数已达上限，当前仅展示前 {ws.fileCount} 篇文档。
                  </p>
                {/if}
                {#if item.nodes.length > 0}
                  {@render renderNodes(item.nodes, 1, ws)}
                {:else}
                  <p class="empty-hint small">该文件夹下未找到支持的文档。</p>
                {/if}
              {/if}
            </div>
          {:else}
            {@const node = ws.tree[0]}
            <div class="ws-root-wrap">
              <button
                type="button"
                class="tree-row file-row ws-standalone-row"
                class:active={isActive(ws.rootPath)}
                title={ws.rootPath}
                onclick={() => onSelectFile(ws.rootPath)}
                oncontextmenu={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
                  onNodeContextMenu(event, {
                    kind: 'workspace-file',
                    workspace: ws,
                    name: node?.name ?? ws.displayName,
                    format: node?.format,
                  });
                }}
              >
                <svg class="row-icon file-icon" viewBox="0 0 14 14" aria-hidden="true">
                  <path d="M3.5 2h4.4L10.5 4.6V12h-7z" />
                </svg>
                <span class="node-name">{node?.name ?? ws.displayName}</span>
                {#if isFavorited(ws.rootPath)}
                  <span class="fav-dot" title="已收藏" aria-label="已收藏">★</span>
                {/if}
                {#if getFormatBadge(node?.format, node?.name ?? ws.displayName)}
                  {@const badge = getFormatBadge(node?.format, node?.name ?? ws.displayName)!}
                  <span class="format-badge {badge.tone}">{badge.label}</span>
                {/if}
              </button>
              <button
                type="button"
                class="root-remove-btn"
                title="从侧栏移除（不删除文件）"
                aria-label={`从侧栏移除 ${ws.displayName}`}
                onclick={(event) => {
                  event.stopPropagation();
                  onCloseWorkspaceRoot(ws.rootPath);
                }}
              >
                ×
              </button>
            </div>
          {/if}
        {/each}
      {/if}
    </div>
  </div>

  {#if favoriteFiles.length > 0}
    <div class="sidebar-section favorites-section">
      <button
        type="button"
        class="section-header clickable-header"
        aria-expanded={favoritesExpanded}
        onclick={() => (favoritesExpanded = !favoritesExpanded)}
      >
        <span class="section-title">收藏</span>
        <span class="recent-meta">
          <span class="count">{favoriteFiles.length}</span>
          <svg
            class="row-icon chevron"
            class:rotated={favoritesExpanded}
            viewBox="0 0 12 12"
            aria-hidden="true"
          >
            <path d="M4.5 2.5L8 6l-3.5 3.5" />
          </svg>
        </span>
      </button>

      {#if favoritesExpanded}
        <ul class="recent-list">
          {#each favoriteFiles as item (item.path)}
            <li>
              <button
                type="button"
                class="recent-row"
                class:active={isActive(item.path)}
                onclick={() => onSelectFavorite(item.path)}
                oncontextmenu={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
                  onNodeContextMenu(event, { kind: 'favorite', entry: item });
                }}
                title={item.path}
              >
                <span class="recent-title fav-title">
                  <span class="fav-star" aria-hidden="true">★</span>
                  <span class="fav-title-text">{item.title || item.fileName}</span>
                </span>
                <span class="recent-file">{formatFavoriteSubtitle(item)}</span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  {/if}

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
                oncontextmenu={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
                  onNodeContextMenu(event, { kind: 'recent', entry: item });
                }}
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

  {#if !mobileMode}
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
          {annotationStorage}
          {backupBusy}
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
  {/if}
</aside>

<style>
  .sidebar {
    width: 244px;
    flex-shrink: 0;
    background: var(--surface-sidebar-bg, var(--bg-sidebar));
    border: 1px solid var(--border-panel);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow-panel);
    margin: 0 0 8px 8px;
    display: flex;
    flex-direction: column;
    min-height: 0;
    padding: 8px 0 0;
    overflow: hidden;
  }

  .sidebar.overlay {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    margin: 0;
    border-radius: 0 var(--radius-panel) var(--radius-panel) 0;
    border-left: none;
    z-index: 50;
    background: var(--bg-sidebar);
    border-right: 1px solid var(--border-panel);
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

  .recent-section,
  .favorites-section {
    border-top: 1px solid var(--border-subtle);
    max-height: 27%;
    margin-top: 0;
    padding-top: 0;
  }

  .header-meta {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex-shrink: 0;
  }

  .sort-btn {
    height: 19px;
    padding: 0 5px;
    border: 1px solid transparent;
    border-radius: 4px;
    background: transparent;
    color: var(--text-muted);
    font-size: 10.5px;
    font-weight: 500;
    cursor: pointer;
    transition: background-color 0.12s ease, color 0.12s ease, border-color 0.12s ease;
  }

  .sort-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
    border-color: var(--border-subtle);
  }

  .fav-dot {
    font-size: 10px;
    color: var(--brand-dot, #c86a3b);
    flex-shrink: 0;
    line-height: 1;
  }

  .fav-title {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .fav-star {
    font-size: 10.5px;
    color: var(--brand-dot, #c86a3b);
    flex-shrink: 0;
    line-height: 1;
  }

  .fav-title-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .section-header {
    height: 30px;
    padding: 0 11px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 11.5px;
    font-weight: 600;
    letter-spacing: 0.015em;
    color: var(--text-secondary);
    background: var(--surface-section-bar, var(--bg-section-bar));
    border-bottom: 1px solid color-mix(in srgb, var(--border-subtle) 75%, transparent);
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
    padding: 8px 10px 6px;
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

  .ws-group {
    margin-bottom: 3px;
  }

  .ws-root-wrap {
    position: relative;
    display: flex;
    align-items: center;
  }

  .ws-root-row,
  .ws-standalone-row {
    padding-right: 26px;
  }

  .ws-root-row {
    padding-left: 9px;
    color: var(--text-primary);
    font-weight: 600;
    font-size: 12.2px;
  }

  .ws-standalone-row {
    padding-left: 11px;
  }

  .ws-root-wrap.is-active-root .folder-icon {
    color: var(--text-accent);
    opacity: 0.95;
  }

  .root-name {
    font-weight: 600;
  }

  .root-count {
    font-size: 10.5px;
    font-weight: 500;
    color: var(--text-muted);
    flex-shrink: 0;
  }

  .root-remove-btn {
    position: absolute;
    right: 11px;
    top: 50%;
    transform: translateY(-50%);
    width: 18px;
    height: 18px;
    padding: 0;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text-muted);
    font-size: 13px;
    line-height: 1;
    cursor: pointer;
    opacity: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition: opacity 0.12s ease, background-color 0.12s ease, color 0.12s ease;
  }

  .sidebar.mobile-embedded .root-remove-btn,
  .ws-root-wrap:hover .root-remove-btn,
  .ws-root-wrap:focus-within .root-remove-btn {
    opacity: 1;
  }

  .root-remove-btn:hover {
    background: color-mix(in srgb, var(--bg-paper) 70%, var(--bg-hover));
    color: var(--text-primary);
  }

  .tree-list,
  .recent-list {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .recent-list {
    overflow-y: auto;
    padding: 4px 0 10px;
    -webkit-mask-image: linear-gradient(to bottom, #000 calc(100% - 14px), transparent 100%);
    mask-image: linear-gradient(to bottom, #000 calc(100% - 14px), transparent 100%);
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
    box-shadow: inset 2.5px 0 0 var(--text-accent);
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

  .format-badge.is-md {
    color: var(--badge-md, #2e6f5e);
    background: color-mix(in srgb, var(--badge-md, #2e6f5e) 12%, transparent);
  }

  .format-badge.is-epub {
    color: var(--text-accent);
    background: color-mix(in srgb, var(--text-accent) 11%, transparent);
  }

  .format-badge.is-pdf {
    color: var(--brand-dot, #c86a3b);
    background: color-mix(in srgb, var(--brand-dot, #c86a3b) 12%, transparent);
  }

  .format-badge.is-html {
    color: var(--badge-html, #b45309);
    background: color-mix(in srgb, var(--badge-html, #b45309) 13%, transparent);
  }

  .format-badge.is-docx {
    color: var(--badge-docx, #2b5ca8);
    background: color-mix(in srgb, var(--badge-docx, #2b5ca8) 12%, transparent);
  }

  .format-badge.is-tabular {
    color: var(--badge-tabular, #1d6f63);
    background: color-mix(in srgb, var(--badge-tabular, #1d6f63) 12%, transparent);
  }

  .format-badge.is-log {
    color: var(--text-secondary);
    background: color-mix(in srgb, var(--text-muted) 16%, transparent);
  }

  .format-badge.is-mobi {
    color: var(--badge-mobi, #8c5a2b);
    background: color-mix(in srgb, var(--badge-mobi, #8c5a2b) 13%, transparent);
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

  .empty-hint.small {
    margin: 4px 12px 8px 26px;
    font-size: 11.5px;
  }

  .truncated-hint {
    margin: 4px 10px 6px 22px;
    padding: 5px 8px;
    border-radius: var(--radius-sm);
    font-size: 11px;
    line-height: 1.4;
    background: var(--bg-paper);
    color: var(--text-secondary);
    border: 1px solid var(--border-subtle);
  }

  .sidebar-footer {
    position: relative;
    margin-top: 0;
    padding: 6px 8px 7px;
    border-top: 1px solid var(--border-subtle);
    background: var(--surface-section-bar, var(--bg-section-bar));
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
