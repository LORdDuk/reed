// Pixel budgets apply to backing stores, not CSS page dimensions or text selection.
export function backingScale(width: number, height: number, dpr: number, thumbnail = false) {
  const pixels = thumbnail ? 96 * 1024 : 3 * 1024 * 1024;
  const side = thumbnail ? 768 : 4096;
  return Math.min(dpr, thumbnail ? 1.5 : 2,
    Math.sqrt(pixels / Math.max(1, width * height)), side / Math.max(1, width, height));
}

export function distantPages(
  pages: Set<number>, keep: Set<number>, current: number, limit: number,
) {
  if (pages.size <= limit) return [];
  return [...pages].filter((page) => !keep.has(page))
    .sort((a, b) => Math.abs(b - current) - Math.abs(a - current))
    .slice(0, pages.size - limit);
}

export function rememberPageText(cache: Map<number, string>, page: number, text: string, mobile: boolean) {
  const maxChars = mobile ? 512 * 1024 : 2 * 1024 * 1024;
  if (text.length > maxChars) return;
  cache.delete(page);
  cache.set(page, text);
  let chars = 0;
  for (const value of cache.values()) chars += value.length;
  for (const [key, value] of cache) {
    if (chars <= maxChars && cache.size <= (mobile ? 24 : 96)) break;
    chars -= value.length;
    cache.delete(key);
  }
}
