<script lang="ts">
  import { tick } from 'svelte';
  import { MAX_PDF_EXTRACT_PAGES, parsePdfPageRangeInput } from '../pdfPageRange';

  interface Props {
    open: boolean;
    docTitle: string;
    currentPage: number;
    totalPages: number;
    busy?: boolean;
    progress?: { done: number; total: number } | null;
    errorMessage?: string | null;
    onClose: () => void;
    onCancelExtract?: () => void;
    onExtract: (params: { pages: number[]; label: string; scale: number }) => void;
  }

  let {
    open,
    docTitle,
    currentPage,
    totalPages,
    busy = false,
    progress = null,
    errorMessage = null,
    onClose,
    onCancelExtract,
    onExtract,
  }: Props = $props();

  type RangeMode = 'current' | 'all' | 'custom';
  type QualityPreset = 'standard' | 'high';

  let mode = $state<RangeMode>('current');
  let customRange = $state('');
  let quality = $state<QualityPreset>('high');
  let dialogEl = $state<HTMLDivElement | null>(null);
  let closeBtnEl = $state<HTMLButtonElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;
  let wasOpen = false;

  const canExtractAll = $derived(totalPages > 0 && totalPages <= MAX_PDF_EXTRACT_PAGES);
  const scaleValue = $derived(quality === 'high' ? 3.0 : 2.08);

  const parsed = $derived.by(() => {
    if (mode === 'current') {
      const p = Math.min(Math.max(1, currentPage), Math.max(1, totalPages));
      return parsePdfPageRangeInput(String(p), totalPages);
    }
    if (mode === 'all') {
      if (!canExtractAll) {
        return {
          ok: false as const,
          error: `共 ${totalPages} 页，超过单次 ${MAX_PDF_EXTRACT_PAGES} 页上限，请使用自定义范围。`,
        };
      }
      return parsePdfPageRangeInput(`1-${totalPages}`, totalPages);
    }
    return parsePdfPageRangeInput(customRange, totalPages);
  });

  $effect(() => {
    if (open && !wasOpen) {
      mode = 'current';
      customRange = String(Math.min(Math.max(1, currentPage), Math.max(1, totalPages)));
      quality = 'high';
    }
    wasOpen = open;
  });

  $effect(() => {
    if (!open) return;
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    void tick().then(() => {
      if (open) (closeBtnEl ?? dialogEl)?.focus();
    });

    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Escape') {
        const target = event.target instanceof HTMLElement ? event.target : null;
        if (target?.dataset?.escapeLocal === 'true') return;
        event.preventDefault();
        event.stopImmediatePropagation();
        if (!busy) onClose();
        return;
      }
      if (event.key === 'Tab' && dialogEl) {
        const focusables = Array.from(
          dialogEl.querySelectorAll<HTMLElement>(
            'button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])',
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

  function handleSubmit() {
    if (busy || !parsed.ok) return;
    onExtract({ pages: parsed.pages, label: parsed.label, scale: scaleValue });
  }
</script>

{#if open}
  <div
    class="extract-backdrop"
    data-modal-layer="pdf-extract-dialog"
    role="presentation"
    onclick={() => {
      if (!busy) onClose();
    }}
  >
    <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_noninteractive_element_interactions -->
    <div
      bind:this={dialogEl}
      class="extract-card"
      role="dialog"
      aria-modal="true"
      aria-labelledby="pdf-extract-title"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
    >
      <div class="ex-header">
        <h2 id="pdf-extract-title">提取 PDF 页面</h2>
        <button
          bind:this={closeBtnEl}
          type="button"
          class="ex-close"
          aria-label="关闭提取对话框"
          disabled={busy}
          onclick={onClose}
        >
          ×
        </button>
      </div>

      <p class="ex-sub" title={docTitle}>
        {docTitle} · 共 {totalPages} 页（最多单次提取 {MAX_PDF_EXTRACT_PAGES} 页）
      </p>

      <div class="ex-group">
        <div class="ex-label">页面范围</div>
        <div class="ex-seg">
          <button
            type="button"
            class:selected={mode === 'current'}
            disabled={busy}
            onclick={() => (mode = 'current')}
          >
            当前页（第 {currentPage} 页）
          </button>
          <button
            type="button"
            class:selected={mode === 'all'}
            disabled={busy || !canExtractAll}
            onclick={() => (mode = 'all')}
          >
            全部页
          </button>
          <button
            type="button"
            class:selected={mode === 'custom'}
            disabled={busy}
            onclick={() => (mode = 'custom')}
          >
            自定义范围
          </button>
        </div>

        {#if mode === 'custom'}
          <input
            type="text"
            class="ex-input"
            bind:value={customRange}
            disabled={busy}
            placeholder="例如：1-3, 5, 8-10"
            aria-label="自定义提取页码范围"
            data-escape-local="true"
            onkeydown={(e) => {
              if (e.isComposing || e.keyCode === 229) return;
              if (e.key === 'Enter' && parsed.ok) {
                e.preventDefault();
                handleSubmit();
              } else if (e.key === 'Escape') {
                e.preventDefault();
                e.stopPropagation();
                if (!busy) onClose();
              }
            }}
          />
        {/if}

        {#if parsed.ok}
          <div class="ex-hint">将按顺序导出 {parsed.pages.length} 页到新 PDF 文件。</div>
        {:else}
          <div class="ex-error">{parsed.error}</div>
        {/if}
      </div>

      <div class="ex-group">
        <div class="ex-label">清晰度</div>
        <div class="ex-seg ex-seg-2">
          <button
            type="button"
            class:selected={quality === 'standard'}
            disabled={busy}
            onclick={() => (quality = 'standard')}
          >
            标准 (150 DPI)
          </button>
          <button
            type="button"
            class:selected={quality === 'high'}
            disabled={busy}
            onclick={() => (quality = 'high')}
          >
            高清 (216 DPI)
          </button>
        </div>
        <div class="ex-note">导出为高保真图像版 PDF，离线本地生成，不会修改原文件。</div>
      </div>

      {#if busy && progress}
        {@const pct = progress.total > 0 ? Math.round((progress.done / progress.total) * 100) : 0}
        <div class="ex-progress-wrap" role="status">
          <div class="ex-progress-meta">
            <span>正在渲染页面…</span>
            <span>{progress.done} / {progress.total} ({pct}%)</span>
          </div>
          <div class="ex-progress-bar">
            <div class="ex-progress-fill" style={`width: ${pct}%`}></div>
          </div>
        </div>
      {/if}

      {#if errorMessage}
        <div class="ex-error" role="alert">{errorMessage}</div>
      {/if}

      <div class="ex-actions">
        {#if busy}
          <button type="button" class="ex-btn" onclick={() => onCancelExtract?.()}>
            取消提取
          </button>
        {:else}
          <button type="button" class="ex-btn" onclick={onClose}>取消</button>
          <button
            type="button"
            class="ex-btn primary"
            disabled={!parsed.ok}
            onclick={handleSubmit}
          >
            选择位置并导出
          </button>
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .extract-backdrop {
    position: fixed;
    inset: 0;
    z-index: 210;
    background: rgba(15, 23, 42, 0.36);
    backdrop-filter: blur(3px);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }

  .extract-card {
    width: min(420px, 100%);
    padding: 18px 20px;
    border-radius: 14px;
    background: var(--bg-paper);
    color: var(--text-primary);
    box-shadow: var(--shadow-popover);
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .ex-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .ex-header h2 {
    margin: 0;
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .ex-close {
    width: 28px;
    height: 28px;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(18px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .ex-close:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .ex-sub {
    margin: -6px 0 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ex-group {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .ex-label {
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-secondary);
  }

  .ex-seg {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 3px;
    padding: 3px;
    border-radius: 10px;
    background: var(--bg-pill);
  }

  .ex-seg-2 {
    grid-template-columns: repeat(2, 1fr);
  }

  .ex-seg button {
    height: 28px;
    padding: 0 6px;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    cursor: pointer;
    white-space: nowrap;
  }

  .ex-seg button.selected {
    background: var(--bg-seg-active, var(--bg-paper));
    color: var(--text-primary);
    font-weight: 600;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.08);
  }

  .ex-seg button:disabled {
    opacity: 0.42;
    cursor: not-allowed;
  }

  .ex-input {
    height: 32px;
    padding: 0 10px;
    border: none;
    border-radius: 8px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    outline: none;
  }

  .ex-input:focus {
    box-shadow: 0 0 0 1.5px var(--text-accent);
  }

  .ex-hint,
  .ex-note {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .ex-error {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--error-text);
  }

  .ex-progress-wrap {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .ex-progress-meta {
    display: flex;
    justify-content: space-between;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }

  .ex-progress-bar {
    height: 5px;
    border-radius: 999px;
    background: var(--bg-pill);
    overflow: hidden;
  }

  .ex-progress-fill {
    height: 100%;
    background: var(--text-accent);
    border-radius: 999px;
    transition: width 0.14s ease;
  }

  .ex-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 4px;
  }

  .ex-btn {
    height: 30px;
    padding: 0 14px;
    border: none;
    border-radius: 8px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .ex-btn:not(:disabled):hover {
    background: var(--bg-hover);
  }

  .ex-btn.primary {
    background: var(--text-accent);
    color: #fff;
    font-weight: 500;
  }

  .ex-btn.primary:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
</style>
