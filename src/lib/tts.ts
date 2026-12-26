import {
  androidTtsGetVoices,
  androidTtsSpeak,
  androidTtsStop,
  listenAndroidTtsEvent,
} from './androidBridge';

export interface TtsVoiceOption {
  voiceURI: string;
  name: string;
  lang: string;
  default: boolean;
}

export interface TtsState {
  supported: boolean;
  speaking: boolean;
  paused: boolean;
  rate: number;
  voiceURI: string;
  currentIndex: number;
  totalBlocks: number;
}

export interface TtsBackend {
  supported: boolean;
  getVoices(): TtsVoiceOption[];
  refreshVoices?(): Promise<TtsVoiceOption[]>;
  speak(
    text: string,
    rate: number,
    voiceURI: string,
    onEnd: () => void,
    onError: () => void,
  ): void;
  pause(): void;
  resume(): void;
  stop(): void;
  destroy?(): void;
}

export interface TtsControllerOptions {
  backend?: TtsBackend;
  preferAndroidNative?: boolean;
}

const BLOCK_SELECTOR = 'h1, h2, h3, h4, h5, h6, p, li, blockquote, .txt-para, .reed-log-text';
const SKIP_ANCESTOR_SELECTOR = 'pre, code, .katex, .reed-mermaid-block, [aria-hidden="true"]';
const SPEAKING_CLASS = 'reed-tts-speaking';

function hasSpeechSynthesis(): boolean {
  return (
    typeof window !== 'undefined' &&
    typeof window.speechSynthesis === 'object' &&
    window.speechSynthesis !== null &&
    typeof window.SpeechSynthesisUtterance === 'function'
  );
}

export function extractReadableBlocks(container: HTMLElement): HTMLElement[] {
  const candidates = Array.from(container.querySelectorAll<HTMLElement>(BLOCK_SELECTOR));
  const selected: HTMLElement[] = [];
  const selectedSet = new Set<HTMLElement>();

  for (const el of candidates) {
    if (el.closest(SKIP_ANCESTOR_SELECTOR) !== null) continue;
    // Skip block containers that wrap already-collected child blocks to prevent double reading.
    if (el.tagName === 'BLOCKQUOTE' && el.querySelector('p, li, h1, h2, h3, h4, h5, h6') !== null) {
      continue;
    }
    if (el.tagName === 'LI' && el.querySelector('p, li') !== null) {
      continue;
    }
    let hasSelectedAncestor = false;
    let parent = el.parentElement;
    while (parent && parent !== container) {
      if (selectedSet.has(parent)) {
        hasSelectedAncestor = true;
        break;
      }
      parent = parent.parentElement;
    }
    if (hasSelectedAncestor) continue;
    const text = (el.textContent ?? '').replace(/\s+/g, ' ').trim();
    if (!text) continue;
    selected.push(el);
    selectedSet.add(el);
  }

  return selected;
}

export function createWebSpeechTtsBackend(): TtsBackend {
  const supported = hasSpeechSynthesis();
  let utteranceEpoch = 0;
  let pendingSpeakTimer: ReturnType<typeof setTimeout> | null = null;
  let destroyed = false;

  function cancelSpeech() {
    if (!supported) return;
    try {
      window.speechSynthesis.cancel();
    } catch {
      // Ignore synthesis cancel errors
    }
  }

  function getVoices(): TtsVoiceOption[] {
    if (!supported) return [];
    try {
      return window.speechSynthesis.getVoices().map((v) => ({
        voiceURI: v.voiceURI,
        name: v.name,
        lang: v.lang,
        default: v.default,
      }));
    } catch {
      return [];
    }
  }

  function pickNativeVoice(voiceURI: string): SpeechSynthesisVoice | null {
    if (!supported) return null;
    const voices = window.speechSynthesis.getVoices();
    if (voices.length === 0) return null;
    if (voiceURI) {
      const exact = voices.find((v) => v.voiceURI === voiceURI);
      if (exact) return exact;
    }
    return (
      voices.find((v) => /^zh/i.test(v.lang)) ??
      voices.find((v) => v.default) ??
      voices[0] ??
      null
    );
  }

  return {
    supported,
    getVoices,
    async refreshVoices() {
      return getVoices();
    },
    speak(text, rate, voiceURI, onEnd, onError) {
      if (!supported) {
        onError();
        return;
      }
      const myEpoch = ++utteranceEpoch;
      let utt: SpeechSynthesisUtterance;
      try {
        utt = new window.SpeechSynthesisUtterance(text);
        utt.rate = rate;
        const voice = pickNativeVoice(voiceURI);
        if (voice) utt.voice = voice;
        utt.onend = () => {
          if (myEpoch === utteranceEpoch) onEnd();
        };
        utt.onerror = () => {
          if (myEpoch === utteranceEpoch) onError();
        };
      } catch {
        onError();
        return;
      }

      if (pendingSpeakTimer !== null) {
        clearTimeout(pendingSpeakTimer);
        pendingSpeakTimer = null;
      }
      try {
        const synth = window.speechSynthesis;
        if (synth.speaking || synth.pending) {
          cancelSpeech();
          pendingSpeakTimer = setTimeout(() => {
            pendingSpeakTimer = null;
            if (destroyed || myEpoch !== utteranceEpoch) return;
            try {
              window.speechSynthesis.speak(utt);
            } catch {
              onError();
            }
          }, 0);
        } else {
          cancelSpeech();
          synth.speak(utt);
        }
      } catch {
        onError();
      }
    },
    pause() {
      if (!supported) return;
      try {
        window.speechSynthesis.pause();
      } catch {
        // Ignore pause errors
      }
    },
    resume() {
      if (!supported) return;
      try {
        window.speechSynthesis.resume();
      } catch {
        // Ignore resume errors
      }
    },
    stop() {
      utteranceEpoch += 1;
      if (pendingSpeakTimer !== null) {
        clearTimeout(pendingSpeakTimer);
        pendingSpeakTimer = null;
      }
      cancelSpeech();
    },
    destroy() {
      destroyed = true;
      utteranceEpoch += 1;
      if (pendingSpeakTimer !== null) {
        clearTimeout(pendingSpeakTimer);
        pendingSpeakTimer = null;
      }
      cancelSpeech();
    },
  };
}

