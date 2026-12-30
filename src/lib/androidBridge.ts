import { addPluginListener, invoke, isTauri } from '@tauri-apps/api/core';
import { PAPER_THEME_PRESETS, sanitizeHexColor } from './themePresets';
import type { TtsSleep, TtsVoiceOption } from './tts';
import type { CustomThemeColors, PaperPreset, ThemeMode } from './types';

export interface SystemBarsOptions {
  immersive: boolean;
  darkIcons: boolean;
  statusBarColor: string;
  navBarColor: string;
}

export interface AndroidIntent {
  uris: string[];
  action?: string | null;
}

export interface PendingIntentsResponse {
  items: AndroidIntent[];
  overflow: boolean;
}

export interface AndroidTtsEvent {
  sessionId: string;
  attachId?: string;
  totalBlocks?: number;
  rate?: number;
  voiceId?: string;
  title?: string;
  type: 'playing' | 'paused' | 'stopped' | 'done' | 'error' | 'unavailable';
  index: number;
  sleep: TtsSleep;
}

export interface AndroidTtsRequest {
  sessionId: string;
  action: 'attach' | 'start' | 'play' | 'pause' | 'stop' | 'next' | 'previous' | 'timer' | 'settings' | 'sync';
  title?: string;
  blocks?: string[];
  boundaries?: number[];
  index?: number;
  rate?: number;
  voiceId?: string;
  sleep?: TtsSleep;
}

const BASE_THEME_BAR_COLORS: Record<'light' | 'sepia' | 'dark', string> = {
  light: '#fcfbf7',
  sepia: '#f7f0de',
  dark: '#1f221f',
};

function linearizeSrgb(byte: number): number {
  const s = byte / 255;
  return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
}

