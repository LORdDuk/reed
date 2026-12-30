<script lang="ts">
  import { untrack } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';
  import { watchedShelfRoots } from '../api';
  import { normalizePathKey } from '../pathKey';
  import type { WorkspaceSnapshot, ShelfTarget } from '../types';

  let { workspaces, unavailable, disabled, mobile = false, onRetry }: {
    mobile?: boolean;
    workspaces: WorkspaceSnapshot[];
    unavailable: ShelfTarget[];
    disabled: boolean;
    onRetry: (path: string) => Promise<void>;
  } = $props();

  let open = $state(false);
  let watched = $state.raw<Set<string> | null>(null);
  let failed = $state(false);
  const folders = $derived(workspaces.filter((ws) => ws.kind === 'folder'));
  const offline = $derived(unavailable.filter((target) => target.kind === 'folder'));
  const count = $derived(folders.length + offline.length);
  const lastScan = new SvelteMap<string, number>();

  $effect(() => {
    const current = new Set(offline.map((t) => normalizePathKey(t.path)));
    for (const ws of folders) {
      const key = normalizePathKey(ws.rootPath);
      current.add(key);
      if (ws.scannedAt) lastScan.set(key, ws.scannedAt);
    }
    untrack(() => {
      for (const path of lastScan.keys()) if (!current.has(path)) lastScan.delete(path);
    });
    if (!open || !folders.length || mobile) return;
    let stale = false;
    watched = null;
    failed = false;
    void watchedShelfRoots().then((paths) => {
      if (!stale) watched = new Set(paths.map(normalizePathKey));
    }).catch(() => {
      if (!stale) failed = true;
    });
    return () => { stale = true; };
  });

  function refreshed(time?: number) {
    return time ? new Date(time).toLocaleString('zh-CN', { hour12: false }) : '暂无记录';
  }
</script>

{#if count}
  <details bind:open>
    <summary>书架目录状态 · {count} 个目录{offline.length ? ` · ${offline.length} 个离线` : ''}</summary>
    {#if open}
      <div class="folders">
        {#if !mobile}
          <p>桌面端最多实时监听 20 个根路径，当前打开的文档优先。未监听的目录可手动刷新。</p>
        {/if}
        {#each offline as target (normalizePathKey(target.path))}
          <div class="folder">
            <div><strong>离线</strong> {target.path}<small>最后刷新 · {refreshed(lastScan.get(normalizePathKey(target.path)))}</small></div>
            <button type="button" {disabled} onclick={() => onRetry(target.path)}>重试此目录</button>
          </div>
        {/each}
        {#each folders as ws (normalizePathKey(ws.rootPath))}
          {@const key = normalizePathKey(ws.rootPath)}
          {@const live = watched?.has(key)}
          <div class="folder">
            <div>
              <strong>{mobile ? '仅手动刷新' : failed ? '监听状态读取失败' : !watched ? '正在确认监听状态…' : live ? '已实时监听' : '仅手动刷新'}</strong>
              {#if ws.truncated}<strong> · 扫描不全</strong>{/if}
              {ws.rootPath}
              <small>最后刷新 · {refreshed(ws.scannedAt ?? lastScan.get(key))}</small>
            </div>
            <button type="button" {disabled} onclick={() => onRetry(ws.rootPath)}>{ws.truncated ? '重试此目录' : '刷新此目录'}</button>
          </div>
        {/each}
      </div>
    {/if}
  </details>
{/if}

<style>
  details {
    flex: none;
    font-size: 0.88em;
    color: var(--text-primary);
    background: var(--bg-paper);
    border-bottom: 1px solid var(--border-hairline);
  }
  summary { padding: 12px 18px; cursor: pointer; line-height: 20px; }
  .folders { max-height: 32vh; overflow: auto; padding: 0 18px 8px; }
  p, small { color: var(--text-muted); margin: 0 0 6px; }
  small { display: block; margin: 4px 0 0; }
  .folder { display: flex; gap: 10px; justify-content: space-between; align-items: center; padding: 6px 0; border-top: 1px solid var(--border-hairline); }
  .folder > div { min-width: 0; overflow-wrap: anywhere; }
  button { flex: none; min-height: 44px; padding: 0 6px; color: var(--text-accent); cursor: pointer; background: transparent; border: 0; font: inherit; }
  button:disabled { opacity: .5; cursor: default; }
</style>
