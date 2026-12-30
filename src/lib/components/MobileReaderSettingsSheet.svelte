<script lang="ts">
  import type { CbzReadingMode, MobileReaderPrefs, TapZoneMode } from '../platform';
  import {
    DEFAULT_CUSTOM_THEME_COLORS,
    PAPER_THEME_PRESETS,
    sanitizeHexColor,
  } from '../themePresets';
  import { DEFAULT_READER_PREFERENCES } from '../typography';
  import type {
    ChineseVariant,
    FontFamilyPreset,
    ReaderPreferences,
    ThemeMode,
  } from '../types';

  import type { ComicSettings } from '../reader/androidComic';
  import type { LocalFont } from '../reader/androidFonts';
  import AndroidFontPicker from './AndroidFontPicker.svelte';

  interface Props {
    theme: ThemeMode;
    preferences: ReaderPreferences;
    mobilePrefs: MobileReaderPrefs;
    backupBusy?: boolean;
    disabled?: boolean;
    isCbz?: boolean;
    comic?: ComicSettings | null;
    onComic?: (settings: ComicSettings) => void;
    androidReader?: boolean;
    ttsSupported?: boolean;
    ttsActive?: boolean;
    onChangeTheme: (theme: ThemeMode) => void;
    onChangePreferences: (prefs: ReaderPreferences) => void;
    onFontRemoved?: (font: LocalFont) => void;
    onChangeMobilePrefs: (prefs: MobileReaderPrefs) => void;
    onToggleTts?: () => void;
    onExportBackup?: () => void;
    onImportBackup?: () => void;
    onOpenAppSettings?: () => void;
  }

  let {
    theme,
    preferences,
    mobilePrefs,
    backupBusy = false,
    disabled = false,
    isCbz = false,
    comic,
    onComic,
    androidReader = false,
    ttsSupported = false,
    ttsActive = false,
    onChangeTheme,
    onChangePreferences,
    onFontRemoved,
    onChangeMobilePrefs,
    onToggleTts,
    onExportBackup,
    onImportBackup,
    onOpenAppSettings,
  }: Props = $props();

  let activeTab = $state<'typo' | 'interaction'>('typo');

  const themeOptions: { value: ThemeMode; label: string }[] = [
    { value: 'system', label: '自动' },
    { value: 'light', label: '浅色' },
    { value: 'sepia', label: '护眼' },
    { value: 'dark', label: '深色' },
  ];

  const fontPresets: { value: FontFamilyPreset; label: string }[] = [
    { value: 'system', label: '无衬线' },
    { value: 'serif', label: '衬线' },
    { value: 'kai', label: '楷体' },
    { value: 'mono', label: '等宽' },
  ];

  const variantOptions: { value: ChineseVariant; label: string }[] = [
    { value: 'original', label: '原文' },
    { value: 'simplified', label: '简体' },
    { value: 'traditional', label: '繁体' },
  ];

  const turnModes = [
    { value: 'none', label: '无动画' },
    { value: 'slide', label: '滑页' },
    { value: 'cover', label: '覆盖' },
  ] as const;

  const tapZoneOptions: { value: TapZoneMode; label: string }[] = [
    { value: 'standard', label: '左右翻页' },
    { value: 'left-handed', label: '左手单手' },
    { value: 'swipe-only', label: '仅滑动' },
  ];

  const comicLayouts = [
    { value: 'strip', label: '条漫' }, { value: 'single', label: '单页' }, { value: 'double', label: '双页' },
  ] as const;
  const cbzModeOptions: { value: CbzReadingMode; label: string }[] = [
    { value: 'vertical-strip', label: '条漫竖滑' },
    { value: 'paged-ltr', label: '左→右翻页' },
    { value: 'paged-rtl', label: '日漫右→左' },
  ];

  const brightnessPercent = $derived(
    mobilePrefs.screenBrightness === null ? null : Math.round(mobilePrefs.screenBrightness * 100),
  );

  function sliderPct(value: number, min: number, max: number): string {
    const pct = Math.max(0, Math.min(100, ((value - min) / (max - min)) * 100));
    return `--slider-pct: ${pct.toFixed(1)}%`;
  }

  function updatePref<K extends keyof ReaderPreferences>(key: K, value: ReaderPreferences[K]) {
    onChangePreferences({ ...preferences, [key]: value });
  }

  function updateCustomColor(key: 'bgApp' | 'bgPaper' | 'textPrimary' | 'textAccent', raw: string) {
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

<div class="mob-settings" aria-label="移动端外观与阅读设置">
  <div class="ms-tab-bar" role="tablist" aria-label="设置分类">
    <button
      id="ms-tab-typo"
      type="button"
      role="tab"
      class="ms-tab-btn"
      class:active={activeTab === 'typo'}
      aria-selected={activeTab === 'typo'}
      aria-controls="ms-panel-typo"
      onclick={() => (activeTab = 'typo')}
    >
      排版与外观
    </button>
    <button
      id="ms-tab-interaction"
      type="button"
      role="tab"
      class="ms-tab-btn"
      class:active={activeTab === 'interaction'}
      aria-selected={activeTab === 'interaction'}
      aria-controls="ms-panel-interaction"
      onclick={() => (activeTab = 'interaction')}
    >
      阅读交互
    </button>
  </div>

  {#if activeTab === 'typo'}
    <div id="ms-panel-typo" class="ms-tabpanel" role="tabpanel" aria-labelledby="ms-tab-typo">
    <section class="ms-group">
      <div class="ms-label">纸色与主题</div>
      <div class="ms-seg ms-seg-4">
        {#each themeOptions as opt (opt.value)}
          <button
            type="button"
            class="ms-seg-btn"
            class:active={theme === opt.value}
            {disabled}
            onclick={() => onChangeTheme(opt.value)}
          >
            {opt.label}
          </button>
        {/each}
      </div>

    </section>

    <section class="ms-group">
      <div class="ms-row-head">
        <span class="ms-label">字号</span>
        <span class="ms-val">{preferences.fontSize}px</span>
      </div>
      <div class="ms-stepper">
        <button
          type="button"
          class="ms-step-btn"
          {disabled}
          aria-label="减小字号"
          onclick={() => updatePref('fontSize', Math.max(13, preferences.fontSize - 1))}
        >
          A-
        </button>
        <input
          type="range"
          min="13"
          max="24"
          step="1"
          value={preferences.fontSize}
          aria-label="字号滑块"
          class="reed-mobile-slider"
          style={sliderPct(preferences.fontSize, 13, 24)}
          {disabled}
          oninput={(e) =>
            updatePref('fontSize', Number((e.currentTarget as HTMLInputElement).value))}
        />
        <button
          type="button"
          class="ms-step-btn"
          {disabled}
          aria-label="增大字号"
          onclick={() => updatePref('fontSize', Math.min(24, preferences.fontSize + 1))}
        >
          A+
        </button>
      </div>

      <div class="ms-row-head">
        <span class="ms-label">行距</span>
        <span class="ms-val">{preferences.lineHeight.toFixed(2)}</span>
      </div>
      <input
        type="range"
        min="1.4"
        max="2.4"
        step="0.05"
        value={preferences.lineHeight}
        aria-label="行距滑块"
        class="reed-mobile-slider"
        style={sliderPct(preferences.lineHeight, 1.4, 2.4)}
        {disabled}
        oninput={(e) =>
          updatePref('lineHeight', Number((e.currentTarget as HTMLInputElement).value))}
      />

      <div class="ms-label">正文字体</div>
      <div class="ms-seg ms-seg-4">
        {#each fontPresets as f (f.value)}
          <button
            type="button"
            class="ms-seg-btn"
            class:active={(!androidReader || !preferences.customFontFamily) && (preferences.fontFamily ?? 'system') === f.value}
            {disabled}
            onclick={() => androidReader
                ? onChangePreferences({ ...preferences, fontFamily: f.value, customFontFamily: '' })
                : updatePref('fontFamily', f.value)}
          >
            {f.label}
          </button>
        {/each}
      </div>
        {#if androidReader}
          <AndroidFontPicker family={preferences.customFontFamily ?? ''} {disabled} onRemoved={onFontRemoved}
            choose={(family) => updatePref('customFontFamily', family)} />
        {/if}

      <div class="ms-row-head">
        <span class="ms-label">段距</span>
        <span class="ms-val">{(preferences.paragraphSpacing ?? 1.05).toFixed(2)}em</span>
      </div>
      <input
        type="range"
        min="0.5"
        max="2.0"
        step="0.05"
        value={preferences.paragraphSpacing ?? 1.05}
        aria-label="段距滑块"
        class="reed-mobile-slider"
        style={sliderPct(preferences.paragraphSpacing ?? 1.05, 0.5, 2.0)}
        {disabled}
        oninput={(e) =>
          updatePref('paragraphSpacing', Number((e.currentTarget as HTMLInputElement).value))}
      />

      <div class="ms-label">更多纸感与自定义配色</div>
      <div class="ms-preset-grid">
        {#each PAPER_THEME_PRESETS as preset (preset.id)}
          {@const active = (preferences.paperPreset ?? 'default') === preset.id}
          <button
            type="button"
            class="ms-preset-chip"
            class:active
            {disabled}
            aria-pressed={active}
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
              class="ms-swatch"
              style={`background: ${preset.swatchPaper}; border-color: ${preset.swatchAccent};`}
              aria-hidden="true"
            ></span>
            <span>{preset.label}</span>
          </button>
        {/each}
      </div>

      {#if preferences.paperPreset === 'custom'}
        {@const custom = preferences.customThemeColors ?? DEFAULT_CUSTOM_THEME_COLORS}
        <div class="ms-color-grid">
          <label class="ms-color-item">
            <span>背景</span>
            <input
              type="color"
              value={custom.bgApp ?? DEFAULT_CUSTOM_THEME_COLORS.bgApp}
              oninput={(e) =>
                updateCustomColor('bgApp', (e.currentTarget as HTMLInputElement).value)}
            />
          </label>
          <label class="ms-color-item">
            <span>纸面</span>
            <input
              type="color"
              value={custom.bgPaper ?? DEFAULT_CUSTOM_THEME_COLORS.bgPaper}
              oninput={(e) =>
                updateCustomColor('bgPaper', (e.currentTarget as HTMLInputElement).value)}
            />
          </label>
          <label class="ms-color-item">
            <span>文字</span>
            <input
              type="color"
              value={custom.textPrimary ?? DEFAULT_CUSTOM_THEME_COLORS.textPrimary}
              oninput={(e) =>
                updateCustomColor('textPrimary', (e.currentTarget as HTMLInputElement).value)}
            />
          </label>
          <label class="ms-color-item">
            <span>强调</span>
            <input
              type="color"
              value={custom.textAccent ?? DEFAULT_CUSTOM_THEME_COLORS.textAccent}
              oninput={(e) =>
                updateCustomColor('textAccent', (e.currentTarget as HTMLInputElement).value)}
            />
          </label>
        </div>
      {/if}
    </section>
    </div>
  {:else}
    <div
      id="ms-panel-interaction"
      class="ms-tabpanel"
      role="tabpanel"
      aria-labelledby="ms-tab-interaction"
    >
    <section class="ms-group">
      {#if comic}
        {@const book = comic}
        <div class="ms-label">本书漫画模式</div>
        <div class="ms-seg ms-seg-3">
          {#each comicLayouts as layout}
            <button type="button" class="ms-seg-btn" class:active={book.layout === layout.value}
              aria-pressed={book.layout === layout.value} {disabled}
              onclick={() => onComic?.({ ...book, layout: layout.value })}>{layout.label}</button>
          {/each}
        </div>
        {#if book.layout !== 'strip'}
          <div class="ms-label">翻页方向</div>
          <div class="ms-seg ms-seg-2">
            {#each [false, true] as rtl}
              <button type="button" class="ms-seg-btn" class:active={book.rtl === rtl}
                aria-pressed={book.rtl === rtl} {disabled}
                onclick={() => onComic?.({ ...book, rtl })}>{rtl ? '日漫右→左' : '左→右'}</button>
            {/each}
          </div>
        {/if}
        <div class="ms-row-head">
          <span class="ms-label">双指缩放 · 双击放大或还原</span>
          <span class="ms-val">{Math.round(book.scale * 100)}%</span>
        </div>
        <div class="ms-seg ms-seg-3">
          <button class="ms-seg-btn" disabled={disabled || book.scale <= 1}
            onclick={() => onComic?.({ ...book, scale: book.scale - .2 })}>缩小</button>
          <button class="ms-seg-btn" {disabled} onclick={() => onComic?.({ ...book, scale: 1 })}>还原</button>
          <button class="ms-seg-btn" disabled={disabled || book.scale >= 2.8}
            onclick={() => onComic?.({ ...book, scale: book.scale + .2 })}>放大</button>
        </div>
      {:else}
      <div class="ms-label">阅读方式</div>
      <div class="ms-seg ms-seg-2">
        <button
          type="button"
          class="ms-seg-btn"
          class:active={(preferences.readingLayout ?? 'scroll') === 'scroll'}
          {disabled}
          onclick={() => updatePref('readingLayout', 'scroll')}
        >
          竖向滚动
        </button>
        <button
          type="button"
          class="ms-seg-btn"
          class:active={(preferences.readingLayout ?? 'scroll') !== 'scroll'}
          {disabled}
          onclick={() => updatePref('readingLayout', 'paged')}
        >
          横向翻页
        </button>
      </div>

      {/if}
      {#if androidReader}
        <div class="ms-label">横向翻页动效</div>
        <div class="ms-seg ms-seg-3" role="group" aria-label="横向翻页动效">
          {#each turnModes as mode (mode.value)}
            <button
              type="button"
              class="ms-seg-btn"
              class:active={mobilePrefs.pageTurnMode === mode.value}
              aria-pressed={mobilePrefs.pageTurnMode === mode.value}
              {disabled}
              onclick={() => onChangeMobilePrefs({ ...mobilePrefs, pageTurnMode: mode.value })}
            >{mode.label}</button>
          {/each}
        </div>
      {/if}

      <div class="ms-label">点击翻页区域</div>
      <div class="ms-seg ms-seg-3">
        {#each tapZoneOptions as tz (tz.value)}
          <button
            type="button"
            class="ms-seg-btn"
            class:active={mobilePrefs.tapZoneMode === tz.value}
            {disabled}
            onclick={() => onChangeMobilePrefs({ ...mobilePrefs, tapZoneMode: tz.value })}
          >
            {tz.label}
          </button>
        {/each}
      </div>

      <div class="ms-row-head">
        <span class="ms-label">屏幕亮度</span>
        <span class="ms-val">{brightnessPercent === null ? '跟随系统' : `${brightnessPercent}%`}</span>
      </div>
      <div class="ms-stepper">
        <input
          type="range"
          min="5"
          max="100"
          step="1"
          value={brightnessPercent ?? 60}
          aria-label="屏幕亮度滑块"
          class="reed-mobile-slider"
          style={sliderPct(brightnessPercent ?? 60, 5, 100)}
          {disabled}
          oninput={(e) => {
            const pct = Number((e.currentTarget as HTMLInputElement).value);
            onChangeMobilePrefs({
              ...mobilePrefs,
              screenBrightness: Math.round(Math.min(100, Math.max(5, pct))) / 100,
            });
          }}
        />
        <button
          type="button"
          class="ms-step-btn"
          class:is-auto={brightnessPercent === null}
          {disabled}
          onclick={() => onChangeMobilePrefs({ ...mobilePrefs, screenBrightness: null })}
        >
          自动
        </button>
      </div>

      <div class="ms-label">繁简转换</div>
      <div class="ms-seg ms-seg-3">
        {#each variantOptions as v (v.value)}
          <button
            type="button"
            class="ms-seg-btn"
            class:active={(preferences.chineseVariant ?? 'original') === v.value}
            {disabled}
            onclick={() => updatePref('chineseVariant', v.value)}
          >
            {v.label}
          </button>
        {/each}
      </div>

      {#if isCbz && !comic}
        <div class="ms-label">漫画阅读模式</div>
        <div class="ms-seg ms-seg-3">
          {#each cbzModeOptions as cm (cm.value)}
            <button
              type="button"
              class="ms-seg-btn"
              class:active={mobilePrefs.cbzReadingMode === cm.value}
              {disabled}
              onclick={() => onChangeMobilePrefs({ ...mobilePrefs, cbzReadingMode: cm.value })}
            >
              {cm.label}
            </button>
          {/each}
        </div>
      {/if}

      <div class="ms-toggle-list">
        {#if androidReader}
          <div class="ms-toggle-row">
            <span>底部阅读状态栏</span>
            <button
              type="button"
              class="ms-switch"
              role="switch"
              aria-label="底部阅读状态栏"
              aria-checked={mobilePrefs.showReadingStatus}
              {disabled}
              onclick={() => onChangeMobilePrefs({
                ...mobilePrefs, showReadingStatus: !mobilePrefs.showReadingStatus,
              })}
            ></button>
          </div>
        {/if}
        <div class="ms-toggle-row">
          <span>左侧边缘滑动调亮度</span>
          <button
            type="button"
            class="ms-switch"
            role="switch"
            aria-label="左侧边缘滑动调亮度"
            aria-checked={mobilePrefs.edgeBrightnessGesture}
            {disabled}
            onclick={() =>
              onChangeMobilePrefs({
                ...mobilePrefs,
                edgeBrightnessGesture: !mobilePrefs.edgeBrightnessGesture,
              })}
          ></button>
        </div>

        <div class="ms-toggle-row">
          <span>阅读时保持屏幕常亮</span>
          <button
            type="button"
            class="ms-switch"
            role="switch"
            aria-label="阅读时保持屏幕常亮"
            aria-checked={mobilePrefs.keepScreenOn}
            {disabled}
            onclick={() =>
              onChangeMobilePrefs({ ...mobilePrefs, keepScreenOn: !mobilePrefs.keepScreenOn })}
          ></button>
        </div>

        <div class="ms-toggle-row">
          <span>沉浸隐藏系统状态栏</span>
          <button
            type="button"
            class="ms-switch"
            role="switch"
            aria-label="沉浸隐藏系统状态栏"
            aria-checked={mobilePrefs.immersiveReading}
            {disabled}
            onclick={() =>
              onChangeMobilePrefs({
                ...mobilePrefs,
                immersiveReading: !mobilePrefs.immersiveReading,
              })}
          ></button>
        </div>

        <div class="ms-toggle-row">
          <span>音量键翻页</span>
          <button
            type="button"
            class="ms-switch"
            role="switch"
            aria-label="音量键翻页"
            aria-checked={mobilePrefs.volumeKeyPaging}
            {disabled}
            onclick={() =>
              onChangeMobilePrefs({
                ...mobilePrefs,
                volumeKeyPaging: !mobilePrefs.volumeKeyPaging,
              })}
          ></button>
        </div>

        <div class="ms-toggle-row">
          <span>段落首行缩进</span>
          <button
            type="button"
            class="ms-switch"
            role="switch"
            aria-label="段落首行缩进"
            aria-checked={Boolean(preferences.paragraphIndent)}
            {disabled}
            onclick={() => updatePref('paragraphIndent', !preferences.paragraphIndent)}
          ></button>
        </div>

        <div class="ms-toggle-row">
          <span>中英盘古间距</span>
          <button
            type="button"
            class="ms-switch"
            role="switch"
            aria-label="中英盘古间距"
            aria-checked={Boolean(preferences.cjkSpacing)}
            {disabled}
            onclick={() => updatePref('cjkSpacing', !preferences.cjkSpacing)}
          ></button>
        </div>
      </div>
    </section>

    <section class="ms-actions">
      {#if ttsSupported && onToggleTts}
        <button type="button" class="ms-action-btn" {disabled} onclick={onToggleTts}>
          {ttsActive ? '停止听书' : '离线听书'}
        </button>
      {/if}
      {#if onExportBackup}
        <button
          type="button"
          class="ms-action-btn"
          disabled={disabled || backupBusy}
          onclick={onExportBackup}
        >
          导出备份
        </button>
      {/if}
      {#if onImportBackup}
        <button
          type="button"
          class="ms-action-btn"
          disabled={disabled || backupBusy}
          onclick={onImportBackup}
        >
          导入备份
        </button>
      {/if}
      {#if onOpenAppSettings}
        <button type="button" class="ms-action-btn" {disabled} onclick={onOpenAppSettings}>
          全部设置
        </button>
      {/if}
      <button
        type="button"
        class="ms-action-btn"
        {disabled}
        onclick={() =>
          onChangePreferences({
            ...DEFAULT_READER_PREFERENCES,
            paperPreset: preferences.paperPreset ?? 'default',
            customThemeColors: preferences.customThemeColors,
          })}
      >
        恢复默认排版
      </button>
    </section>
    </div>
  {/if}
</div>

<style>
  .mob-settings {
    padding: 12px 16px calc(env(safe-area-inset-bottom, 0px) + 22px);
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .ms-tab-bar {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 4px;
    padding: 4px;
    border-radius: 999px;
    background: var(--bg-elevated);
  }

  .ms-tabpanel {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .ms-tab-btn {
    min-height: 44px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .ms-tab-btn.active {
    background: var(--text-accent);
    color: var(--bg-paper);
    box-shadow: var(--shadow-sm);
    font-weight: 600;
  }

  .ms-group {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .ms-row-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .ms-label {
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-muted);
  }

  .ms-val {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }

  .ms-seg {
    display: grid;
    gap: 4px;
    padding: 4px;
    border-radius: 999px;
    background: var(--bg-elevated);
  }

  .ms-seg-2 {
    grid-template-columns: repeat(2, 1fr);
  }

  .ms-seg-3 {
    grid-template-columns: repeat(3, 1fr);
  }

  .ms-seg-4 {
    grid-template-columns: repeat(4, 1fr);
  }

  .ms-seg-btn {
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    min-height: 44px;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .ms-seg-btn.active {
    background: var(--text-accent);
    color: var(--bg-paper);
    box-shadow: var(--shadow-sm);
    font-weight: 600;
  }

  .ms-preset-grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
  }

  .ms-preset-chip {
    border: 1px solid var(--border-hairline);
    border-radius: 12px;
    background: var(--bg-elevated);
    color: var(--text-primary);
    min-height: 44px;
    padding: 6px 8px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    font-size: calc(12px * var(--ui-font-scale, 1));
  }

  .ms-preset-chip.active {
    background: var(--bg-active);
    border-color: var(--text-accent);
    color: var(--text-accent);
    font-weight: 600;
  }

  .ms-swatch {
    width: 14px;
    height: 14px;
    border-radius: 999px;
    border: 2px solid transparent;
    flex-shrink: 0;
  }

  .ms-color-grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 8px;
  }

  .ms-color-item {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
  }

  .ms-color-item input[type='color'] {
    width: 100%;
    height: 44px;
    border: 1px solid var(--border-subtle);
    border-radius: 8px;
    background: transparent;
    padding: 2px;
  }

  .ms-stepper {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .ms-stepper input[type='range'] {
    flex: 1;
  }

  .ms-step-btn {
    border: 1px solid var(--border-hairline);
    background: var(--bg-elevated);
    color: var(--text-primary);
    border-radius: 12px;
    min-width: 48px;
    min-height: 44px;
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .ms-step-btn.is-auto {
    background: var(--bg-active);
    border-color: var(--text-accent);
    color: var(--text-accent);
  }

  .ms-toggle-list {
    border-top: 1px solid var(--border-subtle);
    margin-top: 4px;
  }

  .ms-toggle-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    min-height: 48px;
    font-size: calc(14px * var(--ui-font-scale, 1));
    color: var(--text-primary);
    border-bottom: 1px solid var(--border-hairline);
  }

  .ms-switch {
    position: relative;
    width: 48px;
    height: 28px;
    border: none;
    padding: 0;
    border-radius: 999px;
    background: color-mix(in srgb, var(--text-muted) 28%, transparent);
    flex-shrink: 0;
    transition: background-color 0.16s ease;
  }

  .ms-switch::before {
    content: '';
    position: absolute;
    inset: -8px -4px;
  }

  .ms-switch::after {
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

  .ms-switch[aria-checked='true'] {
    background: var(--text-accent);
  }

  .ms-switch[aria-checked='true']::after {
    transform: translateX(20px);
  }

  .ms-actions {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 8px;
    padding-top: 6px;
  }

  .ms-action-btn {
    border: 1px solid var(--border-hairline);
    background: var(--bg-elevated);
    color: var(--text-primary);
    border-radius: 12px;
    min-height: 44px;
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 500;
  }
</style>
