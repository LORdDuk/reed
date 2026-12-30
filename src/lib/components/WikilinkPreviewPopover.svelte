<script module lang="ts">
  export function clampPreviewPosition(
    anchorRect: Pick<DOMRect, 'left' | 'top' | 'bottom' | 'right'>,
    viewportW: number,
    viewportH: number,
    boxW = 360,
    boxH = 240,
  ): { x: number; y: number } {
    const pad = 12;
    const gap = 8;
    const maxX = Math.max(pad, viewportW - boxW - pad);
    const maxY = Math.max(pad, viewportH - boxH - pad);

    let x = anchorRect.left;
    if (x > maxX) x = maxX;
    if (x < pad) x = pad;

    let y = anchorRect.bottom + gap;
    if (y + boxH + pad > viewportH && anchorRect.top - gap - boxH >= pad) {
      y = anchorRect.top - gap - boxH;
    } else if (y > maxY) {
      y = maxY;
    }
    if (y < pad) y = pad;

    return { x: Math.round(x), y: Math.round(y) };
  }
</script>

<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { getFormatBadgeLabel } from '../formats';
  import type { DocumentFormat, WikilinkPreview } from '../types';

  interface Props {
    open: boolean;
    preview: WikilinkPreview | null;
    loading?: boolean;
    error?: string | null;
    anchorRect: DOMRect | null;
    onOpenTarget: () => void;
    onPointerEnter?: () => void;
    onPointerLeave?: () => void;
    onClose: () => void;
  }

  let {
    open,
    preview,
    loading = false,
    error = null,
    anchorRect,
    onOpenTarget,
    onPointerEnter,
    onPointerLeave,
    onClose,
  }: Props = $props();

  const pos = $derived.by(() => {
    if (!anchorRect) return { x: 16, y: 64 };
    const vw = typeof window !== 'undefined' ? window.innerWidth : 1280;
    const vh = typeof window !== 'undefined' ? window.innerHeight : 720;
    return clampPreviewPosition(anchorRect, vw, vh, 360, 240);
  });

  const badgeLabel = $derived.by(() => {
    if (!preview?.format) return '';
    return getFormatBadgeLabel(preview.format as DocumentFormat);
  });

  $effect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopImmediatePropagation();
        onClose();
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => {
      window.removeEventListener('keydown', onKey, true);
    };
  });
</script>

{#if open && anchorRect}
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <div
    class="wl-preview"
    data-popover-layer="wikilink-preview"
    role="dialog"
    aria-label="双链预览"
    tabindex="-1"
    style={`left:${pos.x}px;top:${pos.y}px`}
    onpointerenter={() => onPointerEnter?.()}
    onpointerleave={() => onPointerLeave?.()}
    onkeydown={(e) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        onClose();
      }
    }}
  >
    {#if loading}
      <p class="wl-status">正在加载双链预览…</p>
    {:else if error}
      <p class="wl-status is-error">{error}</p>
    {:else if preview}
      <div class="wl-head">
        <div class="wl-title-row">
          {#if badgeLabel}
            <span class="wl-badge">{badgeLabel}</span>
          {/if}
          <span class="wl-title">{preview.title || preview.fileName}</span>
        </div>
        {#if preview.blockId}
          <span class="wl-anchor">^{preview.blockId}</span>
        {:else if preview.fragment}
          <span class="wl-anchor">#{preview.fragment}</span>
        {/if}
      </div>

      <p class="wl-excerpt">{preview.excerpt}</p>

      <div class="wl-foot">
        <span class="wl-file">{preview.fileName}</span>
        <button type="button" class="wl-open-btn" onclick={onOpenTarget}>
          打开文档
        </button>
      </div>
    {/if}
  </div>
{/if}

<style>
  .wl-preview {
    position: fixed;
    z-index: 165;
    width: min(360px, calc(100vw - 24px));
    max-height: 260px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 14px;
    border-radius: 12px;
    background: var(--bg-paper);
    color: var(--text-primary);
    border: 1px solid var(--border-subtle);
    box-shadow: 0 14px 36px rgba(0, 0, 0, 0.2);
  }

  .wl-head {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .wl-title-row {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .wl-badge {
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--bg-active);
    color: var(--text-accent);
    font-size: 10px;
    font-weight: 600;
    flex-shrink: 0;
  }

  .wl-title {
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wl-anchor {
    font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-accent);
  }

  .wl-excerpt {
    margin: 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    line-height: 1.55;
    color: var(--text-secondary);
    overflow-y: auto;
    max-height: 148px;
    white-space: pre-wrap;
    word-break: break-word;
  }

  .wl-status {
    margin: 0;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
  }

  .wl-status.is-error {
    color: #dc2626;
  }

  .wl-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-top: 6px;
    border-top: 1px solid var(--border-subtle);
  }

  .wl-file {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wl-open-btn {
    height: 24px;
    padding: 0 10px;
    border: none;
    border-radius: 999px;
    background: var(--text-accent);
    color: var(--bg-paper);
    font-size: calc(11px * var(--ui-font-scale, 1));
    font-weight: 550;
    cursor: pointer;
    flex-shrink: 0;
  }
</style>
