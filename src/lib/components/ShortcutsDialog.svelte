<script lang="ts">
  import { hasNativeDialog } from '../modal';
  import { tick } from 'svelte';

  interface Props {
    open: boolean;
    onClose: () => void;
  }

  let { open, onClose }: Props = $props();

  let dialogEl = $state<HTMLDivElement | null>(null);
  let closeBtnEl = $state<HTMLButtonElement | null>(null);
  let previouslyFocused: HTMLElement | null = null;

  const shortcutGroups = [
    {
      title: '导航与打开',
      items: [
        { keys: 'Ctrl + P', desc: '快速切换文档 / 最近阅读' },
        { keys: 'Ctrl + O', desc: '打开文档文件' },
        { keys: 'Ctrl + Shift + O', desc: '打开本地文件夹' },
        { keys: 'Alt + Home', desc: '返回书架首页' },
        { keys: 'Alt + ← / →', desc: '阅读历史后退 / 前进' },
        { keys: '鼠标侧键', desc: '阅读历史后退 / 前进' },
      ],
    },
    {
      title: '查找与阅读',
      items: [
        { keys: 'Ctrl + F', desc: '在当前文档中查找（含 PDF）' },
        { keys: 'Ctrl + Shift + F', desc: '工作区全文搜索（11 种文本与电子书格式）' },
        { keys: 'F3 / Shift + F3', desc: '下一个 / 上一个匹配项' },
        { keys: 'Ctrl + Shift + A', desc: '打开或切换右侧批注笔记栏' },
        { keys: 'Ctrl + Shift + B', desc: '添加或查看当前文档书签' },
        { keys: 'Ctrl + Shift + D', desc: '划词离线查词' },
        { keys: 'Alt + S', desc: '开启 / 暂停自动滚屏' },
        { keys: 'Ctrl + \\', desc: '开启或关闭双文档分屏对照' },
        { keys: 'Ctrl + D', desc: '收藏 / 取消收藏当前文档' },
        { keys: 'Ctrl + E', desc: '在外部编辑器中打开当前文档' },
        { keys: 'Ctrl + Shift + P', desc: '导出为 PDF / 打印' },
        { keys: '← / → / PgUp / PgDn', desc: '翻页或双栏模式翻页' },
        { keys: 'Ctrl + B', desc: '展开或收起左侧文件栏' },
        { keys: 'Esc', desc: '关闭浮层或退出专注 / 无边框' },
        { keys: 'F1 / Ctrl + /', desc: '打开快捷键速查' },
      ],
    },
    {
      title: '窗口与沉浸模式',
      items: [
        { keys: 'Alt + B', desc: '进入 / 退出无边框沉浸模式' },
        { keys: 'Alt + T', desc: '切换窗口置顶' },
        { keys: 'Ctrl + Alt + L', desc: '全局切换 / 解除窗口锁定（穿透态可用）' },
        { keys: 'Ctrl + Alt + ↑ / ↓', desc: '透明模式下微调不透明度 (±5%)' },
      ],
    },
  ];

  $effect(() => {
    if (!open) return;
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    void tick().then(() => {
      if (!open) return;
      closeBtnEl?.focus();
    });

    const handleCaptureKeyDown = (event: KeyboardEvent) => {
      if (hasNativeDialog()) return;
      if (
        document.querySelector(
          '[data-modal-layer="close-confirm"], [data-modal-layer="update-dialog"], [data-modal-layer="rename-dialog"], [data-modal-layer="export-pdf-dialog"], [data-modal-layer="app-settings-modal"]',
        ) !== null
      ) {
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopImmediatePropagation();
        onClose();
        return;
      }
      if (event.key === 'Tab' && dialogEl) {
        event.preventDefault();
        closeBtnEl?.focus();
      }
    };

    window.addEventListener('keydown', handleCaptureKeyDown, true);
    return () => {
      window.removeEventListener('keydown', handleCaptureKeyDown, true);
      if (previouslyFocused && previouslyFocused.isConnected) {
        previouslyFocused.focus();
      }
      previouslyFocused = null;
    };
  });
</script>

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="modal-backdrop" onclick={onClose}>
    <div
      class="modal-card"
      bind:this={dialogEl}
      data-modal-layer="shortcuts-dialog"
      role="dialog"
      tabindex="-1"
      aria-modal="true"
      aria-labelledby="shortcuts-title"
      onclick={(event) => event.stopPropagation()}
    >
      <div class="modal-header">
        <h2 id="shortcuts-title">快捷键速查</h2>
        <button
          type="button"
          class="close-btn"
          bind:this={closeBtnEl}
          onclick={onClose}
          aria-label="关闭快捷键速查"
        >
          关闭
        </button>
      </div>

      <div class="groups">
        {#each shortcutGroups as group}
          <section class="group">
            <h3>{group.title}</h3>
            <ul>
              {#each group.items as item}
                <li>
                  <span class="desc">{item.desc}</span>
                  <kbd>{item.keys}</kbd>
                </li>
              {/each}
            </ul>
          </section>
        {/each}
      </div>
    </div>
  </div>
{/if}

<style>
  .modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: 195;
    background: rgba(15, 23, 42, 0.36);
    backdrop-filter: blur(3px);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }

  .modal-card {
    width: min(440px, 100%);
    padding: 18px 20px;
    border-radius: 13px;
    background: var(--bg-paper);
    border: 1px solid var(--border-subtle);
    box-shadow: 0 22px 54px rgba(0, 0, 0, 0.28);
    display: flex;
    flex-direction: column;
    gap: 14px;
    color: var(--text-primary);
    outline: none;
  }

  .modal-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .modal-header h2 {
    margin: 0;
    font-size: calc(15px * var(--ui-font-scale, 1));
    font-weight: 600;
  }

  .close-btn {
    height: 27px;
    padding: 0 10px;
    border-radius: 6px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-secondary);
    font-size: calc(12px * var(--ui-font-scale, 1));
    cursor: pointer;
  }

  .close-btn:hover {
    background: var(--bg-hover);
    color: var(--text-primary);
  }

  .groups {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .group h3 {
    margin: 0 0 6px;
    font-size: calc(11.5px * var(--ui-font-scale, 1));
    font-weight: 600;
    color: var(--text-muted);
    letter-spacing: 0.03em;
  }

  .group ul {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .group li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    font-size: calc(12.5px * var(--ui-font-scale, 1));
  }

  .desc {
    color: var(--text-secondary);
  }

  kbd {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: calc(11px * var(--ui-font-scale, 1));
    padding: 2px 7px;
    border-radius: 5px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    color: var(--text-primary);
    white-space: nowrap;
  }
</style>
