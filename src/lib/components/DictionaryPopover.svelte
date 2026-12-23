<script lang="ts">
  import { copyTextToClipboard } from '../clipboard';
  import type { DictionaryEntry, DictionaryLookupResponse } from '../types';

  interface Props {
    open: boolean;
    x: number;
    y: number;
    query: string;
    loading?: boolean;
    response?: DictionaryLookupResponse | null;
    error?: string | null;
    canSaveAsAnnotation?: boolean;
    onClose: () => void;
    onSearch: (term: string) => void;
    onConfigureDictionary: () => void;
    onSaveAsAnnotation?: (entry: DictionaryEntry) => void;
    onCopied?: (ok: boolean) => void;
  }

  let {
    open,
    x,
    y,
    query,
    loading = false,
    response = null,
    error = null,
    canSaveAsAnnotation = false,
    onClose,
    onSearch,
    onConfigureDictionary,
    onSaveAsAnnotation,
    onCopied,
  }: Props = $props();

  let draft = $state('');
  let prevQuery = '';
  let popoverEl = $state<HTMLDivElement | null>(null);

  $effect(() => {
    if (open && query !== prevQuery) {
      prevQuery = query;
      draft = query;
    } else if (!open) {
      prevQuery = '';
    }
  });

  $effect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopImmediatePropagation();
        onClose();
      }
    };
    const onDown = (e: MouseEvent) => {
      const target = e.target instanceof Node ? e.target : null;
      if (popoverEl && target && !popoverEl.contains(target)) {
        onClose();
      }
    };
    window.addEventListener('keydown', onKey, true);
    const t = setTimeout(() => window.addEventListener('mousedown', onDown), 0);
    return () => {
      clearTimeout(t);
      window.removeEventListener('keydown', onKey, true);
      window.removeEventListener('mousedown', onDown);
    };
  });

  async function copyEntry(entry: DictionaryEntry) {
    const text = entry.phonetic
      ? `${entry.word} ${entry.phonetic}\n${entry.definition}`
      : `${entry.word}\n${entry.definition}`;
    const ok = await copyTextToClipboard(text);
    onCopied?.(ok);
  }
</script>

