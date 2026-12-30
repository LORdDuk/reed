<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { tick } from 'svelte';
  import {
    exportAllAnnotationsMarkdown,
    listAllAnnotations,
    saveAllAnnotationsMarkdown,
  } from '../api';
  import { copyTextToClipboard } from '../clipboard';
  import type {
    Annotation,
    GlobalAnnotationDocumentGroup,
    HighlightColor,
  } from '../types';

  interface Props {
    open: boolean;
    onClose: () => void;
    onJumpToAnnotation: (docPath: string, annotation: Annotation) => void;
    onCopied?: (msg: string) => void;
    onExported?: (msg: string) => void;
  }

  let { open, onClose, onJumpToAnnotation, onCopied, onExported }: Props = $props();

  let dialogEl = $state<HTMLDivElement | null>(null);
  let searchEl = $state<HTMLInputElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;
  let query = $state('');
  let colorFilter = $state<HighlightColor | null>(null);
  let loading = $state(false);
  let exporting = $state(false);
  let error = $state<string | null>(null);
  let groups = $state<GlobalAnnotationDocumentGroup[]>([]);
  let totalAnnotations = $state(0);
  let totalDocuments = $state(0);
  let collapsedDocs = $state<Set<string>>(new Set());
  let fetchToken = 0;

  const COLOR_OPTIONS: Array<{ id: HighlightColor | null; label: string }> = [
    { id: null, label: '全部' },
    { id: 'yellow', label: '黄' },
    { id: 'green', label: '绿' },
    { id: 'blue', label: '蓝' },
    { id: 'pink', label: '粉' },
  ];

  async function refresh(nextColor: HighlightColor | null, nextQuery: string) {
    const token = ++fetchToken;
    loading = true;
    error = null;
    try {
      const normalizedQuery = nextQuery.trim() ? nextQuery.trim() : null;
      const res = await listAllAnnotations(nextColor, normalizedQuery);
      if (token !== fetchToken) return;
      groups = res.groups;
      totalAnnotations = res.totalAnnotations;
      totalDocuments = res.totalDocuments;
    } catch (err) {
      if (token !== fetchToken) return;
      error = err instanceof Error ? err.message : String(err);
    } finally {
      if (token === fetchToken) loading = false;
    }
  }

  $effect(() => {
    if (!open) return;
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    collapsedDocs = new Set();
    void tick().then(() => {
      if (open) searchEl?.focus();
    });

    const onKey = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Escape') {
        if (
          document.querySelector(
            '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"], [data-modal-layer="rename-dialog"], [data-modal-layer="export-pdf-dialog"], [data-modal-layer="pdf-extract-dialog"], [data-modal-layer="app-settings-modal"], [data-modal-layer="workspace-search"], [data-modal-layer="quick-switcher"], [data-modal-layer="shortcuts-dialog"], [data-modal-layer="book-meta-modal"], [data-modal-layer="tag-editor-modal"], [data-modal-layer="mobile-action-sheet"]',
          ) !== null
        ) {
          return;
        }
        event.preventDefault();
        event.stopImmediatePropagation();
        onClose();
        return;
      }
      if (event.key === 'Tab' && dialogEl) {
        const focusables = Array.from(
          dialogEl.querySelectorAll<HTMLElement>(
            'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])',
          ),
        );
        if (focusables.length === 0) {
          event.preventDefault();
          return;
        }
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        const active = document.activeElement;
        if (event.shiftKey) {
          if (active === first || !dialogEl.contains(active)) {
            event.preventDefault();
            last.focus();
          }
        } else if (active === last || !dialogEl.contains(active)) {
          event.preventDefault();
          first.focus();
        }
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => {
      window.removeEventListener('keydown', onKey, true);
      if (previouslyFocused && previouslyFocused.isConnected) {
        previouslyFocused.focus();
      }
      previouslyFocused = null;
    };
  });

  $effect(() => {
    if (!open) return;
    const c = colorFilter;
    const q = query;
    const timer = setTimeout(() => {
      void refresh(c, q);
    }, 150);
    return () => {
      clearTimeout(timer);
    };
  });

  function selectColor(color: HighlightColor | null) {
    if (colorFilter === color) return;
    colorFilter = color;
  }

  function handleQueryInput(event: Event) {
    query = (event.currentTarget as HTMLInputElement).value;
  }

  function toggleCollapse(docPath: string) {
    const next = new Set(collapsedDocs);
    if (next.has(docPath)) {
      next.delete(docPath);
    } else {
      next.add(docPath);
    }
    collapsedDocs = next;
  }

  function formatLocation(group: GlobalAnnotationDocumentGroup, ann: Annotation): string {
    const parts: string[] = [];
    if (ann.anchor.headingTitle?.trim()) parts.push(ann.anchor.headingTitle.trim());
    const isPdf = group.fileName.toLowerCase().endsWith('.pdf');
    if (isPdf) {
      const page = ann.anchor.sourceLine > 0 ? ann.anchor.sourceLine : (ann.anchor.sectionIndex ?? 0) + 1;
      parts.push(`第 ${Math.max(1, page)} 页`);
    } else {
      if (ann.anchor.sectionIndex != null) parts.push(`第 ${ann.anchor.sectionIndex + 1} 节`);
      if (ann.anchor.sourceLine > 0) parts.push(`第 ${ann.anchor.sourceLine} 行`);
    }
    return parts.join(' · ');
  }

  function formatDate(ts: number): string {
    if (!ts) return '';
    const d = new Date(ts > 1e12 ? ts : ts * 1000);
    if (Number.isNaN(d.getTime())) return '';
    const pad = (n: number) => String(n).padStart(2, '0');
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  }

  async function handleCopyMarkdown() {
    if (exporting || totalAnnotations === 0) return;
    exporting = true;
    error = null;
    try {
      const md = await exportAllAnnotationsMarkdown(colorFilter, query.trim() || null);
      const copied = await copyTextToClipboard(md);
      if (copied) {
        onCopied?.('已复制全部批注 Markdown');
      } else {
        error = '无法写入剪贴板，请使用导出文件功能。';
      }
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      exporting = false;
    }
  }

  async function handleSaveMarkdown() {
    if (exporting || totalAnnotations === 0) return;
    exporting = true;
    error = null;
    try {
      const saved = await saveAllAnnotationsMarkdown(colorFilter, query.trim() || null);
      if (saved) {
        onExported?.(`已导出全部批注至 ${saved}`);
      }
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      exporting = false;
    }
  }
