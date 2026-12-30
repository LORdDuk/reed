<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { normalizePathKey } from '../pathKey';
  import { tick } from 'svelte';
  import { getFormatBadgeLabel } from '../formats';
  import type {
    DocumentFormat,
    FavoriteEntry,
    RecentEntry,
    WorkspaceNode,
    WorkspaceSnapshot,
  } from '../types';

  interface SwitcherItem {
    id: string;
    name: string;
    fileName?: string;
    subtitle: string;
    path: string;
    format: DocumentFormat | null;
    source: 'workspace' | 'favorite' | 'recent';
    isFavorite?: boolean;
  }

  interface Props {
    open: boolean;
    workspaces: WorkspaceSnapshot[];
    favoriteFiles?: FavoriteEntry[];
    recentFiles: RecentEntry[];
    activeFilePath: string | null;
    onSelectWorkspaceFile: (path: string) => void;
    onSelectFavorite?: (path: string) => void;
    onSelectRecent: (path: string) => void;
    onClose: () => void;
  }

  let {
    open,
    workspaces,
    favoriteFiles = [],
    recentFiles,
    activeFilePath,
    onSelectWorkspaceFile,
    onSelectFavorite,
    onSelectRecent,
    onClose,
  }: Props = $props();

  let query = $state('');
  let selectedIndex = $state(0);
  let inputEl = $state<HTMLInputElement | null>(null);
  let dialogEl = $state<HTMLDivElement | null>(null);
  let listEl = $state<HTMLUListElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;

  function flattenTree(
    nodes: WorkspaceNode[],
    rootLabel: string,
    prefix = '',
  ): SwitcherItem[] {
    const out: SwitcherItem[] = [];
    for (const node of nodes) {
      if (node.isDir) {
        const nextPrefix = prefix ? `${prefix}/${node.name}` : node.name;
        out.push(...flattenTree(node.children, rootLabel, nextPrefix));
      } else {
        out.push({
          id: `ws:${node.path}`,
          name: node.name,
          subtitle: prefix || rootLabel,
          path: node.path,
          format: node.format ?? null,
          source: 'workspace',
        });
      }
    }
    return out;
  }

  function scoreMatch(item: SwitcherItem, needle: string): number {
    if (!needle) return 1;
    const nameLower = item.name.toLowerCase();
    const subLower = item.subtitle.toLowerCase();
    if (nameLower === needle) return 1000;
    if (nameLower.startsWith(needle)) return 800;
    const nameIdx = nameLower.indexOf(needle);
    if (nameIdx !== -1) return 600 - nameIdx;
    const subIdx = subLower.indexOf(needle);
    if (subIdx !== -1) return 350 - subIdx;

    // Ordered character subsequence match on filename.
    let qi = 0;
    let score = 100;
    for (let i = 0; i < nameLower.length && qi < needle.length; i += 1) {
      if (nameLower[i] === needle[qi]) {
        qi += 1;
        score += 4;
      }
    }
    return qi === needle.length ? score : 0;
  }

  const allItems = $derived.by(() => {
    const favSet = new Set(favoriteFiles.map((f) => normalizePathKey(f.path)));
    const showRootPrefix = workspaces.length > 1;
    const favItems: SwitcherItem[] = [];
    const wsItems: SwitcherItem[] = [];
    const seen = new Set<string>();

    for (const fav of favoriteFiles) {
      const key = normalizePathKey(fav.path);
      if (seen.has(key)) continue;
      seen.add(key);
      favItems.push({
        id: `fav:${fav.path}`,
        name: fav.title || fav.fileName,
        fileName: fav.fileName,
        subtitle: `★ 收藏 · ${fav.fileName}`,
        path: fav.path,
        format: null,
        source: 'favorite',
        isFavorite: true,
      });
    }

    for (const ws of workspaces) {
      const rootLabel = ws.kind === 'single-file' ? '单文件' : ws.displayName;
      const prefix = showRootPrefix && ws.kind === 'folder' ? ws.displayName : '';
      for (const item of flattenTree(ws.tree, rootLabel, prefix)) {
        const key = normalizePathKey(item.path);
        if (seen.has(key)) {
          const existingFav = favItems.find((fi) => normalizePathKey(fi.path) === key);
          if (existingFav && !existingFav.format) {
            existingFav.format = item.format;
          }
          continue;
        }
        seen.add(key);
        wsItems.push({
          ...item,
          fileName: item.name,
          isFavorite: favSet.has(key),
        });
      }
    }
    const recentItems: SwitcherItem[] = [];
    for (const rec of recentFiles) {
      const key = normalizePathKey(rec.path);
      if (seen.has(key)) continue;
      seen.add(key);
      recentItems.push({
        id: `rec:${rec.path}`,
        name: rec.title || rec.fileName,
        fileName: rec.fileName,
        subtitle: `最近阅读 · ${rec.fileName}`,
        path: rec.path,
        format: null,
        source: 'recent',
      });
    }
    return [...favItems, ...wsItems, ...recentItems];
  });

  const filteredItems = $derived.by(() => {
    const needle = query.trim().toLowerCase();
    const scored = allItems
      .map((item) => ({ item, score: scoreMatch(item, needle) }))
      .filter((entry) => entry.score > 0);
    if (needle) {
      scored.sort((a, b) => b.score - a.score || a.item.name.localeCompare(b.item.name));
    }
    return scored.slice(0, 60).map((entry) => entry.item);
  });

  $effect(() => {
    if (selectedIndex >= filteredItems.length) {
      selectedIndex = Math.max(0, filteredItems.length - 1);
    }
  });

  $effect(() => {
    if (!open) return;
    query = '';
    selectedIndex = 0;
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    void tick().then(() => {
      if (!open) return;
      inputEl?.focus();
    });

    const handleCaptureKeyDown = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (event.isComposing || event.keyCode === 229) return;
      if (
        document.querySelector(
          '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"], [data-modal-layer="rename-dialog"], [data-modal-layer="export-pdf-dialog"], [data-modal-layer="app-settings-modal"], [data-modal-layer="workspace-search"], [data-modal-layer="shortcuts-dialog"]',
        ) !== null
      ) {
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopImmediatePropagation();
        onClose();
        return;
      }
      if (event.key === 'ArrowDown') {
        event.preventDefault();
        if (filteredItems.length > 0) {
          selectedIndex = (selectedIndex + 1) % filteredItems.length;
          scrollActiveIntoView();
        }
        return;
      }
      if (event.key === 'ArrowUp') {
        event.preventDefault();
        if (filteredItems.length > 0) {
          selectedIndex = (selectedIndex - 1 + filteredItems.length) % filteredItems.length;
          scrollActiveIntoView();
        }
        return;
      }
      if (event.key === 'Enter') {
        event.preventDefault();
        const chosen = filteredItems[selectedIndex];
        if (chosen) {
          chooseItem(chosen);
        }
        return;
      }
      if (event.key === 'Tab' && dialogEl) {
        const focusables = Array.from(
          dialogEl.querySelectorAll<HTMLElement>(
            'input:not(:disabled), button:not(:disabled), [tabindex]:not([tabindex="-1"])',
          ),
        );
        if (focusables.length === 0) {
          event.preventDefault();
          return;
        }
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        if (event.shiftKey) {
          if (document.activeElement === first || !dialogEl.contains(document.activeElement)) {
            event.preventDefault();
            last.focus();
          }
        } else if (document.activeElement === last || !dialogEl.contains(document.activeElement)) {
          event.preventDefault();
          first.focus();
        }
      }
    };

    window.addEventListener('keydown', handleCaptureKeyDown, true);
    return () => {
      window.removeEventListener('keydown', handleCaptureKeyDown, true);
      if (previouslyFocused && previouslyFocused.isConnected) {
        previouslyFocused.focus();
      }
      previouslyFocused = null;
    };
  });

  function scrollActiveIntoView() {
    void tick().then(() => {
      const el = listEl?.querySelector<HTMLElement>(`[data-idx="${selectedIndex}"]`);
      el?.scrollIntoView({ block: 'nearest' });
    });
  }

  function chooseItem(item: SwitcherItem) {
    onClose();
    if (item.source === 'workspace') {
      onSelectWorkspaceFile(item.path);
    } else if (item.source === 'favorite' && onSelectFavorite) {
      onSelectFavorite(item.path);
    } else {
      onSelectRecent(item.path);
    }
  }

  function formatBadge(format: DocumentFormat | null, fileName?: string): string | null {
    return getFormatBadgeLabel(format, fileName);
  }
