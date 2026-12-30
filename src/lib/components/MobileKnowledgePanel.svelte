<script lang="ts">
  import { listAllAnnotations, saveAllAnnotationsMarkdown } from '../api';
  import { searchStopped, startWorkspaceSearch } from '../searchTask';
  import SearchDetails from './SearchDetails.svelte';
  import { formatReadingDuration, getTodayReadingSeconds } from '../readingStats';
  import { searchLimitNotes } from '../searchSummary';
  import type { Annotation, ReadingStats, SearchHit, WorkspaceSearchResponse } from '../types';

  interface Props {
    readingStats?: ReadingStats | null;
    shelfCount: number;
    disabled?: boolean;
    query?: string;
    scope?: 'notes' | 'text';
    onOpenWorkspaceSearch: (query: string) => void;
    onOpenGlobalAnnotations: () => void;
    onOpenReadingStats: () => void;
    onJumpToAnnotation: (path: string, annotation: Annotation) => void;
    onSelectHit: (hit: SearchHit, query: string) => void;
    onMessage: (text: string) => void;
  }

  let {
    readingStats = null,
    shelfCount,
    disabled = false,
    query = $bindable(''),
    scope = $bindable('notes'),
    onOpenWorkspaceSearch,
    onOpenGlobalAnnotations,
    onOpenReadingStats,
    onJumpToAnnotation,
    onSelectHit,
    onMessage,
  }: Props = $props();

  type Excerpt = { path: string; title: string; annotation: Annotation };
  const today = $derived(formatReadingDuration(getTodayReadingSeconds(readingStats)));
  const term = $derived(query.trim());
  let excerpts = $state.raw<Excerpt[]>([]);
  let response = $state.raw<WorkspaceSearchResponse | null>(null);
  const result = $derived(response?.query === term && scope === 'text' ? response : null);
  const hits = $derived(result?.groups.flatMap((group) => group.hits) ?? []);
  let pending = $state(false);
  let exporting = $state(false);
  let error = $state('');
  let composing = $state(false);
  let retry = $state(0);
  let retryOnly = $state(false);
  let stopped = $state(false);
  let nextPaths: string[] | undefined;
  let cancelPending: (() => void) | undefined;

  function restart(paths?: string[]) {
    nextPaths = paths;
    retry++;
  }

  function stop() {
    cancelPending?.();
    pending = false;
    stopped = true;
  }

  function when(timestamp: number) {
    return new Date(timestamp < 1e12 ? timestamp * 1000 : timestamp)
      .toLocaleDateString('zh-CN', { month: 'numeric', day: 'numeric' });
  }

  // A late response must not replace another query, or a newly selected scope.
  $effect(() => {
    const q = term;
    const searchText = scope === 'text';
    void retry;
    let cancelled = false;
    const paths = nextPaths;
    nextPaths = undefined;
    retryOnly = !!paths;
    stopped = false;
    let cancelWorker: (() => void) | undefined;
    error = '';
    response = null;
    excerpts = [];
    const canSearch = !searchText || (!!q && !!shelfCount);
    pending = !composing && canSearch;
    if (composing || !canSearch) return;

    async function load() {
      try {
        if (searchText) {
          const task = startWorkspaceSearch({ query: q, limit: 20 }, paths);
          cancelWorker = task.cancel;
          const page = await task.result;
          if (!cancelled && page.query === q) response = page;
        } else {
          const { groups } = await listAllAnnotations(null, q || null);
          if (cancelled) return;
          // The command orders both groups and their annotations by last edit.
          const limit = q ? 20 : 2;
          excerpts = groups.slice(0, limit).flatMap((group) =>
            group.annotations.slice(0, limit).map((annotation) => ({
              path: group.docPath, title: group.docTitle || group.fileName, annotation,
            })),
          ).sort((a, b) => b.annotation.updatedAt - a.annotation.updatedAt).slice(0, limit);
        }
      } catch (err) {
        if (cancelled) return;
        if (searchText && searchStopped(err)) stopped = true;
        else error = err instanceof Error ? err.message : String(err);
      } finally {
        cancelWorker = undefined;
        if (!cancelled) pending = false;
      }
    }

    const timer = q ? setTimeout(() => void load(), 250) : undefined;
    if (!q) void load();
    const cancel = () => {
      if (cancelled) return;
      cancelled = true;
      clearTimeout(timer);
      cancelWorker?.();
    };
    cancelPending = cancel;
    return cancel;
  });

  async function exportNotes() {
    if (exporting) return;
    exporting = true;
    try {
      const file = await saveAllAnnotationsMarkdown(null, null);
      if (file) onMessage('已导出全部批注');
    } catch (err) {
      onMessage(err instanceof Error ? err.message : String(err));
    } finally {
      exporting = false;
    }
  }
