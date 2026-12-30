import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, it, vi, beforeEach, expect } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import SourceBrowser from '../src/lib/components/SourceBrowserModal.svelte';
import MobileSources from '../src/lib/mobile/MobileSourcesView.svelte';
import { searchSources, type SourceConfig, type SourceBook, type SourcePage } from '../src/lib/sourcesApi';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const source: SourceConfig = { id: 'one', name: '书房', baseUrl: 'https://s.test/', kind: 'opds', allowLan: false };
const book: SourceBook = { title: '明月', author: '甲', href: null, coverHref: null, downloads: [{ ticket: '42', format: 'epub' }] };
const search = { base: source.baseUrl, template: 's{?query}', description: false };
const page: SourcePage = { title: '最近更新', items: [book], next: null, search };
const btn = (name: string) => screen.findByRole('button', { name });
beforeEach(() => { call.mockReset(); });

describe('source browser', () => {
  it('commits an HTTPS source and its protected credential together and connects', async () => {
    call.mockResolvedValueOnce({ sources: [], warning: null }).mockResolvedValueOnce([]).mockResolvedValueOnce(null).mockResolvedValueOnce(page);
    const ui = render(SourceBrowser, { onClose: vi.fn(), onDownload: vi.fn() });
    await fireEvent.click(await btn('连接书库'));
    await fireEvent.input(screen.getByLabelText('书库名称'), { target: { value: source.name } });
    await fireEvent.input(screen.getByLabelText('目录地址'), { target: { value: source.baseUrl } });
    const select = screen.getByLabelText('登录方式') as HTMLSelectElement;
    select.selectedIndex = 2;
    await fireEvent.change(select);
    await fireEvent.input(screen.getByLabelText('访问令牌'), { target: { value: 'sample' } });
    await fireEvent.click(await btn('保存并连接'));
    await screen.findByText('明月');
    expect(call.mock.calls.map(c => c[0])).toEqual(['list_sources','list_serial_books','save_source','browse_source']);
    expect(call.mock.calls[2][1]).toMatchObject({ auth: { mode: 'remember', credentials: { kind: 'bearer', token: 'sample' } } });
    expect(JSON.stringify(call.mock.calls[3])).not.toContain('sample');
    ui.unmount();
  });

  it('keeps the catalog editable when legacy credentials are unavailable', async () => {
    call.mockResolvedValueOnce({ sources: [source], warning: '旧凭据文件已保留' }).mockResolvedValueOnce([]);
    const ui = render(SourceBrowser, { onClose: vi.fn(), onDownload: vi.fn() });
    await screen.findByText('旧凭据文件已保留');
    expect(screen.getByText(source.name)).toBeTruthy();
    ui.unmount();
  });

  it('stays in the editor on failure and retries with session-only login', async () => {
    call.mockResolvedValueOnce({ sources: [], warning: null }).mockResolvedValueOnce([]).mockRejectedValueOnce('设备凭据保护不可用')
      .mockResolvedValueOnce(null).mockResolvedValueOnce(page);
    const ui = render(MobileSources, { onClose: vi.fn(), onDownload: vi.fn() });
    await fireEvent.click(await btn('连接书库'));
    await fireEvent.input(screen.getByLabelText('书库名称'), { target: { value: source.name } });
    await fireEvent.input(screen.getByLabelText('目录地址'), { target: { value: source.baseUrl } });
    const select = screen.getByLabelText('登录方式') as HTMLSelectElement;
    select.selectedIndex = 2;
    await fireEvent.change(select);
    await fireEvent.input(screen.getByLabelText('访问令牌'), { target: { value: 'example' } });
    await fireEvent.click(await btn('保存并连接'));
    await screen.findByText('设备凭据保护不可用');
    expect(call.mock.calls).toHaveLength(3);
    await fireEvent.click(screen.getByLabelText('在此设备记住登录凭据'));
    await fireEvent.click(await btn('保存并连接'));
    await screen.findByText('明月');
    expect(call.mock.calls[3][1]).toMatchObject({ auth: { mode: 'session', credentials: { token: 'example' } } });
    ui.unmount();
  });

  it('searches and submits only tickets for download', async () => {
    call.mockResolvedValueOnce({ sources: [source], warning: null }).mockResolvedValueOnce([]).mockResolvedValueOnce(page).mockResolvedValueOnce({ ...page, search: null });
    const onDownload = vi.fn().mockResolvedValue(true);
    const ui = render(MobileSources, { onClose: vi.fn(), onDownload });
    await fireEvent.click(await screen.findByText(source.name));
    await fireEvent.input(await screen.findByLabelText('在书库中搜索'), { target: { value: '明月' } });
    await fireEvent.click(await btn('搜索'));
    await screen.findByText(/搜索“明月”/);
    expect(call.mock.calls[3][1]).toMatchObject({ query: '明月', search });
    await fireEvent.click(await btn('下载 明月 EPUB'));
    await screen.findByText(/已加入本地书架/);
    expect(onDownload.mock.calls[0][0]).toMatchObject({ticket:'42',id:'one'});
    ui.unmount();
  });

  it('orders a selection in feed order and removes a source only after confirmation', async () => {
    const feed = { ...source,kind:'rss' };
    call.mockResolvedValueOnce({ sources: [feed], warning: null }).mockResolvedValueOnce([]).mockResolvedValueOnce({ ...page,search:null, items:[book,{...book,title:'春风',downloads:[{ticket:'43',format:'epub'}]}] }).mockResolvedValueOnce(null).mockResolvedValueOnce({ sources: [], warning: null }).mockResolvedValueOnce([]);
    const onDownload = vi.fn().mockResolvedValue(true);
    const ui = render(SourceBrowser, { onClose:vi.fn(),onDownload });
    await fireEvent.click(await screen.findByText(source.name));
    await fireEvent.click(await screen.findByLabelText('选择春风'));
    await fireEvent.click(screen.getByLabelText('选择明月'));
    await fireEvent.click(await btn('保存选中 · 2'));
    expect(onDownload.mock.calls[0][0]).toMatchObject({ ticket:'42',more:['43'] });
    await fireEvent.click(await btn('编辑'));
    await fireEvent.click(await btn('移除书库'));
    expect(call).toHaveBeenCalledTimes(3);
    await fireEvent.click(await btn('确认移除'));
    await waitFor(() => expect(call).toHaveBeenCalledWith('remove_source',{id:'one'}));
    ui.unmount();
  });

  it('caps aggregate search at four workers and tolerates partial failure',async()=>{
    let running=0,peak=0;
    call.mockImplementation(async (_,args)=>{
      running++; peak=Math.max(peak,running);
      await new Promise(resolve=>setTimeout(resolve,2)); running--;
      if (args && 'id' in args && args.id==='2') throw new Error('denied');
      return page;
    });
    const results=await searchSources(Array.from({length:9},(_,i)=>({...source,id:String(i)})),'query',new AbortController().signal);
    expect(peak).toBe(4);
    expect(results.filter(r=>r.error)).toHaveLength(1);
    expect(results).toHaveLength(9);
  });
});
