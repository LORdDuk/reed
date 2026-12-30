<script lang="ts">
  import { androidReaderMetrics, type AndroidReaderMetrics } from '../androidBridge';
  import { progressPercent } from '../bookCatalog';
  import type { DocumentSectionInfo } from '../types';

  interface Props {
    enabled: boolean;
    title: string;
    heading?: string;
    section?: DocumentSectionInfo | null;
    progress: number;
    onMetrics: (value: AndroidReaderMetrics | null) => void;
  }

  let { enabled, title, heading, section, progress, onMetrics }: Props = $props();
  let now = $state(new Date());
  let battery = $state<number | null>(null);
  const time = $derived([now.getHours(), now.getMinutes()].map(n => String(n).padStart(2, '0')).join(':'));
  const chapter = $derived(section?.title?.trim() || heading?.trim() || title);
  const local = $derived(Number.isFinite(progress) ? Math.min(1, Math.max(0, progress)) : 0);
  const percent = $derived(progressPercent(section && section.total > 1
    ? (section.index + local) / section.total : local));

  // Gesture insets are needed even with the footer off. Only the visible clock polls.
  $effect(() => {
    const visible = enabled;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let revision = 0;
    function refresh() {
      const token = ++revision;
      clearTimeout(timer);
      if (document.hidden) return;
      if (visible) {
        now = new Date();
        timer = setTimeout(refresh, 60_000 - Date.now() % 60_000);
      }
      void androidReaderMetrics().then(metrics => {
        if (token !== revision) return;
        onMetrics(metrics);
        const value = metrics?.battery;
        battery = value != null && Number.isInteger(value) && value >= 0 && value <= 100 ? value : null;
      });
    }
    refresh();
    window.addEventListener('resize', refresh);
    document.addEventListener('visibilitychange', refresh);
    return () => {
      revision++;
      clearTimeout(timer);
      window.removeEventListener('resize', refresh);
      document.removeEventListener('visibilitychange', refresh);
    };
  });
</script>

{#if enabled}
  <footer class="reading-status" aria-label="阅读状态栏">
    <span class="chapter" title={chapter}>{chapter}</span>
    <span aria-label={`全书进度 ${percent}%`}>{percent}%</span>
    <time datetime={time}>{time}</time>
    {#if battery !== null}
      <span class="battery" aria-label={`剩余电量 ${battery}%`}>
        <svg viewBox="0 0 22 12" width="19" height="11" aria-hidden="true">
          <rect x="0.75" y="0.75" width="18" height="10.5" rx="2.5" stroke="currentColor" fill="none" />
          <rect x="2.5" y="2.5" width={14.5 * battery / 100} height="7" rx="1" fill="currentColor" />
          <path d="M20.5 4v4" stroke="currentColor" stroke-width="1.5" />
        </svg>
        {battery}%
      </span>
    {/if}
  </footer>
{/if}

<style>
  .reading-status {
    flex: none;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 2px max(14px, env(safe-area-inset-right, 0px)) 4px max(14px, env(safe-area-inset-left, 0px));
    color: var(--text-muted);
    font-size: calc(11px * var(--ui-font-scale, 1));
    line-height: 16px;
    font-variant-numeric: tabular-nums;
    user-select: none;
    white-space: nowrap;
  }
  .chapter {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .battery { display: inline-flex; align-items: center; gap: 4px; }
  @media print { .reading-status { display: none; } }
</style>
