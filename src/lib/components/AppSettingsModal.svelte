<script lang="ts">
  import { tick } from 'svelte';
  import {
    formatReadingDuration,
    getRecentDaysReadingSeconds,
    getTodayReadingSeconds,
  } from '../readingStats';
  import type {
    AnnotationStorageMode,
    CloseBehavior,
    RawHtmlPolicy,
    ReadingStats,
    ThemeMode,
  } from '../types';

  interface Props {
    open: boolean;
    theme: ThemeMode;
    closeBehavior: CloseBehavior;
    rawHtmlPolicy: RawHtmlPolicy;
    annotationStorage: AnnotationStorageMode;
    backupBusy: boolean;
    autoCheckUpdates: boolean;
    appVersion: string;
    updateAvailableVersion: string | null;
    checkingUpdate: boolean;
    trayAvailable: boolean;
    readingStats?: ReadingStats | null;
    disabled?: boolean;
    onClose: () => void;
    onChangeTheme: (theme: ThemeMode) => void;
    onChangeCloseBehavior: (behavior: CloseBehavior) => void;
    onChangeRawHtmlPolicy: (policy: RawHtmlPolicy) => void;
    onChangeAnnotationStorage: (mode: AnnotationStorageMode) => void;
    onExportBackup: () => void;
    onImportBackup: () => void;
    onChangeAutoCheckUpdates: (enabled: boolean) => void;
    onCheckUpdates: () => void;
    onOpenShortcuts: () => void;
  }

  let {
    open,
    theme,
    closeBehavior,
    rawHtmlPolicy,
    annotationStorage,
    backupBusy,
    autoCheckUpdates,
    appVersion,
    updateAvailableVersion,
    checkingUpdate,
    trayAvailable,
    readingStats = null,
    disabled = false,
    onClose,
    onChangeTheme,
    onChangeCloseBehavior,
    onChangeRawHtmlPolicy,
    onChangeAnnotationStorage,
    onExportBackup,
    onImportBackup,
    onChangeAutoCheckUpdates,
    onCheckUpdates,
    onOpenShortcuts,
  }: Props = $props();

  let dialogEl = $state<HTMLDivElement | null>(null);
  let closeBtnEl = $state<HTMLButtonElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;

  const themeOptions: { value: ThemeMode; label: string; swatchClass: string }[] = [
    { value: 'system', label: '自动', swatchClass: 'swatch-system' },
    { value: 'light', label: '浅色', swatchClass: 'swatch-light' },
    { value: 'sepia', label: '护眼', swatchClass: 'swatch-sepia' },
    { value: 'dark', label: '深色', swatchClass: 'swatch-dark' },
  ];

  $effect(() => {
    if (!open) return;
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    void tick().then(() => {
      if (!open) return;
      (closeBtnEl ?? dialogEl)?.focus();
    });

    const onKey = (event: KeyboardEvent) => {
      if (
        document.querySelector(
          '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"], [data-modal-layer="rename-dialog"], [data-modal-layer="export-pdf-dialog"]',
        ) !== null
      ) {
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopImmediatePropagation();
        onClose();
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
</script>

{#if open}
  <div
    class="settings-backdrop"
    data-modal-layer="app-settings-modal"
    role="presentation"
    onclick={onClose}
  >
    <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_noninteractive_element_interactions -->
    <div
      bind:this={dialogEl}
      class="settings-modal"
      role="dialog"
      aria-modal="true"
      aria-label="外观与应用设置"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
    >
      <div class="sm-header">
        <h2>外观与应用设置</h2>
        <button
          bind:this={closeBtnEl}
          type="button"
          class="sm-close"
          aria-label="关闭设置"
          onclick={onClose}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M6 6l12 12M18 6L6 18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
          </svg>
        </button>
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
        </section>

        <section class="sm-section">
          <div class="sm-section-label">常规与安全</div>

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
        </section>

        <section class="sm-section">
          <div class="sm-section-label">批注与备份</div>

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

          <div class="sm-row">
            <div>
              <div class="sm-row-title">配置与批注备份</div>
              <div class="sm-row-hint">导出或导入主题、排版与批注（不含 HTML 策略）</div>
            </div>
            <div class="sm-btn-pair">
              <button
                type="button"
                class="sm-action-btn"
                disabled={disabled || backupBusy}
                onclick={() => {
                  onClose();
                  onExportBackup();
                }}
              >
                {backupBusy ? '处理中...' : '导出'}
              </button>
              <button
                type="button"
                class="sm-action-btn"
                disabled={disabled || backupBusy}
                onclick={() => {
                  onClose();
                  onImportBackup();
                }}
              >
                导入
              </button>
            </div>
          </div>
        </section>

        {#if readingStats}
          <section class="sm-section">
            <div class="sm-section-label">阅读统计（仅本地保存）</div>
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

          <div class="sm-footer-row">
            <button
              type="button"
              class="sm-action-btn"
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
              class:has-update={updateAvailableVersion !== null}
              disabled={disabled || checkingUpdate}
              onclick={() => {
                onClose();
                onCheckUpdates();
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
    width: min(460px, 100%);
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
    font-size: 15px;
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
    font-size: 11.5px;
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
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text-primary);
    font-variant-numeric: tabular-nums;
    text-align: center;
  }

  .sm-stat-label {
    font-size: 10.5px;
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
    font-size: 12px;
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
    font-size: 13px;
    font-weight: 500;
    color: var(--text-primary);
  }

  .sm-row-hint {
    font-size: 11px;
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

  .sm-seg button {
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font-size: 11.5px;
    height: 24px;
    padding: 0 10px;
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

  .sm-action-btn {
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: 12px;
    font-weight: 500;
    height: 28px;
    padding: 0 13px;
    cursor: pointer;
  }

  .sm-action-btn:hover:not(:disabled) {
    background: var(--bg-pill-hover);
  }

  .sm-action-btn.has-update {
    background: var(--bg-active);
    color: var(--text-accent);
  }

  .sm-action-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .sm-footer-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-top: 6px;
  }
</style>
