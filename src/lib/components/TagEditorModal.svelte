<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { tick } from 'svelte';

  const MAX_TAGS = 10;
  const MAX_TAG_LEN = 24;

  interface Props {
    open: boolean;
    bookTitle: string;
    currentTags: string[];
    allExistingTags: string[];
    busy?: boolean;
    onSave: (tags: string[]) => void;
    onClose: () => void;
  }

  let {
    open,
    bookTitle,
    currentTags = [],
    allExistingTags = [],
    busy = false,
    onSave,
    onClose,
  }: Props = $props();

  let dialogEl = $state<HTMLDivElement | null>(null);
  let inputEl = $state<HTMLInputElement | null>(null);
  let draftTags = $state<string[]>([]);
  let draftInput = $state('');
  let previouslyFocused: HTMLElement | null = null;

  $effect(() => {
    if (!open) return;
    draftTags = [...currentTags];
    draftInput = '';
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    void tick().then(() => {
      if (open) inputEl?.focus();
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
      if (previouslyFocused && previouslyFocused.isConnected) {
        previouslyFocused.focus();
      }
      previouslyFocused = null;
    };
  });

  function addTag(raw: string) {
    const cleaned = raw.replace(/\s+/g, ' ').trim().slice(0, MAX_TAG_LEN);
    if (!cleaned) return;
    if (draftTags.length >= MAX_TAGS) return;
    const lower = cleaned.toLowerCase();
    if (draftTags.some((t) => t.toLowerCase() === lower)) return;
    draftTags = [...draftTags, cleaned];
  }

  function removeTag(tag: string) {
    const lower = tag.toLowerCase();
    draftTags = draftTags.filter((t) => t.toLowerCase() !== lower);
  }

  function toggleExisting(tag: string) {
    const lower = tag.toLowerCase();
    if (draftTags.some((t) => t.toLowerCase() === lower)) {
      removeTag(tag);
    } else {
      addTag(tag);
    }
  }

  function handleSave() {
    if (draftInput.trim()) {
      addTag(draftInput);
      draftInput = '';
    }
    onSave(draftTags);
  }
</script>

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="tag-backdrop" data-modal-layer="tag-editor-modal" onclick={onClose}>
    <div
      bind:this={dialogEl}
      class="tag-modal"
      role="dialog"
      aria-modal="true"
      aria-label="管理书籍标签"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
    >
      <div class="tag-header">
        <div>
          <h2>管理标签</h2>
          <p class="tag-book-title" title={bookTitle}>{bookTitle}</p>
        </div>
        <button type="button" class="tag-close" aria-label="关闭标签编辑" onclick={onClose}>
          ×
        </button>
      </div>

      <div class="tag-input-row">
        <input
          bind:this={inputEl}
          type="text"
          class="tag-input"
          bind:value={draftInput}
          maxlength={MAX_TAG_LEN}
          disabled={busy || draftTags.length >= MAX_TAGS}
          placeholder={draftTags.length >= MAX_TAGS ? '已达标签上限' : '输入新标签后按回车'}
          aria-label="新标签名称"
          data-escape-local="true"
          onkeydown={(e) => {
            if (e.isComposing || e.keyCode === 229) return;
            if (e.key === 'Enter') {
              e.preventDefault();
              addTag(draftInput);
              draftInput = '';
            }
          }}
        />
        <button
          type="button"
          class="tag-add-btn"
          disabled={busy || !draftInput.trim() || draftTags.length >= MAX_TAGS}
          onclick={() => {
            addTag(draftInput);
            draftInput = '';
            inputEl?.focus();
          }}
        >
          添加
        </button>
      </div>

      <div class="tag-section">
        <div class="tag-section-head">
          <span>已选标签</span>
          <span class="tag-count">{draftTags.length} / {MAX_TAGS}</span>
        </div>
        {#if draftTags.length === 0}
          <p class="tag-empty">暂未添加标签</p>
        {:else}
          <div class="tag-chips">
            {#each draftTags as tag (tag)}
              <span class="tag-chip active">
                <span>{tag}</span>
                <button
                  type="button"
                  class="chip-x"
                  aria-label={`移除标签 ${tag}`}
                  onclick={() => removeTag(tag)}
                >
                  ×
                </button>
              </span>
            {/each}
          </div>
        {/if}
      </div>

      {#if allExistingTags.length > 0}
        <div class="tag-section">
          <div class="tag-section-head">
            <span>常用标签</span>
          </div>
          <div class="tag-chips">
            {#each allExistingTags as tag (tag)}
              {@const selected = draftTags.some((t) => t.toLowerCase() === tag.toLowerCase())}
              <button
                type="button"
                class="tag-chip selectable"
                class:active={selected}
                aria-pressed={selected}
                disabled={busy || (!selected && draftTags.length >= MAX_TAGS)}
                onclick={() => toggleExisting(tag)}
              >
                {tag}
              </button>
            {/each}
          </div>
        </div>
      {/if}

      <div class="tag-footer">
        <button type="button" class="tag-footer-btn" disabled={busy} onclick={onClose}>取消</button>
        <button type="button" class="tag-footer-btn primary" disabled={busy} onclick={handleSave}>
          {busy ? '保存中...' : '保存'}
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .tag-backdrop {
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

  .tag-modal {
    width: min(400px, 100%);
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

  .tag-header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }

  .tag-header h2 {
    margin: 0;
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .tag-book-title {
    margin: 2px 0 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    max-width: 300px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tag-close {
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

  .tag-close:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .tag-input-row {
    display: flex;
    gap: 8px;
  }

  .tag-input {
    flex: 1;
    min-width: 0;
    height: 32px;
    padding: 0 11px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    outline: none;
  }

  .tag-add-btn {
    height: 32px;
    padding: 0 14px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
  }

  .tag-add-btn:hover:not(:disabled) {
    background: var(--bg-pill-hover, var(--bg-hover));
  }

  .tag-add-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .tag-section {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .tag-section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-muted);
  }

  .tag-count {
    font-variant-numeric: tabular-nums;
  }

  .tag-empty {
    margin: 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .tag-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .tag-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 26px;
    padding: 0 10px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
  }

  .tag-chip.selectable {
    cursor: pointer;
  }

  .tag-chip.active {
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 500;
  }

  .chip-x {
    border: none;
    background: transparent;
    color: inherit;
    cursor: pointer;
    padding: 0 1px;
    font-size: calc(14px * var(--ui-font-scale, 1));
    line-height: 1;
    opacity: 0.75;
  }

  .chip-x:hover {
    opacity: 1;
  }

  .tag-footer {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 4px;
  }

  .tag-footer-btn {
    height: 30px;
    padding: 0 14px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .tag-footer-btn.primary {
    background: var(--text-accent);
    color: var(--bg-paper);
    font-weight: 550;
  }

  .tag-footer-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }
</style>