</script>

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="switcher-backdrop" onclick={onClose}>
    <div
      class="switcher-card"
      bind:this={dialogEl}
      data-modal-layer="quick-switcher"
      role="dialog"
      tabindex="-1"
      aria-modal="true"
      aria-label="快速切换文档"
      onclick={(event) => event.stopPropagation()}
    >
      <div class="switcher-input-row">
        <svg class="switcher-icon" viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="7" cy="7" r="4.5" />
          <path d="M10.5 10.5L13.8 13.8" />
        </svg>
        <input
          bind:this={inputEl}
          type="text"
          class="switcher-input"
          bind:value={query}
          placeholder="输入文件名或路径快速跳转..."
          aria-label="搜索文档"
          spellcheck="false"
        />
        <span class="esc-hint">Esc</span>
      </div>

      {#if filteredItems.length === 0}
        <div class="switcher-empty">没有找到匹配的文档</div>
      {:else}
        <ul class="switcher-list" bind:this={listEl} role="listbox">
          {#each filteredItems as item, idx (item.id)}
            <li role="option" aria-selected={idx === selectedIndex}>
              <button
                type="button"
                class="switcher-row"
                class:selected={idx === selectedIndex}
                class:current={activeFilePath !== null &&
                  normalizePathKey(item.path) === normalizePathKey(activeFilePath)}
                data-idx={idx}
                onmouseenter={() => (selectedIndex = idx)}
                onfocus={() => (selectedIndex = idx)}
                onclick={() => chooseItem(item)}
              >
                <div class="row-main">
                  <span class="row-name">{item.name}</span>
                  {#if item.subtitle}
                    <span class="row-sub">{item.subtitle}</span>
                  {/if}
                </div>
                {#if formatBadge(item.format, item.fileName ?? item.name)}
                  <span class="row-badge">{formatBadge(item.format, item.fileName ?? item.name)}</span>
                {:else if item.source === 'favorite'}
                  <span class="row-badge recent">收藏</span>
                {:else if item.source === 'recent'}
                  <span class="row-badge recent">最近</span>
                {/if}
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  </div>
{/if}

<style>
  .switcher-backdrop {
    position: fixed;
    inset: 0;
    z-index: 190;
    background: rgba(15, 23, 42, 0.36);
    backdrop-filter: blur(3px);
    display: flex;
    align-items: flex-start;
    justify-content: center;
    padding: 82px 20px 20px;
  }

  .switcher-card {
    width: min(520px, 100%);
    max-height: min(460px, 72vh);
    display: flex;
    flex-direction: column;
    border-radius: 12px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: 0 22px 54px rgba(0, 0, 0, 0.28);
    overflow: hidden;
    outline: none;
  }

  .switcher-input-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 11px 14px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .switcher-icon {
    width: 15px;
    height: 15px;
    fill: none;
    stroke: var(--text-muted);
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
    flex-shrink: 0;
  }

  .switcher-input {
    flex: 1;
    min-width: 0;
    border: none;
    background: transparent;
    color: var(--text-primary);
    font-size: calc(13.5px * var(--ui-font-scale, 1));
    outline: none;
  }

  .esc-hint {
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    padding: 1px 6px;
    border-radius: 4px;
    border: 1px solid var(--border-subtle);
    color: var(--text-muted);
  }

  .switcher-empty {
    padding: 28px 16px;
    text-align: center;
    font-size: calc(13px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .switcher-list {
    margin: 0;
    padding: 6px;
    list-style: none;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .switcher-row {
    width: 100%;
    padding: 8px 10px;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: var(--text-primary);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    cursor: pointer;
    text-align: left;
  }

  .switcher-row.selected {
    background: var(--bg-active);
  }

  .switcher-row.current .row-name {
    color: var(--text-accent);
  }

  .row-main {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .row-name {
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .row-sub {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .row-badge {
    font-size: calc(10px * var(--ui-font-scale, 1));
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--bg-sidebar);
    border: 1px solid var(--border-subtle);
    color: var(--text-secondary);
    flex-shrink: 0;
  }

  .row-badge.recent {
    color: var(--text-muted);
  }
</style>
