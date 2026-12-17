import type { RenderedDocument } from './types';

/**
 * Post-render DOM enhancement slot.
 *
 * v0.1 deliberately registers zero enhancers here.
 * Future milestones can register enhancers for:
 * - KaTeX math rendering
 * - Mermaid lazy diagram rendering
 * - Annotation highlight re-anchoring
 */
export interface RenderEnhancer {
  id: string;
  enhance(container: HTMLElement, doc: RenderedDocument): Promise<void> | void;
}

const enhancers: RenderEnhancer[] = [];

export function registerEnhancer(enhancer: RenderEnhancer): void {
  if (!enhancers.some((item) => item.id === enhancer.id)) {
    enhancers.push(enhancer);
  }
}

export async function runRenderPipeline(
  container: HTMLElement,
  doc: RenderedDocument,
): Promise<void> {
  for (const enhancer of enhancers) {
    await enhancer.enhance(container, doc);
  }
}
