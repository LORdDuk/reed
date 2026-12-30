<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { normalizePathKey } from '../pathKey';
  import { tick } from 'svelte';
  import {
    buildReadingHeatmap,
    computeReadingStreak,
    formatReadingDuration,
    getRecentDaysReadingSeconds,
    getTodayReadingSeconds,
    getTopDocumentReadingStats,
  } from '../readingStats';
  import type { ReadingStats } from '../types';

  interface Props {
    open: boolean;
    readingStats: ReadingStats | null;
    bookTitles?: Record<string, string>;
    onOpenBookPath?: (path: string) => void;
    onClose: () => void;
  }

  let {
    open,
    readingStats,
    bookTitles = {},
    onOpenBookPath,
    onClose,
  }: Props = $props();

  const todaySecs = $derived(getTodayReadingSeconds(readingStats));
  const weekSecs = $derived(getRecentDaysReadingSeconds(readingStats, 7));
  const totalSecs = $derived(readingStats?.totalSeconds ?? 0);
  const streak = $derived(computeReadingStreak(readingStats));
  const heatmapCells = $derived(buildReadingHeatmap(readingStats, 16));
  const topDocs = $derived(getTopDocumentReadingStats(readingStats, 10));
  const maxDocSecs = $derived(topDocs[0]?.seconds ?? 1);

  const normalizedBookTitles = $derived.by(() => {
    const map = new Map<string, string>();
    for (const [rawKey, title] of Object.entries(bookTitles)) {
      if (title?.trim()) {
        map.set(normalizePathKey(rawKey), title.trim());
      }
    }
    return map;
  });

  function resolveBookTitle(docPath: string): string {
    const key = normalizePathKey(docPath);
    const matched = normalizedBookTitles.get(key);
    if (matched) return matched;
    const parts = docPath.replace(/\\/g, '/').split('/');
    return parts[parts.length - 1] || docPath;
  }

  let dialogEl = $state<HTMLDivElement | null>(null);
  let closeBtnEl = $state<HTMLButtonElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;

  $effect(() => {
    if (!open) return;
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    void tick().then(() => {
      if (open) (closeBtnEl ?? dialogEl)?.focus();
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
</script>

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="rs-backdrop" data-modal-layer="reading-stats-modal" onclick={onClose}>
    <div
      bind:this={dialogEl}
      class="rs-modal"
      role="dialog"
      aria-modal="true"
      aria-label="阅读统计与热力图"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
    >
      <div class="rs-header">
        <div>
          <h2>阅读统计</h2>
          <p class="rs-sub">近 16 周阅读活跃度与书籍耗时排行（仅保存在本地）</p>
        </div>
        <button bind:this={closeBtnEl} type="button" class="rs-close" aria-label="关闭阅读统计" onclick={onClose}>
          ×
        </button>
      </div>

      <div class="rs-body">
        <div class="rs-kpis">
          <div class="rs-kpi">
            <span class="rs-kpi-label">今日阅读</span>
            <strong class="rs-kpi-value">{formatReadingDuration(todaySecs)}</strong>
          </div>
          <div class="rs-kpi">
            <span class="rs-kpi-label">近 7 天</span>
            <strong class="rs-kpi-value">{formatReadingDuration(weekSecs)}</strong>
          </div>
          <div class="rs-kpi">
            <span class="rs-kpi-label">累计时长</span>
            <strong class="rs-kpi-value">{formatReadingDuration(totalSecs)}</strong>
          </div>
          <div class="rs-kpi">
            <span class="rs-kpi-label">连续阅读</span>
            <strong class="rs-kpi-value">{streak.current} 天</strong>
            <span class="rs-kpi-hint">最长 {streak.longest} 天 · 活跃 {streak.activeDays} 天</span>
          </div>
        </div>

        <section class="rs-section">
          <div class="rs-section-head">
            <h3>阅读热力图</h3>
            <div class="rs-legend" aria-hidden="true">
              <span>少</span>
              {#each [0, 1, 2, 3, 4] as lvl (lvl)}
                <span class="rs-cell" data-level={lvl}></span>
              {/each}
              <span>多</span>
            </div>
          </div>
          <div class="rs-heatmap-wrap">
            <div class="rs-heatmap" role="img" aria-label="近 16 周每日阅读热力图">
              {#each heatmapCells as cell (cell.dateKey)}
                <span
                  class="rs-cell"
                  data-level={cell.level}
                  title={`${cell.dateKey} · ${formatReadingDuration(cell.seconds)}`}
                ></span>
              {/each}
            </div>
          </div>
        </section>

        <section class="rs-section">
          <h3>阅读耗时排行</h3>
          {#if topDocs.length === 0}
            <p class="rs-empty">暂无书籍阅读时长记录</p>
          {:else}
            <div class="rs-rank-list">
              {#each topDocs as entry (entry.path)}
                {@const pct = Math.max(4, Math.round((entry.seconds / maxDocSecs) * 100))}
                <button
                  type="button"
                  class="rs-rank-item"
                  title={entry.path}
                  onclick={() => onOpenBookPath?.(entry.path)}
                >
                  <div class="rs-rank-meta">
                    <span class="rs-rank-title">{resolveBookTitle(entry.path)}</span>
                    <span class="rs-rank-dur">{formatReadingDuration(entry.seconds)}</span>
                  </div>
                  <div class="rs-rank-track">
                    <div class="rs-rank-bar" style={`width:${pct}%`}></div>
                  </div>
                </button>
              {/each}
            </div>
          {/if}
        </section>
      </div>
    </div>
  </div>
{/if}

<style>
  .rs-backdrop {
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

  .rs-modal {
    width: min(640px, 100%);
    max-height: min(84vh, 720px);
    border-radius: 16px;
    background: var(--bg-paper);
    color: var(--text-primary);
    box-shadow: 0 24px 60px rgba(0, 0, 0, 0.28);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .rs-header {
    padding: 16px 20px 12px;
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    border-bottom: 1px solid var(--border-subtle);
  }

  .rs-header h2 {
    margin: 0;
    font-size: calc(16px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .rs-sub {
    margin: 2px 0 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .rs-close {
    width: 28px;
    height: 28px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(18px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .rs-close:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .rs-body {
    flex: 1;
    overflow-y: auto;
    padding: 16px 20px 20px;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .rs-kpis {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(120px, 1fr));
    gap: 10px;
  }

  .rs-kpi {
    padding: 10px 12px;
    border-radius: 12px;
    background: var(--bg-pill);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .rs-kpi-label {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .rs-kpi-value {
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 650;
  }

  .rs-kpi-hint {
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .rs-section h3 {
    margin: 0;
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .rs-section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 10px;
  }

  .rs-legend {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .rs-heatmap-wrap {
    overflow-x: auto;
    padding: 10px 12px;
    border-radius: 12px;
    border: 1px solid var(--border-subtle);
  }

  .rs-heatmap {
    display: grid;
    grid-template-rows: repeat(7, 12px);
    grid-auto-flow: column;
    grid-auto-columns: 12px;
    gap: 3px;
    width: max-content;
  }

  .rs-cell {
    display: inline-block;
    width: 12px;
    height: 12px;
    border-radius: 3px;
    background: var(--bg-pill);
  }

  .rs-cell[data-level='1'] {
    background: color-mix(in srgb, var(--text-accent) 28%, transparent);
  }

  .rs-cell[data-level='2'] {
    background: color-mix(in srgb, var(--text-accent) 50%, transparent);
  }

  .rs-cell[data-level='3'] {
    background: color-mix(in srgb, var(--text-accent) 74%, transparent);
  }

  .rs-cell[data-level='4'] {
    background: var(--text-accent);
  }

  .rs-empty {
    margin: 12px 0 0;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .rs-rank-list {
    margin-top: 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .rs-rank-item {
    width: 100%;
    padding: 8px 10px;
    border: none;
    border-radius: 10px;
    background: transparent;
    color: var(--text-primary);
    text-align: left;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .rs-rank-item:hover {
    background: var(--bg-hover);
  }

  .rs-rank-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
  }

  .rs-rank-title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rs-rank-dur {
    color: var(--text-muted);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    flex-shrink: 0;
  }

  .rs-rank-track {
    height: 4px;
    border-radius: 999px;
    background: var(--bg-pill);
    overflow: hidden;
  }

  .rs-rank-bar {
    height: 100%;
    border-radius: 999px;
    background: var(--text-accent);
  }

  @media (max-width: 640px) {
    .rs-backdrop {
      padding: 0;
      align-items: stretch;
    }

    .rs-modal {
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
