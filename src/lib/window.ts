import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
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

export function subscribeExitFlush(callback: () => void): Promise<() => void> {
  return subscribeEvent('reed://request-exit-flush', callback);
}

export function subscribeHideToTray(callback: () => void): Promise<() => void> {
  return subscribeEvent('reed://request-hide-to-tray', callback);
}

export async function subscribeOpenExternalTarget(
  callback: (path: string) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  try {
    return await listen<string>('reed://open-external-target', (event) => {
      if (typeof event.payload === 'string' && event.payload.trim()) {
        callback(event.payload);
      }
    });
  } catch {
    return () => {};
  }
}

export async function subscribeDragDrop(handlers: {
  onDragActiveChange: (active: boolean) => void;
  onDropPaths: (paths: string[]) => void;
}): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  try {
    return await getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === 'enter' || payload.type === 'over') {
        handlers.onDragActiveChange(true);
      } else if (payload.type === 'leave') {
        handlers.onDragActiveChange(false);
      } else if (payload.type === 'drop') {
        handlers.onDragActiveChange(false);
        if (payload.paths.length > 0) {
          handlers.onDropPaths(payload.paths);
        }
      }
    });
  } catch {
    return () => {};
  }
}
