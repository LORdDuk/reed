<script lang="ts">
  import { onMount } from 'svelte';
  import SourceRuleEditorModal from './SourceRuleEditorModal.svelte';
  import { browseSource, listSerialBooks, searchSources, type SearchGroup, type SerialBook, listSources, type BrowserProps, type BrowseTarget, type DownloadProgress, type SearchEndpoint, type SourceConfig, type SourcePage } from '../sourcesApi';
  import SourceEditor from './SourceEditor.svelte';
  import SourceCover from './SourceCover.svelte';

  let { mobile = false, onClose, onDownload }: BrowserProps & { mobile?: boolean } = $props();
  let dialog: HTMLDialogElement;
  let body: HTMLDivElement;
  let sources = $state<SourceConfig[]>([]);
  let current = $state<SourceConfig | null>(null);
  let rules = $state(false);
  let selected = $state<string[]>([]);
  let switching = $state<SerialBook | null>(null);
  let serials = $state<SerialBook[]>([]);
  let replace = $state('');
  let refresh = $state(false);
  let groups = $state<SearchGroup[]>([]);
  let groupTerm = $state('');
  let aggregate = $state('');
  let editing = $state(false);
  let saving = $state(false);
  let page = $state.raw<SourcePage | null>(null);
  let target = $state.raw<BrowseTarget>({});
  let search = $state.raw<SearchEndpoint | null>(null);
  let history = $state.raw<{ target: BrowseTarget; search: SearchEndpoint | null; scroll: number; count: number }[]>([]);
  let query = $state('');
  let count = $state(24);
  let error = $state('');
  let message = $state('');
  let pending = $state<'loading' | 'downloading' | null>(null);
  let progress = $state<DownloadProgress>({ received: 0, total: null });
  let downloading = $state('');
  let task: AbortController | null = null;
  let alive = true;
  const remote = $derived(!!search || !!current?.rule && !page?.serial);
  const batch = $derived(!!page?.serial || current?.kind === "rss");
  const visible = $derived((page?.items ?? []).filter(item => remote ||
    (item.title + ' ' + item.author).toLocaleLowerCase().includes(query.trim().toLocaleLowerCase())));
  const heading = $derived(rules ? '规则书源' : editing ? current ? '编辑书库' : '添加书库' : current?.name ?? '远程书库');
  const busy = $derived(Boolean(pending) || saving);

  let ruleEditor = $state<SourceRuleEditorModal>();

  function clearReplacement() {
    switching = null;
    replace = '';
  }

  function reset() {
    error = message = query = '';
    rules = editing = false;
    groups = [];
    selected = [];
    clearReplacement();
    refresh = false;
    history = [];
    count = 24;
    target = {};
    page = search = null;
    if (body) body.scrollTop = 0;
  }

  function begin(kind: 'loading' | 'downloading') {
    error = message = '';
    pending = kind;
    return task = new AbortController();
  }

  function owns(controller: AbortController) {
    return alive && task === controller;
  }

  function finish(controller: AbortController) {
    if (owns(controller)) task = pending = null;
  }

  function cancel() {
    clearReplacement();
    task?.abort();
    // Book imports can already have committed when cancellation arrives.
    // Wait for their actual result, but detach read-only requests immediately.
    if (pending === 'loading') {
      task = pending = null;
      message = '已取消加载';
    }
  }

  async function list() {
    if (!alive || pending) return;
    reset();
    current = null;
    const controller = begin('loading');
    try {
      const [listing, books] = await Promise.all([listSources(), listSerialBooks().catch(() => [])]);
      if (!owns(controller)) return;
      sources = listing.sources;
      serials = books;
      message = listing.warning ?? '';
    } catch (err) {
      if (owns(controller)) error = String(err);
    } finally { finish(controller); }
  }

  function edit(source: SourceConfig | null) {
    if (!alive || busy) return;
    reset();
    current = source;
    editing = true;
  }

  async function aggregateSearch() {
    const term = aggregate.trim();
    if (!term || busy || !alive) return;
    const controller = begin('loading');
    groups = [];
    groupTerm = term;
    try {
      const found = await searchSources(sources, term, controller.signal);
      if (owns(controller)) groups = found;
    } catch (err) {
      if (owns(controller)) error = String(err);
    } finally { finish(controller); }
  }

  // Only following a search result in the explicit switch flow carries a
  // replacement. Opening a library directly, editing it or returning never does.
  function open(source: SourceConfig | null, term = '', replacement: SerialBook | null = null) {
    if (!alive || pending) return;
    if (!source) return void list();
    reset();
    switching = replacement;
    current = source;
    void navigate({}, 'refresh', term);
  }

  async function navigate(to: BrowseTarget, action: 'push' | 'back' | 'refresh' = 'push', term = '') {
    if (!alive || !current || pending) return;
    const controller = begin('loading');
    const previous = history.at(-1);
    const source = current;
    try {
      let next = await browseSource(source.id, to, controller.signal);
      if (!owns(controller)) return;
      if (term && (next.search || source.rule)) {
        to = { query: term, search: next.search ?? undefined };
        next = await browseSource(source.id, to, controller.signal);
        if (!owns(controller)) return;
      }
      if (next.serial) {
        const books = await listSerialBooks();
        if (!owns(controller)) return;
        serials = books;
        if (!books.some(book => book.key === switching?.key)) clearReplacement();
      }
      selected = [];
      replace = next.serial ? switching?.key ?? '' : '';
      refresh = false;
      if (action === 'push') history = [...history.slice(-39), { target, search, scroll: body.scrollTop, count }];
      if (action === 'back') history = history.slice(0, -1);
      target = to;
      page = next;
      count = action === 'back' ? previous?.count ?? 24 : 24;
      search = page.search ?? (action === 'back' ? previous?.search ?? null : search);
      query = to.query ?? '';
      body.scrollTop = 0;
      if (action === 'back' && previous) requestAnimationFrame(() => {
        if (alive && target === to && page === next) body.scrollTop = previous.scroll;
      });
    } catch (err) {
      if (owns(controller)) error = String(err);
    } finally { finish(controller); }
  }

  function collect(all = false) {
    const tickets = page?.items.flatMap(row => row.downloads.map(d => d.ticket)).filter(t => all || selected.includes(t)) ?? [];
    if (tickets.length) void download(tickets[0], page?.title || '选集', tickets.slice(1), !all);
  }

  async function download(ticket: string, title: string, more: string[] = [], partial = true) {
    if (!alive || !current || busy) return;
    const controller = begin('downloading');
    downloading = title;
    progress = { received: 0, total: null };
    try {
      const added = await onDownload({
        id: current.id, ticket, more, partial, serial: !!page?.serial, refresh,
        replace: page?.serial && !partial && replace ? replace : undefined, signal: controller.signal,
        progress: value => { if (owns(controller) && !controller.signal.aborted) progress = value; },
      });
      if (!owns(controller)) return;
      message = added ? '已加入本地书架，可离线阅读' : page?.serial ? '已更新书架中的连载' : '这本书已在书架中';
      clearReplacement();
      selected = [];
    } catch (err) {
      if (!owns(controller)) return;
      if (controller.signal.aborted) message = '已取消下载';
      else error = String(err);
    } finally { finish(controller); }
  }

  function close() {
    if (!alive) return;
    if (saving) return ruleEditor?.cancelBatch();
    if (task) return cancel();
    clearReplacement();
    onClose();
  }

  export function back() {
    if (!alive || busy) return close();
    if (editing || rules) return void list();
    const previous = history.at(-1);
    if (previous) return void navigate(previous.target, 'back');
    if (current) return void list();
    close();
  }

  function size(n: number) {
    return n < 1048576 ? Math.ceil(n / 1024) + ' KiB' : (n / 1048576).toFixed(1) + ' MiB';
  }

  onMount(() => {
    dialog.showModal();
    void list();
    return () => { alive = false; task?.abort(); task = null; };
  });
