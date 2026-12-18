<script lang="ts">
  import type { TocItem } from '../types';

  interface Props {
    toc: TocItem[];
    activeHeadingId: string | null;
    activeSectionIndex?: number | null;
    overlay?: boolean;
    onClose?: () => void;
    onJump: (item: TocItem) => void;
  }

  let {
    toc,
    activeHeadingId,
    activeSectionIndex = null,
    overlay = false,
    onClose,
    onJump,
  }: Props = $props();

  let scrollEl = $state<HTMLDivElement | null>(null);

  $effect(() => {
    const id = activeHeadingId;
    if (!id || !scrollEl) return;
    const escaped = typeof CSS !== 'undefined' && typeof CSS.escape === 'function'
      ? CSS.escape(id)
      : id.replace(/"/g, '\\"');
    const activeBtn = scrollEl.querySelector(`[data-toc-id="${escaped}"]`) as HTMLElement | null;
    activeBtn?.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
  });
</script>

<aside class="toc-sidebar" class:overlay aria-label="文档目录">
  <div class="toc-header">
    <span>目录大纲</span>
    <div class="header-actions">
      <span class="count">{toc.length}</span>
      {#if overlay && onClose}
        <button type="button" class="close-btn" onclick={onClose} aria-label="关闭目录栏">
          <svg class="close-icon" viewBox="0 0 14 14" aria-hidden="true">
            <path d="M3.5 3.5l7 7M10.5 3.5l-7 7" />
          </svg>
        </button>
      {/if}
    </div>
  </div>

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
</aside>

<style>
  .toc-sidebar {
    width: 224px;
    flex-shrink: 0;
    background: color-mix(in srgb, var(--bg-app) 28%, var(--bg-paper));
    border-left: 1px solid color-mix(in srgb, var(--border-subtle) 70%, transparent);
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .toc-sidebar.overlay {
    position: absolute;
    top: 0;
    bottom: 0;
    right: 0;
    z-index: 40;
    background: var(--bg-sidebar);
    border-left: 1px solid var(--border-subtle);
    box-shadow: -8px 0 24px rgba(0, 0, 0, 0.16);
  }

  .toc-header {
    height: 34px;
    padding: 0 12px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11.5px;
    font-weight: 600;
    letter-spacing: 0.01em;
    color: var(--text-muted);
    flex-shrink: 0;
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
    box-shadow: inset 2px 0 0 var(--text-accent);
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
