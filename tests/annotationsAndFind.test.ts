import { describe, expect, it } from 'vitest';
import {
  buildArticleTextIndex,
  HIGHLIGHT_COLORS,
  parseSourcePos,
  resolveAnnotationRange,
} from '../src/lib/annotations';
import { exportSvgDocument } from '../src/lib/enhancers/mermaid';
import {
  collectTextRanges,
  hasCssHighlights,
  MAX_FIND_MATCHES,
  openAncestorDetails,
  wrapMatchIndex,
} from '../src/lib/findInDocument';
import type { Annotation } from '../src/lib/types';

function makeAnnotation(overrides: Partial<Annotation['anchor']>): Annotation {
  return {
    id: 'ann-1',
    color: 'yellow',
    note: '',
    createdAt: 1,
    updatedAt: 1,
    anchor: {
      exact: 'target',
      prefix: '',
      suffix: '',
      sourceLine: 1,
      sectionIndex: null,
      headingId: null,
      headingTitle: null,
      ...overrides,
    },
  };
}

describe('annotations & findInDocument helpers', () => {
  it('defines four highlight colors and parses comrak data-sourcepos spans', () => {
    expect(HIGHLIGHT_COLORS.map((c) => c.id)).toEqual(['yellow', 'green', 'blue', 'pink']);

    const el = document.createElement('p');
    el.setAttribute('data-sourcepos', '12:1-15:24');
    expect(parseSourcePos(el)).toEqual({ startLine: 12, endLine: 15 });

    el.setAttribute('data-sourcepos', '7:3-7:9');
    expect(parseSourcePos(el)).toEqual({ startLine: 7, endLine: 7 });

    el.setAttribute('data-sourcepos', 'bad-value');
    expect(parseSourcePos(el)).toBeNull();
    expect(parseSourcePos(null)).toBeNull();
  });

  it('wraps find match indices deterministically across boundaries', () => {
    expect(MAX_FIND_MATCHES).toBe(2000);
    expect(typeof hasCssHighlights()).toBe('boolean');
    expect(wrapMatchIndex(0, 1, 0)).toBe(-1);
    expect(wrapMatchIndex(-1, 1, 5)).toBe(0);
    expect(wrapMatchIndex(-1, -1, 5)).toBe(4);
    expect(wrapMatchIndex(4, 1, 5)).toBe(0);
    expect(wrapMatchIndex(0, -1, 5)).toBe(4);
    expect(wrapMatchIndex(2, 1, 5)).toBe(3);
  });

  it('collects text ranges accurately across inline nodes, blocks, skipped UI, and Turkish İ', () => {
    const article = document.createElement('article');
    article.innerHTML = `
      <p>Hello <strong>Reed</strong> reader</p>
      <p>Another reed line</p>
      <div class="reed-code-header">reed header skipped</div>
      <span aria-hidden="true">reed hidden skipped</span>
      <p>First</p><p>Second</p>
      <p>İstanbul index test</p>
    `;
    document.body.appendChild(article);

    const insensitive = collectTextRanges(article, 'reed', false);
    expect(insensitive.map((r) => r.toString())).toEqual(['Reed', 'reed']);

    const sensitive = collectTextRanges(article, 'Reed', true);
    expect(sensitive.map((r) => r.toString())).toEqual(['Reed']);

    // Must not match across block boundaries (<p>First</p><p>Second</p>).
    expect(collectTextRanges(article, 'FirstSecond', false)).toHaveLength(0);

    // Length-expanding lowercase character (İ -> i\u0307) must not throw IndexSizeError.
    expect(() => collectTextRanges(article, 'index', false)).not.toThrow();
    const turkishMatches = collectTextRanges(article, 'index', false);
    expect(turkishMatches.map((r) => r.toString())).toEqual(['index']);
  });

  it('resolves exact annotation ranges, disambiguates duplicate quotes, and detects orphans', () => {
    const article = document.createElement('article');
    article.innerHTML = `
      <p data-sourcepos="1:1-1:20">Alpha key phrase omega.</p>
      <p data-sourcepos="3:1-3:20">Beta key phrase gamma.</p>
    `;
    document.body.appendChild(article);

    const index = buildArticleTextIndex(article);
    const second = resolveAnnotationRange(
      index,
      makeAnnotation({
        exact: 'key phrase',
        prefix: 'Beta ',
        suffix: ' gamma.',
        sourceLine: 3,
      }),
      null,
    );
    expect(second).not.toBeNull();
    expect(second?.toString()).toBe('key phrase');
    const containerText = second?.startContainer.textContent ?? '';
    expect(containerText).toContain('Beta');

    const orphan = resolveAnnotationRange(
      index,
      makeAnnotation({ exact: 'removed sentence from previous draft' }),
      null,
    );
    expect(orphan).toBeNull();
  });

  it('opens collapsed ancestor details elements when jumping to nested matches', () => {
    const details = document.createElement('details');
    const summary = document.createElement('summary');
    summary.textContent = 'More';
    const inner = document.createElement('p');
    inner.textContent = 'Hidden match';
    details.append(summary, inner);
    document.body.appendChild(details);

    expect(details.open).toBe(false);
    openAncestorDetails(inner);
    expect(details.open).toBe(true);
  });

  it('exports Mermaid SVG with xmlns, themed background rect, and HTML fallback parsing', () => {
    const validSvg = `<svg viewBox="0 0 200 100"><g><text>Reed</text></g></svg>`;
    const lightOut = exportSvgDocument(validSvg, 'light');
    expect(lightOut.startsWith('<?xml version="1.0" encoding="UTF-8"?>')).toBe(true);
    expect(lightOut).toContain('xmlns="http://www.w3.org/2000/svg"');
    expect(lightOut).toContain('fill="#FCFBF8"');

    const sepiaOut = exportSvgDocument(validSvg, 'sepia');
    expect(sepiaOut).toContain('fill="#F7F1E3"');

    const darkOut = exportSvgDocument(validSvg, 'dark');
    expect(darkOut).toContain('fill="#1B1C1F"');

    // Unescaped HTML-like entity (&nbsp;) fails XML parser and should fall back to text/html parser.
    const htmlFallbackSvg = `<svg viewBox="0 0 120 60"><text>A&nbsp;B</text></svg>`;
    const fallbackOut = exportSvgDocument(htmlFallbackSvg, 'light');
    expect(fallbackOut).toContain('<svg');
    expect(fallbackOut).toContain('xmlns="http://www.w3.org/2000/svg"');

    // Strips active scripts, event handlers, and non-raster/external <image> references.
    const unsafeSvg = `<svg viewBox="0 0 100 100" onload="alert(1)"><script>alert(1)</script><image href="https://evil.example/a.png"/><image href="data:image/png;base64,iVBORw0KGgo="/><a href="javascript:alert(1)"><text>x</text></a></svg>`;
    const safeOut = exportSvgDocument(unsafeSvg, 'light');
    expect(safeOut).not.toContain('<script');
    expect(safeOut).not.toContain('onload=');
    expect(safeOut).not.toContain('evil.example');
    expect(safeOut).not.toContain('javascript:');
    expect(safeOut).toContain('data:image/png;base64,iVBORw0KGgo=');
  });
});
