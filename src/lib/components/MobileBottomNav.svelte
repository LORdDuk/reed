<script lang="ts">
  export type MobileHomeTab = 'shelf' | 'recent' | 'knowledge' | 'settings';

  interface Props {
    activeTab: MobileHomeTab;
    shelfCount?: number;
    recentCount?: number;
    onSelectTab: (tab: MobileHomeTab) => void;
  }

  let { activeTab, shelfCount = 0, recentCount = 0, onSelectTab }: Props = $props();
</script>

<nav class="mobile-home-nav" aria-label="移动端主导航">
  <button
    type="button"
    class="home-nav-btn"
    class:active={activeTab === 'shelf'}
    aria-current={activeTab === 'shelf' ? 'page' : undefined}
    aria-label={shelfCount > 0 ? `书架（${shelfCount}）` : '书架'}
    onclick={() => onSelectTab('shelf')}
  >
    <span class="nav-icon-wrap">
      <svg viewBox="0 0 20 20" aria-hidden="true">
        <path d="M3.5 3.5h4.2v13H3.5zM7.7 3.5h3.8v13H7.7zM11.5 5l4.1-1 1.6 11.4-4.1 1z" />
      </svg>
      {#if shelfCount > 0}
        <span class="nav-badge" aria-hidden="true">{shelfCount > 99 ? '99+' : shelfCount}</span>
      {/if}
    </span>
    <span>书架</span>
  </button>

  <button
    type="button"
    class="home-nav-btn"
    class:active={activeTab === 'recent'}
    aria-current={activeTab === 'recent' ? 'page' : undefined}
    aria-label={recentCount > 0 ? `最近（${recentCount}）` : '最近'}
    onclick={() => onSelectTab('recent')}
  >
    <span class="nav-icon-wrap">
      <svg viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="6.8" />
        <path d="M10 6.2v4.1l2.8 1.6" />
      </svg>
      {#if recentCount > 0}
        <span class="nav-badge" aria-hidden="true">{recentCount > 99 ? '99+' : recentCount}</span>
      {/if}
    </span>
    <span>最近</span>
  </button>

  <button
    type="button"
    class="home-nav-btn"
    class:active={activeTab === 'knowledge'}
    aria-current={activeTab === 'knowledge' ? 'page' : undefined}
    onclick={() => onSelectTab('knowledge')}
  >
    <span class="nav-icon-wrap">
      <svg viewBox="0 0 20 20" aria-hidden="true">
        <path d="M4.2 4.5h11.6M4.2 8.8h8.2M4.2 13.1h5.8" />
        <circle cx="13.8" cy="13.2" r="2.6" />
        <path d="M15.7 15.1l1.8 1.8" />
      </svg>
    </span>
    <span>知识</span>
  </button>

  <button
    type="button"
    class="home-nav-btn"
    class:active={activeTab === 'settings'}
    aria-current={activeTab === 'settings' ? 'page' : undefined}
    onclick={() => onSelectTab('settings')}
  >
    <span class="nav-icon-wrap">
      <svg viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="2.6" />
        <path
          d="M10 3.2v1.6M10 15.2v1.6M3.2 10h1.6M15.2 10h1.6M5.2 5.2l1.1 1.1M13.7 13.7l1.1 1.1M14.8 5.2l-1.1 1.1M6.3 13.7l-1.1 1.1"
        />
      </svg>
    </span>
    <span>设置</span>
  </button>
</nav>

<style>
  .mobile-home-nav {
    position: fixed;
    left: max(14px, env(safe-area-inset-left, 0px));
    right: max(14px, env(safe-area-inset-right, 0px));
    bottom: calc(env(safe-area-inset-bottom, 0px) + 10px);
    z-index: 80;
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    min-height: 60px;
    padding: 6px;
    border-radius: 999px;
    background: var(--surface-glass, color-mix(in srgb, var(--bg-paper) 88%, transparent));
    backdrop-filter: blur(18px);
    -webkit-backdrop-filter: blur(18px);
    border: 1px solid var(--border-hairline);
    box-shadow: var(--shadow-floating);
  }

  .home-nav-btn {
    border: none;
    background: transparent;
    color: var(--text-muted);
    min-height: 48px;
    padding: 4px 2px;
    border-radius: 999px;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    font-weight: 500;
    -webkit-tap-highlight-color: transparent;
    transition: background-color 0.16s ease, color 0.16s ease;
  }

  .nav-icon-wrap {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 20px;
  }

  .nav-badge {
    position: absolute;
    top: -5px;
    right: -13px;
    min-width: 16px;
    height: 16px;
    padding: 0 4px;
    border-radius: 999px;
    background: var(--brand-dot, #c86a3b);
    color: #ffffff;
    font-size: 10px;
    font-weight: 700;
    line-height: 16px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }

  .home-nav-btn svg {
    width: 19px;
    height: 19px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.65;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .home-nav-btn.active {
    color: var(--text-accent);
    background: var(--bg-active);
    font-weight: 600;
  }
</style>