</script>

<section class="mobile-knowledge" aria-label="知识库与阅读统计">
  <header>
    <h1>知识</h1>
    <button type="button" {disabled} aria-label="阅读统计与热力图" onclick={onOpenReadingStats}>
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 20V11M12 20V4M19 20v-7" /></svg>
    </button>
    <button type="button" disabled={disabled || exporting} aria-label="导出全部批注为 Markdown" onclick={exportNotes}>
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3v13m-5-5 5 5 5-5M4 16v4h16v-4" /></svg>
    </button>
  </header>
  <div class="search">
    <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="10" cy="10" r="7"/><path d="M16 16l5 5"/></svg>
    <input
      type="search"
      aria-label="搜索批注或正文"
      placeholder={scope === 'notes' ? '搜索摘录、书名或笔记' : '搜索书架正文'}
      bind:value={query}
      oncompositionstart={() => (composing = true)}
      oncompositionend={() => (composing = false)}
    />
  </div>
  <div class="tools">
    <button type="button" aria-pressed={scope === 'notes'} onclick={() => (scope = 'notes')}>批注</button>
    <button type="button" aria-pressed={scope === 'text'} onclick={() => (scope = 'text')}>正文</button>
    {#if scope === 'notes'}
      <button type="button" class="more" {disabled} onclick={onOpenGlobalAnnotations}>全部批注 ›</button>
    {:else}
      <button type="button" class="more" disabled={disabled || !shelfCount} onclick={() => {
        if (pending) stop();
        onOpenWorkspaceSearch(term);
      }}>高级检索 ›</button>
    {/if}
  </div>

  <h2>{scope === 'text' ? '正文检索' : term ? '匹配的批注' : '最近批注'}</h2>
  {#if error}
    <p role="alert">{error}</p>
    <button type="button" onclick={() => retry++}>重新加载</button>
  {:else if pending}
    <p role="status">正在查找…</p>
    {#if scope === 'text'}
      <button type="button" onclick={stop}>停止检索</button>
    {/if}
  {:else if stopped}
    <p role="status">已停止检索</p>
    <button type="button" onclick={() => restart()}>重新检索</button>
  {:else if scope === 'text'}
    {#if result}
      {@const notes = searchLimitNotes(result)}
      <SearchDetails {result} {retryOnly} onSearch={restart} />
      <p role="status">已扫描 {result.searchedFiles} 个文件{notes ? ' · ' + notes : ''}</p>
    {/if}
    {#each hits as hit, idx (`${hit.path}:${hit.line}:${hit.sectionIndex ?? ''}:${idx}`)}
      <button type="button" class="excerpt" {disabled} onclick={() => result && onSelectHit(hit, result.query)}>
        <strong>{hit.title || hit.fileName}</strong>
        <span class="quote">
          {#if hit.snippetMatch}
            {hit.snippetBefore}<mark>{hit.snippetMatch}</mark>{hit.snippetAfter}
          {:else}
            {hit.snippet}
          {/if}
        </span>
        <span class="jump">回到原文 →</span>
      </button>
    {:else}
      <p>{!shelfCount ? '请先把文档加入书架。' : term ? '已扫描的文件中没有匹配的正文。' : '输入关键词，从书架文档中查找原句。'}</p>
    {/each}
  {:else}
    {#each excerpts as entry (JSON.stringify([entry.path, entry.annotation.id]))}
      {@const ann = entry.annotation}
      <button type="button" class="excerpt" {disabled} onclick={() => onJumpToAnnotation(entry.path, ann)}>
        <span class="source">
          <strong>{entry.title}</strong>
          {#if entry.path.toLowerCase().endsWith('.pdf')}
            <small>第 {ann.anchor.sourceLine || (ann.anchor.sectionIndex ?? 0) + 1} 页</small>
          {:else if ann.anchor.sectionIndex != null}
            <small>第 {ann.anchor.sectionIndex + 1} 章</small>
          {/if}
          <small>{when(ann.updatedAt)}</small>
        </span>
        {#if ann.anchor.exact}<span class="quote" data-ink={ann.color}>{ann.anchor.exact}</span>{/if}
        {#if ann.note}<span class="thought">{ann.note}</span>{/if}
        <span class="jump">回到原文 →</span>
      </button>
    {:else}
      <p>{term ? '没有找到匹配的批注。' : '阅读时选中文字并添加批注，就可以在这里回看。'}</p>
    {/each}
  {/if}
  <button class="stats" type="button" {disabled} onclick={onOpenReadingStats}>
    <span>今日阅读　{today}</span><span>阅读热力图 ›</span>
  </button>
</section>

<style>
  .mobile-knowledge {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: calc(10px + env(safe-area-inset-top, 0px)) 18px calc(100px + env(safe-area-inset-bottom, 0px));
    background: var(--bg-app);
    color: var(--text-primary);
    font-size: calc(14px * var(--ui-font-scale, 1));
  }
  header, .search, .tools, .source, .stats {
    display: flex;
    align-items: center;
  }
  header { margin: 0 -10px 10px 0; }
  h1 { margin: 0 auto 0 0; font: 700 1.82em var(--display-font-family); }
  h2 { margin: 12px 0; font-size: 1.16em; }
  button {
    min-height: 48px;
    min-width: 48px;
    background: transparent;
    border: none;
    color: inherit;
    font: inherit;
    padding: 0;
  }
  button:disabled { opacity: .5; }
  svg { width: 21px; height: 21px; fill: none; stroke: currentColor; stroke-width: 1.8; stroke-linecap: round; }
  .search { background: var(--bg-pill); padding: 0 14px; gap: 10px; border-radius: 14px; }
  .search input { height: 48px; min-width: 0; flex: 1; font: inherit; background: transparent; border: none; color: inherit; }
  .tools { gap: 8px; border-bottom: 1px solid var(--border-hairline); }
  .tools button[aria-pressed='true'] { color: var(--text-accent); font-weight: 700; border-bottom: 3px solid; }
  .more, .jump { color: var(--text-accent); font-size: .94em; font-weight: 600; }
  .more { margin-left: auto; }
  .excerpt {
    display: flex;
    flex-direction: column;
    gap: 12px;
    width: 100%;
    margin: 0 0 12px;
    background: var(--bg-paper);
    padding: 16px;
    border: 1px solid var(--border-hairline);
    border-radius: 16px;
    text-align: left;
    overflow-wrap: anywhere;
  }
  .source { gap: 8px; flex-wrap: wrap; }
  small:last-child { margin-left: auto; }
  .quote, .thought {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    line-height: 1.75;
  }
  .quote { font-family: var(--display-font-family); font-size: 1.14em; border-left: 3px solid #db9457; padding-left: 12px; }
  .quote[data-ink="blue"] { border-color: #6499d9; }
  .quote[data-ink="green"] { border-color: #6da486; }
  .quote[data-ink="pink"] { border-color: #de8496; }
  small, .thought, p, .stats { color: var(--text-secondary); }
  p { line-height: 1.8; overflow-wrap: anywhere; }
  .stats { width: 100%; justify-content: space-between; flex-wrap: wrap; font-size: .94em; }
</style>
