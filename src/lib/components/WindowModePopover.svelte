<script lang="ts">
  import type { TransparencyMode, WindowModePatch, WindowModeSnapshot } from '../types';
  import {
    MAX_BACKGROUND_OPACITY,
    MAX_FULL_OPACITY,
    MIN_BACKGROUND_OPACITY,
    MIN_FULL_OPACITY,
    clampBackgroundOpacity,
    clampFullOpacity,
  } from '../windowMode';

  interface Props {
    windowMode: WindowModeSnapshot;
    placement?: 'bottom-end' | 'top-end' | 'bottom-center';
    disabled?: boolean;
    onPreviewPatch: (patch: WindowModePatch) => void;
    onCommitPatch: (patch: WindowModePatch, persistRelaxed?: boolean) => void;
    onReset: () => void;
    onClose?: () => void;
  }

  let {
    windowMode,
    placement = 'bottom-end',
    disabled = false,
    onPreviewPatch,
    onCommitPatch,
    onReset,
    onClose,
  }: Props = $props();

  const transparencyOptions: { value: TransparencyMode; label: string }[] = [
    { value: 'off', label: '关闭' },
    { value: 'background', label: '背景透明' },
    { value: 'full', label: '全部透明' },
  ];

  const bgPresets = [
    { label: '0% 全透', value: 0 },
    { label: '25% 轻透', value: 25 },
    { label: '50% 半透', value: 50 },
    { label: '75% 微透', value: 75 },
  ];

  const fullPresets = [
    { label: '35% 轻透', value: 35 },
    { label: '65% 半透', value: 65 },
    { label: '85% 微透', value: 85 },
  ];

  let sliderCommitTimer: ReturnType<typeof setTimeout> | null = null;

  function scheduleRelaxedCommit(patch: WindowModePatch) {
    if (sliderCommitTimer) {
      clearTimeout(sliderCommitTimer);
    }
    sliderCommitTimer = setTimeout(() => {
      sliderCommitTimer = null;
      onCommitPatch(patch, true);
    }, 120);
  }

  function handleBgOpacityInput(event: Event) {
    const val = clampBackgroundOpacity(Number((event.currentTarget as HTMLInputElement).value));
    onPreviewPatch({ backgroundOpacity: val });
    scheduleRelaxedCommit({ backgroundOpacity: val });
  }

  function handleBgOpacityChange(event: Event) {
    if (sliderCommitTimer) {
      clearTimeout(sliderCommitTimer);
      sliderCommitTimer = null;
    }
    const val = clampBackgroundOpacity(Number((event.currentTarget as HTMLInputElement).value));
    onCommitPatch({ backgroundOpacity: val }, false);
  }

  function handleFullOpacityInput(event: Event) {
    const val = clampFullOpacity(Number((event.currentTarget as HTMLInputElement).value));
    onPreviewPatch({ fullOpacity: val });
    scheduleRelaxedCommit({ fullOpacity: val });
  }

  function handleFullOpacityChange(event: Event) {
    if (sliderCommitTimer) {
      clearTimeout(sliderCommitTimer);
      sliderCommitTimer = null;
    }
    const val = clampFullOpacity(Number((event.currentTarget as HTMLInputElement).value));
    onCommitPatch({ fullOpacity: val }, false);
  }

  $effect(() => {
    return () => {
      if (sliderCommitTimer) {
        clearTimeout(sliderCommitTimer);
        sliderCommitTimer = null;
      }
    };
  });
</script>

<div
  class="window-mode-popover"
  class:top-end={placement === 'top-end'}
  class:bottom-center={placement === 'bottom-center'}
  data-popover-layer="window-mode"
  role="dialog"
  aria-label="窗口与沉浸模式设置"
