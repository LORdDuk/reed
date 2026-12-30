<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { tick } from 'svelte';

  interface Props {
    open: boolean;
    trayAvailable: boolean;
    busy?: boolean;
    saveError?: string | null;
    onMinimizeToTray: (remember: boolean) => void;
    onExit: (remember: boolean, force?: boolean) => void;
    onCancel: () => void;
  }

  let {
    open,
    trayAvailable,
    busy = false,
    saveError = null,
    onMinimizeToTray,
    onExit,
    onCancel,
  }: Props = $props();

  let remember = $state(false);
  let dialogEl = $state<HTMLDivElement | null>(null);
  let primaryBtnEl = $state<HTMLButtonElement | null>(null);
  let exitBtnEl = $state<HTMLButtonElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;

  $effect(() => {
    if (!open) return;

    remember = false;
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    void tick().then(() => {
      if (!open) return;
      if (trayAvailable && primaryBtnEl) {
        primaryBtnEl.focus();
      } else {
        exitBtnEl?.focus();
      }
    });

    const handleCaptureKeyDown = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopImmediatePropagation();
        if (!busy) {
          onCancel();
        }
        return;
      }

      if (event.key === 'Tab' && dialogEl) {
        const focusables = Array.from(
          dialogEl.querySelectorAll<HTMLElement>(
            'button:not(:disabled), input:not(:disabled), [tabindex]:not([tabindex="-1"])',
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

  function handleBackdropClick() {
    if (!busy) {
      onCancel();
    }
  }
</script>

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="modal-backdrop" onclick={handleBackdropClick}>
    <div
      class="modal-card"
      bind:this={dialogEl}
      data-modal-layer="close-confirm"
      role="dialog"
      tabindex="-1"
      aria-modal="true"
      aria-labelledby="close-dialog-title"
      aria-describedby="close-dialog-desc"
      onclick={(event) => event.stopPropagation()}
    >
      <div class="modal-header">
        <svg class="modal-brand" viewBox="0 0 1024 1024" aria-hidden="true">
          <path
            d="M 82 68 C 198 68, 304 94, 386 148 L 386 956 L 82 956 Z"
            fill="var(--brand-mark)"
          />
          <path
            d="M 502 148 C 600 94, 734 68, 892 68 L 892 372 C 892 518, 824 614, 728 652 L 948 956 L 774 956 L 594 696 C 564 706, 532 712, 502 718 L 502 574 C 638 552, 748 488, 748 364 L 748 224 C 660 224, 568 258, 502 318 Z"
            fill="var(--brand-mark)"
          />
          <circle cx="642" cy="408" r="64" fill="var(--brand-dot)" />
        </svg>
        <div class="modal-titles">
          <h2 id="close-dialog-title">关闭 留白 · Reed</h2>
          <p id="close-dialog-desc">
            {#if trayAvailable}
              关闭主窗口时，你希望保留托盘常驻还是直接退出？
            {:else}
              系统托盘当前不可用，确认后将保存进度并退出应用。
            {/if}
          </p>
        </div>
      </div>

      <label class="remember-row">
        <input type="checkbox" bind:checked={remember} disabled={busy} />
        <span class="remember-copy">
          <span class="remember-title">记住我的选择，下次不再询问</span>
          <span class="remember-hint">之后可随时在「设置」或「Aa → 应用」中更改</span>
        </span>
      </label>

      {#if saveError}
        <div class="save-error-box" role="alert">
          保存最新阅读进度失败（{saveError}）。你可以取消检查磁盘/文件权限，或点击「仍要退出」直接关闭。
        </div>
      {/if}

      <div class="modal-actions">
        <button type="button" class="btn-ghost" disabled={busy} onclick={onCancel}>
          取消
        </button>

        <div class="actions-right">
          <button
            type="button"
            class="btn-secondary"
            bind:this={exitBtnEl}
            disabled={busy}
            onclick={() => onExit(remember, Boolean(saveError))}
          >
            {saveError ? '仍要退出' : '直接退出'}
          </button>

          {#if trayAvailable}
            <button
              type="button"
              class="btn-primary"
              bind:this={primaryBtnEl}
              disabled={busy}
              onclick={() => onMinimizeToTray(remember)}
            >
              缩小至托盘
            </button>
          {/if}
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  .modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: 280;
    background: rgba(16, 18, 22, 0.44);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }

  .modal-card {
    width: 100%;
    max-width: 404px;
    padding: 20px 22px 18px;
    border-radius: 12px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-popover);
    color: var(--text-primary);
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .modal-header {
    display: flex;
    align-items: flex-start;
    gap: 12px;
  }

  .modal-brand {
    width: 24px;
    height: 24px;
    margin-top: 2px;
    flex-shrink: 0;
  }

  .modal-titles h2 {
    margin: 0 0 4px;
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
  }

  .modal-titles p {
    margin: 0;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    line-height: 1.5;
    color: var(--text-secondary);
  }

  .remember-row {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    padding: 10px 12px;
    border-radius: 8px;
    background: var(--bg-sidebar);
    border: 1px solid var(--border-subtle);
    cursor: pointer;
    user-select: none;
  }

  .remember-row input {
    margin: 2px 0 0;
    accent-color: var(--text-accent);
    cursor: pointer;
    flex-shrink: 0;
  }

  .remember-copy {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .remember-title {
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-primary);
  }

  .remember-hint {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .save-error-box {
    padding: 9px 11px;
    border-radius: 8px;
    border: 1px solid var(--error-border);
    background: var(--error-bg);
    color: var(--error-text);
    font-size: calc(12px * var(--ui-font-scale, 1));
    line-height: 1.5;
  }

  .modal-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding-top: 2px;
  }

  .actions-right {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  button {
    height: 31px;
    padding: 0 13px;
    border-radius: var(--radius-sm);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
    transition: background-color 0.13s ease, border-color 0.13s ease, color 0.13s ease;
  }

  button:disabled {
    opacity: 0.5;
    cursor: not-allowed;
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
    border: 1px solid var(--border-strong);
    background: var(--bg-sidebar);
    color: var(--text-primary);
  }

  .btn-secondary:not(:disabled):hover {
    background: var(--bg-hover);
  }

  .btn-primary {
    border: 1px solid color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
    background: var(--bg-active);
    color: var(--text-accent);
  }

  .btn-primary:not(:disabled):hover {
    background: color-mix(in srgb, var(--bg-active) 80%, var(--text-accent) 14%);
  }
</style>
