import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import AnnotationsPanel from '../src/lib/components/AnnotationsPanel.svelte';
import MobileChrome from '../src/lib/components/MobileChrome.svelte';
import {
  computePngExportScale,
  exportSvgDocument,
  parseAndSanitizeMermaidSvg,
} from '../src/lib/enhancers/mermaid';

describe('v1.0.0 frontend audit regressions', () => {
  it('dismisses MobileChrome sheet on Escape and exposes modal layer attribute', async () => {
    const onOpenSheet = vi.fn();
    render(MobileChrome, {
      title: '测试文档',
      hasDocument: true,
      progress: 0.4,
      visible: true,
      activeSheet: 'toc',
      onOpenSheet,
      onOpenFind: vi.fn(),
      onToggleFavorite: vi.fn(),
      onToggleReadingLayout: vi.fn(),
    });

    const dialog = screen.getByRole('dialog');
    expect(dialog.getAttribute('data-modal-layer')).toBe('mobile-sheet');

    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(onOpenSheet).toHaveBeenCalledWith(null);
  });

  it('preserves PDF page note draft when save returns false and clears when true', async () => {
    const onCreatePdfPageNote = vi
      .fn<(page: number, color: 'yellow' | 'green' | 'blue' | 'pink', note: string) => Promise<boolean>>()
      .mockResolvedValueOnce(false)
      .mockResolvedValueOnce(true);

    render(AnnotationsPanel, {
      documentPath: 'C:/docs/paper.pdf',
      documentFormat: 'pdf',
      currentPdfPage: 3,
      annotations: [],
      activeAnnotationId: null,
      orphanedIds: new Set<string>(),
      onJump: vi.fn(),
      onUpdate: vi.fn(),
      onDelete: vi.fn(),
      onCreatePdfPageNote,
      onCopyMarkdown: vi.fn(),
      onSaveMarkdown: vi.fn(),
    });

    await fireEvent.click(screen.getByRole('button', { name: /\+ 记第 3 页笔记/ }));
    const textarea = screen.getByPlaceholderText(/记录本页要点或想法/) as HTMLTextAreaElement;
    await fireEvent.input(textarea, { target: { value: '重要推导步骤' } });

    await fireEvent.click(screen.getByRole('button', { name: '保存' }));
    await waitFor(() => expect(onCreatePdfPageNote).toHaveBeenCalledTimes(1));
    expect(textarea.value).toBe('重要推导步骤');

    await fireEvent.click(screen.getByRole('button', { name: '保存' }));
    await waitFor(() => expect(onCreatePdfPageNote).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.queryByPlaceholderText(/记录本页要点或想法/)).toBeNull());
  });

  it('clamps oversized Mermaid PNG scale below 1 and preserves negative viewBox origin on SVG export', () => {
    expect(computePngExportScale(8192, 2000, 2, 4096)).toBe(0.5);
    expect(computePngExportScale(1000, 800, 2, 4096)).toBe(2);

    const svg = exportSvgDocument(
      '<svg viewBox="-20 -40 400 200"><text>Title</text></svg>',
      'light',
    );
    expect(svg).toContain('x="-20"');
    expect(svg).toContain('y="-40"');
    expect(svg).toContain('width="400"');
    expect(svg).toContain('height="200"');
  });

  it('sanitizes Mermaid SVG strictly via inert DOMParser and allowlist before insertion', () => {
    const dirty = [
      '<?xml version="1.0" encoding="UTF-8"?>',
      '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 100 60" onload="alert(1)">',
      '<?xml-stylesheet type="text/xsl" href="evil.xsl"?>',
      '<defs><marker id="arr"><path d="M0 0 L5 5"/></marker></defs>',
      '<style>#mmd-1{marker-end:url(#arr);}</style>',
      '<style>@import url("https://evil.example/a.css");</style>',
      '<script>alert(1)</script>',
      '<foreignObject><div>html</div></foreignObject>',
      '<animate attributeName="href" to="javascript:alert(1)"/>',
      '<set attributeName="onbegin" to="alert(1)"/>',
      '<path d="M0 0 L50 50" marker-end="url(#arr)" style="fill:url(https://evil.example/bg.png)" onclick="alert(1)"/>',
      '<use xlink:href="#arr"/>',
      '<use href="data:image/png;base64,AAAA"/>',
      '<image href="https://evil.example/track.png"/>',
      '<image href="data:image/png;base64,iVBORw0KGgo="/>',
      '</svg>',
    ].join('');

    const sanitized = parseAndSanitizeMermaidSvg(dirty);
    const out = new XMLSerializer().serializeToString(sanitized);
    expect(out).not.toContain('xml-stylesheet');
    expect(out).not.toContain('<script');
    expect(out).not.toContain('foreignObject');
    expect(out).not.toContain('<animate');
    expect(out).not.toContain('<set');
    expect(out).not.toContain('onload');
    expect(out).not.toContain('onclick');
    expect(out).not.toContain('@import');
    expect(out).not.toContain('evil.example');
    expect(out).toContain('marker-end="url(#arr)"');
    expect(out).toContain('url(#arr)');
    expect(out).toContain('data:image/png;base64,iVBORw0KGgo=');
    // Only the valid raster <image> survives; the external <image> is removed
    expect(sanitized.querySelectorAll('image').length).toBe(1);
    // <use> with data: URI had its href stripped; the #arr one kept its xlink:href
    const uses = sanitized.querySelectorAll('use');
    expect(uses[0]?.getAttribute('xlink:href')).toBe('#arr');
    expect(uses[1]?.hasAttribute('href')).toBe(false);
  });
});
