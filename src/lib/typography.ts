import type { FontFamilyPreset, ReaderPreferences } from './types';

export const MIN_UI_FONT_SIZE = 12;
export const MAX_UI_FONT_SIZE = 18;
export const DEFAULT_UI_FONT_SIZE = 14;

export const DEFAULT_READER_PREFERENCES: ReaderPreferences = {
  fontSize: 16,
  lineHeight: 1.85,
  contentWidth: 760,
  paragraphSpacing: 1.05,
  fontFamily: 'system',
  customFontFamily: '',
  readingLayout: 'scroll',
  paragraphIndent: false,
  cjkSpacing: false,
  chineseVariant: 'original',
  uiFontFamily: 'system',
  customUiFontFamily: '',
  uiFontSize: DEFAULT_UI_FONT_SIZE,
};

export const FONT_PRESET_STACKS: Record<FontFamilyPreset, string> = {
  system:
    "'Segoe UI', 'PingFang SC', 'Microsoft YaHei UI', -apple-system, BlinkMacSystemFont, sans-serif",
  sans: "'Inter', 'PingFang SC', 'HarmonyOS Sans SC', 'Microsoft YaHei UI', 'Noto Sans SC', sans-serif",
  serif: "'Songti SC', 'Noto Serif SC', 'Source Han Serif SC', 'STSong', Georgia, 'SimSun', serif",
  kai: "'LXGW WenKai', 'Kaiti SC', 'STKaiti', 'KaiTi', 'BiauKai', Georgia, serif",
  mono: "'Cascadia Code', 'JetBrains Mono', 'Sarasa Mono SC', Consolas, monospace",
};

const MAX_CUSTOM_FONT_CHARS = 64;
const DISALLOWED_FONT_CHARS = new Set([
  '"',
  "'",
  '\\',
  ';',
  '{',
  '}',
  '(',
  ')',
  '<',
  '>',
  '/',
  '*',
  '\0',
  '\u00AD',
  '\u061C',
  '\u200B',
  '\u200C',
  '\u200D',
  '\u200E',
  '\u200F',
  '\u202A',
  '\u202B',
  '\u202C',
  '\u202D',
  '\u202E',
  '\u2060',
  '\u2066',
  '\u2067',
  '\u2068',
  '\u2069',
  '\uFEFF',
]);

/**
 * Strip control, bidi/zero-width format characters, and CSS syntax metacharacters from a
 * user-entered font family name. Mirrors `reader_core::sanitize_custom_font_family`.
 */
export function sanitizeCustomFontName(raw: string): string {
  let out = '';
  let prevWs = false;
  let charCount = 0;

  for (const ch of raw) {
    if (DISALLOWED_FONT_CHARS.has(ch)) {
      continue;
    }
    if (/\s/.test(ch)) {
      if (out.length > 0 && !prevWs) {
        prevWs = true;
      }
      continue;
    }
    const code = ch.codePointAt(0) ?? 0;
    if (code <= 0x1f || (code >= 0x7f && code <= 0x9f)) {
      continue;
    }
    if (prevWs) {
      if (charCount + 1 >= MAX_CUSTOM_FONT_CHARS) {
        break;
      }
      out += ' ';
      charCount += 1;
      prevWs = false;
    }
    if (charCount >= MAX_CUSTOM_FONT_CHARS) {
      break;
    }
    out += ch;
    charCount += 1;
  }

  return out.trim();
}

export function buildReaderFontStack(preset: FontFamilyPreset, customFont: string): string {
  const baseStack = FONT_PRESET_STACKS[preset] ?? FONT_PRESET_STACKS.system;
  const safe = sanitizeCustomFontName(customFont);
  return safe ? `"${safe}", ${baseStack}` : baseStack;
}

export function buildUiFontStack(preset: FontFamilyPreset, customFont: string): string {
  const baseStack = FONT_PRESET_STACKS[preset] ?? FONT_PRESET_STACKS.system;
  const safe = sanitizeCustomFontName(customFont);
  return safe ? `"${safe}", ${baseStack}` : baseStack;
}

export function clampUiFontSize(value: number): number {
  if (!Number.isFinite(value)) return DEFAULT_UI_FONT_SIZE;
  return Math.round(Math.min(MAX_UI_FONT_SIZE, Math.max(MIN_UI_FONT_SIZE, value)));
}

export function buildUiFontScale(size: number): number {
  return Number((clampUiFontSize(size) / DEFAULT_UI_FONT_SIZE).toFixed(4));
}
