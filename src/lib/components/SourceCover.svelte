<script lang="ts">
  import { fetchSourceCover } from '../sourcesApi';
  let { id, href, title, folder }: { id: string; href: string | null; title: string; folder: boolean } = $props();
  let element: HTMLSpanElement;
  let data = $state('');
  $effect(() => {
    const url = href;
    const source = id;
    data = '';
    if (!url || !globalThis.IntersectionObserver) return;
    const controller = new AbortController();
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry?.isIntersecting || controller.signal.aborted) return;
      observer.disconnect();
      void fetchSourceCover(source, url, controller.signal).then(image => {
        if (!controller.signal.aborted) data = image;
      }).catch(() => {});
    });
    observer.observe(element);
    return () => { observer.disconnect(); controller.abort(); };
  });
</script>
<span bind:this={element} class:folder aria-hidden="true">
  {#if data}<img src={data} alt="" />
  {:else if folder}
    <svg viewBox="0 0 24 24"><path d="M3 7V5h7l2 3h9v11H3zM3 11h18" /></svg>
  {:else}{Array.from(title)[0] || '书'}{/if}
</span>
<style>
  span { display:grid; place-items:center; flex:none; width:42px; height:58px; overflow:hidden; border-radius:3px 6px 6px 3px; background:var(--bg-active); color:var(--text-accent); box-shadow:inset 3px 0 var(--border-hairline); font:600 19px serif; }
  img { width:100%; height:100%; object-fit:contain; min-height:0; }
  .folder { height:42px; border-radius:10px; box-shadow:none; background:var(--bg-pill); }
  svg { width:22px; fill:none; stroke:currentColor; stroke-linejoin:round; stroke-width:1.6; }
</style>
