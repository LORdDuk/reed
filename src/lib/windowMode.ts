import type { TransparencyMode, WindowModeSnapshot } from './types';

export const MIN_BACKGROUND_OPACITY = 0;
export const MAX_BACKGROUND_OPACITY = 95;
export const MIN_FULL_OPACITY = 15;
export const MAX_FULL_OPACITY = 95;
export const LOW_BG_OPACITY_HALO_THRESHOLD = 45;

export const DEFAULT_WINDOW_MODE: WindowModeSnapshot = {
  borderless: false,
  transparencyMode: 'off',
  backgroundOpacity: 25,
  fullOpacity: 65,
  textHalo: true,
  alwaysOnTop: false,
  windowLocked: false,
  clickThroughOnWindowLock: true,
  globalHotkeyActive: false,
};

export function clampBackgroundOpacity(value: number): number {
  if (!Number.isFinite(value)) return DEFAULT_WINDOW_MODE.backgroundOpacity;
  return Math.round(Math.min(MAX_BACKGROUND_OPACITY, Math.max(MIN_BACKGROUND_OPACITY, value)));
}

export function clampFullOpacity(value: number): number {
  if (!Number.isFinite(value)) return DEFAULT_WINDOW_MODE.fullOpacity;
  return Math.round(Math.min(MAX_FULL_OPACITY, Math.max(MIN_FULL_OPACITY, value)));
}

export function shouldEnableLowBgTextHalo(mode: WindowModeSnapshot): boolean {
  return (
    mode.transparencyMode === 'background' &&
    mode.textHalo &&
    mode.backgroundOpacity < LOW_BG_OPACITY_HALO_THRESHOLD
  );
}

export function hasActiveWindowMode(mode: WindowModeSnapshot): boolean {
  return (
    mode.borderless ||
    mode.transparencyMode !== 'off' ||
    mode.alwaysOnTop ||
    mode.windowLocked
  );
}

export function sanitizeWindowModeSnapshot(raw: unknown): WindowModeSnapshot {
  if (!raw || typeof raw !== 'object') {
    return { ...DEFAULT_WINDOW_MODE };
  }
  const rec = raw as Record<string, unknown>;
  const modeVal = rec.transparencyMode;
  const transparencyMode: TransparencyMode =
    modeVal === 'background' || modeVal === 'full' || modeVal === 'off' ? modeVal : 'off';
  return {
    borderless: rec.borderless === true,
    transparencyMode,
    backgroundOpacity: clampBackgroundOpacity(
      typeof rec.backgroundOpacity === 'number'
        ? rec.backgroundOpacity
        : DEFAULT_WINDOW_MODE.backgroundOpacity,
    ),
    fullOpacity: clampFullOpacity(
      typeof rec.fullOpacity === 'number' ? rec.fullOpacity : DEFAULT_WINDOW_MODE.fullOpacity,
    ),
    textHalo: rec.textHalo !== false,
    alwaysOnTop: rec.alwaysOnTop === true,
    windowLocked: rec.windowLocked === true,
    clickThroughOnWindowLock: rec.clickThroughOnWindowLock !== false,
    globalHotkeyActive: rec.globalHotkeyActive === true,
  };
}

export function resolveEffectiveMobileMode(
  hostIsMobile: boolean,
  borderless: boolean,
  detectedViewportMobile: boolean,
): boolean {
  if (hostIsMobile) return true;
  if (borderless) return false;
  return detectedViewportMobile;
}
