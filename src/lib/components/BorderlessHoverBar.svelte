<script lang="ts">
  import WindowModePopover from './WindowModePopover.svelte';
  import type { WindowModePatch, WindowModeSnapshot } from '../types';

  interface Props {
    title: string;
    progress: number;
    hasDocument: boolean;
    windowMode: WindowModeSnapshot;
    autoScrollActive?: boolean;
    onToggleAutoScroll?: () => void;
    onPreviewPatch: (patch: WindowModePatch) => void;
    onCommitPatch: (patch: WindowModePatch, persistRelaxed?: boolean) => void;
    onResetWindowMode: () => void;
  }

  let {
    title,
    progress,
    hasDocument,
    windowMode,
    autoScrollActive = false,
    onToggleAutoScroll,
    onPreviewPatch,
    onCommitPatch,
    onResetWindowMode,
  }: Props = $props();

  let hovered = $state(false);
  let focusWithin = $state(false);
  let popoverOpen = $state(false);
  let hideTimer: ReturnType<typeof setTimeout> | null = null;
  let popoverWrap = $state<HTMLDivElement | null>(null);

  const visible = $derived(hovered || focusWithin || popoverOpen);
  const progressPercent = $derived(Math.round(Math.min(1, Math.max(0, progress)) * 100));

  function clearHideTimer() {
    if (hideTimer) {
      clearTimeout(hideTimer);
      hideTimer = null;
    }
  }

  function handlePointerEnter() {
    clearHideTimer();
    hovered = true;
  }

  function handlePointerLeave() {
    clearHideTimer();
    hideTimer = setTimeout(() => {
      hideTimer = null;
      hovered = false;
    }, 450);
  }

  $effect(() => {
    if (!popoverOpen) return;
    const onDocDown = (event: MouseEvent) => {
      if (popoverWrap && !popoverWrap.contains(event.target as Node)) {
        popoverOpen = false;
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Escape') {
        if (document.querySelector('[role="dialog"][aria-modal="true"]') !== null) return;
        event.preventDefault();
        event.stopImmediatePropagation();
        popoverOpen = false;
      }
    };
    window.addEventListener('mousedown', onDocDown);
    window.addEventListener('keydown', onKeyDown, true);
    return () => {
      window.removeEventListener('mousedown', onDocDown);
      window.removeEventListener('keydown', onKeyDown, true);
    };
  });

  $effect(() => {
    return () => clearHideTimer();
  });
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="borderless-hover-zone"
  class:visible
  onmouseenter={handlePointerEnter}
  onmouseleave={handlePointerLeave}
  onfocusin={() => {
    clearHideTimer();
    focusWithin = true;
  }}
  onfocusout={(event) => {
    const next = event.relatedTarget as Node | null;
    if (!(event.currentTarget as HTMLElement).contains(next)) {
      focusWithin = false;
    }
  }}
