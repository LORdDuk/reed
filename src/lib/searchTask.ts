import { cancelWorkspaceSearch, searchWorkspace } from './api';

let nextId = 0;

// Both the worker and the host can observe a cancellation first. Match only
// their cancellation signals so an unexpected worker failure remains visible.
export function searchStopped(error: unknown): boolean {
  if (error instanceof Error && error.name === 'AbortError') return true;
  const message = error instanceof Error ? error.message : String(error);
  return /^(?:检索已停止|已停止检索|(?:operation |search )?cancell?ed)[.。]?$/i.test(message.trim());
}

export function startWorkspaceSearch(
  options: Omit<Parameters<typeof searchWorkspace>[0], 'request'>,
  retryPaths?: string[],
) {
  const id = globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${++nextId}`;
  const result = searchWorkspace({ ...options, request: { id, retryPaths } });
  return {
    result,
    cancel() {
      // The caller invalidates the UI first, even if the worker has already finished.
      void cancelWorkspaceSearch(id).catch(() => {});
    },
  };
}