function relativeLuminance(hex: string): number {
  const clean = sanitizeHexColor(hex);
  if (!clean) return 0.9;
  const r = linearizeSrgb(Number.parseInt(clean.slice(1, 3), 16));
  const g = linearizeSrgb(Number.parseInt(clean.slice(3, 5), 16));
  const b = linearizeSrgb(Number.parseInt(clean.slice(5, 7), 16));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function resolveAndroidSystemBarStyle(
  theme: ThemeMode,
  paperPreset: PaperPreset | undefined,
  customColors: CustomThemeColors | undefined,
  immersive: boolean,
  prefersDark = false,
): SystemBarsOptions {
  const effectivePreset: PaperPreset =
    paperPreset && PAPER_THEME_PRESETS.some((p) => p.id === paperPreset) ? paperPreset : 'default';

  let paperHex: string;
  if (effectivePreset === 'custom') {
    const customPaper = sanitizeHexColor(customColors?.bgPaper);
    if (customPaper) {
      paperHex = customPaper;
    } else {
      const resolvedBase = theme === 'system' ? (prefersDark ? 'dark' : 'light') : theme;
      paperHex = BASE_THEME_BAR_COLORS[resolvedBase];
    }
  } else if (effectivePreset !== 'default') {
    const presetOpt = PAPER_THEME_PRESETS.find((p) => p.id === effectivePreset);
    paperHex = (presetOpt?.swatchPaper ?? BASE_THEME_BAR_COLORS.light).toLowerCase();
  } else {
    const resolvedBase = theme === 'system' ? (prefersDark ? 'dark' : 'light') : theme;
    paperHex = BASE_THEME_BAR_COLORS[resolvedBase];
  }

  return {
    immersive,
    darkIcons: relativeLuminance(paperHex) > 0.179,
    statusBarColor: paperHex,
    navBarColor: paperHex,
  };
}

function safeIsTauri(): boolean {
  try {
    return isTauri();
  } catch {
    return false;
  }
}

// Serialize release/reclaim across component switches. Only visibility crosses the bridge.
let selectionQueue = Promise.resolve();
export function androidSelectionToolbar(visible: boolean): Promise<boolean | null> {
  const result = selectionQueue.then(async () => {
    if (!safeIsTauri()) return null;
    try {
      return await invoke<boolean>('android_set_selection_toolbar', { visible });
    } catch {
      // Leave the stock toolbar untouched when the plugin is absent or editing text.
      return null;
    }
  });
  selectionQueue = result.then(() => {});
  return result;
}

export interface AndroidReaderMetrics {
  width: number;
  backLeft: number;
  backRight: number;
  battery?: number | null;
}

export async function androidReaderMetrics(): Promise<AndroidReaderMetrics | null> {
  if (!safeIsTauri()) return null;
  try {
    return await invoke<AndroidReaderMetrics>('android_reader_metrics');
  } catch {
    return null;
  }
}

export async function androidSetSystemBars(options: SystemBarsOptions): Promise<void> {
  if (!safeIsTauri()) return;
  try {
    await invoke('android_set_system_bars', { options });
  } catch {
    // No-op on unsupported environments.
  }
}

export async function androidSetKeepScreenOn(enabled: boolean): Promise<void> {
  if (!safeIsTauri()) return;
  try {
    await invoke('android_set_keep_screen_on', { enabled });
  } catch {
    // No-op on unsupported environments.
  }
}

export async function androidSetScreenBrightness(brightness: number | null): Promise<void> {
  if (!safeIsTauri()) return;
  try {
    await invoke('android_set_screen_brightness', { brightness });
  } catch {
    // No-op on unsupported environments.
  }
}

export async function androidSetVolumeKeyPaging(enabled: boolean): Promise<void> {
  if (!safeIsTauri()) return;
  try {
    await invoke('android_set_volume_key_paging', { enabled });
  } catch {
    // No-op on unsupported environments.
  }
}

export async function androidTtsGetVoices(): Promise<TtsVoiceOption[]> {
  if (!safeIsTauri()) return [];
  try {
    return await invoke<TtsVoiceOption[]>('android_tts_get_voices');
  } catch {
    return [];
  }
}

export async function androidTtsCommand(request: AndroidTtsRequest): Promise<void> {
  if (!safeIsTauri()) throw new Error('Android TTS is unavailable.');
  await invoke('android_tts_command', { request });
}

export async function androidConsumePendingIntents(): Promise<PendingIntentsResponse> {
  if (!safeIsTauri()) return { items: [], overflow: false };
  return invoke<PendingIntentsResponse>('android_consume_pending_intents');
}

export async function androidExitApp(): Promise<void> {
  if (!safeIsTauri()) return;
  try {
    await invoke('android_exit_app');
  } catch {
    // No-op on unsupported environments.
  }
}

export async function importIncomingContentUris(uris: string[], mode: 'browse' | 'import' = 'import'): Promise<number | null> {
  if (!safeIsTauri() || uris.length === 0) return null;
  return invoke<number | null>('import_incoming_content_uris', { uris, mode });
}

export async function listenAndroidBack(cb: () => void): Promise<() => void> {
  if (!safeIsTauri()) return () => {};
  try {
    const listener = await addPluginListener('reed-android', 'back-pressed', () => {
      cb();
    });
    return () => {
      void listener.unregister().catch(() => {});
    };
  } catch {
    return () => {};
  }
}

export async function listenAndroidIntent(
  cb: (payload: AndroidIntent) => void,
): Promise<() => void> {
  if (!safeIsTauri()) return () => {};
  try {
    const listener = await addPluginListener<AndroidIntent>(
      'reed-android',
      'intent-received',
      (payload) => {
        if (payload && Array.isArray(payload.uris)) {
          cb(payload);
        }
      },
    );
    return () => {
      void listener.unregister().catch(() => {});
    };
  } catch {
    return () => {};
  }
}

export async function listenAndroidVolumeKey(
  cb: (direction: 'up' | 'down') => void,
): Promise<() => void> {
  if (!safeIsTauri()) return () => {};
  try {
    const listener = await addPluginListener<{ direction: string }>(
      'reed-android',
      'volume-key',
      (payload) => {
        if (payload?.direction === 'up' || payload?.direction === 'down') {
          cb(payload.direction);
        }
      },
    );
    return () => {
      void listener.unregister().catch(() => {});
    };
  } catch {
    return () => {};
  }
}

export async function listenAndroidTtsEvent(
  cb: (ev: AndroidTtsEvent) => void,
): Promise<() => void> {
  if (!safeIsTauri()) throw new Error('Android TTS is unavailable.');
  const listener = await addPluginListener<AndroidTtsEvent>(
    'reed-android',
    'tts-event',
    (payload) => {
      if (
        typeof payload?.sessionId === 'string' &&
        ['playing', 'paused', 'done', 'stopped', 'error', 'unavailable'].includes(payload.type) &&
        Number.isInteger(payload.index) && [-1, 0, 15, 30, 60].includes(payload.sleep)
      ) cb(payload);
    },
  );
  return () => { void listener.unregister().catch(() => {}); };
}
