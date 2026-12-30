import { normalizePathKey, sameDocumentPath } from '../pathKey';
import type { ReadingPosition, RenderedDocument, WorkspaceNode, WorkspaceSnapshot } from '../types';

export interface ReconnectPrompt {
  before: string;
  after: string;
}

interface Reader {
  readonly active: RenderedDocument | null;
  readonly navigation: number;
  readonly hasRecords: boolean;
  readonly inReader: boolean;
  showPrompt(prompt: ReconnectPrompt | null): void;
  invalidateSidecars(): void;
}

export function shelfFile(roots: WorkspaceSnapshot[], path: string): WorkspaceNode | undefined {
  const key = normalizePathKey(path);
  function find(nodes: WorkspaceNode[]): WorkspaceNode | undefined {
    for (const node of nodes) {
      if (node.isDir) {
        const child = find(node.children);
        if (child) return child;
      } else if (normalizePathKey(node.path) === key) return node;
    }
  }
  for (const root of roots) {
    const match = find(root.tree);
    if (match) return match;
  }
}

export function createReconnectGuard(reader: Reader) {
  // Keep an offline page readable, but never reopen its cached body as a fresh file.
  const staleDocuments = new WeakSet<RenderedDocument>();
  const offlineDocuments = new WeakSet<RenderedDocument>();
  let resolvePrompt: ((allow: boolean) => void) | null = null;

  function finishReconnect(allow: boolean) {
    const resolve = resolvePrompt;
    resolvePrompt = null;
    reader.showPrompt(null);
    resolve?.(allow);
  }

  // Check a changed book before binding records previously saved at the same path.
  async function allowReopen(
    next: RenderedDocument | null, position: ReadingPosition | null, seq: number, current = () => true,
  ) {
    if (seq !== reader.navigation || !current()) return false;
    const previous = reader.active;
    if (!previous?.path || !next?.path || !sameDocumentPath(previous.path, next.path) ||
        !staleDocuments.has(previous)) return true;
    const changed = previous.format !== next.format || previous.title !== next.title ||
      previous.html !== next.html || previous.fileSizeBytes !== next.fileSizeBytes ||
      next.format === 'pdf' || next.format === 'cbz';
    const hasPosition = position && (position.scrollTop > 0 || position.scrollRatio > 0 ||
      position.activeHeadingId || position.sectionIndex || position.pageOffsetRatio);
    if (changed && (hasPosition || reader.hasRecords)) {
      finishReconnect(false);
      const allowed = await new Promise<boolean>((resolve) => {
        resolvePrompt = resolve;
        reader.showPrompt({ before: previous.title, after: next.title });
      });
      if (!allowed || !current() || seq !== reader.navigation || previous !== reader.active) return false;
    }
    // Reload sidecars even when both versions have the same path.
    reader.invalidateSidecars();
    return true;
  }

  function openFailure(path: string, err: unknown) {
    const message = err instanceof Error ? err.message : String(err);
    if (!reader.active?.path || !sameDocumentPath(reader.active.path, path) || !staleDocuments.has(reader.active)) {
      return message;
    }
    return reader.inReader
      ? `重新读取失败，当前显示的是缓存内容。${message}`
      : `重新读取失败，未打开旧缓存。${message}`;
  }

  function canReuseDocument(path: string): boolean {
    return !!reader.active?.path && !staleDocuments.has(reader.active) && sameDocumentPath(reader.active.path, path);
  }

  function compareShelf(before: WorkspaceSnapshot[], after: WorkspaceSnapshot[]) {
    const doc = reader.active;
    if (!doc?.path) return;
    const previous = shelfFile(before, doc.path);
    const next = shelfFile(after, doc.path);
    if (previous && !next) offlineDocuments.add(doc);
    if (!!previous !== !!next || previous?.modifiedAt !== next?.modifiedAt) {
      staleDocuments.add(doc);
    }
  }

  return {
    finishReconnect, allowReopen, openFailure, canReuseDocument, compareShelf,
    markStale(doc: RenderedDocument) { staleDocuments.add(doc); },
    markOffline(doc: RenderedDocument) { offlineDocuments.add(doc); },
    isOffline(doc: RenderedDocument) { return offlineDocuments.has(doc); },
  };
}
