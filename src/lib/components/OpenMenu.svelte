<script lang="ts">
  interface Props {
    samplesAvailable: boolean;
    disabled?: boolean;
    mobileMode?: boolean;
    placement?: 'bottom-start' | 'bottom-end';
    onOpenFile: () => void;
    onOpenFolder: () => void;
    onOpenSamples: () => void;
    onOpenSources?: () => void;
    onImportFile?: () => void;
    onImportFolder?: () => void;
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
    onOpenSources,
    onImportFile,
    onImportFolder,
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
      <span>打开文件（直接阅读）</span>
    </span>
    <span class="shortcut">Ctrl+O</span>
  </button>

  {#if onImportFile || !mobileMode}
    <div class="menu-divider" aria-hidden="true"></div>
  {/if}

  {#if onOpenSources}
    <button type="button" class="menu-item" role="menuitem" {disabled} onclick={() => trigger(onOpenSources)}>
      <span class="item-left">
        <svg class="menu-icon" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6" /><path d="M2 8h12M8 2q-5 6 0 12q5-6 0-12" /></svg>
        <span>远程书库与订阅</span>
      </span>
    </button>
  {/if}

  {#if onImportFile}
    <button
      type="button"
      class="menu-item"
      role="menuitem"
      {disabled}
      onclick={() => trigger(onImportFile)}
    >
      <span class="item-left">
        <svg class="menu-icon" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M8 2.5v7" />
          <path d="M5.2 6.9L8 9.7l2.8-2.8" />
          <path d="M2.5 12.2v1.3h11v-1.3" />
        </svg>
        <span>导入文件到书架</span>
      </span>
      <span class="action-tag">导入</span>
    </button>
  {/if}

  <button
    type="button"
    class="menu-item"
    role="menuitem"
    {disabled}
    onclick={() => trigger(onImportFolder ?? onOpenFolder)}
  >
    <span class="item-left">
      <svg class="menu-icon" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M2.2 4.2h4.2l1.2 1.4h6.2v7.2H2.2z" />
      </svg>
      <span>{mobileMode ? '同步文件夹到书架' : '导入文件夹到书架'}</span>
    </span>
    <span class="action-tag">{mobileMode ? 'SAF' : '导入'}</span>
  </button>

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
        <span>使用指南</span>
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

  .action-tag {
    font-size: calc(10px * var(--ui-font-scale, 1));
    line-height: 1;
    padding: 3px 6px;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    white-space: nowrap;
  }

  .menu-divider {
    height: 1px;
    margin: 3px 6px;
    background: var(--border-subtle);
  }
</style>
