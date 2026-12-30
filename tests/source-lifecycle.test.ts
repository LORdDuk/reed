import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { beforeEach, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import SourceBrowser from '../src/lib/components/SourceBrowserModal.svelte';
import SourceEditor from '../src/lib/components/SourceEditor.svelte';
import RuleEditor from '../src/lib/components/SourceRuleEditorModal.svelte';
import type { BookDownload, ImportPreview, SourceConfig } from '../src/lib/sourcesApi';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const ipc = vi.mocked(invoke);
const source: SourceConfig = {
  id: 'rule-a', name: '远程书房', baseUrl: 'https://catalog.test/', kind: 'rule', allowLan: false, rule: { version: 1 },
};
const serial = { title: '本地旧书', key: 'local-only', source: 'other', count: 20 };
const page = { title: '远程目录', serial: { title: '目录' }, next: null, search: null,
  items: [{ title: '远程新书', author: '', href: null, coverHref: null, downloads: [{ ticket: 't', format: 'epub' }] }],
};
const button = (name: string | RegExp) => screen.findByRole('button', { name });
const deferred = <T,>() => {
  let resolve!: (result: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { promise, resolve };
};
const saves = () => ipc.mock.calls.filter(([name]) => name === 'save_source').map(([, args]) =>
  (args as { config: SourceConfig }).config);

beforeEach(() => {
  ipc.mockReset();
  ipc.mockImplementation(async cmd => {
    if (cmd === 'list_sources') return { sources: [source], warning: null };
    if (cmd === 'list_serial_books') return [serial];
    if (cmd === 'browse_source') return page;
    return null;
  });
});

async function switchBook() {
  await fireEvent.click(await screen.findByText(/本地连载/));
  await fireEvent.click(await button('搜书换源'));
  await screen.findByText(/聚合结果/);
}

it.each([true, false])('carries a replacement only through the matching aggregate result, explicit=%s', async (explicit) => {
  const onDownload = vi.fn().mockResolvedValue(false);
  const ui = render(SourceBrowser, { onClose: vi.fn(), onDownload });
  await switchBook();
  await fireEvent.click(await button(explicit ? /远程书房 远程新书/ : /远程书房 RULE/));
  await fireEvent.click(await button(explicit ? '确认换源续抓' : '全本 / 追更'));
  expect(onDownload.mock.calls[0][0].replace).toBe(explicit ? serial.key : undefined);
  await screen.findByText(/已更新书架/);
  expect((screen.getByLabelText('选择换源目标') as HTMLSelectElement).value).toBe('');
  ui.unmount();
});

it('clears a replacement on cancellation and does not re-arm it on refresh', async () => {
  const onDownload = vi.fn((book: BookDownload) => new Promise<boolean>((_, reject) => {
    book.signal.addEventListener('abort', () => reject(new Error('cancelled')));
  }));
  const ui = render(SourceBrowser, { onClose: vi.fn(), onDownload });
  await switchBook();
  await fireEvent.click(await button(/远程书房 远程新书/));
  await fireEvent.click(await button('确认换源续抓'));
  await fireEvent.click(await button('取消'));
  await screen.findByText('已取消下载');
  await fireEvent.click(await button('刷新目录'));
  await button('全本 / 追更');
  expect(screen.queryByText('取消换源')).toBeNull();
  expect((screen.getByLabelText('选择换源目标') as HTMLSelectElement).value).toBe('');
  ui.unmount();
});

it('discards a late serial lookup after a cancelled navigation and does not start work after unmount', async () => {
  const ui = render(SourceBrowser, { onClose: vi.fn(), onDownload: vi.fn() });
  const library = await button(/远程书房 RULE/);
  const wait = deferred<typeof serial[]>();
  ipc.mockResolvedValueOnce(page).mockReturnValueOnce(wait.promise);
  await fireEvent.click(library);
  await waitFor(() => expect(ipc).toHaveBeenLastCalledWith('list_serial_books'));
  await fireEvent.click(await button('取消'));
  await fireEvent.click(await button('返回上一级'));
  await button(/远程书房 RULE/);
  wait.resolve([serial]);
  await tick();
  expect(screen.queryByText(/远程目录/)).toBeNull();
  const save = deferred<null>();
  await fireEvent.click(await button('编辑远程书房'));
  ipc.mockReturnValueOnce(save.promise);
  await fireEvent.click(await button('保存并连接'));
  expect(saves()).toHaveLength(1);
  const calls = ipc.mock.calls.length;
  ui.unmount();
  save.resolve(null);
  await tick();
  expect(ipc).toHaveBeenCalledTimes(calls);
});

it('resets logins on address and source changes and ignores a superseded save', async () => {
  const initial = { ...source, kind: 'opds' as const, rule: undefined };
  const done = vi.fn();
  const ui = render(SourceEditor, { source: initial, busy: false, onDone: done, onCancel: vi.fn() });
  const auth = screen.getByLabelText('登录方式') as HTMLSelectElement;
  auth.value = 'basic';
  await fireEvent.change(auth);
  await fireEvent.input(screen.getByLabelText('账号'), { target: { value: 'reader' } });
  await fireEvent.input(screen.getByLabelText('密码'), { target: { value: 'sample' } });
  await fireEvent.input(screen.getByLabelText('目录地址'), { target: { value: 'https://new.test/' } });
  expect((screen.getByLabelText('账号') as HTMLInputElement).value).toBe('');
  expect((screen.getByLabelText('密码') as HTMLInputElement).value).toBe('');
  await fireEvent.input(screen.getByLabelText('账号'), { target: { value: 'fresh' } });
  await fireEvent.input(screen.getByLabelText('密码'), { target: { value: 'synthetic' } });
  const save = deferred<null>();
  ipc.mockReturnValueOnce(save.promise);
  const form = ui.container.querySelector('form')!;
  await Promise.all([fireEvent.submit(form), fireEvent.submit(form)]);
  expect(saves()).toHaveLength(1);
  await ui.rerender({ source: { ...initial, id: 'rule-b', name: '第二个书库' } });
  expect(screen.queryByLabelText('密码')).toBeNull();
  expect((screen.getByLabelText('书库名称') as HTMLInputElement).value).toBe('第二个书库');
  save.resolve(null);
  await tick();
  expect(done).not.toHaveBeenCalled();
  await fireEvent.click(await button('保存并连接'));
  expect(saves()[1].id).toBe('rule-b');
  expect(ipc.mock.calls.at(-1)?.[1]).toMatchObject({ auth: { mode: 'keep' } });
  ui.unmount();
});

const rows: ImportPreview[] = ['甲', '乙', '丙'].map(name => ({
  name, status: 'supported', reason: '可用', config: { ...source, name },
}));

it.each([true, false])('exports only rule JSON inside the active dialog after clipboard denial (fallback=%s)', async ok => {
  const dialog = document.createElement('dialog');
  document.body.appendChild(dialog);
  dialog.showModal();
  const writeText = vi.fn().mockRejectedValue(new Error('denied'));
  const oldClipboard = Object.getOwnPropertyDescriptor(navigator, 'clipboard');
  const oldCopy = Object.getOwnPropertyDescriptor(document, 'execCommand');
  const copied: string[] = [];
  const copy = vi.fn((op: string) => {
    const field = document.activeElement;
    if (op === 'copy' && field instanceof HTMLTextAreaElement && dialog.contains(field)) {
      copied.push(field.value.slice(field.selectionStart, field.selectionEnd));
    }
    if (!ok) throw new Error('copy is disabled');
    return true;
  });
  try {
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    Object.defineProperty(document, 'execCommand', { configurable: true, value: copy });
    render(RuleEditor, { target: dialog, props: { initial: source, busy: false, onDone: vi.fn(), onCancel: vi.fn() } });
    const exportButton = await button('复制导出 JSON');
    exportButton.focus();
    await fireEvent.click(exportButton);
    if (ok) await screen.findByText('已复制规则 JSON');
    else expect((await screen.findByRole('alert')).textContent).toContain('无法写入剪贴板');
    expect(writeText).toHaveBeenCalledOnce();
    expect(copied).toEqual([writeText.mock.calls[0][0]]);
    expect(JSON.parse(copied[0])).toEqual({ name: source.name, baseUrl: source.baseUrl, rule: source.rule });
    expect(document.activeElement).toBe(exportButton);
    expect(document.querySelector('textarea[readonly]')).toBeNull();
    await fireEvent.input(screen.getByLabelText('书源规则 JSON'), { target: { value: '{' } });
    await fireEvent.click(exportButton);
    await screen.findByText('请检查 JSON 格式');
    expect(writeText).toHaveBeenCalledOnce();
    expect(copy).toHaveBeenCalledOnce();
  } finally {
    if (oldClipboard) Object.defineProperty(navigator, 'clipboard', oldClipboard);
    else Reflect.deleteProperty(navigator, 'clipboard');
    if (oldCopy) Object.defineProperty(document, 'execCommand', oldCopy);
    else Reflect.deleteProperty(document, 'execCommand');
    dialog.close();
    dialog.remove();
  }
});

async function preview() {
  const onDone = vi.fn();
  const ui = render(RuleEditor, { initial: null, busy: false, onDone, onCancel: vi.fn() });
  await fireEvent.click(await button('Legado v3'));
  ipc.mockResolvedValueOnce(rows);
  await fireEvent.input(screen.getByLabelText('书源规则 JSON'), { target: { value: '[{}]' } });
  const submit = await button('导入所选 3 个书源');
  return { ui, submit, onDone };
}

it('retries a partially saved batch with unchanged IDs and respects deselected entries', async () => {
  const { ui, submit, onDone } = await preview();
  await fireEvent.click(screen.getByLabelText('导入丙'));
  ipc.mockResolvedValueOnce(null).mockRejectedValueOnce('保存中断');
  await fireEvent.click(submit);
  await screen.findByText('已导入 1 个书源');
  await screen.findByText('保存中断');
  // Pasting the same JSON or clicking the current mode must not reset the batch.
  await fireEvent.input(screen.getByLabelText('书源规则 JSON'), { target: { value: '[{}]' } });
  await fireEvent.click(await button('Legado v3'));
  await fireEvent.click(await button('导入所选 1 个书源'));
  expect(saves().map(c => c.name)).toEqual(['甲', '乙', '乙']);
  expect(saves()[1].id).toBe(saves()[2].id);
  expect(onDone).toHaveBeenCalledOnce();
  ui.unmount();
});

it.each(['cancel', 'destroy'])('stops submitting rules after %s and prevents double submission', async reason => {
  const { ui, submit, onDone } = await preview();
  const wait = deferred<null>();
  ipc.mockReturnValueOnce(wait.promise);
  await Promise.all([fireEvent.click(submit), fireEvent.click(submit)]);
  expect(saves()).toHaveLength(1);
  if (reason === 'cancel') await fireEvent.click(await button('停止导入'));
  else ui.unmount();
  wait.resolve(null);
  await tick();
  await tick();
  expect(saves()).toHaveLength(1);
  expect(onDone).not.toHaveBeenCalled();
  if (reason === 'cancel') {
    await button('导入所选 2 个书源');
    ui.unmount();
  }
});

it('keeps the current batch when a file is too large, and ignores a file read superseded by editing', async () => {
  const { ui } = await preview();
  const picker = screen.getByLabelText('导入规则文件') as HTMLInputElement;
  const input = screen.getByLabelText('书源规则 JSON') as HTMLTextAreaElement;
  const pick = async (size: number, text: () => Promise<string>) => {
    Object.defineProperty(picker, 'files', { configurable: true, value: [{ size, text }] });
    await fireEvent.change(picker);
  };
  await fireEvent.click(screen.getByLabelText('导入乙'));
  const read = vi.fn();
  await pick(2097153, read);
  await screen.findByText('文件超过 2 MiB');
  expect(read).not.toHaveBeenCalled();
  expect(input.value).toBe('[{}]');
  await button('导入所选 2 个书源');
  const wait = deferred<string>();
  await pick(50, () => wait.promise);
  ipc.mockResolvedValueOnce(rows.slice(0, 1));
  await fireEvent.input(input, { target: { value: '[{"new":true}]' } });
  wait.resolve('stale');
  await button('导入所选 1 个书源');
  expect(input.value).toBe('[{"new":true}]');
  expect(screen.queryByText('文件超过 2 MiB')).toBeNull();
  ui.unmount();
});

it('resets script consent for different rules, and drops an out-of-order preview', async () => {
  const ui = render(RuleEditor, { initial: null, busy: false, onDone: vi.fn(), onCancel: vi.fn() });
  await fireEvent.click(await button('Legado v3'));
  const input = screen.getByLabelText('书源规则 JSON');
  const draft = deferred<ImportPreview[]>();
  const scripts = [{ ...rows[0], status: 'needs_js' }];
  ipc.mockImplementation(async (name, args) => {
    if (name === 'preview_legado') return (args as { input: string }).input === 'pending' ? draft.promise : scripts;
    return null;
  });
  await fireEvent.input(input, { target: { value: 'first' } });
  await fireEvent.click(await screen.findByLabelText(/另行启用/));
  await button('导入所选 1 个书源');
  await fireEvent.input(input, { target: { value: 'pending' } });
  await waitFor(() => expect(ipc).toHaveBeenCalledWith('preview_legado', expect.objectContaining({ input: 'pending' })));
  await fireEvent.input(input, { target: { value: 'last' } });
  const consent = await screen.findByLabelText(/另行启用/) as HTMLInputElement;
  expect(consent.checked).toBe(false);
  draft.resolve(rows);
  await tick();
  await tick();
  expect(screen.queryByLabelText('导入乙')).toBeNull();
  expect((await button('导入所选 0 个书源') as HTMLButtonElement).disabled).toBe(true);
  ui.unmount();
});
