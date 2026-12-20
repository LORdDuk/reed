import type { EnhanceContext, RenderEnhancer } from '../renderPipeline';
import type { LightboxMedia, ThemeMode } from '../types';

type ResolvedPaletteTheme = 'light' | 'sepia' | 'dark';

let mermaidLoader: Promise<typeof import('mermaid')> | null = null;
let mermaidRenderQueue: Promise<void> = Promise.resolve();
let mermaidCounter = 0;

function loadMermaid(): Promise<typeof import('mermaid')> {
  if (!mermaidLoader) {
    mermaidLoader = import('mermaid').catch((err) => {
      mermaidLoader = null;
      throw err;
    });
  }
  return mermaidLoader;
}

function enqueueMermaidTask<T>(task: () => Promise<T>): Promise<T> {
  const next = mermaidRenderQueue.then(task, task);
  mermaidRenderQueue = next.then(
    () => undefined,
    () => undefined,
  );
  return next;
}

function resolvePaletteTheme(theme: ThemeMode): ResolvedPaletteTheme {
  if (theme === 'system') {
    const prefersDark =
      typeof window !== 'undefined' &&
      typeof window.matchMedia === 'function' &&
      window.matchMedia('(prefers-color-scheme: dark)').matches;
    return prefersDark ? 'dark' : 'light';
  }
  return theme;
}

function buildMermaidConfig(theme: ThemeMode) {
  const palette = resolvePaletteTheme(theme);
  const fontFamily = "'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', sans-serif";

  if (palette === 'dark') {
    return {
      startOnLoad: false,
      securityLevel: 'strict' as const,
      fontFamily,
      theme: 'dark' as const,
      themeVariables: {
        background: '#1B1C1F',
        primaryColor: '#232830',
        primaryTextColor: '#DDDAD2',
        primaryBorderColor: '#4A5568',
        lineColor: '#8AAEDB',
        secondaryColor: '#1E2228',
        tertiaryColor: '#24262B',
        clusterBkg: '#18191C',
        clusterBorder: '#373A42',
        noteBkgColor: '#24262B',
        noteTextColor: '#DDDAD2',
        noteBorderColor: '#373A42',
        fontFamily,
      },
    };
  }

  if (palette === 'sepia') {
    return {
      startOnLoad: false,
      securityLevel: 'strict' as const,
      fontFamily,
      theme: 'base' as const,
      themeVariables: {
        background: '#F7F1E3',
        primaryColor: '#EFE7D4',
        primaryTextColor: '#31261B',
        primaryBorderColor: '#C4AC84',
        lineColor: '#944E1E',
        secondaryColor: '#EDE4CE',
        tertiaryColor: '#F7F1E3',
        clusterBkg: '#EDE4CE',
        clusterBorder: '#C9B99A',
        noteBkgColor: '#EFE7D4',
        noteTextColor: '#31261B',
        noteBorderColor: '#C4AC84',
        fontFamily,
      },
    };
  }

  return {
    startOnLoad: false,
    securityLevel: 'strict' as const,
    fontFamily,
    theme: 'base' as const,
    themeVariables: {
      background: '#FCFBF8',
      primaryColor: '#F2F1EC',
      primaryTextColor: '#292923',
      primaryBorderColor: '#CFCBC0',
      lineColor: '#2F5E9E',
      secondaryColor: '#ECEBE5',
      tertiaryColor: '#FCFBF8',
      clusterBkg: '#F2F1EC',
      clusterBorder: '#DEDAD0',
      noteBkgColor: '#F3F1EA',
      noteTextColor: '#292923',
      noteBorderColor: '#CFCBC0',
      fontFamily,
    },
  };
}

function cleanupMermaidOrphans(renderId: string) {
  for (const orphanId of [renderId, `d${renderId}`]) {
    const el = document.getElementById(orphanId);
    if (el && el.closest('article.md-prose') === null) {
      el.remove();
    }
  }
}

