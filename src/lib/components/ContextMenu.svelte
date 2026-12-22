<script lang="ts">
  import { tick } from 'svelte';

  export type ContextMenuItem =
    | {
        type: 'action';
        id: string;
        label: string;
        shortcut?: string;
        danger?: boolean;
        disabled?: boolean;
        onSelect: () => void;
      }
    | {
        type: 'separator';
        id: string;
      };

  interface Props {
    open: boolean;
    x: number;
    y: number;
    items: ContextMenuItem[];
    onClose: () => void;
  }

  let { open, x, y, items, onClose }: Props = $props();

  let menuEl = $state<HTMLDivElement | null>(null);
  let left = $state(0);
  let top = $state(0);
  let focusedIndex = $state(-1);
  let previouslyFocused: HTMLElement | null = null;
  let openedAt = 0;

  const actionIndices = $derived(
    items
      .map((item, idx) => (item.type === 'action' && !item.disabled ? idx : -1))
      .filter((idx) => idx >= 0),
  );

  function focusItemAt(itemIdx: number) {
    focusedIndex = itemIdx;
    const btn = menuEl?.querySelector<HTMLButtonElement>(`[data-menu-idx="${itemIdx}"]`);
    btn?.focus({ preventScroll: true });
  }

  function closeWithRestore(restoreFocus: boolean) {
    const prev = previouslyFocused;
    previouslyFocused = null;
    onClose();
    if (restoreFocus && prev && prev.isConnected) {
      prev.focus({ preventScroll: true });
    }
  }

  $effect(() => {
    if (!open) return;
    left = x;
    top = y;
    focusedIndex = -1;
    openedAt = Date.now();
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    void tick().then(() => {
      if (!menuEl) return;
      const rect = menuEl.getBoundingClientRect();
      const pad = 8;
      const maxLeft = Math.max(pad, window.innerWidth - rect.width - pad);
      const maxTop = Math.max(pad, window.innerHeight - rect.height - pad);
      left = Math.min(Math.max(pad, x), maxLeft);
      top = Math.min(Math.max(pad, y), maxTop);
      menuEl.focus({ preventScroll: true });
    });

    const handlePointerDown = (event: MouseEvent) => {
      if (menuEl && !menuEl.contains(event.target as Node)) {
        closeWithRestore(false);
      }
    };

    const handleContextMenu = (event: MouseEvent) => {
      if (menuEl && !menuEl.contains(event.target as Node)) {
        closeWithRestore(false);
      }
    };

    const handleKeyDown = (event: KeyboardEvent) => {
      if (document.querySelector('[data-modal-layer="close-confirm"]') !== null) {
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopImmediatePropagation();
        closeWithRestore(true);
        return;
      }
      if (
        (event.ctrlKey || event.metaKey) &&
        (event.key === '=' || event.key === '+' || event.key === '-' || event.key === '0')
      ) {
        event.preventDefault();
        event.stopImmediatePropagation();
        return;
      }
      if (
        event.key === 'ArrowLeft' ||
        event.key === 'ArrowRight' ||
        event.key === 'PageUp' ||
        event.key === 'PageDown'
      ) {
        event.preventDefault();
        event.stopImmediatePropagation();
        return;
      }
      if (actionIndices.length === 0) return;

      if (event.key === 'ArrowDown') {
        event.preventDefault();
        event.stopImmediatePropagation();
        const curPos = actionIndices.indexOf(focusedIndex);
        focusItemAt(actionIndices[(curPos + 1) % actionIndices.length]);
        return;
      }
      if (event.key === 'ArrowUp') {
        event.preventDefault();
        event.stopImmediatePropagation();
        const curPos = actionIndices.indexOf(focusedIndex);
        focusItemAt(
          curPos <= 0
            ? actionIndices[actionIndices.length - 1]
            : actionIndices[curPos - 1],
        );
        return;
      }
      if (event.key === 'Home') {
        event.preventDefault();
        focusItemAt(actionIndices[0]);
        return;
      }
      if (event.key === 'End') {
        event.preventDefault();
        focusItemAt(actionIndices[actionIndices.length - 1]);
        return;
      }
      if (event.key === 'Tab') {
        event.preventDefault();
        const curPos = actionIndices.indexOf(focusedIndex);
        if (event.shiftKey) {
          focusItemAt(
            curPos <= 0
              ? actionIndices[actionIndices.length - 1]
              : actionIndices[curPos - 1],
          );
        } else {
          focusItemAt(actionIndices[(curPos + 1) % actionIndices.length]);
        }
        return;
      }
      if (event.key === 'Enter' || event.key === ' ') {
        event.preventDefault();
        event.stopImmediatePropagation();
        const activeBtn =
          document.activeElement instanceof HTMLButtonElement &&
          menuEl?.contains(document.activeElement)
            ? document.activeElement
            : null;
        const domIdxAttr = activeBtn?.dataset.menuIdx;
        const targetIdx =
          domIdxAttr !== undefined ? Number.parseInt(domIdxAttr, 10) : focusedIndex;
        const item = targetIdx >= 0 ? items[targetIdx] : undefined;
        if (item?.type === 'action' && !item.disabled) {
          previouslyFocused = null;
          onClose();
          item.onSelect();
        }
      }
    };

    const handleScroll = (event: Event) => {
      if (Date.now() - openedAt < 120) return;
      if (menuEl && event.target instanceof Node && menuEl.contains(event.target)) {
        return;
      }
      closeWithRestore(false);
    };

    const handleDismiss = () => closeWithRestore(false);

    window.addEventListener('mousedown', handlePointerDown, true);
    window.addEventListener('contextmenu', handleContextMenu, true);
    window.addEventListener('keydown', handleKeyDown, true);
    window.addEventListener('resize', handleDismiss);
    window.addEventListener('blur', handleDismiss);
    window.addEventListener('scroll', handleScroll, true);

    return () => {
      window.removeEventListener('mousedown', handlePointerDown, true);
      window.removeEventListener('contextmenu', handleContextMenu, true);
      window.removeEventListener('keydown', handleKeyDown, true);
      window.removeEventListener('resize', handleDismiss);
      window.removeEventListener('blur', handleDismiss);
      window.removeEventListener('scroll', handleScroll, true);
    };
  });

  function trigger(item: Extract<ContextMenuItem, { type: 'action' }>) {
    if (item.disabled) return;
    previouslyFocused = null;
    onClose();
    item.onSelect();
  }
