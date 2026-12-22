import { describe, expect, it } from 'vitest';
import {
  buildReaderFontStack,
  buildUiFontScale,
  buildUiFontStack,
  clampUiFontSize,
  DEFAULT_READER_PREFERENCES,
  DEFAULT_UI_FONT_SIZE,
  FONT_PRESET_STACKS,
  MAX_UI_FONT_SIZE,
  MIN_UI_FONT_SIZE,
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
    expect(buildUiFontStack('sans', '   ')).toBe(FONT_PRESET_STACKS.sans);
    expect(buildUiFontStack('system', 'MiSans')).toBe(`"MiSans", ${FONT_PRESET_STACKS.system}`);
    expect(clampUiFontSize(8)).toBe(MIN_UI_FONT_SIZE);
    expect(clampUiFontSize(26)).toBe(MAX_UI_FONT_SIZE);
    expect(clampUiFontSize(Number.NaN)).toBe(DEFAULT_UI_FONT_SIZE);
    expect(buildUiFontScale(14)).toBe(1);
    expect(buildUiFontScale(12)).toBeCloseTo(12 / 14, 4);
    expect(buildUiFontScale(18)).toBeCloseTo(18 / 14, 4);
  });
});
