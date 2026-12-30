<script lang="ts">
  import { onMount, tick } from 'svelte';
  import {
    cancelSyncBackupPreview,
    previewSyncBackup, reviewSyncBackupTarget,
  } from '../api';
  import {
    allSections, bookName, matchLabels, planRestore, exportBackup, importBackup, sectionLabels,
    type Choices, type Remapped,
  } from '../reader/backupActions';
  import type { BackupPreview, BackupPreviewRow, BackupRestoreResult, BackupSection } from '../types';
  import BackupTargetPicker from './BackupTargetPicker.svelte';

  let { mode, onPrepare, onRestored, onClose }: {
    mode: 'export' | 'import';
    onPrepare: () => Promise<string | null>;
    onRestored: (result: BackupRestoreResult) => Promise<void>;
    onClose: () => void;
  } = $props();

  let dialog: HTMLDialogElement;
  let content: HTMLDivElement;
  let preview = $state.raw<BackupPreview | null>(null);
  let pending = $state('');
  let error = $state('');
  let receipt = $state('');
  let sections = $state<BackupSection[]>([...allSections]);
  let choices = $state<Choices>({});
  let remapped = $state<Remapped>({});
  let picking = $state.raw<BackupPreviewRow | null>(null);
  let query = $state('');
  let page = $state(0);
  let reviewOnly = $state(false);
  let closed = false;
  const pageSize = 15;
  const available = $derived(preview?.sections ?? allSections);
  const plan = $derived(preview && planRestore(preview, sections, choices, remapped));
  const filtered = $derived.by(() => {
    const term = query.trim().toLowerCase();
    const rows = reviewOnly ? plan?.rows.filter((r) => r.needsReview) ?? [] : plan?.rows ?? [];
    if (!term) return rows;
    return rows.filter(({ row }) => row.sourcePath.toLowerCase().includes(term)
      || (row.target !== null && preview?.targets[row.target].toLowerCase().includes(term)));
  });
  const title = $derived(picking ? '手动重定位' : mode === 'export'
    ? (receipt ? '备份已导出' : '导出备份')
    : (receipt ? (error ? '恢复结果' : '恢复完成') : '恢复预览'));

  function message(err: unknown) {
    return err instanceof Error ? err.message : String(err);
  }

  function release(token: number) {
    // Expired tokens have already been invalidated by the host.
    void cancelSyncBackupPreview(token).catch(() => {});
  }

  function close() {
    if (closed) return;
    closed = true;
    if (preview) release(preview.token);
    dialog.close();
    onClose();
  }

  export function back() {
    if (pending) return;
    if (picking) {
      returnToBook(picking.index);
      return;
    }
    close();
  }

  onMount(() => {
    dialog.showModal();
    if (mode === 'import') void openPreview();
    return () => {
      if (!closed && preview) release(preview.token);
      closed = true;
    };
  });

  async function openPreview() {
    if (pending) return;
    pending = '正在核对备份…';
    error = '';
    try {
      const failure = await onPrepare();
      if (failure) throw new Error(failure);
      if (closed) return;
      const result = await previewSyncBackup();
      if (!result) return close();
      if (closed) return release(result.token);
      preview = result;
      sections = [...result.sections];
      choices = {};
      remapped = {};
      page = 0;
      reviewOnly = false;
      query = '';
    } catch (err) {
      error = message(err);
    } finally {
      pending = '';
    }
  }

  function chooseSections(next: BackupSection[]) {
    sections = next;
    page = 0;
    // An overwrite was authorized only for the sections visible at that time.
    for (const [index, choice] of Object.entries(choices)) {
      if (choice === 'useBackup') choices[Number(index)] = 'skip';
    }
  }

  async function saveBackup() {
    if (pending || !sections.length) return;
    pending = '正在导出备份…';
    error = '';
    try {
      const failure = await onPrepare();
      if (closed) return;
      receipt = await exportBackup(sections, failure);
    } catch (err) {
      error = message(err);
    } finally {
      pending = '';
    }
  }

  async function apply() {
    if (pending || !plan?.canApply) return;
    const selection = $state.snapshot(plan.selection);
    const globals = plan.globals;
    pending = '正在恢复，请保持应用打开…';
    error = '';
    // The command consumes its token even on failure. Never retry a previous selection.
    preview = null;
    try {
      const restored = await importBackup(selection, globals);
      receipt = restored.receipt;
      await onRestored(restored.result);
    } catch (err) {
      error = receipt ? '数据已经保存，刷新界面失败。' + message(err) : message(err);
    } finally {
      pending = '';
    }
  }

  function returnToBook(index: number) {
    picking = null;
    error = '';
    void tick().then(() => {
      content?.querySelector<HTMLButtonElement>(`[data-target="${index}"]`)?.focus();
    });
  }

  async function chooseTarget(target: number) {
    if (!preview || !picking || pending) return;
    const { index } = picking;
    pending = '正在核对目标书籍…';
    error = '';
    try {
      const row = await reviewSyncBackupTarget(preview.token, index, target);
      remapped[index] = row;
      choices[index] = 'skip';
      returnToBook(index);
    } catch (err) {
      error = message(err);
    } finally {
      pending = '';
    }
  }

  function changePage(next: number) {
    page = next;
    void tick().then(() => content.querySelector<HTMLElement>('.list-tools')?.scrollIntoView());
  }