>
  <div class="hover-pill" role="toolbar" aria-label="无边框阅读悬浮控制条">
    <div
      class="drag-grip"
      data-tauri-drag-region=""
      data-tip="拖动移动窗口"
      data-tip-align="start"
    >
      <svg class="grip-icon" viewBox="0 0 12 12" aria-hidden="true">
        <circle cx="3.5" cy="3.5" r="0.9" />
        <circle cx="8.5" cy="3.5" r="0.9" />
        <circle cx="3.5" cy="6" r="0.9" />
        <circle cx="8.5" cy="6" r="0.9" />
        <circle cx="3.5" cy="8.5" r="0.9" />
        <circle cx="8.5" cy="8.5" r="0.9" />
      </svg>
    </div>

    <span
      class="pill-title"
      data-tauri-drag-region=""
      title={title || '留白 · Reed'}
    >
      {title || '留白 · Reed'}
    </span>
    {#if hasDocument}
      <span class="pill-progress">{progressPercent}%</span>
    {/if}

    <span class="pill-sep" aria-hidden="true"></span>

    {#if hasDocument && onToggleAutoScroll}
      <button
        type="button"
        class="pill-btn"
        class:active={autoScrollActive}
        data-tip={autoScrollActive ? '暂停自动滚屏 (Alt+S)' : '开启自动滚屏 (Alt+S)'}
        aria-label={autoScrollActive ? '暂停自动滚屏' : '开启自动滚屏'}
        onclick={onToggleAutoScroll}
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          {#if autoScrollActive}
            <rect x="4.5" y="3.5" width="2.4" height="9" rx="0.7" fill="currentColor" stroke="none" />
            <rect x="9.1" y="3.5" width="2.4" height="9" rx="0.7" fill="currentColor" stroke="none" />
          {:else}
            <path d="M5.5 3.8L12 8l-6.5 4.2z" fill="currentColor" stroke="none" />
          {/if}
        </svg>
      </button>
    {/if}

    <div class="pill-popover-wrap" bind:this={popoverWrap}>
      <button
        type="button"
        class="pill-btn"
        class:active={popoverOpen || windowMode.transparencyMode !== 'off'}
        data-tip="透明与窗口模式设置"
        aria-label="透明与窗口模式设置"
        aria-expanded={popoverOpen}
        onclick={() => (popoverOpen = !popoverOpen)}
      >
        <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
          <rect x="2.2" y="2.8" width="8.4" height="8.4" rx="1.6" />
          <path d="M5.4 13.2h6.8a1.6 1.6 0 0 0 1.6-1.6V4.8" />
        </svg>
      </button>

      {#if popoverOpen}
        <WindowModePopover
          {windowMode}
          placement="bottom-end"
          {onPreviewPatch}
          {onCommitPatch}
          onReset={onResetWindowMode}
          onClose={() => (popoverOpen = false)}
        />
      {/if}
    </div>

    <button
      type="button"
      class="pill-btn"
      class:active={windowMode.alwaysOnTop}
      data-tip={windowMode.alwaysOnTop ? '取消置顶 (Alt+T)' : '窗口置顶 (Alt+T)'}
      aria-label={windowMode.alwaysOnTop ? '取消置顶' : '窗口置顶'}
      onclick={() => onCommitPatch({ alwaysOnTop: !windowMode.alwaysOnTop })}
    >
      <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M6 2.8h4l-.6 4 2.1 2.2v1H4.5v-1l2.1-2.2z" />
        <path d="M8 10v3.5" />
      </svg>
    </button>

    <button
      type="button"
      class="pill-btn"
      data-tip="锁定窗口 (Ctrl+Alt+L)"
      data-tip-align="end"
      aria-label="锁定窗口"
      onclick={() => onCommitPatch({ windowLocked: true })}
    >
      <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M2.6 8s2.1-4.2 5.4-4.2S13.4 8 13.4 8s-2.1 4.2-5.4 4.2S2.6 8 2.6 8z" />
        <circle cx="8" cy="8" r="1.5" />
        <path d="M3 13L13 3" />
      </svg>
    </button>

    <button
      type="button"
      class="pill-btn exit-btn"
      data-tip="退出无边框模式 (Alt+B / Esc)"
      data-tip-align="end"
      aria-label="退出无边框模式"
      onclick={() => onCommitPatch({ borderless: false })}
    >
      <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" />
      </svg>
    </button>
  </div>
</div>

<style>
  .borderless-hover-zone {
    position: fixed;
    top: 0;
    left: 0;
    right: 0;
    height: 18px;
    z-index: 120;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding-top: 6px;
    pointer-events: auto;
  }

  .hover-pill {
    max-width: calc(100vw - 16px);
    height: 32px;
    padding: 0 6px 0 8px;
    border-radius: 999px;
    background: var(--bg-paper);
    border: 1px solid var(--border-panel);
    box-shadow: var(--shadow-popover);
    display: inline-flex;
    align-items: center;
    gap: 3px;
    color: var(--text-primary);
    opacity: 0;
    transform: translateY(-10px);
    pointer-events: none;
    transition: opacity 0.16s ease, transform 0.16s ease;
    user-select: none;
  }

  .borderless-hover-zone.visible .hover-pill {
    opacity: 0.98;
    transform: translateY(0);
    pointer-events: auto;
  }

  .drag-grip {
    width: 18px;
    height: 22px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--text-muted);
    cursor: grab;
    flex-shrink: 0;
  }

  .grip-icon {
    width: 11px;
    height: 11px;
    fill: currentColor;
    pointer-events: none;
  }

  .pill-title {
    max-width: 140px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-primary);
    padding: 0 2px;
  }

  .pill-progress {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    padding-right: 2px;
    flex-shrink: 0;
  }

  .pill-sep {
    width: 1px;
    height: 14px;
    margin: 0 2px;
    background: var(--border-subtle);
    flex-shrink: 0;
  }

  .pill-popover-wrap {
    position: relative;
  }

  .pill-btn {
    width: 24px;
    height: 24px;
    padding: 0;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .pill-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .pill-btn.active {
    background: var(--bg-active);
    color: var(--text-accent);
  }

  .pill-btn.exit-btn:hover {
    background: color-mix(in srgb, var(--window-close-hover) 14%, transparent);
    color: var(--window-close-hover);
  }

  .icon {
    width: 13.5px;
    height: 13.5px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
