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

function resolvePaperBg(theme: ThemeMode): string {
  const palette = resolvePaletteTheme(theme);
  if (palette === 'dark') return '#1B1C1F';
  if (palette === 'sepia') return '#F7F1E3';
  return '#FCFBF8';
}

const SAFE_RASTER_DATA_URI_RE = /^data:image\/(?:png|jpeg|gif|webp);base64,/i;
const FORBIDDEN_SVG_TAGS = new Set(['script', 'foreignobject', 'iframe', 'object', 'embed', 'applet']);

function sanitizeMermaidSvgElement(svgEl: Element): void {
  const descendants = Array.from(svgEl.querySelectorAll('*'));
  for (const el of descendants) {
    if (!el.isConnected) continue;
    const tag = el.localName.toLowerCase();
    if (FORBIDDEN_SVG_TAGS.has(tag)) {
      el.remove();
      continue;
    }
    if (tag === 'image') {
      const rawHref = el.getAttribute('href') ?? el.getAttribute('xlink:href') ?? '';
      const compactHref = rawHref.replace(/[\u0000-\u0020\u007f]+/g, '');
      if (!SAFE_RASTER_DATA_URI_RE.test(compactHref)) {
        el.remove();
        continue;
      }
    }
  }

  for (const el of [svgEl, ...Array.from(svgEl.querySelectorAll('*'))]) {
    for (const attr of Array.from(el.attributes)) {
      const name = attr.name.toLowerCase();
      if (name.startsWith('on')) {
        el.removeAttribute(attr.name);
        continue;
      }
      if (name === 'href' || name === 'xlink:href' || name === 'src') {
        const compact = attr.value.replace(/[\u0000-\u0020\u007f]+/g, '').toLowerCase();
        if (compact.startsWith('#')) continue;
        if (SAFE_RASTER_DATA_URI_RE.test(compact)) continue;
        if (
          compact.startsWith('javascript:') ||
          compact.startsWith('vbscript:') ||
          compact.startsWith('data:text/html') ||
          compact.startsWith('data:image/svg') ||
          compact.startsWith('http:') ||
          compact.startsWith('https:') ||
          compact.startsWith('//')
        ) {
          el.removeAttribute(attr.name);
        }
      }
    }
  }
}

function normalizeSvgForExport(svgHtml: string, theme: ThemeMode): { svgString: string; width: number; height: number } {
  const parser = new DOMParser();
  const parsed = parser.parseFromString(svgHtml, 'image/svg+xml');
  let svgEl = parsed.querySelector('parsererror') === null ? parsed.querySelector('svg') : null;
  if (!svgEl) {
    const htmlDoc = parser.parseFromString(svgHtml, 'text/html');
    svgEl = htmlDoc.querySelector('svg');
  }
  if (!svgEl) {
    throw new Error('无效的 Mermaid SVG 内容');
  }
  sanitizeMermaidSvgElement(svgEl);
  svgEl.setAttribute('xmlns', 'http://www.w3.org/2000/svg');
  svgEl.setAttribute('xmlns:xlink', 'http://www.w3.org/1999/xlink');

  let width = 800;
  let height = 500;
  let vbX = 0;
  let vbY = 0;
  const viewBox = svgEl.getAttribute('viewBox');
  if (viewBox) {
    const parts = viewBox.trim().split(/[\s,]+/).map(Number);
    if (
      parts.length === 4 &&
      Number.isFinite(parts[0]) &&
      Number.isFinite(parts[1]) &&
      Number.isFinite(parts[2]) &&
      Number.isFinite(parts[3]) &&
      parts[2] > 0 &&
      parts[3] > 0
    ) {
      vbX = parts[0];
      vbY = parts[1];
      width = Math.ceil(parts[2]);
      height = Math.ceil(parts[3]);
    }
  } else {
    const attrW = Number.parseFloat(svgEl.getAttribute('width') ?? '');
    const attrH = Number.parseFloat(svgEl.getAttribute('height') ?? '');
    if (Number.isFinite(attrW) && attrW > 0) width = Math.ceil(attrW);
    if (Number.isFinite(attrH) && attrH > 0) height = Math.ceil(attrH);
  }

  svgEl.setAttribute('width', String(width));
  svgEl.setAttribute('height', String(height));
  svgEl.removeAttribute('style');

  const bgRect = svgEl.ownerDocument.createElementNS('http://www.w3.org/2000/svg', 'rect');
  bgRect.setAttribute('x', String(vbX));
  bgRect.setAttribute('y', String(vbY));
  bgRect.setAttribute('width', String(width));
  bgRect.setAttribute('height', String(height));
  bgRect.setAttribute('fill', resolvePaperBg(theme));
  svgEl.insertBefore(bgRect, svgEl.firstChild);

  const serializer = new XMLSerializer();
  return { svgString: serializer.serializeToString(svgEl), width, height };
}