</script>

<dialog bind:this={dialog} class:mobile aria-modal="true" aria-labelledby="sources-heading" data-modal-layer="sources"
  oncancel={event => { event.preventDefault(); back(); }}>
  <header>
    {#if current || editing || rules}
      <button class="round" aria-label="返回上一级" disabled={busy} onclick={back}>
        <svg viewBox="0 0 24 24"><path d="m14 5-7 7 7 7" /></svg>
      </button>
    {/if}
    <h2 id="sources-heading">{heading}</h2>
    {#if !editing && !rules && !current}
      <button disabled={busy} class="primary" onclick={() => edit(null)}>＋ 添加书库</button>
    {:else if current && !editing && !rules}
      <button disabled={busy} onclick={() => edit(current)}>编辑</button>
    {/if}
    <button class="round" disabled={busy} aria-label="关闭远程书库" onclick={close}>
      <svg viewBox="0 0 24 24"><path d="m6 6 12 12M6 18 18 6" /></svg>
    </button>
  </header>

  {#if switching}
    <section class="notice">
      <div>正在为《{switching.title}》选择新书源</div>
      <button disabled={busy} onclick={clearReplacement}>取消换源</button>
    </section>
  {/if}
  {#if !current && !editing && !rules}
    <form role="search" onsubmit={e => { e.preventDefault(); void aggregateSearch(); }}>
      <label><input aria-label="聚合搜书" type="search" placeholder="搜索多个书库" bind:value={aggregate} oninput={() => { clearReplacement(); groups = []; }} maxlength="160" disabled={busy} /></label>
      <button type="submit" disabled={busy || !aggregate.trim() || !sources.some(s => s.kind === 'opds' || s.rule)}>搜书</button>
      <button type="button" disabled={busy} onclick={() => { reset(); rules = true; }}>规则导入</button>
    </form>
  {:else if current && !editing && !rules}
    <form role="search" onsubmit={e => { e.preventDefault(); if (remote && query.trim() && !busy) void navigate({ search: search ?? undefined, query: query.trim() }); }}>
      <label>
        <svg viewBox="0 0 24 24"><circle cx="10" cy="10" r="6.5" /><path d="m15 15 6 6" /></svg>
        <input type="search" maxlength="160" placeholder={remote ? '在书库中搜索' : '筛选本页书名或作者'} aria-label={remote ? '在书库中搜索' : '筛选本页书名或作者'} disabled={busy || !page} bind:value={query} oninput={() => (count = 24)} />
      </label>
      {#if remote}<button class="primary" type="submit" disabled={busy || !query.trim()}>搜索</button>{/if}
      <button type="button" aria-label="刷新目录" disabled={busy} class="round" onclick={() => navigate(target, 'refresh')}>
        <svg viewBox="0 0 24 24"><path d="M20 11a8 8 0 1 0-1.8 6M20 4v7h-7" /></svg>
      </button>
    </form>
  {/if}

  {#if pending}
    <section class="notice" role="status">
      <div>
        {#if pending === 'loading'}正在连接书库…
        {:else}
          <strong>正在下载《{downloading}》</strong>
          <progress max={progress.total || 1} value={progress.total ? progress.received : undefined}></progress>
          {#if page?.serial}已处理 {progress.received} / {progress.total ?? '…'} 章{:else if current?.kind === 'rss'}正在生成 EPUB{:else}{size(progress.received)}{progress.total ? ' / ' + size(progress.total) : ''}{/if}
        {/if}
      </div>
      <button onclick={cancel}>取消</button>
    </section>
  {:else if error}
    <section class="notice" role="alert"><div>{error}</div>
      {#if !current}<button onclick={list}>重试</button>{/if}
    </section>
  {:else if message}
    <section class="notice" role="status">{message}</section>
  {/if}

  <div class="body" bind:this={body}>
    {#if rules}
      <SourceRuleEditorModal bind:this={ruleEditor} initial={current} bind:busy={saving} onDone={open} onCancel={list} />
    {:else if editing}
      {#if current?.rule}
        <button disabled={saving} onclick={() => (rules = true)}>编辑与测试规则</button>
      {/if}
      <SourceEditor source={current} bind:busy={saving} onDone={open} onCancel={list} />
    {:else if !current}
      {#if !sources.length && !busy && !error}
        <div class="empty">
          <svg viewBox="0 0 56 52" aria-hidden="true"><path d="M6 10q12-4 22 3 10-7 22-3v30q-12-4-22 3-10-7-22-3zM28 13v30M13 19l8 1m-8 7 8 1m14-8 8-1m-8 9 8-1"/></svg>
          <h3>连接你的第一座书库</h3>
          <p>添加 OPDS、WebDAV 或 RSS 书源。<br />已加入书架的书可以离线阅读。</p>
          <button class="primary" onclick={() => edit(null)}>连接书库</button>
        </div>
      {:else if sources.length}
        {#if groups.length}
          <h3>聚合结果 · {groups.length} 个书源</h3>
          {#each groups as group}
            <div class="row">
              <button class="link" disabled={busy || !group.titles.length} onclick={() => open(group.source, groupTerm, switching)}>
                <span><strong>{group.source.name}</strong><small>{group.error || group.titles.join(' · ') || '没有匹配的书籍'}</small></span>
              </button>
            </div>
          {/each}
        {/if}
        {#if serials.length}
          <details>
            <summary>本地连载 · {serials.length}</summary>
            {#each serials as serial}
              <div class="row">
                <div class="meta"><strong>{serial.title}</strong><small>{serial.count} 章 · {sources.find(s => s.id === serial.source)?.name ?? '原书源已移除'}</small></div>
                <button disabled={busy} onclick={() => { switching = serial; aggregate = serial.title; void aggregateSearch(); }}>搜书换源</button>
              </div>
            {/each}
          </details>
        {/if}
        <h3>我的书库 · {sources.length}</h3>
        {#each sources as source (source.id)}
          <div class="row">
            <button class="link" disabled={busy} onclick={() => open(source)}>
              <span class="badge">{Array.from(source.name)[0]}</span>
              <span><strong>{source.name}</strong><small>{source.kind.toUpperCase()} · {source.allowLan ? '允许局域网 · ' : ''}{source.baseUrl}</small></span>
            </button>
            <button disabled={busy} onclick={() => edit(source)} aria-label={'编辑' + source.name}>编辑</button>
          </div>
        {/each}
      {/if}
    {:else if page}
      <h3>{target.query ? '搜索“' + target.query + '”' : page.title || '书库目录'} · {visible.length}</h3>
      {#if !visible.length && (!current.rule || target.query || page.serial)}<p class="empty">{query ? '没有找到匹配的书籍' : '此目录暂无内容'}</p>{/if}
      {#each visible.slice(0, count) as item}
        <div class="row">
          {#if batch && item.downloads[0]}<input type="checkbox" aria-label={'选择' + item.title} value={item.downloads[0].ticket} bind:group={selected} disabled={busy} />{/if}
          <SourceCover id={current.id} href={item.coverHref} title={item.title} folder={!!item.href && !item.downloads.length} />
          <div class="meta">
            {#if item.href}
              <button class="link" disabled={busy} onclick={() => navigate({href: item.href!, book: current?.rule ? item.title : undefined})}><strong>{item.title || '打开目录'} ›</strong></button>
            {:else}<strong>{item.title || '未命名书籍'}</strong>{/if}
            {#if item.author}<small>{item.author}</small>{/if}
            {#if !item.href && !item.downloads.length}<small>暂无支持的直接下载格式</small>{/if}
          </div>
          {#if item.downloads.length}
            <div class="formats">
              {#each item.downloads as file (file.ticket)}
                <button disabled={busy} aria-label={'下载 ' + item.title + ' ' + file.format.toUpperCase()} onclick={() => download(file.ticket, item.title)}>↓ {file.format.toUpperCase()}</button>
              {/each}
            </div>
          {/if}
        </div>
      {/each}
      <div class="pages">
        {#if count < visible.length}<button disabled={busy} onclick={() => (count += 24)}>显示更多</button>{/if}
        {#if page.next}<button disabled={busy} onclick={() => navigate({ href: page!.next!, query: current?.rule ? target.query : undefined })}>下一页 →</button>{/if}
      </div>
    {/if}
  </div>
  {#if batch && page && !editing && !rules}
    <footer>
      {#if replace}<small>将替换《{serials.find(s => s.key === replace)?.title}》的本地副本，匹配失败时保留原书。</small>{/if}
      {#if page.serial}
        <label><input type="checkbox" disabled={busy} bind:checked={refresh} />重抓正文</label>
        {#if serials.length}
          <select aria-label="选择换源目标" disabled={busy} bind:value={replace} onchange={() => { switching = null; }}>
            <option value="">原源追更或新建</option>
            {#each serials as s}<option value={s.key}>换源 · {s.title}（{s.count}章）</option>{/each}
          </select>
        {/if}
        <button disabled={busy} onclick={() => collect(true)}>{replace ? '确认换源续抓' : '全本 / 追更'}</button>
      {/if}
      <button class="primary" disabled={busy || !selected.length} onclick={() => collect()}>保存选中 · {selected.length}</button>
    </footer>
  {/if}
</dialog>

<style>
  dialog { padding:0; width:min(700px,94vw); height:min(710px,86dvh); max-width:100vw; max-height:100dvh; border:1px solid var(--border-panel); border-radius:20px; background:var(--bg-panel); color:var(--text-primary); box-shadow:0 24px 90px #16161240; margin:auto; overflow:hidden; }
  dialog[open] { display:flex; flex-direction:column; }
  dialog::backdrop { background:#15161168; }
  header,form,.row,.notice,.formats,.link,.pages,label { display:flex; align-items:center; gap:10px; }
  header { padding:16px 22px; border-bottom:1px solid var(--border-hairline); }
  h2,h3 { margin:0; font-weight:600; }
  h2 { flex:1; white-space:nowrap; text-overflow:ellipsis; overflow:hidden; font-size:19px; }
  h3 { font-size:14px; color:var(--text-secondary); margin:4px 0 12px; overflow-wrap:anywhere; }
  button,input { font:inherit; font-size:14px; color:inherit; }
  button { background:var(--bg-pill); border-radius:10px; border:0; padding:8px 13px; min-height:36px; cursor:pointer; color:var(--text-accent); }
  button:hover { background:var(--bg-pill-hover); }
  button:disabled { cursor:default; opacity:.5; }
  .primary { background:var(--text-accent); color:var(--bg-panel); }
  .primary:hover { background:var(--text-accent); opacity:.88; }
  .round { border-radius:50%; background:transparent; padding:8px; }
  svg { display:block; width:20px; height:20px; stroke-width:1.7; fill:none; stroke:currentColor; stroke-linecap:round; stroke-linejoin:round; }
  form { padding:14px 22px 0; }
  label { flex:1; min-width:0; background:var(--bg-pill); padding:0 12px; border-radius:11px; }
  label:focus-within { outline:2px solid var(--text-accent); }
  input[type=search] { background:transparent; padding:10px 0; min-width:0; flex:1; outline:none; border:0; }
  .body { padding:16px 24px 26px; overflow-y:auto; flex:1; overscroll-behavior:contain; }
  .row { border-bottom:1px solid var(--border-hairline); padding:13px 0; gap:14px; }
  .meta,.row > .link,.notice > div { flex:1; min-width:0; }
  .link,.link:hover { color:inherit; text-align:left; padding:0; background:none; }
  .link:hover { color:var(--text-accent); text-decoration:underline; }
  .badge { background:var(--bg-active); color:var(--text-accent); font-size:18px; width:42px; height:42px; display:grid; place-items:center; border-radius:12px; flex:none; }
  small,strong,.notice { overflow-wrap:anywhere; }
  strong { font-weight:550; font-size:15px; }
  small { display:block; margin-top:4px; color:var(--text-secondary); line-height:1.45; font-size:13px; }
  .formats { flex-wrap:wrap; justify-content:flex-end; max-width:45%; gap:6px; }
  .formats button { background:var(--bg-active); font-size:13px; font-weight:600; }
  .pages { justify-content:center; margin-top:18px; }
  .empty { text-align:center; padding:12% 0; color:var(--text-secondary); font-size:14px; line-height:1.8; }
  .empty svg { margin:auto auto 14px; width:56px; height:52px; color:var(--text-accent); }
  .empty h3 { font-size:20px; color:var(--text-primary); }
  .empty button { margin-top:10px; }
  .notice { padding:10px 18px; background:var(--bg-active); font-size:14px; margin:12px 20px 0; border-radius:10px; color:var(--text-accent); }
  .notice strong { white-space:nowrap; display:block; text-overflow:ellipsis; overflow:hidden; }
  progress { margin:6px 0; width:100%; display:block; height:7px; accent-color:var(--text-accent); }
  .mobile { border:none; border-radius:0; width:100%; height:100dvh; padding:env(safe-area-inset-top,0px) env(safe-area-inset-right,0px) env(safe-area-inset-bottom,0px) env(safe-area-inset-left,0px); }
  .mobile header,.mobile form { padding:10px 12px; gap:6px; }
  .mobile button,.mobile input { min-height:44px; }
  .mobile .round { min-width:42px; display:grid; place-items:center; }
  .mobile .body { padding:12px 16px 26px; }
  .mobile .row { gap:10px; }
  .mobile .notice { margin:0 14px; }
  .mobile .formats { max-width:96px; }
  footer { display:flex; gap:8px; align-items:center; flex-wrap:wrap; padding:12px 16px; border-top:1px solid var(--border-hairline); font-size:13px; }
  footer label { flex:none; padding:0; background:none; }
  select { max-width:52%; min-height:38px; background:var(--bg-panel); color:inherit; border:1px solid var(--border-panel); border-radius:8px; }
  input[type=checkbox] { width:18px; height:18px; flex:none; margin:0; accent-color:var(--text-accent); }
  .mobile h2 { font-size:17px; }
</style>
