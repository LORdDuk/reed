import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import PdfView from '../src/lib/components/PdfView.svelte';
import type { ReadingPosition, RenderedDocument } from '../src/lib/types';

const pdf = vi.hoisted(() => ({
  load: vi.fn(),
  text: vi.fn(),
  cancelText: vi.fn(),
}));

vi.mock('pdfjs-dist/legacy/build/pdf.mjs', () => ({
  getDocument: pdf.load,
  GlobalWorkerOptions: { workerSrc: '' },
  PDFDataRangeTransport: class {},
  RenderingCancelledException: class extends Error {},
  setLayerDimensions: vi.fn(),
  TextLayer: class {
    constructor(private params: { container: HTMLElement }) {}
    async render() {
      this.params.container.textContent = '可选文本';
      await pdf.text();
    }
    cancel() { pdf.cancelText(); }
  },
}));

function page() {
  return {
    rotate: 0,
    getViewport: vi.fn(({ scale }: { scale: number }) => ({
      scale, width: 500 * scale, height: 700 * scale, convertToViewportRectangle: (r: number[]) => r,
    })),
    cleanup: vi.fn(), streamTextContent: vi.fn(),
    getAnnotations: vi.fn(async (): Promise<unknown[]> => []),
    render: vi.fn(() => ({ promise: Promise.resolve(), cancel: vi.fn() })),
  };
}

function mount(pages = [page()], initialPosition: ReadingPosition | null = null) {
  const ready = vi.fn();
  const destroy = vi.fn(async () => {});
  const document = {
    numPages: pages.length, getPage: vi.fn(async (n: number) => pages[n - 1]),
    getOutline: vi.fn(async () => []), destroy,
  };
  pdf.load.mockReturnValue({ promise: Promise.resolve(document), destroy });
  const ui = render(PdfView, {
    document: { path: 'a.pdf', format: 'pdf', resourceUrl: 'asset://a.pdf', fileSizeBytes: 12 } as RenderedDocument,
    initialPosition, onDocumentReady: ready, mobileMode: true, onPositionChange: vi.fn(), onActiveHeadingChange: vi.fn(),
    onProgressChange: vi.fn(), onOutlineLoaded: vi.fn(),
  });
  const slot = (n: number) => ui.container.querySelector<HTMLElement>(`[data-page="${n}"]`)!;
  const canvas = (n: number) => slot(n).querySelector<HTMLCanvasElement>('.pdf-canvas')!;
  return { ...ui, slot, canvas, destroy, ready };
}

beforeEach(() => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(new Uint8Array([1]))));
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({} as CanvasRenderingContext2D);
  const rect = HTMLElement.prototype.getBoundingClientRect;
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    if (this.dataset.page) return new DOMRect(0, (Number(this.dataset.page) - 1) * 714, 500, 700);
    return rect.call(this);
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  pdf.text.mockReset();
});

it.each(['canvas', 'render', 'text', 'worker abort'])('releases a failed %s and retries without reloading the PDF', async kind => {
  const first = page();
  if (kind === 'canvas') vi.mocked(HTMLCanvasElement.prototype.getContext).mockReturnValueOnce(null);
  if (kind === 'render') first.render.mockImplementationOnce(() => ({
    promise: Promise.reject(new Error('绘制失败')), cancel: vi.fn(),
  }));
  if (kind === 'text') pdf.text.mockRejectedValueOnce(new Error('文字层损坏'));
  if (kind === 'worker abort') pdf.text.mockRejectedValueOnce(Object.assign(new Error('流提前结束'), {
    name: 'AbortException',
  }));
  const ui = mount([first]);
  await waitFor(() => expect(first.cleanup).toHaveBeenCalledTimes(1));
  expect(ui.canvas(1).width).toBe(0);
  expect(ui.canvas(1).height).toBe(0);
  expect(ui.slot(1).querySelector('.textLayer')?.textContent).toBe('');
  await fireEvent.click(screen.getByRole('button', { name: /重试.*第 1 页/ }));
  await waitFor(() => expect(first.getAnnotations).toHaveBeenCalledOnce());
  expect(ui.canvas(1).width).toBeGreaterThan(0);
  expect(ui.slot(1).querySelector('.textLayer')?.textContent).toBe('可选文本');
  expect(screen.queryByRole('button', { name: /重试/ })).toBeNull();
  ui.unmount();
  await waitFor(() => expect(ui.destroy).toHaveBeenCalledTimes(1));
  expect(first.cleanup).toHaveBeenCalledTimes(2);
});

