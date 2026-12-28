// Mirrors reader_core::path_compare_key for absolute paths returned by the host.
// Android and Unix paths preserve case even in a desktop WebView.
export function normalizePathKey(path: string): string {
  const normalized = path.replace(/\\/g, '/').replace(/^\/\/\?\/unc\//i, '//').replace(/^\/\/\?\//, '');
  const key = normalized === '/' || /^[a-z]:\/$/i.test(normalized)
    ? normalized
    : normalized.replace(/\/+$/, '');
  return /^(?:[a-z]:\/|\/\/)/i.test(key) ? key.toLowerCase() : key;
}

export function sameDocumentPath(a?: string | null, b?: string | null): boolean {
  return !!a && !!b && normalizePathKey(a) === normalizePathKey(b);
}
