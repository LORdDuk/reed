<script lang="ts">
  import type { BookmarkEntry, DocumentFormat } from '../types';

  interface Props {
    documentPath?: string | null;
    documentFormat: DocumentFormat;
    bookmarks: BookmarkEntry[];
    defaultLabel: string;
    disabled?: boolean;
    mobileMode?: boolean;
    onAddBookmark?: (customLabel?: string) => void;
    onJumpBookmark?: (bm: BookmarkEntry) => void;
    onDeleteBookmark?: (id: string) => void;
  }

  let {
    documentPath = null,
    documentFormat,
    bookmarks = [],
    defaultLabel,
    disabled = false,
    mobileMode = false,
    onAddBookmark,
    onJumpBookmark,
    onDeleteBookmark,
  }: Props = $props();

  let composerOpen = $state(false);
  let draftLabel = $state('');
  let prevDocPath = '';

  $effect(() => {
    const key = documentPath ?? '';
    if (key !== prevDocPath) {
      prevDocPath = key;
      composerOpen = false;
      draftLabel = '';
    }
  });

  function formatMeta(bm: BookmarkEntry): string {
    const pct = `${Math.round(Math.min(1, Math.max(0, bm.scrollRatio)) * 100)}%`;
    if (documentFormat === 'pdf' && bm.pageNumber != null) {
      return `第 ${bm.pageNumber} 页 · ${pct}`;
    }
    if (bm.sectionIndex != null) {
      return `第 ${bm.sectionIndex + 1} 节 · ${pct}`;
    }
    return pct;
  }

  function formatTime(secs: number): string {
    if (!secs || secs <= 0) return '';
    const d = new Date(secs > 1e12 ? secs : secs * 1000);
    if (Number.isNaN(d.getTime())) return '';
    const pad = (n: number) => String(n).padStart(2, '0');
    return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }

  function submit() {
    if (!onAddBookmark || disabled) return;
    const label = draftLabel.trim() || defaultLabel;
    onAddBookmark(label);
    draftLabel = '';
    composerOpen = false;
  }
</script>

<div class="bm-panel" class:mobile={mobileMode}>
  <div class="bm-actions">
    <button
      type="button"
      class="bm-add-btn"
      disabled={disabled || !documentPath || !onAddBookmark}
      onclick={() => {
        if (composerOpen) {
          composerOpen = false;
        } else {
          draftLabel = defaultLabel;
          composerOpen = true;
        }
      }}
    >
      {composerOpen ? '收起输入' : '+ 添加当前书签'}
    </button>
  </div>

  {#if composerOpen}
    <div class="bm-composer">
      <input
        type="text"
        class="bm-input"
        bind:value={draftLabel}
        maxlength="80"
        placeholder="输入书签名称（留空自动命名）"
        aria-label="书签名称"
        data-escape-local="true"
        onkeydown={(e) => {
          if (e.isComposing || e.keyCode === 229) return;
          if (e.key === 'Enter') {
            e.preventDefault();
            submit();
          } else if (e.key === 'Escape') {
            e.preventDefault();
            e.stopPropagation();
            composerOpen = false;
          }
        }}
      />
      <div class="bm-composer-actions">
        <button type="button" class="bm-mini-btn" onclick={() => (composerOpen = false)}>取消</button>
        <button type="button" class="bm-mini-btn primary" {disabled} onclick={submit}>保存</button>
      </div>
    </div>
  {/if}

  <div class="bm-scroll">
    {#if bookmarks.length === 0}
      <p class="bm-empty">
        {#if mobileMode}
          当前文档还没有书签，点击上方按钮标记当前位置。
        {:else}
          当前文档还没有书签，按 Ctrl+Shift+B 或点击上方按钮标记当前位置。
        {/if}
      </p>
    {:else}
      <ul class="bm-list">
        {#each bookmarks as bm (bm.id)}
          <li class="bm-item">
            <button
              type="button"
              class="bm-jump"
              {disabled}
              onclick={() => onJumpBookmark?.(bm)}
            >
              <span class="bm-label" title={bm.label}>{bm.label}</span>
              <span class="bm-meta">
                <span>{formatMeta(bm)}</span>
                {#if bm.createdAt}
                  <span>{formatTime(bm.createdAt)}</span>
                {/if}
              </span>
            </button>
            {#if onDeleteBookmark}
              <button
                type="button"
                class="bm-del-btn"
                title="删除书签"
                aria-label={`删除书签 ${bm.label}`}
                onclick={(e) => {
                  e.stopPropagation();
                  onDeleteBookmark(bm.id);
                }}
              >
                ×
              </button>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </div>
</div>

<style>
  .bm-panel {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .bm-actions {
    padding: 4px 10px 8px;
    flex-shrink: 0;
  }

  .bm-add-btn {
    width: 100%;
    height: 30px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 500;
    cursor: pointer;
    transition: background-color 0.14s ease;
  }

  .bm-add-btn:hover:not(:disabled) {
    background: var(--bg-pill-hover, var(--bg-hover));
  }

  .bm-add-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .bm-composer {
    margin: 0 10px 8px;
    padding: 8px;
    border-radius: 10px;
    background: var(--bg-paper);
    display: flex;
    flex-direction: column;
    gap: 6px;
    flex-shrink: 0;
  }

  .bm-input {
    width: 100%;
    height: 28px;
    padding: 0 8px;
    border: none;
    border-radius: 7px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    outline: none;
  }

  .bm-composer-actions {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
  }

  .bm-mini-btn {
    height: 24px;
    padding: 0 10px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .bm-mini-btn.primary {
    background: var(--text-accent);
    color: var(--bg-paper);
  }

  .bm-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 0 6px 12px;
  }

  .bm-empty {
    margin: 14px 8px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    line-height: 1.6;
    color: var(--text-muted);
  }

  .bm-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .bm-item {
    position: relative;
    display: flex;
    align-items: center;
    border-radius: 8px;
    transition: background-color 0.12s ease;
  }

  .bm-item:hover {
    background: var(--bg-hover);
  }

  .bm-jump {
    flex: 1 1 auto;
    min-width: 0;
    border: none;
    background: transparent;
    padding: 7px 8px 7px 10px;
    text-align: left;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .bm-label {
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .bm-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .bm-del-btn {
    flex: 0 0 24px;
    width: 24px;
    height: 24px;
    margin-right: 4px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(15px * var(--ui-font-scale, 1));
    line-height: 1;
    cursor: pointer;
    opacity: 0;
    transition: opacity 0.12s ease, background-color 0.12s ease, color 0.12s ease;
  }

  .bm-item:hover .bm-del-btn,
  .bm-del-btn:focus-visible {
    opacity: 1;
  }

  .bm-panel.mobile .bm-add-btn {
    height: 44px;
  }

  .bm-panel.mobile .bm-jump {
    min-height: 48px;
    justify-content: center;
  }

  .bm-panel.mobile .bm-del-btn {
    opacity: 1;
    flex: 0 0 40px;
    width: 40px;
    height: 40px;
  }

  .bm-del-btn:hover {
    background: var(--bg-pill);
    color: var(--text-primary);
  }
</style>
