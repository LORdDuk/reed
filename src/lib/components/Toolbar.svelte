<script lang="ts">
  import type { ReaderPreferences, ThemeMode } from '../types';

  interface Props {
    title: string;
    hasDocument: boolean;
    progress: number;
    theme: ThemeMode;
    preferences: ReaderPreferences;
    showFiles: boolean;
    showToc: boolean;
    focusMode: boolean;
    samplesAvailable: boolean;
    busyLabel: string | null;
    dialogPending: boolean;
    disabled?: boolean;
    onOpenFile: () => void;
    onOpenFolder: () => void;
    onOpenSamples: () => void;
    onToggleFiles: () => void;
    onToggleToc: () => void;
    onToggleFocusMode: () => void;
    onChangeTheme: (theme: ThemeMode) => void;
    onChangePreferences: (prefs: ReaderPreferences) => void;
  }

  let {
    title,
    hasDocument,
    progress,
    theme,
    preferences,
    showFiles,
    showToc,
    focusMode,
    samplesAvailable,
    busyLabel,
    dialogPending,
    disabled = false,
    onOpenFile,
    onOpenFolder,
    onOpenSamples,
    onToggleFiles,
    onToggleToc,
    onToggleFocusMode,
    onChangeTheme,
    onChangePreferences,
  }: Props = $props();

  let typographyOpen = $state(false);
  let popoverWrap = $state<HTMLDivElement | null>(null);

  const progressPercent = $derived(Math.round(Math.min(1, Math.max(0, progress)) * 100));

  const widthPresets: { label: string; value: number }[] = [
    { label: '窄', value: 680 },
    { label: '标准', value: 760 },
    { label: '宽', value: 900 },
    { label: '超宽', value: 1060 },
  ];

  $effect(() => {
    if (disabled) {
      typographyOpen = false;
    }
  });

  $effect(() => {
    if (!typographyOpen) return;

    const handleDocPointerDown = (event: MouseEvent) => {
      if (popoverWrap && !popoverWrap.contains(event.target as Node)) {
        typographyOpen = false;
      }
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        typographyOpen = false;
      }
    };

    window.addEventListener('mousedown', handleDocPointerDown);
    window.addEventListener('keydown', handleKeyDown);
    return () => {
      window.removeEventListener('mousedown', handleDocPointerDown);
      window.removeEventListener('keydown', handleKeyDown);
    };
  });

  function handleThemeSelect(event: Event) {
    const target = event.currentTarget as HTMLSelectElement;
    onChangeTheme(target.value as ThemeMode);
  }

  function stepFontSize(delta: number) {
    const next = Math.min(24, Math.max(13, preferences.fontSize + delta));
    if (next !== preferences.fontSize) {
      onChangePreferences({ ...preferences, fontSize: next });
    }
  }

  function stepLineHeight(delta: number) {
    const raw = Math.round((preferences.lineHeight + delta) * 100) / 100;
    const next = Math.min(2.2, Math.max(1.4, raw));
    if (next !== preferences.lineHeight) {
      onChangePreferences({ ...preferences, lineHeight: next });
    }
  }

  function selectWidth(contentWidth: number) {
    if (contentWidth !== preferences.contentWidth) {
      onChangePreferences({ ...preferences, contentWidth });
    }
  }

  function resetPreferences() {
    onChangePreferences({
      fontSize: 16,
      lineHeight: 1.85,
      contentWidth: 760,
    });
  }
</script>

