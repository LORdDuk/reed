import { applyAnnotationHighlights, clearAnnotationHighlights } from './annotations';
import { chineseVariantEnhancer } from './chineseVariant';
import { codeBlocksEnhancer } from './enhancers/codeBlocks';
import { mathEnhancer } from './enhancers/math';
import { mermaidEnhancer } from './enhancers/mermaid';
import type {
  Annotation,
  ChineseVariant,
  LightboxMedia,
  RenderedDocument,
  ThemeMode,
} from './types';

export interface EnhanceContext {
  isCancelled: () => boolean;
  theme: ThemeMode;
  chineseVariant?: ChineseVariant;
  annotations?: Annotation[];
  activeAnnotationId?: string | null;
  onAnnotationsResolved?: (res: { rangeMap: Map<string, Range>; orphanedIds: Set<string> }) => void;
  onInspectMedia?: (media: LightboxMedia, element?: Element | null) => void;
  onExportMermaid?: (format: 'svg' | 'png', svgHtml: string, source: string) => void;
  onCleanup?: (fn: () => void) => void;
}

export interface RenderEnhancer {
  id: string;
  enhance(container: HTMLElement, doc: RenderedDocument, ctx: EnhanceContext): Promise<void> | void;
}

const annotationsEnhancer: RenderEnhancer = {
  id: 'annotations',
  enhance(container, doc, ctx) {
    if (!ctx.annotations) return;
    const res = applyAnnotationHighlights(
      container,
      ctx.annotations,
      doc.section?.index ?? null,
      ctx.activeAnnotationId ?? null,
    );
    ctx.onAnnotationsResolved?.(res);
    ctx.onCleanup?.(() => clearAnnotationHighlights());
  },
};

const enhancers: RenderEnhancer[] = [];

export function registerEnhancer(enhancer: RenderEnhancer): void {
  if (!enhancers.some((item) => item.id === enhancer.id)) {
    enhancers.push(enhancer);
  }
}

registerEnhancer(mathEnhancer);
registerEnhancer(mermaidEnhancer);
registerEnhancer(codeBlocksEnhancer);
registerEnhancer(chineseVariantEnhancer);
registerEnhancer(annotationsEnhancer);

export async function runRenderPipeline(
  container: HTMLElement,
  doc: RenderedDocument,
  ctx: EnhanceContext,
): Promise<void> {
  for (const enhancer of enhancers) {
    if (ctx.isCancelled()) return;
    try {
      await enhancer.enhance(container, doc, ctx);
    } catch (err) {
      console.error(`[reed] render enhancer "${enhancer.id}" failed:`, err);
    }
  }
}
