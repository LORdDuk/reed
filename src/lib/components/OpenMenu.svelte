<script lang="ts">
  interface Props {
    samplesAvailable: boolean;
    disabled?: boolean;
    mobileMode?: boolean;
    placement?: 'bottom-start' | 'bottom-end';
    onOpenFile: () => void;
    onOpenFolder: () => void;
    onOpenSamples: () => void;
    onClose: () => void;
  }

  let {
    samplesAvailable,
    disabled = false,
    mobileMode = false,
    placement = 'bottom-start',
    onOpenFile,
    onOpenFolder,
    onOpenSamples,
    onClose,
  }: Props = $props();

  function trigger(action: () => void) {
    onClose();
    action();
  }
</script>

<div
  class="open-menu"
  class:bottom-end={placement === 'bottom-end'}
  role="menu"
  aria-label="打开文档选项"
>
  <button
    type="button"
    class="menu-item"
    role="menuitem"
    {disabled}
    onclick={() => trigger(onOpenFile)}
  >
    <span class="item-left">
      <svg class="menu-icon" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M4 2.5h5.2L12.5 5.8V13.5H4z" />
        <path d="M9 2.5v3.5h3.5" />
      </svg>
      <span>打开文件</span>
    </span>
    <span class="shortcut">Ctrl+O</span>
  </button>

  {#if !mobileMode}
    <button
      type="button"
      class="menu-item"
      role="menuitem"
      {disabled}
      onclick={() => trigger(onOpenFolder)}
    >
      <span class="item-left">
        <svg class="menu-icon" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M2.2 4.2h4.2l1.2 1.4h6.2v7.2H2.2z" />
        </svg>
        <span>打开文件夹</span>
      </span>
      <span class="shortcut">Ctrl+Shift+O</span>
    </button>
  {/if}

  {#if samplesAvailable}
    <div class="menu-divider" aria-hidden="true"></div>
    <button
      type="button"
      class="menu-item"
      role="menuitem"
      {disabled}
      onclick={() => trigger(onOpenSamples)}
    >
      <span class="item-left">
        <svg class="menu-icon" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M3 3.2h4.2c1 0 1.8.8 1.8 1.8v8c0-.7-.8-1.2-1.8-1.2H3z" />
          <path d="M13 3.2H8.8C7.8 3.2 7 4 7 5v8c0-.7.8-1.2 1.8-1.2H13z" />
        </svg>
        <span>内置示例文档</span>
      </span>
    </button>
  {/if}
</div>

<style>
  .open-menu {
    position: absolute;
    top: calc(100% + 6px);
    left: 0;
    min-width: 222px;
    padding: 5px;
    border-radius: 10px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-popover);
    display: flex;
    flex-direction: column;
    gap: 2px;
    z-index: 95;
  }

  .open-menu.bottom-end {
    left: auto;
    right: 0;
  }

  .menu-item {
    width: 100%;
    height: 32px;
    padding: 0 9px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-primary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    text-align: left;
    transition: background-color 0.12s ease;
  }

  .menu-item:not(:disabled):hover {
    background: var(--bg-hover);
  }

  .menu-item:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .item-left {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    white-space: nowrap;
  }

  .menu-icon {
    width: 14px;
    height: 14px;
    fill: none;
    stroke: var(--text-secondary);
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
    flex-shrink: 0;
  }

  .shortcut {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .menu-divider {
    height: 1px;
    margin: 3px 6px;
    background: var(--border-subtle);
  }
</style>
