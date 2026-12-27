<script lang="ts">
  import { getFormatBadge } from '../formats';
  import type { LibraryBookItem, LibraryViewMode } from '../types';
  import { progressPercent } from './mobileLibraryModel';

  interface Props {
    item: LibraryBookItem;
    viewMode: LibraryViewMode;
    coverUrl?: string | null;
    disabled?: boolean;
    selectionMode?: boolean;
    selected?: boolean;
    onToggleSelect?: () => void;
    onOpen: (item: LibraryBookItem) => void;
    onOpenActionSheet?: (item: LibraryBookItem) => void;
  }

  let {
    item,
    viewMode,
    coverUrl = null,
    disabled = false,
    selectionMode = false,
    selected = false,
    onToggleSelect,
    onOpen,
    onOpenActionSheet,
  }: Props = $props();

  const badge = $derived(getFormatBadge(item.format, item.fileName));
  const pct = $derived(progressPercent(item.progress));
  const progressLabel = $derived(pct >= 100 ? '已读完' : pct > 0 ? `${pct}%` : '未读');
  const displayAuthor = $derived((item.author ?? '').trim());

  const cardAccent = $derived.by(() => {
    switch (item.format) {
      case 'markdown':
        return 'var(--badge-md, #2e6f5e)';
      case 'pdf':
        return 'var(--badge-pdf, #b13b2e)';
      case 'epub':
        return 'var(--badge-epub, #2f6a4a)';
      case 'mobi':
        return 'var(--badge-mobi, #8c5a2b)';
      case 'cbz':
        return 'var(--badge-cbz, #6f4f9e)';
      case 'docx':
        return 'var(--badge-docx, #2b5ca8)';
      case 'xlsx':
        return 'var(--badge-xlsx, #1b7a4b)';
      case 'pptx':
        return 'var(--badge-pptx, #b84b2c)';
      case 'tabular':
        return 'var(--badge-tabular, #1d6f63)';
      case 'html':
        return 'var(--badge-html, #b45309)';
      default:
        return 'var(--text-accent)';
    }
  });

  let longPressTimer: ReturnType<typeof setTimeout> | null = null;
  let suppressTimer: ReturnType<typeof setTimeout> | null = null;
  let longPressStart: { x: number; y: number } | null = null;
  let suppressNextClick = false;

  function clearLongPress() {
    if (longPressTimer !== null) {
      clearTimeout(longPressTimer);
      longPressTimer = null;
    }
    longPressStart = null;
  }

  function clearSuppressTimer() {
    if (suppressTimer !== null) {
      clearTimeout(suppressTimer);
      suppressTimer = null;
    }
  }

  $effect(() => () => {
    clearLongPress();
    clearSuppressTimer();
  });

  function handleTouchStart(event: TouchEvent) {
    if (event.touches.length !== 1) {
      clearLongPress();
      return;
    }
    if (!onOpenActionSheet || disabled || selectionMode) return;
    if ((event.target as Element | null)?.closest('button')) return;
    const t = event.touches[0];
    longPressStart = { x: t.clientX, y: t.clientY };
    longPressTimer = setTimeout(() => {
      longPressTimer = null;
      longPressStart = null;
      suppressNextClick = true;
      clearSuppressTimer();
      suppressTimer = setTimeout(() => {
        suppressNextClick = false;
        suppressTimer = null;
      }, 600);
      onOpenActionSheet(item);
    }, 450);
  }

  function handleTouchMove(event: TouchEvent) {
    if (event.touches.length !== 1) {
      clearLongPress();
      return;
    }
    if (!longPressStart) return;
    const t = event.touches[0];
    if (Math.hypot(t.clientX - longPressStart.x, t.clientY - longPressStart.y) > 10) {
      clearLongPress();
    }
  }

  function handleOpen() {
    if (suppressNextClick) {
      suppressNextClick = false;
      clearSuppressTimer();
      return;
    }
    if (disabled) return;
    if (selectionMode) {
      onToggleSelect?.();
      return;
    }
    onOpen(item);
  }

  function handleMoreClick(event: MouseEvent) {
    event.stopPropagation();
    if (!disabled && onOpenActionSheet) {
      onOpenActionSheet(item);
    }
  }
