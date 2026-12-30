<script lang="ts">
  import type { SkipReason, WorkspaceSearchResponse } from '../types';

  let { result, retryOnly, onSearch }: {
    result: WorkspaceSearchResponse;
    retryOnly: boolean;
    onSearch: (paths?: string[]) => void;
  } = $props();

  const labels: Record<SkipReason, string> = {
    unreadable: '读取或解析失败', pdf: 'PDF 无可提取正文或解析失败',
    tooLarge: '文件过大', unsupported: '不支持正文检索',
    byteLimit: '本次读取量已达上限', fileLimit: '从此文件起达到扫描上限',
  };
  const entries = $derived(result.skippedEntries ?? []);
  const retry = $derived(entries.filter((e) => e.reason !== 'unsupported').map((e) => e.path));
  const epubs = $derived(result.partialEpubs ?? []);
  const partial = $derived(result.partialRoots ?? []);
  const offline = $derived(result.offlineRoots ?? []);
</script>

{#if retryOnly}
  <div class="scope">仅检索重试文档 <button type="button" onclick={() => onSearch()}>重新检索全部</button></div>
{/if}
{#if entries.length || partial.length || offline.length || epubs.length}
  <details>
    <summary>跳过文件明细 · 本次检索范围不完整</summary>
    {#if (result.skippedCount ?? 0) > entries.length}
      <p>记录到 {result.skippedCount} 个跳过文件，仅列出前 {entries.length} 个。重试仅处理列表中的可重试文档。</p>
    {/if}
    {#if retry.length}
      <button type="button" onclick={() => onSearch(retry)}>重试失败文档</button>
    {/if}
    <ul>
      {#each entries as entry}
        <li><strong>{labels[entry.reason]}</strong> {entry.path}</li>
      {/each}
      {#each epubs as [path, complete, total]}
        <li><strong>EPUB 完整提取 {complete} / {total} 章</strong> {path}（最多前 200 章、2 MiB 正文）</li>
      {/each}
      {#each partial as path}
        <li><strong>目录扫描不全</strong> {path}</li>
      {/each}
      {#each offline as path}
        <li><strong>离线</strong> {path}</li>
      {/each}
    </ul>
  </details>
{/if}

<style>
  details, .scope { padding: 0 12px; font-size: 0.92em; color: var(--text-secondary); }
  summary, button { cursor: pointer; min-height: 44px; line-height: 1.5; padding: 11px 0; }
  button { background: none; border: 0; color: var(--text-accent); font: inherit; padding: 10px; }
  ul { padding: 0; margin: 0; list-style: none; max-height: 32vh; overflow: auto; }
  li { padding: 6px 0; overflow-wrap: anywhere; }
  strong { color: var(--text-primary); margin-right: 6px; }
</style>
