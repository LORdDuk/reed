<script lang="ts">
  import { copyTextToClipboard } from '../clipboard';
  import { extractExternalUrlLabel, validateSafeExternalUrl } from '../urlSafety';

  interface Props {
    url: string | null;
    dialogPending?: boolean;
    onConfirm: (url: string) => void;
    onDismiss: () => void;
    onCopied?: (ok: boolean) => void;
  }

  let { url, dialogPending = false, onConfirm, onDismiss, onCopied }: Props = $props();

  let barEl = $state<HTMLDivElement | null>(null);
  let hovering = false;
  let focusedInside = false;
  let dismissTimer: ReturnType<typeof setTimeout> | null = null;

  const isMailto = $derived(Boolean(url && /^mailto:/i.test(url)));
  const hostLabel = $derived(url ? extractExternalUrlLabel(url) : '');

  function clearTimer() {
    if (dismissTimer) {
      clearTimeout(dismissTimer);
      dismissTimer = null;
    }
  }

  function armTimer() {
    clearTimer();
    if (!url || dialogPending || hovering || focusedInside) return;
    dismissTimer = setTimeout(() => {
      dismissTimer = null;
      if (dialogPending) return;
      onDismiss();
    }, 12000);
  }

  function hasHigherLayer(): boolean {
    if (typeof document === 'undefined') return false;
    return (
      document.querySelector(
        '[role="dialog"][aria-modal="true"], [data-modal-layer], [role="menu"]',
      ) !== null
    );
  }

  $effect(() => {
    const activeUrl = url;
    const pending = dialogPending;
    if (!activeUrl) {
      clearTimer();
      hovering = false;
      focusedInside = false;
      return;
    }
    if (pending) {
      clearTimer();
    } else {
      armTimer();
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key !== 'Escape') return;
      if (dialogPending || hasHigherLayer()) return;
      const target = event.target instanceof Element ? event.target : null;
      if (
        target &&
        barEl &&
        !barEl.contains(target) &&
        target.closest('input, textarea, select, [contenteditable="true"], [data-escape-local]')
      ) {
        return;
      }
      event.preventDefault();
      event.stopImmediatePropagation();
      onDismiss();
    };
    window.addEventListener('keydown', onKey, true);
    return () => {
      clearTimer();
      window.removeEventListener('keydown', onKey, true);
    };
  });

  async function handleCopy() {
    if (!url || dialogPending) return;
    const ok = await copyTextToClipboard(url);
    onCopied?.(ok);
  }

  function handleConfirm(currentUrl: string) {
    if (dialogPending) return;
    const safe = validateSafeExternalUrl(currentUrl);
    if (!safe) {
      onDismiss();
      return;
    }
    onConfirm(safe);
  }

  function handleDismiss() {
    if (dialogPending) return;
    onDismiss();
  }
</script>

{#if url}
  {@const currentUrl = url}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    bind:this={barEl}
    class="ext-link-bar"
    data-popover-layer="external-link"
    data-dialog-pending={dialogPending ? 'true' : undefined}
    role="region"
    aria-label="确认打开外部链接"
    onmouseenter={() => {
      hovering = true;
      clearTimer();
    }}
    onmouseleave={() => {
      hovering = false;
      armTimer();
    }}
    onfocusin={() => {
      focusedInside = true;
      clearTimer();
    }}
    onfocusout={(e) => {
      const next = e.relatedTarget instanceof Node ? e.relatedTarget : null;
      if (!barEl || !next || !barEl.contains(next)) {
        focusedInside = false;
        armTimer();
      }
    }}
  >
    <div class="elb-info">
      <div class="elb-meta">
        <span class="elb-badge">{isMailto ? '邮件地址' : `即将前往 ${hostLabel}`}</span>
      </div>
      <div class="elb-url" title={currentUrl}>{currentUrl}</div>
    </div>
    <div class="elb-actions">
      <button
        type="button"
        class="elb-btn primary"
        disabled={dialogPending}
        onclick={() => handleConfirm(currentUrl)}
      >
        在浏览器打开
      </button>
      <button
        type="button"
        class="elb-btn"
        disabled={dialogPending}
        onclick={() => void handleCopy()}
      >
        复制链接
      </button>
      <button
        type="button"
        class="elb-close"
        aria-label="取消并关闭链接提示"
        disabled={dialogPending}
        onclick={handleDismiss}
      >
        ×
      </button>
    </div>
  </div>
{/if}

<style>
  .ext-link-bar {
    position: fixed;
    left: 50%;
    bottom: 24px;
    transform: translateX(-50%);
    z-index: 175;
    width: min(640px, calc(100vw - 32px));
    padding: 10px 14px;
    border-radius: 13px;
    background: var(--bg-paper);
    color: var(--text-primary);
    box-shadow: 0 12px 34px rgba(0, 0, 0, 0.22), 0 0 0 1px var(--border-subtle);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    animation: elb-rise 0.16s ease-out;
  }

  @keyframes elb-rise {
    from {
      opacity: 0;
      transform: translate(-50%, 8px);
    }
    to {
      opacity: 1;
      transform: translate(-50%, 0);
    }
  }

  .elb-info {
    min-width: 0;
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .elb-meta {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .elb-badge {
    display: inline-block;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-accent);
  }

  .elb-url {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .elb-actions {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .elb-btn {
    height: 30px;
    padding: 0 12px;
    border: none;
    border-radius: 8px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    cursor: pointer;
    white-space: nowrap;
  }

  .elb-btn:hover {
    background: var(--bg-hover);
  }

  .elb-btn.primary {
    background: var(--text-accent);
    color: var(--bg-paper);
    font-weight: 500;
  }

  .elb-btn.primary:hover {
    filter: brightness(1.06);
  }

  .elb-close {
    width: 28px;
    height: 28px;
    padding: 0;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(16px * var(--ui-font-scale, 1));
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .elb-close:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .elb-btn:disabled,
  .elb-close:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  @media (max-width: 560px) {
    .ext-link-bar {
      flex-direction: column;
      align-items: stretch;
      bottom: 16px;
      gap: 10px;
    }

    .elb-actions {
      justify-content: flex-end;
    }
  }

  @media print {
    .ext-link-bar {
      display: none !important;
    }
  }
</style>
