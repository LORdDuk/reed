import { describe, expect, it } from 'vitest';
import {
  buildReaderFontStack,
  DEFAULT_READER_PREFERENCES,
  FONT_PRESET_STACKS,
  sanitizeCustomFontName,
} from '../src/lib/typography';

describe('typography', () => {
  it('provides sane default reader preferences', () => {
    expect(DEFAULT_READER_PREFERENCES.fontSize).toBe(16);
    expect(DEFAULT_READER_PREFERENCES.readingLayout).toBe('scroll');
    expect(FONT_PRESET_STACKS.serif).toContain('Georgia');
  });

  it('sanitizes custom font names against CSS injection, control chars, and bidi overrides', () => {
    expect(sanitizeCustomFontName('  LXGW   WenKai  ')).toBe('LXGW WenKai');
    expect(sanitizeCustomFontName(`"Evil"; } body { background: red }`)).toBe(
      'Evil body background: red',
    );
    expect(sanitizeCustomFontName('Noto\u200B\u202ESans\nSC')).toBe('NotoSans SC');
    expect(sanitizeCustomFontName('A'.repeat(100))).toHaveLength(64);
  });

  it('builds font stack prepending safe custom font family only when non-empty', () => {
    expect(buildReaderFontStack('kai', '   "";\'  ')).toBe(FONT_PRESET_STACKS.kai);
    expect(buildReaderFontStack('serif', 'LXGW WenKai')).toBe(
      `"LXGW WenKai", ${FONT_PRESET_STACKS.serif}`,
    );
  });
});
