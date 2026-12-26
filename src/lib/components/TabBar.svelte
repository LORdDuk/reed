<script lang="ts">
  import { getFormatBadgeLabel } from '../formats';
  import type { OpenDocumentTab } from '../types';

  interface Props {
    tabs: OpenDocumentTab[];
    activePath: string | null;
    disabled?: boolean;
    onSelectTab: (path: string) => void;
    onCloseTab: (path: string) => void;
    onCloseOtherTabs?: (keepPath: string) => void;
  }

  let {
    tabs,
    activePath,
    disabled = false,
    onSelectTab,
    onCloseTab,
    onCloseOtherTabs,
  }: Props = $props();

  function samePath(a: string | null | undefined, b: string | null | undefined): boolean {
    if (!a || !b) return false;
    return a.replace(/\\/g, '/').toLowerCase() === b.replace(/\\/g, '/').toLowerCase();
  }
</script>

<div class="reed-tabbar" role="region" aria-label="文档标签栏">
  <div class="reed-tabbar-list" role="tablist" aria-label="已打开文档标签">
    {#each tabs as tab (tab.path)}
      {@const isActive = samePath(tab.path, activePath)}
      {@const badge = tab.format ? getFormatBadgeLabel(tab.format) : ''}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class="reed-tab"
        class:is-active={isActive}
        title={tab.title ? `${tab.title}\n${tab.path}` : tab.path}
        onauxclick={(e) => {
          if (e.button === 1 && !disabled) {
            e.preventDefault();
            onCloseTab(tab.path);
          }
        }}
      >
        <button
          type="button"
          role="tab"
          class="reed-tab-btn"
          aria-selected={isActive}
          {disabled}
          onclick={() => onSelectTab(tab.path)}
        >
          {#if badge}
            <span class="reed-tab-badge">{badge}</span>
          {/if}
          <span class="reed-tab-title">{tab.title || tab.fileName}</span>
        </button>
        <button
          type="button"
          class="reed-tab-close"
          aria-label={`关闭标签 ${tab.title || tab.fileName}`}
          {disabled}
          onclick={(e) => {
            e.stopPropagation();
            onCloseTab(tab.path);
          }}
        >
          ×
        </button>
      </div>
    {/each}
  </div>

  {#if tabs.length >= 3 && onCloseOtherTabs && activePath}
    <button
      type="button"
      class="reed-tab-others"
      {disabled}
      onclick={() => onCloseOtherTabs(activePath)}
    >
      关闭其他
    </button>
  {/if}
</div>

<style>
  .reed-tabbar {
    height: 34px;
    min-height: 34px;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 10px 6px;
    background: var(--surface-app-bg, var(--bg-app));
    border-bottom: none;
    flex-shrink: 0;
  }

  .reed-tabbar-list {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 4px;
    overflow-x: auto;
    scrollbar-width: none;
  }

  .reed-tabbar-list::-webkit-scrollbar {
    display: none;
  }

  .reed-tab {
    display: inline-flex;
    align-items: center;
    max-width: 224px;
    min-width: 74px;
    height: 26px;
    border-radius: 999px;
    background: transparent;
    border: 1px solid transparent;
    color: var(--text-secondary);
    transition: background 0.14s ease, color 0.14s ease, border-color 0.14s ease, box-shadow 0.14s ease;
    flex-shrink: 0;
  }

  .reed-tab:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .reed-tab.is-active {
    background: var(--bg-paper);
    border-color: var(--border-hairline);
    color: var(--text-primary);
    box-shadow: var(--shadow-sm);
  }

  .reed-tab-btn {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: none;
    background: transparent;
    color: inherit;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 0 4px 0 8px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
    text-align: left;
  }

  .reed-tab.is-active .reed-tab-btn {
    font-weight: 560;
  }

  .reed-tab-badge {
    font-size: 9.5px;
    line-height: 1;
    padding: 2px 5px;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-muted);
    flex-shrink: 0;
    text-transform: uppercase;
  }

  .reed-tab.is-active .reed-tab-badge {
    color: var(--text-accent);
    background: var(--bg-active);
  }

  .reed-tab-title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .reed-tab-close {
    width: 18px;
    height: 18px;
    margin-right: 3px;
    padding: 0;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text-muted);
    font-size: 13px;
    line-height: 1;
    cursor: pointer;
    flex-shrink: 0;
  }

  .reed-tab-close:hover {
    background: var(--bg-pill-hover);
    color: var(--text-primary);
  }

  .reed-tab-others {
    height: 22px;
    padding: 0 8px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(11px * var(--ui-font-scale, 1));
    cursor: pointer;
    white-space: nowrap;
    flex-shrink: 0;
  }

  .reed-tab-others:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }
</style>
