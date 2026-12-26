<script lang="ts">
  import { formatReadingDuration, getTodayReadingSeconds } from '../readingStats';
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

  <div class="mk-list">
    <button
      type="button"
      class="mk-entry"
      disabled={disabled || shelfCount === 0}
      onclick={onOpenWorkspaceSearch}
    >
      <div class="mk-entry-icon" aria-hidden="true">
        <svg viewBox="0 0 24 24">
          <path d="M4 6h12M4 11h8M4 16h6" />
          <circle cx="16.5" cy="15.5" r="3.5" />
          <path d="M19.2 18.2L21 20" />
        </svg>
      </div>
      <div class="mk-entry-copy">
        <span class="mk-entry-title">跨文档全文检索</span>
        <span class="mk-entry-desc">检索书架所有 Markdown、Office、电子书与 PDF 正文</span>
      </div>
      <span class="mk-chevron" aria-hidden="true">›</span>
    </button>

    <button
      type="button"
      class="mk-entry"
      {disabled}
      onclick={onOpenGlobalAnnotations}
    >
      <div class="mk-entry-icon" aria-hidden="true">
        <svg viewBox="0 0 24 24">
          <path d="M5 17.5l10.5-10.5 2.5 2.5L7.5 20H5v-2.5z" />
          <path d="M4 21h16" />
        </svg>
      </div>
      <div class="mk-entry-copy">
        <span class="mk-entry-title">全局批注汇总</span>
        <span class="mk-entry-desc">按颜色或关键词浏览全部高亮笔记，支持导出 Markdown</span>
      </div>
      <span class="mk-chevron" aria-hidden="true">›</span>
    </button>

    <button
      type="button"
      class="mk-entry"
      {disabled}
      onclick={onOpenReadingStats}
    >
      <div class="mk-entry-icon" aria-hidden="true">
        <svg viewBox="0 0 24 24">
          <path d="M4 19h16M7 16V10M12 16V6M17 16v-4" />
        </svg>
      </div>
      <div class="mk-entry-copy">
        <span class="mk-entry-title">16 周阅读热力图</span>
        <span class="mk-entry-desc">查看每日阅读活跃度与书籍耗时排行</span>
      </div>
      <span class="mk-chevron" aria-hidden="true">›</span>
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
      calc(env(safe-area-inset-bottom, 0px) + 84px);
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .mk-header h1 {
    margin: 0;
    font-size: calc(22px * var(--ui-font-scale, 1));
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
    border: 1px solid var(--border-subtle);
    border-radius: 14px;
    padding: 12px 10px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .mk-stat-label {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .mk-stat-val {
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 700;
    color: var(--text-primary);
    font-variant-numeric: tabular-nums;
  }

  .mk-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .mk-entry {
    width: 100%;
    border: 1px solid var(--border-subtle);
    border-radius: 16px;
    background: var(--bg-paper);
    color: var(--text-primary);
    padding: 14px;
    display: flex;
    align-items: center;
    gap: 12px;
    text-align: left;
    min-height: 68px;
  }

  .mk-entry:disabled {
    opacity: 0.5;
  }

  .mk-entry-icon {
    width: 40px;
    height: 40px;
    border-radius: 12px;
    background: var(--bg-pill);
    color: var(--text-accent);
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .mk-entry-icon svg {
    width: 20px;
    height: 20px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .mk-entry-copy {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .mk-entry-title {
    font-size: calc(14.5px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .mk-entry-desc {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    line-height: 1.4;
  }

  .mk-chevron {
    font-size: 20px;
    color: var(--text-muted);
    flex-shrink: 0;
  }
</style>
