<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { tick } from 'svelte';
  import type { BookCustomMeta } from '../types';

  const MAX_TITLE_LEN = 160;
  const MAX_AUTHOR_LEN = 120;
  const MAX_DESC_LEN = 500;

  interface Props {
    open: boolean;
    bookTitle: string;
    initialMeta?: BookCustomMeta | null;
    busy?: boolean;
    onSave: (meta: BookCustomMeta) => void;
    onClose: () => void;
  }

  let {
    open,
    bookTitle,
    initialMeta = null,
    busy = false,
    onSave,
    onClose,
  }: Props = $props();

  let dialogEl = $state<HTMLDivElement | null>(null);
  let titleEl = $state<HTMLInputElement | null>(null);
  let draftTitle = $state('');
  let draftAuthor = $state('');
  let draftDescription = $state('');
  let previouslyFocused: HTMLElement | null = null;

  $effect(() => {
    if (!open) return;
    draftTitle = initialMeta?.title ?? '';
    draftAuthor = initialMeta?.author ?? '';
    draftDescription = initialMeta?.description ?? '';
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    void tick().then(() => {
      if (open) titleEl?.focus();
    });

    const onKey = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (event.isComposing || event.keyCode === 229) return;
      if (
        document.querySelector(
          '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"], [data-modal-layer="rename-dialog"], [data-modal-layer="export-pdf-dialog"], [data-modal-layer="app-settings-modal"]',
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
            'button:not([disabled]), input:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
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
      if (previouslyFocused && previouslyFocused.isConnected) {
        previouslyFocused.focus();
      }
      previouslyFocused = null;
    };
  });

  function buildMeta(): BookCustomMeta {
    const meta: BookCustomMeta = {};
    const title = draftTitle.trim();
    const author = draftAuthor.trim();
    const description = draftDescription.trim();
    if (title) meta.title = title;
    if (author) meta.author = author;
    if (description) meta.description = description;
    return meta;
  }

  function handleSave() {
    if (busy) return;
    onSave(buildMeta());
  }

  function handleReset() {
    if (busy) return;
    draftTitle = '';
    draftAuthor = '';
    draftDescription = '';
    onSave({});
  }
</script>

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="meta-backdrop" data-modal-layer="book-meta-modal" onclick={onClose}>
    <div
      bind:this={dialogEl}
      class="meta-modal"
      role="dialog"
      aria-modal="true"
      aria-label="编辑书籍信息"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
    >
      <div class="meta-header">
        <div>
          <h2>编辑书籍信息</h2>
          <p class="meta-book-title" title={bookTitle}>{bookTitle}</p>
        </div>
        <button
          type="button"
          class="meta-close"
          aria-label="关闭书籍信息编辑"
          disabled={busy}
          onclick={onClose}
        >
          ×
        </button>
      </div>

      <label class="meta-field">
        <span class="meta-label">自定义标题</span>
        <input
          bind:this={titleEl}
          type="text"
          class="meta-input"
          bind:value={draftTitle}
          maxlength={MAX_TITLE_LEN}
          disabled={busy}
          placeholder={bookTitle}
          aria-label="自定义标题"
          data-escape-local="true"
        />
      </label>

      <label class="meta-field">
        <span class="meta-label">作者</span>
        <input
          type="text"
          class="meta-input"
          bind:value={draftAuthor}
          maxlength={MAX_AUTHOR_LEN}
          disabled={busy}
          placeholder="输入作者名"
          aria-label="作者"
          data-escape-local="true"
        />
      </label>

      <label class="meta-field">
        <span class="meta-label">简介 / 备注</span>
        <textarea
          class="meta-textarea"
          bind:value={draftDescription}
          maxlength={MAX_DESC_LEN}
          rows={4}
          disabled={busy}
          placeholder="输入简介或备注"
          aria-label="简介或备注"
          data-escape-local="true"
        ></textarea>
      </label>

      <div class="meta-footer">
        <button
          type="button"
          class="meta-footer-btn reset"
          disabled={busy}
          onclick={handleReset}
        >
          恢复默认
        </button>
        <div class="meta-footer-actions">
          <button type="button" class="meta-footer-btn" disabled={busy} onclick={onClose}>
            取消
          </button>
          <button
            type="button"
            class="meta-footer-btn primary"
            disabled={busy}
            onclick={handleSave}
          >
            {busy ? '保存中...' : '保存'}
          </button>
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  .meta-backdrop {
    position: fixed;
    inset: 0;
    z-index: 195;
    background: rgba(15, 23, 42, 0.36);
    backdrop-filter: blur(4px);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }

  .meta-modal {
    width: min(440px, 100%);
    padding: 18px 20px;
    border-radius: 16px;
    background: var(--bg-paper);
    box-shadow: 0 24px 60px rgba(0, 0, 0, 0.28);
    color: var(--text-primary);
    display: flex;
    flex-direction: column;
    gap: 14px;
    outline: none;
  }

  .meta-header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }

  .meta-header h2 {
    margin: 0;
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .meta-book-title {
    margin: 2px 0 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    max-width: 340px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta-close {
    width: 26px;
    height: 26px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(18px * var(--ui-font-scale, 1));
    line-height: 1;
    cursor: pointer;
  }

  .meta-close:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .meta-close:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .meta-field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .meta-label {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-muted);
  }

  .meta-input,
  .meta-textarea {
    width: 100%;
    box-sizing: border-box;
    border: none;
    border-radius: 10px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-family: inherit;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    outline: none;
  }

  .meta-input {
    height: 34px;
    padding: 0 12px;
  }

  .meta-textarea {
    padding: 9px 12px;
    line-height: 1.5;
    resize: vertical;
    min-height: 88px;
    max-height: 220px;
  }

  .meta-input:focus,
  .meta-textarea:focus {
    box-shadow: 0 0 0 1.5px var(--text-accent);
  }

  .meta-input:disabled,
  .meta-textarea:disabled {
    opacity: 0.6;
  }

  .meta-footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-top: 4px;
  }

  .meta-footer-actions {
    display: flex;
    gap: 8px;
  }

  .meta-footer-btn {
    height: 30px;
    padding: 0 14px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .meta-footer-btn.reset {
    padding: 0 10px;
    background: transparent;
    color: var(--text-muted);
  }

  .meta-footer-btn.reset:hover:not(:disabled) {
    color: var(--text-primary);
  }

  .meta-footer-btn.primary {
    background: var(--text-accent);
    color: var(--bg-paper);
    font-weight: 550;
  }

  .meta-footer-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }
</style>