export function exportSvgDocument(svgHtml: string, theme: ThemeMode): string {
  const { svgString } = normalizeSvgForExport(svgHtml, theme);
  return `<?xml version="1.0" encoding="UTF-8"?>\n${svgString}`;
}

export function computePngExportScale(width: number, height: number, scale = 2, maxDim = 4096): number {
  return Math.max(0.05, Math.min(scale, maxDim / Math.max(1, Math.max(width, height))));
}

function rasterizeSvgToPngBase64(svgString: string, width: number, height: number, theme: ThemeMode): Promise<string> {
  const clampedScale = computePngExportScale(width, height);
  const outW = Math.max(1, Math.round(width * clampedScale));
  const outH = Math.max(1, Math.round(height * clampedScale));

  return new Promise<string>((resolve, reject) => {
    const blob = new Blob([svgString], { type: 'image/svg+xml;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const img = new Image();
    img.onload = () => {
      try {
        const canvas = document.createElement('canvas');
        canvas.width = outW;
        canvas.height = outH;
        const ctx = canvas.getContext('2d');
        if (!ctx) {
          throw new Error('无法创建 2D 画布上下文');
        }
        ctx.fillStyle = resolvePaperBg(theme);
        ctx.fillRect(0, 0, outW, outH);
        ctx.drawImage(img, 0, 0, outW, outH);
        const dataUrl = canvas.toDataURL('image/png');
        const prefix = 'data:image/png;base64,';
        if (!dataUrl.startsWith(prefix)) {
          throw new Error('PNG 编码失败');
        }
        resolve(dataUrl.slice(prefix.length));
      } catch (err) {
        reject(err);
      } finally {
        URL.revokeObjectURL(url);
      }
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      reject(new Error('SVG 图像加载失败，无法导出 PNG'));
    };
    img.src = url;
  });
}

export async function exportMermaidToPngBase64(
  svgHtml: string,
  _source: string | null | undefined,
  theme: ThemeMode,
): Promise<string> {
  // Mermaid 13 renders pure SVG (no <foreignObject>), so direct rasterization is safe and untainted.
  const normalized = normalizeSvgForExport(svgHtml, theme);
  return rasterizeSvgToPngBase64(normalized.svgString, normalized.width, normalized.height, theme);
}

function createRenderedDiagramBlock(
  renderId: string,
  source: string,
  svg: string,
  sourcepos: string | null,
  onInspectMedia?: (media: LightboxMedia, element?: Element | null) => void,
  onExportMermaid?: (format: 'svg' | 'png', svgHtml: string, source: string) => void,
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

  const actions = document.createElement('div');
  actions.className = 'reed-mermaid-actions';

  const canvas = document.createElement('div');
  canvas.className = 'reed-mermaid-canvas';
  canvas.innerHTML = svg;
  const renderedSvg = canvas.querySelector('svg');
  if (renderedSvg) {
    sanitizeMermaidSvgElement(renderedSvg);
  }
  const sanitizedSvg = renderedSvg ? renderedSvg.outerHTML : svg;
  const lightboxSvg = sanitizedSvg.replaceAll(renderId, `${renderId}-lb`);

  if (onExportMermaid) {
    const svgBtn = document.createElement('button');
    svgBtn.type = 'button';
    svgBtn.className = 'reed-mermaid-zoom-btn';
    svgBtn.textContent = '导出 SVG';
    svgBtn.setAttribute('aria-label', '导出 Mermaid 图表为 SVG');
    svgBtn.addEventListener('click', (e) => {
      e.stopPropagation();
      onExportMermaid('svg', lightboxSvg, source);
    });

    const pngBtn = document.createElement('button');
    pngBtn.type = 'button';
    pngBtn.className = 'reed-mermaid-zoom-btn';
    pngBtn.textContent = '导出 PNG';
    pngBtn.setAttribute('aria-label', '导出 Mermaid 图表为 PNG');
    pngBtn.addEventListener('click', (e) => {
      e.stopPropagation();
      onExportMermaid('png', lightboxSvg, source);
    });

    actions.append(svgBtn, pngBtn);
  }

  const inspectBtn = document.createElement('button');
  inspectBtn.type = 'button';
  inspectBtn.className = 'reed-mermaid-zoom-btn';
  inspectBtn.textContent = '放大查看';
  inspectBtn.setAttribute('aria-label', '放大查看 Mermaid 图表');

  actions.append(inspectBtn);
  toolbar.append(label, actions);

  const triggerInspect = () => {
    onInspectMedia?.({ kind: 'svg', svgHtml: lightboxSvg, title: 'Mermaid 图表', source }, wrapper);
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
  onInspectMedia?: (media: LightboxMedia, element?: Element | null) => void,
  onExportMermaid?: (format: 'svg' | 'png', svgHtml: string, source: string) => void,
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
          onExportMermaid,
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
            ctx.onExportMermaid,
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
