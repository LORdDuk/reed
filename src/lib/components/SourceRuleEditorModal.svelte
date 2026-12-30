<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { copyTextToClipboard } from '../clipboard';
  import { previewLegado, saveSource, testSourceRule, type ImportPreview, type Rule, type SourceConfig } from '../sourcesApi';

  let { initial, onDone, onCancel, busy = $bindable() }: {
    initial: SourceConfig | null; onDone: (source: SourceConfig | null) => void; onCancel: () => void; busy: boolean;
  } = $props();
  const start = untrack(() => initial);
  const example = { name: '', baseUrl: '', rule: {
    version: 1, searchUrl: '/search?q={{key}}&page={{page}}', books: '.book', title: 'a@text',
    url: 'a@href', author: '.author', cover: 'img@src', chapters: '.chapter',
    chapterTitle: 'a@text', chapterUrl: 'a@href', content: 'article@html'
  }};
  let mode = $state<'rule' | 'legado'>('rule');
  let input = $state(JSON.stringify(start ? { name: start.name, baseUrl: start.baseUrl, rule: start.rule } : example, null, 2));
  let sample = $state('');
  let stage = $state('books');
  type PreviewRow = ImportPreview & { key: string; selected: boolean; saved: boolean };
  let rows = $state<PreviewRow[]>([]);
  let useScript = $state(false);
  let result = $state('');
  let error = $state('');
  let reading = $state(false);
  let stopping = $state(false);
  let alive = true;
  let revision = 0;
  let preview: AbortController | undefined;
  const ruleId = start?.id ?? crypto.randomUUID();
  const supported = $derived(rows.filter(r => r.status === 'supported').length);
  const scripts = $derived(rows.filter(r => r.status === 'needs_js').length);
  const completed = $derived(rows.filter(row => row.saved).length);
  function allowed(row: PreviewRow) {
    return row.config && !row.saved && (row.status === 'supported' || (row.status === 'needs_js' && useScript));
  }
  const available = $derived(rows.filter(row => row.selected && allowed(row)));

  function config(): SourceConfig {
    const raw = JSON.parse(input.replace(/^\uFEFF/, '')) as { name?: string; baseUrl?: string; rule?: Rule };
    if (!raw?.rule || !raw.name?.trim() || !raw.baseUrl) throw new Error('请填写 name、baseUrl 和 rule');
    return { id: ruleId, kind: start?.kind ?? 'rule', allowLan: false, name: raw.name.trim(), baseUrl: raw.baseUrl, rule: raw.rule };
  }

  function changed() {
    revision++;
    reading = false;
    preview?.abort();
    rows = [];
    useScript = false;
    result = error = '';
  }

  function setMode(next: typeof mode) {
    if (mode === next || busy) return;
    changed();
    mode = next;
    input = mode === 'rule' ? JSON.stringify(example, null, 2) : '';
  }

  function setInput(value: string) {
    if (value === input) return;
    changed();
    input = value;
  }

  $effect(() => {
    const value = input, data = sample, part = stage, legacy = mode === 'legado';
    const controller = preview = new AbortController();
    const timer = setTimeout(async () => {
      if (controller.signal.aborted) return;
      try {
        if (legacy) {
          if (!value.trim()) return;
          const list = await previewLegado(value, controller.signal);
          if (!controller.signal.aborted) {
            rows = list.map(row => ({ ...row, key: crypto.randomUUID(), selected: true, saved: false }));
          }
        } else if (data.trim()) {
          const c = config();
          const lines = await testSourceRule(c.rule!, c.baseUrl, data, part, controller.signal);
          if (!controller.signal.aborted) result = lines.join('\n') || '没有匹配项';
        }
      } catch (e) {
        if (!controller.signal.aborted) error = e instanceof SyntaxError ? '请检查 JSON 格式' : String(e);
      }
    }, 320);
    return () => { clearTimeout(timer); controller.abort(); };
  });

  onDestroy(() => {
    alive = false;
    revision++;
    preview?.abort();
  });

  async function file(event: Event) {
    const picker = event.currentTarget as HTMLInputElement;
    const selected = picker.files?.[0];
    picker.value = '';
    if (!selected || busy) return;
    const run = ++revision;
    reading = false;
    if (selected.size > 2097152) { error = '文件超过 2 MiB'; return; }
    error = '';
    reading = true;
    try {
      const contents = await selected.text();
      if (run === revision) setInput(contents);
    } catch {
      if (run === revision) error = '无法读取文件';
    } finally {
      if (run === revision) reading = false;
    }
  }

  export function cancelBatch() {
    if (busy && mode === 'legado') stopping = true;
  }

  async function submit() {
    if (!alive || reading || busy || (mode === 'legado' && !available.length)) return;
    const run = ++revision;
    preview?.abort();
    busy = true;
    stopping = false;
    error = '';
    try {
      if (mode === 'rule') {
        const c = config();
        await saveSource(c);
        if (run === revision) onDone(c);
      } else {
        // Keep the same ID on retry, including a lost response after a commit.
        // Save one at a time so stopping or unmounting prevents subsequent writes.
        const batch = available;
        for (const row of batch) {
          if (stopping || run !== revision) break;
          await saveSource({ ...row.config!, id: row.key });
          if (run !== revision) return;
          row.saved = true;
        }
        if (run !== revision) return;
        if (stopping) error = '已停止导入，已保存的书源会保留。';
        else onDone(null);
      }
    } catch (e) {
      if (run === revision) error = e instanceof SyntaxError ? '请检查 JSON 格式' : String(e);
    } finally {
      if (run === revision) busy = stopping = false;
    }
  }

  async function copy() {
    if (busy || reading) return;
    const run = ++revision;
    preview?.abort();
    result = error = '';
    let json: string;
    try {
      const c = config();
      json = JSON.stringify({ name: c.name, baseUrl: c.baseUrl, rule: c.rule }, null, 2);
    } catch (e) {
      error = e instanceof SyntaxError ? '请检查 JSON 格式' : '请检查 name、baseUrl 和 rule 配置';
      return;
    }
    const copied = await copyTextToClipboard(json);
    if (run !== revision) return;
    if (copied) result = '已复制规则 JSON';
    else error = '无法写入剪贴板，请检查复制权限或手动选择文本复制';
  }
