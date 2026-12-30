import {
  androidTtsCommand,
  androidTtsGetVoices,
  listenAndroidTtsEvent,
  type AndroidTtsEvent,
  type AndroidTtsRequest,
} from '../androidBridge';
import type { TtsController, TtsState, TtsVoiceOption } from '../tts';

import { SPEAKING_CLASS, scrollToSpeech, visibleSpeechIndex, type SpeechFollow } from './speechFollow';

// Android owns the queue. The WebView only projects events for its current document.
export function createAndroidSpeechController(
  emit: (next: TtsState) => void,
  extract: (container: HTMLElement) => HTMLElement[],
  onError?: (message: string) => void,
  follow: SpeechFollow = scrollToSpeech,
): TtsController {
  let state: TtsState = {
    supported: true, speaking: false, paused: false, rate: 1, voiceURI: '',
    currentIndex: 0, totalBlocks: 0, sleep: 0,
  };
  let voices: TtsVoiceOption[] = [];
  let active: { id: string; article: HTMLElement | null; blocks: HTMLElement[] } | null = null;
  let attachment: { id: string; stop: boolean } | null = null;
  const newId = () => crypto.getRandomValues(new Uint32Array(4)).join('-');
  let highlight: HTMLElement | null = null;
  let completedWhileHidden: AndroidTtsEvent | null = null;
  let destroyed = false;
  let unlisten: (() => void) | undefined;
  let commands = Promise.resolve();

  function update(patch: Partial<TtsState>) {
    state = { ...state, ...patch };
    if (!destroyed) emit({ ...state });
  }

  function reset() {
    active = null;
    attachment = null;
    completedWhileHidden = null;
    highlight?.classList.remove(SPEAKING_CLASS);
    highlight = null;
    update({ backgroundTitle: undefined, speaking: false, paused: false, currentIndex: 0, totalBlocks: 0, sleep: 0 });
  }

  function receive(event: AndroidTtsEvent) {
    if (destroyed) return;
    if (event.attachId) {
      if (event.attachId !== attachment?.id || active) return;
      const { stop } = attachment;
      attachment = null;
      if (!event.totalBlocks || (event.type !== 'playing' && event.type !== 'paused')) return;
      if (stop) {
        send({ action: 'stop', sessionId: event.sessionId });
        return;
      }
      // The new WebView starts on the shelf. Do not scroll or associate a different
      // document with the native session. The floating controls can still drive it.
      active = { id: event.sessionId, article: null, blocks: [] };
      update({
        speaking: true, paused: event.type === 'paused', currentIndex: event.index,
        totalBlocks: event.totalBlocks, sleep: event.sleep, rate: event.rate ?? 1,
        voiceURI: event.voiceId ?? '', backgroundTitle: event.title,
      });
      return;
    }
    if (!active || active.id !== event.sessionId) return;
    if (event.type !== 'playing' && event.type !== 'paused') {
      // A timer or a media STOP can end playback while the WebView is suspended.
      // A sync with no live service has index -1. Local stops already cleared active.
      if ((event.type === 'done' || event.type === 'stopped') && active.article && event.index >= 0) {
        if (document.hidden) {
          completedWhileHidden = event;
          return;
        }
        const last = active.blocks[event.index];
        if (last && last !== highlight && active.article.contains(last)) {
          follow(last, 'instant');
        }
      }
      reset();
      if (event.type === 'unavailable') {
        onError?.('没有可用的离线语音。请在系统的“文字转语音”设置中选择引擎并安装语音包。');
      } else if (event.type === 'error') {
        onError?.('朗读中断，请检查系统语音服务和音频占用。');
      }
      return;
    }
    if (!active.article) {
      update({ paused: event.type === 'paused', currentIndex: event.index, sleep: event.sleep });
      return;
    }
    const el = active.blocks[event.index];
    if (!el || !active.article.contains(el)) {
      stop();
      return;
    }
    if (!document.hidden && el !== highlight) {
      highlight?.classList.remove(SPEAKING_CLASS);
      highlight = el;
      el.classList.add(SPEAKING_CLASS);
      follow(el, 'instant');
    }
    update({ paused: event.type === 'paused', currentIndex: event.index, sleep: event.sleep });
  }

  // Serialize bridge calls across book changes, including a stop during listener registration.
  function send(request: AndroidTtsRequest, cleanup = false) {
    const { sessionId, action } = request;
    commands = commands.then(async () => {
      const current = () => (action === 'attach' ? attachment?.id : active?.id) === sessionId;
      if (action !== 'stop' && !current()) return;
      if ((action === 'start' || action === 'attach') && !unlisten) {
        const release = await listenAndroidTtsEvent(receive);
        if (destroyed) return release();
        unlisten = release;
        if (!current()) return;
      }
      await androidTtsCommand(request);
    }).catch((error) => {
      if (action === 'attach') {
        if (attachment?.id === sessionId) attachment = null;
      } else if (action === 'stop') {
        if (!cleanup && !destroyed && !active) onError?.('未能确认停止，请从通知栏停止朗读。');
      } else if (active?.id === sessionId) {
        // A failed best-effort stop must not overwrite the cause of failure.
        send({ action: 'stop', sessionId }, true);
        reset();
        if (String(error).includes('系统限制后台启动')) {
          onError?.('系统限制后台启动，请返回留白后重新开始听书。');
          return;
        }
        onError?.(String(error).includes('本章正文过长')
          ? '本章正文过长或不可用，无法启动后台听书。'
          : '无法控制后台朗读，请检查系统语音服务。');
      }
    });
  }

  function control(action: AndroidTtsRequest['action']) {
    if (active) send({ action, sessionId: active.id });
  }

  function stop() {
    // A document can open before the recreated shelf receives its native snapshot.
    // Stop that session by its actual ID without exposing stale controls on the new book.
    if (attachment) attachment.stop = true;
    if (!active) return;
    control('stop');
    reset();
  }

  function settings(patch: Partial<TtsState>) {
    update(patch);
    if (active) send({ sessionId: active.id, action: 'settings', rate: state.rate, voiceId: state.voiceURI });
  }

  function sync() {
    if (document.hidden) return;
    if (completedWhileHidden) receive(completedWhileHidden);
    else if (attachment) send({ action: 'attach', sessionId: attachment.id });
    else control('sync');
  }
  document.addEventListener('visibilitychange', sync);
  return {
    reattach() {
      if (destroyed || active || attachment) return;
      attachment = { id: newId(), stop: false };
      send({ action: 'attach', sessionId: attachment.id });
    },
    getVoices: () => voices,
    async refreshVoices() {
      voices = await androidTtsGetVoices();
      return voices;
    },
    start(article, startIndex, title, sectioned) {
      if (destroyed) return false;
      stop();
      const blocks = extract(article);
      if (!blocks.length) return false;
      const index = Math.max(0, Math.min(blocks.length - 1, startIndex ?? visibleSpeechIndex(article, blocks)));
      const id = newId();
      attachment = null;
      active = { id, article, blocks };
      update({ speaking: true, paused: false, currentIndex: index, totalBlocks: blocks.length, sleep: 0 });
      send({
        action: 'start', sessionId: id, index, title, rate: state.rate, voiceId: state.voiceURI,
        blocks: blocks.map(el => (el.textContent ?? '').replace(/\s+/g, ' ').trim()),
        boundaries: sectioned ? [] : blocks.flatMap((el, i) => /^H[1-3]$/.test(el.tagName) ? [i] : []),
      });
      return true;
    },
    pause: () => control('pause'),
    resume: () => control('play'),
    step: delta => control(delta > 0 ? 'next' : 'previous'),
    setSleep(sleep) {
      if (active) send({ sessionId: active.id, action: 'timer', sleep });
    },
    setRate: rate => settings({ rate: Math.max(0.5, Math.min(2, rate)) }),
    setVoice: voiceURI => settings({ voiceURI }),
    getState: () => ({ ...state }),
    stop,
    destroy(preservePlayback = false) {
      destroyed = true;
      if (preservePlayback) reset();
      else stop();
      unlisten?.();
      unlisten = undefined;
      document.removeEventListener('visibilitychange', sync);
    },
  };
}
