<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { tick } from 'svelte';
  import StorageUsageCard from './StorageUsageCard.svelte';
  import {
    formatReadingDuration,
    getRecentDaysReadingSeconds,
    getTodayReadingSeconds,
  } from '../readingStats';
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
    sanitizeCustomFontName,
  } from '../typography';
  import type {
    AnnotationStorageMode,
    CloseBehavior,
    DictionaryInfo,
    FontFamilyPreset,
    RawHtmlPolicy,
    ReaderPreferences,
    ReadingStats,
    ThemeMode,
    UpdateAvailableInfo,
    UpdateProgressEvent,
  } from '../types';
  import type { UpdateDialogPhase } from './UpdateDialog.svelte';

  const RELEASES_LATEST_URL = 'https://github.com/LORdDuk/reed/releases/latest';

  interface Props {
    open: boolean;
    embeddedMobile?: boolean;
    theme: ThemeMode;
    closeBehavior: CloseBehavior;
    rawHtmlPolicy: RawHtmlPolicy;
    annotationStorage: AnnotationStorageMode;
    backupBusy: boolean;
    autoCheckUpdates: boolean;
    rememberWindowBounds?: boolean;
    preferences?: ReaderPreferences;
    systemFonts?: string[];
    appVersion: string;
    updateAvailableVersion: string | null;
    checkingUpdate: boolean;
    updatePhase?: UpdateDialogPhase;
    availableUpdate?: UpdateAvailableInfo | null;
    updateProgress?: UpdateProgressEvent | null;
    updateErrorMessage?: string | null;
    allowCloseWhileInstalling?: boolean;
    trayAvailable: boolean;
    readingStats?: ReadingStats | null;
    dictionaryInfo?: DictionaryInfo | null;
    disabled?: boolean;
    onClose: () => void;
    onChangeTheme: (theme: ThemeMode) => void;
    onChangePreferences?: (next: ReaderPreferences) => void;
    onRequestSystemFonts?: () => void;
    onPickDictionary?: () => void;
    onClearDictionary?: () => void;
    onChangeRememberWindowBounds?: (enabled: boolean) => void;
    onResetWindowBounds?: () => void;
    onChangeCloseBehavior: (behavior: CloseBehavior) => void;
    onChangeRawHtmlPolicy: (policy: RawHtmlPolicy) => void;
    onChangeAnnotationStorage: (mode: AnnotationStorageMode) => void;
    onExportBackup: () => void;
    onImportBackup: () => void;
    onChangeAutoCheckUpdates: (enabled: boolean) => void;
    onCheckUpdates: () => void;
    onInstallUpdate?: () => void;
    onOpenRelease?: (url: string) => void;
    onOpenShortcuts: () => void;
  }

  let {
    open,
    embeddedMobile = false,
    theme,
    closeBehavior,
    rawHtmlPolicy,
    annotationStorage,
    backupBusy,
    autoCheckUpdates,
    rememberWindowBounds = true,
    preferences,
    systemFonts = [],
    appVersion,
    updateAvailableVersion,
    checkingUpdate,
    updatePhase = 'idle',
    availableUpdate = null,
    updateProgress = null,
    updateErrorMessage = null,
    allowCloseWhileInstalling = false,
    trayAvailable,
    readingStats = null,
    dictionaryInfo = null,
    disabled = false,
    onClose,
    onChangeTheme,
    onChangePreferences,
    onRequestSystemFonts,
    onPickDictionary,
    onClearDictionary,
    onChangeRememberWindowBounds,
    onResetWindowBounds,
    onChangeCloseBehavior,
    onChangeRawHtmlPolicy,
    onChangeAnnotationStorage,
    onExportBackup,
    onImportBackup,
    onChangeAutoCheckUpdates,
    onCheckUpdates,
    onInstallUpdate,
    onOpenRelease,
    onOpenShortcuts,
  }: Props = $props();

  let dialogEl = $state<HTMLDivElement | null>(null);
  let closeBtnEl = $state<HTMLButtonElement | null>(null);
  let uiFontInputEl = $state<HTMLInputElement | null>(null);
  let uiFontDraft = $state('');
  let uiFontFocused = $state(false);
  let skipNextUiFontBlur = false;
  let previouslyFocused: HTMLElement | null = null;

  const uiFontPresets: { value: FontFamilyPreset; label: string }[] = [
    { value: 'system', label: '系统' },
    { value: 'sans', label: '无衬线' },
    { value: 'serif', label: '衬线' },
    { value: 'kai', label: '楷体' },
  ];

  const currentUiFontSize = $derived(
    clampUiFontSize(preferences?.uiFontSize ?? DEFAULT_UI_FONT_SIZE),
  );

  function stepUiFontSize(delta: number) {
    if (!preferences || !onChangePreferences) return;
    const next = clampUiFontSize(currentUiFontSize + delta);
    if (next === currentUiFontSize) return;
    onChangePreferences({ ...preferences, uiFontSize: next });
  }

  function resetUiFontSize() {
    if (!preferences || !onChangePreferences) return;
    onChangePreferences({ ...preferences, uiFontSize: DEFAULT_UI_FONT_SIZE });
  }

  $effect(() => {
    if (!open || !preferences) return;
    if (!uiFontFocused) {
      uiFontDraft = preferences.customUiFontFamily ?? '';
    }
  });

  const filteredUiFonts = $derived.by(() => {
    if (!systemFonts || systemFonts.length === 0) return [];
    const q = uiFontDraft.trim().toLowerCase();
    if (!q) return systemFonts.slice(0, 240);
    return systemFonts.filter((f) => f.toLowerCase().includes(q)).slice(0, 240);
  });

  function commitCustomUiFont() {
    if (!preferences || !onChangePreferences) return;
    const cleaned = sanitizeCustomFontName(uiFontDraft);
    uiFontDraft = cleaned;
    if (cleaned === (preferences.customUiFontFamily ?? '')) return;
    onChangePreferences({ ...preferences, customUiFontFamily: cleaned });
  }

  const effectivePhase = $derived<UpdateDialogPhase>(
    checkingUpdate
      ? 'checking'
      : updatePhase === 'idle' && availableUpdate
        ? 'available'
        : updatePhase,
  );
  const isUpdateBusy = $derived(
    effectivePhase === 'downloading' ||
      (effectivePhase === 'installing' && !allowCloseWhileInstalling),
  );
  const isActiveTransfer = $derived(
    effectivePhase === 'downloading' || effectivePhase === 'installing',
  );
  const progressPercent = $derived.by(() => {
    if (!updateProgress || !updateProgress.totalBytes || updateProgress.totalBytes <= 0) {
      return null;
    }
    return Math.min(
      100,
      Math.round((updateProgress.downloadedBytes / updateProgress.totalBytes) * 100),
    );
  });

  function formatBytes(bytes: number): string {
    if (bytes >= 1024 * 1024) {
      return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
    }
    return `${Math.max(1, Math.round(bytes / 1024))} KiB`;
  }

  function requestClose() {
    if (isUpdateBusy) return;
    onClose();
  }

  const themeOptions: { value: ThemeMode; label: string; swatchClass: string }[] = [
    { value: 'system', label: '自动', swatchClass: 'swatch-system' },
    { value: 'light', label: '浅色', swatchClass: 'swatch-light' },
    { value: 'sepia', label: '护眼', swatchClass: 'swatch-sepia' },
    { value: 'dark', label: '深色', swatchClass: 'swatch-dark' },
  ];

  $effect(() => {
    if (!open || embeddedMobile) return;
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    void tick().then(() => {
      if (!open) return;
      (closeBtnEl ?? dialogEl)?.focus();
    });

    const onKey = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (backupBusy) return;
      if (
        document.querySelector(
          '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"], [data-modal-layer="rename-dialog"], [data-modal-layer="export-pdf-dialog"]',
        ) !== null
      ) {
        return;
      }
      if (event.key === 'Escape') {
        const targetEl = event.target instanceof HTMLElement ? event.target : null;
        const activeEl = document.activeElement instanceof HTMLElement ? document.activeElement : null;
        if (targetEl?.dataset?.escapeLocal === 'true' || activeEl?.dataset?.escapeLocal === 'true') {
          return;
        }
        event.preventDefault();
        event.stopImmediatePropagation();
        requestClose();
        return;
      }
      if (event.key === 'Tab' && dialogEl) {
        const focusables = Array.from(
          dialogEl.querySelectorAll<HTMLElement>(
            'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
          ),
        );
        if (focusables.length === 0) return;
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        const active = document.activeElement;
        if (event.shiftKey) {
          if (active === first || !dialogEl.contains(active)) {
            event.preventDefault();
            last.focus();
          }
        } else if (active === last || !dialogEl.contains(active)) {
          event.preventDefault();
          first.focus();
        }
      }
    };

    window.addEventListener('keydown', onKey, true);
    return () => {
      window.removeEventListener('keydown', onKey, true);
      if (previouslyFocused && document.contains(previouslyFocused)) {
        previouslyFocused.focus();
      }
      previouslyFocused = null;
    };
  });

  $effect(() => {
    const isOpen = open;
    const phase = effectivePhase;
    if (!isOpen || phase === 'idle') return;
    void tick().then(() => {
      if (open && dialogEl) {
        dialogEl.scrollTo?.({ top: dialogEl.scrollHeight, behavior: 'smooth' });
      }
    });
  });
