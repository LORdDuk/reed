import { openFavoriteFile, openRecentFile, readMarkdownFile } from '../api';
import type { OpenTargetResponse, ReadFileResponse, ReadingPosition, RenderedDocument } from '../types';

export type DocumentSource = 'workspace' | 'recent' | 'favorite';

const prompts: Record<DocumentSource, string> = {
  workspace: '正在切换文档...',
  recent: '正在切换历史文档...',
  favorite: '正在打开收藏文档...',
};

interface SwitchSession {
  start(label: string): number;
  current(seq: number): boolean;
  epoch(): number;
  flush(): Promise<string | null>;
  allowReopen(document: RenderedDocument | null, position: ReadingPosition | null, seq: number, current: () => boolean): Promise<boolean>;
  apply(result: OpenTargetResponse | ReadFileResponse): void;
  fail(path: string, err: unknown): void;
  finish(): void;
}

// All shelf entry points must flush progress first. A stale load must never
// prompt for reconnection, swap the active document, or clear a newer busy label.
export async function switchDocument(
  session: SwitchSession,
  source: DocumentSource,
  path: string,
  currentView: () => boolean = () => true,
): Promise<boolean> {
  if (!currentView()) return false;
  const seq = session.start(prompts[source]);
  const current = () => session.current(seq) && currentView();
  try {
    await session.flush();
    if (!current()) return false;
    const load = source === 'recent' ? openRecentFile
      : source === 'favorite' ? openFavoriteFile : readMarkdownFile;
    const result = await load(path, session.epoch(), seq);
    if (!current()) return false;
    const allowed = await session.allowReopen(result.document, result.position, seq, current);
    if (!allowed || !current()) return false;
    session.apply(result);
    return true;
  } catch (err) {
    if (current()) session.fail(path, err);
    return false;
  } finally {
    // A superseded launcher action may still own its original busy label.
    if (session.current(seq)) session.finish();
  }
}