</script>
<section>
  {#if !start}
    <div class="bar">
      <button disabled={busy} class:active={mode==='rule'} onclick={() => setMode('rule')}>ReedRule v1</button>
      <button disabled={busy} class:active={mode==='legado'} onclick={() => setMode('legado')}>Legado v3</button>
    </div>
  {/if}
  <p>选择本地 JSON 或粘贴规则。仅访问公网，不支持交互式登录或验证码。</p>
  <input disabled={busy} type="file" accept=".json,application/json" aria-label="导入规则文件" onchange={file} />
  <textarea disabled={busy} oninput={event => setInput(event.currentTarget.value)} aria-label="书源规则 JSON" rows="10" spellcheck="false" value={input}></textarea>
  {#if mode === 'legado'}
    <p>可直接导入 {supported} · 需要脚本 {scripts} · 不支持 {rows.length - supported - scripts}</p>
    {#if rows.some(r => r.status==='needs_js' && r.config)}
      <label><input type="checkbox" disabled={busy} bind:checked={useScript} />另行启用受限的正文脚本，仅用于可信规则</label>
    {/if}
    {#if completed}<p role="status">已导入 {completed} 个书源</p>{/if}
    {#each rows as row (row.key)}
      <label>
        {#if allowed(row)}<input type="checkbox" disabled={busy} bind:checked={row.selected} aria-label={'导入' + row.name} />{/if}
        {row.name} · {row.saved ? '已导入' : row.reason}
      </label>
    {/each}
  {:else}
    <div class="bar"><strong>离线测试</strong>
      <select disabled={busy} onchange={changed} aria-label="测试阶段" bind:value={stage}><option value="books">搜索</option><option value="chapters">目录</option><option value="content">正文</option></select>
      <button disabled={busy || reading} onclick={copy}>复制导出 JSON</button>
    </div>
    <textarea disabled={busy} oninput={changed} aria-label="测试样本" rows="4" bind:value={sample} placeholder="粘贴 HTML 或 JSON，自动预览提取结果"></textarea>
    {#if result}<pre>{result}</pre>{/if}
  {/if}
  {#if error}<p role="alert">{error}</p>{/if}
  <div class="bar">
    {#if busy && mode === 'legado'}
      <button disabled={stopping} onclick={cancelBatch}>{stopping ? '正在停止…' : '停止导入'}</button>
    {:else}
      <button disabled={busy} onclick={onCancel}>取消</button>
    {/if}
    <button class="active" disabled={busy || reading || (mode === 'legado' && !available.length)} onclick={submit}>
      {mode === 'legado' ? '导入所选 ' + available.length + ' 个书源' : '保存规则'}</button>
  </div>
</section>
<style>
  section { display:grid; gap:12px; min-width:0; font-size:14px; }
  .bar { display:flex; gap:8px; align-items:center; flex-wrap:wrap; }
  button,select,textarea { padding:9px 12px; border-radius:9px; background:var(--bg-pill); color:inherit; border:1px solid var(--border-subtle); font:inherit; min-height:40px; }
  button { cursor:pointer; }
  .active { background:var(--text-accent); color:var(--bg-panel); }
  textarea,input,pre { width:100%; min-width:0; max-width:100%; }
  textarea { resize:vertical; font:13px/1.6 monospace; }
  p,pre { margin:0; color:var(--text-secondary); overflow-wrap:anywhere; white-space:pre-wrap; }
  [role=alert] { color:var(--brand-dot); }
  input[type=checkbox] { width:auto; }
</style>
