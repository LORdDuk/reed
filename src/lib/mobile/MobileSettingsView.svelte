<script lang="ts">
  import StorageUsageCard from '../components/StorageUsageCard.svelte';
  import {
    DEFAULT_CUSTOM_THEME_COLORS,
    PAPER_THEME_PRESETS,
    sanitizeHexColor,
  } from '../themePresets';
  import {
    clampUiFontSize,
    DEFAULT_UI_FONT_SIZE,
    MAX_UI_FONT_SIZE,
    MIN_UI_FONT_SIZE,
  } from '../typography';
  import type {
    DictionaryInfo,
    RawHtmlPolicy,
    ReaderPreferences,
    ThemeMode,
    UpdateAvailableInfo,
    UpdateProgressEvent,
  } from '../types';
  import type { UpdateDialogPhase } from '../components/UpdateDialog.svelte';

  const RELEASES_LATEST_URL = 'https://github.com/LORdDuk/reed/releases';

  interface Props {
    theme: ThemeMode;
    rawHtmlPolicy: RawHtmlPolicy;
    backupBusy: boolean;
    autoCheckUpdates: boolean;
    preferences: ReaderPreferences;
    appVersion: string;
    hostIsMobile?: boolean;
    samplesAvailable?: boolean;
    updateAvailableVersion?: string | null;
    checkingUpdate?: boolean;
    updatePhase?: UpdateDialogPhase;
    availableUpdate?: UpdateAvailableInfo | null;
    updateProgress?: UpdateProgressEvent | null;
    updateErrorMessage?: string | null;
    dictionaryInfo?: DictionaryInfo | null;
    disabled?: boolean;
    onChangeTheme: (theme: ThemeMode) => void;
    onChangePreferences: (next: ReaderPreferences) => void;
    onPickDictionary?: () => void;
    onClearDictionary?: () => void;
    onChangeRawHtmlPolicy: (policy: RawHtmlPolicy) => void;
    onExportBackup: () => void;
    onImportBackup: () => void;
    onChangeAutoCheckUpdates: (enabled: boolean) => void;
    onCheckUpdates: () => void;
    onOpenRelease?: (url: string) => void;
    onOpenSamples?: () => void;
  }

  let {
    theme,
    rawHtmlPolicy,
    backupBusy,
    autoCheckUpdates,
    preferences,
    appVersion,
    hostIsMobile = true,
    samplesAvailable = false,
    updateAvailableVersion = null,
    checkingUpdate = false,
    updatePhase = 'idle',
    availableUpdate = null,
    updateErrorMessage = null,
    dictionaryInfo = null,
    disabled = false,
    onChangeTheme,
    onChangePreferences,
    onPickDictionary,
    onClearDictionary,
    onChangeRawHtmlPolicy,
    onExportBackup,
    onImportBackup,
    onChangeAutoCheckUpdates,
    onCheckUpdates,
    onOpenRelease,
    onOpenSamples,
  }: Props = $props();

  const currentPaper = $derived(
    PAPER_THEME_PRESETS.find((preset) => preset.id === (preferences.paperPreset ?? 'default')),
  );

  const themeOptions: Array<{ value: ThemeMode; label: string }> = [
    { value: 'system', label: '自动' },
    { value: 'light', label: '浅色' },
    { value: 'sepia', label: '护眼' },
    { value: 'dark', label: '深色' },
  ];

  const currentUiFontSize = $derived(
    clampUiFontSize(preferences.uiFontSize ?? DEFAULT_UI_FONT_SIZE),
  );

  const effectivePhase = $derived<UpdateDialogPhase>(
    checkingUpdate
      ? 'checking'
      : updatePhase === 'idle' && availableUpdate
        ? 'available'
        : updatePhase,
  );

  function stepUiFontSize(delta: number) {
    const next = clampUiFontSize(currentUiFontSize + delta);
    if (next === currentUiFontSize) return;
    onChangePreferences({ ...preferences, uiFontSize: next });
  }

  function updateCustomColor(
    key: 'bgApp' | 'bgPaper' | 'textPrimary' | 'textAccent',
    raw: string,
  ) {
    const clean = sanitizeHexColor(raw);
    if (!clean) return;
    onChangePreferences({
      ...preferences,
      paperPreset: 'custom',
      customThemeColors: {
        ...DEFAULT_CUSTOM_THEME_COLORS,
        ...(preferences.customThemeColors ?? {}),
        [key]: clean,
      },
    });
  }