it('removes annotation buttons and ignores late link results after page eviction and reuse', async () => {
  const pages = Array.from({ length: 8 }, page);
  let done!: (value: unknown[]) => void;
  const links = new Promise<unknown[]>(resolve => { done = resolve; });
  const link = (name: string) => ({ subtype: 'Link', rect: [1, 2, 30, 40], url: 'https://example.com/' + name });
  pages[0].getAnnotations.mockReturnValueOnce(links).mockResolvedValueOnce([link('new')]);
  const ui = mount(pages);
  await waitFor(() => expect(pages[0].getAnnotations).toHaveBeenCalledOnce());
  const ann = ui.slot(1).querySelector('.pdf-annot-layer')!;
  ann.appendChild(document.createElement('button'));
  ui.component.jumpToCheckpoint(7, 0);
  await waitFor(() => expect(pages[0].cleanup).toHaveBeenCalledOnce());
  expect(ui.canvas(1).width).toBe(0);
  expect(ann.childElementCount).toBe(0);
  ui.component.jumpToCheckpoint(1, 0);
  const url = () => ui.slot(1).querySelector<HTMLElement>('[data-pdf-link-url]')?.dataset.pdfLinkUrl;
  await waitFor(() => expect(url()).toMatch(/new$/));
  done([link('old')]);
  await links;
  expect(url()).toMatch(/new$/);
});

it('does not clear a new render when a cancelled task settles after zoom', async () => {
  const first = page();
  let reject!: (reason: Error) => void;
  const pending = new Promise<void>((_, fail) => { reject = fail; });
  const cancel = vi.fn();
  first.render.mockReturnValueOnce({ promise: pending, cancel });
  const ui = mount([first]);
  await waitFor(() => expect(first.render).toHaveBeenCalledOnce());
  ui.component.runMobileAction('in');
  await waitFor(() => expect(first.getAnnotations).toHaveBeenCalledOnce());
  const width = ui.canvas(1).width;
  expect(width).toBeGreaterThan(0);
  expect(cancel).toHaveBeenCalledOnce();
  reject(new Error('旧渲染已取消'));
  await pending.catch(() => {});
  expect(ui.canvas(1).width).toBe(width);
  expect(first.cleanup).toHaveBeenCalledOnce();
  expect(screen.queryByRole('button', { name: /重试/ })).toBeNull();
});

it('releases the loading task and page immediately if initial measurement fails', async () => {
  const first = page();
  first.getViewport.mockImplementationOnce(() => { throw new Error('页尺寸损坏'); });
  const ui = mount([first]);
  await screen.findByText(/页尺寸损坏/);
  await waitFor(() => expect(ui.destroy).toHaveBeenCalledTimes(1));
  expect(first.cleanup).toHaveBeenCalledTimes(1);
});

it('does not accumulate a page offset across reopens when a scrollbar narrows the PDF', async () => {
  // First layout is 400px wide. Once all page slots exist WebView reserves
  // 2px for its scrollbar, changing the measured height of every earlier page.
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(function (this: HTMLElement) {
    return this.querySelector('.pdf-page-slot') ? 398 : 400;
  });
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(580);
  vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(6000);
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
    return parseInt(this.style.height) || 0;
  });
  vi.mocked(HTMLElement.prototype.getBoundingClientRect).mockImplementation(function (this: HTMLElement) {
    if (!this.dataset.page) return new DOMRect(0, 0, 398, 580);
    const top = 20 + (Number(this.dataset.page) - 1) * (this.offsetHeight + 18);
    return new DOMRect(0, top - this.closest('.pdf-scroll')!.scrollTop, 334, this.offsetHeight);
  });
  let pos: ReadingPosition = {
    sectionIndex: 7, scrollRatio: .64, pageOffsetRatio: .25, scrollTop: 0, activeHeadingId: 'pdf-page-8', updatedAt: 1,
  };
  for (let attempt = 0; attempt < 3; attempt++) {
    const ui = mount(Array.from({ length: 12 }, page), pos);
    await waitFor(() => expect(ui.ready).toHaveBeenCalledOnce());
    const slot = ui.slot(8);
    expect(slot.offsetHeight).toBe(468);
    expect(slot.getBoundingClientRect().top).toBe(-117);
    pos = ui.component.captureCurrentPosition()!;
    expect(pos).toMatchObject({ sectionIndex: 7, pageOffsetRatio: .25 });
    ui.unmount();
  }
});
