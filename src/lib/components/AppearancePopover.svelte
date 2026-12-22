<script lang="ts">
  import { DEFAULT_READER_PREFERENCES, sanitizeCustomFontName } from '../typography';
  import type {
    AnnotationStorageMode,
    CloseBehavior,
    FontFamilyPreset,
    RawHtmlPolicy,
    ReaderPreferences,
    ReadingLayout,
    ThemeMode,
  } from '../types';

  interface Props {
    theme: ThemeMode;
    preferences: ReaderPreferences;
    closeBehavior: CloseBehavior;
    rawHtmlPolicy: RawHtmlPolicy;
    annotationStorage?: AnnotationStorageMode;
    backupBusy?: boolean;
    autoCheckUpdates: boolean;
    appVersion: string;
    updateAvailableVersion: string | null;
    checkingUpdate: boolean;
    trayAvailable: boolean;
    mobileMode?: boolean;
    placement?: 'bottom-end' | 'top-start';
    disabled?: boolean;
    onChangeTheme: (theme: ThemeMode) => void;
    onChangePreferences: (prefs: ReaderPreferences) => void;
    onChangeCloseBehavior: (behavior: CloseBehavior) => void;
    onChangeRawHtmlPolicy: (policy: RawHtmlPolicy) => void;
    onChangeAnnotationStorage?: (mode: AnnotationStorageMode) => void;
    onExportBackup?: () => void;
    onImportBackup?: () => void;
    onChangeAutoCheckUpdates: (enabled: boolean) => void;
    onCheckUpdates: () => void;
    onOpenShortcuts: () => void;
  }

  let {
    theme,
    preferences,
    closeBehavior,
    rawHtmlPolicy,
    annotationStorage = 'app-data',
    backupBusy = false,
    autoCheckUpdates,
    appVersion,
    updateAvailableVersion,
    checkingUpdate,
    trayAvailable,
    mobileMode = false,
    placement = 'bottom-end',
    disabled = false,
    onChangeTheme,
    onChangePreferences,
    onChangeCloseBehavior,
    onChangeRawHtmlPolicy,
    onChangeAnnotationStorage,
    onExportBackup,
    onImportBackup,
    onChangeAutoCheckUpdates,
    onCheckUpdates,
    onOpenShortcuts,
  }: Props = $props();

  const themeOptions: { value: ThemeMode; label: string; swatchClass: string }[] = [
    { value: 'system', label: '自动', swatchClass: 'swatch-system' },
    { value: 'light', label: '浅色', swatchClass: 'swatch-light' },
    { value: 'sepia', label: '护眼', swatchClass: 'swatch-sepia' },
    { value: 'dark', label: '深色', swatchClass: 'swatch-dark' },
  ];

  const widthPresets: { label: string; value: number }[] = [
    { label: '窄', value: 680 },
    { label: '标准', value: 760 },
    { label: '宽', value: 900 },
    { label: '超宽', value: 1060 },
  ];

  const layoutOptions: { value: ReadingLayout; label: string }[] = [
    { value: 'scroll', label: '滚动' },
    { value: 'paged', label: '翻页' },
    { value: 'dual', label: '双栏' },
  ];

  const visibleLayoutOptions = $derived(
    mobileMode ? layoutOptions.filter((opt) => opt.value !== 'dual') : layoutOptions,
  );

  const fontPresets: { value: FontFamilyPreset; label: string }[] = [
    { value: 'system', label: '无衬线' },
    { value: 'serif', label: '衬线' },
    { value: 'kai', label: '楷体' },
    { value: 'mono', label: '等宽' },
  ];

  let customFontDraft = $state('');
  let customFontFocused = $state(false);
  let customFontInputEl = $state<HTMLInputElement | null>(null);
  let skipNextCustomFontBlur = false;

  $effect(() => {
    const incoming = preferences.customFontFamily ?? '';
    if (!customFontFocused) {
      customFontDraft = incoming;
    }
  });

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

  function stepParagraphSpacing(delta: number) {
    const raw = Math.round(((preferences.paragraphSpacing ?? 1.05) + delta) * 100) / 100;
    const next = Math.min(2.0, Math.max(0.5, raw));
    if (next !== preferences.paragraphSpacing) {
      onChangePreferences({ ...preferences, paragraphSpacing: next });
    }
  }

  function selectWidth(contentWidth: number) {
    if (contentWidth !== preferences.contentWidth) {
      onChangePreferences({ ...preferences, contentWidth });
    }
  }

  function selectLayout(readingLayout: ReadingLayout) {
    if (readingLayout !== preferences.readingLayout) {
      onChangePreferences({ ...preferences, readingLayout });
    }
  }

  function selectFontPreset(fontFamily: FontFamilyPreset) {
    if (fontFamily !== preferences.fontFamily) {
      onChangePreferences({ ...preferences, fontFamily });
    }
  }

  function commitCustomFont() {
    const cleaned = sanitizeCustomFontName(customFontDraft);
    customFontDraft = cleaned;
    if (cleaned !== (preferences.customFontFamily ?? '')) {
      onChangePreferences({ ...preferences, customFontFamily: cleaned });
    }
  }

  function clearCustomFont() {
    customFontDraft = '';
    if (preferences.customFontFamily) {
      onChangePreferences({ ...preferences, customFontFamily: '' });
    }
  }

  function handleCustomFontKeyDown(event: KeyboardEvent) {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === 'Enter') {
      event.preventDefault();
      skipNextCustomFontBlur = true;
      commitCustomFont();
      customFontInputEl?.blur();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      skipNextCustomFontBlur = true;
      customFontDraft = preferences.customFontFamily ?? '';
      customFontInputEl?.blur();
    }
  }

  function resetPreferences() {
    customFontDraft = '';
    onChangePreferences({ ...DEFAULT_READER_PREFERENCES });
  }
