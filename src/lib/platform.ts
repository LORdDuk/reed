export const MOBILE_VIEWPORT_BREAKPOINT = 640;

export const SWIPE_MIN_DISTANCE_PX = 56;
export const SWIPE_AXIS_RATIO = 1.5;
export const SWIPE_MAX_DURATION_MS = 650;

export type TapZoneMode = 'standard' | 'left-handed' | 'swipe-only';
export type TapZoneAction = 'prev' | 'center' | 'next' | null;
export type PageTurnMode = 'none' | 'slide' | 'cover';
export type CbzReadingMode = 'vertical-strip' | 'paged-ltr' | 'paged-rtl';

export interface MobileReaderPrefs {
  pageTurnMode: PageTurnMode;
  showReadingStatus: boolean;
  tapZoneMode: TapZoneMode;
  keepScreenOn: boolean;
  immersiveReading: boolean;
  volumeKeyPaging: boolean;
  screenBrightness: number | null;
  edgeBrightnessGesture: boolean;
  cbzReadingMode: CbzReadingMode;
}

export const DEFAULT_MOBILE_READER_PREFS: MobileReaderPrefs = {
  pageTurnMode: 'slide',
  showReadingStatus: true,
  tapZoneMode: 'standard',
  keepScreenOn: true,
  immersiveReading: true,
  volumeKeyPaging: false,
  screenBrightness: null,
  edgeBrightnessGesture: true,
  cbzReadingMode: 'vertical-strip',
};

const MOBILE_PREFS_STORAGE_KEY = 'reed.mobileReaderPrefs.v1';

export function detectMobileMode(hostIsMobile: boolean, viewportWidth: number): boolean {
  if (hostIsMobile) return true;
  return (
    Number.isFinite(viewportWidth) &&
    viewportWidth > 0 &&
    viewportWidth <= MOBILE_VIEWPORT_BREAKPOINT
  );
}

export function classifyHorizontalSwipe(
  dx: number,
  dy: number,
  durationMs: number,
): 'next' | 'prev' | null {
  if (!Number.isFinite(dx) || !Number.isFinite(dy) || !Number.isFinite(durationMs)) {
    return null;
  }
  if (durationMs < 0 || durationMs > SWIPE_MAX_DURATION_MS) {
    return null;
  }
  const absX = Math.abs(dx);
  const absY = Math.abs(dy);
  if (absX < SWIPE_MIN_DISTANCE_PX || absX < absY * SWIPE_AXIS_RATIO) {
    return null;
  }
  return dx < 0 ? 'next' : 'prev';
}

export function isCenterTapZone(
  clientX: number,
  clientY: number,
  viewportW: number,
  viewportH: number,
): boolean {
  if (
    !Number.isFinite(clientX) ||
    !Number.isFinite(clientY) ||
    !Number.isFinite(viewportW) ||
    !Number.isFinite(viewportH) ||
    viewportW <= 0 ||
    viewportH <= 0
  ) {
    return false;
  }
  const rx = clientX / viewportW;
  const ry = clientY / viewportH;
  return rx >= 0.25 && rx <= 0.75 && ry >= 0.2 && ry <= 0.8;
}

export function classifyTapZone(
  clientX: number,
  clientY: number,
  viewportW: number,
  viewportH: number,
  mode: TapZoneMode = 'standard',
): TapZoneAction {
  if (
    !Number.isFinite(clientX) ||
    !Number.isFinite(clientY) ||
    !Number.isFinite(viewportW) ||
    !Number.isFinite(viewportH) ||
    viewportW <= 0 ||
    viewportH <= 0
  ) {
    return null;
  }
  const rx = clientX / viewportW;
  const ry = clientY / viewportH;

  if (rx >= 0.3 && rx <= 0.7 && ry >= 0.18 && ry <= 0.82) {
    return 'center';
  }
  if (mode === 'swipe-only') {
    return null;
  }
  if (rx < 0.3) {
    return mode === 'left-handed' ? 'next' : 'prev';
  }
  if (rx > 0.7) {
    return 'next';
  }
  return null;
}

