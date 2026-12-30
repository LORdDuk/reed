<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { tick } from 'svelte';
  import { parseAndSanitizeMermaidSvg } from '../enhancers/mermaid';
  import type { LightboxMedia } from '../types';

  interface Props {
    media: LightboxMedia | null;
    gallery?: LightboxMedia[];
    galleryIndex?: number;
    onNavigate?: (index: number) => void;
    onExportDiagram?: (
      format: 'svg' | 'png',
      media: Extract<LightboxMedia, { kind: 'svg' }>,
    ) => Promise<void> | void;
    onClose: () => void;
    onLinkClick?: (href: string) => void;
  }

  let {
    media,
    gallery = [],
    galleryIndex = 0,
    onNavigate,
    onExportDiagram,
    onClose,
    onLinkClick,
  }: Props = $props();

  let zoom = $state(1);
  let exporting = $state(false);
  let dialogEl = $state<HTMLDivElement | null>(null);
  let closeBtnEl = $state<HTMLButtonElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;
  const hasGallery = $derived(gallery.length > 1 && typeof onNavigate === 'function');
  const safeSvgHtml = $derived.by(() => {
    if (!media || media.kind !== 'svg') return '';
    try {
      const sanitized = parseAndSanitizeMermaidSvg(media.svgHtml);
      return new XMLSerializer().serializeToString(sanitized);
    } catch {
      return '';
    }
  });

  function clampZoom(next: number): number {
    return Math.min(3, Math.max(0.5, Math.round(next * 100) / 100));
  }

  function stepGallery(delta: number) {
    if (!hasGallery || !onNavigate) return;
    const nextIdx = (galleryIndex + delta + gallery.length) % gallery.length;
    onNavigate(nextIdx);
  }

  async function triggerExport(format: 'svg' | 'png') {
    if (!media || media.kind !== 'svg' || !onExportDiagram || exporting) return;
    exporting = true;
    try {
      await onExportDiagram(format, media);
    } finally {
      exporting = false;
    }
  }

  const isOpen = $derived(media !== null);

  $effect(() => {
    if (media) {
      zoom = 1;
    }
  });

  $effect(() => {
    if (!isOpen) return;

    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    void tick().then(() => {
      if (!isOpen) return;
      closeBtnEl?.focus();
    });

    const handleCaptureKeyDown = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (
        document.querySelector(
          '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"], [data-modal-layer="rename-dialog"], [data-modal-layer="export-pdf-dialog"], [data-modal-layer="pdf-extract-dialog"], [data-modal-layer="app-settings-modal"], [data-modal-layer="global-annotations-modal"], [data-modal-layer="reading-stats-modal"], [data-modal-layer="book-meta-modal"], [data-modal-layer="tag-editor-modal"], [data-modal-layer="mobile-action-sheet"], [data-modal-layer="workspace-search"], [data-modal-layer="quick-switcher"], [data-modal-layer="shortcuts-dialog"], [data-modal-layer="mobile-sheet"]',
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
      if (event.key === 'ArrowLeft' && hasGallery) {
        event.preventDefault();
        event.stopImmediatePropagation();
        stepGallery(-1);
        return;
      }
      if (event.key === 'ArrowRight' && hasGallery) {
        event.preventDefault();
        event.stopImmediatePropagation();
        stepGallery(1);
        return;
      }
      if (event.key === 'Tab' && dialogEl) {
        const focusables = Array.from(
          dialogEl.querySelectorAll<HTMLElement>(
            'button:not(:disabled), [href], input:not(:disabled), [tabindex]:not([tabindex="-1"])',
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
        return;
      }
      if ((event.ctrlKey || event.metaKey) && (event.key === '=' || event.key === '+')) {
        event.preventDefault();
        zoom = clampZoom(zoom * 1.15);
      } else if ((event.ctrlKey || event.metaKey) && event.key === '-') {
        event.preventDefault();
        zoom = clampZoom(zoom / 1.15);
      } else if ((event.ctrlKey || event.metaKey) && event.key === '0') {
        event.preventDefault();
        zoom = 1;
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

  function handleSvgInteraction(event: MouseEvent) {
    const anchor = (event.target as Element | null)?.closest('a');
    if (!anchor) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.type === 'click' && event.button === 0) {
      const href = anchor.getAttribute('href') ?? anchor.getAttribute('xlink:href');
      if (href && href.trim() && onLinkClick) {
        onClose();
        onLinkClick(href.trim());
      }
    }
  }
</script>

{#if media}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="lightbox-backdrop" onclick={onClose}>
    <div
      class="lightbox-shell"
      bind:this={dialogEl}
      role="dialog"
      tabindex="-1"
      aria-modal="true"
      aria-label={media.kind === 'image' ? (media.alt || '图片预览') : media.title}
      onclick={(event) => event.stopPropagation()}
    >
      <div class="lightbox-toolbar">
        <span class="lightbox-title">
          {media.kind === 'image' ? media.alt || '图片预览' : media.title}
        </span>

        <div class="lightbox-actions">
          {#if hasGallery}
            <button
              type="button"
              class="lb-btn"
              onclick={() => stepGallery(-1)}
              aria-label="上一张 (←)"
              title="上一张 (←)"
            >
              ‹
            </button>
            <span class="lb-counter">{galleryIndex + 1} / {gallery.length}</span>
            <button
              type="button"
              class="lb-btn"
              onclick={() => stepGallery(1)}
              aria-label="下一张 (→)"
              title="下一张 (→)"
            >
              ›
            </button>
            <span class="lb-sep" aria-hidden="true"></span>
          {/if}
          {#if media.kind === 'svg' && onExportDiagram}
            <button
              type="button"
              class="lb-btn text"
              disabled={exporting}
              onclick={() => void triggerExport('svg')}
              title="导出为 SVG 矢量图"
            >
              导出 SVG
            </button>
            <button
              type="button"
              class="lb-btn text"
              disabled={exporting}
              onclick={() => void triggerExport('png')}
              title="导出为高清 PNG 图片"
            >
              导出 PNG
            </button>
            <span class="lb-sep" aria-hidden="true"></span>
          {/if}
          <button
            type="button"
            class="lb-btn"
            onclick={() => (zoom = clampZoom(zoom / 1.15))}
            disabled={zoom <= 0.5}
            aria-label="缩小"
            title="缩小"
          >
            −
          </button>
          <span class="lb-zoom">{Math.round(zoom * 100)}%</span>
          <button
            type="button"
            class="lb-btn"
            onclick={() => (zoom = clampZoom(zoom * 1.15))}
            disabled={zoom >= 3}
            aria-label="放大"
            title="放大"
          >
            +
          </button>
          <button type="button" class="lb-btn text" onclick={() => (zoom = 1)} title="适应窗口">
            适应窗口
          </button>
          <button
            type="button"
            class="lb-btn close"
            bind:this={closeBtnEl}
            onclick={onClose}
            aria-label="关闭预览 (Esc)"
            title="关闭 (Esc)"
          >
            ×
          </button>
        </div>
      </div>

      <div class="lightbox-stage">
        <div class="lightbox-content">
          {#if media.kind === 'image'}
            <img
              class="lightbox-img"
              class:zoomed={zoom !== 1}
              src={media.src}
              alt={media.alt}
              style={`zoom: ${zoom};`}
            />
          {:else}
            <div
              class="lightbox-svg"
              class:zoomed={zoom !== 1}
              style={`zoom: ${zoom};`}
              onclick={handleSvgInteraction}
              onauxclick={handleSvgInteraction}
            >
              {@html safeSvgHtml}
            </div>
          {/if}
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  .lightbox-backdrop {
    position: fixed;
    inset: 0;
    z-index: 130;
    background: rgba(14, 16, 20, 0.72);
    backdrop-filter: blur(4px);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
  }

  .lightbox-shell {
    width: min(92vw, 1080px);
    height: min(88vh, 820px);
    border-radius: 12px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-popover);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .lightbox-toolbar {
    height: 42px;
    padding: 0 12px 0 16px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    border-bottom: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    flex-shrink: 0;
  }

  .lightbox-title {
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 500;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .lightbox-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .lb-btn {
    height: 26px;
    min-width: 26px;
    padding: 0 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-paper);
    color: var(--text-secondary);
    font-size: calc(13px * var(--ui-font-scale, 1));
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .lb-btn.text {
    font-size: calc(12px * var(--ui-font-scale, 1));
  }

  .lb-btn.close {
    font-size: calc(16px * var(--ui-font-scale, 1));
    margin-left: 4px;
  }

  .lb-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .lb-btn:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .lb-zoom {
    min-width: 44px;
    text-align: center;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }

  .lb-counter {
    min-width: 44px;
    text-align: center;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .lb-sep {
    width: 1px;
    height: 14px;
    margin: 0 3px;
    background: var(--border-subtle);
    flex-shrink: 0;
  }

  .lightbox-stage {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 24px;
    display: flex;
    background: color-mix(in srgb, var(--bg-app) 35%, var(--bg-paper));
  }

  .lightbox-content {
    margin: auto;
    flex-shrink: 0;
    max-width: 100%;
  }

  .lightbox-img {
    display: block;
    max-width: 100%;
    max-height: calc(88vh - 96px);
    object-fit: contain;
    border-radius: var(--radius-sm);
  }

  .lightbox-img.zoomed {
    max-width: none;
    max-height: none;
  }

  .lightbox-svg {
    max-width: 100%;
  }

  .lightbox-svg.zoomed {
    max-width: none;
  }

  .lightbox-svg :global(svg) {
    max-width: 100%;
    height: auto;
    display: block;
  }

  .lightbox-svg.zoomed :global(svg) {
    max-width: none;
  }
</style>
