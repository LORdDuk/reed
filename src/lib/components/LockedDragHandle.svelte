<script lang="ts">
  import { setLockOverlayInteractive } from '../api';
  import type { WindowModePatch, WindowModeSnapshot } from '../types';
  import { startWindowDragging } from '../window';
  import WindowModePopover from './WindowModePopover.svelte';

  interface Props {
    windowMode: WindowModeSnapshot;
    onPreviewPatch: (patch: WindowModePatch) => void;
    onCommitPatch: (patch: WindowModePatch, persistRelaxed?: boolean) => void;
    onResetWindowMode: () => void;
    onUnlock: () => void;
  }

  let {
    windowMode,
    onPreviewPatch,
    onCommitPatch,
    onResetWindowMode,
    onUnlock,
  }: Props = $props();

  let popoverOpen = $state(false);
  let barEl = $state<HTMLDivElement | null>(null);
  let popoverWrap = $state<HTMLDivElement | null>(null);

  function handleGripMouseDown(event: MouseEvent) {
    if (event.button !== 0) return;
    event.preventDefault();
    void startWindowDragging();
  }

  $effect(() => {
    const active = popoverOpen;
    void setLockOverlayInteractive(active).catch(() => {});
    return () => {
      if (active) {
        void setLockOverlayInteractive(false).catch(() => {});
      }
    };
  });

  $effect(() => {
    if (!popoverOpen) return;

    const onDocDown = (event: MouseEvent) => {
      const target = event.target as Node;
      if (
        barEl &&
        !barEl.contains(target) &&
        !(target instanceof Element && target.closest('[data-popover-layer="window-mode"]'))
      ) {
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
</script>

<div
  class="locked-drag-handle"
  class:menu-open={popoverOpen}
  bind:this={barEl}
  role="toolbar"
  aria-label="锁定窗口移动与快捷菜单"
>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="lock-grip"
    data-tauri-drag-region=""
    data-tip="拖动移动窗口"
    data-tip-align="start"
    onmousedown={handleGripMouseDown}
  >
    <svg class="grip-dots" viewBox="0 0 12 12" aria-hidden="true">
      <circle cx="3.5" cy="3.2" r="0.95" />
      <circle cx="8.5" cy="3.2" r="0.95" />
      <circle cx="3.5" cy="6" r="0.95" />
      <circle cx="8.5" cy="6" r="0.95" />
      <circle cx="3.5" cy="8.8" r="0.95" />
      <circle cx="8.5" cy="8.8" r="0.95" />
    </svg>
    <span class="grip-label">移动</span>
  </div>

  <span class="handle-sep" aria-hidden="true"></span>

  <div class="handle-popover-wrap" bind:this={popoverWrap}>
    <button
      type="button"
      class="handle-btn"
      class:active={popoverOpen || windowMode.transparencyMode !== 'off'}
      data-tip="透明与窗口模式菜单"
      aria-label="透明与窗口模式菜单"
      aria-expanded={popoverOpen}
      onclick={() => (popoverOpen = !popoverOpen)}
    >
      <svg class="btn-icon" viewBox="0 0 16 16" aria-hidden="true">
        <rect x="2.2" y="2.8" width="8.4" height="8.4" rx="1.6" />
        <path d="M5.4 13.2h6.8a1.6 1.6 0 0 0 1.6-1.6V4.8" />
      </svg>
    </button>

    {#if popoverOpen}
      <WindowModePopover
        {windowMode}
        placement="bottom-center"
        {onPreviewPatch}
        {onCommitPatch}
        onReset={() => {
          popoverOpen = false;
          onResetWindowMode();
        }}
        onClose={() => (popoverOpen = false)}
      />
    {/if}
  </div>

  <button
    type="button"
    class="handle-btn"
    class:active={windowMode.alwaysOnTop}
    data-tip={windowMode.alwaysOnTop ? '取消置顶 (Alt+T)' : '窗口置顶 (Alt+T)'}
    aria-label={windowMode.alwaysOnTop ? '取消置顶' : '窗口置顶'}
    onclick={() => onCommitPatch({ alwaysOnTop: !windowMode.alwaysOnTop })}
  >
    <svg class="btn-icon" viewBox="0 0 16 16" aria-hidden="true">
      <path d="M6 2.8h4l-.6 4 2.1 2.2v1H4.5v-1l2.1-2.2z" />
      <path d="M8 10v3.5" />
    </svg>
  </button>

  <button
    type="button"
    class="handle-btn unlock-btn"
    data-tip="解除窗口锁定 (Ctrl+Alt+L)"
    data-tip-align="end"
    aria-label="解除窗口锁定"
    onclick={() => {
      popoverOpen = false;
      onUnlock();
    }}
  >
    <svg class="btn-icon" viewBox="0 0 16 16" aria-hidden="true">
      <path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" />
    </svg>
  </button>
</div>

<style>
  .locked-drag-handle {
    position: fixed;
    top: 6px;
    left: 50%;
    transform: translateX(-50%);
    width: 188px;
    height: 28px;
    z-index: 260;
    border-radius: 999px;
    background: var(--bg-paper);
    border: 1px solid color-mix(in srgb, var(--border-strong) 80%, transparent);
    box-shadow: var(--shadow-popover);
    display: inline-flex;
    align-items: center;
    padding: 0 5px 0 7px;
    gap: 3px;
    color: var(--text-primary);
    opacity: 0.44;
    user-select: none;
    transition: opacity 0.16s ease, box-shadow 0.16s ease;
  }

  .locked-drag-handle:hover,
  .locked-drag-handle:focus-within,
  .locked-drag-handle.menu-open {
    opacity: 0.98;
  }

  .lock-grip {
    flex: 1;
    height: 100%;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    cursor: grab;
    color: var(--text-secondary);
    font-size: calc(11px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .lock-grip:active {
    cursor: grabbing;
  }

  .grip-dots {
    width: 11px;
    height: 11px;
    fill: currentColor;
    flex-shrink: 0;
    pointer-events: none;
  }

  .grip-label {
    pointer-events: none;
    line-height: 1;
  }

  .handle-sep {
    width: 1px;
    height: 13px;
    margin: 0 2px;
    background: var(--border-subtle);
    flex-shrink: 0;
  }

  .handle-popover-wrap {
    position: relative;
    display: inline-flex;
  }

  .handle-btn {
    width: 24px;
    height: 22px;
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

  .handle-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .handle-btn.active {
    background: var(--bg-active);
    color: var(--text-accent);
  }

  .handle-btn.unlock-btn:hover {
    background: color-mix(in srgb, var(--window-close-hover) 14%, transparent);
    color: var(--window-close-hover);
  }

  .btn-icon {
    width: 13px;
    height: 13px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
