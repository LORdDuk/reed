const INTERNAL_HOSTS = new Set([
  'mdasset.localhost',
  'bookasset.localhost',
  'pdfdoc.localhost',
  'tauri.localhost',
]);

export function validateSafeExternalUrl(rawHref: string): string | null {
  const trimmed = rawHref.trim();
  if (!trimmed || trimmed.length > 4096) return null;
  if (/[\u0000-\u0020\u007f"\\<>]/.test(trimmed)) return null;
  if (!/^(https?:\/\/|mailto:)/i.test(trimmed)) return null;

  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
      const host = parsed.hostname.toLowerCase().replace(/\.+$/, '');
      if (!host || INTERNAL_HOSTS.has(host)) return null;
      return trimmed;
    }
    if (parsed.protocol === 'mailto:') {
      if (!parsed.pathname.trim()) return null;
      return trimmed;
    }
    return null;
  } catch {
    return null;
  }
}

export function extractExternalUrlLabel(rawUrl: string): string {
  try {
    const parsed = new URL(rawUrl);
    if (parsed.protocol === 'mailto:') {
      return parsed.pathname;
    }
    return parsed.hostname;
  } catch {
    return rawUrl;
  }
}
