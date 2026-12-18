import type { EnhanceContext, RenderEnhancer } from '../renderPipeline';
import { loadHighlightJsForLanguages, resolveCanonicalLanguage } from './hljsLoader';

function extractCodeLanguage(codeEl: HTMLElement): string | null {
  for (const cls of Array.from(codeEl.classList)) {
    if (cls.startsWith('language-') && cls.length > 'language-'.length) {
      return cls.slice('language-'.length).toLowerCase();
    }
  }
  return null;
}

async function copyTextToClipboard(text: string): Promise<boolean> {
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fallback below
    }
  }

  try {
    const textarea = document.createElement('textarea');
    textarea.value = text;
    textarea.setAttribute('readonly', '');
    textarea.style.position = 'fixed';
    textarea.style.opacity = '0';
    document.body.appendChild(textarea);
    textarea.select();
    const ok = document.execCommand('copy');
    textarea.remove();
    return ok;
  } catch {
    return false;
  }
}

export const codeBlocksEnhancer: RenderEnhancer = {
  id: 'reed-code-blocks',
  async enhance(container: HTMLElement, _doc, ctx: EnhanceContext): Promise<void> {
    const candidates = Array.from(container.querySelectorAll<HTMLElement>('pre > code')).filter(
      (codeEl) => {
        if (codeEl.classList.contains('language-mermaid')) return false;
        if (codeEl.hasAttribute('data-math-style')) return false;
        if (codeEl.closest('.reed-code-block')) return false;
        return true;
      },
    );

    if (candidates.length === 0) return;

    const neededLangs = new Set<string>();
    for (const el of candidates) {
      const lang = extractCodeLanguage(el);
      const canonical = lang ? resolveCanonicalLanguage(lang) : null;
      if (canonical) {
        neededLangs.add(canonical);
      }
    }
    const hljs = neededLangs.size > 0 ? await loadHighlightJsForLanguages(neededLangs) : null;
    if (ctx.isCancelled()) return;

    const resetTimers = new Set<ReturnType<typeof setTimeout>>();
    ctx.onCleanup?.(() => {
      for (const timer of resetTimers) {
        clearTimeout(timer);
      }
      resetTimers.clear();
    });

    const syncCallbacks = new Map<HTMLElement, () => void>();
    const ro =
      typeof ResizeObserver !== 'undefined'
        ? new ResizeObserver((entries) => {
            for (const entry of entries) {
              syncCallbacks.get(entry.target as HTMLElement)?.();
            }
          })
        : null;
    if (ro) {
      ctx.onCleanup?.(() => {
        ro.disconnect();
        syncCallbacks.clear();
      });
    }

    for (const codeEl of candidates) {
      if (ctx.isCancelled()) return;
      const preEl = codeEl.parentElement;
      if (!preEl || preEl.tagName !== 'PRE') continue;

      const lang = extractCodeLanguage(codeEl);
      const rawText = codeEl.textContent ?? '';

      if (hljs && lang && hljs.getLanguage(lang)) {
        const result = hljs.highlight(rawText, { language: lang, ignoreIllegals: true });
        codeEl.innerHTML = result.value;
        codeEl.classList.add('hljs');
      }

      const wrapper = document.createElement('div');
      wrapper.className = 'reed-code-block';

      const header = document.createElement('div');
      header.className = 'reed-code-header';

      const langBadge = document.createElement('span');
      langBadge.className = 'reed-code-lang';
      langBadge.textContent = lang ?? 'code';

      const copyBtn = document.createElement('button');
      copyBtn.type = 'button';
      copyBtn.className = 'reed-copy-btn';
      copyBtn.textContent = '复制';
      copyBtn.setAttribute('aria-label', '复制代码');

      let resetTimer: ReturnType<typeof setTimeout> | null = null;
      copyBtn.addEventListener('click', () => {
        void copyTextToClipboard(rawText).then((ok) => {
          copyBtn.textContent = ok ? '已复制' : '复制失败';
          copyBtn.classList.toggle('copied', ok);
          if (resetTimer) {
            clearTimeout(resetTimer);
            resetTimers.delete(resetTimer);
          }
          resetTimer = setTimeout(() => {
            copyBtn.textContent = '复制';
            copyBtn.classList.remove('copied');
            if (resetTimer) {
              resetTimers.delete(resetTimer);
            }
            resetTimer = null;
          }, 1600);
          resetTimers.add(resetTimer);
        });
      });

      header.append(langBadge, copyBtn);

      preEl.replaceWith(wrapper);
      wrapper.append(header, preEl);

      const syncScrollHint = () => {
        const hasMoreRight = preEl.scrollWidth - preEl.clientWidth - preEl.scrollLeft > 4;
        wrapper.classList.toggle('has-scroll-right', hasMoreRight);
      };

      requestAnimationFrame(syncScrollHint);
      preEl.addEventListener('scroll', syncScrollHint, { passive: true });
      if (ro) {
        syncCallbacks.set(preEl, syncScrollHint);
        ro.observe(preEl);
      }
    }
  },
};
