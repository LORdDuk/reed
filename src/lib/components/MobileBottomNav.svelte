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
    onclick={() => onSelectTab('shelf')}
  >
    <svg viewBox="0 0 20 20" aria-hidden="true">
      <path d="M3.5 3.5h4.2v13H3.5zM7.7 3.5h3.8v13H7.7zM11.5 5l4.1-1 1.6 11.4-4.1 1z" />
    </svg>
    <span>{shelfCount > 0 ? `书架(${shelfCount})` : '书架'}</span>
  </button>

  <button
    type="button"
    class="home-nav-btn"
    class:active={activeTab === 'recent'}
    aria-current={activeTab === 'recent' ? 'page' : undefined}
    onclick={() => onSelectTab('recent')}
  >
    <svg viewBox="0 0 20 20" aria-hidden="true">
      <circle cx="10" cy="10" r="6.8" />
      <path d="M10 6.2v4.1l2.8 1.6" />
    </svg>
    <span>{recentCount > 0 ? `最近(${recentCount})` : '最近'}</span>
  </button>

  <button
    type="button"
    class="home-nav-btn"
    class:active={activeTab === 'knowledge'}
    aria-current={activeTab === 'knowledge' ? 'page' : undefined}
    onclick={() => onSelectTab('knowledge')}
  >
    <svg viewBox="0 0 20 20" aria-hidden="true">
      <path d="M4.2 4.5h11.6M4.2 8.8h8.2M4.2 13.1h5.8" />
      <circle cx="13.8" cy="13.2" r="2.6" />
      <path d="M15.7 15.1l1.8 1.8" />
    </svg>
    <span>知识</span>
  </button>

  <button
    type="button"
    class="home-nav-btn"
    class:active={activeTab === 'settings'}
    aria-current={activeTab === 'settings' ? 'page' : undefined}
    onclick={() => onSelectTab('settings')}
  >
    <svg viewBox="0 0 20 20" aria-hidden="true">
      <circle cx="10" cy="10" r="2.6" />
      <path
        d="M10 3.2v1.6M10 15.2v1.6M3.2 10h1.6M15.2 10h1.6M5.2 5.2l1.1 1.1M13.7 13.7l1.1 1.1M14.8 5.2l-1.1 1.1M6.3 13.7l-1.1 1.1"
      />
    </svg>
    <span>设置</span>
  </button>
</nav>

<style>
  .mobile-home-nav {
    position: fixed;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 80;
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    min-height: 56px;
    padding: 4px 6px calc(env(safe-area-inset-bottom, 0px) + 6px);
    background: color-mix(in srgb, var(--bg-paper) 94%, transparent);
    backdrop-filter: blur(14px);
    border-top: 1px solid var(--border-subtle);
  }

  .home-nav-btn {
    border: none;
    background: transparent;
    color: var(--text-secondary);
    min-height: 48px;
    padding: 4px 2px;
    border-radius: 10px;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 3px;
    font-size: calc(11px * var(--ui-font-scale, 1));
    font-weight: 500;
    -webkit-tap-highlight-color: transparent;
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
    background: color-mix(in srgb, var(--text-accent) 9%, transparent);
  }
</style>
