<script lang="ts">
  import { HIGHLIGHT_COLORS } from '../annotations';
  import type { Annotation, DocumentFormat, HighlightColor } from '../types';

  interface Props {
    documentPath?: string | null;
    documentFormat: DocumentFormat;
    currentPdfPage?: number;
    annotations: Annotation[];
    activeAnnotationId: string | null;
    orphanedIds: Set<string>;
    exportBusy?: boolean;
    mobileMode?: boolean;
    onJump: (ann: Annotation) => void;
    onUpdate: (id: string, color: HighlightColor | null, note: string | null) => void;
    onDelete: (id: string) => void;
    onCreatePdfPageNote?: (
      page: number,
      color: HighlightColor,
      note: string,
    ) => Promise<boolean> | boolean;
    onCopyMarkdown: () => void;
    onSaveMarkdown: () => void;
  }

  let {
    documentPath = null,
    documentFormat,
    currentPdfPage = 1,
    annotations,
    activeAnnotationId,
    orphanedIds,
    exportBusy = false,
    mobileMode = false,
    onJump,
    onUpdate,
    onDelete,
    onCreatePdfPageNote,
    onCopyMarkdown,
    onSaveMarkdown,
  }: Props = $props();

  let colorFilter = $state<HighlightColor | null>(null);
  let editingId = $state<string | null>(null);
  let draftNote = $state('');
  let pdfComposerOpen = $state(false);
  let pdfDraftColor = $state<HighlightColor>('yellow');
  let pdfDraftNote = $state('');
  let pdfSaving = $state(false);
  let prevDocKey = '';

  $effect(() => {
    const key = `${documentPath ?? ''}|${documentFormat}`;
    if (key !== prevDocKey) {
      prevDocKey = key;
      colorFilter = null;
      editingId = null;
      draftNote = '';
      pdfComposerOpen = false;
      pdfDraftNote = '';
    }
  });

  async function submitPdfPageNote() {
    if (!onCreatePdfPageNote || pdfSaving) return;
    const note = pdfDraftNote.trim();
    if (!note) return;
    const page = Math.max(1, currentPdfPage);
    pdfSaving = true;
    try {
      const ok = await onCreatePdfPageNote(page, pdfDraftColor, note);
      if (ok) {
        pdfDraftNote = '';
        pdfComposerOpen = false;
      }
    } finally {
      pdfSaving = false;
    }
  }

  $effect(() => {
    if (editingId && !annotations.some((item) => item.id === editingId)) {
      editingId = null;
      draftNote = '';
    }
  });

  const filtered = $derived(
    colorFilter ? annotations.filter((item) => item.color === colorFilter) : annotations,
  );

  function startEdit(ann: Annotation) {
    editingId = ann.id;
    draftNote = ann.note;
  }

  function saveEdit(ann: Annotation) {
    const nextNote = draftNote;
    editingId = null;
    if (nextNote.trim() !== ann.note.trim()) {
      onUpdate(ann.id, null, nextNote);
    }
  }

  function handleNoteKeyDown(event: KeyboardEvent, ann: Annotation) {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      editingId = null;
      return;
    }
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      saveEdit(ann);
    }
  }

  function formatMeta(ann: Annotation): string {
    if (documentFormat === 'pdf') {
      return ann.anchor.headingTitle || `第 ${Math.max(1, ann.anchor.sourceLine)} 页`;
    }
    const parts: string[] = [];
    if (ann.anchor.headingTitle) {
      parts.push(ann.anchor.headingTitle);
    }
    if (ann.anchor.sectionIndex != null && ann.anchor.sectionIndex >= 0) {
      parts.push(`第 ${ann.anchor.sectionIndex + 1} 节/章`);
    }
    if (ann.anchor.sourceLine > 0) {
      parts.push(`行 ${ann.anchor.sourceLine}`);
    }
    return parts.join(' · ') || '正文高亮';
  }
</script>

