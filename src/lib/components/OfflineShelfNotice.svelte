<script lang="ts">
  import type { ShelfTarget } from '../types';

  let { targets, disabled, onRefresh, onRemove }: {
    targets: ShelfTarget[];
    disabled: boolean;
    onRefresh: () => Promise<void>;
    onRemove: (path: string) => Promise<void>;
  } = $props();

  let removing = $state(false);

  async function remove(path: string) {
    if (disabled || removing) return;
    removing = true;
    try {
      await onRemove(path);
    } finally {
      removing = false;
    }
  }
</script>

<section class="offline-notice" aria-label="暂时不可用的书架项目">
  <details>
    <summary>{targets.length} 项暂时不可用</summary>
    <div class="offline-items">
      <p>书架记录已保留。请接入存储设备或将文件放回原位置，再重新连接。移出书架会保留原文件。</p>
      {#each targets as target (target.path)}
        <div class="offline-row">
          <span><strong>{target.kind === 'folder' ? '文件夹' : '文件'}</strong> {target.path}</span>
          <button type="button" disabled={disabled || removing} onclick={() => remove(target.path)}>
            移出书架
          </button>
        </div>
      {/each}
    </div>
  </details>
  <button class="retry" type="button" disabled={disabled || removing} onclick={onRefresh}>重新连接</button>
</section>

<style>
  .offline-notice {
    flex: none;
    position: relative;
    color: var(--text-primary);
    background: color-mix(in srgb, var(--text-accent) 6%, var(--bg-paper));
    border-bottom: 1px solid var(--border-hairline);
    padding: 0 18px;
    font-size: 13px;
  }
  summary {
    cursor: pointer;
    line-height: 44px;
    margin-right: 90px;
  }
  .offline-items {
    max-height: 30dvh;
    overflow-y: auto;
    overscroll-behavior: contain;
  }
  p {
    color: var(--text-muted);
    margin: 0 0 8px;
    line-height: 1.6;
  }
  .offline-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    border-top: 1px solid var(--border-hairline);
    overflow-wrap: anywhere;
    line-height: 1.5;
  }
  button {
    flex: none;
    cursor: pointer;
    color: var(--text-accent);
    padding: 0 6px;
    min-height: 44px;
    background: transparent;
    border: 0;
    font: inherit;
  }
  button:hover { text-decoration: underline; }
  button:disabled { opacity: 0.55; cursor: wait; }
  .retry { position: absolute; top: 0; right: 12px; }
</style>
