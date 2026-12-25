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

export interface TtsController {
  getVoices(): TtsVoiceOption[];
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

export function createTtsController(onStateChange: (state: TtsState) => void): TtsController {
  const supported = hasSpeechSynthesis();
  let blocks: HTMLElement[] = [];
  let activeEl: HTMLElement | null = null;
  let utteranceEpoch = 0;
  let destroyed = false;
  let pendingSpeakTimer: ReturnType<typeof setTimeout> | null = null;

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

  function pickVoice(): SpeechSynthesisVoice | null {
    if (!supported) return null;
    const voices = window.speechSynthesis.getVoices();
    if (voices.length === 0) return null;
    if (state.voiceURI) {
      const exact = voices.find((v) => v.voiceURI === state.voiceURI);
      if (exact) return exact;
    }
    return (
      voices.find((v) => /^zh/i.test(v.lang)) ??
      voices.find((v) => v.default) ??
      voices[0] ??
      null
    );
  }

  function cancelSpeech() {
    if (!supported) return;
    try {
      window.speechSynthesis.cancel();
    } catch {
      // Ignore synthesis cancel errors
    }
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

    const voice = pickVoice();
    state = {
      ...state,
      speaking: true,
      paused: false,
      currentIndex: index,
      totalBlocks: blocks.length,
      voiceURI: !state.voiceURI && voice ? voice.voiceURI : state.voiceURI,
    };
    emit();

    let utt: SpeechSynthesisUtterance;
    try {
      utt = new window.SpeechSynthesisUtterance(text);
      utt.rate = state.rate;
      if (voice) {
        utt.voice = voice;
      }
      utt.onend = () => {
        if (myEpoch !== utteranceEpoch) return;
        if (index + 1 < blocks.length) {
          speakBlock(index + 1);
        } else {
          stop();
        }
      };
      utt.onerror = () => {
        if (myEpoch !== utteranceEpoch) return;
        stop();
      };
    } catch {
      stop();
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
            stop();
          }
        }, 0);
      } else {
        cancelSpeech();
        synth.speak(utt);
      }
    } catch {
      stop();
    }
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
    try {
      window.speechSynthesis.pause();
      state = { ...state, paused: true };
      emit();
    } catch {
      // Ignore pause errors
    }
  }

  function resume() {
    if (!supported || !state.speaking || !state.paused) return;
    try {
      window.speechSynthesis.resume();
      state = { ...state, paused: false };
      emit();
    } catch {
      // Ignore resume errors
    }
  }

  function stop() {
    const wasActive =
      state.speaking || state.paused || state.currentIndex !== 0 || state.totalBlocks !== 0;
    utteranceEpoch += 1;
    if (pendingSpeakTimer !== null) {
      clearTimeout(pendingSpeakTimer);
      pendingSpeakTimer = null;
    }
    cancelSpeech();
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
      stop();
    },
  };
}