</script>

<div
  class="appearance-popover"
  class:top-start={placement === 'top-start'}
  data-popover-layer="appearance"
  role="dialog"
  aria-label="外观与排版设置"
>
  <div class="pop-section">
    <span class="pop-section-title">主题</span>
    <div class="theme-grid">
      {#each themeOptions as option}
        <button
          type="button"
          class="theme-pill"
          class:selected={theme === option.value}
          {disabled}
          onclick={() => onChangeTheme(option.value)}
        >
          <span class={`swatch ${option.swatchClass}`} aria-hidden="true"></span>
          <span>{option.label}</span>
        </button>
      {/each}
    </div>
  </div>

  <div class="pop-divider" aria-hidden="true"></div>

  <div class="pop-row pop-row-col">
    <span class="pop-label">阅读模式</span>
    <div class={mobileMode ? 'pop-segments' : 'pop-segments-3'}>
      {#each visibleLayoutOptions as opt}
        <button
          type="button"
          class:selected={preferences.readingLayout === opt.value}
          {disabled}
          onclick={() => selectLayout(opt.value)}
        >
          {opt.label}
        </button>
      {/each}
    </div>
    {#if !mobileMode && preferences.readingLayout === 'dual'}
      <span class="pop-sub-hint">宽屏自动双栏翻页，窄屏自动回退单栏翻页</span>
    {/if}
  </div>

  <div class="pop-row pop-row-col">
    <span class="pop-label">正文字体</span>
    <div class="pop-segments">
      {#each fontPresets as preset}
        <button
          type="button"
          class:selected={preferences.fontFamily === preset.value}
          {disabled}
          onclick={() => selectFontPreset(preset.value)}
        >
          {preset.label}
        </button>
      {/each}
    </div>
  </div>

  <div class="pop-row pop-row-col">
    <span class="pop-label">自定义字体（可选）</span>
    <div class="custom-font-wrap">
      <input
        type="text"
        class="custom-font-input"
        bind:this={customFontInputEl}
        bind:value={customFontDraft}
        {disabled}
        maxlength="64"
        placeholder="如 霞鹜文楷 / Georgia"
        aria-label="自定义字体名称"
        data-escape-local="true"
        onfocus={() => (customFontFocused = true)}
        onblur={() => {
          customFontFocused = false;
          if (skipNextCustomFontBlur) {
            skipNextCustomFontBlur = false;
            return;
          }
          commitCustomFont();
        }}
        onkeydown={handleCustomFontKeyDown}
      />
      {#if customFontDraft}
        <button
          type="button"
          class="clear-font-btn"
          {disabled}
          onmousedown={(event) => event.preventDefault()}
          onclick={clearCustomFont}
          aria-label="清空自定义字体"
        >
          ×
        </button>
      {/if}
    </div>
  </div>

  <div class="pop-row">
    <span class="pop-label">字号</span>
    <div class="pop-stepper">
      <button
        type="button"
        onclick={() => stepFontSize(-1)}
        disabled={disabled || preferences.fontSize <= 13}
        aria-label="减小字号"
      >
        -
      </button>
      <span class="pop-value">{preferences.fontSize}px</span>
      <button
        type="button"
        onclick={() => stepFontSize(1)}
        disabled={disabled || preferences.fontSize >= 24}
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
        disabled={disabled || preferences.lineHeight <= 1.4}
        aria-label="减小行距"
      >
        -
      </button>
      <span class="pop-value">{preferences.lineHeight.toFixed(2)}</span>
      <button
        type="button"
        onclick={() => stepLineHeight(0.1)}
        disabled={disabled || preferences.lineHeight >= 2.2}
        aria-label="增大行距"
      >
        +
      </button>
    </div>
  </div>

  <div class="pop-row">
    <span class="pop-label">段距</span>
    <div class="pop-stepper">
      <button
        type="button"
        onclick={() => stepParagraphSpacing(-0.15)}
        disabled={disabled || (preferences.paragraphSpacing ?? 1.05) <= 0.5}
        aria-label="减小段距"
      >
        -
      </button>
      <span class="pop-value">{(preferences.paragraphSpacing ?? 1.05).toFixed(2)}em</span>
      <button
        type="button"
        onclick={() => stepParagraphSpacing(0.15)}
        disabled={disabled || (preferences.paragraphSpacing ?? 1.05) >= 2.0}
        aria-label="增大段距"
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
          {disabled}
          onclick={() => selectWidth(preset.value)}
        >
          {preset.label}
        </button>
      {/each}
    </div>
  </div>

  <div class="pop-footer">
    <button type="button" class="reset-btn" {disabled} onclick={resetPreferences}>恢复默认排版</button>
  </div>

  <div class="pop-divider" aria-hidden="true"></div>

  {#if !mobileMode}
    <div class="pop-row">
      <span class="pop-label">关闭窗口</span>
      <div class="pop-close-segments">
        <button
          type="button"
          class:selected={closeBehavior === 'ask'}
          {disabled}
          onclick={() => onChangeCloseBehavior('ask')}
        >
          询问
        </button>
        <button
          type="button"
          class:selected={closeBehavior === 'minimize-to-tray'}
          disabled={disabled || !trayAvailable}
          title={trayAvailable ? '关闭主窗口时缩小至右下角托盘' : '系统托盘当前不可用'}
          onclick={() => onChangeCloseBehavior('minimize-to-tray')}
        >
          托盘
        </button>
        <button
          type="button"
          class:selected={closeBehavior === 'exit'}
          {disabled}
          onclick={() => onChangeCloseBehavior('exit')}
        >
          退出
        </button>
      </div>
    </div>
  {/if}

  <div class="pop-row">
    <span class="pop-label" title="是否保留 Markdown 中的安全 HTML 标签（脚本与事件会被过滤）">
      内嵌 HTML
    </span>
    <div class="pop-html-segments">
      <button
        type="button"
        class:selected={rawHtmlPolicy === 'omit'}
        {disabled}
        title="默认关闭：忽略 Markdown 内的原始 HTML"
        onclick={() => onChangeRawHtmlPolicy('omit')}
      >
        关闭
      </button>
      <button
        type="button"
        class:selected={rawHtmlPolicy === 'sanitized'}
        {disabled}
        title="启用 HTML5 白名单清洗后安全渲染（details、kbd、mark 等），禁用脚本与危险标签"
        onclick={() => onChangeRawHtmlPolicy('sanitized')}
      >
        安全渲染
      </button>
    </div>
  </div>

  <div class="pop-row">
    <span class="pop-label" title="选择批注文件的存储位置；便携模式会写入工作区 .reed/annotations/ 以便随 Git 或网盘同步">
      批注存储
    </span>
    <div class="pop-html-segments">
      <button
        type="button"
        class:selected={annotationStorage === 'app-data'}
        disabled={disabled || backupBusy}
        title="存储在应用本地数据目录中"
        onclick={() => onChangeAnnotationStorage?.('app-data')}
      >
        应用目录
      </button>
      <button
        type="button"
        class:selected={annotationStorage === 'workspace-portable'}
        disabled={disabled || backupBusy}
        title="按文档写入工作区 .reed/annotations/，便于跨设备同步"
        onclick={() => onChangeAnnotationStorage?.('workspace-portable')}
      >
        工作区 .reed
      </button>
    </div>
  </div>

  <div class="pop-row">
    <span class="pop-label" title="导出或导入主题、排版与批注备份包（不含内嵌 HTML 安全策略）">
      配置与批注
    </span>
    <div class="pop-html-segments">
      <button
        type="button"
        disabled={disabled || backupBusy}
        onclick={() => onExportBackup?.()}
      >
        {backupBusy ? '处理中...' : '导出备份'}
      </button>
      <button
        type="button"
        disabled={disabled || backupBusy}
        onclick={() => onImportBackup?.()}
      >
        导入备份
      </button>
    </div>
  </div>

  {#if !mobileMode}
    <div class="pop-divider" aria-hidden="true"></div>

    <div class="pop-row">
      <span class="pop-label" title="启动后延迟静默检查 GitHub Releases 是否有新版本">
        启动检查
      </span>
      <div class="pop-html-segments">
        <button
          type="button"
          class:selected={autoCheckUpdates}
          {disabled}
          onclick={() => onChangeAutoCheckUpdates(true)}
        >
          开启
        </button>
        <button
          type="button"
          class:selected={!autoCheckUpdates}
          {disabled}
          onclick={() => onChangeAutoCheckUpdates(false)}
        >
          关闭
        </button>
      </div>
    </div>

    <div class="pop-row pop-update-row">
      <span class="pop-version-text">版本 v{appVersion}</span>
      <button
        type="button"
        class="check-update-btn"
        class:has-update={updateAvailableVersion !== null}
        disabled={disabled || checkingUpdate}
        onclick={onCheckUpdates}
      >
        {#if checkingUpdate}
          检查中...
        {:else if updateAvailableVersion}
          发现 v{updateAvailableVersion}
        {:else}
          检查更新
        {/if}
      </button>
    </div>

    <button type="button" class="shortcuts-entry-btn" {disabled} onclick={onOpenShortcuts}>
      快捷键速查 (Ctrl+/)
    </button>
  {/if}
</div>

<style>
  .appearance-popover {
    position: absolute;
    top: calc(100% + 8px);
    right: 0;
    width: 282px;
    max-height: min(76vh, 560px);
    overflow-y: auto;
    padding: 12px;
    border-radius: 10px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-popover);
    display: flex;
    flex-direction: column;
    gap: 10px;
    z-index: 90;
    color: var(--text-primary);
  }

  .appearance-popover.top-start {
    top: auto;
    right: auto;
    bottom: calc(100% + 8px);
    left: 0;
  }

  .pop-section {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .pop-section-title,
  .pop-label {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
  }

  .theme-grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 4px;
  }

  .theme-pill {
    height: 30px;
    padding: 0 6px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    transition: background-color 0.12s ease, border-color 0.12s ease, color 0.12s ease;
  }

  .theme-pill:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .theme-pill.selected {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
    font-weight: 500;
  }

  .swatch {
    width: 10px;
    height: 10px;
    border-radius: 999px;
    border: 1px solid rgba(128, 128, 128, 0.35);
    flex-shrink: 0;
  }

  .swatch-system {
    background: linear-gradient(135deg, #fcfbf8 50%, #1b1c1f 50%);
  }

  .swatch-light {
    background: #fcfbf8;
  }

  .swatch-sepia {
    background: #f7f1e3;
  }

  .swatch-dark {
    background: #1b1c1f;
  }

  .pop-divider {
    height: 1px;
    background: var(--border-subtle);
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

  .pop-stepper {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .pop-stepper button {
    width: 28px;
    height: 26px;
    padding: 0;
    border-radius: var(--radius-sm);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    cursor: pointer;
  }

  .pop-stepper button:not(:disabled):hover {
    background: var(--bg-hover);
  }

  .pop-value {
    min-width: 44px;
    text-align: center;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .pop-segments {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 4px;
  }

  .pop-segments-3 {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 4px;
  }

  .pop-segments button,
  .pop-segments-3 button {
    height: 26px;
    padding: 0 4px;
    border-radius: var(--radius-sm);
    font-size: calc(12px * var(--ui-font-scale, 1));
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-secondary);
  }

  .pop-segments button:not(:disabled):hover,
  .pop-segments-3 button:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .pop-segments button.selected,
  .pop-segments-3 button.selected {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
    font-weight: 500;
  }

  .pop-sub-hint {
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    line-height: 1.3;
  }

  .custom-font-wrap {
    position: relative;
    display: flex;
    align-items: center;
  }

  .custom-font-input {
    width: 100%;
    height: 28px;
    padding: 0 26px 0 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    outline: none;
  }

  .custom-font-input:focus {
    border-color: color-mix(in srgb, var(--text-accent) 55%, var(--border-strong));
  }

  .clear-font-btn {
    position: absolute;
    right: 4px;
    width: 20px;
    height: 20px;
    padding: 0;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    font-size: calc(14px * var(--ui-font-scale, 1));
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .clear-font-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .pop-close-segments {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 4px;
    min-width: 148px;
  }

  .pop-html-segments {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 4px;
    min-width: 148px;
  }

  .pop-close-segments button,
  .pop-html-segments button {
    height: 26px;
    padding: 0 6px;
    border-radius: var(--radius-sm);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-secondary);
  }

  .pop-close-segments button:not(:disabled):hover,
  .pop-html-segments button:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .pop-close-segments button.selected,
  .pop-html-segments button.selected {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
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
    padding: 0 8px;
    border-radius: var(--radius-sm);
    font-size: calc(12px * var(--ui-font-scale, 1));
    background: transparent;
    border: 1px solid transparent;
    color: var(--text-muted);
    cursor: pointer;
  }

  .reset-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .pop-update-row {
    padding-top: 2px;
  }

  .pop-version-text {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .check-update-btn {
    height: 26px;
    padding: 0 10px;
    border-radius: var(--radius-sm);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }

  .check-update-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .check-update-btn.has-update {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
    font-weight: 500;
  }

  .shortcuts-entry-btn {
    width: 100%;
    height: 26px;
    border: 1px dashed var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .shortcuts-entry-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  button:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
</style>
