export const MAX_PDF_EXTRACT_PAGES = 50;

export type PdfPageRangeParseResult =
  | { ok: true; pages: number[]; label: string }
  | { ok: false; error: string };

/**
 * Mirror of `reader_core::parse_pdf_page_ranges` for instant UI validation & filename labeling.
 * Supports ASCII/CJK commas & semicolons, hyphens, en-dashes, and tildes.
 */
export function parsePdfPageRangeInput(raw: string, totalPages: number): PdfPageRangeParseResult {
  if (!Number.isFinite(totalPages) || totalPages <= 0) {
    return { ok: false, error: '当前 PDF 没有可提取的页面。' };
  }
  const trimmed = raw.trim();
  if (!trimmed) {
    return { ok: false, error: '请输入页码范围，例如 1-3, 5。' };
  }

  const seen = new Set<number>();
  const pages: number[] = [];

  for (const rawPart of trimmed.split(/[,，;；]/)) {
    const part = rawPart.trim();
    if (!part) continue;
    const normalized = part.replace(/[–—～~]/g, '-');
    if (normalized.includes('-')) {
      const pieces = normalized.split('-');
      if (pieces.length !== 2) {
        return { ok: false, error: `无效页码范围：${part}` };
      }
      const aStr = pieces[0].trim();
      const bStr = pieces[1].trim();
      if (!/^\d+$/.test(aStr) || !/^\d+$/.test(bStr)) {
        return { ok: false, error: `无效页码范围：${part}` };
      }
      const start = Number.parseInt(aStr, 10);
      const end = Number.parseInt(bStr, 10);
      if (start < 1 || end < 1 || start > end || end > totalPages) {
        return { ok: false, error: `范围 ${part} 超出有效页码（1–${totalPages}）。` };
      }
      for (let p = start; p <= end; p += 1) {
        if (!seen.has(p)) {
          if (pages.length >= MAX_PDF_EXTRACT_PAGES) {
            return { ok: false, error: `单次最多提取 ${MAX_PDF_EXTRACT_PAGES} 页。` };
          }
          seen.add(p);
          pages.push(p);
        }
      }
    } else {
      if (!/^\d+$/.test(normalized)) {
        return { ok: false, error: `无效页码：${part}` };
      }
      const page = Number.parseInt(normalized, 10);
      if (page < 1 || page > totalPages) {
        return { ok: false, error: `页码 ${page} 超出有效范围（1–${totalPages}）。` };
      }
      if (!seen.has(page)) {
        if (pages.length >= MAX_PDF_EXTRACT_PAGES) {
          return { ok: false, error: `单次最多提取 ${MAX_PDF_EXTRACT_PAGES} 页。` };
        }
        seen.add(page);
        pages.push(page);
      }
    }
  }

  if (pages.length === 0) {
    return { ok: false, error: '未解析到任何有效页码。' };
  }

  const label =
    pages.length === 1
      ? `${pages[0]}`
      : `${pages[0]}-${pages[pages.length - 1]}`;
  return { ok: true, pages, label };
}
