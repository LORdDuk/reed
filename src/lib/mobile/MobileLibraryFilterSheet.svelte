<script lang="ts">
  import { tick } from 'svelte';
  import type {
    DocumentFormat,
    LibrarySortMode,
    LibraryStatusFilter,
    LibraryViewMode,
  } from '../types';
  import { formatFilterLabel, type MobileFolderEntry } from './mobileLibraryModel';

  interface Props {
    open: boolean;
    viewMode: LibraryViewMode;
    sortMode: LibrarySortMode;
    statusFilter: LibraryStatusFilter;
    formatFilter: DocumentFormat | 'all';
    folderFilter: string;
    selectedTag: string | null;
    availableFormats: DocumentFormat[];
    folderEntries: MobileFolderEntry[];
    allTags: string[];
    showFolderFilter?: boolean;
    showBatchEntry?: boolean;
    onChangeViewMode: (mode: LibraryViewMode) => void;
    onChangeSortMode: (mode: LibrarySortMode) => void;
    onChangeStatusFilter: (status: LibraryStatusFilter) => void;
    onChangeFormatFilter: (fmt: DocumentFormat | 'all') => void;
    onChangeFolderFilter: (folder: string) => void;
    onChangeSelectedTag: (tag: string | null) => void;
    onResetAll: () => void;
    onEnterBatchMode?: () => void;
    onClose: () => void;
  }

  let {
    open,
    viewMode,
    sortMode,
    statusFilter,
    formatFilter,
    folderFilter,
    selectedTag,
    availableFormats,
    folderEntries,
    allTags,
    showFolderFilter = false,
    showBatchEntry = false,
    onChangeViewMode,
    onChangeSortMode,
    onChangeStatusFilter,
    onChangeFormatFilter,
    onChangeFolderFilter,
    onChangeSelectedTag,
    onResetAll,
    onEnterBatchMode,
    onClose,
  }: Props = $props();

  const sortOptions: Array<{ id: LibrarySortMode; label: string }> = [
    { id: 'recent-desc', label: '最近阅读' },
    { id: 'name-asc', label: '名称 A-Z' },
    { id: 'progress-desc', label: '阅读进度' },
    { id: 'format-asc', label: '文档格式' },
  ];

  const statusOptions: Array<{ id: LibraryStatusFilter; label: string }> = [
    { id: 'all', label: '全部' },
    { id: 'unread', label: '未读' },
    { id: 'reading', label: '在读' },
    { id: 'finished', label: '已读' },
  ];

  let dragStartY = $state<number | null>(null);
  let dragOffsetY = $state(0);
  let sheetEl = $state<HTMLDivElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;

  $effect(() => {
    if (!open) {
      dragStartY = null;
      dragOffsetY = 0;
      return;
    }
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    void tick().then(() => {
      if (!open || !sheetEl) return;
      const firstFocusable = sheetEl.querySelector<HTMLElement>(
        'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])',
      );
      firstFocusable?.focus();
    });

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Escape') {
        if (
          document.querySelector(
            '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"], [data-modal-layer="rename-dialog"], [data-modal-layer="export-pdf-dialog"], [data-modal-layer="pdf-extract-dialog"], [data-modal-layer="book-meta-modal"], [data-modal-layer="tag-editor-modal"], [data-modal-layer="mobile-action-sheet"]',
          ) !== null ||
          (event.target instanceof Element && event.target.closest('[data-escape-local]') !== null) ||
          document.activeElement?.closest('[data-escape-local]') !== null
        ) {
          return;
        }
        event.preventDefault();
        event.stopImmediatePropagation();
        onClose();
        return;
      }
      if (event.key === 'Tab' && sheetEl) {
        const focusables = Array.from(
          sheetEl.querySelectorAll<HTMLElement>(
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
          if (active === first || !sheetEl.contains(active)) {
            event.preventDefault();
            last.focus();
          }
        } else if (active === last || !sheetEl.contains(active)) {
          event.preventDefault();
          first.focus();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => {
      window.removeEventListener('keydown', onKeyDown, true);
      if (previouslyFocused && document.contains(previouslyFocused)) {
        previouslyFocused.focus();
      }
      previouslyFocused = null;
    };
  });

  function handleDragStart(event: PointerEvent) {
    if ((event.target as Element | null)?.closest('button')) return;
    dragStartY = event.clientY;
    dragOffsetY = 0;
    (event.currentTarget as HTMLElement | null)?.setPointerCapture?.(event.pointerId);
  }

  function handleDragMove(event: PointerEvent) {
    if (dragStartY === null) return;
    dragOffsetY = Math.max(0, event.clientY - dragStartY);
  }

  function handleDragEnd() {
    if (dragStartY === null) return;
    const shouldClose = dragOffsetY >= 72;
    dragStartY = null;
    dragOffsetY = 0;
    if (shouldClose) onClose();
  }
</script>

{#if open}
  <button
    type="button"
    class="mfs-backdrop"
    aria-label="关闭筛选面板"
    onclick={onClose}
  ></button>

  <div
    bind:this={sheetEl}
    class="mfs-sheet"
    role="dialog"
    aria-modal="true"
    aria-label="筛选与排序"
    data-modal-layer="mobile-filter-sheet"
    style={dragOffsetY > 0 ? `transform: translateY(${dragOffsetY}px); transition: none;` : undefined}
  >
    <div
      class="mfs-drag-zone"
      role="presentation"
      onpointerdown={handleDragStart}
      onpointermove={handleDragMove}
      onpointerup={handleDragEnd}
      onpointercancel={handleDragEnd}
    >
      <span class="mfs-handle" aria-hidden="true"></span>
      <div class="mfs-head">
        <h2>筛选与排序</h2>
        <div class="mfs-head-actions">
          <button type="button" class="mfs-reset-btn" onclick={onResetAll}>重置</button>
          <button type="button" class="mfs-done-btn" onclick={onClose}>完成</button>
        </div>
      </div>
    </div>

    <div class="mfs-body">
      <section class="mfs-group">
        <div class="mfs-label">视图模式</div>
        <div class="mfs-seg">
          <button
            type="button"
            class="mfs-seg-btn"
            class:active={viewMode === 'grid'}
            aria-pressed={viewMode === 'grid'}
            onclick={() => onChangeViewMode('grid')}
          >
            封面网格
          </button>
          <button
            type="button"
            class="mfs-seg-btn"
            class:active={viewMode === 'list'}
            aria-pressed={viewMode === 'list'}
            onclick={() => onChangeViewMode('list')}
          >
            精致列表
          </button>
        </div>
      </section>

      <section class="mfs-group">
        <div class="mfs-label">排序方式</div>
        <div class="mfs-sort-grid">
          {#each sortOptions as opt (opt.id)}
            <button
              type="button"
              class="mfs-sort-btn"
              class:active={sortMode === opt.id}
              aria-pressed={sortMode === opt.id}
              onclick={() => onChangeSortMode(opt.id)}
            >
              {opt.label}
            </button>
          {/each}
        </div>
      </section>

      <section class="mfs-group">
        <div class="mfs-label">阅读状态</div>
        <div class="mfs-chip-row">
          {#each statusOptions as st (st.id)}
            <button
              type="button"
              class="mfs-chip"
              class:active={statusFilter === st.id}
              aria-pressed={statusFilter === st.id}
              onclick={() => onChangeStatusFilter(st.id)}
            >
              {st.label}
            </button>
          {/each}
        </div>
      </section>

      {#if availableFormats.length > 1}
        <section class="mfs-group">
          <div class="mfs-label">文档格式</div>
          <div class="mfs-chip-row">
            <button
              type="button"
              class="mfs-chip"
              class:active={formatFilter === 'all'}
              aria-pressed={formatFilter === 'all'}
              onclick={() => onChangeFormatFilter('all')}
            >
              全部
            </button>
            {#each availableFormats as fmt (fmt)}
              <button
                type="button"
                class="mfs-chip"
                class:active={formatFilter === fmt}
                aria-pressed={formatFilter === fmt}
                onclick={() => onChangeFormatFilter(formatFilter === fmt ? 'all' : fmt)}
              >
                {formatFilterLabel(fmt)}
              </button>
            {/each}
          </div>
        </section>
      {/if}

      {#if showFolderFilter && folderEntries.length > 0}
        <section class="mfs-group">
          <div class="mfs-label">所在目录</div>
          <div class="mfs-chip-row">
            <button
              type="button"
              class="mfs-chip"
              class:active={folderFilter === 'all'}
              aria-pressed={folderFilter === 'all'}
              onclick={() => onChangeFolderFilter('all')}
            >
              全部目录
            </button>
            {#each folderEntries as folder (folder.path)}
              <button
                type="button"
                class="mfs-chip"
                class:active={folderFilter === folder.path}
                aria-pressed={folderFilter === folder.path}
                onclick={() => onChangeFolderFilter(folder.path)}
              >
                {folder.name}
              </button>
            {/each}
            <button
              type="button"
              class="mfs-chip"
              class:active={folderFilter === '__standalone__'}
              aria-pressed={folderFilter === '__standalone__'}
              onclick={() => onChangeFolderFilter('__standalone__')}
            >
              独立导入
            </button>
          </div>
        </section>
      {/if}

      {#if allTags.length > 0}
        <section class="mfs-group">
          <div class="mfs-label">书籍标签</div>
          <div class="mfs-chip-row">
            <button
              type="button"
              class="mfs-chip"
              class:active={selectedTag === null}
              aria-pressed={selectedTag === null}
              onclick={() => onChangeSelectedTag(null)}
            >
              全部标签
            </button>
            {#each allTags as tag (tag)}
              <button
                type="button"
                class="mfs-chip"
                class:active={selectedTag === tag}
                aria-pressed={selectedTag === tag}
                onclick={() => onChangeSelectedTag(selectedTag === tag ? null : tag)}
              >
                #{tag}
              </button>
            {/each}
          </div>
        </section>
      {/if}

      {#if showBatchEntry && onEnterBatchMode}
        <div class="mfs-batch-wrap">
          <button
            type="button"
            class="mfs-batch-btn"
            onclick={() => {
              onClose();
              onEnterBatchMode();
            }}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <rect x="4" y="4" width="16" height="16" rx="3" />
              <path d="M8.5 12.5l2.5 2.5 4.5-5" />
            </svg>
            <span>进入批量管理模式</span>
          </button>
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  .mfs-backdrop {
    position: fixed;
    inset: 0;
    z-index: 150;
    border: none;
    padding: 0;
    background: rgba(15, 20, 18, 0.42);
  }

  .mfs-sheet {
    position: fixed;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 160;
    max-height: 82vh;
    display: flex;
    flex-direction: column;
    background: var(--bg-paper);
    border-top-left-radius: 24px;
    border-top-right-radius: 24px;
    border-top: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-floating);
    padding-bottom: env(safe-area-inset-bottom, 0px);
    transition: transform 0.18s ease-out;
  }

  .mfs-drag-zone {
    touch-action: none;
    padding: 8px 18px 10px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .mfs-handle {
    display: block;
    width: 38px;
    height: 4px;
    border-radius: 999px;
    margin: 0 auto 8px;
    background: var(--border-strong);
  }

  .mfs-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .mfs-head h2 {
    margin: 0;
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 700;
    color: var(--text-primary);
  }

  .mfs-head-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .mfs-reset-btn,
  .mfs-done-btn {
    min-height: 44px;
    padding: 0 12px;
    border: none;
    border-radius: 999px;
    background: transparent;
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .mfs-reset-btn {
    color: var(--text-muted);
  }

  .mfs-done-btn {
    color: var(--text-accent);
  }

  .mfs-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    -webkit-overflow-scrolling: touch;
    padding: 16px 18px 22px;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .mfs-group {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .mfs-label {
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-muted);
  }

  .mfs-seg {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 4px;
    padding: 4px;
    border-radius: 999px;
    background: var(--bg-elevated);
  }

  .mfs-seg-btn {
    min-height: 44px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .mfs-seg-btn.active {
    background: var(--bg-seg-active);
    color: var(--text-primary);
    font-weight: 600;
    box-shadow: var(--shadow-sm);
  }

  .mfs-sort-grid {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 8px;
  }

  .mfs-sort-btn {
    min-height: 44px;
    border: 1px solid transparent;
    border-radius: 12px;
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .mfs-sort-btn.active {
    background: var(--bg-active);
    border-color: var(--text-accent);
    color: var(--text-accent);
    font-weight: 600;
  }

  .mfs-chip-row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .mfs-chip {
    min-height: 44px;
    padding: 0 14px;
    border: 1px solid transparent;
    border-radius: 999px;
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .mfs-chip.active {
    background: var(--text-accent);
    color: var(--bg-paper);
    font-weight: 600;
  }

  .mfs-batch-wrap {
    padding-top: 12px;
    border-top: 1px solid var(--border-subtle);
  }

  .mfs-batch-btn {
    width: 100%;
    min-height: 48px;
    border: 1px solid var(--border-hairline);
    border-radius: 14px;
    background: var(--bg-elevated);
    color: var(--text-primary);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .mfs-batch-btn svg {
    width: 18px;
    height: 18px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.9;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
