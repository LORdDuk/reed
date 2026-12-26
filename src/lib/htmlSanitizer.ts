const FORBIDDEN_HTML_TAGS = new Set([
  'script',
  'iframe',
  'frame',
  'frameset',
  'object',
  'embed',
  'applet',
  'base',
  'meta',
  'link',
  'style',
  'form',
  'noscript',
  'portal',
  'fencedframe',
  'audio',
  'video',
  'source',
  'track',
]);

const BLOCKED_HTML_ATTRS = new Set(['srcdoc', 'formaction', 'action', 'xlink:actuate', 'actuate']);
const UNSAFE_HREF_SCHEME_RE = /^(?:javascript|vbscript|data|blob|file):/i;
const UNSAFE_SRC_SCHEME_RE = /^(?:javascript|vbscript|data|blob|file):/i;
const SAFE_RASTER_DATA_IMAGE_RE =
  /^data:image\/(?:png|jpe?g|gif|webp|bmp|avif);base64,[a-z0-9+/=]+$/i;
const UNSAFE_STYLE_VALUE_RE =
  /(@import|expression\s*\(|behavior\s*:|-moz-binding|javascript\s*:|vbscript\s*:|url\s*\(|image-set\s*\(|var\s*\(|\bposition\s*:\s*(?:fixed|sticky)\b)/i;

function compactUrlForSchemeCheck(raw: string): string {
  return raw.replace(/[\u0000-\u0020\u007f]+/g, '');
}

/**
 * Defense-in-depth client-side sanitizer for backend-rendered HTML prior to
 * Svelte `{@html ...}` insertion. Preserves safe reader markup such as GFM
 * disabled task-list checkboxes, `<details>`/`<summary>`, tables, code blocks,
 * internal `#reed-epub-sec:` links, `mdasset:`/`bookasset:` URLs, and raster
 * `data:image/*;base64,...` images.
 */
export function sanitizeRenderedHtml(rawHtml: string): string {
  if (!rawHtml) return '';
  if (typeof DOMParser === 'undefined') {
    return rawHtml
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;');
  }

  const parsed = new DOMParser().parseFromString(rawHtml, 'text/html');
  const elements = Array.from(parsed.body.querySelectorAll('*'));

  for (const el of elements) {
    if (!el.parentNode) continue;
    const tag = el.tagName.toLowerCase();

    if (FORBIDDEN_HTML_TAGS.has(tag)) {
      el.remove();
      continue;
    }

    if (tag === 'input') {
      const inputType = (el.getAttribute('type') ?? '').trim().toLowerCase();
      if (inputType !== 'checkbox') {
        el.remove();
        continue;
      }
      el.setAttribute('disabled', '');
      el.removeAttribute('formaction');
      el.removeAttribute('name');
      el.removeAttribute('value');
    }

    for (const attr of Array.from(el.attributes)) {
      const name = attr.name.toLowerCase();
      if (name.startsWith('on') || BLOCKED_HTML_ATTRS.has(name)) {
        el.removeAttribute(attr.name);
        continue;
      }

      if (name === 'href' || name === 'xlink:href') {
        const compact = compactUrlForSchemeCheck(attr.value);
        if (UNSAFE_HREF_SCHEME_RE.test(compact)) {
          el.removeAttribute(attr.name);
        }
        continue;
      }

      if (name === 'src') {
        const compact = compactUrlForSchemeCheck(attr.value);
        if (UNSAFE_SRC_SCHEME_RE.test(compact) && !SAFE_RASTER_DATA_IMAGE_RE.test(compact)) {
          el.removeAttribute(attr.name);
        }
        continue;
      }

      if (name === 'style') {
        const cleanedStyle = attr.value.replace(/\/\*[\s\S]*?\*\//g, '');
        if (
          attr.value.includes('\\') ||
          attr.value.includes('/*') ||
          cleanedStyle.includes('--') ||
          UNSAFE_STYLE_VALUE_RE.test(cleanedStyle)
        ) {
          el.removeAttribute(attr.name);
        }
      }
    }
  }

  return parsed.body.innerHTML;
}