</script>

{#if viewMode === 'grid'}
  <div class="mb-grid-item" class:is-disabled={disabled} style={`--card-accent: ${cardAccent};`}>
    <div
      class="mb-cover-frame"
      class:is-selected={selectionMode && selected}
      role="button"
      tabindex={disabled ? -1 : 0}
      aria-label={selectionMode
        ? `${selected ? '取消选择' : '选择'} ${item.title}`
        : `打开 ${item.title}`}
      aria-pressed={selectionMode ? selected : undefined}
      onclick={handleOpen}
      ontouchstart={handleTouchStart}
      ontouchmove={handleTouchMove}
      ontouchend={clearLongPress}
      ontouchcancel={clearLongPress}
      onkeydown={(e) => {
        if (e.target !== e.currentTarget) return;
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          handleOpen();
        }
      }}
    >
      {#if coverUrl}
        <img class="mb-cover-img" src={coverUrl} alt={item.title} loading="lazy" decoding="async" />
        {#if pct > 0}
          <div class="mb-cover-progress" aria-hidden="true">
            <div class="mb-cover-progress-fill" style={`width: ${pct}%`}></div>
          </div>
        {/if}
      {:else}
        <div class="mb-paper-cover">
          <div class="mb-top-band" aria-hidden="true"></div>
          <div class="mb-paper-head">
            {#if badge}
              <span class="mb-format-pill">{badge.label}</span>
            {/if}
            {#if item.isFavorite}
              <span class="mb-fav-star" role="img" aria-label="已收藏">
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path
                    d="M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.9L12 16.9 6.8 19.7l1-5.9-4.3-4.1 5.9-.9z"
                    fill="currentColor"
                  />
                </svg>
              </span>
            {/if}
          </div>
          <div class="mb-paper-title">{item.title}</div>
          <div class="mb-paper-track" aria-hidden="true">
            <div class="mb-paper-fill" style={`width: ${pct}%`}></div>
          </div>
        </div>
      {/if}

      {#if selectionMode}
        <span class="mb-check" class:is-checked={selected} aria-hidden="true">
          {#if selected}
            <svg viewBox="0 0 24 24">
              <path
                d="M5 12.5l4.5 4.5L19 7.5"
                fill="none"
                stroke="currentColor"
                stroke-width="2.8"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
          {/if}
        </span>
      {/if}
    </div>

    <div class="mb-grid-foot">
      {#if coverUrl}
        <div
          class="mb-foot-copy"
          role="presentation"
          onclick={handleOpen}
        >
          <span class="mb-foot-title">{item.title}</span>
          <span class="mb-foot-progress">{progressLabel}</span>
        </div>
      {:else}
        <span class="mb-foot-progress mb-foot-progress-solo">{progressLabel}</span>
      {/if}

      {#if !selectionMode && onOpenActionSheet}
        <button
          type="button"
          class="mb-more-btn"
          aria-label={`更多操作 ${item.title}`}
          {disabled}
          onclick={handleMoreClick}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <circle cx="6" cy="12" r="1.8" fill="currentColor" />
            <circle cx="12" cy="12" r="1.8" fill="currentColor" />
            <circle cx="18" cy="12" r="1.8" fill="currentColor" />
          </svg>
        </button>
      {/if}
    </div>
  </div>
{:else}
  <div
    class="mb-list-card"
    class:is-disabled={disabled}
    class:is-selected={selectionMode && selected}
    style={`--card-accent: ${cardAccent};`}
    role="button"
    tabindex={disabled ? -1 : 0}
    aria-label={selectionMode
      ? `${selected ? '取消选择' : '选择'} ${item.title}`
      : `打开 ${item.title}`}
    aria-pressed={selectionMode ? selected : undefined}
    onclick={handleOpen}
    ontouchstart={handleTouchStart}
    ontouchmove={handleTouchMove}
    ontouchend={clearLongPress}
    ontouchcancel={clearLongPress}
    onkeydown={(e) => {
      if (e.target !== e.currentTarget) return;
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        handleOpen();
      }
    }}
  >
    {#if selectionMode}
      <span class="mb-check mb-list-check" class:is-checked={selected} aria-hidden="true">
        {#if selected}
          <svg viewBox="0 0 24 24">
            <path
              d="M5 12.5l4.5 4.5L19 7.5"
              fill="none"
              stroke="currentColor"
              stroke-width="2.8"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
        {/if}
      </span>
    {/if}

    <div class="mb-list-thumb" aria-hidden="true">
      {#if coverUrl}
        <img src={coverUrl} alt="" loading="lazy" decoding="async" />
      {:else}
        <span class="mb-list-badge">{badge?.label ?? 'DOC'}</span>
      {/if}
    </div>

    <div class="mb-list-body">
      <div class="mb-list-title">{item.title}</div>
      <div class="mb-list-sub">
        {#if displayAuthor}
          <span class="mb-list-author">{displayAuthor}</span>
          <span>·</span>
        {:else if item.subtitle}
          <span class="mb-list-author">{item.subtitle}</span>
          <span>·</span>
        {/if}
        <span class="mb-list-progress">{pct >= 100 ? '已读完' : pct > 0 ? `已读 ${pct}%` : '未读'}</span>
      </div>
      {#if pct > 0}
        <div class="mb-list-track" aria-hidden="true">
          <div class="mb-list-fill" style={`width: ${pct}%`}></div>
        </div>
      {/if}
    </div>

    {#if !selectionMode && onOpenActionSheet}
      <button
        type="button"
        class="mb-more-btn mb-list-more"
        aria-label={`更多操作 ${item.title}`}
        {disabled}
        onclick={handleMoreClick}
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="12" cy="6" r="1.8" fill="currentColor" />
          <circle cx="12" cy="12" r="1.8" fill="currentColor" />
          <circle cx="12" cy="18" r="1.8" fill="currentColor" />
        </svg>
      </button>
    {/if}
  </div>
{/if}

<style>
  .mb-grid-item {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .mb-grid-item.is-disabled,
  .mb-list-card.is-disabled {
    opacity: 0.55;
  }

  .mb-cover-frame {
    position: relative;
    aspect-ratio: 3 / 4.05;
    width: 100%;
    border-radius: 4px 8px 8px 4px;
    overflow: hidden;
    background: var(--bg-paper);
    border: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-card);
    -webkit-tap-highlight-color: transparent;
    transition: transform 0.14s ease, box-shadow 0.14s ease;
  }

  .mb-cover-frame::before {
    content: '';
    position: absolute;
    inset: 0 auto 0 0;
    width: 9px;
    background: linear-gradient(
      90deg,
      rgba(0, 0, 0, 0.14) 0%,
      rgba(255, 255, 255, 0.14) 45%,
      transparent 100%
    );
    pointer-events: none;
    z-index: 2;
  }

  .mb-cover-frame:active {
    transform: scale(0.97);
  }

  .mb-cover-frame.is-selected {
    box-shadow: 0 0 0 2.5px var(--text-accent), var(--shadow-card);
  }

  .mb-cover-img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .mb-cover-progress {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 3px;
    background: rgba(0, 0, 0, 0.24);
    z-index: 3;
  }

  .mb-cover-progress-fill {
    height: 100%;
    background: var(--brand-dot, #c86a3b);
  }

  .mb-paper-cover {
    position: relative;
    height: 100%;
    padding: 11px 10px 10px 14px;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    background: var(--bg-paper);
  }

  .mb-top-band {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    height: 3.5px;
    background: var(--card-accent);
  }

  .mb-paper-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 4px;
    padding-top: 2px;
  }

  .mb-format-pill {
    display: inline-flex;
    align-items: center;
    padding: 2px 6px;
    border-radius: 999px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 600;
    line-height: 1.1;
    background: color-mix(in srgb, var(--card-accent) 13%, transparent);
    color: var(--card-accent);
  }

  .mb-fav-star {
    display: inline-flex;
    color: var(--brand-dot, #c86a3b);
    flex-shrink: 0;
  }

  .mb-fav-star svg {
    width: 13px;
    height: 13px;
  }

  .mb-paper-title {
    margin: auto 0;
    padding: 6px 0;
    font-family: var(--display-font-family, inherit);
    font-size: calc(13px * var(--ui-font-scale, 1));
    font-weight: 600;
    line-height: 1.38;
    color: var(--text-primary);
    display: -webkit-box;
    -webkit-line-clamp: 4;
    line-clamp: 4;
    -webkit-box-orient: vertical;
    overflow: hidden;
    word-break: break-word;
  }

  .mb-paper-track {
    width: 100%;
    height: 3px;
    border-radius: 999px;
    background: var(--bg-elevated);
    overflow: hidden;
    flex-shrink: 0;
  }

  .mb-paper-fill {
    height: 100%;
    border-radius: 999px;
    background: var(--card-accent);
  }

  .mb-check {
    position: absolute;
    top: 8px;
    left: 8px;
    z-index: 4;
    width: 24px;
    height: 24px;
    border-radius: 999px;
    border: 2px solid rgba(255, 255, 255, 0.9);
    background: rgba(20, 22, 20, 0.38);
    color: var(--bg-paper);
    display: grid;
    place-items: center;
  }

  .mb-check.is-checked {
    border-color: var(--text-accent);
    background: var(--text-accent);
  }

  .mb-check svg {
    width: 13px;
    height: 13px;
  }

  .mb-grid-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    min-height: 32px;
    padding-left: 2px;
    margin-top: 2px;
    min-width: 0;
  }

  .mb-grid-foot .mb-more-btn {
    justify-content: flex-end;
    padding-right: 1px;
  }

  .mb-foot-copy {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    padding-right: 4px;
    line-height: 1.25;
  }

  .mb-foot-title {
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mb-foot-progress {
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .mb-foot-progress-solo {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mb-more-btn {
    width: 44px;
    height: 44px;
    margin: -8px 0;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    padding: 0;
    -webkit-tap-highlight-color: transparent;
  }

  .mb-more-btn:active {
    background: var(--bg-hover);
  }

  .mb-more-btn svg {
    width: 18px;
    height: 18px;
  }

  .mb-list-card {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 6px 10px 10px;
    border-radius: 16px;
    background: var(--bg-paper);
    border: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-card);
    min-width: 0;
    -webkit-tap-highlight-color: transparent;
  }

  .mb-list-card.is-selected {
    border-color: var(--text-accent);
    box-shadow: 0 0 0 1px var(--text-accent), var(--shadow-card);
  }

  .mb-list-check {
    position: static;
    border-color: var(--border-strong);
    background: transparent;
    flex-shrink: 0;
  }

  .mb-list-thumb {
    width: 44px;
    height: 56px;
    border-radius: 8px;
    overflow: hidden;
    flex-shrink: 0;
    border: 1px solid var(--border-hairline);
    background: color-mix(in srgb, var(--card-accent) 12%, var(--bg-paper));
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .mb-list-thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .mb-list-badge {
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 700;
    color: var(--card-accent);
  }

  .mb-list-body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .mb-list-title {
    font-size: calc(14px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mb-list-sub {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    min-width: 0;
  }

  .mb-list-author {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mb-list-progress {
    flex-shrink: 0;
    font-variant-numeric: tabular-nums;
  }

  .mb-list-track {
    width: 100%;
    max-width: 140px;
    height: 4px;
    border-radius: 999px;
    background: var(--bg-elevated);
    overflow: hidden;
  }

  .mb-list-fill {
    height: 100%;
    border-radius: 999px;
    background: var(--text-accent);
  }

  .mb-list-more {
    margin: 0;
  }
</style>
