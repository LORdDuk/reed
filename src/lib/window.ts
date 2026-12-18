import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export async function getWindowMaximized(): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  try {
    return await getCurrentWindow().isMaximized();
  } catch {
    return false;
  }
}

export async function minimizeWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await getCurrentWindow().minimize();
  } catch {
    // Ignore when unavailable outside Tauri desktop runtime
  }
}

export async function toggleMaximizeWindow(): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  try {
    const win = getCurrentWindow();
    await win.toggleMaximize();
    return await win.isMaximized();
  } catch {
    return false;
  }
}

export async function closeWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await getCurrentWindow().close();
  } catch {
    // Ignore when unavailable outside Tauri desktop runtime
  }
}

export async function subscribeWindowResized(callback: () => void): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  try {
    return await getCurrentWindow().onResized(() => {
      callback();
    });
  } catch {
    return () => {};
  }
}

async function subscribeEvent(eventName: string, callback: () => void): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  try {
    return await listen(eventName, () => {
      callback();
    });
  } catch {
    return () => {};
  }
}

export function subscribeCloseRequested(callback: () => void): Promise<() => void> {
  return subscribeEvent('reed://close-requested', callback);
}

export function subscribeFlushPosition(callback: () => void): Promise<() => void> {
  return subscribeEvent('reed://flush-position', callback);
}

export function subscribeExitFlush(callback: () => void): Promise<() => void> {
  return subscribeEvent('reed://request-exit-flush', callback);
}

export function subscribeHideToTray(callback: () => void): Promise<() => void> {
  return subscribeEvent('reed://request-hide-to-tray', callback);
}
