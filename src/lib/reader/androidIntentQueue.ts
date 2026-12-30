import { androidConsumePendingIntents, importIncomingContentUris, type AndroidIntent } from '../androidBridge';
import type { OpenTargetMode } from '../types';

export type AndroidDestination = 'shelf' | 'recent' | 'annotations' | 'continue';

function isDestination(value: unknown): value is AndroidDestination {
  return value === 'shelf' || value === 'recent' || value === 'annotations' || value === 'continue';
}

function isShare({ action, uris }: AndroidIntent) {
  return (action === 'send' || action === 'send_multiple') && uris.length > 0;
}

function isNavigation({ action, uris }: AndroidIntent) {
  return action === 'view' ? uris.length === 1 : isDestination(action) && uris.length === 0;
}

interface IntentHost {
  navigate(destination: AndroidDestination, current: () => boolean): Promise<void>;
  readonly navigation: number;
  busyLabel: string | null;
  cancelReconnect(): void;
  open(token: number, mode: OpenTargetMode): Promise<void>;
  report(message: string): void;
}

export function createAndroidIntentQueue(host: IntentHost) {
  let viewSeq = 0;
  let stageSeq = 0;
  let viewNavigation = 0;
  let shares = Promise.resolve();
  let commits = Promise.resolve();
  let liveShares: AndroidIntent[] | null = null;

  function captureView() {
    const view = viewSeq;
    return () => view === viewSeq;
  }

  function receive(request: AndroidIntent) {
    if (isShare(request)) {
      // The native drain may already have switched to live delivery while
      // its reply is in transit. Earlier shares must enter the queue first.
      if (liveShares) {
        liveShares.push(request);
        return;
      }
      shares = shares.then(() => stage(request.uris, 'import'));
      return shares;
    }
    // Never guess that an unknown or malformed VIEW is an import.
    if (!isNavigation(request)) return;
    host.cancelReconnect();
    viewSeq++;
    const current = captureView();
    if (isDestination(request.action)) {
      return host.navigate(request.action, current).catch((err) => {
        if (current()) host.report(err instanceof Error ? err.message : String(err));
      });
    }
    viewNavigation = host.navigation;
    return stage(request.uris, 'browse', () => current() && viewNavigation === host.navigation);
  }

  async function stage(uris: string[], mode: OpenTargetMode, current = () => true) {
    const job = ++stageSeq;
    const label = '正在导入文档...';
    host.busyLabel = label;
    try {
      const token = await importIncomingContentUris(uris, mode);
      if (!current()) return;
      if (token === null) {
        host.report('未能读取外部文档，请检查文件和读取权限。');
        return;
      }
      // Opening a token increments the shared request sequence. Serialize
      // commits so an additive share can't cancel a VIEW (or vice versa).
      const opening = commits.then(async () => {
        if (!current()) return;
        const keepView = mode === 'import' && viewNavigation === host.navigation;
        const result = host.open(token, mode);
        if (keepView) viewNavigation = host.navigation;
        await result;
      });
      commits = opening.catch(() => {});
      await opening;
    } catch (err) {
      if (current()) host.report(err instanceof Error ? err.message : String(err));
    } finally {
      if (job === stageSeq && host.busyLabel === label) host.busyLabel = null;
    }
  }

  return {
    receive,
    captureView,
    invalidateView() { viewSeq++; },
    async consumeStartup(current: () => boolean, active: () => boolean) {
      const buffer: AndroidIntent[] = [];
      liveShares = buffer;
      try {
        const { items, overflow } = await androidConsumePendingIntents();
        if (!active()) return;
        liveShares = null;
        const navigation = current()
          ? items.reduce((last, item, index) => isNavigation(item) ? index : last, -1)
          : -1;
        items.forEach((request, index) => {
          if (isShare(request) || index === navigation) void receive(request);
        });
        if (overflow) host.report('启动时收到的文件过多或地址过长，部分请求未处理，请分批重试。');
      } catch (err) {
        if (active()) host.report(err instanceof Error ? err.message : String(err));
      } finally {
        liveShares = null;
        if (active()) for (const request of buffer) void receive(request);
      }
    },
  };
}
