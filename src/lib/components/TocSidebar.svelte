<script lang="ts">
  import AnnotationsPanel from './AnnotationsPanel.svelte';
  import BookmarksPanel from './BookmarksPanel.svelte';
  import type {
    Annotation,
    BacklinkEntry,
    BookmarkEntry,
    DocumentFormat,
    HighlightColor,
    RightSidebarTab,
    TocItem,
  } from '../types';

  interface Props {
    toc: TocItem[];
    activeHeadingId: string | null;
    activeSectionIndex?: number | null;
    activeTab?: RightSidebarTab;
    documentPath?: string | null;
    documentFormat?: DocumentFormat;
    currentPdfPage?: number;
    annotations?: Annotation[];
    bookmarks?: BookmarkEntry[];
    backlinks?: BacklinkEntry[];
    backlinksLoading?: boolean;
    defaultBookmarkLabel?: string;
    activeAnnotationId?: string | null;
    orphanedAnnotationIds?: Set<string>;
    exportBusy?: boolean;
    overlay?: boolean;
    mobileMode?: boolean;
    onClose?: () => void;
    onChangeTab?: (tab: RightSidebarTab) => void;
    onJump: (item: TocItem) => void;
    onOpenBacklink?: (entry: BacklinkEntry) => void;
    onJumpAnnotation?: (ann: Annotation) => void;
    onUpdateAnnotation?: (id: string, color: HighlightColor | null, note: string | null) => void;
    onDeleteAnnotation?: (id: string) => void;
    onAddBookmark?: (customLabel?: string) => void;
    onJumpBookmark?: (bm: BookmarkEntry) => void;
    onDeleteBookmark?: (id: string) => void;
    onCreatePdfPageNote?: (
      page: number,
      color: HighlightColor,
      note: string,
    ) => Promise<boolean> | boolean;
    onCopyAnnotationsMarkdown?: () => void;
    onSaveAnnotationsMarkdown?: () => void;
  }

  let {
    toc,
    activeHeadingId,
    activeSectionIndex = null,
    activeTab = 'toc',
    documentPath = null,
    documentFormat = 'markdown',
    currentPdfPage = 1,
    annotations = [],
    bookmarks = [],
    backlinks = [],
    backlinksLoading = false,
    defaultBookmarkLabel = '书签',
    activeAnnotationId = null,
    orphanedAnnotationIds = new Set<string>(),
    exportBusy = false,
    overlay = false,
    mobileMode = false,
    onClose,
    onChangeTab,
    onJump,
    onOpenBacklink,
    onJumpAnnotation,
    onUpdateAnnotation,
    onDeleteAnnotation,
    onAddBookmark,
    onJumpBookmark,
    onDeleteBookmark,
    onCreatePdfPageNote,
    onCopyAnnotationsMarkdown,
    onSaveAnnotationsMarkdown,
  }: Props = $props();

  let scrollEl = $state<HTMLDivElement | null>(null);
  let tocFilter = $state('');
  let backlinksExpanded = $state(false);
  let prevFilterDocKey = '';
  let prevBacklinksCount = 0;
  let prevBacklinksLoading = false;

  $effect(() => {
    const key = documentPath ?? '';
    const loading = backlinksLoading;
    const count = backlinks.length;
    if (key !== prevFilterDocKey) {
      prevFilterDocKey = key;
      tocFilter = '';
      // Collapse while a fresh scan is in flight or when the result is empty;
      // expand immediately only when settled results are already available.
      backlinksExpanded = !loading && count > 0;
      prevBacklinksCount = count;
      prevBacklinksLoading = loading;
      return;
    }
    if (loading) {
      backlinksExpanded = false;
      prevBacklinksCount = count;
      prevBacklinksLoading = true;
      return;
    }
    if (count === 0) {
      backlinksExpanded = false;
    } else if (prevBacklinksLoading || prevBacklinksCount === 0) {
      backlinksExpanded = true;
    }
    prevBacklinksCount = count;
    prevBacklinksLoading = false;
  });

  const filteredToc = $derived.by(() => {
    const q = tocFilter.trim().toLowerCase();
    if (!q) return toc;
    return toc.filter((item) => item.title.toLowerCase().includes(q));
  });

  $effect(() => {
    if (activeTab !== 'toc') return;
    const id = activeHeadingId;
    if (!id || !scrollEl) return;
    const escaped = typeof CSS !== 'undefined' && typeof CSS.escape === 'function'
      ? CSS.escape(id)
      : id.replace(/"/g, '\\"');
    const activeBtn = scrollEl.querySelector(`[data-toc-id="${escaped}"]`) as HTMLElement | null;
    activeBtn?.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
  });
</script>

<aside class="toc-sidebar" class:overlay aria-label="文档目录与批注">
  <div class="toc-header">
    <div class="tab-group" role="tablist" aria-label="右侧栏视图">
      <button
        type="button"
        role="tab"
        class="tab-btn"
        class:active={activeTab === 'toc'}
        aria-selected={activeTab === 'toc'}
        onclick={() => onChangeTab?.('toc')}
      >
        目录 <span class="count">{toc.length}</span>
      </button>
      <button
        type="button"
        role="tab"
        class="tab-btn"
        class:active={activeTab === 'annotations'}
        aria-selected={activeTab === 'annotations'}
        onclick={() => onChangeTab?.('annotations')}
      >
        批注 <span class="count">{annotations.length}</span>
      </button>
      <button
        type="button"
        role="tab"
        class="tab-btn"
        class:active={activeTab === 'bookmarks'}
        aria-selected={activeTab === 'bookmarks'}
        onclick={() => onChangeTab?.('bookmarks')}
      >
        书签 <span class="count">{bookmarks.length}</span>
      </button>
    </div>
    <div class="header-actions">
      {#if overlay && onClose}
        <button type="button" class="close-btn" onclick={onClose} aria-label="关闭右侧栏">
          <svg class="close-icon" viewBox="0 0 14 14" aria-hidden="true">
            <path d="M3.5 3.5l7 7M10.5 3.5l-7 7" />
          </svg>
        </button>
      {/if}
    </div>
  </div>

  {#if activeTab === 'annotations'}
    <AnnotationsPanel
      {documentPath}
      {documentFormat}
      {currentPdfPage}
      {annotations}
      {activeAnnotationId}
      orphanedIds={orphanedAnnotationIds}
      {exportBusy}
      {mobileMode}
      onJump={(ann) => onJumpAnnotation?.(ann)}
      onUpdate={(id, color, note) => onUpdateAnnotation?.(id, color, note)}
      onDelete={(id) => onDeleteAnnotation?.(id)}
      {onCreatePdfPageNote}
      onCopyMarkdown={() => onCopyAnnotationsMarkdown?.()}
      onSaveMarkdown={() => onSaveAnnotationsMarkdown?.()}
    />
  {:else if activeTab === 'bookmarks'}
    <BookmarksPanel
      {documentPath}
      {documentFormat}
      {bookmarks}
      defaultLabel={defaultBookmarkLabel}
      {mobileMode}
      {onAddBookmark}
      {onJumpBookmark}
      {onDeleteBookmark}
    />
  {:else}
    {#if toc.length > 0}
      <div class="toc-filter-wrap">
        <input
          type="text"
          class="toc-filter-input"
          bind:value={tocFilter}
          placeholder="筛选目录..."
          aria-label="筛选目录"
          data-escape-local="true"
          onkeydown={(e) => {
            if (e.isComposing || e.keyCode === 229) return;
            if (e.key === 'Escape' && tocFilter) {
              e.preventDefault();
              e.stopPropagation();
              tocFilter = '';
            }
          }}
        />
        {#if tocFilter}
          <button
            type="button"
            class="toc-filter-clear"
            aria-label="清空目录筛选"
            onclick={() => (tocFilter = '')}
          >
            ×
          </button>
        {/if}
      </div>
      {#if tocFilter.trim()}
        <div class="toc-filter-meta">匹配 {filteredToc.length} / {toc.length}</div>
      {/if}
    {/if}

    <div class="toc-scroll" bind:this={scrollEl}>
      {#if toc.length === 0}
        <p class="toc-empty">当前文档没有标题。</p>
      {:else if filteredToc.length > 0}
        <ul class="toc-list">
          {#each filteredToc as item, idx (`${item.sectionIndex ?? 'doc'}-${item.id}-${idx}`)}
            <li>
              <button
                type="button"
                class="toc-item"
                class:active={activeHeadingId === item.id ||
                  (activeHeadingId === null &&
                    activeSectionIndex !== null &&
                    item.sectionIndex === activeSectionIndex)}
                data-toc-id={item.id}
                style={`padding-left: ${10 + Math.max(0, item.level - 1) * 11}px`}
                onclick={() => onJump(item)}
                title={item.sectionIndex != null
                  ? `${item.title} (第 ${item.sectionIndex + 1} 章/节)`
                  : `${item.title} (line ${item.line})`}
              >
                <span class="toc-text">{item.title}</span>
              </button>
            </li>
          {/each}
        </ul>
      {:else}
        <p class="toc-empty">未找到匹配的目录项。</p>
      {/if}
    </div>

    {#if documentPath}
      <section class="backlinks-dock" aria-label="反向链接">
        <button
          type="button"
          class="backlinks-toggle"
          aria-expanded={backlinksExpanded}
          onclick={() => (backlinksExpanded = !backlinksExpanded)}
        >
          <span>反链</span>
          <span class="bl-meta">
            {#if backlinksLoading}
              扫描中…
            {:else}
              {backlinks.length}
            {/if}
            <span class="bl-caret">{backlinksExpanded ? '▾' : '▸'}</span>
          </span>
        </button>
        {#if backlinksExpanded}
          <div class="backlinks-list">
            {#if backlinksLoading && backlinks.length === 0}
              <p class="bl-empty">正在检索引用文档…</p>
            {:else if backlinks.length === 0}
              <p class="bl-empty">暂无其他文档引用此篇。</p>
            {:else}
              {#each backlinks as entry, bIdx (`${entry.sourcePath}:${entry.line}:${bIdx}`)}
                <button
                  type="button"
                  class="bl-item"
                  onclick={() => onOpenBacklink?.(entry)}
                  title={`${entry.relativePath}:${entry.line}`}
                >
                  <div class="bl-item-head">
                    <span class="bl-title">{entry.sourceTitle}</span>
                    <span class="bl-badge">{entry.linkKind === 'wikilink' ? '双链' : '引用'}</span>
                  </div>
                  <div class="bl-path">{entry.relativePath}:{entry.line}</div>
                  {#if entry.snippet}
                    <div class="bl-snippet">{entry.snippet}</div>
                  {/if}
                </button>
              {/each}
            {/if}
          </div>
        {/if}
      </section>
    {/if}
  {/if}
</aside>

<style>
  .toc-sidebar {
    width: 232px;
    flex-shrink: 0;
    background: var(--surface-sidebar-bg, var(--bg-sidebar));
    border: none;
    border-radius: 0;
    box-shadow: none;
    margin: 0;
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow: hidden;
  }

  .toc-sidebar.overlay {
    position: absolute;
    top: 0;
    bottom: 0;
    right: 0;
    margin: 0;
    border-radius: 14px 0 0 14px;
    border: none;
    z-index: 40;
    background: var(--bg-sidebar);
    box-shadow: -10px 0 28px rgba(0, 0, 0, 0.18);
  }

  .toc-header {
    height: 40px;
    padding: 0 10px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    letter-spacing: 0.01em;
    color: var(--text-muted);
    background: transparent;
    border-bottom: none;
    flex-shrink: 0;
  }

  .tab-group {
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 999px;
    background: var(--bg-pill);
    border: none;
  }

  .tab-btn {
    height: 23px;
    padding: 0 7px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(11px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    white-space: nowrap;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .tab-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .tab-btn.active {
    background: var(--bg-seg-active, var(--bg-paper));
    color: var(--text-primary);
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.08);
    font-weight: 600;
  }

  .header-actions {
    display: flex;
    align-items: center;
    gap: 6px;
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

  .count {
    font-size: calc(11px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-muted);
  }

  .toc-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 2px 0 10px;
  }

  .toc-list {
    list-style: none;
    margin: 0 0 0 10px;
    padding: 0;
    border-left: 1px solid var(--border-hairline);
  }

  .toc-item {
    width: calc(100% - 10px);
    margin: 1px 6px 1px 4px;
    border: none;
    border-radius: 9px;
    background: transparent;
    text-align: left;
    cursor: pointer;
    padding: 5px 10px;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    line-height: 1.45;
    color: var(--text-secondary);
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .toc-item:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .toc-item.active {
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 500;
    box-shadow: inset 2.5px 0 0 var(--text-accent);
  }

  .toc-text {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .toc-empty {
    margin: 14px 12px;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .toc-filter-wrap {
    position: relative;
    padding: 2px 8px 6px;
    flex-shrink: 0;
  }

  .toc-filter-input {
    width: 100%;
    height: 28px;
    padding: 0 24px 0 10px;
    border: 1px solid var(--border-hairline);
    border-radius: 999px;
    background: var(--bg-paper);
    color: var(--text-primary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    outline: none;
    box-sizing: border-box;
  }

  .toc-filter-input:focus {
    box-shadow: 0 0 0 1.5px var(--text-accent);
  }

  .toc-filter-clear {
    position: absolute;
    right: 12px;
    top: 4px;
    width: 22px;
    height: 22px;
    padding: 0;
    border: none;
    border-radius: 50%;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(13px * var(--ui-font-scale, 1));
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .toc-filter-clear:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .toc-filter-meta {
    padding: 0 12px 4px;
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    flex-shrink: 0;
  }

  .backlinks-dock {
    border-top: 1px solid color-mix(in srgb, var(--border-subtle) 65%, transparent);
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    max-height: 42%;
    min-height: 0;
  }

  .backlinks-toggle {
    height: 32px;
    padding: 0 12px;
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    display: flex;
    align-items: center;
    justify-content: space-between;
    cursor: pointer;
    flex-shrink: 0;
  }

  .backlinks-toggle:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .bl-meta {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: calc(11px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-muted);
  }

  .bl-caret {
    font-size: calc(10px * var(--ui-font-scale, 1));
  }

  .backlinks-list {
    overflow-y: auto;
    padding: 2px 6px 8px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .bl-empty {
    margin: 6px 8px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .bl-item {
    width: 100%;
    padding: 6px 8px;
    border: none;
    border-radius: 7px;
    background: transparent;
    text-align: left;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .bl-item:hover {
    background: var(--bg-hover);
  }

  .bl-item-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .bl-title {
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .bl-badge {
    padding: 1px 5px;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-muted);
    font-size: calc(10px * var(--ui-font-scale, 1));
    flex-shrink: 0;
  }

  .bl-path {
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .bl-snippet {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    line-height: 1.4;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
</style>
