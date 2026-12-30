import { describe, expect, it } from 'vitest';
import {
  annotationSection, captureLocator, checkpointSection, fallbackRatio, findParagraph, indexHeadings, mapAnnotations,
  paragraphBlocks, paragraphOffset, pdfPageTop, pdfTarget,
} from '../src/lib/reader/readingAnchor';
import { backingScale, distantPages, rememberPageText } from '../src/lib/reader/pdfWindow';
import { applyChineseVariantToElement } from '../src/lib/chineseVariant';
import { applyAnnotationHighlights } from '../src/lib/annotations';
import { checkpointToReadingPosition } from '../src/lib/navigationHistory';
import type { Annotation, DocumentSectionInfo, ReadingPosition } from '../src/lib/types';

function chapter(index = 1, ids = ['a', 'b', 'c']): DocumentSectionInfo {
  return { index, sectionIds: ids, total: ids.length, hasNext: true, hasPrev: true, title: '章' };
}

function position(index: number, offset: number): ReadingPosition {
  return { sectionIndex: index, scrollTop: 12, scrollRatio: 0.4, updatedAt: 1,
    pageOffsetRatio: offset, activeHeadingId: null };
}

const cases = Array.from({ length: 12 }, (_, i) => i);
describe('阅读定位矩阵', () => {
  it.each(cases)('PDF 变更页高和缩放后恢复同页及页内偏移 #%i', (i) => {
    const number = [1, 2, 157, 401][i % 4];
    const fraction = [0, .24, .63][Math.floor(i / 4)];
    const saved = position(number - 1, fraction);
    const target = pdfTarget(JSON.parse(JSON.stringify(saved)), 401);
    const height = 960 + i * 63;
    const top = (number - 1) * (height + 12);
    const y = pdfPageTop(top, height, target.offset, top + height - 300);
    expect(target.page).toBe(number);
    expect(Math.floor(y / (height + 12)) + 1).toBe(number);
    expect((y - top) / height).toBeCloseTo(fraction, 2);
  });

  for (const format of ['EPUB', 'TXT']) {
    it.each(cases)(format + ' 改字号、插段、重排和分栏后恢复原段 #%i', (i) => {
      const viewport = document.createElement('div');
      const article = document.createElement('article');
      viewport.append(article);
      const paged = i >= 6;
      const line = 2 + i;
      const rows = Array.from({ length: 19 }, (_, j) => j === line || j === 17
        ? '重逢于雨夜。' : '这是段落 ' + j);
      const render = (lines: string[], size: number) => {
        article.innerHTML = lines.map((line) => format === 'EPUB'
          ? '<p><em>' + line + '</em></p>' : '<p class="txt-para">' + line + '</p>').join('');
        const blocks = paragraphBlocks(article);
        blocks.forEach((block, index) => {
          block.getBoundingClientRect = () => paged
            ? new DOMRect(index * size, 0, size - 10, 100)
            : new DOMRect(0, index * size - viewport.scrollTop, 320, size);
        });
        return blocks;
      };
      const original = render(rows, 100);
      viewport.scrollTop = paged ? 0 : line * 100 + 20;
      const locator = captureLocator(original, viewport,
        paged ? { track: article, index: line, stride: 100 } : null, chapter(), line / 18)!;
      expect(locator.sectionId).toBe('b');
      expect(locator.exact).toBe('重逢于雨夜。');
      const persisted = JSON.parse(JSON.stringify(locator));
      const inserted = i % 3;
      const size = 140 + i * 3;
      const after = render([...Array(inserted).fill('新增内容'), ...rows], size);
      const match = findParagraph(after, persisted);
      expect(match).toBe(after[line + inserted]);
      const restored = paragraphOffset(match!, persisted, viewport,
        paged ? { track: article, index: 0, stride: size } : null);
      expect(paged ? restored : Math.floor(restored / size)).toBe(line + inserted);
      expect(annotationSection({ ...locator, sourceLine: 1 }, chapter(2, ['x','a','b']))).toBe(2);
    });
  }
});

it('uses whole-book progress for a deleted chapter and keeps legacy local ratios', () => {
  const saved = position(8, 0);
  expect(fallbackRatio(saved, chapter())).toBe(.4);
  saved.locator = { sectionId: 'lost', exact: '旧段', prefix: '', suffix: '', offsetRatio: .3, bookRatio: .8 };
  expect(fallbackRatio(saved, chapter(2))).toBeCloseTo(.4);
  expect(fallbackRatio(saved, null)).toBe(.8);
  expect(checkpointSection(saved, chapter())).toBe(2);
  expect(checkpointSection(saved, chapter(0, ['lost', 'a', 'b']))).toBe(0);
  expect(pdfTarget(saved, 3)).toMatchObject({ usePage: false, missing: true, page: 2 });
  expect(pdfPageTop(0, 40, NaN, 90)).toBe(0);
  expect(pdfPageTop(80, 40, 1, 90)).toBe(90);
  expect(checkpointToReadingPosition({ path: '/book', ...saved, sectionIndex: 8, headingId: null }).locator).toEqual(saved.locator);
});

it('keeps ambiguous quotes and lost chapters pending without changing original notes', () => {
  const article = document.createElement('article');
  article.innerHTML = '<p data-sourcepos="1:1-1:2">重复</p><p>重复</p>';
  const note: Annotation = { id: 'n', color: 'blue', note: '', createdAt: 1, updatedAt: 1,
    anchor: { sectionId: 'b', sectionIndex: 1, sourceLine: 1, prefix: '', suffix: '', exact: '重复' } };
  for (const ids of [['x', 'b'], ['b', 'b'], ['a','c']]) {
    const remapped = mapAnnotations([note], chapter(1, ids));
    const result = applyAnnotationHighlights(article, remapped, 1, null);
    expect(result.orphanedIds.has('n')).toBe(true);
    expect(result.rangeMap.size).toBe(0);
  }
  expect(note.anchor.sectionIndex).toBe(1);
  expect(findParagraph(paragraphBlocks(article), { ...note.anchor, bookRatio: .4, offsetRatio: 0 })).toBeNull();
});