</script>

<section class="msv-root" aria-label="移动端设置">
  <header class="msv-header">
    <h1>设置</h1>
    <p>外观、安全、备份与更新</p>
  </header>

  <div class="msv-group">
    <div class="msv-group-label">外观与显示</div>
    <div class="msv-card">
      <div class="msv-block">
        <div class="msv-row-title">主题风格</div>
        <div class="msv-seg">
          {#each themeOptions as opt (opt.value)}
            <button
              type="button"
              class="msv-seg-btn"
              class:active={theme === opt.value}
              aria-pressed={theme === opt.value}
              {disabled}
              onclick={() => onChangeTheme(opt.value)}
            >
              {opt.label}
            </button>
          {/each}
        </div>
      </div>

      <details class="msv-paper">
        <summary class="msv-row">
          <span class="msv-row-title">纸感配色预设</span>
          <span class="msv-row-hint">{currentPaper?.label ?? '默认'}</span>
        </summary>
        <div class="msv-preset-grid">
          {#each PAPER_THEME_PRESETS as preset (preset.id)}
            {@const active = (preferences.paperPreset ?? 'default') === preset.id}
            <button
              type="button"
              class="msv-preset-chip"
              class:active
              aria-pressed={active}
              {disabled}
              onclick={() =>
                onChangePreferences({
                  ...preferences,
                  paperPreset: preset.id,
                  customThemeColors: preferences.customThemeColors ?? {
                    ...DEFAULT_CUSTOM_THEME_COLORS,
                  },
                })}
            >
              <span
                class="msv-swatch"
                style={`background:${preset.swatchPaper};border-color:${preset.swatchAccent}`}
                aria-hidden="true"
              ></span>
              <span>{preset.label}</span>
            </button>
          {/each}
        </div>

        {#if preferences.paperPreset === 'custom'}
          {@const custom = preferences.customThemeColors ?? DEFAULT_CUSTOM_THEME_COLORS}
          <div class="msv-color-grid">
            <label class="msv-color-item">
              <span>底色</span>
              <input
                type="color"
                {disabled}
                value={sanitizeHexColor(custom.bgApp) ?? DEFAULT_CUSTOM_THEME_COLORS.bgApp}
                oninput={(e) =>
                  updateCustomColor('bgApp', (e.currentTarget as HTMLInputElement).value)}
              />
            </label>
            <label class="msv-color-item">
              <span>纸面</span>
              <input
                type="color"
                {disabled}
                value={sanitizeHexColor(custom.bgPaper) ?? DEFAULT_CUSTOM_THEME_COLORS.bgPaper}
                oninput={(e) =>
                  updateCustomColor('bgPaper', (e.currentTarget as HTMLInputElement).value)}
              />
            </label>
            <label class="msv-color-item">
              <span>文字</span>
              <input
                type="color"
                {disabled}
                value={sanitizeHexColor(custom.textPrimary) ??
                  DEFAULT_CUSTOM_THEME_COLORS.textPrimary}
                oninput={(e) =>
                  updateCustomColor('textPrimary', (e.currentTarget as HTMLInputElement).value)}
              />
            </label>
            <label class="msv-color-item">
              <span>强调</span>
              <input
                type="color"
                {disabled}
                value={sanitizeHexColor(custom.textAccent) ??
                  DEFAULT_CUSTOM_THEME_COLORS.textAccent}
                oninput={(e) =>
                  updateCustomColor('textAccent', (e.currentTarget as HTMLInputElement).value)}
              />
            </label>
          </div>
        {/if}
      </details>

      <div class="msv-row">
        <div class="msv-row-copy">
          <div class="msv-row-title">界面字号</div>
          <div class="msv-row-hint">影响书架与列表文字大小</div>
        </div>
        <div class="msv-stepper">
          <button
            type="button"
            class="msv-step-btn"
            aria-label="减小界面字号"
            disabled={disabled || currentUiFontSize <= MIN_UI_FONT_SIZE}
            onclick={() => stepUiFontSize(-1)}
          >
            A-
          </button>
          <span class="msv-step-val">{currentUiFontSize}</span>
          <button
            type="button"
            class="msv-step-btn"
            aria-label="增大界面字号"
            disabled={disabled || currentUiFontSize >= MAX_UI_FONT_SIZE}
            onclick={() => stepUiFontSize(1)}
          >
            A+
          </button>
        </div>
      </div>
    </div>
  </div>

  <div class="msv-group">
    <div class="msv-group-label">阅读与安全</div>
    <div class="msv-card">
      <div class="msv-row">
        <div class="msv-row-copy">
          <div class="msv-row-title">内嵌 HTML 安全渲染</div>
          <div class="msv-row-hint">始终拦截脚本与危险事件</div>
        </div>
        <button
          type="button"
          class="msv-switch"
          role="switch"
          aria-checked={rawHtmlPolicy === 'sanitized'}
          aria-label="内嵌 HTML 安全渲染"
          {disabled}
          onclick={() =>
            onChangeRawHtmlPolicy(rawHtmlPolicy === 'sanitized' ? 'omit' : 'sanitized')}
        ></button>
      </div>

      {#if onPickDictionary}
        <div class="msv-row msv-row-wrap">
          <div class="msv-row-copy">
            <div class="msv-row-title">离线词典</div>
            <div class="msv-row-hint">
              {#if dictionaryInfo}
                {dictionaryInfo.name} · {dictionaryInfo.entryCount.toLocaleString()} 词条
              {:else}
                支持 StarDict / TSV / JSON 本地词库
              {/if}
            </div>
          </div>
          <div class="msv-btn-pair">
            <button type="button" class="msv-inline-btn" {disabled} onclick={onPickDictionary}>
              {dictionaryInfo ? '更换' : '选择词典'}
            </button>
            {#if dictionaryInfo && onClearDictionary}
              <button
                type="button"
                class="msv-inline-btn is-muted"
                {disabled}
                onclick={onClearDictionary}
              >
                移除
              </button>
            {/if}
          </div>
        </div>
      {/if}
    </div>
  </div>

  <div class="msv-group">
    <div class="msv-group-label">数据与备份</div>
    <div class="msv-card">
      <div class="msv-block">
        <div class="msv-row-hint backup-hint">
          可选偏好、批注、书签、标签、书目、收藏、进度和统计。换机后请先导入原书，再恢复记录。
        </div>
        <div class="msv-backup-grid">
          <button
            type="button"
            class="msv-big-btn"
            disabled={disabled || backupBusy}
            onclick={onExportBackup}
          >
            {backupBusy ? '处理中...' : '导出备份'}
          </button>
          <button
            type="button"
            class="msv-big-btn"
            disabled={disabled || backupBusy}
            onclick={onImportBackup}
          >
            导入备份
          </button>
        </div>
      </div>
    </div>
    <StorageUsageCard {backupBusy} />
  </div>

  <div class="msv-group">
    <div class="msv-group-label">{hostIsMobile ? '关于留白 Android' : '关于留白'}</div>
    <div class="msv-card">
      <div class="msv-row">
        <span class="msv-row-title">当前版本</span>
        <span class="msv-ver-pill">v{appVersion}</span>
      </div>

      <div class="msv-row">
        <span class="msv-row-title">启动时自动检查更新</span>
        <button
          type="button"
          class="msv-switch"
          role="switch"
          aria-checked={autoCheckUpdates}
          aria-label="启动时自动检查更新"
          {disabled}
          onclick={() => onChangeAutoCheckUpdates(!autoCheckUpdates)}
        ></button>
      </div>

      <button
        type="button"
        class="msv-action-row"
        disabled={disabled || checkingUpdate}
        onclick={onCheckUpdates}
      >
        <span class="msv-action-accent">
          {#if checkingUpdate || effectivePhase === 'checking'}
            正在检查更新...
          {:else if updateAvailableVersion}
            发现新版本 v{updateAvailableVersion}
          {:else}
            检查更新
          {/if}
        </span>
        <span class="msv-chevron" aria-hidden="true">›</span>
      </button>

      {#if effectivePhase === 'up-to-date'}
        <div class="msv-update-note">当前已是最新版本 v{appVersion}</div>
      {:else if effectivePhase === 'error'}
        <div class="msv-update-note is-err">
          {updateErrorMessage ?? '暂无法连接更新源，请检查网络后重试。'}
        </div>
      {:else if effectivePhase === 'available' && availableUpdate}
        <div class="msv-update-card">
          <strong>发现新版本 v{availableUpdate.latestVersion}</strong>
          <button
            type="button"
            class="msv-inline-btn is-primary"
            disabled={disabled || !onOpenRelease}
            onclick={() => onOpenRelease?.(availableUpdate.releaseUrl ?? RELEASES_LATEST_URL)}
          >
            前往下载
          </button>
        </div>
      {/if}

      {#if samplesAvailable && onOpenSamples}
        <button type="button" class="msv-action-row" {disabled} onclick={onOpenSamples}>
          <span class="msv-row-title">查看使用指南</span>
          <span class="msv-chevron" aria-hidden="true">›</span>
        </button>
      {/if}
    </div>
  </div>
</section>

<style>
  .msv-root {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    -webkit-overflow-scrolling: touch;
    background: var(--bg-app);
    padding: calc(env(safe-area-inset-top, 0px) + 12px) 16px
      calc(env(safe-area-inset-bottom, 0px) + 100px);
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .msv-header h1 {
    margin: 0;
    font-family: var(--display-font-family, inherit);
    font-size: calc(25px * var(--ui-font-scale, 1));
    font-weight: 700;
    color: var(--text-primary);
  }

  .msv-header p {
    margin: 4px 0 0;
    font-size: calc(13px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .msv-group {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .msv-group-label {
    padding-left: 4px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-muted);
  }

  .msv-card {
    border-radius: 18px;
    background: var(--bg-paper);
    border: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-card);
    overflow: hidden;
  }

  .msv-card > * + * {
    border-top: 1px solid var(--border-hairline);
  }

  .msv-block {
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .msv-row {
    min-height: 56px;
    padding: 10px 14px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .msv-row-wrap {
    flex-wrap: wrap;
  }

  .msv-row-copy {
    flex: 1;
    min-width: 140px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .msv-row-title {
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-primary);
  }

  .msv-row-hint {
    font-size: calc(12px * var(--ui-font-scale, 1));
    line-height: 1.45;
    color: var(--text-muted);
  }

  .msv-seg {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 4px;
    padding: 4px;
    border-radius: 999px;
    background: var(--bg-elevated);
  }

  .msv-seg-btn {
    min-height: 44px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .msv-seg-btn.active {
    background: var(--bg-seg-active);
    color: var(--text-primary);
    font-weight: 600;
    box-shadow: var(--shadow-sm);
  }

  .msv-paper summary {
    list-style: none;
    cursor: pointer;
  }

  .msv-paper summary::-webkit-details-marker {
    display: none;
  }

  .msv-paper summary .msv-row-hint {
    margin-left: auto;
  }

  .msv-paper summary::after {
    content: '';
    width: 7px;
    height: 7px;
    border: solid var(--text-muted);
    border-width: 0 1.5px 1.5px 0;
    transform: rotate(45deg);
  }

  .msv-paper[open] summary::after {
    transform: rotate(225deg);
  }

  .msv-preset-grid {
    padding: 0 14px 14px;
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(calc(88px * var(--ui-font-scale, 1)), 1fr));
    gap: 8px;
  }

  .msv-preset-chip {
    min-height: 44px;
    padding: 0 8px;
    border: 1px solid var(--border-hairline);
    border-radius: 12px;
    background: var(--bg-elevated);
    color: var(--text-primary);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .msv-preset-chip.active {
    background: var(--bg-active);
    border-color: var(--text-accent);
    color: var(--text-accent);
    font-weight: 600;
  }

  .msv-swatch {
    width: 14px;
    height: 14px;
    border-radius: 999px;
    border: 2px solid transparent;
    flex-shrink: 0;
  }

  .msv-color-grid {
    padding: 0 14px 14px;
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 8px;
  }

  .msv-color-item {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
  }

  .msv-color-item input[type='color'] {
    width: 100%;
    height: 44px;
    padding: 2px;
    border: 1px solid var(--border-subtle);
    border-radius: 8px;
    background: transparent;
  }

  .msv-stepper {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .msv-step-btn {
    width: 44px;
    height: 44px;
    border: 1px solid var(--border-hairline);
    border-radius: 12px;
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .msv-step-btn:disabled {
    opacity: 0.4;
  }

  .msv-step-val {
    min-width: 28px;
    text-align: center;
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
    font-variant-numeric: tabular-nums;
  }

  .msv-switch {
    position: relative;
    width: 48px;
    height: 28px;
    border-radius: 999px;
    border: none;
    padding: 0;
    background: color-mix(in srgb, var(--text-muted) 28%, transparent);
    flex-shrink: 0;
    transition: background-color 0.16s ease;
  }

  .msv-switch::before {
    content: '';
    position: absolute;
    inset: -8px -4px;
  }

  .msv-switch::after {
    content: '';
    position: absolute;
    top: 3px;
    left: 3px;
    width: 22px;
    height: 22px;
    border-radius: 999px;
    background: var(--bg-paper);
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.22);
    transition: transform 0.16s ease;
  }

  .msv-switch[aria-checked='true'] {
    background: var(--text-accent);
  }

  .msv-switch[aria-checked='true']::after {
    transform: translateX(20px);
  }

  .msv-btn-pair {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .msv-inline-btn {
    min-height: 44px;
    padding: 0 14px;
    border: 1px solid var(--border-hairline);
    border-radius: 12px;
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .msv-inline-btn.is-primary {
    border-color: transparent;
    background: var(--text-accent);
    color: var(--bg-paper);
  }

  .msv-inline-btn.is-muted {
    color: var(--text-secondary);
  }

  .msv-row-hint.backup-hint { color: var(--text-secondary); }

  .msv-backup-grid {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 10px;
  }

  .msv-big-btn {
    min-height: 48px;
    border: 1px solid var(--border-hairline);
    border-radius: 12px;
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: calc(13.5px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .msv-big-btn:disabled {
    opacity: 0.45;
  }

  .msv-ver-pill {
    font-size: calc(13px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .msv-action-row {
    width: 100%;
    min-height: 54px;
    padding: 0 14px;
    border: none;
    background: transparent;
    display: flex;
    align-items: center;
    justify-content: space-between;
    text-align: left;
  }

  .msv-action-accent {
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-accent);
  }

  .msv-chevron {
    font-size: 20px;
    color: var(--text-muted);
  }

  .msv-update-note {
    padding: 10px 14px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    background: var(--bg-elevated);
  }

  .msv-update-note.is-err {
    color: var(--error-text, #b13b2e);
  }

  .msv-update-card {
    padding: 12px 14px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    background: var(--bg-active);
    font-size: calc(13px * var(--ui-font-scale, 1));
    color: var(--text-primary);
  }
</style>
