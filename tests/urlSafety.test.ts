import { describe, expect, it } from 'vitest';
import { extractExternalUrlLabel, validateSafeExternalUrl } from '../src/lib/urlSafety';

describe('urlSafety', () => {
  it('allows standard https, http, and mailto URLs', () => {
    expect(validateSafeExternalUrl('https://github.com/LORdDuk/reed')).toBe(
      'https://github.com/LORdDuk/reed',
    );
    expect(validateSafeExternalUrl('http://example.com/path?a=1')).toBe(
      'http://example.com/path?a=1',
    );
    expect(validateSafeExternalUrl('mailto:reader@example.com')).toBe(
      'mailto:reader@example.com',
    );
  });

  it('rejects internal custom protocol hosts including trailing-dot bypasses', () => {
    expect(validateSafeExternalUrl('http://mdasset.localhost/image.png')).toBeNull();
    expect(validateSafeExternalUrl('https://mdasset.localhost./image.png')).toBeNull();
    expect(validateSafeExternalUrl('http://bookasset.localhost/ch1.png')).toBeNull();
    expect(validateSafeExternalUrl('https://pdfdoc.localhost./doc.pdf')).toBeNull();
    expect(validateSafeExternalUrl('https://tauri.localhost/index.html')).toBeNull();
  });

  it('allows single quotes inside RFC 3986 URLs and rejects overly long URLs', () => {
    expect(validateSafeExternalUrl("https://en.wikipedia.org/wiki/O'Brien")).toBe(
      "https://en.wikipedia.org/wiki/O'Brien",
    );
    expect(validateSafeExternalUrl('javascript:alert(1)')).toBeNull();
    expect(validateSafeExternalUrl('data:text/html,<script>alert(1)</script>')).toBeNull();
    expect(validateSafeExternalUrl('file:///C:/Windows/System32/calc.exe')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a b')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/' + 'a'.repeat(4100))).toBeNull();
    expect(validateSafeExternalUrl('mailto:   ')).toBeNull();
  });

  it('extracts readable labels for links', () => {
    expect(extractExternalUrlLabel('https://github.com/LORdDuk/reed')).toBe('github.com');
    expect(extractExternalUrlLabel('mailto:hi@example.com')).toBe('hi@example.com');
    expect(extractExternalUrlLabel('not a url')).toBe('not a url');
  });

  it('strips only Unicode White_Space at the edges like Rust str::trim (incl. NEL)', () => {
    expect(validateSafeExternalUrl('\u00a0https://example.com/\u3000')).toBe(
      'https://example.com/',
    );
    // U+0085 NEL is White_Space in Rust (and therefore trimmed) but not in JS trim().
    expect(validateSafeExternalUrl('\u0085https://example.com/\u0085')).toBe(
      'https://example.com/',
    );
    expect(validateSafeExternalUrl('\u2028\u202fhttps://example.com/a\u205f')).toBe(
      'https://example.com/a',
    );
    // U+FEFF is not White_Space in Rust: it is kept, so it cannot precede the scheme.
    expect(validateSafeExternalUrl('\ufeffhttps://example.com/')).toBeNull();
  });

  it('rejects interior Unicode whitespace and C0/C1/DEL control characters', () => {
    expect(validateSafeExternalUrl('https://example.com/a\u00a0b')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u1680b')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u2000b')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u200ab')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u2028b')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u2029b')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u202fb')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u205fb')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u3000b')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u0085b')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u0080b')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u009fb')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u007fb')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a\u0000b')).toBeNull();
    expect(validateSafeExternalUrl('mailto:a\u00a0b@example.com')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a"b')).toBeNull();
    expect(validateSafeExternalUrl('https://example.com/a<b')).toBeNull();
  });

  it('matches Rust semantics for format characters that are neither White_Space nor Cc', () => {
    // U+200B (zero-width space) is Cf, not White_Space/Cc: Rust lets it through.
    expect(validateSafeExternalUrl('https://example.com/a\u200bb')).toBe(
      'https://example.com/a\u200bb',
    );
    // U+FEFF inside the path is likewise Cf and preserved (JS trim() would drop it).
    expect(validateSafeExternalUrl('https://example.com/a\ufeffb')).toBe(
      'https://example.com/a\ufeffb',
    );
  });

  it('enforces the 4096 limit in UTF-8 bytes like Rust str::len', () => {
    const prefix = 'https://example.com/';
    expect(new TextEncoder().encode(prefix).length).toBe(20);
    expect(validateSafeExternalUrl(prefix + 'a'.repeat(4096 - 20))).toBe(
      prefix + 'a'.repeat(4096 - 20),
    );
    expect(validateSafeExternalUrl(prefix + 'a'.repeat(4096 - 20 + 1))).toBeNull();
    // 1100 emoji = 2200 UTF-16 code units but 4400 UTF-8 bytes.
    const emojiUrl = prefix + '\u{1f600}'.repeat(1100);
    expect(emojiUrl.length).toBeLessThan(4096);
    expect(validateSafeExternalUrl(emojiUrl)).toBeNull();
  });
});
