import { codeBlocksEnhancer } from './enhancers/codeBlocks';
import { mathEnhancer } from './enhancers/math';
import { mermaidEnhancer } from './enhancers/mermaid';
import type { LightboxMedia, RenderedDocument, ThemeMode } from './types';

export interface EnhanceContext {
  isCancelled: () => boolean;
  theme: ThemeMode;
  onInspectMedia?: (media: LightboxMedia) => void;
  onCleanup?: (fn: () => void) => void;
}

export interface RenderEnhancer {
  id: string;
  enhance(container: HTMLElement, doc: RenderedDocument, ctx: EnhanceContext): Promise<void> | void;
}

const enhancers: RenderEnhancer[] = [];

export function registerEnhancer(enhancer: RenderEnhancer): void {
  if (!enhancers.some((item) => item.id === enhancer.id)) {
    enhancers.push(enhancer);
  }
}

registerEnhancer(mathEnhancer);
registerEnhancer(mermaidEnhancer);
registerEnhancer(codeBlocksEnhancer);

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
