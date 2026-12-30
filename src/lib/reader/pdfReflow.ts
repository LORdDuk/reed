// Preserve PDF content-stream order. Sorting by y would silently interleave columns.
type Fragment = { str: string; transform: number[]; width: number; height: number; dir?: string };
export type ReflowResult = { paragraphs: string[] } | { reason: string };
const complex = { reason: '页面可能包含多栏、表格或公式，已保留原版' };
const empty = { reason: '未提取到足够文字，扫描件请使用原版' };
const cjk = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u;

function joinText(left: string, right: string, spaced: boolean) {
  return left + (spaced && left && !cjk.test(left.slice(-1) + right[0]) ? ' ' : '') + right;
}

export function reflowText(items: (Fragment | { type: string })[], rotation = 0): ReflowResult {
  if (rotation % 360 || items.length > 12000) return complex;
  const rows: { x: number; y: number; end: number; h: number; text: string; gaps: number }[] = [];
  let length = 0;
  let whitespace = false;
  for (const item of items) {
    if (!('str' in item)) continue;
    const text = item.str.trim();
    if (!text) {
      whitespace ||= item.str.length > 0;
      continue;
    }
    length += text.length;
    if (length > 80000 || item.dir && item.dir !== 'ltr' ||
        /[\uFFFD\uE000-\uF8FF\u2200-\u22FF]|(?:[=^±×÷]|[+*/]\s*\d)|\t|\s{4,}/u.test(text)) return complex;
    const [a, b, c, d, x, y] = item.transform;
    const h = item.height;
    const end = x + item.width;
    if (![a,b,c,d,x,y,h,end].every(Number.isFinite) || h <= 0 || a <= 0 || d <= 0 ||
        Math.abs(b) > h * .05 || Math.abs(c) > h * .3 || end < x) return complex;
    const row = rows.at(-1);
    const dy = row ? row.y - y : 0;
    if (row && Math.abs(dy) <= Math.min(row.h,h) * .22) {
      const gap = (x - row.end) / h;
      if (gap < -.35 || gap > 1.5 || (gap > .75 && ++row.gaps > 1)) return complex;
      row.text = joinText(row.text, text, whitespace || gap > .1 || /^\s/.test(item.str));
      row.end = end;
    } else {
      if (row && (dy < Math.min(row.h, h) * .6 || x > row.end + h * 3)) return complex;
      rows.push({ x, y, end, h, text, gaps: 0 });
    }
    whitespace = /\s$/.test(item.str);
  }
  if (length < 12) return empty;
  if (rows.filter(r => r.gaps).length >= 2) return complex;
  const paragraphs: string[] = [];
  let paragraph = '';
  for (const [i, row] of rows.entries()) {
    const prev = rows[i - 1];
    if (prev && (prev.y - row.y > 1.8 * Math.max(prev.h, row.h) ||
        row.x - prev.x > row.h || Math.abs(row.h - prev.h) > row.h * .25 ||
        /[。！？!?：:.”」』]$/.test(prev.text))) {
      paragraphs.push(paragraph);
      paragraph = '';
    }
    paragraph = joinText(paragraph, row.text, !paragraph.endsWith('-'));
  }
  if (paragraph) paragraphs.push(paragraph);
  return { paragraphs };
}
