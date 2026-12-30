<script lang="ts">
  import type { ReflowResult } from '../reader/pdfReflow';

  let { page, total, read, exit, step, toggleChrome }: {
    page: number; total: number; read: (n: number) => Promise<ReflowResult>;
    exit: (reason?: string) => void; step: (delta: -1 | 1) => void; toggleChrome?: () => void;
  } = $props();
  let paragraphs = $state.raw<string[]>([]);

  $effect(() => {
    let cancelled = false;
    paragraphs = [];
    void read(page).then(result => {
      if (cancelled) return;
      if ('reason' in result) exit(result.reason);
      else paragraphs = result.paragraphs;
    }).catch(() => { if (!cancelled) exit('本页文字提取失败，已保留原版'); });
    return () => { cancelled = true; };
  });
</script>

<section aria-label="PDF 文字重排">
  <nav aria-label="重排翻页">
    <button disabled={page <= 1} onclick={() => step(-1)}>上一页</button>
    <button onclick={toggleChrome} aria-label="显示或隐藏阅读工具">{page} / {total}</button>
    <button disabled={page >= total} onclick={() => step(1)}>下一页</button>
    <button onclick={() => exit()}>返回原版</button>
  </nav>
  {#if paragraphs.length}
    <article class="pdf-reflow" data-page={page}>
      {#each paragraphs as text}<p>{text}</p>{/each}
    </article>
  {:else}
    <p role="status">正在提取本页文字…</p>
  {/if}
</section>

<style>
  section {
    position: absolute; inset: 0; z-index: 2; background: var(--bg-paper);
    display: flex; flex-direction: column; color: var(--text-primary);
  }
  nav { display: flex; justify-content: space-around; border-bottom: 1px solid var(--border-subtle); }
  button { color: inherit; background: transparent; border: 0; font-size: 13px; min-height: 44px; }
  button:disabled { opacity: .45; }
  article {
    overflow-y: auto; padding: 18px 6% 36px; overscroll-behavior: contain;
    user-select: text; -webkit-user-select: text; overflow-wrap: anywhere;
    font: var(--reader-font-size) / var(--reader-line-height) var(--reader-font-family);
  }
  p { margin: 0 auto var(--reader-paragraph-spacing); max-width: var(--reader-max-width); }
  [role="status"] { margin: 24px auto; }
</style>