export function clampPinchScale(
  initialScale: number,
  startDist: number,
  currentDist: number,
  min = 0.5,
  max = 3.0,
): number {
  if (
    !Number.isFinite(initialScale) ||
    !Number.isFinite(startDist) ||
    !Number.isFinite(currentDist) ||
    startDist <= 0 ||
    currentDist <= 0
  ) {
    return Math.min(max, Math.max(min, Number.isFinite(initialScale) ? initialScale : 1));
  }
  const raw = initialScale * (currentDist / startDist);
  return Math.round(Math.min(max, Math.max(min, raw)) * 100) / 100;
}

export function isLeftEdgeBrightnessZone(clientX: number, viewportW: number): boolean {
  if (!Number.isFinite(clientX) || !Number.isFinite(viewportW) || viewportW <= 0) {
    return false;
  }
  return clientX >= 0 && clientX / viewportW <= 0.16;
}

export function computeEdgeBrightness(
  startBrightness: number,
  dy: number,
  viewportH: number,
): number {
  const base = Number.isFinite(startBrightness) ? Math.min(1, Math.max(0.05, startBrightness)) : 0.6;
  if (!Number.isFinite(dy) || !Number.isFinite(viewportH) || viewportH <= 0) {
    return Math.round(base * 100) / 100;
  }
  // Dragging upward (negative dy) increases brightness.
  const delta = -dy / Math.max(200, viewportH * 0.65);
  return Math.round(Math.min(1, Math.max(0.05, base + delta)) * 100) / 100;
}

export function loadMobileReaderPrefs(): MobileReaderPrefs {
  try {
    if (typeof window === 'undefined' || !window.localStorage) {
      return { ...DEFAULT_MOBILE_READER_PREFS };
    }
    const raw = window.localStorage.getItem(MOBILE_PREFS_STORAGE_KEY);
    if (!raw) return { ...DEFAULT_MOBILE_READER_PREFS };
    const parsed = JSON.parse(raw) as Partial<MobileReaderPrefs>;
    const tapZoneMode: TapZoneMode =
      parsed.tapZoneMode === 'left-handed' || parsed.tapZoneMode === 'swipe-only'
        ? parsed.tapZoneMode
        : 'standard';
    const cbzReadingMode: CbzReadingMode =
      parsed.cbzReadingMode === 'paged-ltr' || parsed.cbzReadingMode === 'paged-rtl'
        ? parsed.cbzReadingMode
        : 'vertical-strip';
    const screenBrightness =
      typeof parsed.screenBrightness === 'number' && Number.isFinite(parsed.screenBrightness)
        ? Math.round(Math.min(1, Math.max(0.05, parsed.screenBrightness)) * 100) / 100
        : null;
    return {
      pageTurnMode: parsed.pageTurnMode === 'none' || parsed.pageTurnMode === 'cover'
        ? parsed.pageTurnMode : DEFAULT_MOBILE_READER_PREFS.pageTurnMode,
      showReadingStatus: typeof parsed.showReadingStatus === 'boolean'
        ? parsed.showReadingStatus : DEFAULT_MOBILE_READER_PREFS.showReadingStatus,
      tapZoneMode,
      keepScreenOn:
        typeof parsed.keepScreenOn === 'boolean'
          ? parsed.keepScreenOn
          : DEFAULT_MOBILE_READER_PREFS.keepScreenOn,
      immersiveReading:
        typeof parsed.immersiveReading === 'boolean'
          ? parsed.immersiveReading
          : DEFAULT_MOBILE_READER_PREFS.immersiveReading,
      volumeKeyPaging:
        typeof parsed.volumeKeyPaging === 'boolean'
          ? parsed.volumeKeyPaging
          : DEFAULT_MOBILE_READER_PREFS.volumeKeyPaging,
      screenBrightness,
      edgeBrightnessGesture:
        typeof parsed.edgeBrightnessGesture === 'boolean'
          ? parsed.edgeBrightnessGesture
          : DEFAULT_MOBILE_READER_PREFS.edgeBrightnessGesture,
      cbzReadingMode,
    };
  } catch {
    return { ...DEFAULT_MOBILE_READER_PREFS };
  }
}

export function saveMobileReaderPrefs(prefs: MobileReaderPrefs): void {
  try {
    if (typeof window === 'undefined' || !window.localStorage) return;
    window.localStorage.setItem(MOBILE_PREFS_STORAGE_KEY, JSON.stringify(prefs));
  } catch {
    // Ignore storage quota or sandbox errors.
  }
}
