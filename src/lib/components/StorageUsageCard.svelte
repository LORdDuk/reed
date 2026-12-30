<script lang="ts">
  import { clearSerialCache, getStorageUsage } from '../api';
  import type { StorageUsage } from '../types';

  let { backupBusy = false }: { backupBusy?: boolean } = $props();

  const quotas = [
    ['folders', '书架文件夹', '从书架移出不再使用的文件夹。'],
    ['files', '独立文件', '移出单本文件，或改为导入所在文件夹。'],
    ['bookmarks', '有书签的书', '删除某本书的全部书签后可腾出名额。'],
    ['bookTags', '有标签的书', '清除不再需要的整本书的标签。'],
    ['bookMetadata', '自定义书目', '将不再需要的自定义书目恢复为默认信息。'],
    ['stateBytes', '状态文件', '先导出备份，再清理不需要的书签、标签和自定义书目。'],
  ] as const;
  let usage = $state.raw<StorageUsage | null>(null);
  let error = $state('');
  let refresh = $state(0);
  let pending = $state(false);
  let clearing = $state(false);
  let confirmClear = $state(false);
  let cacheMessage = $state('');

  async function clearChapters() {
    if (clearing || pending || backupBusy || !usage?.serialCache?.reclaimable || usage.serialCache.busy) return;
    clearing = true;
    confirmClear = false;
    try {
      const bytes = await clearSerialCache();
      cacheMessage = '已释放 ' + amount('stateBytes', bytes) + '。';
    } catch (err) {
      cacheMessage = String(err);
    } finally {
      clearing = false;
      refresh++;
    }
  }

  $effect(() => {
    confirmClear = false;
    if (backupBusy) return;
    void refresh;
    let active = true;
    pending = true;
    error = '';
    void Promise.resolve().then(getStorageUsage).then((data) => {
      if (active) usage = data;
    }).catch((err) => {
      if (active) error = String(err);
    }).finally(() => {
      if (active) pending = false;
    });
    return () => { active = false; };
  });

  function amount(key: string, value: number) {
    if (key !== 'stateBytes') return value.toLocaleString('zh-CN');
    if (value > 0 && value < 1024) return value + ' B';
    if (value > 0 && value < 1048576) return Math.floor(value / 1024) + ' KiB';
    // Avoid rounding a nearly full file up to its limit.
    return Math.floor(value / 1048576 * 100) / 100 + ' MiB';
  }
</script>

<section class="usage" aria-label="本地容量" aria-busy={pending || clearing}>
  <header>
    <strong>本地容量</strong>
    <button type="button" disabled={pending || backupBusy || clearing} onclick={() => refresh++}>
      {pending ? '读取中…' : error ? '重新读取' : '刷新用量'}
    </button>
  </header>
  {#if error}
    <p role="alert">暂时无法读取容量。{error}</p>
  {:else if usage}
    <div class="meters">
      {#each quotas as [key, label, hint]}
        {@const { used, limit } = usage[key]}
        {@const full = used >= limit}
        {@const value = amount(key, used) + ' / ' + amount(key, limit)}
        <div class:full>
          <div class="line">
            <span>{label}</span><span class="amount">{value}</span>
          </div>
          <div class="meter" role="meter" aria-label={label} aria-valuemin="0"
            aria-valuenow={Math.min(used, limit)} aria-valuemax={limit} aria-valuetext={value}>
            <span style:width={Math.min(100, used / limit * 100) + '%'}></span>
          </div>
          {#if full}
            <p><b>{used > limit ? '已超额' : '已满'}</b> · {hint}</p>
          {/if}
        </div>
      {/each}
    </div>
    {#if usage.serialCache}
      {@const cache = usage.serialCache}
      {@const label = amount('stateBytes', cache.used) + ' / ' + amount('stateBytes', cache.limit)}
      <div class="cache">
        <div class="line">
          <span>连载缓存</span><span class="amount">{label}</span>
        </div>
        <div class="meter" role="meter" aria-label="连载缓存" aria-valuemin="0"
          aria-valuenow={Math.min(cache.used, cache.limit)} aria-valuemax={cache.limit} aria-valuetext={label}>
          <span style:width={Math.min(100, cache.used / cache.limit * 100) + '%'}></span>
        </div>
        {#if cache.busy}
          <p>正在下载连载，请完成或取消后刷新用量。</p>
        {:else if confirmClear}
          <p>将清除可重新下载的章节和旧副本。已入库书籍、进度、批注及待恢复的更新均保留。下次续抓可能需要重新下载。</p>
          <button type="button" onclick={() => (confirmClear = false)}>取消</button>
          <button type="button" disabled={pending || backupBusy || clearing} onclick={clearChapters}>确认清理</button>
        {:else}
          <div class="line">
            <span>可清理 {amount('stateBytes', cache.reclaimable)}</span>
            <button type="button" disabled={!cache.reclaimable || backupBusy || pending || clearing}
              onclick={() => { cacheMessage = ''; confirmClear = true; }}>{clearing ? '清理中…' : '清理连载缓存'}</button>
          </div>
          <small>达到上限时自动清理较早的缓存。待恢复的更新会保留。</small>
        {/if}
        {#if cacheMessage}<p role="status">{cacheMessage}</p>{/if}
      </div>
    {:else if usage.serialCache === null}
      <p role="alert">无法读取连载缓存用量，请检查存储权限后刷新。</p>
    {/if}
    {#if usage.readOnlyReason}
      <p role="alert">当前为只读模式。{usage.readOnlyReason}</p>
    {/if}
    <p>离线项目仍占书架名额。书签、标签和自定义书目按书计数。导出备份会保留本地记录。</p>
  {/if}
</section>

<style>
  .usage {
    container-type: inline-size;
    background: var(--bg-paper);
    color: var(--text-primary);
    border: 1px solid var(--border-hairline);
    border-radius: 14px;
    padding: 4px 14px 14px;
    font-size: calc(13px * var(--ui-font-scale, 1));
    line-height: 1.5;
    overflow-wrap: anywhere;
  }
  header, .line { display: flex; justify-content: space-between; align-items: baseline; gap: 6px; flex-wrap: wrap; }
  header { margin-bottom: 6px; }
  button {
    min-height: 44px;
    min-width: 44px;
    border: 0;
    background: transparent;
    color: var(--text-accent);
    font: inherit;
    cursor: pointer;
  }
  button:hover { text-decoration: underline; }
  .meters { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px 24px; }
  .amount { font-variant-numeric: tabular-nums; color: var(--text-secondary); }
  .cache { margin-top: 18px; }
  .cache small, button:disabled { color: var(--text-secondary); }
  .cache button:disabled { opacity: .65; cursor: default; }
  .meter { margin-top: 6px; background: var(--bg-pill); height: 6px; border-radius: 6px; overflow: hidden; }
  .meter span { display: block; height: 100%; background: var(--text-accent); border-radius: inherit; }
  .full .meter span { background: var(--text-primary); }
  p { margin: 12px 0 0; color: var(--text-secondary); font-size: 0.95em; }
  .full p, [role="alert"] { margin-top: 6px; color: var(--text-primary); }
  @container (max-width: 420px) {
    .meters { grid-template-columns: minmax(0, 1fr); gap: 12px; }
  }
</style>
