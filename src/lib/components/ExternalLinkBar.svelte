<script lang="ts">
  import { copyTextToClipboard } from '../clipboard';
  import { extractExternalUrlLabel } from '../urlSafety';

  interface Props {
    url: string | null;
    onConfirm: (url: string) => void;
    onDismiss: () => void;
    onCopied?: (ok: boolean) => void;
  }

  let { url, onConfirm, onDismiss, onCopied }: Props = $props();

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
    if (!url || hovering || focusedInside) return;
    dismissTimer = setTimeout(() => {
      dismissTimer = null;
      onDismiss();
    }, 12000);
  }

  $effect(() => {
    const activeUrl = url;
    if (!activeUrl) {
      clearTimer();
      hovering = false;
      focusedInside = false;
      return;
    }
    armTimer();
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key !== 'Escape') return;
      if (document.querySelector('[role="dialog"][aria-modal="true"]') !== null) return;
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
    if (!url) return;
    const ok = await copyTextToClipboard(url);
    onCopied?.(ok);
  }
</script>

{#if url}
  {@const currentUrl = url}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    bind:this={barEl}
    class="ext-link-bar"
    data-popover-layer="external-link"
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
      <button type="button" class="elb-btn primary" onclick={() => onConfirm(currentUrl)}>
        在浏览器打开
      </button>
      <button type="button" class="elb-btn" onclick={() => void handleCopy()}>
        复制链接
      </button>
      <button
        type="button"
        class="elb-close"
        aria-label="取消并关闭链接提示"
        onclick={onDismiss}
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
    color: #fff;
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
</style>
