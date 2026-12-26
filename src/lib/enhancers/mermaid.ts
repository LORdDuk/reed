import type { EnhanceContext, RenderEnhancer } from '../renderPipeline';
import type { LightboxMedia, ThemeMode } from '../types';

type ResolvedPaletteTheme = 'light' | 'sepia' | 'dark';

let mermaidLoader: Promise<typeof import('mermaid')> | null = null;
let mermaidRenderQueue: Promise<void> = Promise.resolve();
let mermaidCounter = 0;
let scopedSvgCounter = 0;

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
        background: '#1F221F',
        primaryColor: '#262B26',
        primaryTextColor: '#E7E2D8',
        primaryBorderColor: '#4F5950',
        lineColor: '#7DB8A4',
        secondaryColor: '#1A1D1A',
        tertiaryColor: '#2C312C',
        clusterBkg: '#161916',
        clusterBorder: '#313731',
        noteBkgColor: '#2C312C',
        noteTextColor: '#E7E2D8',
        noteBorderColor: '#3C423C',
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
        background: '#F7F0DE',
        primaryColor: '#EFE6D1',
        primaryTextColor: '#302418',
        primaryBorderColor: '#C0A67A',
        lineColor: '#8C4B1F',
        secondaryColor: '#E5D8BA',
        tertiaryColor: '#F7F0DE',
        clusterBkg: '#E5D8BA',
        clusterBorder: '#C5B28B',
        noteBkgColor: '#EFE6D1',
        noteTextColor: '#302418',
        noteBorderColor: '#C0A67A',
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
      background: '#FCFBF7',
      primaryColor: '#F3F0E8',
      primaryTextColor: '#24221D',
      primaryBorderColor: '#C6BFAE',
      lineColor: '#233E38',
      secondaryColor: '#EFEAE0',
      tertiaryColor: '#FCFBF7',
      clusterBkg: '#F3F0E8',
      clusterBorder: '#DDD7C9',
      noteBkgColor: '#F3F0E8',
      noteTextColor: '#24221D',
      noteBorderColor: '#C6BFAE',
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
  if (palette === 'dark') return '#1F221F';
  if (palette === 'sepia') return '#F7F0DE';
  return '#FCFBF7';
}