<div class="ann-panel">
  <div class="ann-toolbar">
    <div class="filter-dots" role="group" aria-label="按颜色筛选批注">
      <button
        type="button"
        class="dot-all"
        class:active={colorFilter === null}
        onclick={() => (colorFilter = null)}
        title="全部颜色"
      >
        全部
      </button>
      {#each HIGHLIGHT_COLORS as col (col.id)}
        <button
          type="button"
          class="color-dot dot-{col.id}"
          class:active={colorFilter === col.id}
          onclick={() => (colorFilter = colorFilter === col.id ? null : col.id)}
          title={col.label}
          aria-label={`筛选${col.label}批注`}
        ></button>
      {/each}
    </div>

    <div class="export-actions">
      <button
        type="button"
        class="mini-btn"
        disabled={annotations.length === 0 || exportBusy}
        onclick={onCopyMarkdown}
        title="复制全部批注为 Markdown"
      >
        复制
      </button>
      <button
        type="button"
        class="mini-btn primary"
        disabled={annotations.length === 0 || exportBusy}
        onclick={onSaveMarkdown}
        title="导出批注为 .md 文件"
      >
        导出 .md
      </button>
    </div>
  </div>

  {#if documentFormat === 'pdf' && onCreatePdfPageNote}
    <div class="pdf-note-bar">
      {#if !pdfComposerOpen}
        <button
          type="button"
          class="pdf-add-note-btn"
          onclick={() => (pdfComposerOpen = true)}
        >
          + 记第 {Math.max(1, currentPdfPage)} 页笔记
        </button>
      {:else}
        <div class="ann-edit-box pdf-composer">
          <div class="pdf-composer-head">
            <span>第 {Math.max(1, currentPdfPage)} 页笔记</span>
            <div class="mini-colors">
              {#each HIGHLIGHT_COLORS as col (col.id)}
                <button
                  type="button"
                  class="mini-dot dot-{col.id}"
                  class:active={pdfDraftColor === col.id}
                  onclick={() => (pdfDraftColor = col.id)}
                  title={col.label}
                  aria-label={`选择${col.label}`}
                ></button>
              {/each}
            </div>
          </div>
          <textarea
            rows="3"
            bind:value={pdfDraftNote}
            placeholder={mobileMode ? '记录本页要点或想法...' : '记录本页要点或想法... (Ctrl+Enter 保存)'}
            onkeydown={(e) => {
              if (e.isComposing || e.keyCode === 229) return;
              if (e.key === 'Escape') {
                e.preventDefault();
                e.stopPropagation();
                pdfComposerOpen = false;
              } else if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
                e.preventDefault();
                void submitPdfPageNote();
              }
            }}
          ></textarea>
          <div class="ann-edit-actions">
            <button type="button" class="mini-btn" disabled={pdfSaving} onclick={() => (pdfComposerOpen = false)}>
              取消
            </button>
            <button
              type="button"
              class="mini-btn primary"
              disabled={!pdfDraftNote.trim() || pdfSaving}
              onclick={() => void submitPdfPageNote()}
            >
              {pdfSaving ? '保存中...' : '保存'}
            </button>
          </div>
        </div>
      {/if}
    </div>
  {/if}

  <div class="ann-scroll">
    {#if filtered.length === 0}
      <div class="ann-empty">
        {#if annotations.length === 0}
          {#if documentFormat === 'pdf'}
            选中 PDF 文本即可摘录批注，或点击上方按钮记录当前页笔记。
          {:else}
            选中正文任意文字即可高亮或添加批注，不会修改原文件。
          {/if}
        {:else}
          当前筛选条件下没有批注。
        {/if}
      </div>
    {:else}
      <ul class="ann-list">
        {#each filtered as ann (ann.id)}
          {@const isOrphaned = documentFormat !== 'pdf' && orphanedIds.has(ann.id)}
            <li
              class="ann-card color-bar-{ann.color}"
              class:active={activeAnnotationId === ann.id}
            >
              <button
                type="button"
                class="ann-quote-btn"
                onclick={() => onJump(ann)}
                title={isOrphaned ? '原文可能已变更，暂无法在当前页定位' : '跳转到原文高亮位置'}
              >
                <span class="ann-quote">{ann.anchor.exact}</span>
                <span class="ann-meta">
                  {formatMeta(ann)}
                  {#if isOrphaned}
                    <span class="orphan-tag">待核对 · 无法定位</span>
                  {/if}
                </span>
              </button>

              {#if editingId === ann.id}
                <div class="ann-edit-box">
                  <textarea
                    rows="3"
                    bind:value={draftNote}
                    placeholder={mobileMode ? '写下你的批注想法...' : '写下你的批注想法... (Ctrl+Enter 保存)'}
                    onkeydown={(event) => handleNoteKeyDown(event, ann)}
                  ></textarea>
                  <div class="ann-edit-actions">
                    <button type="button" class="mini-btn" onclick={() => (editingId = null)}>
                      取消
                    </button>
                    <button type="button" class="mini-btn primary" onclick={() => saveEdit(ann)}>
                      保存
                    </button>
                  </div>
                </div>
              {:else if ann.note}
                <button type="button" class="ann-note-text" onclick={() => startEdit(ann)}>
                  {ann.note}
                </button>
              {/if}

              <div class="ann-card-footer">
                <div class="mini-colors">
                  {#each HIGHLIGHT_COLORS as col (col.id)}
                    <button
                      type="button"
                      class="mini-dot dot-{col.id}"
                      class:active={ann.color === col.id}
                      onclick={() => onUpdate(ann.id, col.id, null)}
                      title={`切换为${col.label}`}
                      aria-label={`切换为${col.label}`}
                    ></button>
                  {/each}
                </div>
                <div class="card-ops">
                  <button
                    type="button"
                    class="op-btn"
                    onclick={() => startEdit(ann)}
                  >
                    {ann.note ? '编辑' : '备注'}
                  </button>
                  <button
                    type="button"
                    class="op-btn danger"
                    onclick={() => {
                      if (editingId === ann.id) {
                        editingId = null;
                        draftNote = '';
                      }
                      onDelete(ann.id);
                    }}
                  >
                    删除
                  </button>
                </div>
              </div>
            </li>
          {/each}
      </ul>
    {/if}
  </div>
</div>

<style>
  .pdf-note-bar {
    padding: 8px 10px;
    border-bottom: 1px solid color-mix(in srgb, var(--border-subtle) 70%, transparent);
    flex-shrink: 0;
  }

  .pdf-add-note-btn {
    width: 100%;
    height: 28px;
    border-radius: 6px;
    border: 1px dashed var(--border-strong);
    background: transparent;
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .pdf-add-note-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .pdf-composer {
    margin-top: 0;
  }

  .pdf-composer-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    margin-bottom: 4px;
  }
  .ann-panel {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .ann-toolbar {
    padding: 6px 8px;
    border-bottom: 1px solid color-mix(in srgb, var(--border-subtle) 70%, transparent);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    flex-wrap: wrap;
    flex-shrink: 0;
  }

  .filter-dots {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .dot-all {
    height: 20px;
    padding: 0 6px;
    border-radius: 4px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--text-muted);
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .dot-all.active {
    background: var(--bg-active);
    color: var(--text-accent);
    font-weight: 500;
  }

  .color-dot,
  .mini-dot {
    width: 12px;
    height: 12px;
    padding: 0;
    border-radius: 50%;
    border: 1.5px solid transparent;
    cursor: pointer;
  }

  .mini-dot {
    width: 10px;
    height: 10px;
  }

  .dot-yellow {
    background: var(--ann-yellow-dot);
  }
  .dot-green {
    background: var(--ann-green-dot);
  }
  .dot-blue {
    background: var(--ann-blue-dot);
  }
  .dot-pink {
    background: var(--ann-pink-dot);
  }

  .color-dot.active,
  .mini-dot.active {
    outline: 2px solid var(--text-primary);
    outline-offset: 1px;
  }

  .export-actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .mini-btn {
    height: 21px;
    padding: 0 7px;
    border-radius: 4px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-paper);
    color: var(--text-secondary);
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .mini-btn:not(:disabled):hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .mini-btn.primary {
    background: var(--bg-active);
    color: var(--text-accent);
    border-color: color-mix(in srgb, var(--text-accent) 35%, transparent);
    font-weight: 500;
  }

  .mini-btn:disabled {
    opacity: 0.42;
    cursor: not-allowed;
  }

  .ann-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 8px;
  }

  .ann-empty {
    margin: 14px 6px;
    font-size: calc(12px * var(--ui-font-scale, 1));
    line-height: 1.55;
    color: var(--text-muted);
  }

  .ann-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .ann-card {
    padding: 8px 9px 7px 10px;
    border-radius: 7px;
    background: var(--bg-paper);
    border: 1px solid color-mix(in srgb, var(--border-subtle) 85%, transparent);
    border-left-width: 3px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .ann-card.active {
    border-color: color-mix(in srgb, var(--text-accent) 45%, var(--border-subtle));
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.08);
  }

  .color-bar-yellow {
    border-left-color: var(--ann-yellow-dot);
  }
  .color-bar-green {
    border-left-color: var(--ann-green-dot);
  }
  .color-bar-blue {
    border-left-color: var(--ann-blue-dot);
  }
  .color-bar-pink {
    border-left-color: var(--ann-pink-dot);
  }

  .ann-quote-btn {
    border: none;
    background: transparent;
    padding: 0;
    text-align: left;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .ann-quote {
    font-size: calc(12px * var(--ui-font-scale, 1));
    line-height: 1.48;
    color: var(--text-primary);
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .ann-meta {
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
  }

  .orphan-tag {
    color: var(--error-text);
    background: var(--error-bg);
    padding: 0 4px;
    border-radius: 3px;
    font-size: calc(10px * var(--ui-font-scale, 1));
  }

  .ann-note-text {
    border: none;
    border-top: 1px dashed color-mix(in srgb, var(--border-subtle) 85%, transparent);
    background: transparent;
    padding: 5px 0 0;
    text-align: left;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    line-height: 1.5;
    color: var(--text-secondary);
    white-space: pre-wrap;
    cursor: pointer;
  }

  .ann-edit-box {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .ann-edit-box textarea {
    width: 100%;
    resize: vertical;
    padding: 5px 7px;
    border-radius: 5px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-primary);
    font: inherit;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    outline: none;
  }

  .ann-edit-box textarea:focus {
    border-color: color-mix(in srgb, var(--text-accent) 55%, var(--border-strong));
  }

  .ann-edit-actions {
    display: flex;
    justify-content: flex-end;
    gap: 5px;
  }

  .ann-card-footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding-top: 2px;
  }

  .mini-colors {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .card-ops {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .op-btn {
    border: none;
    background: transparent;
    padding: 0;
    font-size: calc(10.5px * var(--ui-font-scale, 1));
    color: var(--text-muted);
    cursor: pointer;
  }

  .op-btn:hover {
    color: var(--text-primary);
  }

  .op-btn.danger:hover {
    color: var(--error-text);
  }
</style>