</script>

{#if open && items.length > 0}
  <div
    bind:this={menuEl}
    class="context-menu"
    role="menu"
    tabindex="-1"
    style={`left: ${left}px; top: ${top}px;`}
    oncontextmenu={(event) => event.preventDefault()}
  >
    {#each items as item, idx (item.id)}
      {#if item.type === 'separator'}
        <div class="menu-sep" role="separator"></div>
      {:else}
        <button
          type="button"
          class="menu-item"
          class:danger={item.danger}
          class:focused={idx === focusedIndex}
          role="menuitem"
          tabindex="-1"
          data-menu-idx={idx}
          disabled={item.disabled}
          onmouseenter={() => {
            if (!item.disabled) focusedIndex = idx;
          }}
          onfocus={() => {
            if (!item.disabled) focusedIndex = idx;
          }}
          onmousedown={(event) => event.preventDefault()}
          onclick={() => trigger(item)}
        >
          <span class="menu-label">{item.label}</span>
          {#if item.shortcut}
            <span class="menu-shortcut">{item.shortcut}</span>
          {/if}
        </button>
      {/if}
    {/each}
  </div>
{/if}

<style>
  .context-menu {
    position: fixed;
    z-index: 220;
    min-width: 184px;
    max-width: 300px;
    max-height: calc(100vh - 16px);
    overflow-y: auto;
    padding: 5px;
    border-radius: 10px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-popover, 0 12px 32px rgba(0, 0, 0, 0.18));
    display: flex;
    flex-direction: column;
    gap: 1px;
    outline: none;
  }

  .menu-sep {
    height: 1px;
    margin: 4px 6px;
    background: color-mix(in srgb, var(--border-subtle) 85%, transparent);
  }

  .menu-item {
    width: 100%;
    height: 30px;
    padding: 0 10px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-primary);
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    text-align: left;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    outline: none;
    transition: background-color 0.1s ease, color 0.1s ease;
  }

  .menu-item:not(:disabled):hover,
  .menu-item:not(:disabled).focused {
    background: var(--bg-hover);
  }

  .menu-item.danger {
    color: var(--error-text);
  }

  .menu-item.danger:not(:disabled):hover,
  .menu-item.danger:not(:disabled).focused {
    background: color-mix(in srgb, var(--error-text) 12%, transparent);
  }

  .menu-item:disabled {
    opacity: 0.42;
    cursor: not-allowed;
  }

  .menu-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .menu-shortcut {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    flex-shrink: 0;
  }
</style>