</script>

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="ga-backdrop" data-modal-layer="global-annotations-modal" onclick={onClose}>
    <div
      bind:this={dialogEl}
      class="ga-modal"
      role="dialog"
      aria-modal="true"
      aria-label="全局批注汇总"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
    >
      <div class="ga-header">
        <div>
          <h2>全局批注</h2>
          <p class="ga-summary">共 {totalDocuments} 篇文档 · {totalAnnotations} 条批注</p>
        </div>
        <button type="button" class="ga-close" aria-label="关闭全局批注" onclick={onClose}>
          ×
        </button>
      </div>

      <div class="ga-controls">
        <input
          bind:this={searchEl}
          type="text"
          class="ga-search"
          placeholder="搜索批注原文、笔记、章节或书名..."
          aria-label="搜索全部批注"
          value={query}
          oninput={handleQueryInput}
          data-escape-local="true"
        />
        <div class="ga-colors" role="group" aria-label="按高亮颜色筛选">
          {#each COLOR_OPTIONS as opt (opt.label)}
            <button
              type="button"
              class="ga-color-chip"
              class:active={colorFilter === opt.id}
              data-color={opt.id ?? 'all'}
              aria-pressed={colorFilter === opt.id}
              onclick={() => selectColor(opt.id)}
            >
              {#if opt.id}
                <span class={`ga-dot dot-${opt.id}`} aria-hidden="true"></span>
              {/if}
              <span>{opt.label}</span>
            </button>
          {/each}
        </div>
      </div>

      <div class="ga-body">
        {#if error}
          <p class="ga-error" role="alert">{error}</p>
        {/if}

        {#if loading && groups.length === 0}
          <p class="ga-empty">正在汇总批注…</p>
        {:else if groups.length === 0}
          <p class="ga-empty">当前筛选条件下暂无批注</p>
        {:else}
          {#each groups as group (group.docPath)}
            {@const isCollapsed = collapsedDocs.has(group.docPath)}
            <section class="ga-group">
              <button
                type="button"
                class="ga-group-head"
                aria-expanded={!isCollapsed}
                onclick={() => toggleCollapse(group.docPath)}
              >
                <span class="ga-caret" aria-hidden="true">{isCollapsed ? '▸' : '▾'}</span>
                <span class="ga-doc-title">{group.docTitle}</span>
                {#if group.storageSource === 'portable'}
                  <span class="ga-badge">便携</span>
                {/if}
                {#if group.workspaceName}
                  <span class="ga-ws">{group.workspaceName}</span>
                {/if}
                <span class="ga-count">{group.annotations.length}</span>
              </button>

              {#if !isCollapsed}
                <div class="ga-items">
                  {#each group.annotations as ann (ann.id)}
                    {@const loc = formatLocation(group, ann)}
                    {@const dateStr = formatDate(ann.updatedAt || ann.createdAt)}
                    <button
                      type="button"
                      class={`ga-item color-${ann.color}`}
                      onclick={() => onJumpToAnnotation(group.docPath, ann)}
                    >
                      {#if ann.anchor.exact}
                        <p class="ga-quote">{ann.anchor.exact}</p>
                      {/if}
                      {#if ann.note.trim()}
                        <p class="ga-note">{ann.note}</p>
                      {/if}
                      <span class="ga-meta">
                        {#if loc}<span>{loc}</span>{/if}
                        {#if dateStr}<span>{dateStr}</span>{/if}
                      </span>
                    </button>
                  {/each}
                </div>
              {/if}
            </section>
          {/each}
        {/if}
      </div>

      <div class="ga-footer">
        <button
          type="button"
          class="ga-btn"
          disabled={exporting || totalAnnotations === 0}
          onclick={() => void handleCopyMarkdown()}
        >
          复制 Markdown
        </button>
        <button
          type="button"
          class="ga-btn primary"
          disabled={exporting || totalAnnotations === 0}
          onclick={() => void handleSaveMarkdown()}
        >
          导出 Markdown
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .ga-backdrop {
    position: fixed;
    inset: 0;
    z-index: 192;
    background: rgba(15, 23, 42, 0.36);
    backdrop-filter: blur(4px);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }

  .ga-modal {
    width: min(720px, 100%);
    max-height: min(82vh, 760px);
    border-radius: 16px;
    background: var(--bg-paper);
    color: var(--text-primary);
    box-shadow: 0 24px 60px rgba(0, 0, 0, 0.28);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .ga-header {
    padding: 16px 20px 12px;
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    border-bottom: 1px solid var(--border-subtle);
  }

  .ga-header h2 {
    margin: 0;
    font-size: calc(16px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .ga-summary {
    margin: 2px 0 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .ga-close {
    width: 28px;
    height: 28px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(18px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .ga-close:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .ga-controls {
    padding: 12px 20px;
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    align-items: center;
    border-bottom: 1px solid var(--border-subtle);
  }

  .ga-search {
    flex: 1 1 220px;
    height: 34px;
    padding: 0 12px;
    border: none;
    border-radius: 10px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    outline: none;
  }

  .ga-search:focus {
    box-shadow: 0 0 0 1.5px var(--text-accent);
  }

  .ga-colors {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }

  .ga-color-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 28px;
    padding: 0 10px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .ga-color-chip.active {
    background: var(--bg-hover);
    border-color: var(--text-accent);
    color: var(--text-primary);
    font-weight: 550;
  }

  .ga-dot {
    width: 8px;
    height: 8px;
    border-radius: 999px;
  }

  .dot-yellow { background: #eab308; }
  .dot-green { background: #22c55e; }
  .dot-blue { background: #3b82f6; }
  .dot-pink { background: #ec4899; }

  .ga-body {
    flex: 1;
    overflow-y: auto;
    padding: 12px 20px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .ga-error {
    margin: 0;
    padding: 8px 12px;
    border-radius: 8px;
    background: rgba(220, 38, 38, 0.1);
    color: #dc2626;
    font-size: calc(12px * var(--ui-font-scale, 1));
  }

  .ga-empty {
    margin: 36px 0;
    text-align: center;
    color: var(--text-muted);
    font-size: calc(13px * var(--ui-font-scale, 1));
  }

  .ga-group {
    border: 1px solid var(--border-subtle);
    border-radius: 12px;
    overflow: hidden;
  }

  .ga-group-head {
    width: 100%;
    padding: 10px 14px;
    border: none;
    background: var(--bg-pill);
    color: var(--text-primary);
    display: flex;
    align-items: center;
    gap: 8px;
    text-align: left;
    cursor: pointer;
    font-size: calc(13px * var(--ui-font-scale, 1));
  }

  .ga-caret {
    color: var(--text-muted);
    width: 12px;
  }

  .ga-doc-title {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ga-badge {
    padding: 1px 6px;
    border-radius: 999px;
    background: rgba(74, 107, 93, 0.14);
    color: var(--text-accent);
    font-size: calc(11px * var(--ui-font-scale, 1));
  }

  .ga-ws {
    color: var(--text-muted);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
  }

  .ga-count {
    margin-left: auto;
    color: var(--text-muted);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
  }

  .ga-items {
    display: flex;
    flex-direction: column;
  }

  .ga-item {
    width: 100%;
    padding: 10px 14px 10px 16px;
    border: none;
    border-top: 1px solid var(--border-subtle);
    border-left: 3px solid transparent;
    background: transparent;
    color: var(--text-primary);
    text-align: left;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .ga-item:hover {
    background: var(--bg-hover);
  }

  .ga-item.color-yellow { border-left-color: #eab308; }
  .ga-item.color-green { border-left-color: #22c55e; }
  .ga-item.color-blue { border-left-color: #3b82f6; }
  .ga-item.color-pink { border-left-color: #ec4899; }

  .ga-quote {
    margin: 0;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    line-height: 1.5;
  }

  .ga-note {
    margin: 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    line-height: 1.45;
  }

  .ga-meta {
    display: flex;
    gap: 10px;
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .ga-footer {
    padding: 12px 20px;
    border-top: 1px solid var(--border-subtle);
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }

  .ga-btn {
    height: 32px;
    padding: 0 14px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .ga-btn.primary {
    background: var(--text-accent);
    color: var(--bg-paper);
    font-weight: 550;
  }

  .ga-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  @media (max-width: 640px) {
    .ga-backdrop {
      padding: 0;
      align-items: stretch;
    }

    .ga-modal {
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
