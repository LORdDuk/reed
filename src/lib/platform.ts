export const MOBILE_VIEWPORT_BREAKPOINT = 640;

export const SWIPE_MIN_DISTANCE_PX = 56;
export const SWIPE_AXIS_RATIO = 1.5;
export const SWIPE_MAX_DURATION_MS = 650;

export function detectMobileMode(hostIsMobile: boolean, viewportWidth: number): boolean {
  if (hostIsMobile) return true;
  return Number.isFinite(viewportWidth) && viewportWidth > 0 && viewportWidth <= MOBILE_VIEWPORT_BREAKPOINT;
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
