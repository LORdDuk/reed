import { beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { browseSource, fetchSourceCover, listSources, removeSource, saveSource } from '../src/lib/sourcesApi';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

const ipc = vi.mocked(invoke);
const source = { id: 'books', name: 'Books', kind: 'opds', baseUrl: 'https://books.test/', allowLan: false } as const;

describe('remote source IPC', () => {
  beforeEach(() => { ipc.mockReset(); });

  it('commits write-only credentials with configuration in one operation', async () => {
    const credentials = { kind: 'bearer', token: 'sample' } as const;
    await saveSource(source);
    await saveSource(source, { mode: 'remember', credentials });
    ipc.mockResolvedValueOnce({ sources: [source], warning: null });
    expect(await listSources()).toEqual({ sources: [source], warning: null });
    await saveSource(source, { mode: 'clear' });
    await removeSource(source.id);
    expect(ipc.mock.calls).toEqual([
      ['save_source', { config: source, auth: { mode: 'keep' } }],
      ['save_source', { config: source, auth: { mode: 'remember', credentials } }],
      ['list_sources'],
      ['save_source', { config: source, auth: { mode: 'clear' } }],
      ['remove_source', { id: source.id }],
    ]);
  });

  it('skips IPC for a pre-cancelled cover', async () => {
    const controller = new AbortController();
    controller.abort();
    await expect(fetchSourceCover(source.id, '/cover', controller.signal)).rejects.toMatchObject({ name: 'AbortError' });
    expect(ipc).not.toHaveBeenCalled();
  });

  it('cancels only the pending request and discards late data', async () => {
    const controller = new AbortController();
    let finish!: (value: string) => void;
    ipc.mockReturnValueOnce(new Promise<string>((resolve) => { finish = resolve; })).mockResolvedValueOnce(true);
    const result = fetchSourceCover(source.id, '/cover', controller.signal);
    const args = ipc.mock.calls[0][1];
    const requestId = args && 'requestId' in args ? args.requestId : undefined;
    expect(requestId).toEqual(expect.any(String));
    controller.abort();
    expect(ipc).toHaveBeenLastCalledWith('cancel_source_request', { requestId });
    finish('late data');
    await expect(result).rejects.toMatchObject({ name: 'AbortError' });
  });

  it('queues 40 covers in order, skips cancelled rows and leaves browsing immediately available', async () => {
    const releases: (() => void)[] = [];
    const started: string[] = [];
    let active = 0, peak = 0;
    ipc.mockImplementation(async (command, args) => {
      if (command === 'browse_source') return {};
      if (command !== 'fetch_source_cover') throw new Error('unexpected IPC');
      const { href } = args as { href: string };
      started.push(href);
      peak = Math.max(peak, ++active);
      await new Promise<void>(resolve => releases.push(resolve));
      active--;
      return href;
    });
    const controllers = Array.from({ length: 40 }, () => new AbortController());
    const results = Promise.allSettled(controllers.map((c, i) => fetchSourceCover('one', String(i), c.signal)));
    expect(ipc).toHaveBeenCalledTimes(4);
    controllers[5].abort();
    controllers[39].abort();
    await browseSource('two', {});
    expect(ipc).toHaveBeenCalledTimes(5);
    for (let i = 0; i < 10; i++) {
      releases.splice(0).forEach(done => done());
      await new Promise(resolve => setTimeout(resolve, 0));
    }
    const rows = await results;
    expect(peak).toBe(4);
    expect(active).toBe(0);
    expect(started).toEqual(controllers.flatMap((c, i) => c.signal.aborted ? [] : [String(i)]));
    expect(rows.filter(r => r.status === 'rejected')).toHaveLength(2);
    expect(rows[5]).toMatchObject({ reason: { name: 'AbortError' } });
    expect(ipc).toHaveBeenCalledTimes(39);
  });

  it('releases abort listeners after success and failure', async () => {
    const controller = new AbortController();
    ipc.mockResolvedValueOnce('data:image/gif;base64,AAAA').mockRejectedValueOnce(new Error('blocked'));
    await expect(fetchSourceCover(source.id, '/ok', controller.signal)).resolves.toBe('data:image/gif;base64,AAAA');
    await expect(fetchSourceCover(source.id, '/bad', controller.signal)).rejects.toThrow('blocked');
    controller.abort();
    expect(ipc).toHaveBeenCalledTimes(2);
  });
});
