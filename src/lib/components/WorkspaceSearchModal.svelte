<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { normalizePathKey } from '../pathKey';
  import { tick, untrack } from 'svelte';
  import { searchStopped, startWorkspaceSearch } from '../searchTask';
  import SearchDetails from './SearchDetails.svelte';
  import { searchLimitNotes } from '../searchSummary';
  import { getFormatBadgeLabel } from '../formats';
  import type {
    DocumentFormat,
    SearchHit,
    WorkspaceSearchResponse,
    WorkspaceSnapshot,
  } from '../types';

  interface Props {
    open: boolean;
    workspaces: WorkspaceSnapshot[];
    initialQuery?: string;
    initialRootFilter?: string | null;
    onSelectHit: (hit: SearchHit, query: string, caseSensitive: boolean) => void;
    onClose: () => void;
  }

  let {
    open,
    workspaces,
    initialQuery = '',
    initialRootFilter = null,
    onSelectHit,
    onClose,
  }: Props = $props();

  let query = $state('');
  let caseSensitive = $state(false);
  let showContext = $state(true);
  let formatFilter = $state<DocumentFormat | null>(null);
  let rootFilter = $state<string | null>(null);
  let response = $state<WorkspaceSearchResponse | null>(null);
  let searching = $state(false);
  let errorMsg = $state<string | null>(null);
  let selectedIndex = $state(0);

  let inputEl = $state<HTMLInputElement | null>(null);
  let dialogEl = $state<HTMLDivElement | null>(null);
  let resultsEl = $state<HTMLDivElement | null>(null);
  let debounceTimer: ReturnType<typeof setTimeout> | null = null;
  let localSearchSeq = 0;
  let cancelPending: (() => void) | undefined;
  let stopped = $state(false);
  let retryOnly = $state(false);
  let previouslyFocused: HTMLElement | null = null;

  const currentResponse = $derived(
    response !== null && response.query === query.trim() ? response : null,
  );

  const flatHits = $derived.by(() => {
    if (!currentResponse) return [] as SearchHit[];
    const list: SearchHit[] = [];
    for (const group of currentResponse.groups) {
      for (const hit of group.hits) {
        list.push(hit);
      }
    }
    return list;
  });

  const activeRootName = $derived.by(() => {
    if (!rootFilter) return null;
    const normFilter = normalizePathKey(rootFilter);
    const match = workspaces.find(
      (ws) => normalizePathKey(ws.rootPath) === normFilter,
    );
    return match?.displayName ?? rootFilter.split(/[\\/]/).filter(Boolean).pop() ?? rootFilter;
  });

  const formatOptions: { id: DocumentFormat | null; label: string }[] = [
    { id: null, label: '全部' },
    { id: 'markdown', label: 'MD' },
    { id: 'plain-text', label: 'TXT' },
    { id: 'tabular', label: '表格' },
    { id: 'html', label: 'HTML' },
    { id: 'docx', label: 'DOCX' },
    { id: 'xlsx', label: 'XLSX' },
    { id: 'pptx', label: 'PPTX' },
    { id: 'epub', label: 'EPUB' },
    { id: 'mobi', label: 'MOBI' },
    { id: 'pdf', label: 'PDF' },
  ];

  function clearDebounce() {
    if (debounceTimer) {
      clearTimeout(debounceTimer);
      debounceTimer = null;
    }
  }

  function invalidate(showStopped = false) {
    ++localSearchSeq;
    clearDebounce();
    searching = false;
    stopped = showStopped;
    cancelPending?.();
    cancelPending = undefined;
  }

  async function runSearch(immediateQuery: string, retryPaths?: string[]) {
    invalidate();
    const trimmed = immediateQuery.trim();
    const mySeq = localSearchSeq;
    retryOnly = !!retryPaths;
    errorMsg = null;

    if (!trimmed) {
      response = null;
      searching = false;
      selectedIndex = 0;
      return;
    }

    response = null;
    selectedIndex = 0;
    searching = true;
    try {
      const task = startWorkspaceSearch({
        query: trimmed,
        caseSensitive,
        formatFilter,
        rootFilter,
        limit: 200,
      }, retryPaths);
      cancelPending = task.cancel;
      const res = await task.result;
      if (mySeq !== localSearchSeq) return;
      if (res.query !== trimmed || trimmed !== query.trim()) return;
      response = res;
      selectedIndex = 0;
    } catch (err) {
      if (mySeq !== localSearchSeq) return;
      if (searchStopped(err)) stopped = true;
      else errorMsg = err instanceof Error ? err.message : String(err);
      response = null;
    } finally {
      if (mySeq === localSearchSeq) {
        cancelPending = undefined;
        searching = false;
      }
    }
  }

  let isComposing = false;

  function scheduleSearch() {
    invalidate();
    response = null;
    errorMsg = null;
    if (isComposing) return;
    if (!query.trim()) {
      void runSearch('');
      return;
    }
    debounceTimer = setTimeout(() => {
      debounceTimer = null;
      void runSearch(query);
    }, 160);
  }

  function chooseHit(hit: SearchHit) {
    if (searching || debounceTimer !== null) return;
    const q = currentResponse?.query || query.trim();
    onClose();
    onSelectHit(hit, q, caseSensitive);
  }

  function scrollActiveIntoView() {
    void tick().then(() => {
      const el = resultsEl?.querySelector<HTMLElement>(`[data-hit-idx="${selectedIndex}"]`);
      el?.scrollIntoView({ block: 'nearest' });
    });
  }

  function formatBadge(format: DocumentFormat, fileName?: string): string {
    return getFormatBadgeLabel(format, fileName) ?? 'DOC';
  }

  function formatHitLocation(hit: SearchHit): string {
    if ((hit.format === 'epub' || hit.format === 'mobi') && hit.sectionIndex != null) {
      return hit.sectionTitle ? hit.sectionTitle : `第 ${hit.sectionIndex + 1} 章`;
    }
    if (hit.format === 'tabular' && hit.sectionIndex != null) {
      return `第 ${hit.sectionIndex + 1} 页 · 行 ${hit.line}`;
    }
    if (hit.format === 'xlsx') {
      return hit.sectionTitle ? `${hit.sectionTitle} · 行 ${hit.line}` : `行 ${hit.line}`;
    }
    if (hit.format === 'pptx') {
      return hit.sectionTitle ? hit.sectionTitle : `行 ${hit.line}`;
    }
    if (hit.sectionIndex != null) {
      return `第 ${hit.sectionIndex + 1} 节 · 行 ${hit.line}`;
    }
    return `行 ${hit.line}`;
  }

  $effect(() => {
    if (!open) {
      isComposing = false;
      invalidate();
      response = null;
      searching = false;
      return;
    }
    isComposing = false;

    const initQ = untrack(() => initialQuery);
    const initRoot = untrack(() => initialRootFilter);
    query = initQ;
    rootFilter = initRoot;
    errorMsg = null;
    selectedIndex = 0;
    response = null;
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    void tick().then(() => {
      if (!open) return;
      inputEl?.focus();
      inputEl?.select();
    });

    untrack(() => {
      if (initQ.trim()) {
        void runSearch(initQ);
      } else {
        response = null;
        searching = false;
      }
    });

    const handleCaptureKeyDown = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (event.isComposing || event.keyCode === 229) return;
      if (
        document.querySelector(
          '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"], [data-modal-layer="rename-dialog"], [data-modal-layer="export-pdf-dialog"], [data-modal-layer="pdf-extract-dialog"], [data-modal-layer="app-settings-modal"], [data-modal-layer="global-annotations-modal"], [data-modal-layer="reading-stats-modal"], [data-modal-layer="book-meta-modal"], [data-modal-layer="tag-editor-modal"], [data-modal-layer="mobile-action-sheet"], [data-modal-layer="shortcuts-dialog"]',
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
        if (event.target instanceof HTMLSelectElement) return;
        if (flatHits.length > 0) {
          event.preventDefault();
          selectedIndex = (selectedIndex + 1) % flatHits.length;
          scrollActiveIntoView();
        }
        return;
      }
      if (event.key === 'ArrowUp') {
        if (event.target instanceof HTMLSelectElement) return;
        if (flatHits.length > 0) {
          event.preventDefault();
          selectedIndex = (selectedIndex - 1 + flatHits.length) % flatHits.length;
          scrollActiveIntoView();
        }
        return;
      }
      if (event.key === 'Enter' && event.target === inputEl) {
        event.preventDefault();
        if (debounceTimer) {
          clearDebounce();
          void runSearch(query);
          return;
        }
        if (searching) {
          return;
        }
        const chosen = flatHits[selectedIndex];
        if (chosen) {
          chooseHit(chosen);
        } else if (query.trim()) {
          void runSearch(query);
        }
        return;
      }
      if (event.key === 'Tab' && dialogEl) {
        const focusables = Array.from(
          dialogEl.querySelectorAll<HTMLElement>(
            'input:not(:disabled), button:not(:disabled), select:not(:disabled), summary, [tabindex]:not([tabindex="-1"])',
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
      invalidate();
      if (previouslyFocused && previouslyFocused.isConnected) {
        previouslyFocused.focus();
      }
      previouslyFocused = null;
    };
  });

  function hitGlobalIndex(groupIdx: number, localIdx: number): number {
    if (!currentResponse) return -1;
    let offset = 0;
    for (let i = 0; i < groupIdx; i += 1) {
      offset += currentResponse.groups[i].hits.length;
    }
    return offset + localIdx;
  }
</script>

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="ws-backdrop" onclick={onClose}>
    <div
      class="ws-card"
      bind:this={dialogEl}
      data-modal-layer="workspace-search"
      role="dialog"
      tabindex="-1"
      aria-modal="true"
      aria-label="工作区全文搜索"
      onclick={(event) => event.stopPropagation()}
    >
      <div class="ws-input-row">
        <svg class="ws-icon" viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="7" cy="7" r="4.5" />
          <path d="M10.5 10.5L13.8 13.8" />
        </svg>
        <input
          bind:this={inputEl}
          type="text"
          class="ws-input"
          bind:value={query}
          oninput={(event) => {
            query = event.currentTarget.value;
            scheduleSearch();
          }}
          oncompositionstart={() => {
            isComposing = true;
            invalidate();
          }}
          oncompositionend={() => {
            isComposing = false;
            scheduleSearch();
          }}
          placeholder="在已打开工作区中全文搜索..."
          aria-label="工作区搜索关键字"
          spellcheck="false"
        />
        <button
          type="button"
          class="ws-toggle"
          class:active={caseSensitive}
          onclick={() => {
            caseSensitive = !caseSensitive;
            clearDebounce();
            if (query.trim()) void runSearch(query);
            inputEl?.focus();
          }}
          title="区分大小写"
          aria-label="区分大小写"
          aria-pressed={caseSensitive}
        >
          Aa
        </button>
        <span class="esc-hint">Esc</span>
      </div>

      <div class="ws-filters">
        <button
          type="button"
          class="chip-btn"
          class:active={showContext}
          aria-pressed={showContext}
          onclick={() => {
            showContext = !showContext;
          }}
        >
          显示上下文
        </button>
        <div class="format-chips" role="group" aria-label="文档格式筛选">
          {#each formatOptions as opt}
            <button
              type="button"
              class="chip-btn"
              class:active={formatFilter === opt.id}
              onclick={() => {
                formatFilter = opt.id;
                clearDebounce();
                if (query.trim()) void runSearch(query);
                inputEl?.focus();
              }}
            >
              {opt.label}
            </button>
          {/each}
        </div>

        {#if activeRootName}
          <span class="scope-pill" title={rootFilter ?? ''}>
            仅搜索：{activeRootName}
            <button
              type="button"
              class="scope-clear"
              aria-label="清除文件夹范围筛选"
              onclick={() => {
                rootFilter = null;
                clearDebounce();
                if (query.trim()) void runSearch(query);
                inputEl?.focus();
              }}
            >
              ×
            </button>
          </span>
        {:else if workspaces.length > 1}
          <select
            class="root-select"
            value={rootFilter ?? ''}
            aria-label="选择搜索范围"
            onchange={(event) => {
              const val = (event.currentTarget as HTMLSelectElement).value;
              rootFilter = val || null;
              clearDebounce();
              if (query.trim()) void runSearch(query);
            }}
          >
            <option value="">全部工作区 ({workspaces.length})</option>
            {#each workspaces as ws (ws.rootPath)}
              <option value={ws.rootPath}>{ws.displayName}</option>
            {/each}
          </select>
        {/if}
      </div>

      <div class="ws-results" bind:this={resultsEl}>
        {#if currentResponse}
          <SearchDetails result={currentResponse} {retryOnly} onSearch={(paths) => void runSearch(query, paths)} />
        {/if}
        {#if workspaces.length === 0}
          <div class="ws-empty">请先打开一个文档或文件夹后再进行全文搜索。</div>
        {:else if errorMsg}
          <div class="ws-error" role="alert">{errorMsg}</div>
        {:else if !query.trim()}
          <div class="ws-empty">输入关键字搜索 Markdown、TXT 和 EPUB 正文内容。</div>
        {:else if searching && !currentResponse}
          <div class="ws-empty" role="status">正在检索工作区...
            <button type="button" class="search-action" onclick={() => invalidate(true)}>停止检索</button>
          </div>
        {:else if stopped}
          <div class="ws-empty" role="status">已停止检索
            <button type="button" class="search-action" onclick={() => void runSearch(query)}>重新检索</button>
          </div>
        {:else if currentResponse && currentResponse.groups.length === 0}
          <div class="ws-empty">
            {searching ? '正在检索工作区...' : `没有找到包含「${currentResponse.query}」的内容`}
          </div>
        {:else if currentResponse}
          {#each currentResponse.groups as group, gIdx (group.path)}
            <section class="ws-group">
              <div class="ws-group-header">
                <div class="ws-group-meta">
                  <span class="ws-badge">{formatBadge(group.format, group.fileName)}</span>
                  <span class="ws-group-name">{group.fileName}</span>
                  <span class="ws-group-path" title={group.path}>
                    {workspaces.length > 1 ? `${group.workspaceName} / ` : ''}{group.relativePath}
                  </span>
                </div>
                <span class="ws-group-count">{group.totalMatches} 处匹配</span>
              </div>

              <ul class="ws-hit-list" role="listbox">
                {#each group.hits as hit, hIdx (`${hit.path}:${hit.sectionIndex ?? 'd'}:${hit.line}:${hIdx}`)}
                  {@const globalIdx = hitGlobalIndex(gIdx, hIdx)}
                  <li role="option" aria-selected={globalIdx === selectedIndex}>
                    {#if showContext && hit.contextBefore?.length}
                      <div class="ws-hit-context ws-hit-context-before" aria-hidden="true">
                        {#each hit.contextBefore as ctxLine, cIdx (cIdx)}
                          <div class="hit-context-line">{ctxLine}</div>
                        {/each}
                      </div>
                    {/if}
                    <button
                      type="button"
                      class="ws-hit-row"
                      class:selected={globalIdx === selectedIndex}
                      data-hit-idx={globalIdx}
                      onmouseenter={() => (selectedIndex = globalIdx)}
                      onclick={() => chooseHit(hit)}
                    >
                      <span class="ws-hit-loc">
                        {#if hit.page != null}
                          <span class="ws-hit-page">第 {hit.page} 页</span>
                        {/if}
                        {formatHitLocation(hit)}
                      </span>
                      <span class="ws-hit-snippet">
                        {hit.snippetBefore}<mark class="ws-hit-mark">{hit.snippetMatch}</mark>{hit.snippetAfter}
                      </span>
                    </button>
                    {#if showContext && hit.contextAfter?.length}
                      <div class="ws-hit-context ws-hit-context-after" aria-hidden="true">
                        {#each hit.contextAfter as ctxLine, cIdx (cIdx)}
                          <div class="hit-context-line">{ctxLine}</div>
                        {/each}
                      </div>
                    {/if}
                  </li>
                {/each}
              </ul>
            </section>
          {/each}
        {/if}
      </div>

      {#if currentResponse && query.trim()}
        <div class="ws-footer">
          <span>
            {currentResponse.matchedFiles} 个文件共 {currentResponse.totalHits} 条结果（已扫描 {currentResponse.searchedFiles} 个文件 · {currentResponse.elapsedMs} ms）
            {#if searching} · 更新中...{/if}
          </span>
          <span class="ws-footer-notes">
            {searchLimitNotes(currentResponse)}
          </span>
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  .ws-backdrop {
    position: fixed;
    inset: 0;
    z-index: 192;
    background: rgba(15, 23, 42, 0.36);
    backdrop-filter: blur(3px);
    display: flex;
    align-items: flex-start;
    justify-content: center;
    padding: 64px 20px 24px;
  }

  .ws-card {
    width: min(680px, 100%);
    max-height: min(600px, 78vh);
    display: flex;
    flex-direction: column;
    border-radius: 12px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: 0 22px 54px rgba(0, 0, 0, 0.28);
    overflow: hidden;
    outline: none;
  }

  .ws-input-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 11px 14px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .ws-icon {
    width: 15px;
    height: 15px;
    fill: none;
    stroke: var(--text-muted);
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
    flex-shrink: 0;
  }

  .ws-input {
    flex: 1;
    min-width: 0;
    border: none;
    background: transparent;
    color: var(--text-primary);
    font-size: calc(13.5px * var(--ui-font-scale, 1));
    outline: none;
  }

  .ws-toggle {
    height: 24px;
    min-width: 28px;
    padding: 0 6px;
    border-radius: 5px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-secondary);
    font-size: calc(11px * var(--ui-font-scale, 1));
    font-weight: 600;
    cursor: pointer;
  }

  .ws-toggle.active {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
  }

  .esc-hint {
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    padding: 1px 6px;
    border-radius: 4px;
    border: 1px solid var(--border-subtle);
    color: var(--text-muted);
  }

  .ws-filters {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    padding: 7px 14px;
    background: color-mix(in srgb, var(--bg-sidebar) 60%, var(--bg-paper));
    border-bottom: 1px solid var(--border-subtle);
  }

  .format-chips {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
    flex: 1 1 auto;
    min-width: 0;
    max-width: 100%;
  }

  .chip-btn {
    height: auto;
    min-height: 23px;
    padding: 3px 8px;
    line-height: 1.25;
    white-space: nowrap;
    flex-shrink: 0;
    border-radius: 5px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .chip-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .chip-btn.active {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 35%, transparent);
    font-weight: 500;
  }

  .scope-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    padding: 2px 7px;
    border-radius: 999px;
    background: var(--bg-active);
    color: var(--text-accent);
  }

  .scope-clear {
    border: none;
    background: transparent;
    color: inherit;
    cursor: pointer;
    padding: 0 2px;
    font-size: calc(13px * var(--ui-font-scale, 1));
    line-height: 1;
  }

  .root-select {
    height: 24px;
    padding: 0 6px;
    border-radius: 5px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-paper);
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    max-width: 220px;
  }

  .ws-results {
    flex: 1;
    min-height: 120px;
    overflow-y: auto;
    padding: 6px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .search-action {
    cursor: pointer;
    min-height: 44px;
    padding: 0 12px;
    background: transparent;
    color: var(--text-primary);
    border: 1px solid currentColor;
    border-radius: 8px;
    margin-left: 8px;
  }

  .ws-empty {
    padding: 34px 16px;
    text-align: center;
    font-size: calc(13px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .ws-error {
    padding: 16px;
    margin: 6px;
    border-radius: 7px;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    color: var(--error-text);
    background: var(--error-bg);
    border: 1px solid var(--error-border);
  }

  .ws-group {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .ws-group-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 5px 8px 3px;
  }

  .ws-group-meta {
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .ws-badge {
    font-size: calc(9.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--bg-sidebar);
    border: 1px solid var(--border-subtle);
    color: var(--text-secondary);
    flex-shrink: 0;
  }

  .ws-group-name {
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
    flex-shrink: 0;
  }

  .ws-group-path {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ws-group-count {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    flex-shrink: 0;
  }

  .ws-hit-list {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .ws-hit-row {
    width: 100%;
    border: none;
    border-radius: 6px;
    background: transparent;
    padding: 6px 10px;
    display: flex;
    align-items: baseline;
    gap: 10px;
    text-align: left;
    cursor: pointer;
    color: var(--text-secondary);
  }

  .ws-hit-row.selected {
    background: var(--bg-active);
    color: var(--text-primary);
  }

  .ws-hit-loc {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
    flex-shrink: 0;
    min-width: 58px;
  }

  .ws-hit-page {
    font-size: calc(10px * var(--ui-font-scale, 1));
    font-weight: 500;
    line-height: 1.35;
    padding: 1px 5px;
    border-radius: 4px;
    background: color-mix(in srgb, var(--text-accent) 10%, transparent);
    border: 1px solid color-mix(in srgb, var(--text-accent) 28%, transparent);
    color: var(--text-accent);
    white-space: nowrap;
  }

  .ws-hit-context {
    padding: 0 10px 0 calc(10px + 68px);
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .ws-hit-context-before {
    padding-top: 2px;
  }

  .ws-hit-context-after {
    padding-bottom: 2px;
  }

  .hit-context-line {
    font-size: calc(11px * var(--ui-font-scale, 1));
    line-height: 1.4;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ws-hit-snippet {
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    line-height: 1.45;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ws-hit-mark {
    background: var(--find-all-bg);
    color: var(--text-primary);
    border-radius: 2px;
    padding: 0 1px;
  }

  .ws-footer {
    padding: 7px 14px;
    border-top: 1px solid var(--border-subtle);
    background: color-mix(in srgb, var(--bg-sidebar) 50%, var(--bg-paper));
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .ws-footer-notes {
    color: var(--text-secondary);
  }

  @media (max-width: 640px) {
    .ws-backdrop {
      padding: 0;
      align-items: stretch;
    }

    .ws-card {
      width: 100%;
      max-width: none;
      max-height: 100vh;
      height: 100vh;
      border-radius: 0;
      padding-top: env(safe-area-inset-top, 0px);
      padding-bottom: env(safe-area-inset-bottom, 0px);
    }
  }
</style>
