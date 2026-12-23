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
});
