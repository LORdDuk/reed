import type { CbzReadingMode } from '../platform';
import { normalizePathKey } from '../pathKey';

export interface ComicSettings {
  layout: 'strip' | 'single' | 'double';
  rtl: boolean;
  scale: number;
}

export function comicScale(scale: number) {
  return Number.isFinite(scale) ? Math.min(2.8, Math.max(1, Math.round(scale * 100) / 100)) : 1;
}

export function comicMode(prefs: ComicSettings): CbzReadingMode {
  return prefs.layout === 'strip' ? 'vertical-strip' : prefs.rtl ? 'paged-rtl' : 'paged-ltr';
}

function key(path: string) {
  return 'reed.android.comic.v1:' + normalizePathKey(path);
}

export function loadComic(path: string, legacy: CbzReadingMode): ComicSettings {
  const defaults: ComicSettings = {
    layout: legacy === 'vertical-strip' ? 'strip' : 'single',
    rtl: legacy === 'paged-rtl', scale: 1,
  };
  try {
    const saved = JSON.parse(localStorage.getItem(key(path)) ?? 'null');
    return {
      layout: ['strip', 'single', 'double'].includes(saved?.layout) ? saved.layout : defaults.layout,
      rtl: typeof saved?.rtl === 'boolean' ? saved.rtl : defaults.rtl,
      scale: comicScale(saved?.scale),
    };
  } catch { return defaults; }
}

export function saveComic(path: string, prefs: ComicSettings) {
  if (!path) return false;
  try {
    localStorage.setItem(key(path), JSON.stringify({ ...prefs, scale: comicScale(prefs.scale) }));
    return true;
  } catch { return false; }
}
