<script lang="ts">
  import { tick } from 'svelte';

  interface Props {
    open: boolean;
    query: string;
    caseSensitive: boolean;
    matchCount: number;
    activeMatchIndex: number;
    searching?: boolean;
    onQueryChange: (value: string) => void;
    onToggleCase: () => void;
    onNext: () => void;
    onPrev: () => void;
    onClose: () => void;
  }

  let {
    open,
    query,
    caseSensitive,
    matchCount,
    activeMatchIndex,
    searching = false,
    onQueryChange,
    onToggleCase,
    onNext,
    onPrev,
    onClose,
  }: Props = $props();

  let inputEl = $state<HTMLInputElement | null>(null);
  let isComposing = false;

  export function focusInput(): void {
    void tick().then(() => {
      if (!open || !inputEl) return;
      inputEl.focus();
      inputEl.select();
    });
  }

  $effect(() => {
    if (open) {
      focusInput();
    }
  });

  function handleKeyDown(event: KeyboardEvent) {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      onClose();
      return;
    }
    if (event.key === 'Enter') {
      event.preventDefault();
      if (event.shiftKey) {
        onPrev();
      } else {
        onNext();
      }
    }
  }

  const counterText = $derived.by(() => {
    if (!query) return '';
    if (searching) return '查找中...';
    if (matchCount === 0) return '无匹配';
    return `${activeMatchIndex + 1} / ${matchCount}`;
  });
</script>

{#if open}
  <div class="find-bar" role="search" aria-label="文内查找">
    <input
      bind:this={inputEl}
      type="text"
      class="find-input"
      value={query}
      placeholder="查找文内内容..."
      aria-label="查找关键字"
      spellcheck="false"
      oninput={(event) => {
        if (isComposing) return;
        onQueryChange((event.currentTarget as HTMLInputElement).value);
      }}
      oncompositionstart={() => {
        isComposing = true;
      }}
      oncompositionend={(event) => {
        isComposing = false;
        onQueryChange((event.currentTarget as HTMLInputElement).value);
      }}
      onkeydown={handleKeyDown}
    />

    {#if counterText}
      <span class="find-count" class:empty={matchCount === 0 && !searching} aria-live="polite">
        {counterText}
      </span>
    {/if}

    <button
      type="button"
      class="find-btn case-btn"
      class:active={caseSensitive}
      onclick={onToggleCase}
      title="区分大小写"
      aria-label="区分大小写"
      aria-pressed={caseSensitive}
    >
      Aa
    </button>

    <button
      type="button"
      class="find-btn"
      disabled={matchCount === 0}
      onclick={onPrev}
      title="上一个匹配 (Shift+Enter)"
      aria-label="上一个匹配"
    >
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M4.2 9.8L8 6l3.8 3.8" />
      </svg>
    </button>

    <button
      type="button"
      class="find-btn"
      disabled={matchCount === 0}
      onclick={onNext}
      title="下一个匹配 (Enter)"
      aria-label="下一个匹配"
    >
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M4.2 6.2L8 10l3.8-3.8" />
      </svg>
    </button>

    <button
      type="button"
      class="find-btn"
      onclick={onClose}
      title="关闭查找 (Esc)"
      aria-label="关闭查找"
    >
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M4.5 4.5l7 7M11.5 4.5l-7 7" />
      </svg>
    </button>
  </div>
{/if}

<style>
  .find-bar {
    position: absolute;
    top: 10px;
    right: 16px;
    z-index: 30;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 5px 7px;
    border-radius: 9px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-popover);
    max-width: calc(100% - 24px);
  }

  .find-input {
    width: 196px;
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--border-subtle);
    border-radius: 6px;
    background: var(--bg-sidebar);
    color: var(--text-primary);
    font-size: 12.5px;
    outline: none;
  }

  .find-input:focus {
    border-color: color-mix(in srgb, var(--text-accent) 55%, var(--border-strong));
  }

  .find-count {
    min-width: 48px;
    text-align: center;
    font-size: 11.5px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    padding: 0 4px;
    white-space: nowrap;
  }

  .find-count.empty {
    color: var(--error-text);
  }

  .find-btn {
    width: 26px;
    height: 26px;
    padding: 0;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .find-btn svg {
    width: 13px;
    height: 13px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .find-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .find-btn:disabled {
    opacity: 0.38;
    cursor: not-allowed;
  }

  .case-btn {
    font-size: 11.5px;
    font-weight: 600;
    letter-spacing: -0.02em;
  }

  .case-btn.active {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
  }
</style>
