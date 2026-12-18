import type { EnhanceContext, RenderEnhancer } from '../renderPipeline';

let katexLoader: Promise<typeof import('katex')> | null = null;

function loadKatex(): Promise<typeof import('katex')> {
  if (!katexLoader) {
    katexLoader = Promise.all([
      import('katex'),
      import('katex/dist/katex.min.css'),
    ])
      .then(([mod]) => mod)
      .catch((err) => {
        katexLoader = null;
        throw err;
      });
  }
  return katexLoader;
}

export const mathEnhancer: RenderEnhancer = {
  id: 'reed-katex-math',
  async enhance(container: HTMLElement, _doc, ctx: EnhanceContext): Promise<void> {
    const mathNodes = Array.from(container.querySelectorAll<HTMLElement>('[data-math-style]'));
    if (mathNodes.length === 0) return;

    const katexModule = await loadKatex();
    if (ctx.isCancelled()) return;

    const katex = katexModule.default ?? katexModule;

    for (const node of mathNodes) {
      if (ctx.isCancelled()) return;
      if (node.dataset.mathRendered === '1') continue;

      const tex = node.textContent ?? '';
      const displayMode = node.dataset.mathStyle === 'display';

      let target: HTMLElement = node;
      const parentPre = node.tagName === 'CODE' ? node.parentElement : null;

      if (parentPre && parentPre.tagName === 'PRE') {
        const block = document.createElement('div');
        block.className = 'reed-math-block';
        const sourcepos = parentPre.getAttribute('data-sourcepos') ?? node.getAttribute('data-sourcepos');
        if (sourcepos) {
          block.setAttribute('data-sourcepos', sourcepos);
        }
        block.setAttribute('data-math-style', 'display');
        parentPre.replaceWith(block);
        target = block;
      } else if (displayMode) {
        node.classList.add('reed-math-block');
      } else {
        node.classList.add('reed-math-inline');
      }

      try {
        katex.render(tex, target, {
          displayMode,
          throwOnError: false,
          strict: 'ignore',
          trust: false,
          maxSize: 100,
          maxExpand: 1000,
        });
      } catch {
        target.textContent = tex;
      }
      target.dataset.mathRendered = '1';
    }
  },
};
