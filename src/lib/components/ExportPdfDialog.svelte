<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { tick } from 'svelte';
  import type {
    DocumentSectionInfo,
    PageOrientation,
    PaperSize,
    PrintTheme,
  } from '../types';

  export interface ExportPdfSettings {
    paperSize: PaperSize;
    orientation: PageOrientation;
    printTheme: PrintTheme;
    includeBackgrounds: boolean;
  }

  interface Props {
    open: boolean;
    docTitle: string;
    sectionInfo: DocumentSectionInfo | null;
    busy: boolean;
    onExportPdf: (settings: ExportPdfSettings) => void;
    onSystemPrint: (settings: ExportPdfSettings) => void;
    onClose: () => void;
  }

  let {
    open,
    docTitle,
    sectionInfo,
    busy,
    onExportPdf,
    onSystemPrint,
    onClose,
  }: Props = $props();

  let paperSize = $state<PaperSize>('a4');
  let orientation = $state<PageOrientation>('portrait');
  let printTheme = $state<PrintTheme>('light');
  let includeBackgrounds = $state(true);

  let dialogEl = $state<HTMLDivElement | null>(null);
  let exportBtnEl = $state<HTMLButtonElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;

  function currentSettings(): ExportPdfSettings {
    return {
      paperSize,
      orientation,
      printTheme,
      includeBackgrounds,
    };
  }

  $effect(() => {
    if (!open) return;
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    void tick().then(() => {
      if (!open) return;
      exportBtnEl?.focus();
    });

    const handleCaptureKeyDown = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (
        document.querySelector(
          '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"], [data-modal-layer="rename-dialog"]',
        ) !== null
      ) {
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopImmediatePropagation();
        if (!busy) {
          onClose();
        }
        return;
      }
      if (event.key === 'Tab' && dialogEl) {
        const focusables = Array.from(
          dialogEl.querySelectorAll<HTMLElement>(
            'button:not([disabled]), input:not([disabled]), select:not([disabled])',
          ),
        );
        if (focusables.length === 0) {
          event.preventDefault();
          return;
        }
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

    window.addEventListener('keydown', handleCaptureKeyDown, true);
    return () => {
      window.removeEventListener('keydown', handleCaptureKeyDown, true);
      if (previouslyFocused && previouslyFocused.isConnected) {
        previouslyFocused.focus();
      }
      previouslyFocused = null;
    };
  });
</script>

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="modal-backdrop" onclick={() => !busy && onClose()}>
    <div
      class="modal-card"
      bind:this={dialogEl}
      data-modal-layer="export-pdf-dialog"
      role="dialog"
      tabindex="-1"
      aria-modal="true"
      aria-labelledby="export-pdf-title"
      onclick={(event) => event.stopPropagation()}
    >
      <div class="modal-header">
        <div>
          <h2 id="export-pdf-title">导出为 PDF / 打印</h2>
          <p class="doc-subtitle" title={docTitle}>{docTitle}</p>
        </div>
        <button
          type="button"
          class="icon-close"
          disabled={busy}
          onclick={onClose}
          aria-label="关闭导出窗口"
        >
          ×
        </button>
      </div>

      <div class="form-grid">
        <div class="form-row">
          <span class="row-label">纸张规格</span>
          <div class="seg-2">
            <button
              type="button"
              class:selected={paperSize === 'a4'}
              disabled={busy}
              onclick={() => (paperSize = 'a4')}
            >
              A4
            </button>
            <button
              type="button"
              class:selected={paperSize === 'letter'}
              disabled={busy}
              onclick={() => (paperSize = 'letter')}
            >
              Letter
            </button>
          </div>
        </div>

        <div class="form-row">
          <span class="row-label">页面方向</span>
          <div class="seg-2">
            <button
              type="button"
              class:selected={orientation === 'portrait'}
              disabled={busy}
              onclick={() => (orientation = 'portrait')}
            >
              纵向
            </button>
            <button
              type="button"
              class:selected={orientation === 'landscape'}
              disabled={busy}
              onclick={() => (orientation = 'landscape')}
            >
              横向
            </button>
          </div>
        </div>

        <div class="form-row">
          <span class="row-label">纸面风格</span>
          <div class="seg-2">
            <button
              type="button"
              class:selected={printTheme === 'light'}
              disabled={busy}
              onclick={() => (printTheme = 'light')}
            >
              纯白纸面
            </button>
            <button
              type="button"
              class:selected={printTheme === 'sepia'}
              disabled={busy}
              onclick={() => (printTheme = 'sepia')}
            >
              暖纸护眼
            </button>
          </div>
        </div>

        <div class="form-row">
          <span class="row-label">背景底色</span>
          <div class="seg-2">
            <button
              type="button"
              class:selected={includeBackgrounds}
              disabled={busy}
              onclick={() => (includeBackgrounds = true)}
            >
              保留底色
            </button>
            <button
              type="button"
              class:selected={!includeBackgrounds}
              disabled={busy}
              onclick={() => (includeBackgrounds = false)}
            >
              极简省墨
            </button>
          </div>
        </div>
      </div>

      {#if sectionInfo}
        <p class="section-hint">
          提示：当前文档为分章加载（第 {sectionInfo.index + 1} / {sectionInfo.total} 章），将仅导出当前章节内容。
        </p>
      {/if}

      <div class="modal-actions">
        <button type="button" class="btn-ghost" disabled={busy} onclick={onClose}>
          取消
        </button>
        <div class="actions-right">
          <button
            type="button"
            class="btn-secondary"
            disabled={busy}
            onclick={() => onSystemPrint(currentSettings())}
          >
            系统打印…
          </button>
          <button
            type="button"
            class="btn-primary"
            bind:this={exportBtnEl}
            disabled={busy}
            onclick={() => onExportPdf(currentSettings())}
          >
            {busy ? '正在导出…' : '导出 PDF…'}
          </button>
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  .modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: 205;
    background: rgba(15, 23, 42, 0.36);
    backdrop-filter: blur(3px);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }

  .modal-card {
    width: min(420px, 100%);
    padding: 18px 20px;
    border-radius: 13px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: 0 22px 54px rgba(0, 0, 0, 0.28);
    display: flex;
    flex-direction: column;
    gap: 14px;
    color: var(--text-primary);
    outline: none;
  }

  .modal-header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }

  .modal-header h2 {
    margin: 0;
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .doc-subtitle {
    margin: 3px 0 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    max-width: 310px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .icon-close {
    width: 26px;
    height: 26px;
    padding: 0;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(16px * var(--ui-font-scale, 1));
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .icon-close:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .form-grid {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .form-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .row-label {
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
  }

  .seg-2 {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 4px;
    min-width: 190px;
  }

  .seg-2 button {
    height: 28px;
    padding: 0 10px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    cursor: pointer;
    transition: background-color 0.12s ease, border-color 0.12s ease, color 0.12s ease;
  }

  .seg-2 button:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .seg-2 button.selected {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
    font-weight: 500;
  }

  .section-hint {
    margin: 0;
    padding: 7px 10px;
    border-radius: var(--radius-sm);
    background: var(--bg-sidebar);
    border: 1px solid var(--border-subtle);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    line-height: 1.45;
    color: var(--text-secondary);
  }

  .modal-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-top: 6px;
    border-top: 1px solid var(--border-subtle);
  }

  .actions-right {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .btn-ghost,
  .btn-secondary,
  .btn-primary {
    height: 30px;
    padding: 0 12px;
    border-radius: var(--radius-sm);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .btn-ghost {
    border: 1px solid transparent;
    background: transparent;
    color: var(--text-muted);
  }

  .btn-ghost:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .btn-secondary {
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-primary);
  }

  .btn-secondary:not(:disabled):hover {
    background: var(--bg-hover);
    border-color: var(--border-strong);
  }

  .btn-primary {
    border: 1px solid color-mix(in srgb, var(--text-accent) 48%, var(--border-subtle));
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 500;
  }

  .btn-primary:not(:disabled):hover {
    background: color-mix(in srgb, var(--bg-active) 80%, var(--text-accent) 12%);
  }

  button:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
</style>