{#if open}
  <div
    bind:this={popoverEl}
    class="dict-popover"
    data-popover-layer="dictionary"
    style={`left: ${x}px; top: ${y}px;`}
    role="dialog"
    aria-label="离线词典查词"
  >
    <div class="dict-header">
      <span class="dict-title">
        离线词典
        {#if response?.dictionaryName}
          <span class="dict-badge" title={response.dictionaryName}>{response.dictionaryName}</span>
        {/if}
      </span>
      <button type="button" class="dict-close" aria-label="关闭查词窗口" onclick={onClose}>
        ×
      </button>
    </div>

    {#if response && !response.configured && !loading}
      <div class="dict-empty">
        <p>尚未导入本地离线词典。</p>
        <p class="dict-hint">
          支持 StarDict（<code>.ifo</code> + <code>.idx</code> + <code>.dict/.dict.dz</code>）及本地
          <code>.tsv / .txt / .json</code> 词库，全程离线查询。
        </p>
        <button type="button" class="dict-btn primary" onclick={onConfigureDictionary}>
          导入本地离线词典...
        </button>
      </div>
    {:else}
      <form
        class="dict-search-row"
        onsubmit={(e) => {
          e.preventDefault();
          const t = draft.trim();
          if (t) onSearch(t);
        }}
      >
        <input
          type="text"
          class="dict-input"
          bind:value={draft}
          placeholder="输入词语按回车查询..."
          aria-label="离线词典查询词"
          data-escape-local="true"
        />
        <button type="submit" class="dict-btn" disabled={loading || !draft.trim()}>查询</button>
      </form>

      <div class="dict-body">
        {#if loading}
          <p class="dict-status">正在检索本地词库…</p>
        {:else if error}
          <p class="dict-status is-error">{error}</p>
        {:else if response && response.entries.length > 0}
          {#each response.entries as entry, idx (`${entry.word}-${idx}`)}
            <article class="dict-entry">
              <div class="dict-word-row">
                <strong class="dict-word">{entry.word}</strong>
                {#if entry.phonetic}
                  <span class="dict-phonetic">{entry.phonetic}</span>
                {/if}
              </div>
              <div class="dict-def">
                {#each entry.definition.split('\n') as line}
                  {#if line.trim()}
                    <p>{line}</p>
                  {/if}
                {/each}
              </div>
              <div class="dict-entry-actions">
                <button type="button" class="dict-link-btn" onclick={() => void copyEntry(entry)}>
                  复制释义
                </button>
                {#if canSaveAsAnnotation && onSaveAsAnnotation}
                  <button
                    type="button"
                    class="dict-link-btn primary"
                    onclick={() => onSaveAsAnnotation(entry)}
                  >
                    存为批注
                  </button>
                {/if}
              </div>
            </article>
          {/each}
        {:else if response}
          <p class="dict-status">词典中未找到「{response.query || query}」。</p>
          {#if response.suggestions.length > 0}
            <div class="dict-sugg">
              <div class="dict-sugg-label">相近词条：</div>
              <div class="dict-sugg-chips">
                {#each response.suggestions as sugg (sugg)}
                  <button
                    type="button"
                    class="dict-chip"
                    onclick={() => {
                      draft = sugg;
                      onSearch(sugg);
                    }}
                  >
                    {sugg}
                  </button>
                {/each}
              </div>
            </div>
          {/if}
        {/if}
      </div>
    {/if}
  </div>
{/if}

<style>
  .dict-popover {
    position: fixed;
    z-index: 165;
    width: min(340px, calc(100vw - 24px));
    max-height: min(420px, calc(100vh - 24px));
    border-radius: 12px;
    background: var(--bg-paper);
    color: var(--text-primary);
    box-shadow: var(--shadow-popover);
    padding: 12px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .dict-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .dict-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .dict-badge {
    max-width: 150px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-muted);
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .dict-close {
    width: 24px;
    height: 24px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(16px * var(--ui-font-scale, 1));
    cursor: pointer;
    flex-shrink: 0;
  }

  .dict-close:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .dict-search-row {
    display: flex;
    gap: 6px;
  }

  .dict-input {
    flex: 1;
    min-width: 0;
    height: 29px;
    padding: 0 9px;
    border: none;
    border-radius: 7px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    outline: none;
  }

  .dict-input:focus {
    box-shadow: 0 0 0 1.5px var(--text-accent);
  }

  .dict-btn {
    height: 29px;
    padding: 0 11px;
    border: none;
    border-radius: 7px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    cursor: pointer;
    white-space: nowrap;
  }

  .dict-btn:not(:disabled):hover {
    background: var(--bg-hover);
  }

  .dict-btn.primary {
    background: var(--text-accent);
    color: #fff;
    font-weight: 500;
  }

  .dict-btn:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .dict-body {
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 10px;
    max-height: 300px;
  }

  .dict-empty {
    display: flex;
    flex-direction: column;
    gap: 8px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
  }

  .dict-empty p {
    margin: 0;
  }

  .dict-hint {
    color: var(--text-muted);
    line-height: 1.5;
  }

  .dict-hint code {
    font-family: ui-monospace, SFMono-Regular, Consolas, monospace;
    font-size: 0.92em;
    padding: 1px 4px;
    border-radius: 4px;
    background: var(--bg-pill);
  }

  .dict-entry {
    padding: 9px 10px;
    border-radius: 9px;
    background: var(--bg-pill);
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .dict-word-row {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 6px;
  }

  .dict-word {
    font-size: calc(13.5px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .dict-phonetic {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-family: ui-monospace, 'Segoe UI', sans-serif;
  }

  .dict-def p {
    margin: 0 0 3px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    line-height: 1.55;
    color: var(--text-secondary);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .dict-def p:last-child {
    margin-bottom: 0;
  }

  .dict-entry-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 2px;
  }

  .dict-link-btn {
    padding: 2px 7px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(11px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .dict-link-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .dict-link-btn.primary {
    color: var(--text-accent);
    font-weight: 500;
  }

  .dict-status {
    margin: 6px 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .dict-status.is-error {
    color: var(--error-text);
  }

  .dict-sugg {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .dict-sugg-label {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .dict-sugg-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .dict-chip {
    height: 24px;
    padding: 0 9px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .dict-chip:hover {
    background: var(--bg-active);
    color: var(--text-accent);
  }
</style>
