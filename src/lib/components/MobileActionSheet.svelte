<script lang="ts">
  export interface MobileActionSheetItem {
    id: string;
    label: string;
    danger?: boolean;
    disabled?: boolean;
    onSelect: () => void;
  }

  interface Props {
    open: boolean;
    title: string;
    subtitle?: string;
    actions: MobileActionSheetItem[];
    onClose: () => void;
  }

  let { open, title, subtitle = '', actions, onClose }: Props = $props();

  let dragStartY = $state<number | null>(null);
  let dragOffsetY = $state(0);

  $effect(() => {
    if (!open) {
      dragStartY = null;
      dragOffsetY = 0;
      return;
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopImmediatePropagation();
        onClose();
      }
    };
    window.addEventListener('keydown', handleKeyDown, true);
    return () => {
      window.removeEventListener('keydown', handleKeyDown, true);
    };
  });

  function handleDragStart(event: PointerEvent) {
    dragStartY = event.clientY;
    dragOffsetY = 0;
    (event.currentTarget as HTMLElement | null)?.setPointerCapture?.(event.pointerId);
  }

  function handleDragMove(event: PointerEvent) {
    if (dragStartY === null) return;
    const dy = Math.max(0, event.clientY - dragStartY);
    dragOffsetY = dy;
  }

  function handleDragEnd() {
    if (dragStartY === null) return;
    const shouldClose = dragOffsetY >= 72;
    dragStartY = null;
    dragOffsetY = 0;
    if (shouldClose) {
      onClose();
    }
  }
</script>

{#if open}
  <button
    type="button"
    class="action-sheet-backdrop"
    aria-label="关闭操作菜单"
    onclick={onClose}
  ></button>

  <div
    class="action-sheet"
    role="dialog"
    aria-modal="true"
    aria-label={title}
    data-modal-layer="mobile-action-sheet"
    style={dragOffsetY > 0 ? `transform: translateY(${dragOffsetY}px); transition: none;` : undefined}
  >
    <div
      class="action-sheet-drag-zone"
      role="presentation"
      onpointerdown={handleDragStart}
      onpointermove={handleDragMove}
      onpointerup={handleDragEnd}
      onpointercancel={handleDragEnd}
    >
      <span class="action-sheet-handle" aria-hidden="true"></span>
      <div class="action-sheet-head">
        <div class="action-sheet-title" {title}>{title}</div>
        {#if subtitle}
          <div class="action-sheet-sub">{subtitle}</div>
        {/if}
      </div>
    </div>

    <div class="action-sheet-list">
      {#each actions as action (action.id)}
        <button
          type="button"
          class="action-sheet-item"
          class:danger={action.danger}
          disabled={action.disabled}
          onclick={() => {
            onClose();
            action.onSelect();
          }}
        >
          {action.label}
        </button>
      {/each}
    </div>

    <div class="action-sheet-footer">
      <button type="button" class="action-sheet-cancel" onclick={onClose}>取消</button>
    </div>
  </div>
{/if}

<style>
  .action-sheet-backdrop {
    position: fixed;
    inset: 0;
    z-index: 190;
    border: none;
    padding: 0;
    background: rgba(15, 23, 42, 0.42);
  }

  .action-sheet {
    position: fixed;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 200;
    background: var(--bg-paper);
    border-top-left-radius: 18px;
    border-top-right-radius: 18px;
    border-top: 1px solid var(--border-subtle);
    box-shadow: 0 -12px 36px rgba(0, 0, 0, 0.22);
    padding-bottom: calc(env(safe-area-inset-bottom, 0px) + 10px);
    transition: transform 0.18s ease-out;
    max-height: 76vh;
    display: flex;
    flex-direction: column;
  }

  .action-sheet-drag-zone {
    touch-action: none;
    padding: 8px 18px 10px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .action-sheet-handle {
    display: block;
    width: 38px;
    height: 4px;
    border-radius: 999px;
    margin: 0 auto 10px;
    background: var(--border-strong);
  }

  .action-sheet-head {
    min-width: 0;
  }

  .action-sheet-title {
    font-size: calc(14.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .action-sheet-sub {
    margin-top: 2px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .action-sheet-list {
    overflow-y: auto;
    padding: 6px 10px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .action-sheet-item {
    border: none;
    background: transparent;
    color: var(--text-primary);
    text-align: left;
    min-height: 48px;
    padding: 10px 14px;
    border-radius: 10px;
    font-size: calc(14.5px * var(--ui-font-scale, 1));
    font-weight: 500;
  }

  .action-sheet-item:active {
    background: var(--bg-pill);
  }

  .action-sheet-item.danger {
    color: #b42318;
  }

  .action-sheet-item:disabled {
    opacity: 0.42;
  }

  .action-sheet-footer {
    padding: 6px 12px 0;
    border-top: 1px solid var(--border-subtle);
  }

  .action-sheet-cancel {
    width: 100%;
    min-height: 46px;
    border: none;
    border-radius: 12px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 600;
  }
</style>