function createRenderedDiagramBlock(
  renderId: string,
  source: string,
  svg: string,
  sourcepos: string | null,
  onInspectMedia?: (media: LightboxMedia) => void,
): HTMLDivElement {
  const wrapper = document.createElement('div');
  wrapper.className = 'reed-mermaid-block';
  wrapper.dataset.mermaidSource = source;
  if (sourcepos) {
    wrapper.setAttribute('data-sourcepos', sourcepos);
  }

  const toolbar = document.createElement('div');
  toolbar.className = 'reed-mermaid-toolbar';

  const label = document.createElement('span');
  label.className = 'reed-mermaid-label';
  label.textContent = 'Mermaid';

  const inspectBtn = document.createElement('button');
  inspectBtn.type = 'button';
  inspectBtn.className = 'reed-mermaid-zoom-btn';
  inspectBtn.textContent = '放大查看';
  inspectBtn.setAttribute('aria-label', '放大查看 Mermaid 图表');

  toolbar.append(label, inspectBtn);

  const canvas = document.createElement('div');
  canvas.className = 'reed-mermaid-canvas';
  canvas.innerHTML = svg;

  const lightboxSvg = svg.replaceAll(renderId, `${renderId}-lb`);
  const triggerInspect = () => {
    onInspectMedia?.({ kind: 'svg', svgHtml: lightboxSvg, title: 'Mermaid 图表' });
  };
  inspectBtn.addEventListener('click', (e) => {
    e.stopPropagation();
    triggerInspect();
  });
  canvas.addEventListener('click', (event) => {
    if ((event.target as Element | null)?.closest('a')) return;
    event.stopPropagation();
    triggerInspect();
  });

  wrapper.append(toolbar, canvas);
  return wrapper;
}

export async function rerenderMermaidForTheme(
  container: HTMLElement,
  theme: ThemeMode,
  isCancelled: () => boolean,
  onInspectMedia?: (media: LightboxMedia) => void,
): Promise<void> {
  return enqueueMermaidTask(async () => {
    if (isCancelled()) return;
    const blocks = Array.from(
      container.querySelectorAll<HTMLElement>('.reed-mermaid-block[data-mermaid-source]'),
    );
    if (blocks.length === 0) return;

    const mod = await loadMermaid();
    if (isCancelled()) return;
    const mermaid = mod.default;
    mermaid.initialize(buildMermaidConfig(theme));

    for (const block of blocks) {
      if (isCancelled()) return;
      const source = block.dataset.mermaidSource;
      if (!source) continue;

      const renderId = `reed-mmd-${++mermaidCounter}`;
      try {
        const { svg } = await mermaid.render(renderId, source);
        if (isCancelled()) {
          cleanupMermaidOrphans(renderId);
          return;
        }
        const sourcepos = block.getAttribute('data-sourcepos');
        const nextBlock = createRenderedDiagramBlock(
          renderId,
          source,
          svg,
          sourcepos,
          onInspectMedia,
        );
        block.replaceWith(nextBlock);
      } catch {
        cleanupMermaidOrphans(renderId);
      }
    }
  });
}

export const mermaidEnhancer: RenderEnhancer = {
  id: 'reed-mermaid-diagrams',
  async enhance(container: HTMLElement, _doc, ctx: EnhanceContext): Promise<void> {
    return enqueueMermaidTask(async () => {
      if (ctx.isCancelled()) return;
      const codeNodes = Array.from(
        container.querySelectorAll<HTMLElement>('pre > code.language-mermaid'),
      );
      if (codeNodes.length === 0) return;

      const mod = await loadMermaid();
      if (ctx.isCancelled()) return;
      const mermaid = mod.default;
      mermaid.initialize(buildMermaidConfig(ctx.theme));

      for (const codeEl of codeNodes) {
        if (ctx.isCancelled()) return;
        const preEl = codeEl.parentElement;
        if (!preEl || preEl.tagName !== 'PRE') continue;
        if (preEl.closest('.reed-mermaid-fallback')) continue;

        const source = codeEl.textContent ?? '';
        if (!source.trim()) continue;

        const renderId = `reed-mmd-${++mermaidCounter}`;
        try {
          const { svg } = await mermaid.render(renderId, source);
          if (ctx.isCancelled()) {
            cleanupMermaidOrphans(renderId);
            return;
          }
          const sourcepos =
            preEl.getAttribute('data-sourcepos') ?? codeEl.getAttribute('data-sourcepos');
          const renderedBlock = createRenderedDiagramBlock(
            renderId,
            source,
            svg,
            sourcepos,
            ctx.onInspectMedia,
          );
          preEl.replaceWith(renderedBlock);
        } catch (err) {
          cleanupMermaidOrphans(renderId);
          if (ctx.isCancelled()) return;

          const fallbackWrap = document.createElement('div');
          fallbackWrap.className = 'reed-mermaid-fallback';

          const banner = document.createElement('div');
          banner.className = 'reed-mermaid-error-banner';
          const reason = err instanceof Error ? err.message : String(err);
          banner.textContent = `Mermaid 渲染失败，已回退源码：${reason}`;

          preEl.replaceWith(fallbackWrap);
          fallbackWrap.append(banner, preEl);
        }
      }
    });
  },
};