>
  <div class="wm-section">
    <span class="wm-section-title">沉浸与置顶</span>
    <div class="wm-toggle-row">
      <div class="wm-label-col">
        <span class="wm-label">无边框模式</span>
        <span class="wm-hint">隐藏顶栏与侧栏，可缩为悬浮小窗</span>
      </div>
      <button
        type="button"
        class="wm-switch-btn"
        class:active={windowMode.borderless}
        {disabled}
        aria-pressed={windowMode.borderless}
        onclick={() => {
          onCommitPatch({ borderless: !windowMode.borderless });
          onClose?.();
        }}
      >
        {windowMode.borderless ? '已开启' : 'Alt+B'}
      </button>
    </div>

    <div class="wm-toggle-row">
      <div class="wm-label-col">
        <span class="wm-label">窗口置顶</span>
        <span class="wm-hint">始终保持在其他窗口上方</span>
      </div>
      <button
        type="button"
        class="wm-switch-btn"
        class:active={windowMode.alwaysOnTop}
        {disabled}
        aria-pressed={windowMode.alwaysOnTop}
        onclick={() => onCommitPatch({ alwaysOnTop: !windowMode.alwaysOnTop })}
      >
        {windowMode.alwaysOnTop ? '已置顶' : 'Alt+T'}
      </button>
    </div>
  </div>

  <div class="wm-divider" aria-hidden="true"></div>

  <div class="wm-section">
    <span class="wm-section-title">透明模式</span>
    <div class="wm-segments" role="group" aria-label="透明模式选择">
      {#each transparencyOptions as opt}
        <button
          type="button"
          class:selected={windowMode.transparencyMode === opt.value}
          {disabled}
          onclick={() => onCommitPatch({ transparencyMode: opt.value })}
        >
          {opt.label}
        </button>
      {/each}
    </div>

    {#if windowMode.transparencyMode === 'background'}
      <div class="wm-slider-group">
        <div class="wm-slider-head">
          <span class="wm-label">背景不透明度（越低越透明）</span>
          <span class="wm-value">{windowMode.backgroundOpacity}%</span>
        </div>
        <input
          type="range"
          class="wm-slider"
          min={MIN_BACKGROUND_OPACITY}
          max={MAX_BACKGROUND_OPACITY}
          step="1"
          value={windowMode.backgroundOpacity}
          {disabled}
          aria-label="背景不透明度"
          oninput={handleBgOpacityInput}
          onchange={handleBgOpacityChange}
        />
        <div class="wm-slider-axis" aria-hidden="true">
          <span>全透明 0%</span>
          <span>实底 95%</span>
        </div>
        <div class="wm-presets">
          {#each bgPresets as preset}
            <button
              type="button"
              class:selected={Math.abs(windowMode.backgroundOpacity - preset.value) <= 2}
              {disabled}
              onclick={() => onCommitPatch({ backgroundOpacity: preset.value })}
            >
              {preset.label}
            </button>
          {/each}
        </div>
        <div class="wm-toggle-row compact">
          <span class="wm-hint">低透明时为文字叠加柔光保护</span>
          <button
            type="button"
            class="wm-mini-toggle"
            class:active={windowMode.textHalo}
            {disabled}
            aria-pressed={windowMode.textHalo}
            onclick={() => onCommitPatch({ textHalo: !windowMode.textHalo })}
          >
            {windowMode.textHalo ? '开' : '关'}
          </button>
        </div>
      </div>
    {:else if windowMode.transparencyMode === 'full'}
      <div class="wm-slider-group">
        <div class="wm-slider-head">
          <span class="wm-label">整体不透明度（越低越透明）</span>
          <span class="wm-value">{windowMode.fullOpacity}%</span>
        </div>
        <input
          type="range"
          class="wm-slider"
          min={MIN_FULL_OPACITY}
          max={MAX_FULL_OPACITY}
          step="1"
          value={windowMode.fullOpacity}
          {disabled}
          aria-label="整体不透明度"
          oninput={handleFullOpacityInput}
          onchange={handleFullOpacityChange}
        />
        <div class="wm-slider-axis" aria-hidden="true">
          <span>极透 15%</span>
          <span>清晰 95%</span>
        </div>
        <div class="wm-presets cols-3">
          {#each fullPresets as preset}
            <button
              type="button"
              class:selected={Math.abs(windowMode.fullOpacity - preset.value) <= 2}
              {disabled}
              onclick={() => onCommitPatch({ fullOpacity: preset.value })}
            >
              {preset.label}
            </button>
          {/each}
        </div>
        <span class="wm-hint">下限 15%，避免窗口完全不可见</span>
      </div>
    {/if}
  </div>

  <div class="wm-divider" aria-hidden="true"></div>

  <div class="wm-section">
    <span class="wm-section-title">窗口锁定</span>
    <div class="wm-toggle-row">
      <div class="wm-label-col">
        <span class="wm-label">窗口锁定（无边框）</span>
        <span class="wm-hint">
          {#if windowMode.clickThroughOnWindowLock}
            自动无边框 + 鼠标穿透（顶部保留悬浮菜单，置顶可独立开关）
          {:else}
            无边框防误触 + 顶部悬浮菜单，保留文档滚动
          {/if}
        </span>
      </div>
      <button
        type="button"
        class="wm-switch-btn danger-soft"
        class:active={windowMode.windowLocked}
        {disabled}
        aria-pressed={windowMode.windowLocked}
        onclick={() => {
          onCommitPatch({ windowLocked: !windowMode.windowLocked });
          onClose?.();
        }}
      >
        {windowMode.windowLocked ? '解锁' : 'Ctrl+Alt+L'}
      </button>
    </div>

    <label class="wm-check-row">
      <input
        type="checkbox"
        checked={windowMode.clickThroughOnWindowLock}
        {disabled}
        onchange={(event) =>
          onCommitPatch({
            clickThroughOnWindowLock: (event.currentTarget as HTMLInputElement).checked,
          })}
      />
      <span>锁定时启用鼠标穿透</span>
    </label>

    <div class="wm-safety-note" class:is-warn={!windowMode.globalHotkeyActive}>
      {#if windowMode.globalHotkeyActive}
        解锁方式：任意窗口按 <kbd>Ctrl+Alt+L</kbd>，或右键托盘图标选择「解锁窗口」
      {:else}
        全局热键被占用，请通过右下角托盘菜单「解锁窗口 / 恢复常规窗口」解除锁定
      {/if}
    </div>
  </div>

  <div class="wm-divider" aria-hidden="true"></div>

  <button type="button" class="wm-reset-btn" {disabled} onclick={() => { onReset(); onClose?.(); }}>
    恢复默认窗口状态
  </button>
</div>

<style>
  .window-mode-popover {
    position: absolute;
    top: calc(100% + 8px);
    right: 0;
    width: 294px;
    max-height: min(80vh, 580px);
    overflow-y: auto;
    padding: 12px;
    border-radius: 10px;
    background: var(--bg-paper);
    border: 1px solid var(--border-panel);
    box-shadow: var(--shadow-popover);
    display: flex;
    flex-direction: column;
    gap: 10px;
    z-index: 95;
    color: var(--text-primary);
  }

  .window-mode-popover.top-end {
    top: auto;
    bottom: calc(100% + 8px);
  }

  .window-mode-popover.bottom-center {
    position: fixed;
    top: 40px;
    left: 50%;
    right: auto;
    transform: translateX(-50%);
    width: min(294px, calc(100vw - 16px));
    max-height: min(78vh, calc(100vh - 52px));
    z-index: 270;
  }

  .wm-section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .wm-section-title {
    font-size: calc(11px * var(--ui-font-scale, 1));
    font-weight: 600;
    letter-spacing: 0.03em;
    color: var(--text-muted);
  }

  .wm-divider {
    height: 1px;
    background: var(--border-subtle);
  }

  .wm-toggle-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .wm-toggle-row.compact {
    margin-top: 2px;
  }

  .wm-label-col {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .wm-label {
    font-size: calc(12.2px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-primary);
  }

  .wm-hint {
    font-size: calc(10.8px * var(--ui-font-scale, 1));
    line-height: 1.35;
    color: var(--text-muted);
  }

  .wm-switch-btn {
    min-width: 72px;
    height: 26px;
    padding: 0 9px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-secondary);
    font-size: calc(11px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
    flex-shrink: 0;
    transition: background-color 0.12s ease, border-color 0.12s ease, color 0.12s ease;
  }

  .wm-switch-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
    border-color: var(--border-strong);
  }

  .wm-switch-btn.active {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
    font-weight: 600;
  }

  .wm-switch-btn.danger-soft:not(.active):not(:disabled):hover {
    border-color: color-mix(in srgb, var(--brand-dot) 55%, var(--border-strong));
    color: var(--text-primary);
  }

  .wm-segments {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 4px;
  }

  .wm-segments button {
    height: 28px;
    padding: 0 6px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-secondary);
    font-size: calc(11.8px * var(--ui-font-scale, 1));
    cursor: pointer;
    transition: background-color 0.12s ease, border-color 0.12s ease, color 0.12s ease;
  }

  .wm-segments button:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .wm-segments button.selected {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
    font-weight: 600;
  }

  .wm-slider-group {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 9px;
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--bg-sidebar) 82%, transparent);
    border: 1px solid var(--border-subtle);
  }

  .wm-slider-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .wm-value {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-accent);
    font-variant-numeric: tabular-nums;
  }

  .wm-slider {
    width: 100%;
    height: 5px;
    accent-color: var(--text-accent);
    cursor: pointer;
  }

  .wm-slider-axis {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: calc(10px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    margin-top: -2px;
  }

  .wm-presets {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 4px;
  }

  .wm-presets.cols-3 {
    grid-template-columns: repeat(3, 1fr);
  }

  .wm-presets button {
    height: 23px;
    padding: 0 3px;
    border-radius: 5px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-paper);
    color: var(--text-secondary);
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .wm-presets button:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .wm-presets button.selected {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
    font-weight: 600;
  }

  .wm-mini-toggle {
    min-width: 34px;
    height: 22px;
    padding: 0 7px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-paper);
    color: var(--text-muted);
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    cursor: pointer;
  }

  .wm-mini-toggle.active {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
  }

  .wm-check-row {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    cursor: pointer;
    user-select: none;
  }

  .wm-check-row input {
    accent-color: var(--text-accent);
    margin: 0;
  }

  .wm-safety-note {
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    font-size: calc(10.6px * var(--ui-font-scale, 1));
    line-height: 1.4;
    background: color-mix(in srgb, var(--bg-sidebar) 85%, transparent);
    border: 1px solid var(--border-subtle);
    color: var(--text-muted);
  }

  .wm-safety-note.is-warn {
    color: var(--alert-warning, #a66e1e);
    border-color: color-mix(in srgb, var(--alert-warning, #a66e1e) 40%, var(--border-subtle));
    background: color-mix(in srgb, var(--alert-warning, #a66e1e) 10%, var(--bg-paper));
  }

  .wm-safety-note kbd {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: calc(10px * var(--ui-font-scale, 1));
    padding: 0 4px;
    border-radius: 3px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    color: var(--text-primary);
  }

  .wm-reset-btn {
    height: 30px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
    transition: background-color 0.12s ease, color 0.12s ease;
  }

  .wm-reset-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  button:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
</style>
