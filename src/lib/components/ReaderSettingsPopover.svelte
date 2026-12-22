<script lang="ts">
  import { DEFAULT_READER_PREFERENCES, sanitizeCustomFontName } from '../typography';
  import {
    MAX_BACKGROUND_OPACITY,
    MAX_FULL_OPACITY,
    MIN_BACKGROUND_OPACITY,
    MIN_FULL_OPACITY,
    clampBackgroundOpacity,
    clampFullOpacity,
  } from '../windowMode';
  import type {
    AnnotationStorageMode,
    ChineseVariant,
    CloseBehavior,
    FontFamilyPreset,
    RawHtmlPolicy,
    ReaderPreferences,
    ReadingLayout,
    ThemeMode,
    TransparencyMode,
    WindowModePatch,
    WindowModeSnapshot,
  } from '../types';

  interface Props {
    theme: ThemeMode;
    preferences: ReaderPreferences;
    windowMode: WindowModeSnapshot;
    focusMode: boolean;
    systemFonts?: string[];
    autoScrollActive?: boolean;
    autoScrollSpeed?: number;
    ttsSupported?: boolean;
    ttsActive?: boolean;
    isPdf?: boolean;
    closeBehavior?: CloseBehavior;
    rawHtmlPolicy?: RawHtmlPolicy;
    annotationStorage?: AnnotationStorageMode;
    backupBusy?: boolean;
    autoCheckUpdates?: boolean;
    appVersion?: string;
    updateAvailableVersion?: string | null;
    checkingUpdate?: boolean;
    trayAvailable?: boolean;
    disabled?: boolean;
    onChangeTheme: (theme: ThemeMode) => void;
    onChangePreferences: (prefs: ReaderPreferences) => void;
    onRequestSystemFonts?: () => void;
    onToggleAutoScroll?: () => void;
    onChangeAutoScrollSpeed?: (speed: number) => void;
    onToggleTts?: () => void;
    onToggleFocusMode: () => void;
    onPreviewWindowMode: (patch: WindowModePatch) => void;
    onCommitWindowMode: (patch: WindowModePatch, persistRelaxed?: boolean) => void;
    onResetWindowMode: () => void;
    onChangeCloseBehavior?: (behavior: CloseBehavior) => void;
    onChangeRawHtmlPolicy?: (policy: RawHtmlPolicy) => void;
    onChangeAnnotationStorage?: (mode: AnnotationStorageMode) => void;
    onExportBackup?: () => void;
    onImportBackup?: () => void;
    onChangeAutoCheckUpdates?: (enabled: boolean) => void;
    onCheckUpdates?: () => void;
    onOpenShortcuts?: () => void;
    onClose?: () => void;
  }

  let {
    theme,
    preferences,
    windowMode,
    focusMode,
    systemFonts = [],
    autoScrollActive = false,
    autoScrollSpeed = 3,
    ttsSupported = false,
    ttsActive = false,
    isPdf = false,
    closeBehavior = 'ask',
    rawHtmlPolicy = 'omit',
    annotationStorage = 'app-data',
    backupBusy = false,
    autoCheckUpdates = true,
    appVersion = '1.4.1',
    updateAvailableVersion = null,
    checkingUpdate = false,
    trayAvailable = true,
    disabled = false,
    onChangeTheme,
    onChangePreferences,
    onRequestSystemFonts,
    onToggleAutoScroll,
    onChangeAutoScrollSpeed,
    onToggleTts,
    onToggleFocusMode,
    onPreviewWindowMode,
    onCommitWindowMode,
    onResetWindowMode,
    onChangeCloseBehavior,
    onChangeRawHtmlPolicy,
    onChangeAnnotationStorage,
    onExportBackup,
    onImportBackup,
    onChangeAutoCheckUpdates,
    onCheckUpdates,
    onOpenShortcuts,
    onClose,
  }: Props = $props();

  let activeTab = $state<'typography' | 'window' | 'app'>('typography');
  let customFontDraft = $state('');
  let customFontFocused = $state(false);
  let customFontInputEl = $state<HTMLInputElement | null>(null);
  let skipNextCustomFontBlur = false;
  let sliderCommitTimer: ReturnType<typeof setTimeout> | null = null;

  const themeOptions: { value: ThemeMode; label: string; swatchClass: string }[] = [
    { value: 'system', label: '自动', swatchClass: 'swatch-system' },
    { value: 'light', label: '浅色', swatchClass: 'swatch-light' },
    { value: 'sepia', label: '护眼', swatchClass: 'swatch-sepia' },
    { value: 'dark', label: '深色', swatchClass: 'swatch-dark' },
  ];

  const layoutOptions: { value: ReadingLayout; label: string }[] = [
    { value: 'scroll', label: '滚动' },
    { value: 'paged', label: '翻页' },
    { value: 'dual', label: '双栏' },
  ];

  const fontPresets: { value: FontFamilyPreset; label: string }[] = [
    { value: 'system', label: '无衬线' },
    { value: 'serif', label: '衬线' },
    { value: 'kai', label: '楷体' },
    { value: 'mono', label: '等宽' },
  ];

  const widthPresets: { label: string; value: number }[] = [
    { label: '窄', value: 680 },
    { label: '标准', value: 760 },
    { label: '宽', value: 900 },
    { label: '超宽', value: 1060 },
  ];

  const chineseVariantOptions: { value: ChineseVariant; label: string }[] = [
    { value: 'original', label: '原文' },
    { value: 'simplified', label: '简体' },
    { value: 'traditional', label: '繁體' },
  ];

  const filteredSystemFonts = $derived.by(() => {
    if (!systemFonts || systemFonts.length === 0) return [];
    const q = customFontDraft.trim().toLowerCase();
    const list = q
      ? systemFonts.filter((name) => name.toLowerCase().includes(q))
      : systemFonts;
    return list.slice(0, 240);
  });

  const transparencyOptions: { value: TransparencyMode; label: string }[] = [
    { value: 'off', label: '关闭' },
    { value: 'background', label: '背景透明' },
    { value: 'full', label: '全部透明' },
  ];

  $effect(() => {
    const incoming = preferences.customFontFamily ?? '';
    if (!customFontFocused) {
      customFontDraft = incoming;
    }
  });

  $effect(() => {
    return () => {
      if (sliderCommitTimer) {
        clearTimeout(sliderCommitTimer);
        sliderCommitTimer = null;
      }
    };
  });

  function stepFontSize(delta: number) {
    const next = Math.min(24, Math.max(13, preferences.fontSize + delta));
    if (next !== preferences.fontSize) {
      onChangePreferences({ ...preferences, fontSize: next });
    }
  }

  function stepLineHeight(delta: number) {
    const next = Math.min(2.2, Math.max(1.4, Math.round((preferences.lineHeight + delta) * 100) / 100));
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

  function commitCustomFont() {
    const cleaned = sanitizeCustomFontName(customFontDraft);
    customFontDraft = cleaned;
    if (cleaned !== (preferences.customFontFamily ?? '')) {
      onChangePreferences({ ...preferences, customFontFamily: cleaned });
    }
  }

  function scheduleRelaxedCommit(patch: WindowModePatch) {
    if (sliderCommitTimer) clearTimeout(sliderCommitTimer);
    sliderCommitTimer = setTimeout(() => {
      sliderCommitTimer = null;
      onCommitWindowMode(patch, true);
    }, 120);
  }
</script>

<div
  class="reader-settings-pop"
  data-popover-layer="reader-settings"
  role="dialog"
  aria-label="排版、窗口与应用设置"
>
  <div class="rs-tabs" role="tablist" aria-label="设置分类">
    <button
      type="button"
      role="tab"
      class:active={activeTab === 'typography'}
      aria-selected={activeTab === 'typography'}
      onclick={() => (activeTab = 'typography')}
    >
      排版
    </button>
    <button
      type="button"
      role="tab"
      class:active={activeTab === 'window'}
      aria-selected={activeTab === 'window'}
      onclick={() => (activeTab = 'window')}
    >
      窗口
    </button>
    <button
      type="button"
      role="tab"
      class:active={activeTab === 'app'}
      aria-selected={activeTab === 'app'}
      onclick={() => (activeTab = 'app')}
    >
      <span>应用</span>
      {#if updateAvailableVersion}
        <span class="rs-tab-dot" aria-hidden="true"></span>
      {/if}
    </button>
  </div>

  {#if activeTab === 'typography'}
    <div class="rs-body">
      <div class="rs-section">
        <span class="rs-label">主题</span>
        <div class="rs-theme-grid">
          {#each themeOptions as option}
            <button
              type="button"
              class="rs-theme-pill"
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

      <div class="rs-section">
        <span class="rs-label">阅读模式</span>
        <div class="rs-seg rs-seg-3">
          {#each layoutOptions as opt}
            <button
              type="button"
              class:selected={preferences.readingLayout === opt.value}
              {disabled}
              onclick={() => onChangePreferences({ ...preferences, readingLayout: opt.value })}
            >
              {opt.label}
            </button>
          {/each}
        </div>
      </div>

      <div class="rs-section">
        <span class="rs-label">正文字体</span>
        <div class="rs-seg rs-seg-4">
          {#each fontPresets as preset}
            <button
              type="button"
              class:selected={preferences.fontFamily === preset.value}
              {disabled}
              onclick={() => onChangePreferences({ ...preferences, fontFamily: preset.value })}
            >
              {preset.label}
            </button>
          {/each}
        </div>
      </div>

      <div class="rs-section">
        <div class="rs-custom-font">
          <input
            type="text"
            bind:this={customFontInputEl}
            bind:value={customFontDraft}
            {disabled}
            maxlength="64"
            placeholder="搜索或输入系统字体"
            aria-label="自定义字体名称"
            data-escape-local="true"
            onfocus={() => {
              customFontFocused = true;
              onRequestSystemFonts?.();
            }}
            onblur={() => {
              customFontFocused = false;
              if (skipNextCustomFontBlur) {
                skipNextCustomFontBlur = false;
                return;
              }
              commitCustomFont();
            }}
            onkeydown={(e) => {
              if (e.isComposing || e.keyCode === 229) return;
              if (e.key === 'Enter') {
                e.preventDefault();
                skipNextCustomFontBlur = true;
                commitCustomFont();
                customFontInputEl?.blur();
              } else if (e.key === 'Escape') {
                e.preventDefault();
                e.stopPropagation();
                skipNextCustomFontBlur = true;
                customFontDraft = preferences.customFontFamily ?? '';
                customFontInputEl?.blur();
              }
            }}
          />
          {#if customFontDraft}
            <button
              type="button"
              class="rs-clear-btn"
              aria-label="清空自定义字体"
              onmousedown={(e) => e.preventDefault()}
              onclick={() => {
                customFontDraft = '';
                onChangePreferences({ ...preferences, customFontFamily: '' });
              }}
            >
              ×
            </button>
          {/if}
        </div>
        {#if customFontFocused && filteredSystemFonts.length > 0}
          <div class="rs-font-dropdown" role="listbox" aria-label="系统已安装字体">
            {#each filteredSystemFonts as fontName (fontName)}
              <button
                type="button"
                role="option"
                class="rs-font-option"
                class:selected={(preferences.customFontFamily ?? '').toLowerCase() === fontName.toLowerCase()}
                aria-selected={(preferences.customFontFamily ?? '').toLowerCase() === fontName.toLowerCase()}
                style={`font-family: "${fontName}", var(--ui-font-family);`}
                onmousedown={(e) => e.preventDefault()}
                onclick={() => {
                  const cleaned = sanitizeCustomFontName(fontName);
                  customFontDraft = cleaned;
                  skipNextCustomFontBlur = true;
                  onChangePreferences({ ...preferences, customFontFamily: cleaned });
                  customFontInputEl?.blur();
                }}
              >
                {fontName}
              </button>
            {/each}
          </div>
        {/if}
      </div>

      <div class="rs-toggle-row">
        <span class="rs-label">段首缩进</span>
        <button
          type="button"
          class="rs-chip-btn"
          class:active={Boolean(preferences.paragraphIndent)}
          {disabled}
          aria-pressed={Boolean(preferences.paragraphIndent)}
          onclick={() =>
            onChangePreferences({
              ...preferences,
              paragraphIndent: !preferences.paragraphIndent,
            })}
        >
          {preferences.paragraphIndent ? '已开启' : '关闭'}
        </button>
      </div>

      <div class="rs-toggle-row">
        <span class="rs-label">中英间距</span>
        <button
          type="button"
          class="rs-chip-btn"
          class:active={Boolean(preferences.cjkSpacing)}
          {disabled}
          aria-pressed={Boolean(preferences.cjkSpacing)}
          onclick={() =>
            onChangePreferences({
              ...preferences,
              cjkSpacing: !preferences.cjkSpacing,
            })}
        >
          {preferences.cjkSpacing ? '已开启' : '关闭'}
        </button>
      </div>

      <div class="rs-section">
        <span class="rs-label">繁简转换</span>
        <div class="rs-seg rs-seg-3">
          {#each chineseVariantOptions as opt}
            <button
              type="button"
              class:selected={(preferences.chineseVariant ?? 'original') === opt.value}
              {disabled}
              onclick={() => onChangePreferences({ ...preferences, chineseVariant: opt.value })}
            >
              {opt.label}
            </button>
          {/each}
        </div>
      </div>

      <div class="rs-row">
        <span class="rs-label">字号</span>
        <div class="rs-stepper">
          <button type="button" onclick={() => stepFontSize(-1)} disabled={disabled || preferences.fontSize <= 13} aria-label="减小字号">-</button>
          <span>{preferences.fontSize}px</span>
          <button type="button" onclick={() => stepFontSize(1)} disabled={disabled || preferences.fontSize >= 24} aria-label="增大字号">+</button>
        </div>
      </div>

      <div class="rs-row">
        <span class="rs-label">行距</span>
        <div class="rs-stepper">
          <button type="button" onclick={() => stepLineHeight(-0.1)} disabled={disabled || preferences.lineHeight <= 1.4} aria-label="减小行距">-</button>
          <span>{preferences.lineHeight.toFixed(2)}</span>
          <button type="button" onclick={() => stepLineHeight(0.1)} disabled={disabled || preferences.lineHeight >= 2.2} aria-label="增大行距">+</button>
        </div>
      </div>

      <div class="rs-row">
        <span class="rs-label">段距</span>
        <div class="rs-stepper">
          <button type="button" onclick={() => stepParagraphSpacing(-0.15)} disabled={disabled || (preferences.paragraphSpacing ?? 1.05) <= 0.5} aria-label="减小段距">-</button>
          <span>{(preferences.paragraphSpacing ?? 1.05).toFixed(2)}em</span>
          <button type="button" onclick={() => stepParagraphSpacing(0.15)} disabled={disabled || (preferences.paragraphSpacing ?? 1.05) >= 2.0} aria-label="增大段距">+</button>
        </div>
      </div>

      <div class="rs-section">
        <span class="rs-label">正文宽度（{preferences.contentWidth}px）</span>
        <div class="rs-seg rs-seg-4">
          {#each widthPresets as preset}
            <button
              type="button"
              class:selected={Math.abs(preferences.contentWidth - preset.value) <= 30}
              {disabled}
              onclick={() => onChangePreferences({ ...preferences, contentWidth: preset.value })}
            >
              {preset.label}
            </button>
          {/each}
        </div>
      </div>

      <div class="rs-footer-actions">
        <button
          type="button"
          class="rs-text-btn"
          {disabled}
          onclick={() => {
            customFontDraft = '';
            onChangePreferences({
              ...DEFAULT_READER_PREFERENCES,
              uiFontFamily: preferences.uiFontFamily ?? 'system',
              customUiFontFamily: preferences.customUiFontFamily ?? '',
              uiFontSize: preferences.uiFontSize ?? 14,
            });
          }}
        >
          恢复默认排版
        </button>
      </div>
    </div>
  {:else if activeTab === 'window'}
    <div class="rs-body">
      <div class="rs-toggle-row">
        <div>
          <div class="rs-row-title">专注阅读</div>
          <div class="rs-row-hint">收起两侧栏，沉浸正文</div>
        </div>
        <button
          type="button"
          class="rs-chip-btn"
          class:active={focusMode}
          {disabled}
          aria-pressed={focusMode}
          onclick={() => onToggleFocusMode()}
        >
          {focusMode ? '已开启' : '开启'}
        </button>
      </div>

      <div class="rs-toggle-row">
        <div>
          <div class="rs-row-title">无边框模式</div>
          <div class="rs-row-hint">隐藏顶栏与侧栏，可缩为悬浮小窗</div>
        </div>
        <button
          type="button"
          class="rs-chip-btn"
          class:active={windowMode.borderless}
          {disabled}
          aria-pressed={windowMode.borderless}
          onclick={() => {
            onCommitWindowMode({ borderless: !windowMode.borderless });
            onClose?.();
          }}
        >
          {windowMode.borderless ? '已开启' : 'Alt+B'}
        </button>
      </div>

      <div class="rs-toggle-row">
        <div>
          <div class="rs-row-title">窗口置顶</div>
          <div class="rs-row-hint">保持在其他窗口上方</div>
        </div>
        <button
          type="button"
          class="rs-chip-btn"
          class:active={windowMode.alwaysOnTop}
          {disabled}
          aria-pressed={windowMode.alwaysOnTop}
          onclick={() => onCommitWindowMode({ alwaysOnTop: !windowMode.alwaysOnTop })}
        >
          {windowMode.alwaysOnTop ? '已置顶' : 'Alt+T'}
        </button>
      </div>

      <div class="rs-section">
        <span class="rs-label">透明模式</span>
        <div class="rs-seg rs-seg-3">
          {#each transparencyOptions as opt}
            <button
              type="button"
              class:selected={windowMode.transparencyMode === opt.value}
              {disabled}
              onclick={() => onCommitWindowMode({ transparencyMode: opt.value })}
            >
              {opt.label}
            </button>
          {/each}
        </div>
      </div>

      {#if windowMode.transparencyMode === 'background'}
        <div class="rs-slider-block">
          <div class="rs-row">
            <span class="rs-label">背景不透明度</span>
            <span class="rs-val">{windowMode.backgroundOpacity}%</span>
          </div>
          <input
            type="range"
            class="rs-slider"
            min={MIN_BACKGROUND_OPACITY}
            max={MAX_BACKGROUND_OPACITY}
            step="1"
            value={windowMode.backgroundOpacity}
            {disabled}
            oninput={(e) => {
              const val = clampBackgroundOpacity(Number((e.currentTarget as HTMLInputElement).value));
              onPreviewWindowMode({ backgroundOpacity: val });
              scheduleRelaxedCommit({ backgroundOpacity: val });
            }}
            onchange={(e) => {
              if (sliderCommitTimer) clearTimeout(sliderCommitTimer);
              sliderCommitTimer = null;
              const val = clampBackgroundOpacity(Number((e.currentTarget as HTMLInputElement).value));
              onCommitWindowMode({ backgroundOpacity: val }, false);
            }}
          />
          <label class="rs-check-row">
            <input
              type="checkbox"
              checked={windowMode.textHalo}
              {disabled}
              onchange={(e) =>
                onCommitWindowMode({ textHalo: (e.currentTarget as HTMLInputElement).checked })}
            />
            <span>低透明度文字柔光衬底</span>
          </label>
        </div>
      {:else if windowMode.transparencyMode === 'full'}
        <div class="rs-slider-block">
          <div class="rs-row">
            <span class="rs-label">整体不透明度</span>
            <span class="rs-val">{windowMode.fullOpacity}%</span>
          </div>
          <input
            type="range"
            class="rs-slider"
            min={MIN_FULL_OPACITY}
            max={MAX_FULL_OPACITY}
            step="1"
            value={windowMode.fullOpacity}
            {disabled}
            oninput={(e) => {
              const val = clampFullOpacity(Number((e.currentTarget as HTMLInputElement).value));
              onPreviewWindowMode({ fullOpacity: val });
              scheduleRelaxedCommit({ fullOpacity: val });
            }}
            onchange={(e) => {
              if (sliderCommitTimer) clearTimeout(sliderCommitTimer);
              sliderCommitTimer = null;
              const val = clampFullOpacity(Number((e.currentTarget as HTMLInputElement).value));
              onCommitWindowMode({ fullOpacity: val }, false);
            }}
          />
        </div>
      {/if}

      <div class="rs-toggle-row">
        <div>
          <div class="rs-row-title">窗口锁定</div>
          <div class="rs-row-hint">快捷键 Ctrl+Alt+L 可解锁</div>
        </div>
        <button
          type="button"
          class="rs-chip-btn"
          class:active={windowMode.windowLocked}
          {disabled}
          aria-pressed={windowMode.windowLocked}
          onclick={() => {
            const willLock = !windowMode.windowLocked;
            onCommitWindowMode({ windowLocked: willLock });
            if (willLock) onClose?.();
          }}
        >
          {windowMode.windowLocked ? '已锁定' : '锁定'}
        </button>
      </div>

      <label class="rs-check-row">
        <input
          type="checkbox"
          checked={windowMode.clickThroughOnWindowLock}
          {disabled}
          onchange={(e) =>
            onCommitWindowMode({
              clickThroughOnWindowLock: (e.currentTarget as HTMLInputElement).checked,
            })}
        />
        <span>锁定后启用鼠标穿透</span>
      </label>

      <div class="rs-toggle-row">
        <div>
          <div class="rs-row-title">自动滚屏</div>
          <div class="rs-row-hint">快捷键 Alt+S，滚动即暂停</div>
        </div>
        <button
          type="button"
          class="rs-chip-btn"
          class:active={autoScrollActive}
          disabled={disabled || !onToggleAutoScroll}
          aria-pressed={autoScrollActive}
          onclick={() => onToggleAutoScroll?.()}
        >
          {autoScrollActive ? '停止' : '开启'}
        </button>
      </div>

      {#if onChangeAutoScrollSpeed}
        <div class="rs-slider-block">
          <div class="rs-row">
            <span class="rs-label">滚屏速度</span>
            <span class="rs-val">{autoScrollSpeed} 档</span>
          </div>
          <input
            type="range"
            class="rs-slider"
            min="1"
            max="10"
            step="1"
            value={autoScrollSpeed}
            {disabled}
            aria-label="自动滚屏速度"
            oninput={(e) => onChangeAutoScrollSpeed?.(Number((e.currentTarget as HTMLInputElement).value))}
          />
        </div>
      {/if}

      <div class="rs-toggle-row">
        <div>
          <div class="rs-row-title">离线听书</div>
          <div class="rs-row-hint">
            {#if isPdf}
              PDF 暂不支持语音朗读
            {:else if !ttsSupported}
              当前系统语音不可用
            {:else}
              调用本地系统语音朗读正文
            {/if}
          </div>
        </div>
        <button
          type="button"
          class="rs-chip-btn"
          class:active={ttsActive}
          disabled={disabled || isPdf || !ttsSupported || !onToggleTts}
          aria-pressed={ttsActive}
          onclick={() => {
            onToggleTts?.();
            onClose?.();
          }}
        >
          {ttsActive ? '停止' : '朗读'}
        </button>
      </div>

      <div class="rs-footer-actions">
        <button type="button" class="rs-text-btn" {disabled} onclick={onResetWindowMode}>
          恢复默认窗口状态
        </button>
      </div>
    </div>
  {:else}
    <div class="rs-body">
      <div class="rs-row">
        <span class="rs-label">关闭窗口</span>
        <div class="rs-seg rs-seg-3 rs-seg-compact">
          <button
            type="button"
            class:selected={closeBehavior === 'ask'}
            {disabled}
            onclick={() => onChangeCloseBehavior?.('ask')}
          >
            询问
          </button>
          <button
            type="button"
            class:selected={closeBehavior === 'minimize-to-tray'}
            disabled={disabled || !trayAvailable}
            title={trayAvailable ? '关闭主窗口时缩小至右下角托盘' : '系统托盘当前不可用'}
            onclick={() => onChangeCloseBehavior?.('minimize-to-tray')}
          >
            托盘
          </button>
          <button
            type="button"
            class:selected={closeBehavior === 'exit'}
            {disabled}
            onclick={() => onChangeCloseBehavior?.('exit')}
          >
            退出
          </button>
        </div>
      </div>

      <div class="rs-row">
        <span class="rs-label" title="安全白名单清洗，始终拦截脚本与事件">内嵌 HTML</span>
        <div class="rs-seg rs-seg-2 rs-seg-compact">
          <button
            type="button"
            class:selected={rawHtmlPolicy === 'omit'}
            {disabled}
            onclick={() => onChangeRawHtmlPolicy?.('omit')}
          >
            关闭
          </button>
          <button
            type="button"
            class:selected={rawHtmlPolicy === 'sanitized'}
            {disabled}
            onclick={() => onChangeRawHtmlPolicy?.('sanitized')}
          >
            安全渲染
          </button>
        </div>
      </div>

      <div class="rs-row">
        <span class="rs-label" title="便携模式写入工作区 .reed/annotations/">批注存储</span>
        <div class="rs-seg rs-seg-2 rs-seg-compact">
          <button
            type="button"
            class:selected={annotationStorage === 'app-data'}
            disabled={disabled || backupBusy}
            onclick={() => onChangeAnnotationStorage?.('app-data')}
          >
            应用目录
          </button>
          <button
            type="button"
            class:selected={annotationStorage === 'workspace-portable'}
            disabled={disabled || backupBusy}
            onclick={() => onChangeAnnotationStorage?.('workspace-portable')}
          >
            工作区
          </button>
        </div>
      </div>

      <div class="rs-row">
        <span class="rs-label">配置与批注</span>
        <div class="rs-btn-pair">
          <button
            type="button"
            class="rs-chip-btn"
            disabled={disabled || backupBusy}
            onclick={() => {
              onClose?.();
              onExportBackup?.();
            }}
          >
            {backupBusy ? '处理中...' : '导出'}
          </button>
          <button
            type="button"
            class="rs-chip-btn"
            disabled={disabled || backupBusy}
            onclick={() => {
              onClose?.();
              onImportBackup?.();
            }}
          >
            导入
          </button>
        </div>
      </div>

      <div class="rs-divider" aria-hidden="true"></div>

      <div class="rs-row">
        <span class="rs-label">启动检查更新</span>
        <div class="rs-seg rs-seg-2 rs-seg-compact">
          <button
            type="button"
            class:selected={autoCheckUpdates}
            {disabled}
            onclick={() => onChangeAutoCheckUpdates?.(true)}
          >
            开启
          </button>
          <button
            type="button"
            class:selected={!autoCheckUpdates}
            {disabled}
            onclick={() => onChangeAutoCheckUpdates?.(false)}
          >
            关闭
          </button>
        </div>
      </div>

      <div class="rs-row">
        <span class="rs-version-text">版本 v{appVersion}</span>
        <button
          type="button"
          class="rs-chip-btn"
          class:active={updateAvailableVersion !== null}
          disabled={disabled || checkingUpdate}
          onclick={() => {
            if (updateAvailableVersion !== null) {
              onClose?.();
            }
            onCheckUpdates?.();
          }}
        >
          {#if checkingUpdate}
            检查中...
          {:else if updateAvailableVersion}
            发现新版本 v{updateAvailableVersion}
          {:else}
            检查更新
          {/if}
        </button>
      </div>

      <div class="rs-footer-actions">
        <button
          type="button"
          class="rs-text-btn"
          onclick={() => {
            onClose?.();
            onOpenShortcuts?.();
          }}
        >
          快捷键说明
        </button>
      </div>
    </div>
  {/if}
</div>

<style>
  .reader-settings-pop {
    position: absolute;
    top: calc(100% + 8px);
    right: 0;
    z-index: 95;
    width: 292px;
    max-height: calc(100vh - 58px);
    overflow-y: auto;
    padding: 12px;
    border-radius: 14px;
    background: var(--bg-paper);
    border: 1px solid color-mix(in srgb, var(--text-muted) 16%, transparent);
    box-shadow: var(--shadow-popover);
    color: var(--text-primary);
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .rs-tabs {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 3px;
    padding: 3px;
    border-radius: 999px;
    background: var(--bg-pill);
  }

  .rs-tabs button {
    position: relative;
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 500;
    height: 26px;
    border-radius: 999px;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    transition: background-color 0.14s ease, color 0.14s ease;
  }

  .rs-tabs button.active {
    background: var(--bg-seg-active, var(--bg-paper));
    color: var(--text-primary);
    font-weight: 600;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.14);
  }

  .rs-tab-dot {
    width: 5px;
    height: 5px;
    border-radius: 999px;
    background: var(--brand-dot, #c86a3b);
  }

  .rs-body {
    display: flex;
    flex-direction: column;
    gap: 11px;
  }

  .rs-section {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .rs-label {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    white-space: nowrap;
  }

  .rs-font-dropdown {
    display: block;
    max-height: 168px;
    overflow-y: auto;
    border-radius: 10px;
    background: var(--bg-pill);
    padding: 4px;
  }

  .rs-font-option {
    display: block;
    width: 100%;
    text-align: left;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    line-height: 1.45;
    padding: 5px 8px;
    margin-bottom: 1px;
    cursor: pointer;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rs-font-option:last-child {
    margin-bottom: 0;
  }

  .rs-font-option:hover {
    background: var(--bg-hover);
  }

  .rs-font-option.selected {
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 600;
  }

  .rs-version-text {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .rs-val {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-variant-numeric: tabular-nums;
    color: var(--text-primary);
    font-weight: 550;
  }

  .rs-theme-grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 6px;
  }

  .rs-theme-pill {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 5px;
    padding: 7px 4px;
    border: none;
    border-radius: 10px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(11px * var(--ui-font-scale, 1));
    cursor: pointer;
    transition: background-color 0.12s ease, box-shadow 0.12s ease;
  }

  .rs-theme-pill.selected {
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 600;
  }

  .swatch {
    width: 18px;
    height: 18px;
    border-radius: 999px;
    box-shadow: inset 0 0 0 1px rgba(0, 0, 0, 0.12);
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

  .rs-seg {
    display: grid;
    gap: 3px;
    padding: 3px;
    border-radius: 10px;
    background: var(--bg-pill);
  }
  .rs-seg-2 {
    grid-template-columns: repeat(2, 1fr);
  }
  .rs-seg-3 {
    grid-template-columns: repeat(3, 1fr);
  }
  .rs-seg-4 {
    grid-template-columns: repeat(4, 1fr);
  }
  .rs-seg-compact {
    border-radius: 999px;
    flex: 0 0 auto;
  }
  .rs-seg-compact button {
    border-radius: 999px;
    padding: 0 10px;
    height: 23px;
    white-space: nowrap;
  }

  .rs-seg button {
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    min-height: 25px;
    height: auto;
    padding: 3px 6px;
    border-radius: 7px;
    cursor: pointer;
  }

  .rs-seg button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .rs-seg button.selected {
    background: var(--bg-seg-active, var(--bg-paper));
    color: var(--text-primary);
    font-weight: 600;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.14);
  }

  .rs-custom-font {
    position: relative;
    display: flex;
    align-items: center;
  }

  .rs-custom-font input {
    width: 100%;
    height: 29px;
    border: none;
    border-radius: 8px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    padding: 0 26px 0 10px;
    outline: none;
  }

  .rs-custom-font input::placeholder {
    color: var(--text-muted);
  }

  .rs-clear-btn {
    position: absolute;
    right: 6px;
    border: none;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    font-size: calc(14px * var(--ui-font-scale, 1));
    line-height: 1;
    padding: 2px;
  }

  .rs-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .rs-btn-pair {
    display: inline-flex;
    gap: 6px;
  }

  .rs-stepper {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 999px;
    background: var(--bg-pill);
  }

  .rs-stepper button {
    width: 24px;
    height: 22px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-primary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .rs-stepper button:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .rs-stepper button:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .rs-stepper span {
    min-width: 48px;
    text-align: center;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-variant-numeric: tabular-nums;
    color: var(--text-primary);
  }

  .rs-toggle-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .rs-row-title {
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-primary);
  }

  .rs-row-hint {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    margin-top: 1px;
  }

  .rs-chip-btn {
    flex: 0 0 auto;
    height: 26px;
    padding: 0 11px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
  }

  .rs-chip-btn:hover:not(:disabled) {
    background: var(--bg-pill-hover);
    color: var(--text-primary);
  }

  .rs-chip-btn.active {
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 600;
  }

  .rs-chip-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .rs-slider-block {
    display: flex;
    flex-direction: column;
    gap: 7px;
    padding: 8px 10px;
    border-radius: 10px;
    background: var(--bg-pill);
  }

  .rs-slider {
    width: 100%;
    accent-color: var(--text-accent);
    cursor: pointer;
  }

  .rs-check-row {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    cursor: pointer;
  }

  .rs-divider {
    height: 1px;
    background: color-mix(in srgb, var(--text-muted) 14%, transparent);
    margin: 2px 0;
  }

  .rs-footer-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-top: 6px;
    margin-top: 2px;
    border-top: 1px solid color-mix(in srgb, var(--text-muted) 14%, transparent);
  }

  .rs-text-btn {
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    padding: 4px 6px;
    border-radius: 6px;
    cursor: pointer;
  }

  .rs-text-btn:hover:not(:disabled) {
    background: var(--bg-pill);
    color: var(--text-primary);
  }
</style>