it('bounds backing pixels and evicts distant PDF pages and oversized text', () => {
  for (const thumb of [true, false]) {
    const scale = backingScale(1200, 9000, 3, thumb);
    expect(Math.floor(1200 * scale) * Math.floor(9000 * scale)).toBeLessThanOrEqual(thumb ? 96 * 1024 : 3 * 1024 * 1024);
    expect(9000 * scale).toBeLessThanOrEqual(thumb ? 768 : 4096);
  }
  const cache = new Map<number, string>();
  const loaded = new Set<number>();
  for (let i = 1; i <= 200; i++) {
    loaded.add(i);
    for (const page of distantPages(loaded, new Set([i - 1, i]), i, 4)) loaded.delete(page);
    rememberPageText(cache, i, '正文'.repeat(20000), true);
  }
  expect([...loaded]).toEqual([197, 198, 199, 200]);
  expect(cache.size).toBeLessThanOrEqual(13);
  expect(cache.has(200)).toBe(true);
  expect(cache.has(1)).toBe(false);
});

it.each([false, true])('skips collapsed rows in layout lookup without hiding them from direct jumps, paged=%s', (paged) => {
  const article = document.createElement('article');
  const viewport = document.createElement('div');
  article.innerHTML = '<p>首段</p><details><summary>折叠</summary><p>隐藏甲</p><p>隐藏乙</p></details><p>第四段</p>';
  const blocks = paragraphBlocks(article);
  let offset = 0;
  const pages = paged ? { track: article, stride: 100, index: 0 } : null;
  blocks.forEach((el, i) => {
    el.getBoundingClientRect = () => {
      const step = i === 0 ? 0 : 100;
      if (i === 1 || i === 2) return new DOMRect();
      return paged ? new DOMRect(step, 0, 98, 50) : new DOMRect(0, step - offset, 300, 100);
    };
  });
  const first = captureLocator(blocks, viewport, pages, null, 0);
  expect(first?.exact).toBe('首段');
  expect(findParagraph(blocks, { ...first!, exact: '隐藏乙' })).toBe(blocks[2]);
  if (pages) pages.index = 1;
  offset = 105;
  expect(captureLocator(blocks, viewport, pages, null, .5)?.exact).toBe('第四段');
});

it('bounds repeated geometry reads in long chapters with a collapsed middle', () => {
  const viewport = document.createElement('div');
  let reads = 0;
  const blocks = Array.from({ length: 4096 }, (_, i) => {
    const el = document.createElement('p');
    el.textContent = '行' + i;
    el.getBoundingClientRect = () => {
      reads++;
      return i >= 1024 && i < 3072 ? new DOMRect() : new DOMRect(0, i * 20 - viewport.scrollTop, 300, 20);
    };
    return el;
  });
  captureLocator(blocks, viewport, null, null, 0);
  reads = 0;
  for (let i = 1; i <= 20; i++) {
    viewport.scrollTop = i * 20;
    expect(captureLocator(blocks, viewport, null, null, 0)?.exact).toBe('行' + i);
  }
  expect(reads).toBeLessThan(20 * 24);
});

it('restores quotes stored before variant conversion used canonical text and refuses ties', () => {
  const article = document.createElement('article');
  article.innerHTML = '<p>前文</p><p>发现<em>目标</em></p><p>后文</p>';
  applyChineseVariantToElement(article, 'traditional');
  const blocks = paragraphBlocks(article);
  const old = { exact: '發現目標', prefix: '', suffix: '', offsetRatio: 0, bookRatio: 0 };
  expect(blocks[1].textContent).toBe(old.exact);
  expect(findParagraph(blocks, old)).toBe(blocks[1]);
  expect(findParagraph(blocks, { ...old, exact: '发现目标' })).toBe(blocks[1]);
  expect(findParagraph([...blocks, blocks[1]], old)).toBeNull();
});

it.each([false, true])('indexes section headings once and skips collapsed headings (paged=%s)', paged => {
  const article = document.createElement('article');
  const toc = Array.from({ length: 512 }, (_, i) => ({
    id: 'h' + i, title: '标题' + i, line: i + 1, sectionIndex: i === 511 ? 4 : 3, level: 2,
  }));
  let reads = 0;
  let expanded = false;
  for (const [i, item] of toc.entries()) {
    const heading = document.createElement('h2');
    heading.innerHTML = '<a id="' + item.id + '"></a>' + item.title;
    heading.getBoundingClientRect = () => {
      reads++;
      if (!expanded && i >= 100 && i < 300) return new DOMRect();
      return paged ? new DOMRect(i * 50, 0, 40, 30) : new DOMRect(0, i * 50, 40, 30);
    };
    article.appendChild(heading);
  }
  const index = indexHeadings(article, toc, 3);
  expect(index.resolve('标题6')).toBe(index.resolve('h6'));
  expect(index.at(250 * 50, paged)).toBe('h99');
  reads = 0;
  for (let i = 400; i < 410; i++) expect(index.at(i * 50, paged)).toBe('h' + i);
  expect(reads).toBeLessThan(120);
  expect(index.at(511 * 50, paged)).toBe('h510');
  expanded = true;
  index.invalidate();
  expect(index.at(250 * 50, paged)).toBe('h250');
});
