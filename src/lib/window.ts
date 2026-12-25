import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { UpdateProgressEvent, WindowModeSnapshot, WorkspaceChangedEvent } from './types';
import { sanitizeWindowModeSnapshot } from './windowMode';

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

export async function startWindowDragging(): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await getCurrentWindow().startDragging();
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
  } catch (err) {
    console.warn('[reed] window subscription failed (onResized):', err);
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
  } catch (err) {
    console.warn(`[reed] window subscription failed (${eventName}):`, err);
    return () => {};
  }
}

export function subscribeCloseRequested(callback: () => void): Promise<() => void> {
  return subscribeEvent('reed://close-requested', callback);
}

export async function subscribeExitFlush(
  callback: (generation: number | null) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  try {
    return await listen<number | null>('reed://request-exit-flush', (event) => {
      const generation =
        typeof event.payload === 'number' && Number.isSafeInteger(event.payload)
          ? event.payload
          : null;
      callback(generation);
    });
  } catch (err) {
    console.warn('[reed] window subscription failed (reed://request-exit-flush):', err);
    return () => {};
  }
}

export function subscribeHideToTray(callback: () => void): Promise<() => void> {
  return subscribeEvent('reed://request-hide-to-tray', callback);
}

export async function subscribeOpenAuthorizedTarget(
  callback: (token: number) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  try {
    return await listen<number>('reed://open-authorized-target', (event) => {
      if (
        typeof event.payload === 'number' &&
        Number.isSafeInteger(event.payload) &&
        event.payload > 0
      ) {
        callback(event.payload);
      }
    });
  } catch (err) {
    console.warn('[reed] window subscription failed (reed://open-authorized-target):', err);
    return () => {};
  }
}

export async function subscribeDragDrop(
  onDragActiveChange: (active: boolean) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  try {
    return await getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === 'enter' || payload.type === 'over') {
        onDragActiveChange(true);
      } else if (payload.type === 'leave' || payload.type === 'drop') {
        onDragActiveChange(false);
      }
    });
  } catch (err) {
    console.warn('[reed] window subscription failed (onDragDropEvent):', err);
    return () => {};
  }
}

export async function subscribeUpdateProgress(
  callback: (event: UpdateProgressEvent) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  try {
    return await listen<unknown>('reed://update-progress', (event) => {
      const payload = event.payload;
      if (!payload || typeof payload !== 'object') return;
      const rec = payload as Record<string, unknown>;
      const phase = rec.phase;
      const downloadedBytes = rec.downloadedBytes;
      const totalBytes = rec.totalBytes;
      const rawToken = rec.token;
      if (phase !== 'downloading' && phase !== 'installing') return;
      if (typeof downloadedBytes !== 'number' || !Number.isFinite(downloadedBytes)) return;
      const validTotal =
        typeof totalBytes === 'number' && Number.isFinite(totalBytes) && totalBytes > 0
          ? totalBytes
          : null;
      const validToken =
        typeof rawToken === 'number' && Number.isSafeInteger(rawToken) && rawToken >= 0
          ? rawToken
          : undefined;
      callback({
        ...(validToken !== undefined ? { token: validToken } : {}),
        phase,
        downloadedBytes: Math.max(0, downloadedBytes),
        totalBytes: validTotal,
      });
    });
  } catch (err) {
    console.warn('[reed] window subscription failed (reed://update-progress):', err);
    return () => {};
  }
}

export async function subscribeWindowModeChanged(
  callback: (snapshot: WindowModeSnapshot) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  try {
    return await listen<unknown>('reed://window-mode-changed', (event) => {
      callback(sanitizeWindowModeSnapshot(event.payload));
    });
  } catch (err) {
    console.warn('[reed] window subscription failed (reed://window-mode-changed):', err);
    return () => {};
  }
}

export async function subscribeWorkspaceChanged(
  callback: (event: WorkspaceChangedEvent) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  try {
    return await listen<unknown>('reed://workspace-changed', (event) => {
      const payload = event.payload;
      if (!payload || typeof payload !== 'object') return;
      const rec = payload as Record<string, unknown>;
      callback({
        activeDocumentChanged: rec.activeDocumentChanged === true,
        treeChanged: rec.treeChanged === true,
      });
    });
  } catch (err) {
    console.warn('[reed] window subscription failed (reed://workspace-changed):', err);
    return () => {};
  }
}
