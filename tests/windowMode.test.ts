import { describe, expect, it } from 'vitest';
import {
  DEFAULT_WINDOW_MODE,
  clampBackgroundOpacity,
  clampFullOpacity,
  hasActiveWindowMode,
  resolveEffectiveMobileMode,
  sanitizeWindowModeSnapshot,
  shouldEnableLowBgTextHalo,
} from '../src/lib/windowMode';

describe('windowMode helpers', () => {
  it('clamps background and full opacity bounds safely', () => {
    expect(clampBackgroundOpacity(-10)).toBe(0);
    expect(clampBackgroundOpacity(0)).toBe(0);
    expect(clampBackgroundOpacity(42.6)).toBe(43);
    expect(clampBackgroundOpacity(120)).toBe(95);
    expect(clampBackgroundOpacity(Number.NaN)).toBe(DEFAULT_WINDOW_MODE.backgroundOpacity);

    expect(clampFullOpacity(0)).toBe(15);
    expect(clampFullOpacity(14)).toBe(15);
    expect(clampFullOpacity(65.2)).toBe(65);
    expect(clampFullOpacity(150)).toBe(95);
    expect(clampFullOpacity(Number.POSITIVE_INFINITY)).toBe(DEFAULT_WINDOW_MODE.fullOpacity);
  });

  it('enables low-opacity text halo only in background transparency below threshold', () => {
    expect(
      shouldEnableLowBgTextHalo({
        ...DEFAULT_WINDOW_MODE,
        transparencyMode: 'background',
        backgroundOpacity: 25,
        textHalo: true,
      }),
    ).toBe(true);

    expect(
      shouldEnableLowBgTextHalo({
        ...DEFAULT_WINDOW_MODE,
        transparencyMode: 'background',
        backgroundOpacity: 45,
        textHalo: true,
      }),
    ).toBe(false);

    expect(
      shouldEnableLowBgTextHalo({
        ...DEFAULT_WINDOW_MODE,
        transparencyMode: 'background',
        backgroundOpacity: 10,
        textHalo: false,
      }),
    ).toBe(false);

    expect(
      shouldEnableLowBgTextHalo({
        ...DEFAULT_WINDOW_MODE,
        transparencyMode: 'full',
        fullOpacity: 20,
        textHalo: true,
      }),
    ).toBe(false);
  });

  it('prevents narrow desktop borderless windows from entering mobile mode', () => {
    expect(resolveEffectiveMobileMode(false, false, true)).toBe(true);
    expect(resolveEffectiveMobileMode(false, true, true)).toBe(false);
    expect(resolveEffectiveMobileMode(true, true, false)).toBe(true);
    expect(resolveEffectiveMobileMode(false, false, false)).toBe(false);
  });

  it('computes active badge states accurately', () => {
    expect(hasActiveWindowMode(DEFAULT_WINDOW_MODE)).toBe(false);

    expect(hasActiveWindowMode({ ...DEFAULT_WINDOW_MODE, alwaysOnTop: true })).toBe(true);
    expect(hasActiveWindowMode({ ...DEFAULT_WINDOW_MODE, transparencyMode: 'full' })).toBe(true);
    expect(hasActiveWindowMode({ ...DEFAULT_WINDOW_MODE, borderless: true })).toBe(true);
    expect(hasActiveWindowMode({ ...DEFAULT_WINDOW_MODE, windowLocked: true })).toBe(true);
  });

  it('sanitizes untrusted snapshots from IPC events', () => {
    expect(sanitizeWindowModeSnapshot(null)).toEqual(DEFAULT_WINDOW_MODE);
    expect(
      sanitizeWindowModeSnapshot({
        borderless: true,
        transparencyMode: 'invalid',
        backgroundOpacity: 500,
        fullOpacity: 2,
        textHalo: false,
        alwaysOnTop: true,
        windowLocked: false,
        clickThroughOnWindowLock: false,
        globalHotkeyActive: true,
      }),
    ).toEqual({
      borderless: true,
      transparencyMode: 'off',
      backgroundOpacity: 95,
      fullOpacity: 15,
      textHalo: false,
      alwaysOnTop: true,
      windowLocked: false,
      clickThroughOnWindowLock: false,
      globalHotkeyActive: true,
    });
  });
});
