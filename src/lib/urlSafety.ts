const INTERNAL_HOSTS = new Set([
  'mdasset.localhost',
  'bookasset.localhost',
  'pdfdoc.localhost',
  'tauri.localhost',
]);

const MAX_EXTERNAL_URL_BYTES = 4096;

// Mirrors Rust `str::trim()`: only Unicode White_Space is stripped from the edges.
// (JS `String.prototype.trim` would additionally strip U+FEFF, which Rust keeps.)
const EDGE_WHITESPACE_RE = /^\p{White_Space}+|\p{White_Space}+$/gu;

// Mirrors Rust `char::is_whitespace() || char::is_control()` plus the explicit
// `" \ < >` set from `validate_external_url`:
//   * `\p{White_Space}` == Rust `char::is_whitespace()` (includes U+0085, U+00A0,
//     U+1680, U+2000–U+200A, U+2028/2029, U+202F, U+205F, U+3000).
//   * `\p{Cc}` == Rust `char::is_control()` (C0 U+0000–U+001F, DEL U+007F and C1
//     U+0080–U+009F). Format characters such as U+200B (zero-width space) and
//     U+FEFF are neither White_Space nor Cc in Rust, so they are not rejected here.
const INVALID_URL_CHAR_RE = /[\p{White_Space}\p{Cc}"\\<>]/u;

function trimEdgeWhitespace(value: string): string {
  return value.replace(EDGE_WHITESPACE_RE, '');
}

function utf8ByteLength(value: string): number {
  return new TextEncoder().encode(value).length;
}

export function validateSafeExternalUrl(rawHref: string): string | null {
  const trimmed = trimEdgeWhitespace(rawHref);
  // Rust compares `trimmed.len()` (UTF-8 bytes), not UTF-16 code units.
  if (!trimmed || utf8ByteLength(trimmed) > MAX_EXTERNAL_URL_BYTES) return null;
  if (INVALID_URL_CHAR_RE.test(trimmed)) return null;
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
