// Native <dialog> has an implicit role. Attribute selectors alone miss the
// browser's top layer, so background shortcuts must also check its open state.
const nativeDialogSelector = 'dialog[open]';
const modalSelector = `${nativeDialogSelector}, [role="dialog"][aria-modal="true"]`;

// A custom modal would match hasOpenModal() itself. Only the native top layer
// should preempt its own focus trap and Escape handler.
export function hasNativeDialog(): boolean {
  return document.querySelector(nativeDialogSelector) !== null;
}

export function hasOpenModal(otherLayers?: string): boolean {
  return document.querySelector(otherLayers ? `${modalSelector}, ${otherLayers}` : modalSelector) !== null;
}
