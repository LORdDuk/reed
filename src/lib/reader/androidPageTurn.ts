import { tick } from 'svelte';
import type { AndroidReaderMetrics } from '../androidBridge';
import type { PageTurnMode } from '../platform';

// Resolve the start point once. A swipe that started inside the page may finish at the edge.
export function startsInBackGesture(x: number, width: number, metrics?: AndroidReaderMetrics | null) {
  if (!Number.isFinite(x) || !Number.isFinite(width) || width <= 0) return true;
  const scale = metrics && metrics.width > 0 ? width / metrics.width : 0;
  const inset = (pixels = 0) => Math.max(24, Math.ceil(pixels * scale) || 0);
  return x <= inset(metrics?.backLeft) || x >= width - inset(metrics?.backRight);
}

interface Turn {
  track: HTMLElement;
  mode: PageTurnMode;
  from: number;
  to: number;
  stride: number;
  rtl: boolean;
  commit: () => void;
}

const timing = { duration: 220, easing: 'cubic-bezier(.22,.61,.36,1)' };

// Only a user turn may animate. A restore, resize or replacement book cancels any pending snapshot.
export function animatePageTurn({ track, mode, from, to, stride, rtl, commit }: Turn) {
  const stage = track.parentElement;
  const doc = track.ownerDocument;
  const forward = (to > from) !== rtl;
  if (!stage || mode === 'none' || doc.hidden ||
      doc.defaultView?.matchMedia?.('(prefers-reduced-motion: reduce)').matches) {
    commit();
    return;
  }

  // Snapshots preserve the old page under the cover without cloning the chapter DOM.
  // A right-to-left comic also needs snapshots since CSS columns run left to right.
  if ((mode === 'cover' || rtl) && typeof doc.startViewTransition === 'function') {
    let cancelled = false;
    const clear = () => {
      delete stage.dataset.reedTurn;
      stage.style.removeProperty('view-transition-name');
    };
    stage.dataset.reedTurn = mode;
    stage.style.viewTransitionName = `reed-${mode}-${forward ? 'left' : 'right'}`;
    try {
      const transition = doc.startViewTransition(async () => {
        if (!cancelled) commit();
        // Let Svelte flush the new spread before the second snapshot.
        await tick();
      });
      // A WebView may skip a snapshot (e.g. when backgrounded) but still apply the update.
      void transition.ready.catch(() => {});
      const finish = () => { if (!cancelled) clear(); };
      void transition.finished.then(finish, finish);
      return () => {
        cancelled = true;
        clear();
        transition.skipTransition();
      };
    } catch {
      clear();
    }
  }

  commit();
  // Older WebViews can still slide the real column track, or reveal the new page
  // progressively without retaining a second copy of a potentially large chapter.
  if (typeof track.animate !== 'function') return;
  const animation = mode === 'slide' && !rtl
    ? track.animate([from, to].map(i => ({ transform: `translateX(${-i * stride}px)` })), timing)
    : stage.animate([
        {
          clipPath: forward ? 'inset(0 0 0 100%)' : 'inset(0 100% 0 0)',
          transform: `translateX(${forward ? 10 : -10}%)`,
        },
        { clipPath: 'inset(0 0 0 0)', transform: 'translateX(0)' },
      ], timing);
  return () => animation.cancel();
}
