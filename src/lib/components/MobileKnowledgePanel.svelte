<script lang="ts">
  import {
    buildReadingHeatmap,
    computeReadingStreak,
    formatReadingDuration,
    getTodayReadingSeconds,
  } from '../readingStats';
  import type { ReadingStats } from '../types';

  interface Props {
    readingStats?: ReadingStats | null;
    shelfCount: number;
    disabled?: boolean;
    onOpenWorkspaceSearch: () => void;
    onOpenGlobalAnnotations: () => void;
    onOpenReadingStats: () => void;
  }

  let {
    readingStats = null,
    shelfCount,
    disabled = false,
    onOpenWorkspaceSearch,
    onOpenGlobalAnnotations,
    onOpenReadingStats,
  }: Props = $props();

  const todayLabel = $derived(formatReadingDuration(getTodayReadingSeconds(readingStats)));
  const totalLabel = $derived(formatReadingDuration(readingStats?.totalSeconds ?? 0));
  const streak = $derived(computeReadingStreak(readingStats));
  const heatmapCells = $derived(buildReadingHeatmap(readingStats, 12));
</script>

<section class="mobile-knowledge" aria-label="知识库与阅读统计">
  <header class="mk-header">
    <h1>知识</h1>
    <p>全文检索、全局批注与阅读轨迹</p>
  </header>

  <div class="mk-stats-row">
    <div class="mk-stat-card">
      <span class="mk-stat-label">今日阅读</span>
      <strong class="mk-stat-val">{todayLabel}</strong>
    </div>
    <div class="mk-stat-card">
      <span class="mk-stat-label">累计阅读</span>
      <strong class="mk-stat-val">{totalLabel}</strong>
    </div>
    <div class="mk-stat-card">
      <span class="mk-stat-label">书架文档</span>
      <strong class="mk-stat-val">{shelfCount}</strong>
    </div>
  </div>

  <button
    type="button"
    class="mk-heatmap-card"
    {disabled}
    aria-label="12 周阅读热力图"
    onclick={onOpenReadingStats}
  >
    <div class="mk-heatmap-head">
      <span class="mk-heatmap-title">阅读热力图</span>
      <span class="mk-heatmap-streak">
        {streak.current > 0 ? `连续 ${streak.current} 天` : '查看详情 ›'}
      </span>
    </div>
    <div class="mk-heatmap-grid" aria-hidden="true">
      {#each heatmapCells as cell (cell.dateKey)}
        <span class={`mk-cell lvl-${cell.level}`}></span>
      {/each}
    </div>
    <div class="mk-heatmap-legend" aria-hidden="true">
      <span>少</span>
      <span class="mk-legend-cell lvl-0"></span>
      <span class="mk-legend-cell lvl-1"></span>
      <span class="mk-legend-cell lvl-2"></span>
      <span class="mk-legend-cell lvl-3"></span>
      <span class="mk-legend-cell lvl-4"></span>
      <span>多</span>
    </div>
  </button>

  <div class="mk-bento-grid">
    <button
      type="button"
      class="mk-bento-tile"
      disabled={disabled || shelfCount === 0}
      aria-label="跨文档全文检索"
      onclick={onOpenWorkspaceSearch}
    >
      <div class="mk-entry-icon" aria-hidden="true">
        <svg viewBox="0 0 24 24">
          <path d="M4 6h12M4 11h8M4 16h6" />
          <circle cx="16.5" cy="15.5" r="3.5" />
          <path d="M19.2 18.2L21 20" />
        </svg>
      </div>
      <span class="mk-entry-title">跨文档检索</span>
      <span class="mk-entry-desc">检索书架全部格式正文</span>
    </button>

    <button
      type="button"
      class="mk-bento-tile"
      {disabled}
      aria-label="全局批注汇总"
      onclick={onOpenGlobalAnnotations}
    >
      <div class="mk-entry-icon is-dot" aria-hidden="true">
        <svg viewBox="0 0 24 24">
          <path d="M5 17.5l10.5-10.5 2.5 2.5L7.5 20H5v-2.5z" />
          <path d="M4 21h16" />
        </svg>
      </div>
      <span class="mk-entry-title">全局批注</span>
      <span class="mk-entry-desc">汇总高亮并导出 MD</span>
    </button>
  </div>
</section>

<style>
  .mobile-knowledge {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    background: var(--bg-app);
    padding: calc(env(safe-area-inset-top, 0px) + 18px) 16px
      calc(env(safe-area-inset-bottom, 0px) + 96px);
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .mk-header h1 {
    margin: 0;
    font-family: var(--display-font-family, inherit);
    font-size: calc(24px * var(--ui-font-scale, 1));
    font-weight: 700;
    color: var(--text-primary);
  }

  .mk-header p {
    margin: 4px 0 0;
    font-size: calc(13px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .mk-stats-row {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 10px;
  }

  .mk-stat-card {
    background: var(--bg-paper);
    border: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-sm);
    border-radius: 16px;
    padding: 12px 10px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .mk-stat-label {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .mk-stat-val {
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 700;
    color: var(--text-primary);
    font-variant-numeric: tabular-nums;
  }

  .mk-heatmap-card {
    width: 100%;
    border: 1px solid var(--border-hairline);
    border-radius: 18px;
    background: var(--bg-paper);
    box-shadow: var(--shadow-card);
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    text-align: left;
    color: var(--text-primary);
  }

  .mk-heatmap-card:disabled {
    opacity: 0.48;
  }

  .mk-heatmap-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .mk-heatmap-title {
    font-size: calc(13.5px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .mk-heatmap-streak {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .mk-heatmap-grid {
    display: grid;
    grid-template-rows: repeat(7, 1fr);
    grid-auto-flow: column;
    gap: 4px;
  }

  .mk-cell {
    aspect-ratio: 1 / 1;
    border-radius: 3px;
    background: var(--bg-elevated);
  }

  .mk-heatmap-legend {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 4px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .mk-legend-cell {
    width: 10px;
    height: 10px;
    border-radius: 2px;
    background: var(--bg-elevated);
  }

  .mk-cell.lvl-1,
  .mk-legend-cell.lvl-1 {
    background: color-mix(in srgb, var(--text-accent) 26%, var(--bg-elevated));
  }

  .mk-cell.lvl-2,
  .mk-legend-cell.lvl-2 {
    background: color-mix(in srgb, var(--text-accent) 48%, var(--bg-elevated));
  }

  .mk-cell.lvl-3,
  .mk-legend-cell.lvl-3 {
    background: color-mix(in srgb, var(--text-accent) 72%, var(--bg-elevated));
  }

  .mk-cell.lvl-4,
  .mk-legend-cell.lvl-4 {
    background: var(--text-accent);
  }

  .mk-bento-grid {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 10px;
  }

  .mk-bento-tile {
    border: 1px solid var(--border-hairline);
    border-radius: 18px;
    background: var(--bg-paper);
    box-shadow: var(--shadow-card);
    color: var(--text-primary);
    padding: 15px 14px;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
    text-align: left;
  }

  .mk-bento-tile:disabled {
    opacity: 0.48;
  }

  .mk-entry-icon {
    width: 38px;
    height: 38px;
    border-radius: 12px;
    background: var(--bg-active);
    color: var(--text-accent);
    display: flex;
    align-items: center;
    justify-content: center;
    margin-bottom: 4px;
  }

  .mk-entry-icon.is-dot {
    background: color-mix(in srgb, var(--brand-dot, #c86a3b) 14%, transparent);
    color: var(--brand-dot, #c86a3b);
  }

  .mk-entry-icon svg {
    width: 19px;
    height: 19px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .mk-entry-title {
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .mk-entry-desc {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    line-height: 1.4;
  }
</style>
