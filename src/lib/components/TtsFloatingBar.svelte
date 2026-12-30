<script lang="ts">
  import type { TtsSleep, TtsState, TtsVoiceOption } from '../tts';

  interface Props {
    state: TtsState;
    voices: TtsVoiceOption[];
    mobileMode?: boolean;
    docked?: boolean;
    onPauseResume: () => void;
    onStep: (delta: 1 | -1) => void;
    onChangeRate: (rate: number) => void;
    onChangeVoice: (voiceURI: string) => void;
    onChangeSleep?: (minutes: TtsSleep) => void;
    onStop: () => void;
  }

  let {
    state: tts,
    voices,
    mobileMode = false,
    docked = false,
    onPauseResume,
    onStep,
    onChangeRate,
    onChangeVoice,
    onChangeSleep,
    onStop,
  }: Props = $props();

  const rates = [0.8, 1.0, 1.25, 1.5, 1.75];
</script>

{#if tts.speaking || tts.paused}
  <div class="tts-bar" class:docked class:mobile-tts={mobileMode} role="toolbar" aria-label="离线听书控制栏">
    <span class="tts-dot" class:is-paused={tts.paused} aria-hidden="true"></span>
    <span class="tts-progress" title={tts.backgroundTitle}>
      {#if tts.backgroundTitle}
        <span class="tts-book">{tts.backgroundTitle}</span>
      {/if}
      第 {tts.currentIndex + 1} / {Math.max(1, tts.totalBlocks)} 段
    </span>

    <span class="tts-sep" aria-hidden="true"></span>

    <button
      type="button"
      class="tts-btn"
      aria-label="上一段"
      title="上一段"
      disabled={tts.currentIndex <= 0}
      onclick={() => onStep(-1)}
    >
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M10.5 3.5L5.5 8l5 4.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>

    <button
      type="button"
      class="tts-btn primary"
      aria-label={tts.paused ? '继续朗读' : '暂停朗读'}
      title={tts.paused ? '继续朗读' : '暂停朗读'}
      onclick={onPauseResume}
    >
      {#if tts.paused}
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path d="M5.5 3.8L12 8l-6.5 4.2z" fill="currentColor" />
        </svg>
      {:else}
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <rect x="4.5" y="3.5" width="2.4" height="9" rx="0.8" fill="currentColor" />
          <rect x="9.1" y="3.5" width="2.4" height="9" rx="0.8" fill="currentColor" />
        </svg>
      {/if}
    </button>

    <button
      type="button"
      class="tts-btn"
      aria-label="下一段"
      title="下一段"
      disabled={tts.currentIndex >= tts.totalBlocks - 1}
      onclick={() => onStep(1)}
    >
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M5.5 3.5L10.5 8l-5 4.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>

    <div class="tts-options">
      <select
        class="tts-select"
        aria-label="朗读语速"
        value={String(tts.rate)}
        onchange={(e) => onChangeRate(Number((e.currentTarget as HTMLSelectElement).value))}
      >
        {#each rates as r}
          <option value={String(r)}>{r}x</option>
        {/each}
      </select>

      {#if onChangeSleep}
        <select
          class="tts-select"
          aria-label="定时关闭听书"
          value={String(tts.sleep ?? 0)}
          onchange={(e) => onChangeSleep?.(Number(e.currentTarget.value) as TtsSleep)}
        >
          <option value="0">不定时</option>
          <option value="15">15 分钟</option>
          <option value="30">30 分钟</option>
          <option value="60">60 分钟</option>
          <option value="-1">本章完</option>
        </select>
      {/if}

      {#if voices.length > 1}
        <select
          class="tts-select voice-select"
          aria-label="朗读音色"
          value={tts.voiceURI}
          onchange={(e) => onChangeVoice((e.currentTarget as HTMLSelectElement).value)}
        >
          {#if onChangeSleep}<option value="">自动音色</option>{/if}
          {#each voices as v (v.voiceURI)}
            <option value={v.voiceURI}>{v.name}</option>
          {/each}
        </select>
      {/if}
    </div>

    <button
      type="button"
      class="tts-btn stop"
      aria-label="停止朗读"
      title="停止朗读"
      onclick={onStop}
    >
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
      </svg>
    </button>
  </div>
{/if}

<style>
  .tts-bar {
    position: fixed;
    left: 50%;
    bottom: 18px;
    transform: translateX(-50%);
    z-index: 115;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 36px;
    padding: 0 8px 0 12px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--bg-paper) 92%, transparent);
    backdrop-filter: blur(12px);
    box-shadow: var(--shadow-popover, 0 10px 30px rgba(0, 0, 0, 0.18));
    color: var(--text-primary);
    max-width: calc(100vw - 24px);
  }

  .tts-dot {
    width: 7px;
    height: 7px;
    border-radius: 999px;
    background: var(--text-accent);
    flex-shrink: 0;
  }

  .tts-dot.is-paused {
    background: var(--text-muted);
  }

  .tts-progress {
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .tts-sep {
    width: 1px;
    height: 14px;
    background: color-mix(in srgb, var(--text-muted) 26%, transparent);
    margin: 0 2px;
  }

  .tts-btn {
    width: 26px;
    height: 26px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    display: grid;
    place-items: center;
    padding: 0;
    cursor: pointer;
  }

  .tts-btn:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .tts-btn.primary {
    background: var(--bg-pill);
    color: var(--text-primary);
  }

  .tts-btn:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .tts-btn svg {
    width: 14px;
    height: 14px;
  }

  .tts-options {
    display: contents;
  }

  .tts-select {
    height: 24px;
    border: none;
    border-radius: 999px;
    background: var(--bg-pill);
    color: var(--text-primary);
    font-size: calc(11px * var(--ui-font-scale, 1));
    padding: 0 6px;
    outline: none;
    cursor: pointer;
  }

  .voice-select {
    max-width: 132px;
  }

  .tts-bar.mobile-tts {
    bottom: calc(env(safe-area-inset-bottom, 0px) + 108px);
    height: auto;
    min-height: 44px;
    padding: 6px 10px;
    gap: 6px;
    width: min(400px, calc(100vw - 16px));
    box-sizing: border-box;
    border-radius: 22px;
    flex-wrap: wrap;
    justify-content: center;
    border: 1px solid var(--border-subtle);
  }

  .tts-bar.mobile-tts .tts-btn {
    width: 44px;
    height: 44px;
    flex-shrink: 0;
  }

  /* Reserve the first row for the title, progress and four playback buttons. */
  .mobile-tts .tts-options {
    display: flex;
    order: 1;
    flex: 1 1 100%;
    min-width: 0;
    gap: inherit;
  }

  .mobile-tts .tts-select {
    height: 44px;
    min-width: 0;
    flex: 1 1 72px;
  }

  .mobile-tts .voice-select {
    flex-basis: 96px;
  }

  .mobile-tts .tts-progress {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    text-align: center;
  }

  .tts-book {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--text-primary);
  }

  .mobile-tts .tts-sep {
    display: none;
  }

  /* Inside the reader, let pagination measure the space above playback controls. */
  .tts-bar.docked {
    position: static;
    transform: none;
    flex: none;
    align-self: center;
    z-index: auto;
    margin-block: 4px 6px;
    max-width: calc(100% - 16px);
    box-shadow: none;
    background: var(--bg-panel);
    border: 1px solid var(--border-subtle);
  }

  @media (min-width: 580px) {
    .mobile-tts.docked {
      width: min(704px, calc(100% - 16px));
      padding-block: 2px;
      flex-wrap: nowrap;
    }

    .mobile-tts.docked .tts-options {
      flex: 1.8 1 0;
    }
  }

  @media print {
    .tts-bar {
      display: none !important;
    }
  }
</style>
