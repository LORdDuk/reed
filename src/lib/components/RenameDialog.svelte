<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { tick } from 'svelte';

  interface Props {
    open: boolean;
    filePath: string | null;
    currentName: string;
    busy: boolean;
    errorMessage: string | null;
    onConfirm: (newName: string) => void;
    onCancel: () => void;
  }

  let { open, filePath, currentName, busy, errorMessage, onConfirm, onCancel }: Props = $props();

  let draftName = $state('');
  let dialogEl = $state<HTMLDivElement | null>(null);
  let inputEl = $state<HTMLInputElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;

  $effect(() => {
    if (!open) return;
    draftName = currentName;
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    void tick().then(() => {
      if (!inputEl) return;
      inputEl.focus();
      const dotIdx = currentName.lastIndexOf('.');
      if (dotIdx > 0) {
        inputEl.setSelectionRange(0, dotIdx);
      } else {
        inputEl.select();
      }
    });

    const handleKeyDown = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (event.isComposing || event.keyCode === 229) return;
      if (
        document.querySelector(
          '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"]',
        ) !== null
      ) {
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopImmediatePropagation();
        if (!busy) onCancel();
        return;
      }
      if (event.key === 'Tab' && dialogEl) {
        const focusables = Array.from(
          dialogEl.querySelectorAll<HTMLElement>(
            'input:not(:disabled), button:not(:disabled), [tabindex]:not([tabindex="-1"])',
          ),
        );
        if (focusables.length === 0) {
          event.preventDefault();
          return;
        }
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        if (event.shiftKey) {
          if (document.activeElement === first || !dialogEl.contains(document.activeElement)) {
            event.preventDefault();
            last.focus();
          }
        } else if (document.activeElement === last || !dialogEl.contains(document.activeElement)) {
          event.preventDefault();
          first.focus();
        }
      }
    };
    window.addEventListener('keydown', handleKeyDown, true);
    return () => {
      window.removeEventListener('keydown', handleKeyDown, true);
      if (previouslyFocused && previouslyFocused.isConnected) {
        previouslyFocused.focus();
      }
      previouslyFocused = null;
    };
  });

  function handleSubmit(event: SubmitEvent) {
    event.preventDefault();
    const trimmed = draftName.trim();
    if (!trimmed || trimmed === currentName || busy) return;
    onConfirm(trimmed);
  }
</script>

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="rename-backdrop" onclick={() => !busy && onCancel()}>
    <div
      bind:this={dialogEl}
      class="rename-card"
      data-modal-layer="rename-dialog"
      role="dialog"
      tabindex="-1"
      aria-modal="true"
      aria-label="重命名文件"
      onclick={(event) => event.stopPropagation()}
    >
      <form class="rename-form" onsubmit={handleSubmit}>
        <div class="rename-header">
          <h2 class="rename-title">重命名文件</h2>
          {#if filePath}
            <p class="rename-path" title={filePath}>{filePath}</p>
          {/if}
        </div>

        <input
          bind:this={inputEl}
          type="text"
          class="rename-input"
          bind:value={draftName}
          disabled={busy}
          spellcheck="false"
          aria-label="新文件名"
        />

        {#if errorMessage}
          <p class="rename-error" role="alert">{errorMessage}</p>
        {/if}

        <div class="rename-actions">
          <button type="button" class="btn-secondary" disabled={busy} onclick={onCancel}>
            取消
          </button>
          <button
            type="submit"
            class="btn-primary"
            disabled={busy || !draftName.trim() || draftName.trim() === currentName}
          >
            {busy ? '正在重命名...' : '确认重命名'}
          </button>
        </div>
      </form>
    </div>
  </div>
{/if}

<style>
  .rename-backdrop {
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

  .rename-card {
    width: min(420px, 100%);
    padding: 18px 20px;
    border-radius: 12px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: 0 22px 54px rgba(0, 0, 0, 0.28);
    outline: none;
  }

  .rename-form {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .rename-header {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .rename-title {
    margin: 0;
    font-size: calc(14.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
  }

  .rename-path {
    margin: 0;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rename-input {
    width: 100%;
    height: 36px;
    padding: 0 11px;
    border-radius: 7px;
    border: 1px solid var(--border-strong);
    background: var(--bg-sidebar);
    color: var(--text-primary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    outline: none;
  }

  .rename-input:focus {
    background: var(--bg-paper);
    border-color: var(--text-accent);
  }

  .rename-error {
    margin: 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--error-text);
  }

  .rename-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 2px;
  }

  .rename-actions button {
    height: 31px;
    padding: 0 13px;
    border-radius: 7px;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .btn-secondary {
    background: transparent;
    border: 1px solid var(--border-subtle);
    color: var(--text-secondary);
  }

  .btn-secondary:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .btn-primary {
    background: var(--bg-active);
    border: 1px solid color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
    color: var(--text-accent);
    font-weight: 500;
  }

  .btn-primary:hover:not(:disabled) {
    background: color-mix(in srgb, var(--bg-active) 80%, var(--text-accent) 12%);
  }

  .rename-actions button:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
</style>
