<script lang="ts">
  import AnnotationsPanel from './AnnotationsPanel.svelte';
  import type { Annotation, DocumentFormat, HighlightColor, TocItem } from '../types';

  interface Props {
    toc: TocItem[];
    activeHeadingId: string | null;
    activeSectionIndex?: number | null;
    activeTab?: 'toc' | 'annotations';
    documentPath?: string | null;
    documentFormat?: DocumentFormat;
    currentPdfPage?: number;
    annotations?: Annotation[];
    activeAnnotationId?: string | null;
    orphanedAnnotationIds?: Set<string>;
    exportBusy?: boolean;
    overlay?: boolean;
    onClose?: () => void;
    onChangeTab?: (tab: 'toc' | 'annotations') => void;
    onJump: (item: TocItem) => void;
    onJumpAnnotation?: (ann: Annotation) => void;
    onUpdateAnnotation?: (id: string, color: HighlightColor | null, note: string | null) => void;
    onDeleteAnnotation?: (id: string) => void;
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
    activeAnnotationId = null,
    orphanedAnnotationIds = new Set<string>(),
    exportBusy = false,
    overlay = false,
    onClose,
    onChangeTab,
    onJump,
    onJumpAnnotation,
    onUpdateAnnotation,
    onDeleteAnnotation,
    onCreatePdfPageNote,
    onCopyAnnotationsMarkdown,
    onSaveAnnotationsMarkdown,
  }: Props = $props();

  let scrollEl = $state<HTMLDivElement | null>(null);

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
      onJump={(ann) => onJumpAnnotation?.(ann)}
      onUpdate={(id, color, note) => onUpdateAnnotation?.(id, color, note)}
      onDelete={(id) => onDeleteAnnotation?.(id)}
      {onCreatePdfPageNote}
      onCopyMarkdown={() => onCopyAnnotationsMarkdown?.()}
      onSaveMarkdown={() => onSaveAnnotationsMarkdown?.()}
    />
  {:else}
    <div class="toc-scroll" bind:this={scrollEl}>
      {#if toc.length > 0}
        <ul class="toc-list">
          {#each toc as item, idx (`${item.sectionIndex ?? 'doc'}-${item.id}-${idx}`)}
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
        <p class="toc-empty">当前文档没有标题。</p>
      {/if}
    </div>
  {/if}
</aside>

<style>
  .toc-sidebar {
    width: 232px;
    flex-shrink: 0;
    background: var(--surface-sidebar-bg, var(--bg-sidebar));
    border: 1px solid var(--border-panel);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow-panel);
    margin: 0 8px 8px 0;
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
    border-radius: var(--radius-panel) 0 0 var(--radius-panel);
    border-right: none;
    z-index: 40;
    background: var(--bg-sidebar);
    border-left: 1px solid var(--border-panel);
    box-shadow: -8px 0 24px rgba(0, 0, 0, 0.16);
  }

  .toc-header {
    height: 38px;
    padding: 0 8px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11.5px;
    font-weight: 600;
    letter-spacing: 0.01em;
    color: var(--text-muted);
    background: var(--surface-section-bar, var(--bg-section-bar));
    border-bottom: 1px solid var(--border-subtle);
    flex-shrink: 0;
  }

  .tab-group {
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 7px;
    background: color-mix(in srgb, var(--bg-app) 55%, transparent);
    border: 1px solid color-mix(in srgb, var(--border-subtle) 85%, transparent);
  }

  .tab-btn {
    height: 23px;
    padding: 0 9px;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--text-muted);
    font-size: 11.5px;
    font-weight: 500;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .tab-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .tab-btn.active {
    background: var(--bg-paper);
    color: var(--text-accent);
    box-shadow: var(--shadow-sm);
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
    font-size: 11px;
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
    margin: 0;
    padding: 0;
  }

  .toc-item {
    width: calc(100% - 12px);
    margin: 1px 6px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    text-align: left;
    cursor: pointer;
    padding: 5px 10px;
    font-size: 12.5px;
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
    font-size: 12.5px;
    color: var(--text-muted);
  }
</style>