</script>

<dialog bind:this={dialog} aria-modal="true" aria-labelledby="backup-title"
  oncancel={(e) => { e.preventDefault(); back(); }} data-modal-layer="backup">
  <header>
    <h2 id="backup-title">{title}</h2>
    {#if preview && !picking}<span class="badge">v{preview.version}</span>{/if}
    <button type="button" class="quiet" disabled={!!pending} onclick={back}>
      {picking ? '返回预览' : '关闭'}
    </button>
  </header>

  {#if error}
    <p class="backup-error" role="alert">{error}</p>
  {/if}
  <div bind:this={content} class="content" aria-busy={!!pending}>
    {#if pending}
      <p class="notice" role="status">{pending}</p>
    {:else if receipt}
      <p class="notice" role="status">{receipt}</p>
    {:else if picking && preview && plan}
      <BackupTargetPicker row={picking} paths={preview.targets} used={plan.used}
        onChoose={chooseTarget} />
    {:else if mode === 'export' || preview}
      {#if mode === 'export'}
        <p>备份只保存阅读数据。换机后请先导入原书，再用备份恢复记录。</p>
      {:else}
        <p>默认只恢复完全匹配且无冲突的书。未找到原书时，可以先跳过，添加原书后再从同一备份恢复。</p>
      {/if}
      <div class="section-heading">
        <h3>{mode === 'export' ? '选择导出内容' : '选择恢复内容'}</h3>
        <button class="quiet" type="button"
          onclick={() => chooseSections(sections.length === available.length ? [] : [...available])}>
          {sections.length === available.length ? '取消全选' : '全选'}
        </button>
      </div>
      <div class="sections">
        {#each available as part}
          <label class:checked={sections.includes(part)}>
            <input type="checkbox" checked={sections.includes(part)}
              onchange={(e) => chooseSections(e.currentTarget.checked
                ? [...sections, part] : sections.filter((key) => key !== part))} />
            {sectionLabels[part]}
          </label>
        {/each}
      </div>
      {#if mode === 'export'}
        <div class="notice">
          <strong>请妥善保管备份文件</strong>
          <p>文件可能包含原文片段、路径和阅读习惯，不含书籍原文、系统权限或安全策略。</p>
          {#if sections.includes('annotations')}<p>便携批注仅覆盖已连接的书架文件夹。</p>{/if}
        </div>
      {:else if preview && plan}
        {#if sections.includes('preferences')}<p class="hint">恢复主题与排版会替换本机偏好，即使跳过所有书籍也会生效。</p>{/if}
        {#if plan.partialStats}<p class="hint">部分恢复时只合并所选书籍增加的时长，保留本机每日记录。</p>{/if}
        {#if preview.documents.length}
          <div class="section-heading">
            <h3>逐本核对 · {preview.documents.length} 本</h3>
            <button type="button" class="quiet"
              onclick={() => choices = Object.fromEntries(preview!.documents.map(({ index }) => [index, 'skip']))}>
              全部跳过
            </button>
            <button type="button" class="quiet" onclick={() => { choices = {}; remapped = {}; }}>重置选择</button>
          </div>
          {#if preview.targets.length === 0}
            <p class="notice">书架上没有可用的原书。请先添加书籍或重新连接书架文件夹。</p>
          {/if}
          {#if preview.documents.length > pageSize}
            <div class="list-tools">
              <input type="search" aria-label="搜索备份" placeholder="搜索书名或路径" value={query}
                oninput={(e) => { query = e.currentTarget.value; page = 0; }} />
              <button type="button" aria-pressed={reviewOnly}
                onclick={() => { reviewOnly = !reviewOnly; page = 0; }}>只看待核对</button>
              <span>{filtered.length} 本</span>
            </div>
          {/if}
          {#each filtered.slice(page * pageSize, (page + 1) * pageSize) as item (item.row.index)}
            {@const { row, selected, choice, eligible, canReplace, parts, conflicts, blocked } = item}
            {@const copies = parts.includes('annotations') ? row.conflictCopies : 0}
            <article aria-label={bookName(row.sourcePath)} class:selected>
              <div class="book-heading">
                <strong>{bookName(row.sourcePath)}</strong>
                <span class="badge">{item.manual ? '手动指定'
                  : row.kind === 'unknown' && row.target !== null ? '待核对原书' : matchLabels[row.kind]}</span>
                {#if conflicts.length && row.target !== null}<span class="badge conflict">有冲突</span>{/if}
              </div>
              <dl>
                <dt>来源</dt><dd>{row.sourcePath}</dd>
                <dt>目标</dt><dd>{row.target === null ? '待指定原书' : preview.targets[row.target]}</dd>
              </dl>
              {#if row.sample}<blockquote>「{row.sample}」</blockquote>{/if}
              <p class="detail">{parts.map((part) => sectionLabels[part]).join(' · ') || '未选择本书包含的数据'}</p>
              {#if row.target !== null}
                {#if blocked}
                  <p class="notice">{row.issue} 可取消勾选批注，或跳过本书。</p>
                {:else}
                  {#if canReplace}
                    <p>{conflicts.filter((s) => s !== 'annotations').map((s) => sectionLabels[s]).join('、')}有冲突。「采用备份」会替换本机的冲突值，其他记录照常合并。</p>
                  {/if}
                  {#if copies}<p>恢复时保留本地批注，另存 {copies} 条冲突副本。</p>{/if}
                  {#if row.addedAnnotations && parts.includes('annotations')}<p>预计新增 {row.addedAnnotations} 条批注。</p>{/if}
                {/if}
              {/if}
              <div class="actions">
                <button type="button" aria-pressed={!selected}
                  onclick={() => choices[row.index] = 'skip'}>跳过</button>
                <button type="button" disabled={!eligible} aria-pressed={selected && choice !== 'useBackup'}
                  onclick={() => choices[row.index] = 'keepLocal'}>
                  {canReplace ? '保留本地' : copies ? '保留冲突副本' : '恢复'}
                </button>
                {#if canReplace}
                  <button type="button" disabled={!eligible} aria-pressed={selected && choice === 'useBackup'}
                    onclick={() => choices[row.index] = 'useBackup'}>采用备份</button>
                {/if}
                <button type="button" class="quiet" data-target={row.index} disabled={!preview.targets.length}
                  onclick={() => { picking = row; content.scrollTop = 0; }}>手动重定位</button>
              </div>
            </article>
          {:else}
            <p>{reviewOnly ? '当前筛选下没有待核对的书籍。' : '没有符合搜索条件的书籍。'}</p>
          {/each}
          {#if filtered.length > pageSize}
            <nav aria-label="备份翻页">
              <button type="button" disabled={!page} onclick={() => changePage(page - 1)}>上一页</button>
              {page + 1} / {Math.ceil(filtered.length / pageSize)}
              <button type="button" disabled={(page + 1) * pageSize >= filtered.length} onclick={() => changePage(page + 1)}>下一页</button>
            </nav>
          {/if}
        {:else}
          <p class="notice">备份中没有逐本记录，可恢复其中的全局数据。</p>
        {/if}
      {/if}
    {/if}
  </div>

  {#if !pending && !picking}
    <footer>
      {#if receipt}
        <button type="button" class="primary" onclick={close}>完成</button>
      {:else}
        {#if plan}
          <div class="totals" aria-live="polite">
            <span>新增 <b>{plan.totals.added}</b></span><span>合并 <b>{plan.totals.merged}</b></span>
            <span>冲突 <b>{plan.totals.conflicting}</b></span><span>跳过 <b>{plan.totals.skipped}</b></span>
          </div>
          {#if plan.duplicate}<p role="alert">多条记录指向同一本书，请重新指定或跳过重复目标。</p>{/if}
        {/if}
        <button type="button" onclick={back}>取消</button>
        {#if mode === 'export'}
          <button type="button" class="primary" disabled={!sections.length} onclick={saveBackup}>
            导出备份（{sections.length} 项）
          </button>
        {:else if plan}
          <button type="button" class="primary" disabled={!plan.canApply} onclick={apply}>
            确认恢复{plan.selection.documents.length ? '（' + plan.selection.documents.length + ' 本）' : ''}
          </button>
        {:else}
          <button type="button" class="primary" onclick={openPreview}>重新选择备份</button>
        {/if}
      {/if}
    </footer>
  {/if}
</dialog>

<style>
  dialog {
    --pad: 24px;
    margin: auto;
    padding: 0;
    width: min(730px, calc(100vw - 48px));
    max-width: none;
    max-height: min(88dvh, 920px);
    background: var(--bg-paper);
    color: var(--text-primary);
    font: inherit;
    font-size: calc(14px * var(--ui-font-scale, 1));
    line-height: 1.55;
    border: 1px solid var(--border-subtle);
    border-radius: 20px;
    box-shadow: var(--shadow-popover);
    overflow: hidden;
    overflow-wrap: anywhere;
    overscroll-behavior: contain;
  }
  dialog[open] { display: flex; flex-direction: column; }
  dialog::backdrop { background: rgb(12 17 15 / 48%); }
  header, footer, .section-heading, .actions, .book-heading, .list-tools, nav {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }
  header, footer { flex: none; padding: 12px var(--pad); }
  header { border-bottom: 1px solid var(--border-hairline); }
  footer { border-top: 1px solid var(--border-subtle); justify-content: flex-end; }
  footer p { width: 100%; }
  header button, .actions .quiet { margin-left: auto; }
  .backup-error {
    flex: none;
    box-sizing: border-box;
    max-height: 24dvh;
    overflow: auto;
    overscroll-behavior: contain;
    margin: 10px var(--pad) 0;
    background: var(--bg-pill);
    padding: 10px 12px;
    font-weight: 600;
  }
  .content {
    overscroll-behavior: contain;
    overflow: auto;
    min-height: 0;
    padding: 16px var(--pad) 20px;
  }
  h2, h3, p { margin: 0; }
  h2 { font-size: 1.34em; }
  h3 { font-size: 1.06em; margin-right: auto; }
  .section-heading { margin: 8px 0 4px; }
  button, label, input[type="search"] {
    min-width: 44px;
    min-height: 44px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 6px 14px;
    border: 1px solid var(--border-subtle);
    border-radius: 10px;
    color: var(--text-primary);
    background: var(--bg-paper);
    font: inherit;
    cursor: pointer;
  }
  input[type="search"] { flex: 1; cursor: text; }
  input::placeholder { color: var(--text-secondary); opacity: 1; }
  input[type="checkbox"] { width: 17px; height: 17px; margin: 0; accent-color: var(--text-accent); }
  button:disabled { cursor: default; color: var(--text-secondary); background: var(--bg-pill); }
  button:enabled:hover, label:hover { border-color: var(--text-accent); }
  .quiet { border-color: transparent; padding-inline: 8px; color: var(--text-accent); }
  .primary:enabled { color: var(--bg-paper); background: var(--text-accent); font-weight: 600; }
  label:focus-within, button:focus-visible { outline: 2px solid var(--text-accent); outline-offset: 1px; }
  .sections { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 8px; }
  label { justify-content: flex-start; padding-inline: 10px; }
  .checked, button[aria-pressed="true"] {
    background: var(--bg-active);
    border-color: var(--text-accent);
    color: var(--text-accent);
    font-weight: 600;
  }
  .notice, .hint, .detail, dl, blockquote, .list-tools, nav { font-size: 0.94em; color: var(--text-secondary); }
  .hint, .notice { margin-top: 12px; }
  .notice { padding: 12px 14px; border-radius: 12px; background: var(--bg-pill); color: var(--text-primary); }
  .notice:first-child { margin: 0; }
  .notice strong { display: block; margin-bottom: 4px; }
  [role="alert"] { border-left: 3px solid var(--text-primary); padding-left: 12px; }
  article {
    margin-top: 12px;
    padding: 14px 16px;
    border-radius: 14px;
    border: 1px solid var(--border-subtle);
  }
  article.selected { border-color: var(--text-accent); }
  article p { margin-top: 6px; }
  .book-heading strong { font-size: 1.07em; margin-right: auto; }
  .badge {
    padding: 3px 9px;
    border-radius: 999px;
    color: var(--text-accent);
    background: var(--bg-active);
    font-size: 0.88em;
    font-weight: 600;
  }
  .conflict { background: var(--text-primary); color: var(--bg-paper); }
  dl { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 2px 12px; margin: 10px 0; }
  dd { margin: 0; unicode-bidi: plaintext; }
  blockquote { border-left: 2px solid var(--border-strong); padding-left: 10px; margin: 10px 0; }
  .actions { margin-top: 12px; }
  .actions button { font-size: 0.94em; padding: 6px 10px; }
  nav { margin-top: 14px; justify-content: center; }
  .totals {
    display: flex;
    gap: 6px 14px;
    flex-wrap: wrap;
    color: var(--text-secondary);
    margin-right: auto;
    font-size: 0.94em;
    font-variant-numeric: tabular-nums;
  }
  b { color: var(--text-primary); }
  @media (max-width: 720px) {
    dialog { --pad: 16px; width: calc(100vw - 24px); }
    .sections { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .totals { width: 100%; justify-content: space-between; gap: 4px; }
    article { padding: 12px; }
    .actions { gap: 6px; }
    .actions button { flex: auto; }
    .quiet { padding-inline: 4px; }
    .section-heading { gap: 4px; }
  }
  @media (max-width: 500px), (max-height: 480px) {
    dialog {
      width: 100vw;
      max-height: 100dvh;
      box-sizing: border-box;
      border: none;
      border-radius: 0;
      padding: env(safe-area-inset-top) env(safe-area-inset-right) env(safe-area-inset-bottom) env(safe-area-inset-left);
    }
    header, footer { padding-block: 8px; }
    .content { padding-block: 12px; }
  }
  @media (max-width: 500px) {
    dialog { height: 100dvh; }
    .content { flex: 1; }
    footer .primary { flex: 1; }
  }
</style>