<header class="toolbar">
  <div class="toolbar-group">
    <button
      type="button"
      class="ghost-btn"
      class:active={showFiles}
      {disabled}
      onclick={onToggleFiles}
      title="切换文件栏"
      aria-label="切换文件栏"
    >
      <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
        <rect x="2" y="2.5" width="12" height="11" rx="1.8" />
        <line x1="6" y1="2.5" x2="6" y2="13.5" />
      </svg>
      <span>文件</span>
    </button>

    <span class="divider" aria-hidden="true"></span>

    <button
      type="button"
      class="primary-btn"
      disabled={disabled || dialogPending}
      onclick={onOpenFile}
      title="打开 Markdown 文件"
    >
      <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M4 2.5h5.2L12.5 5.8V13.5H4z" />
        <path d="M9 2.5v3.5h3.5" />
      </svg>
      <span>打开文件</span>
    </button>

    <button
      type="button"
      class="primary-btn"
      disabled={disabled || dialogPending}
      onclick={onOpenFolder}
      title="打开文档文件夹"
    >
      <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M2.2 4.2h4.2l1.2 1.4h6.2v7.2H2.2z" />
      </svg>
      <span>打开文件夹</span>
    </button>

    {#if samplesAvailable}
      <button
        type="button"
        class="ghost-btn subtle-btn"
        disabled={disabled || dialogPending}
        onclick={onOpenSamples}
        title="加载内置示例文档"
      >
        <span>示例</span>
      </button>
    {/if}
  </div>

  <div class="toolbar-center">
    <span class="doc-title" {title}>{title || 'MD Reader'}</span>
    {#if busyLabel}
      <span class="busy-pill" role="status">{busyLabel}</span>
    {:else if hasDocument}
      <span class="progress-text" title="当前阅读进度">{progressPercent}%</span>
    {/if}
  </div>

  <div class="toolbar-group toolbar-right">
    <div class="popover-wrap" bind:this={popoverWrap}>
      <button
        type="button"
        class="ghost-btn"
        class:active={typographyOpen}
        {disabled}
        onclick={() => (typographyOpen = !typographyOpen)}
        aria-expanded={typographyOpen}
        title="调整字号、行距与正文宽度"
      >
        <span class="aa-glyph" aria-hidden="true">Aa</span>
        <span>排版</span>
      </button>

      {#if typographyOpen}
        <div class="typography-popover" role="dialog" aria-label="阅读排版调节">
          <div class="pop-row">
            <span class="pop-label">字号</span>
            <div class="pop-stepper">
              <button
                type="button"
                onclick={() => stepFontSize(-1)}
                disabled={preferences.fontSize <= 13}
                aria-label="减小字号"
              >
                -
              </button>
              <span class="pop-value">{preferences.fontSize}px</span>
              <button
                type="button"
                onclick={() => stepFontSize(1)}
                disabled={preferences.fontSize >= 24}
                aria-label="增大字号"
              >
                +
              </button>
            </div>
          </div>

          <div class="pop-row">
            <span class="pop-label">行距</span>
            <div class="pop-stepper">
              <button
                type="button"
                onclick={() => stepLineHeight(-0.1)}
                disabled={preferences.lineHeight <= 1.4}
                aria-label="减小行距"
              >
                -
              </button>
              <span class="pop-value">{preferences.lineHeight.toFixed(2)}</span>
              <button
                type="button"
                onclick={() => stepLineHeight(0.1)}
                disabled={preferences.lineHeight >= 2.2}
                aria-label="增大行距"
              >
                +
              </button>
            </div>
          </div>

          <div class="pop-row pop-row-col">
            <span class="pop-label">正文宽度（{preferences.contentWidth}px）</span>
            <div class="pop-segments">
              {#each widthPresets as preset}
                <button
                  type="button"
                  class:selected={Math.abs(preferences.contentWidth - preset.value) <= 30}
                  onclick={() => selectWidth(preset.value)}
                >
                  {preset.label}
                </button>
              {/each}
            </div>
          </div>

          <div class="pop-footer">
            <button type="button" class="reset-btn" onclick={resetPreferences}>恢复默认</button>
          </div>
        </div>
      {/if}
    </div>

    <label class="theme-picker" title="切换阅读主题">
      <span class="sr-only">主题</span>
      <select value={theme} {disabled} onchange={handleThemeSelect} aria-label="阅读主题">
        <option value="system">跟随系统</option>
        <option value="light">浅色</option>
        <option value="sepia">护眼</option>
        <option value="dark">深色</option>
      </select>
    </label>

    <button
      type="button"
      class="ghost-btn"
      class:active={focusMode}
      {disabled}
      onclick={onToggleFocusMode}
      title={focusMode ? '退出专注阅读 (Esc)' : '进入专注阅读模式'}
    >
      <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M2.5 5.5V2.5h3M10.5 2.5h3v3M13.5 10.5v3h-3M5.5 13.5h-3v-3" />
      </svg>
      <span>{focusMode ? '退出专注' : '专注'}</span>
    </button>

    <button
      type="button"
      class="ghost-btn"
      class:active={showToc}
      {disabled}
      onclick={onToggleToc}
      title="切换目录大纲"
      aria-label="切换目录大纲"
    >
      <svg class="icon" viewBox="0 0 16 16" aria-hidden="true">
        <line x1="3" y1="4" x2="13" y2="4" />
        <line x1="5.5" y1="8" x2="13" y2="8" />
        <line x1="5.5" y1="12" x2="13" y2="12" />
      </svg>
      <span>目录</span>
    </button>
  </div>
</header>

<style>
  .toolbar {
    height: 46px;
    padding: 0 12px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    background: var(--bg-sidebar);
    border-bottom: 1px solid var(--border-subtle);
    flex-shrink: 0;
    position: relative;
    z-index: 30;
  }

  .toolbar-group {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .divider {
    width: 1px;
    height: 16px;
    margin: 0 4px;
    background: var(--border-subtle);
  }

  .toolbar-center {
    min-width: 0;
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 0 8px;
  }

  .doc-title {
    font-size: 13px;
    font-weight: 500;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .progress-text {
    font-size: 11.5px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
  }

  .busy-pill {
    font-size: 11px;
    padding: 2px 8px;
    border-radius: 999px;
    color: var(--text-accent);
    background: var(--bg-active);
    flex-shrink: 0;
  }

  .icon {
    width: 14px;
    height: 14px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
    flex-shrink: 0;
  }

  .aa-glyph {
    font-size: 12px;
    font-weight: 600;
    letter-spacing: -0.02em;
  }

  button,
  select {
    height: 29px;
    border-radius: var(--radius-sm);
    padding: 0 9px;
    font-size: 12.5px;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    transition: background-color 0.14s ease, border-color 0.14s ease, color 0.14s ease;
    white-space: nowrap;
  }

  .primary-btn {
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    color: var(--text-primary);
    font-weight: 500;
  }

  .primary-btn:not(:disabled):hover {
    background: color-mix(in srgb, var(--bg-elevated) 70%, var(--border-strong));
    border-color: var(--border-strong);
  }

  .ghost-btn,
  select {
    background: transparent;
    border: 1px solid transparent;
    color: var(--text-secondary);
  }

  .ghost-btn:not(:disabled):hover,
  select:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .ghost-btn.active {
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 500;
  }

  .subtle-btn {
    color: var(--text-muted);
  }

  select {
    padding: 0 8px;
  }

  select option {
    background: var(--bg-paper);
    color: var(--text-primary);
  }

  button:disabled,
  select:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .popover-wrap {
    position: relative;
  }

  .typography-popover {
    position: absolute;
    top: calc(100% + 8px);
    right: 0;
    width: 248px;
    padding: 12px;
    border-radius: var(--radius-md);
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-popover);
    display: flex;
    flex-direction: column;
    gap: 10px;
    z-index: 60;
  }

  .pop-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .pop-row-col {
    flex-direction: column;
    align-items: stretch;
    gap: 6px;
  }

  .pop-label {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .pop-stepper {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .pop-stepper button {
    width: 28px;
    height: 26px;
    padding: 0;
    justify-content: center;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
  }

  .pop-stepper button:not(:disabled):hover {
    background: var(--bg-hover);
  }

  .pop-value {
    min-width: 44px;
    text-align: center;
    font-size: 12.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .pop-segments {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 4px;
  }

  .pop-segments button {
    height: 26px;
    padding: 0 4px;
    font-size: 12px;
    justify-content: center;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-secondary);
  }

  .pop-segments button:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .pop-segments button.selected {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 40%, var(--border-subtle));
    font-weight: 500;
  }

  .pop-footer {
    display: flex;
    justify-content: flex-end;
    padding-top: 6px;
    border-top: 1px solid var(--border-subtle);
  }

  .reset-btn {
    height: 26px;
    font-size: 12px;
    background: transparent;
    border: 1px solid transparent;
    color: var(--text-muted);
  }

  .reset-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
</style>