export function createAndroidNativeTtsBackend(): TtsBackend {
  let cachedVoices: TtsVoiceOption[] = [];
  let seq = 0;
  let activeId: string | null = null;
  let activeCallbacks: { onEnd: () => void; onError: () => void } | null = null;
  let unlisten: (() => void) | null = null;
  let listenerPromise: Promise<void> | null = null;
  let destroyed = false;

  function ensureListener(): Promise<void> {
    if (listenerPromise) return listenerPromise;
    listenerPromise = listenAndroidTtsEvent((ev) => {
      if (destroyed || !activeId || ev.utteranceId !== activeId) return;
      const cbs = activeCallbacks;
      activeId = null;
      activeCallbacks = null;
      if (ev.type === 'done') {
        cbs?.onEnd();
      } else {
        cbs?.onError();
      }
    }).then((fn) => {
      if (destroyed) {
        fn();
      } else {
        unlisten = fn;
      }
    });
    return listenerPromise;
  }

  return {
    supported: true,
    getVoices() {
      return [...cachedVoices];
    },
    async refreshVoices() {
      const voices = await androidTtsGetVoices();
      cachedVoices = voices;
      return [...cachedVoices];
    },
    speak(text, rate, voiceURI, onEnd, onError) {
      if (destroyed) return;
      seq += 1;
      const myId = `reed-tts-${Date.now()}-${seq}`;
      activeId = myId;
      activeCallbacks = { onEnd, onError };
      void ensureListener().then(() => {
        if (destroyed || activeId !== myId) return;
        void androidTtsSpeak(text, rate, voiceURI || null, myId).catch(() => {
          if (activeId === myId) {
            const cbs = activeCallbacks;
            activeId = null;
            activeCallbacks = null;
            cbs?.onError();
          }
        });
      });
    },
    pause() {
      activeId = null;
      activeCallbacks = null;
      void androidTtsStop();
    },
    resume() {
      // Handled by controller re-speaking current block when paused.
    },
    stop() {
      activeId = null;
      activeCallbacks = null;
      void androidTtsStop();
    },
    destroy() {
      destroyed = true;
      activeId = null;
      activeCallbacks = null;
      unlisten?.();
      unlisten = null;
      void androidTtsStop();
    },
  };
}

export interface TtsController {
  getVoices(): TtsVoiceOption[];
  refreshVoices(): Promise<TtsVoiceOption[]>;
  start(container: HTMLElement, startIndex?: number): boolean;
  pause(): void;
  resume(): void;
  stop(): void;
  step(delta: 1 | -1): void;
  setRate(rate: number): void;
  setVoice(voiceURI: string): void;
  getState(): TtsState;
  destroy(): void;
}