const SAFE_RASTER_DATA_URI_RE = /^data:image\/(?:png|jpeg|gif|webp);base64,/i;
const ALLOWED_SVG_TAGS = new Set([
  'svg',
  'g',
  'defs',
  'symbol',
  'use',
  'title',
  'desc',
  'metadata',
  'switch',
  'path',
  'rect',
  'circle',
  'ellipse',
  'line',
  'polyline',
  'polygon',
  'text',
  'tspan',
  'textpath',
  'style',
  'marker',
  'clippath',
  'mask',
  'pattern',
  'lineargradient',
  'radialgradient',
  'stop',
  'filter',
  'fegaussianblur',
  'fedropshadow',
  'feoffset',
  'feblend',
  'fecolormatrix',
  'fecomponenttransfer',
  'fefunca',
  'fefuncr',
  'fefuncg',
  'fefuncb',
  'fecomposite',
  'feflood',
  'femerge',
  'femergenode',
  'femorphology',
  'a',
  'image',
]);
const BLOCKED_SVG_ATTRS = new Set(['srcdoc', 'formaction', 'action', 'xlink:actuate', 'actuate']);
const CSS_URL_ATTRS = new Set([
  'style',
  'fill',
  'stroke',
  'filter',
  'clip-path',
  'mask',
  'marker-start',
  'marker-mid',
  'marker-end',
  'cursor',
]);
const UNSAFE_CSS_NEEDLES = [
  '@import',
  'expression(',
  'behavior:',
  '-moz-binding',
  'javascript:',
  'vbscript:',
  'image-set(',
  '-webkit-image-set(',
];
const UNSAFE_CSS_POSITION_RE = /\bposition\s*:\s*(?:fixed|sticky)\b/i;
const VALID_SVG_SCOPE_ID_RE = /^[A-Za-z_][A-Za-z0-9_-]*$/;
const GLOBAL_CSS_ROOT_SELECTOR_RE = /^(?::root|html|body)(?:$|[\s>+~.:[#])/i;

function checkCssUrlsUnsafe(haystack: string): boolean {
  let pos = 0;
  while (pos < haystack.length) {
    const idx = haystack.indexOf('url(', pos);
    if (idx === -1) return false;
    const afterStart = idx + 4;
    const closeIdx = haystack.indexOf(')', afterStart);
    if (closeIdx === -1) return true;
    let inner = haystack.slice(afterStart, closeIdx).trim();
    if (
      (inner.startsWith('"') && inner.endsWith('"') && inner.length >= 2) ||
      (inner.startsWith("'") && inner.endsWith("'") && inner.length >= 2)
    ) {
      inner = inner.slice(1, -1).trim();
    }
    if (inner.length <= 1 || !inner.startsWith('#') || /[\\\s\u0000-\u001f\u007f]/.test(inner)) {
      return true;
    }
    pos = closeIdx + 1;
  }
  return false;
}

function stripCssComments(css: string): string | null {
  let stripped = '';
  let pos = 0;
  while (pos < css.length) {
    const start = css.indexOf('/*', pos);
    if (start === -1) {
      stripped += css.slice(pos);
      break;
    }
    stripped += css.slice(pos, start);
    const end = css.indexOf('*/', start + 2);
    if (end === -1) return null;
    pos = end + 2;
  }
  return stripped;
}

function hasUnsafeCssReference(css: string): boolean {
  const stripped = stripCssComments(css);
  if (stripped === null) return true;

  // CSS escapes (e.g. `\69 mport` or `\75 rl(`) decode to the same keywords as
  // their literal forms. Reject any backslash instead of trying to decode them.
  if (stripped.includes('\\')) return true;
  if (UNSAFE_CSS_POSITION_RE.test(stripped)) return true;
  const lowered = stripped.toLowerCase();
  if (UNSAFE_CSS_NEEDLES.some((needle) => lowered.includes(needle))) {
    return true;
  }
  return checkCssUrlsUnsafe(lowered);
}

function splitTopLevelSelectors(prelude: string): string[] | null {
  const selectors: string[] = [];
  let start = 0;
  let parenDepth = 0;
  let bracketDepth = 0;
  let quote: string | null = null;

  for (let i = 0; i < prelude.length; i += 1) {
    const ch = prelude[i];
    if (quote) {
      if (ch === quote) quote = null;
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      continue;
    }
    if (ch === '(') parenDepth += 1;
    else if (ch === ')') {
      if (parenDepth === 0) return null;
      parenDepth -= 1;
    } else if (ch === '[') bracketDepth += 1;
    else if (ch === ']') {
      if (bracketDepth === 0) return null;
      bracketDepth -= 1;
    } else if (ch === ',' && parenDepth === 0 && bracketDepth === 0) {
      selectors.push(prelude.slice(start, i).trim());
      start = i + 1;
    }
  }
  if (quote || parenDepth !== 0 || bracketDepth !== 0) return null;
  selectors.push(prelude.slice(start).trim());
  return selectors;
}

function sanitizeAndScopeMermaidCss(rawCss: string, scopeId: string): string | null {
  const stripped = stripCssComments(rawCss);
  if (stripped === null) return null;
  if (hasUnsafeCssReference(stripped)) return null;

  const escapedScope = scopeId.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const alreadyScopedRe = new RegExp(`^#${escapedScope}(?:$|[\\s>+~.:\\[#])`);

  const out: string[] = [];
  let pos = 0;
  const len = stripped.length;

  while (pos < len) {
    while (pos < len && /\s/.test(stripped[pos])) pos += 1;
    if (pos >= len) break;

    let preludeEnd = pos;
    let parenDepth = 0;
    let bracketDepth = 0;
    let quote: string | null = null;
    let foundBrace = false;
    let foundSemicolon = false;

    while (preludeEnd < len) {
      const ch = stripped[preludeEnd];
      if (quote) {
        if (ch === quote) quote = null;
        preludeEnd += 1;
        continue;
      }
      if (ch === '"' || ch === "'") {
        quote = ch;
        preludeEnd += 1;
        continue;
      }
      if (ch === '(') parenDepth += 1;
      else if (ch === ')') {
        if (parenDepth === 0) return null;
        parenDepth -= 1;
      } else if (ch === '[') bracketDepth += 1;
      else if (ch === ']') {
        if (bracketDepth === 0) return null;
        bracketDepth -= 1;
      } else if (ch === '{' && parenDepth === 0 && bracketDepth === 0) {
        foundBrace = true;
        break;
      } else if (ch === ';' && parenDepth === 0 && bracketDepth === 0) {
        foundSemicolon = true;
        break;
      } else if (ch === '}' && parenDepth === 0 && bracketDepth === 0) {
        return null;
      }
      preludeEnd += 1;
    }

    if (quote || parenDepth !== 0 || bracketDepth !== 0) return null;
    if (foundSemicolon) {
      // Drop standalone at-rules such as @charset, @import, @namespace.
      pos = preludeEnd + 1;
      continue;
    }
    if (!foundBrace) return null;

    const prelude = stripped.slice(pos, preludeEnd).trim();
    let bodyEnd = preludeEnd + 1;
    let braceDepth = 1;
    parenDepth = 0;
    bracketDepth = 0;
    quote = null;

    while (bodyEnd < len && braceDepth > 0) {
      const ch = stripped[bodyEnd];
      if (quote) {
        if (ch === quote) quote = null;
        bodyEnd += 1;
        continue;
      }
      if (ch === '"' || ch === "'") {
        quote = ch;
        bodyEnd += 1;
        continue;
      }
      if (ch === '(') parenDepth += 1;
      else if (ch === ')') {
        if (parenDepth === 0) return null;
        parenDepth -= 1;
      } else if (ch === '[') bracketDepth += 1;
      else if (ch === ']') {
        if (bracketDepth === 0) return null;
        bracketDepth -= 1;
      } else if (ch === '{' && parenDepth === 0 && bracketDepth === 0) {
        braceDepth += 1;
      } else if (ch === '}' && parenDepth === 0 && bracketDepth === 0) {
        braceDepth -= 1;
        if (braceDepth === 0) break;
      }
      bodyEnd += 1;
    }

    if (braceDepth !== 0 || quote || parenDepth !== 0 || bracketDepth !== 0) return null;
    const body = stripped.slice(preludeEnd + 1, bodyEnd).trim();
    pos = bodyEnd + 1;

    if (!prelude || !body) continue;

    if (prelude.startsWith('@')) {
      if (/^@(?:-webkit-)?keyframes\b/i.test(prelude)) {
        out.push(`${prelude}{${body}}`);
      } else if (/^@(?:media|supports|layer)\b/i.test(prelude)) {
        const inner = sanitizeAndScopeMermaidCss(body, scopeId);
        if (inner) {
          out.push(`${prelude}{${inner}}`);
        }
      }
      // Drop other at-rules (@font-face, @page, @property, etc.).
      continue;
    }

    const selectors = splitTopLevelSelectors(prelude);
    if (!selectors) return null;
    const scopedSelectors: string[] = [];
    for (const sel of selectors) {
      if (!sel || GLOBAL_CSS_ROOT_SELECTOR_RE.test(sel)) continue;
      if (alreadyScopedRe.test(sel)) {
        scopedSelectors.push(sel);
      } else {
        scopedSelectors.push(`#${scopeId} ${sel}`);
      }
    }
    if (scopedSelectors.length > 0) {
      out.push(`${scopedSelectors.join(', ')}{${body}}`);
    }
  }

  return out.length > 0 ? out.join('\n') : null;
}

function stripProcessingInstructions(node: Node): void {
  const children = Array.from(node.childNodes);
  for (const child of children) {
    if (child.nodeType === 7) {
      child.parentNode?.removeChild(child);
    } else if (child.hasChildNodes()) {
      stripProcessingInstructions(child);
    }
  }
}

function isAllowedSvgNamespace(ns: string | null): boolean {
  return ns === null || ns === 'http://www.w3.org/2000/svg';
}

function sanitizeMermaidSvgElement(svgEl: Element, scopeIdHint?: string): void {
  stripProcessingInstructions(svgEl);

  const rawExistingId = svgEl.getAttribute('id')?.trim() ?? '';
  const hasValidExistingId = VALID_SVG_SCOPE_ID_RE.test(rawExistingId);
  const scopeId = hasValidExistingId
    ? rawExistingId
    : scopeIdHint && VALID_SVG_SCOPE_ID_RE.test(scopeIdHint)
      ? scopeIdHint
      : `reed-mmd-scope-${++scopedSvgCounter}`;
  let hasSurvivingStyle = false;

  const descendants = Array.from(svgEl.querySelectorAll('*'));
  for (const el of descendants) {
    if (!el.parentNode) continue;
    const tag = el.localName.toLowerCase();
    if (!isAllowedSvgNamespace(el.namespaceURI) || !ALLOWED_SVG_TAGS.has(tag)) {
      el.remove();
      continue;
    }
    if (tag === 'style') {
      const scoped = sanitizeAndScopeMermaidCss(el.textContent ?? '', scopeId);
      if (!scoped) {
        el.remove();
      } else {
        el.textContent = scoped;
        hasSurvivingStyle = true;
      }
    }
  }

  if (hasSurvivingStyle && !hasValidExistingId) {
    svgEl.setAttribute('id', scopeId);
  }

  for (const el of [svgEl, ...Array.from(svgEl.querySelectorAll('*'))]) {
    if (!el.parentNode && el !== svgEl) continue;
    const tag = el.localName.toLowerCase();
    for (const attr of Array.from(el.attributes)) {
      const name = attr.name.toLowerCase();
      if (name.startsWith('on') || BLOCKED_SVG_ATTRS.has(name)) {
        el.removeAttribute(attr.name);
        continue;
      }
      if (name === 'href' || name === 'xlink:href' || name === 'src') {
        const rawTrimmed = attr.value.trim();
        const compact = rawTrimmed.replace(/[\u0000-\u0020\u007f]+/g, '');
        const isSafeFragment =
          compact.startsWith('#') &&
          compact.length > 1 &&
          !/[\u0000-\u001f\u007f]/.test(rawTrimmed);
        const isSafeRaster = tag === 'image' && SAFE_RASTER_DATA_URI_RE.test(compact);
        if (!isSafeFragment && !isSafeRaster) {
          el.removeAttribute(attr.name);
        }
        continue;
      }
      if (CSS_URL_ATTRS.has(name) && hasUnsafeCssReference(attr.value)) {
        el.removeAttribute(attr.name);
      }
    }
    if (tag === 'image') {
      const hasValidHref = el.hasAttribute('href') || el.hasAttribute('xlink:href');
      if (!hasValidHref) {
        el.remove();
      }
    }
  }
}

export function parseAndSanitizeMermaidSvg(svgHtml: string, scopeIdHint?: string): Element {
  const parser = new DOMParser();
  const parsed = parser.parseFromString(svgHtml, 'image/svg+xml');
  let svgEl: Element | null =
    parsed.querySelector('parsererror') === null ? parsed.documentElement : null;
  if (!svgEl || svgEl.localName.toLowerCase() !== 'svg') {
    const htmlDoc = parser.parseFromString(svgHtml, 'text/html');
    svgEl = htmlDoc.querySelector('svg');
  }
  if (!svgEl || svgEl.localName.toLowerCase() !== 'svg') {
    throw new Error('无效的 Mermaid SVG 内容');
  }
  sanitizeMermaidSvgElement(svgEl, scopeIdHint);
  return svgEl;
}

function normalizeSvgForExport(svgHtml: string, theme: ThemeMode): { svgString: string; width: number; height: number } {
  const svgEl = parseAndSanitizeMermaidSvg(svgHtml);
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
  const parsedSvg = parseAndSanitizeMermaidSvg(svg, renderId);
  const importedSvg = document.importNode(parsedSvg, true) as Element;
  canvas.appendChild(importedSvg);
  const sanitizedSvg = new XMLSerializer().serializeToString(importedSvg);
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
