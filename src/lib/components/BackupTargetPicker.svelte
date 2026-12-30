<script lang="ts">
  import type { BackupPreviewRow } from '../types';
  import { bookName } from '../reader/backupActions';

  let { row, paths, used, onChoose }: {
    row: BackupPreviewRow;
    paths: string[];
    used: Set<number>;
    onChoose: (index: number) => void;
  } = $props();

  const perPage = 20;
  let query = $state('');
  let page = $state(0);
  const suggestions = $derived(new Set(row.candidates));
  const matches = $derived.by(() => {
    const filter = query.trim().toLowerCase();
    const indices: number[] = [];
    const suggested: number[] = [];
    paths.forEach((path, index) => {
      if (!filter || path.toLowerCase().includes(filter)) {
        (suggestions.has(index) ? suggested : indices).push(index);
      }
    });
    return suggested.concat(indices);
  });
</script>

<p>为 <strong>{bookName(row.sourcePath)}</strong> 指定原书。请核对完整路径，选择后还需要确认恢复。</p>
<p>{row.sourcePath}</p>
{#if row.sample}<blockquote>「{row.sample}」</blockquote>{/if}
<div class="search">
  <input type="search" aria-label="搜索书架" placeholder="搜索书名或路径" value={query}
    oninput={(e) => { query = e.currentTarget.value; page = 0; }} />
  <span>{matches.length} 本</span>
</div>
{#if !matches.length}<p>没有找到对应书籍，请检查关键词或先把原书添加到书架。</p>{/if}
{#each matches.slice(page * perPage, (page + 1) * perPage) as index (index)}
  {@const taken = used.has(index) && index !== row.target}
  <button type="button" class="target" disabled={taken} onclick={() => onChoose(index)}>
    <strong>{bookName(paths[index])}</strong>
    {#if taken}<b>已分配</b>
    {:else if index === row.target}<b>当前目标</b>
    {:else if suggestions.has(index)}<b>候选</b>{/if}
    <span>{paths[index]}</span>
  </button>
{/each}
{#if matches.length > perPage}
  <nav aria-label="目标书籍翻页">
    <button type="button" disabled={!page} onclick={() => page--}>上一页</button>
    <span>{page + 1} / {Math.ceil(matches.length / perPage)}</span>
    <button type="button" disabled={(page + 1) * perPage >= matches.length} onclick={() => page++}>下一页</button>
  </nav>
{/if}

<style>
  p, blockquote { margin: 0 0 8px; overflow-wrap: anywhere; }
  .search, nav { display: flex; align-items: center; gap: 12px; margin: 16px 0 8px; }
  .search { position: sticky; top: 0; padding: 8px 0; background: var(--bg-paper); }
  input::placeholder { color: var(--text-secondary); opacity: 1; }
  input { min-width: 0; flex: 1; padding: 0 12px; border-radius: 10px; }
  nav { justify-content: center; }
  button, input {
    min-height: 44px;
    font: inherit;
    color: var(--text-primary);
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
  }
  button { cursor: pointer; padding: 10px; border-radius: 8px; }
  button:disabled { cursor: default; color: var(--text-secondary); }
  button:enabled:hover { background: var(--bg-hover); }
  .target { width: 100%; text-align: left; overflow-wrap: anywhere; margin-bottom: 8px; }
  span { display: block; font-size: 0.94em; color: var(--text-secondary); }
  b { margin-left: 6px; color: var(--text-accent); font-size: 0.92em; }
</style>
