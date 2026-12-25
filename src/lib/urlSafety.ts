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

function parseIpv4(host: string): [number, number, number, number] | null {
  const parts = host.split('.');
  if (parts.length !== 4) return null;
  const octets: number[] = [];
  for (const part of parts) {
    if (!/^\d{1,3}$/.test(part)) return null;
    const n = Number(part);
    if (!Number.isInteger(n) || n < 0 || n > 255) return null;
    octets.push(n);
  }
  return [octets[0], octets[1], octets[2], octets[3]];
}

function isNonPublicIpv4([a, b, c, d]: [number, number, number, number]): boolean {
  if (a === 0 || a === 10 || a === 127) return true;
  if (a === 100 && b >= 64 && b <= 127) return true; // RFC 6598 CGNAT
  if (a === 169 && b === 254) return true; // link-local
  if (a === 172 && b >= 16 && b <= 31) return true;
  if (a === 192 && b === 168) return true;
  if (a === 192 && b === 0 && c === 2) return true; // TEST-NET-1
  if (a === 198 && b === 51 && c === 100) return true; // TEST-NET-2
  if (a === 203 && b === 0 && c === 113) return true; // TEST-NET-3
  if (a >= 224 && a <= 239) return true; // multicast
  if (a === 255 && b === 255 && c === 255 && d === 255) return true; // broadcast
  return false;
}

function parseIpv6Groups(raw: string): number[] | null {
  let addr = raw;
  if (addr.startsWith('[') && addr.endsWith(']')) {
    addr = addr.slice(1, -1);
  }
  if (!addr) return null;

  // Handle optional embedded dotted-quad IPv4 tail (e.g. ::ffff:127.0.0.1).
  let tailGroups: number[] = [];
  const lastColon = addr.lastIndexOf(':');
  if (lastColon !== -1 && addr.slice(lastColon + 1).includes('.')) {
    const v4 = parseIpv4(addr.slice(lastColon + 1));
    if (!v4) return null;
    tailGroups = [(v4[0] << 8) | v4[1], (v4[2] << 8) | v4[3]];
    addr = addr.slice(0, lastColon);
    if (!addr.endsWith(':')) {
      addr += ':';
    }
    if (addr === ':') {
      addr = '::';
    }
  }

  const dblParts = addr.split('::');
  if (dblParts.length > 2) return null;

  const parseSide = (side: string): number[] | null => {
    if (!side) return [];
    const tokens = side.split(':');
    const out: number[] = [];
    for (const tok of tokens) {
      if (!/^[0-9a-fA-F]{1,4}$/.test(tok)) return null;
      out.push(Number.parseInt(tok, 16));
    }
    return out;
  };

  if (dblParts.length === 2) {
    const left = parseSide(dblParts[0]);
    const rightRaw = dblParts[1].endsWith(':') ? dblParts[1].slice(0, -1) : dblParts[1];
    const right = parseSide(rightRaw);
    if (!left || !right) return null;
    const missing = 8 - (left.length + right.length + tailGroups.length);
    if (missing < 0) return null;
    return [...left, ...new Array<number>(missing).fill(0), ...right, ...tailGroups];
  }

  const cleanFull = addr.endsWith(':') ? addr.slice(0, -1) : addr;
  const full = parseSide(cleanFull);
  if (!full || full.length + tailGroups.length !== 8) return null;
  return [...full, ...tailGroups];
}

function isNonPublicIpv6(host: string): boolean {
  const g = parseIpv6Groups(host);
  if (!g) return true; // Fail closed on unrecognized bracketed/colon IPv6 literals.

  const firstFiveZero = g[0] === 0 && g[1] === 0 && g[2] === 0 && g[3] === 0 && g[4] === 0;
  if (firstFiveZero && g[5] === 0xffff) {
    return isNonPublicIpv4([g[6] >> 8, g[6] & 0xff, g[7] >> 8, g[7] & 0xff]);
  }
  if (firstFiveZero && g[5] === 0) {
    // Covers ::, ::1, and deprecated IPv4-compatible ::w.x.y.z.
    return true;
  }
  if ((g[0] & 0xfe00) === 0xfc00) return true; // ULA fc00::/7
  if ((g[0] & 0xffc0) === 0xfe80) return true; // link-local fe80::/10
  if ((g[0] & 0xffc0) === 0xfec0) return true; // deprecated site-local
  if ((g[0] & 0xff00) === 0xff00) return true; // multicast ff00::/8
  return false;
}

function isBlockedExternalHost(host: string): boolean {
  if (!host || INTERNAL_HOSTS.has(host)) return true;
  if (
    host === 'localhost' ||
    host === 'localhost.localdomain' ||
    host.endsWith('.localhost') ||
    host.endsWith('.local')
  ) {
    return true;
  }
  if (host.startsWith('[') || host.includes(':')) {
    return isNonPublicIpv6(host);
  }
  const v4 = parseIpv4(host);
  if (v4) {
    return isNonPublicIpv4(v4);
  }
  return false;
}

export function validateSafeExternalUrl(rawHref: string): string | null {
  // Rust bounds the raw IPC value before trimming so leading/trailing whitespace
  // cannot bypass the URL length cap. Both lengths are UTF-8 bytes.
  if (utf8ByteLength(rawHref) > MAX_EXTERNAL_URL_BYTES) return null;
  const trimmed = trimEdgeWhitespace(rawHref);
  if (!trimmed || utf8ByteLength(trimmed) > MAX_EXTERNAL_URL_BYTES) return null;
  if (INVALID_URL_CHAR_RE.test(trimmed)) return null;
  if (!/^(https?:\/\/|mailto:)/i.test(trimmed)) return null;

  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
      // Rust requires an explicit `//` authority after the scheme: `http:host`,
      // `http:/host`, and `http:///host` must not be reinterpreted by URL parsers.
      const schemeSep = trimmed.indexOf('://');
      const authorityHead = schemeSep === -1 ? '' : trimmed.slice(schemeSep + 3);
      if (!authorityHead || authorityHead.startsWith('/') || authorityHead.startsWith('\\')) {
        return null;
      }
      const host = parsed.hostname.toLowerCase().replace(/\.+$/, '');
      if (isBlockedExternalHost(host)) return null;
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

export function validateReleaseExternalUrl(rawHref: string): string | null {
  const safe = validateSafeExternalUrl(rawHref);
  if (!safe) return null;
  try {
    const parsed = new URL(safe);
    if (parsed.protocol !== 'https:') return null;
    if (parsed.hostname.toLowerCase().replace(/\.+$/, '') !== 'github.com') return null;
    if (!parsed.pathname.toLowerCase().startsWith('/lordduk/reed/releases/')) return null;
    return safe;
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
