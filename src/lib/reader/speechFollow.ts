export const SPEAKING_CLASS = 'reed-tts-speaking';

// Use individual fragments. A paragraph spanning several columns may have
// a bounding box that covers the viewport even when all its text is elsewhere.
export function visibleSpeechIndex(container: HTMLElement, blocks: HTMLElement[]) {
  const viewport = container.closest('.paged-stage, .reader-scroll')?.getBoundingClientRect();
  if (!viewport?.width || !viewport.height) return 0;
  return Math.max(0, blocks.findIndex(block =>
    Array.from(block.getClientRects()).some(rect =>
      rect.width > 0 && rect.height > 0 &&
      rect.bottom > viewport.top && rect.top < viewport.bottom &&
      rect.right > viewport.left && rect.left < viewport.right,
    ),
  ));
}

export type SpeechFollow = (block: HTMLElement, behavior: ScrollBehavior) => void;

export const scrollToSpeech: SpeechFollow = (block, behavior) => {
  block.scrollIntoView?.({ block: 'center', behavior });
};