</script>

{#if open}
  <div
    class="settings-backdrop"
    class:embedded-mobile={embeddedMobile}
    data-modal-layer={embeddedMobile ? undefined : 'app-settings-modal'}
    role="presentation"
    onclick={embeddedMobile ? undefined : requestClose}
  >
    <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_noninteractive_element_interactions -->
    <div
      bind:this={dialogEl}
      class="settings-modal"
      class:embedded-mobile={embeddedMobile}
      role={embeddedMobile ? 'region' : 'dialog'}
      aria-modal={embeddedMobile ? undefined : 'true'}
      aria-label="外观与应用设置"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
    >
      <div class="sm-header">
        <h2>外观与应用设置</h2>
        {#if !embeddedMobile}
          <button
            bind:this={closeBtnEl}
            type="button"
            class="sm-close"
            aria-label="关闭设置"
            disabled={isUpdateBusy}
            onclick={requestClose}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M6 6l12 12M18 6L6 18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
            </svg>
          </button>
        {/if}
      </div>

      <div class="sm-content">
        <section class="sm-section">
          <div class="sm-section-label">主题风格</div>
          <div class="sm-theme-grid">
            {#each themeOptions as option}
              <button
                type="button"
                class="sm-theme-pill"
                class:selected={theme === option.value}
                {disabled}
                onclick={() => onChangeTheme(option.value)}
              >
                <span class={`swatch ${option.swatchClass}`} aria-hidden="true"></span>
                <span>{option.label}</span>
              </button>
            {/each}
          </div>

          {#if preferences && onChangePreferences}
            <div class="sm-preset-label">纸感配色预设</div>
            <div class="sm-preset-grid" role="group" aria-label="纸感配色预设">
              {#each PAPER_THEME_PRESETS as preset (preset.id)}
                {@const active = (preferences.paperPreset ?? 'default') === preset.id}
                <button
                  type="button"
                  class="sm-preset-chip"
                  class:selected={active}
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
                    class="sm-preset-swatch"
                    style={`background:${preset.swatchPaper};border-color:${preset.swatchAccent}`}
                    aria-hidden="true"
                  ></span>
                  <span>{preset.label}</span>
                </button>
              {/each}
            </div>

            {#if preferences.paperPreset === 'custom'}
              {@const custom = preferences.customThemeColors ?? DEFAULT_CUSTOM_THEME_COLORS}
              <div class="sm-custom-colors">
                {#each [
                  { key: 'bgApp', label: '应用底色' },
                  { key: 'bgPaper', label: '纸张背景' },
                  { key: 'textPrimary', label: '正文文字' },
                  { key: 'textAccent', label: '强调色' },
                ] as const as field (field.key)}
                  <label class="sm-color-field">
                    <span>{field.label}</span>
                    <input
                      type="color"
                      {disabled}
                      value={sanitizeHexColor(custom[field.key]) ??
                        (DEFAULT_CUSTOM_THEME_COLORS[field.key] ?? '#faf9f5').toLowerCase()}
                      oninput={(e) => {
                        const val = sanitizeHexColor((e.currentTarget as HTMLInputElement).value);
                        if (!val) return;
                        onChangePreferences({
                          ...preferences,
                          paperPreset: 'custom',
                          customThemeColors: {
                            ...DEFAULT_CUSTOM_THEME_COLORS,
                            ...custom,
                            [field.key]: val,
                          },
                        });
                      }}
                    />
                  </label>
                {/each}
                <button
                  type="button"
                  class="sm-color-reset"
                  {disabled}
                  onclick={() =>
                    onChangePreferences({
                      ...preferences,
                      customThemeColors: { ...DEFAULT_CUSTOM_THEME_COLORS },
                    })}
                >
                  恢复默认
                </button>
              </div>
            {/if}
          {/if}
        </section>

        <section class="sm-section">
          <div class="sm-section-label">界面与窗口</div>

          {#if preferences && onChangePreferences}
            <div class="sm-row">
              <div>
                <div class="sm-row-title">界面字体</div>
                <div class="sm-row-hint">应用于书架、标题栏与设置界面</div>
              </div>
              <div class="sm-seg sm-seg-4">
                {#each uiFontPresets as preset}
                  <button
                    type="button"
                    class:selected={(preferences.uiFontFamily ?? 'system') === preset.value}
                    {disabled}
                    onclick={() =>
                      onChangePreferences({ ...preferences, uiFontFamily: preset.value })}
                  >
                    {preset.label}
                  </button>
                {/each}
              </div>
            </div>

            <div class="sm-ui-font-picker">
              <div class="sm-custom-font">
                <input
                  type="text"
                  bind:this={uiFontInputEl}
                  bind:value={uiFontDraft}
                  {disabled}
                  maxlength="64"
                  placeholder="搜索或输入系统界面字体（留空使用预设）"
                  aria-label="自定义界面字体名称"
                  data-escape-local="true"
                  onfocus={() => {
                    uiFontFocused = true;
                    onRequestSystemFonts?.();
                  }}
                  onblur={() => {
                    uiFontFocused = false;
                    if (skipNextUiFontBlur) {
                      skipNextUiFontBlur = false;
                      return;
                    }
                    commitCustomUiFont();
                  }}
                  onkeydown={(e) => {
                    if (e.isComposing || e.keyCode === 229) return;
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      skipNextUiFontBlur = true;
                      commitCustomUiFont();
                      uiFontInputEl?.blur();
                    } else if (e.key === 'Escape') {
                      e.preventDefault();
                      e.stopPropagation();
                      skipNextUiFontBlur = true;
                      uiFontDraft = preferences.customUiFontFamily ?? '';
                      uiFontInputEl?.blur();
                    }
                  }}
                />
                {#if uiFontDraft}
                  <button
                    type="button"
                    class="sm-clear-btn"
                    aria-label="清空自定义界面字体"
                    onmousedown={(e) => e.preventDefault()}
                    onclick={() => {
                      uiFontDraft = '';
                      onChangePreferences({ ...preferences, customUiFontFamily: '' });
                    }}
                  >
                    ×
                  </button>
                {/if}
              </div>
              {#if uiFontFocused && filteredUiFonts.length > 0}
                <div class="sm-font-dropdown" role="listbox" aria-label="系统已安装界面字体">
                  {#each filteredUiFonts as fontName (fontName)}
                    <button
                      type="button"
                      role="option"
                      class="sm-font-option"
                      class:selected={(preferences.customUiFontFamily ?? '').toLowerCase() === fontName.toLowerCase()}
                      aria-selected={(preferences.customUiFontFamily ?? '').toLowerCase() === fontName.toLowerCase()}
                      style={`font-family: "${fontName}", var(--ui-font-family);`}
                      onmousedown={(e) => e.preventDefault()}
                      onclick={() => {
                        const cleaned = sanitizeCustomFontName(fontName);
                        uiFontDraft = cleaned;
                        skipNextUiFontBlur = true;
                        onChangePreferences({ ...preferences, customUiFontFamily: cleaned });
                        uiFontInputEl?.blur();
                      }}
                    >
                      {fontName}
                    </button>
                  {/each}
                </div>
              {/if}
            </div>

            <div class="sm-row">
              <div>
                <div class="sm-row-title">界面字号</div>
                <div class="sm-row-hint">调整书架、侧栏与弹窗文字大小（12–18px）</div>
              </div>
              <div class="sm-ui-size-ctrl">
                {#if currentUiFontSize !== DEFAULT_UI_FONT_SIZE}
                  <button
                    type="button"
                    class="sm-action-btn sm-action-compact"
                    {disabled}
                    onclick={resetUiFontSize}
                  >
                    默认
                  </button>
                {/if}
                <div class="sm-stepper" aria-label="界面字号调节">
                  <button
                    type="button"
                    aria-label="减小界面字号"
                    disabled={disabled || currentUiFontSize <= MIN_UI_FONT_SIZE}
                    onclick={() => stepUiFontSize(-1)}
                  >
                    -
                  </button>
                  <span>{currentUiFontSize}px</span>
                  <button
                    type="button"
                    aria-label="增大界面字号"
                    disabled={disabled || currentUiFontSize >= MAX_UI_FONT_SIZE}
                    onclick={() => stepUiFontSize(1)}
                  >
                    +
                  </button>
                </div>
              </div>
            </div>
          {/if}

          {#if onChangeRememberWindowBounds}
            <div class="sm-row">
              <div>
                <div class="sm-row-title">记住窗口大小与位置</div>
                <div class="sm-row-hint">重启后恢复上次普通窗口尺寸与位置</div>
              </div>
              <div class="sm-window-bounds-ctrl">
                <div class="sm-seg sm-seg-2">
                  <button
                    type="button"
                    class:selected={rememberWindowBounds}
                    {disabled}
                    onclick={() => onChangeRememberWindowBounds(true)}
                  >
                    开启
                  </button>
                  <button
                    type="button"
                    class:selected={!rememberWindowBounds}
                    {disabled}
                    onclick={() => onChangeRememberWindowBounds(false)}
                  >
                    关闭
                  </button>
                </div>
                {#if onResetWindowBounds}
                  <button
                    type="button"
                    class="sm-action-btn sm-action-compact"
                    {disabled}
                    onclick={onResetWindowBounds}
                  >
                    重置大小
                  </button>
                {/if}
              </div>
            </div>
          {/if}

          <div class="sm-row">
            <div>
              <div class="sm-row-title">关闭主窗口时</div>
              <div class="sm-row-hint">选择默认关闭行为</div>
            </div>
            <div class="sm-seg sm-seg-3">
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
        </section>

        <section class="sm-section">
          <div class="sm-section-label">阅读与安全</div>

          <div class="sm-row">
            <div>
              <div class="sm-row-title">内嵌 HTML</div>
              <div class="sm-row-hint">安全白名单清洗，始终拦截脚本与事件</div>
            </div>
            <div class="sm-seg sm-seg-2">
              <button
                type="button"
                class:selected={rawHtmlPolicy === 'omit'}
                {disabled}
                onclick={() => onChangeRawHtmlPolicy('omit')}
              >
                关闭
              </button>
              <button
                type="button"
                class:selected={rawHtmlPolicy === 'sanitized'}
                {disabled}
                onclick={() => onChangeRawHtmlPolicy('sanitized')}
              >
                安全渲染
              </button>
            </div>
          </div>

          {#if onPickDictionary}
            <div class="sm-row">
              <div>
                <div class="sm-row-title">离线词典</div>
                <div class="sm-row-hint" title={dictionaryInfo?.path ?? ''}>
                  {#if dictionaryInfo}
                    {dictionaryInfo.name} · {dictionaryInfo.entryCount.toLocaleString()} 词条（{dictionaryInfo.format.toUpperCase()}）
                  {:else}
                    支持 StarDict (.ifo) 或 TSV / TXT / JSON 本地词库
                  {/if}
                </div>
              </div>
              <div class="sm-btn-pair">
                <button
                  type="button"
                  class="sm-action-btn"
                  {disabled}
                  onclick={() => onPickDictionary()}
                >
                  {dictionaryInfo ? '更换' : '选择词典'}
                </button>
                {#if dictionaryInfo && onClearDictionary}
                  <button
                    type="button"
                    class="sm-action-btn"
                    {disabled}
                    onclick={() => onClearDictionary()}
                  >
                    移除
                  </button>
                {/if}
              </div>
            </div>
          {/if}
        </section>

        <section class="sm-section">
          <div class="sm-section-label">数据与备份</div>

          <div class="sm-row">
            <div>
              <div class="sm-row-title">批注存储位置</div>
              <div class="sm-row-hint">便携模式写入工作区 .reed/annotations/</div>
            </div>
            <div class="sm-seg sm-seg-2">
              <button
                type="button"
                class:selected={annotationStorage === 'app-data'}
                disabled={disabled || backupBusy}
                onclick={() => onChangeAnnotationStorage('app-data')}
              >
                应用目录
              </button>
              <button
                type="button"
                class:selected={annotationStorage === 'workspace-portable'}
                disabled={disabled || backupBusy}
                onclick={() => onChangeAnnotationStorage('workspace-portable')}
              >
                工作区 .reed
              </button>
            </div>
          </div>

          <div class="sm-row sm-backup">
            <div>
              <div class="sm-row-title">阅读数据备份</div>
              <div class="sm-row-hint">可选偏好、批注、书签、进度等 8 项，不含书籍原文。</div>
            </div>
            <div class="sm-btn-pair">
              <button
                type="button"
                class="sm-action-btn"
                disabled={disabled || backupBusy}
                onclick={onExportBackup}
              >
                {backupBusy ? '处理中...' : '导出'}
              </button>
              <button
                type="button"
                class="sm-action-btn"
                disabled={disabled || backupBusy}
                onclick={onImportBackup}
              >
                导入
              </button>
            </div>
          </div>
          <StorageUsageCard {backupBusy} />
        </section>

        {#if readingStats}
          <section class="sm-section">
            <div class="sm-section-label">阅读统计</div>
            <div class="sm-stats-grid">
              <div class="sm-stat-card">
                <span class="sm-stat-val">{formatReadingDuration(getTodayReadingSeconds(readingStats))}</span>
                <span class="sm-stat-label">今日阅读</span>
              </div>
              <div class="sm-stat-card">
                <span class="sm-stat-val">{formatReadingDuration(getRecentDaysReadingSeconds(readingStats, 7))}</span>
                <span class="sm-stat-label">近 7 天</span>
              </div>
              <div class="sm-stat-card">
                <span class="sm-stat-val">{formatReadingDuration(readingStats.totalSeconds)}</span>
                <span class="sm-stat-label">累计阅读</span>
              </div>
            </div>
          </section>
        {/if}

        <section class="sm-section">
          <div class="sm-section-label">更新与关于</div>

          <div class="sm-row">
            <div>
              <div class="sm-row-title">启动时静默检查更新</div>
              <div class="sm-row-hint">留白 · Reed v{appVersion}</div>
            </div>
            <div class="sm-seg sm-seg-2">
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

          {#if effectivePhase === 'checking'}
            <div class="sm-update-box checking" role="status">
              <span class="sm-spinner" aria-hidden="true"></span>
              <span>正在向 GitHub Releases 检查更新...</span>
            </div>
          {:else if effectivePhase === 'up-to-date'}
            <div class="sm-update-box ok" role="status">
              <span>当前已是最新版本 <strong>v{appVersion}</strong></span>
              {#if onOpenRelease}
                <button
                  type="button"
                  class="sm-inline-link"
                  onclick={() => onOpenRelease(RELEASES_LATEST_URL)}
                >
                  查看历史版本
                </button>
              {/if}
            </div>
          {:else if effectivePhase === 'error'}
            <div class="sm-update-box error" role="alert">
              <span class="sm-update-err-text">
                {updateErrorMessage ?? '无法连接到更新源，请检查网络或代理设置后重试。'}
              </span>
              {#if onOpenRelease}
                <button
                  type="button"
                  class="sm-inline-link"
                  onclick={() => onOpenRelease(availableUpdate?.releaseUrl ?? RELEASES_LATEST_URL)}
                >
                  前往 Releases
                </button>
              {/if}
            </div>
          {:else if (effectivePhase === 'available' || isActiveTransfer) && availableUpdate}
            <div class="sm-update-card" role="status">
              <div class="sm-update-card-head">
                <strong>
                  发现新版本 v{availableUpdate.currentVersion} → v{availableUpdate.latestVersion}
                </strong>
                {#if availableUpdate.pubDate}
                  <span class="sm-update-date">{availableUpdate.pubDate}</span>
                {/if}
              </div>

              {#if availableUpdate.notes}
                <div class="sm-update-notes" aria-label="更新说明">
                  <pre>{availableUpdate.notes}</pre>
                </div>
              {/if}

              {#if !availableUpdate.canAutoInstall}
                <div class="sm-update-hint">
                  {#if availableUpdate.installKind === 'dev'}
                    当前为开发构建，不会自动覆盖可执行文件，请前往 Releases 页面下载正式版。
                  {:else}
                    当前为便携版（绿色版），不支持直接覆盖安装，请前往 GitHub Releases 下载最新便携包。
                  {/if}
                </div>
              {/if}

              {#if isActiveTransfer}
                <div class="sm-progress-wrap">
                  <div class="sm-progress-meta">
                    <span>
                      {effectivePhase === 'installing'
                        ? allowCloseWhileInstalling
                          ? '安装器已启动，若已取消系统授权可关闭设置。'
                          : '校验通过，正在启动安装器并重启...'
                        : '正在下载更新包并准备签名校验...'}
                    </span>
                    {#if updateProgress}
                      <span class="sm-progress-num">
                        {#if progressPercent !== null}
                          {progressPercent}%
                        {:else}
                          {formatBytes(updateProgress.downloadedBytes)}
                        {/if}
                      </span>
                    {/if}
                  </div>
                  <div class="sm-progress-track">
                    <div
                      class="sm-progress-fill"
                      class:indeterminate={progressPercent === null || effectivePhase === 'installing'}
                      style={progressPercent !== null && effectivePhase === 'downloading'
                        ? `width: ${progressPercent}%`
                        : undefined}
                    ></div>
                  </div>
                </div>
              {:else}
                <div class="sm-update-actions">
                  {#if onOpenRelease}
                    <button
                      type="button"
                      class="sm-action-btn"
                      onclick={() => onOpenRelease(availableUpdate.releaseUrl)}
                    >
                      前往 Releases
                    </button>
                  {/if}
                  {#if availableUpdate.canAutoInstall && onInstallUpdate}
                    <button
                      type="button"
                      class="sm-action-btn primary"
                      onclick={onInstallUpdate}
                    >
                      下载并安装
                    </button>
                  {:else if onOpenRelease}
                    <button
                      type="button"
                      class="sm-action-btn primary"
                      onclick={() => onOpenRelease(availableUpdate.releaseUrl)}
                    >
                      前往下载便携版
                    </button>
                  {/if}
                </div>
              {/if}
            </div>
          {/if}

          <div class="sm-footer-row">
            <button
              type="button"
              class="sm-action-btn"
              disabled={isUpdateBusy}
              onclick={() => {
                onClose();
                onOpenShortcuts();
              }}
            >
              快捷键说明
            </button>
            <button
              type="button"
              class="sm-action-btn"
              class:has-update={effectivePhase === 'idle' && updateAvailableVersion !== null && !availableUpdate}
              disabled={disabled || checkingUpdate || isActiveTransfer}
              onclick={onCheckUpdates}
            >
              {#if checkingUpdate || effectivePhase === 'checking'}
                检查中...
              {:else if effectivePhase === 'error'}
                重试检查
              {:else if effectivePhase === 'up-to-date' || (effectivePhase === 'available' && availableUpdate)}
                重新检查
              {:else if updateAvailableVersion && !availableUpdate}
                发现新版本 v{updateAvailableVersion}
              {:else}
                检查更新
              {/if}
            </button>
          </div>
        </section>
      </div>
    </div>
  </div>
{/if}

<style>
  .settings-backdrop {
    position: fixed;
    inset: 0;
    z-index: 200;
    background: rgba(12, 14, 18, 0.42);
    backdrop-filter: blur(4px);
    display: grid;
    place-items: center;
    padding: 24px;
  }

  .settings-modal {
    width: min(490px, 100%);
    max-height: calc(100vh - 48px);
    overflow-y: auto;
    border-radius: 16px;
    background: var(--bg-paper);
    border: 1px solid color-mix(in srgb, var(--text-muted) 16%, transparent);
    box-shadow: var(--shadow-popover);
    color: var(--text-primary);
    padding: 18px 20px 20px;
    outline: none;
  }

  .sm-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 14px;
  }

  .sm-header h2 {
    margin: 0;
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .sm-close {
    width: 28px;
    height: 28px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    display: grid;
    place-items: center;
    cursor: pointer;
  }

  .sm-close:hover {
    background: var(--bg-pill);
    color: var(--text-primary);
  }

  .sm-close svg {
    width: 16px;
    height: 16px;
  }

  .sm-content {
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .sm-section {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .sm-section-label {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-muted);
    letter-spacing: 0.03em;
  }

  .sm-stats-grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
  }

  .sm-stat-card {
    padding: 10px 8px;
    border-radius: 10px;
    background: var(--bg-pill);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 3px;
  }

  .sm-stat-val {
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
    font-variant-numeric: tabular-nums;
    text-align: center;
  }

  .sm-stat-label {
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .sm-theme-grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 8px;
  }

  .sm-theme-pill {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 10px 6px;
    border: none;
    border-radius: 12px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .sm-theme-pill.selected {
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 600;
  }

  .swatch {
    width: 22px;
    height: 22px;
    border-radius: 999px;
    box-shadow: inset 0 0 0 1px rgba(0, 0, 0, 0.14);
  }
  .swatch-system {
    background: linear-gradient(135deg, #faf9f5 50%, #20232a 50%);
  }
  .swatch-light {
    background: #faf9f5;
  }
  .swatch-sepia {
    background: #f3e8ce;
  }
  .swatch-dark {
    background: #20232a;
  }

  .sm-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .sm-row-title {
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-primary);
  }

  .sm-row-hint {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    margin-top: 2px;
  }

  .sm-seg {
    flex: 0 0 auto;
    display: grid;
    gap: 3px;
    padding: 3px;
    border-radius: 999px;
    background: var(--bg-pill);
  }

  .sm-seg-2 {
    grid-template-columns: repeat(2, minmax(66px, auto));
  }

  .sm-seg-3 {
    grid-template-columns: repeat(3, minmax(46px, auto));
  }

  .sm-seg-4 {
    grid-template-columns: repeat(4, minmax(42px, auto));
  }

  .sm-window-bounds-ctrl {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .sm-action-compact {
    height: 30px;
    padding: 0 11px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    white-space: nowrap;
  }

  .sm-ui-font-picker {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-top: -2px;
  }

  .sm-custom-font {
    position: relative;
    display: flex;
    align-items: center;
  }

  .sm-custom-font input {
    width: 100%;
    height: 30px;
    padding: 0 28px 0 11px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    outline: none;
  }

  .sm-custom-font input:focus {
    background: var(--bg-pill-hover);
  }

  .sm-clear-btn {
    position: absolute;
    right: 6px;
    width: 20px;
    height: 20px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(14px * var(--ui-font-scale, 1));
    line-height: 1;
    display: grid;
    place-items: center;
    cursor: pointer;
    padding: 0;
  }

  .sm-clear-btn:hover {
    color: var(--text-primary);
  }

  .sm-font-dropdown {
    display: block;
    max-height: 168px;
    overflow-y: auto;
    padding: 4px;
    border-radius: 10px;
    background: var(--bg-pill);
  }

  .sm-font-option {
    display: block;
    width: 100%;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    line-height: 1.45;
    text-align: left;
    padding: 5px 9px;
    margin-bottom: 1px;
    cursor: pointer;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sm-font-option:last-child {
    margin-bottom: 0;
  }

  .sm-font-option:hover {
    background: var(--bg-hover);
  }

  .sm-font-option.selected {
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 500;
  }

  .sm-ui-size-ctrl {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .sm-stepper {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 999px;
    background: var(--bg-pill);
  }

  .sm-stepper button {
    width: 24px;
    height: 24px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-primary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
    line-height: 1;
    display: grid;
    place-items: center;
    padding: 0;
    cursor: pointer;
  }

  .sm-stepper button:hover:not(:disabled) {
    background: var(--bg-seg-active, var(--bg-paper));
  }

  .sm-stepper button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .sm-stepper span {
    min-width: 40px;
    text-align: center;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-primary);
    font-variant-numeric: tabular-nums;
  }

  .sm-seg button {
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    min-height: 24px;
    height: auto;
    padding: 3px 10px;
    border-radius: 999px;
    cursor: pointer;
    white-space: nowrap;
  }

  .sm-seg button.selected {
    background: var(--bg-seg-active, var(--bg-paper));
    color: var(--text-primary);
    font-weight: 600;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.14);
  }

  .sm-btn-pair {
    display: inline-flex;
    gap: 6px;
  }

  .sm-backup .sm-row-hint { color: var(--text-secondary); }
  .sm-backup .sm-action-btn { min-height: 44px; min-width: 44px; }

  .sm-action-btn {
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 500;
    min-height: 28px;
    height: auto;
    padding: 4px 13px;
    cursor: pointer;
  }

  .sm-action-btn:hover:not(:disabled) {
    background: var(--bg-pill-hover);
  }

  .sm-action-btn.has-update {
    background: var(--bg-active);
    color: var(--text-accent);
  }

  .sm-action-btn.primary {
    background: var(--text-accent);
    color: var(--bg-paper);
  }

  .sm-action-btn.primary:hover:not(:disabled) {
    filter: brightness(1.06);
  }

  .sm-action-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .sm-update-box {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 9px 12px;
    border-radius: 10px;
    background: var(--bg-pill);
    font-size: calc(12px * var(--ui-font-scale, 1));
    line-height: 1.5;
    color: var(--text-secondary);
  }

  .sm-update-box.checking {
    justify-content: flex-start;
  }

  .sm-update-box.error {
    align-items: flex-start;
    flex-direction: column;
    gap: 6px;
    background: var(--error-bg);
    color: var(--error-text);
    border: 1px solid var(--error-border);
  }

  .sm-update-err-text {
    word-break: break-word;
  }

  .sm-spinner {
    width: 13px;
    height: 13px;
    border-radius: 50%;
    border: 2px solid color-mix(in srgb, var(--text-accent) 25%, transparent);
    border-top-color: var(--text-accent);
    animation: sm-spin 0.75s linear infinite;
    flex-shrink: 0;
  }

  @keyframes sm-spin {
    to {
      transform: rotate(360deg);
    }
  }

  .sm-inline-link {
    flex: 0 0 auto;
    border: none;
    background: transparent;
    color: var(--text-accent);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    padding: 0;
    cursor: pointer;
    white-space: nowrap;
  }

  .sm-inline-link:hover {
    text-decoration: underline;
  }

  .sm-update-card {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 11px 12px;
    border-radius: 12px;
    background: var(--bg-pill);
  }

  .sm-update-card-head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    color: var(--text-primary);
  }

  .sm-update-date {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .sm-update-notes {
    max-height: 150px;
    overflow-y: auto;
    padding: 8px 10px;
    border-radius: 8px;
    background: var(--bg-paper);
  }

  .sm-update-notes pre {
    margin: 0;
    font-family: inherit;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    line-height: 1.55;
    color: var(--text-secondary);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .sm-update-hint {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    line-height: 1.5;
    color: var(--text-muted);
  }

  .sm-update-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }

  .sm-progress-wrap {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .sm-progress-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
  }

  .sm-progress-num {
    font-variant-numeric: tabular-nums;
    color: var(--text-accent);
    font-weight: 500;
  }

  .sm-progress-track {
    height: 5px;
    border-radius: 999px;
    overflow: hidden;
    background: color-mix(in srgb, var(--text-muted) 20%, transparent);
  }

  .sm-progress-fill {
    height: 100%;
    border-radius: 999px;
    background: var(--text-accent);
    transition: width 0.14s ease;
  }

  .sm-progress-fill.indeterminate {
    width: 42%;
    animation: sm-pulse-slide 1.2s ease-in-out infinite;
  }

  @keyframes sm-pulse-slide {
    0% {
      transform: translateX(-100%);
    }
    100% {
      transform: translateX(250%);
    }
  }

  .sm-footer-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-top: 6px;
  }

  .sm-preset-label {
    margin: 12px 0 6px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .sm-preset-grid {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .sm-preset-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 10px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .sm-preset-chip.selected {
    border-color: var(--text-accent);
    background: var(--bg-active);
    color: var(--text-primary);
    font-weight: 560;
  }

  .sm-preset-swatch {
    width: 11px;
    height: 11px;
    border-radius: 999px;
    border: 2px solid;
    flex-shrink: 0;
  }

  .sm-custom-colors {
    margin-top: 10px;
    padding: 10px 12px;
    border-radius: 10px;
    background: var(--bg-pill);
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
  }

  .sm-color-field {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
  }

  .sm-color-field input[type='color'] {
    width: 24px;
    height: 22px;
    padding: 0;
    border: 1px solid var(--border-subtle);
    border-radius: 5px;
    background: transparent;
    cursor: pointer;
  }

  .settings-backdrop.embedded-mobile {
    position: static;
    inset: auto;
    z-index: auto;
    background: var(--bg-app);
    backdrop-filter: none;
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    padding: 0;
    overflow-y: auto;
  }

  .settings-modal.embedded-mobile {
    width: 100%;
    max-height: none;
    border-radius: 0;
    border: none;
    box-shadow: none;
    background: var(--bg-app);
    padding: calc(env(safe-area-inset-top, 0px) + 16px) 16px
      calc(env(safe-area-inset-bottom, 0px) + 96px);
    overflow-y: visible;
  }

  @media (max-width: 640px) {
    .settings-backdrop:not(.embedded-mobile) {
      padding: 0;
      align-items: end;
    }

    .settings-modal:not(.embedded-mobile) {
      width: 100%;
      max-height: 92vh;
      border-bottom-left-radius: 0;
      border-bottom-right-radius: 0;
      padding: 16px 16px calc(env(safe-area-inset-bottom, 0px) + 20px);
    }
  }

  .sm-color-reset {
    margin-left: auto;
    height: 24px;
    padding: 0 10px;
    border: none;
    border-radius: 999px;
    background: var(--bg-seg-active);
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }
</style>