export function createTtsController(
  onStateChange: (state: TtsState) => void,
  options?: TtsControllerOptions,
): TtsController {
  const isAndroidBackend = Boolean(options?.preferAndroidNative && !options?.backend);
  const backend: TtsBackend =
    options?.backend ??
    (options?.preferAndroidNative ? createAndroidNativeTtsBackend() : createWebSpeechTtsBackend());
  const supported = backend.supported;
  let blocks: HTMLElement[] = [];
  let activeEl: HTMLElement | null = null;
  let utteranceEpoch = 0;
  let destroyed = false;

  let state: TtsState = {
    supported,
    speaking: false,
    paused: false,
    rate: 1.0,
    voiceURI: '',
    currentIndex: 0,
    totalBlocks: 0,
  };

  function emit() {
    onStateChange({ ...state });
  }

  function clearHighlight() {
    if (activeEl) {
      activeEl.classList.remove(SPEAKING_CLASS);
      activeEl = null;
    }
  }

  function getVoices(): TtsVoiceOption[] {
    return backend.getVoices();
  }

  async function refreshVoices(): Promise<TtsVoiceOption[]> {
    if (backend.refreshVoices) {
      return backend.refreshVoices();
    }
    return backend.getVoices();
  }

  function pickVoiceURI(): string {
    const voices = backend.getVoices();
    if (state.voiceURI) {
      const exact = voices.find((v) => v.voiceURI === state.voiceURI);
      if (exact) return exact.voiceURI;
    }
    const preferred =
      voices.find((v) => /^zh/i.test(v.lang)) ?? voices.find((v) => v.default) ?? voices[0];
    return preferred?.voiceURI ?? '';
  }

  function speakBlock(index: number) {
    if (!supported) return;
    if (index < 0 || index >= blocks.length) {
      stop();
      return;
    }
    const myEpoch = ++utteranceEpoch;
    clearHighlight();
    const el = blocks[index];
    const text = (el.textContent ?? '').replace(/\s+/g, ' ').trim();
    if (!text) {
      speakBlock(index + 1);
      return;
    }

    activeEl = el;
    el.classList.add(SPEAKING_CLASS);
    el.scrollIntoView?.({ block: 'center', behavior: 'smooth' });

    const chosenVoiceURI = pickVoiceURI();
    state = {
      ...state,
      speaking: true,
      paused: false,
      currentIndex: index,
      totalBlocks: blocks.length,
      voiceURI: chosenVoiceURI,
    };
    emit();

    backend.speak(
      text,
      state.rate,
      chosenVoiceURI,
      () => {
        if (myEpoch !== utteranceEpoch) return;
        if (index + 1 < blocks.length) {
          speakBlock(index + 1);
        } else {
          stop();
        }
      },
      () => {
        if (myEpoch !== utteranceEpoch) return;
        stop();
      },
    );
  }

  function start(container: HTMLElement, startIndex = 0): boolean {
    if (!supported) {
      state = { ...state, supported: false, speaking: false, paused: false };
      emit();
      return false;
    }
    const extracted = extractReadableBlocks(container);
    if (extracted.length === 0) {
      stop();
      return false;
    }
    blocks = extracted;
    const clamped = Math.min(blocks.length - 1, Math.max(0, startIndex));
    speakBlock(clamped);
    return true;
  }

  function pause() {
    if (!supported || !state.speaking || state.paused) return;
    backend.pause();
    state = { ...state, paused: true };
    emit();
  }

  function resume() {
    if (!supported || !state.speaking || !state.paused) return;
    if (isAndroidBackend) {
      speakBlock(state.currentIndex);
      return;
    }
    backend.resume();
    state = { ...state, paused: false };
    emit();
  }

  function stop() {
    const wasActive =
      state.speaking || state.paused || state.currentIndex !== 0 || state.totalBlocks !== 0;
    utteranceEpoch += 1;
    backend.stop();
    clearHighlight();
    blocks = [];
    state = {
      ...state,
      speaking: false,
      paused: false,
      currentIndex: 0,
      totalBlocks: 0,
    };
    if (!destroyed && wasActive) {
      emit();
    }
  }

  function step(delta: 1 | -1) {
    if (!state.speaking || blocks.length === 0) return;
    const next = Math.min(blocks.length - 1, Math.max(0, state.currentIndex + delta));
    if (next !== state.currentIndex || state.paused) {
      speakBlock(next);
    }
  }

  function setRate(rate: number) {
    const clamped = Math.min(2.0, Math.max(0.5, Math.round(rate * 100) / 100));
    state = { ...state, rate: clamped };
    emit();
    if (state.speaking && blocks.length > 0 && !state.paused) {
      speakBlock(state.currentIndex);
    }
  }

  function setVoice(voiceURI: string) {
    state = { ...state, voiceURI };
    emit();
    if (state.speaking && blocks.length > 0 && !state.paused) {
      speakBlock(state.currentIndex);
    }
  }

  return {
    getVoices,
    refreshVoices,
    start,
    pause,
    resume,
    stop,
    step,
    setRate,
    setVoice,
    getState: () => ({ ...state }),
    destroy() {
      destroyed = true;
      utteranceEpoch += 1;
      clearHighlight();
      blocks = [];
      backend.destroy?.();
    },
  };
}
