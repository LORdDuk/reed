<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { tick } from 'svelte';
  import type { UpdateAvailableInfo, UpdateProgressEvent } from '../types';
  import { validateReleaseExternalUrl } from '../urlSafety';

  export type UpdateDialogPhase =
    | 'idle'
    | 'checking'
    | 'up-to-date'
    | 'available'
    | 'downloading'
    | 'installing'
    | 'error';

  interface Props {
    open: boolean;
    phase: UpdateDialogPhase;
    currentVersion: string;
    availableUpdate: UpdateAvailableInfo | null;
    progress: UpdateProgressEvent | null;
    errorMessage: string | null;
    allowCloseWhileInstalling?: boolean;
    onRecheck: () => void;
    onInstall: () => void;
    onOpenRelease: (url: string) => void;
    onClose: () => void;
  }

  const RELEASES_LATEST_URL = 'https://github.com/LORdDuk/reed/releases/latest';

  let {
    open,
    phase,
    currentVersion,
    availableUpdate,
    progress,
    errorMessage,
    allowCloseWhileInstalling = false,
    onRecheck,
    onInstall,
    onOpenRelease,
    onClose,
  }: Props = $props();

  let dialogEl = $state<HTMLDivElement | null>(null);
  let closeBtnEl = $state<HTMLButtonElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;

  const isBusy = $derived(
    phase === 'downloading' || (phase === 'installing' && !allowCloseWhileInstalling),
  );
  const isActiveTransfer = $derived(phase === 'downloading' || phase === 'installing');
  const progressPercent = $derived.by(() => {
    if (!progress || !progress.totalBytes || progress.totalBytes <= 0) return null;
    return Math.min(100, Math.round((progress.downloadedBytes / progress.totalBytes) * 100));
  });

  function formatBytes(bytes: number): string {
    if (bytes >= 1024 * 1024) {
      return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
    }
    return `${Math.max(1, Math.round(bytes / 1024))} KiB`;
  }

  function handleOpenRelease(url: string) {
    const safe = validateReleaseExternalUrl(url);
    if (!safe) return;
    onOpenRelease(safe);
  }

  $effect(() => {
    if (!open) return;

    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    void tick().then(() => {
      if (!open) return;
      closeBtnEl?.focus();
    });

    const handleCaptureKeyDown = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (
        document.querySelector(
          '[data-modal-layer="close-confirm"]',
        ) !== null
      ) {
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopImmediatePropagation();
        if (!isBusy) {
          onClose();
        }
        return;
      }
      if (event.key === 'Tab' && dialogEl) {
        const focusables = Array.from(
          dialogEl.querySelectorAll<HTMLElement>(
            'button:not(:disabled), [tabindex]:not([tabindex="-1"])',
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
    if (!isBusy) {
      onClose();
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
      data-modal-layer="update-dialog"
      role="dialog"
      tabindex="-1"
      aria-modal="true"
      aria-labelledby="update-dialog-title"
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
          <h2 id="update-dialog-title">软件更新 · 留白 Reed</h2>
          <p>
            {#if phase === 'checking'}
              正在向 GitHub Releases 检查最新版本...
            {:else if phase === 'up-to-date'}
              当前已是最新版本 v{currentVersion}
            {:else if (phase === 'available' || isActiveTransfer) && availableUpdate}
              发现新版本 v{availableUpdate.currentVersion} → v{availableUpdate.latestVersion}
              {#if availableUpdate.pubDate}
                <span class="pub-date"> · {availableUpdate.pubDate}</span>
              {/if}
            {:else if phase === 'error'}
              更新检查或安装未能完成
            {:else}
              当前版本 v{currentVersion}
            {/if}
          </p>
        </div>
      </div>

      {#if phase === 'checking'}
        <div class="state-box checking-box" role="status">
          <span class="spinner" aria-hidden="true"></span>
          <span>正在连接更新服务器...</span>
        </div>
      {:else if phase === 'up-to-date'}
        <div class="state-box ok-box">
          未检测到高于 <strong>v{currentVersion}</strong> 的正式发布版本。
        </div>
      {:else if (phase === 'available' || isActiveTransfer) && availableUpdate}
        {#if availableUpdate.notes}
          <div class="notes-box" aria-label="更新说明">
            <pre class="notes-text">{availableUpdate.notes}</pre>
          </div>
        {/if}

        {#if !availableUpdate.canAutoInstall}
          <div class="hint-box">
            {#if availableUpdate.installKind === 'dev'}
              当前为开发构建，不会自动覆盖可执行文件，请前往 Releases 页面查看或下载正式版。
            {:else}
              当前为便携版（绿色版），不支持直接覆盖安装，请前往 GitHub Releases 下载最新便携包。
            {/if}
          </div>
        {/if}

        {#if isActiveTransfer}
          <div class="progress-wrap" role="status">
            <div class="progress-meta">
              <span>
                {phase === 'installing'
                  ? allowCloseWhileInstalling
                    ? '安装器已启动，若已取消系统授权可关闭此窗口。'
                    : '校验通过，正在启动安装器并重启...'
                  : '正在下载更新包并准备签名校验...'}
              </span>
              {#if progress}
                <span class="progress-num">
                  {#if progressPercent !== null}
                    {progressPercent}%
                  {:else}
                    {formatBytes(progress.downloadedBytes)}
                  {/if}
                </span>
              {/if}
            </div>
            <div class="progress-track">
              <div
                class="progress-fill"
                class:indeterminate={progressPercent === null || phase === 'installing'}
                style={progressPercent !== null && phase === 'downloading'
                  ? `width: ${progressPercent}%`
                  : undefined}
              ></div>
            </div>
          </div>
        {/if}
      {:else if phase === 'error'}
        <div class="error-box" role="alert">
          {errorMessage ?? '无法连接到更新源，请检查网络或代理设置后重试。'}
        </div>
      {/if}

      <div class="modal-actions">
        <button
          type="button"
          class="btn-ghost"
          bind:this={closeBtnEl}
          disabled={isBusy}
          onclick={onClose}
        >
          {phase === 'available' ? '稍后' : '关闭'}
        </button>

        <div class="actions-right">
          {#if phase === 'available' && availableUpdate}
            <button
              type="button"
              class="btn-secondary"
              onclick={() => handleOpenRelease(availableUpdate.releaseUrl)}
            >
              前往 Releases
            </button>
            {#if availableUpdate.canAutoInstall}
              <button type="button" class="btn-primary" onclick={onInstall}>
                下载并安装
              </button>
            {:else}
              <button
                type="button"
                class="btn-primary"
                onclick={() => handleOpenRelease(availableUpdate.releaseUrl)}
              >
                前往下载便携版
              </button>
            {/if}
          {:else if phase === 'error'}
            <button
              type="button"
              class="btn-secondary"
              onclick={() => handleOpenRelease(availableUpdate?.releaseUrl ?? RELEASES_LATEST_URL)}
            >
              前往 Releases
            </button>
            <button type="button" class="btn-primary" onclick={onRecheck}>
              重试检查
            </button>
          {:else if phase === 'up-to-date'}
            <button
              type="button"
              class="btn-secondary"
              onclick={() => handleOpenRelease(RELEASES_LATEST_URL)}
            >
              查看历史版本
            </button>
            <button type="button" class="btn-primary" onclick={onRecheck}>
              再次检查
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
    z-index: 220;
    background: rgba(15, 23, 42, 0.44);
    backdrop-filter: blur(4px);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }

  .modal-card {
    width: min(460px, 100%);
    padding: 20px 22px 18px;
    border-radius: 14px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: 0 24px 60px rgba(0, 0, 0, 0.28);
    display: flex;
    flex-direction: column;
    gap: 14px;
    color: var(--text-primary);
    outline: none;
  }

  .modal-header {
    display: flex;
    align-items: flex-start;
    gap: 12px;
  }

  .modal-brand {
    width: 30px;
    height: 30px;
    flex-shrink: 0;
    margin-top: 2px;
  }

  .modal-titles {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .modal-titles h2 {
    margin: 0;
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 600;
    letter-spacing: 0.01em;
    color: var(--text-primary);
  }

  .modal-titles p {
    margin: 0;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    line-height: 1.5;
    color: var(--text-secondary);
  }

  .pub-date {
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .state-box,
  .hint-box {
    padding: 10px 12px;
    border-radius: 9px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    line-height: 1.55;
    color: var(--text-secondary);
  }

  .checking-box {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .spinner {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: 2px solid color-mix(in srgb, var(--text-accent) 25%, transparent);
    border-top-color: var(--text-accent);
    animation: spin 0.75s linear infinite;
    flex-shrink: 0;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .notes-box {
    max-height: 210px;
    overflow-y: auto;
    padding: 10px 12px;
    border-radius: 9px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
  }

  .notes-text {
    margin: 0;
    font-family: inherit;
    font-size: calc(12px * var(--ui-font-scale, 1));
    line-height: 1.6;
    color: var(--text-primary);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .progress-wrap {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .progress-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
  }

  .progress-num {
    font-variant-numeric: tabular-nums;
    color: var(--text-accent);
    font-weight: 500;
  }

  .progress-track {
    height: 6px;
    border-radius: 999px;
    overflow: hidden;
    background: color-mix(in srgb, var(--border-subtle) 85%, transparent);
  }

  .progress-fill {
    height: 100%;
    border-radius: 999px;
    background: var(--text-accent);
    transition: width 0.14s ease;
  }

  .progress-fill.indeterminate {
    width: 42%;
    animation: pulse-slide 1.2s ease-in-out infinite;
  }

  @keyframes pulse-slide {
    0% {
      transform: translateX(-100%);
    }
    100% {
      transform: translateX(250%);
    }
  }

  .error-box {
    padding: 9px 11px;
    border-radius: 8px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    line-height: 1.5;
    color: var(--error-text);
    background: var(--error-bg);
    border: 1px solid var(--error-border);
    word-break: break-word;
  }

  .modal-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    margin-top: 2px;
  }

  .actions-right {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  button {
    height: 31px;
    padding: 0 13px;
    border-radius: 7px;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
    transition: background-color 0.13s ease, border-color 0.13s ease, opacity 0.13s ease;
  }

  button:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .btn-ghost {
    background: transparent;
    border: 1px solid transparent;
    color: var(--text-muted);
    padding: 0 10px;
  }

  .btn-ghost:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .btn-secondary {
    background: var(--bg-sidebar);
    border: 1px solid var(--border-subtle);
    color: var(--text-primary);
  }

  .btn-secondary:not(:disabled):hover {
    background: var(--bg-hover);
  }

  .btn-primary {
    background: var(--text-accent);
    border: 1px solid var(--text-accent);
    color: var(--bg-paper);
  }

  .btn-primary:not(:disabled):hover {
    filter: brightness(1.06);
  }
</style>
