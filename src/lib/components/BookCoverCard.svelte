<script lang="ts">
  import { getFormatBadge } from '../formats';
  import type { LibraryBookItem, LibraryViewMode } from '../types';

  interface Props {
    item: LibraryBookItem;
    viewMode: LibraryViewMode;
    coverUrl?: string | null;
    disabled?: boolean;
    inShelf?: boolean;
    showAddToShelf?: boolean;
    onAddToShelf?: () => void;
    author?: string;
    description?: string;
    selectionMode?: boolean;
    selected?: boolean;
    mobileMode?: boolean;
    onToggleSelect?: () => void;
    onOpen: (item: LibraryBookItem) => void;
    onToggleFavorite?: (item: LibraryBookItem) => void;
    onRemoveRecent?: (item: LibraryBookItem) => void;
    onContextMenu?: (event: MouseEvent, item: LibraryBookItem) => void;
    onOpenActionSheet?: (item: LibraryBookItem) => void;
  }

  let {
    item,
    viewMode,
    coverUrl = null,
    disabled = false,
    inShelf = false,
    showAddToShelf = false,
    onAddToShelf,
    author,
    description,
    selectionMode = false,
    selected = false,
    mobileMode = false,
    onToggleSelect,
    onOpen,
    onToggleFavorite,
    onRemoveRecent,
    onContextMenu,
    onOpenActionSheet,
  }: Props = $props();

  const badge = $derived(getFormatBadge(item.format, item.fileName));
  const progressPercent = $derived(
    Math.round(Math.min(1, Math.max(0, Number.isFinite(item.progress) ? item.progress : 0)) * 100),
  );
  const progressLabel = $derived(progressPercent > 0 ? `${progressPercent}%` : '未读');
  const displayAuthor = $derived((author ?? item.author ?? '').trim());
  const displayDescription = $derived((description ?? item.description ?? '').trim());

  const timestampLabel = $derived.by(() => {
    const raw = item.lastOpenedAt ?? item.modifiedAt ?? null;
    if (!raw || raw <= 0) return '';
    // Rust stores unix seconds; handle milliseconds gracefully if ever passed.
    const ms = raw > 1e12 ? raw : raw * 1000;
    const d = new Date(ms);
    if (Number.isNaN(d.getTime())) return '';

    const now = new Date();
    const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
    const startOfDay = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
    const diffDays = Math.round((startOfToday - startOfDay) / 86_400_000);
    const pad = (n: number) => String(n).padStart(2, '0');

    if (diffDays === 0) return `今天 ${pad(d.getHours())}:${pad(d.getMinutes())}`;
    if (diffDays === 1) return '昨天';
    if (d.getFullYear() === now.getFullYear()) return `${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  });

  const detailText = $derived.by(() => {
    if (item.subtitle === '使用指南') return '使用指南';
    const parts: string[] = [];
    if (item.subtitle) parts.push(item.subtitle);
    if (item.fileName && item.fileName !== item.title) {
      parts.push(item.fileName);
    }
    return parts.join(' · ') || item.fileName;
  });

  const isBookFormat = $derived(
    item.format === 'epub' || item.format === 'mobi' || item.format === 'cbz',
  );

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
  let longPressStart: { x: number; y: number } | null = null;
  let suppressNextClick = false;

  function clearLongPress() {
    if (longPressTimer !== null) {
      clearTimeout(longPressTimer);
      longPressTimer = null;
    }
    longPressStart = null;
  }

  $effect(() => () => {
    clearLongPress();
  });

  function handleTouchStart(event: TouchEvent) {
    if (!onOpenActionSheet || disabled || selectionMode || event.touches.length !== 1) return;
    if ((event.target as Element | null)?.closest('button')) return;
    const t = event.touches[0];
    longPressStart = { x: t.clientX, y: t.clientY };
    longPressTimer = setTimeout(() => {
      longPressTimer = null;
      longPressStart = null;
      suppressNextClick = true;
      onOpenActionSheet(item);
    }, 450);
  }

  function handleTouchMove(event: TouchEvent) {
    if (!longPressStart || event.touches.length !== 1) return;
    const t = event.touches[0];
    if (Math.hypot(t.clientX - longPressStart.x, t.clientY - longPressStart.y) > 10) {
      clearLongPress();
    }
  }

  function handleActionSheetClick(event: MouseEvent) {
    event.stopPropagation();
    if (!disabled && onOpenActionSheet) {
      onOpenActionSheet(item);
    }
  }

  function handleOpen() {
    if (suppressNextClick) {
      suppressNextClick = false;
      return;
    }
    if (disabled) return;
    if (selectionMode) {
      onToggleSelect?.();
      return;
    }
    onOpen(item);
  }

  function handleFavoriteClick(event: MouseEvent) {
    event.stopPropagation();
    if (!disabled) {
      onToggleFavorite?.(item);
    }
  }

  function handleRemoveRecentClick(event: MouseEvent) {
    event.stopPropagation();
    if (!disabled) {
      onRemoveRecent?.(item);
    }
  }

  function handleAddToShelfClick(event: MouseEvent) {
    event.stopPropagation();
    if (!disabled) {
      onAddToShelf?.();
    }
  }

  function handleContext(event: MouseEvent) {
    if (onContextMenu) {
      event.preventDefault();
      event.stopPropagation();
      onContextMenu(event, item);
    }
  }
</script>

{#snippet docGlyph()}
  {#if isBookFormat}
    <svg class="doc-svg" viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="M5 4.5A1.5 1.5 0 0 1 6.5 3H18v15H6.5A1.5 1.5 0 0 0 5 19.5V4.5z"
        fill="none"
        stroke="currentColor"
        stroke-width="1.5"
        stroke-linejoin="round"
      />
      <path
        d="M5 19.5A1.5 1.5 0 0 0 6.5 21H18v-3"
        fill="none"
        stroke="currentColor"
        stroke-width="1.5"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
      <line x1="9" y1="8" x2="14.5" y2="8" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
      <line x1="9" y1="11.5" x2="13" y2="11.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
    </svg>
  {:else if item.format === 'tabular' || item.format === 'xlsx'}
    <svg class="doc-svg" viewBox="0 0 24 24" aria-hidden="true">
      <rect x="4" y="4.5" width="16" height="15" rx="2" fill="none" stroke="currentColor" stroke-width="1.5" />
      <line x1="4" y1="9.5" x2="20" y2="9.5" stroke="currentColor" stroke-width="1.4" />
      <line x1="10" y1="9.5" x2="10" y2="19.5" stroke="currentColor" stroke-width="1.4" />
    </svg>
  {:else if item.format === 'pptx'}
    <svg class="doc-svg" viewBox="0 0 24 24" aria-hidden="true">
      <rect x="3.5" y="4.5" width="17" height="12" rx="2" fill="none" stroke="currentColor" stroke-width="1.5" />
      <line x1="8" y1="20" x2="16" y2="20" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
      <line x1="12" y1="16.5" x2="12" y2="20" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
      <line x1="7.5" y1="9" x2="13.5" y2="9" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
      <line x1="7.5" y1="12.5" x2="11.5" y2="12.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
    </svg>
  {:else}
    <svg class="doc-svg" viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="M6.5 3.5h7.8L18.5 7.7V19a1.5 1.5 0 0 1-1.5 1.5H6.5A1.5 1.5 0 0 1 5 19V5a1.5 1.5 0 0 1 1.5-1.5z"
        fill="none"
        stroke="currentColor"
        stroke-width="1.5"
        stroke-linejoin="round"
      />
      <path d="M14 3.5V8h4.5" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" />
      <line x1="8.5" y1="12" x2="15.5" y2="12" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
      <line x1="8.5" y1="15.5" x2="13.5" y2="15.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
    </svg>
  {/if}
{/snippet}

{#if viewMode === 'grid'}
  <div
    class="book-card-grid"
    class:is-disabled={disabled}
    class:is-selected={selectionMode && selected}
    class:is-selection-mode={selectionMode}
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
    oncontextmenu={handleContext}
  >
    <div class="cover-frame" class:has-real-cover={coverUrl !== null}>
      {#if selectionMode}
        <span
          class="selection-indicator"
          class:is-checked={selected}
          data-selection-indicator="true"
          aria-hidden="true"
        >
          {#if selected}
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path
                d="M5 12.5l4.5 4.5L19 7.5"
                fill="none"
                stroke="currentColor"
                stroke-width="2.4"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
          {/if}
        </span>
      {/if}

      {#if coverUrl}
        <img class="cover-img" src={coverUrl} alt={item.title} loading="lazy" decoding="async" />
        {#if progressPercent > 0}
          <div class="cover-progress-overlay" aria-hidden="true">
            <div class="cover-progress-overlay-fill" style={`width: ${progressPercent}%`}></div>
          </div>
        {/if}
      {:else}
        <div class="index-card" aria-hidden="true">
          <div class="index-top-band"></div>
          <div class="index-top">
            {#if badge}
              <span class="index-format-pill">{badge.label}</span>
            {/if}
            <span class="index-status-dot" class:is-started={progressPercent > 0}></span>
          </div>
          <div class="index-body">
            <span class="index-title">{item.title}</span>
            <span class="index-file">{item.fileName}</span>
          </div>
          <div class="index-bottom-track">
            <div class="index-bottom-fill" style={`width: ${progressPercent}%`}></div>
          </div>
        </div>
      {/if}

      {#if onRemoveRecent}
        <button
          type="button"
          class="cover-remove-btn"
          title="从最近阅读移出"
          aria-label={`从最近阅读移出 ${item.title}`}
          onclick={handleRemoveRecentClick}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M7 7l10 10M17 7L7 17" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" />
          </svg>
        </button>
      {/if}

      {#if showAddToShelf && !inShelf && onAddToShelf}
        <button
          type="button"
          class="cover-shelf-btn"
          title="加入书架"
          aria-label="加入书架"
          disabled={disabled}
          onclick={handleAddToShelfClick}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M12 5v14M5 12h14" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" />
          </svg>
        </button>
      {/if}

      {#if onToggleFavorite}
        <button
          type="button"
          class="cover-fav-btn"
          class:is-fav={item.isFavorite}
          title={item.isFavorite ? '取消收藏' : '加入收藏'}
          aria-label={item.isFavorite ? `取消收藏 ${item.title}` : `收藏 ${item.title}`}
          aria-pressed={item.isFavorite}
          onclick={handleFavoriteClick}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path
              d="M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.9L12 16.9 6.8 19.7l1-5.9-4.3-4.1 5.9-.9L12 3.5z"
              fill={item.isFavorite ? 'currentColor' : 'none'}
              stroke="currentColor"
              stroke-width="1.7"
              stroke-linejoin="round"
            />
          </svg>
        </button>
      {/if}

      {#if mobileMode && onOpenActionSheet && !selectionMode}
        <button
          type="button"
          class="cover-more-btn"
          title="更多操作"
          aria-label={`更多操作 ${item.title}`}
          onclick={handleActionSheetClick}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <circle cx="6" cy="12" r="1.8" fill="currentColor" />
            <circle cx="12" cy="12" r="1.8" fill="currentColor" />
            <circle cx="18" cy="12" r="1.8" fill="currentColor" />
          </svg>
        </button>
      {/if}
    </div>

    <div class="card-meta">
      <div class="card-title" title={item.title}>{item.title}</div>
      {#if displayAuthor}
        <div class="card-author" title={displayAuthor}>{displayAuthor}</div>
      {/if}
      <div class="card-sub">
        <span class="card-progress" class:is-started={progressPercent > 0}>{progressLabel}</span>
        {#if timestampLabel}
          <span class="card-time">{timestampLabel}</span>
        {:else if badge && coverUrl}
          <span class="card-badge-inline">{badge.label}</span>
        {/if}
      </div>
    </div>
  </div>
{:else}
  <div
    class="book-card-list"
    class:is-disabled={disabled}
    class:is-selected={selectionMode && selected}
    class:is-selection-mode={selectionMode}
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
    oncontextmenu={handleContext}
  >
    {#if selectionMode}
      <span
        class="selection-indicator list-selection-indicator"
        class:is-checked={selected}
        data-selection-indicator="true"
        aria-hidden="true"
      >
        {#if selected}
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path
              d="M5 12.5l4.5 4.5L19 7.5"
              fill="none"
              stroke="currentColor"
              stroke-width="2.4"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
        {/if}
      </span>
    {/if}

    {#if coverUrl}
      <div class="list-thumb-cover">
        <img src={coverUrl} alt={item.title} loading="lazy" decoding="async" />
      </div>
    {:else}
      <div class="list-thumb-icon" aria-hidden="true">
        {@render docGlyph()}
      </div>
    {/if}

    <div class="list-info">
      <div class="list-title-row">
        <span class="list-title" title={item.title}>{item.title}</span>
        {#if displayAuthor}
          <span class="list-author" title={displayAuthor}>{displayAuthor}</span>
        {/if}
        {#if badge}
          <span class="list-format-badge">{badge.label}</span>
        {/if}
      </div>
      <div
        class="list-subtitle"
        title={displayDescription ? `${item.path}\n${displayDescription}` : item.path}
      >
        {detailText}
      </div>
      {#if displayDescription}
        <div class="list-description" title={displayDescription}>{displayDescription}</div>
      {/if}
      {#if item.tags && item.tags.length > 0}
        <div class="list-tags">
          {#each item.tags.slice(0, 3) as tag (tag)}
            <span class="list-tag-pill">#{tag}</span>
          {/each}
          {#if item.tags.length > 3}
            <span class="list-tag-more">+{item.tags.length - 3}</span>
          {/if}
        </div>
      {/if}
    </div>

    <div class="list-trailing">
      {#if timestampLabel}
        <span class="list-time">{timestampLabel}</span>
      {/if}

      <div class="list-progress-group" title={`阅读进度 ${progressLabel}`}>
        {#if progressPercent > 0}
          <div class="progress-track" aria-hidden="true">
            <div class="progress-fill" style={`width: ${progressPercent}%`}></div>
          </div>
        {/if}
        <span class="list-progress" class:is-started={progressPercent > 0}>{progressLabel}</span>
      </div>

      {#if onRemoveRecent}
        <button
          type="button"
          class="list-remove-btn"
          title="从最近阅读移出"
          aria-label={`从最近阅读移出 ${item.title}`}
          onclick={handleRemoveRecentClick}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M7 7l10 10M17 7L7 17" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" />
          </svg>
        </button>
      {/if}

      {#if showAddToShelf && !inShelf && onAddToShelf}
        <button
          type="button"
          class="list-shelf-btn"
          title="加入书架"
          aria-label="加入书架"
          disabled={disabled}
          onclick={handleAddToShelfClick}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M12 5v14M5 12h14" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" />
          </svg>
        </button>
      {/if}

      {#if onToggleFavorite}
        <button
          type="button"
          class="list-fav-btn"
          class:is-fav={item.isFavorite}
          title={item.isFavorite ? '取消收藏' : '加入收藏'}
          aria-label={item.isFavorite ? `取消收藏 ${item.title}` : `收藏 ${item.title}`}
          aria-pressed={item.isFavorite}
          onclick={handleFavoriteClick}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path
              d="M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.9L12 16.9 6.8 19.7l1-5.9-4.3-4.1 5.9-.9L12 3.5z"
              fill={item.isFavorite ? 'currentColor' : 'none'}
              stroke="currentColor"
              stroke-width="1.7"
              stroke-linejoin="round"
            />
          </svg>
        </button>
      {/if}

      {#if mobileMode && onOpenActionSheet && !selectionMode}
        <button
          type="button"
          class="list-more-btn"
          title="更多操作"
          aria-label={`更多操作 ${item.title}`}
          onclick={handleActionSheetClick}
        >
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <circle cx="12" cy="6" r="1.8" fill="currentColor" />
            <circle cx="12" cy="12" r="1.8" fill="currentColor" />
            <circle cx="12" cy="18" r="1.8" fill="currentColor" />
          </svg>
        </button>
      {/if}
    </div>
  </div>
{/if}

<style>
  .doc-svg {
    width: 18px;
    height: 18px;
    display: block;
  }

  /* Grid mode — real cover or quiet paper index card (no giant monogram) */
  .book-card-grid {
    display: flex;
    flex-direction: column;
    gap: 8px;
    cursor: pointer;
    user-select: none;
    outline: none;
    border-radius: 10px;
    transition: transform 0.16s ease;
  }

  .book-card-grid.is-disabled,
  .book-card-list.is-disabled {
    opacity: 0.55;
    cursor: default;
  }

  .book-card-grid:hover:not(.is-disabled) .cover-frame {
    transform: translateY(-3px);
    box-shadow: var(--shadow-card-hover);
  }

  .book-card-grid.is-selected .cover-frame {
    box-shadow: 0 0 0 2px var(--text-accent), var(--shadow-card-hover);
  }

  .book-card-list.is-selected {
    box-shadow: 0 0 0 2px var(--text-accent);
  }

  .book-card-grid.is-selection-mode .cover-remove-btn,
  .book-card-grid.is-selection-mode .cover-fav-btn,
  .book-card-grid.is-selection-mode .cover-shelf-btn {
    opacity: 0;
    pointer-events: none;
  }

  .book-card-list.is-selection-mode .list-remove-btn,
  .book-card-list.is-selection-mode .list-fav-btn,
  .book-card-list.is-selection-mode .list-shelf-btn {
    display: none;
  }

  .selection-indicator {
    position: absolute;
    top: 8px;
    left: 8px;
    z-index: 3;
    width: 20px;
    height: 20px;
    border-radius: 6px;
    display: grid;
    place-items: center;
    box-sizing: border-box;
    border: 1.5px solid color-mix(in srgb, var(--text-secondary) 70%, transparent);
    background: color-mix(in srgb, var(--bg-paper) 88%, transparent);
    color: #fff;
    transition: background-color 0.14s ease, border-color 0.14s ease;
  }

  .selection-indicator.is-checked {
    border-color: var(--text-accent);
    background: var(--text-accent);
  }

  .selection-indicator svg {
    width: 13px;
    height: 13px;
    display: block;
  }

  .list-selection-indicator {
    position: static;
    flex: 0 0 20px;
  }

  .book-card-grid:focus-visible .cover-frame {
    box-shadow: 0 0 0 2px var(--text-accent);
  }

  .cover-frame {
    position: relative;
    aspect-ratio: 3 / 4.05;
    width: 100%;
    border-radius: 12px;
    overflow: hidden;
    background: var(--surface-paper-bg, var(--bg-paper));
    border: 1px solid var(--border-hairline);
    transition: transform 0.18s ease, box-shadow 0.18s ease, border-color 0.18s ease;
    box-shadow: var(--shadow-card);
  }

  .cover-frame::before {
    content: '';
    position: absolute;
    inset: 0 auto 0 0;
    width: 10px;
    background: linear-gradient(
      90deg,
      rgba(0, 0, 0, 0.13) 0%,
      rgba(255, 255, 255, 0.16) 45%,
      rgba(0, 0, 0, 0.03) 75%,
      transparent 100%
    );
    pointer-events: none;
    z-index: 1;
  }

  .cover-frame.has-real-cover {
    box-shadow: var(--shadow-card);
  }

  .cover-progress-overlay {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 3px;
    background: rgba(0, 0, 0, 0.22);
    z-index: 2;
    pointer-events: none;
  }

  .cover-progress-overlay-fill {
    height: 100%;
    background: var(--card-accent, var(--text-accent));
    transition: width 0.2s ease;
  }

  .cover-img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .index-card {
    position: relative;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    height: 100%;
    padding: 15px 13px 12px 15px;
    color: var(--text-primary);
  }

  .index-top-band {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    height: 3.5px;
    background: var(--card-accent, var(--text-accent));
    opacity: 0.9;
  }

  .index-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .index-format-pill {
    display: inline-flex;
    align-items: center;
    height: 18px;
    padding: 0 7px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--card-accent, var(--text-accent)) 13%, transparent);
    color: var(--card-accent, var(--text-secondary));
    font-size: calc(9.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    letter-spacing: 0.04em;
  }

  .index-status-dot {
    width: 6px;
    height: 6px;
    border-radius: 999px;
    background: var(--border-strong);
    flex-shrink: 0;
    transition: opacity 0.14s ease;
  }

  .book-card-grid:hover .index-status-dot,
  .book-card-grid:focus-within .index-status-dot,
  .book-card-grid:has(.cover-fav-btn.is-fav) .index-status-dot {
    opacity: 0;
  }

  .index-status-dot.is-started {
    background: var(--brand-dot, #c86a3b);
  }

  .index-body {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
    margin: auto 0;
    padding: 6px 0;
  }

  .index-title {
    font-family: var(--display-font-family, inherit);
    font-size: calc(13.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    line-height: 1.44;
    color: var(--text-primary);
    display: -webkit-box;
    -webkit-line-clamp: 4;
    line-clamp: 4;
    -webkit-box-orient: vertical;
    overflow: hidden;
    word-break: break-word;
  }

  .index-file {
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .index-bottom-track {
    width: 100%;
    height: 3px;
    border-radius: 999px;
    background: var(--bg-elevated);
    overflow: hidden;
    flex-shrink: 0;
  }

  .index-bottom-fill {
    height: 100%;
    border-radius: 999px;
    background: var(--card-accent, var(--text-accent));
    transition: width 0.2s ease;
  }

  .cover-remove-btn {
    position: absolute;
    top: 8px;
    left: 8px;
    z-index: 2;
    width: 26px;
    height: 26px;
    border: none;
    border-radius: 999px;
    display: grid;
    place-items: center;
    padding: 0;
    cursor: pointer;
    color: var(--text-muted);
    background: color-mix(in srgb, var(--bg-paper) 84%, transparent);
    backdrop-filter: blur(8px);
    opacity: 0;
    transition: opacity 0.14s ease, transform 0.14s ease, color 0.14s ease;
  }

  .book-card-grid:hover .cover-remove-btn,
  .cover-remove-btn:focus-visible {
    opacity: 1;
  }

  .cover-remove-btn:hover {
    transform: scale(1.08);
    color: var(--text-primary);
  }

  .cover-remove-btn svg {
    width: 13px;
    height: 13px;
  }

  .cover-fav-btn {
    position: absolute;
    top: 8px;
    right: 8px;
    z-index: 2;
    width: 26px;
    height: 26px;
    border: none;
    border-radius: 999px;
    display: grid;
    place-items: center;
    padding: 0;
    cursor: pointer;
    color: var(--text-muted);
    background: color-mix(in srgb, var(--bg-paper) 84%, transparent);
    backdrop-filter: blur(8px);
    opacity: 0;
    transition: opacity 0.14s ease, transform 0.14s ease, color 0.14s ease;
  }

  .cover-fav-btn.is-fav {
    opacity: 1;
    color: #d99a26;
  }

  .book-card-grid:hover .cover-fav-btn,
  .cover-fav-btn:focus-visible {
    opacity: 1;
  }

  .cover-fav-btn:hover {
    transform: scale(1.08);
    color: #d99a26;
  }

  .cover-fav-btn svg {
    width: 14px;
    height: 14px;
  }

  .cover-shelf-btn {
    position: absolute;
    bottom: 8px;
    right: 8px;
    z-index: 2;
    width: 26px;
    height: 26px;
    border: none;
    border-radius: 999px;
    display: grid;
    place-items: center;
    padding: 0;
    cursor: pointer;
    color: var(--text-secondary);
    background: color-mix(in srgb, var(--bg-paper) 88%, transparent);
    backdrop-filter: blur(8px);
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.08);
    transition: opacity 0.14s ease, transform 0.14s ease, color 0.14s ease;
  }

  .cover-shelf-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .cover-shelf-btn:not(:disabled):hover {
    transform: scale(1.08);
    color: var(--text-accent);
  }

  .cover-shelf-btn svg {
    width: 14px;
    height: 14px;
  }

  .card-meta {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 0 2px;
    min-width: 0;
  }

  .card-title {
    font-size: calc(12.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-primary);
    line-height: 1.35;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    word-break: break-word;
  }

  .card-sub {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .card-progress.is-started {
    color: var(--text-secondary);
  }

  .card-author {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    line-height: 1.3;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .card-time,
  .card-badge-inline {
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    white-space: nowrap;
  }

  /* Detailed List mode */
  .book-card-list {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 10px 14px;
    border-radius: 12px;
    background: transparent;
    border: 1px solid transparent;
    cursor: pointer;
    outline: none;
    transition: background-color 0.14s ease, border-color 0.14s ease, box-shadow 0.14s ease;
  }

  .book-card-list:hover:not(.is-disabled) {
    background: var(--bg-paper);
    border-color: var(--border-hairline);
    box-shadow: var(--shadow-sm);
  }

  .book-card-list:focus-visible {
    background: var(--bg-paper);
    box-shadow: 0 0 0 1.5px var(--text-accent);
  }

  .list-thumb-cover {
    flex: 0 0 36px;
    width: 36px;
    height: 48px;
    border-radius: 6px;
    overflow: hidden;
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.14);
  }

  .list-thumb-cover img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .list-thumb-icon {
    flex: 0 0 36px;
    width: 36px;
    height: 44px;
    border-radius: 8px;
    background: color-mix(in srgb, var(--card-accent, var(--text-accent)) 12%, transparent);
    color: var(--card-accent, var(--text-secondary));
    display: grid;
    place-items: center;
    border: 1px solid color-mix(in srgb, var(--card-accent, var(--text-accent)) 18%, transparent);
  }

  .list-info {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .list-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .list-title {
    font-size: calc(13.5px * var(--ui-font-scale, 1));
    font-weight: 550;
    color: var(--text-primary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .list-format-badge {
    flex: 0 0 auto;
    font-size: calc(9.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    padding: 1px 7px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--card-accent, var(--text-accent)) 12%, transparent);
    color: var(--card-accent, var(--text-secondary));
    letter-spacing: 0.03em;
  }

  .list-author {
    flex: 0 1 auto;
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .list-subtitle {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .list-description {
    font-size: calc(11px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    opacity: 0.85;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .list-tags {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-top: 2px;
    overflow: hidden;
  }

  .list-tag-pill {
    font-size: calc(10px * var(--ui-font-scale, 1));
    line-height: 1;
    padding: 2px 6px;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-secondary);
    white-space: nowrap;
  }

  .list-tag-more {
    font-size: calc(10px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    white-space: nowrap;
  }

  .list-trailing {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    gap: 16px;
  }

  .list-time {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    min-width: 72px;
    text-align: right;
    white-space: nowrap;
  }

  .list-progress-group {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-width: 82px;
    justify-content: flex-end;
  }

  .progress-track {
    width: 40px;
    height: 3px;
    border-radius: 999px;
    background: var(--bg-pill-hover);
    overflow: hidden;
    flex-shrink: 0;
  }

  .progress-fill {
    height: 100%;
    border-radius: 999px;
    background: var(--text-accent);
    transition: width 0.2s ease;
  }

  .list-progress {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    min-width: 30px;
    text-align: right;
  }

  .list-progress.is-started {
    color: var(--text-secondary);
    font-weight: 500;
  }

  .list-remove-btn {
    width: 26px;
    height: 26px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    display: grid;
    place-items: center;
    padding: 0;
    cursor: pointer;
    opacity: 0;
    transition: opacity 0.14s ease, color 0.14s ease, background-color 0.14s ease;
  }

  .book-card-list:hover .list-remove-btn,
  .list-remove-btn:focus-visible {
    opacity: 1;
  }

  .list-remove-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .list-remove-btn svg {
    width: 13px;
    height: 13px;
  }

  .list-fav-btn {
    width: 26px;
    height: 26px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    display: grid;
    place-items: center;
    padding: 0;
    cursor: pointer;
    opacity: 0.4;
    transition: opacity 0.14s ease, color 0.14s ease, background-color 0.14s ease;
  }

  .book-card-list:hover .list-fav-btn,
  .list-fav-btn.is-fav {
    opacity: 1;
  }

  .list-fav-btn.is-fav {
    color: #d99a26;
  }

  .list-fav-btn:hover {
    background: var(--bg-hover);
    color: #d99a26;
  }

  .list-fav-btn svg {
    width: 14px;
    height: 14px;
  }

  .list-shelf-btn {
    width: 26px;
    height: 26px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    display: grid;
    place-items: center;
    padding: 0;
    cursor: pointer;
    opacity: 0.4;
    transition: opacity 0.14s ease, color 0.14s ease, background-color 0.14s ease;
  }

  .book-card-list:hover .list-shelf-btn,
  .list-shelf-btn:focus-visible {
    opacity: 1;
  }

  .list-shelf-btn:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .list-shelf-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-accent);
  }

  .list-shelf-btn svg {
    width: 14px;
    height: 14px;
  }

  .cover-more-btn {
    position: absolute;
    left: 6px;
    bottom: 6px;
    width: 28px;
    height: 28px;
    padding: 0;
    border: none;
    border-radius: 999px;
    background: rgba(20, 20, 18, 0.56);
    color: #fff;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    backdrop-filter: blur(4px);
    z-index: 4;
  }

  .cover-more-btn svg,
  .list-more-btn svg {
    width: 15px;
    height: 15px;
  }

  .list-more-btn {
    width: 30px;
    height: 30px;
    padding: 0;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--text-muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  @media (max-width: 680px) {
    .list-time,
    .progress-track {
      display: none;
    }

    .list-trailing {
      gap: 8px;
    }

    .list-progress-group {
      min-width: 36px;
    }
  }
</style>
