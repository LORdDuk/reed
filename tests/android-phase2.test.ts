import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { patchMainActivity } from '../scripts/sync-android-project.mjs';
import MobileChrome from '../src/lib/components/MobileChrome.svelte';
import MobileReaderSettingsSheet from '../src/lib/components/MobileReaderSettingsSheet.svelte';
import {
  clampPinchScale,
  computeEdgeBrightness,
  DEFAULT_MOBILE_READER_PREFS,
  isLeftEdgeBrightnessZone,
  loadMobileReaderPrefs,
  saveMobileReaderPrefs,
} from '../src/lib/platform';
import { createTtsController, type TtsBackend } from '../src/lib/tts';
import { DEFAULT_READER_PREFERENCES } from '../src/lib/typography';

describe('Phase 2 touch & brightness helpers', () => {
  it('clamps pinch-to-zoom scale safely', () => {
    expect(clampPinchScale(1.0, 100, 150, 0.5, 3.0)).toBe(1.5);
    expect(clampPinchScale(2.0, 100, 250, 0.5, 3.0)).toBe(3.0);
    expect(clampPinchScale(1.0, 200, 20, 0.5, 3.0)).toBe(0.5);
    expect(clampPinchScale(1.2, 0, 100, 0.5, 3.0)).toBe(1.2);
  });

  it('detects left-edge zone and adjusts brightness smoothly', () => {
    expect(isLeftEdgeBrightnessZone(20, 400)).toBe(true);
    expect(isLeftEdgeBrightnessZone(200, 400)).toBe(false);
    expect(computeEdgeBrightness(0.5, -130, 800)).toBeGreaterThan(0.5);
    expect(computeEdgeBrightness(0.5, 130, 800)).toBeLessThan(0.5);
    expect(computeEdgeBrightness(0.95, -500, 800)).toBe(1);
    expect(computeEdgeBrightness(0.1, 500, 800)).toBe(0.05);
  });

  it('persists and clamps Phase 2 mobile preferences', () => {
    saveMobileReaderPrefs({
      ...DEFAULT_MOBILE_READER_PREFS,
      volumeKeyPaging: true,
      screenBrightness: 0.72,
      edgeBrightnessGesture: false,
      cbzReadingMode: 'paged-rtl',
    });
    const loaded = loadMobileReaderPrefs();
    expect(loaded.volumeKeyPaging).toBe(true);
    expect(loaded.screenBrightness).toBe(0.72);
    expect(loaded.edgeBrightnessGesture).toBe(false);
    expect(loaded.cbzReadingMode).toBe('paged-rtl');
  });
});

describe('createTtsController with injected backend', () => {
  it('supports refreshVoices, speak progression, pause, resume, step, and stop', async () => {
    let lastOnEnd: (() => void) | undefined;
    const speak = vi.fn((_text: string, _rate: number, _voice: string, onEnd: () => void) => {
      lastOnEnd = onEnd;
    });
    const pause = vi.fn();
    const resume = vi.fn();
    const stop = vi.fn();
    const backend: TtsBackend = {
      supported: true,
      getVoices: () => [{ voiceURI: 'zh-1', name: '中文女声', lang: 'zh-CN', default: true }],
      refreshVoices: async () => [
        { voiceURI: 'zh-1', name: '中文女声', lang: 'zh-CN', default: true },
      ],
      speak,
      pause,
      resume,
      stop,
    };

    const states: number[] = [];
    const ctrl = createTtsController((s) => states.push(s.currentIndex), { backend });
    const voices = await ctrl.refreshVoices();
    expect(voices).toHaveLength(1);

    const container = document.createElement('div');
    container.innerHTML = '<p>第一段文字</p><p>第二段文字</p>';
    expect(ctrl.start(container, 0)).toBe(true);
    expect(speak).toHaveBeenCalledTimes(1);
    expect(speak.mock.calls[0][0]).toBe('第一段文字');

    ctrl.pause();
    expect(pause).toHaveBeenCalledTimes(1);
    ctrl.resume();
    expect(resume).toHaveBeenCalledTimes(1);

    // Advance automatically when backend reports utterance completion.
    lastOnEnd?.();
    expect(speak).toHaveBeenCalledTimes(2);
    expect(speak.mock.calls[1][0]).toBe('第二段文字');

    ctrl.step(-1);
    expect(speak).toHaveBeenCalledTimes(3);
    expect(speak.mock.calls[2][0]).toBe('第一段文字');

    ctrl.stop();
    expect(stop).toHaveBeenCalled();
    expect(states.length).toBeGreaterThanOrEqual(3);
  });
});

describe('patchMainActivity idempotency', () => {
  it('injects KeyEvent and ReedAndroidPlugin dispatchKeyEvent hook once', () => {
    const sampleKt = `package io.github.lordduk.reed

class MainActivity : TauriActivity()
`;
    const once = patchMainActivity(sampleKt);
    const twice = patchMainActivity(once);
    expect(once).toContain('import android.view.KeyEvent');
    expect(once).toContain('import io.github.lordduk.reed.android.ReedAndroidPlugin');
    expect(once).toContain('override fun dispatchKeyEvent(event: KeyEvent): Boolean');
    expect(once).toContain('ReedAndroidPlugin.handleKeyEvent(this, event)');
    expect(twice).toBe(once);
  });
});

describe('Phase 2 mobile UI controls', () => {
  it('shows volume key, brightness, CBZ reading mode, and TTS actions in MobileReaderSettingsSheet', async () => {
    const onChangeMobilePrefs = vi.fn();
    const onToggleTts = vi.fn();
    render(MobileReaderSettingsSheet, {
      props: {
        theme: 'light',
        preferences: { ...DEFAULT_READER_PREFERENCES },
        mobilePrefs: { ...DEFAULT_MOBILE_READER_PREFS },
        isCbz: true,
        ttsSupported: true,
        ttsActive: false,
        onChangeTheme: vi.fn(),
        onChangePreferences: vi.fn(),
        onChangeMobilePrefs,
        onToggleTts,
      },
    });

    await fireEvent.click(screen.getByRole('tab', { name: '阅读交互' }));

    await fireEvent.click(screen.getByRole('button', { name: '日漫右→左' }));
    expect(onChangeMobilePrefs).toHaveBeenCalledWith(
      expect.objectContaining({ cbzReadingMode: 'paged-rtl' }),
    );

    const slider = screen.getByRole('slider', { name: '屏幕亮度滑块' });
    await fireEvent.input(slider, { target: { value: '80' } });
    expect(onChangeMobilePrefs).toHaveBeenCalledWith(
      expect.objectContaining({ screenBrightness: 0.8 }),
    );

    await fireEvent.click(screen.getByRole('button', { name: '离线听书' }));
    expect(onToggleTts).toHaveBeenCalledTimes(1);
  });

  it('shows TTS quick action in MobileChrome more sheet', async () => {
    const onToggleTts = vi.fn();
    const onOpenSheet = vi.fn();
    render(MobileChrome, {
      props: {
        title: '小说.epub',
        hasDocument: true,
        progress: 0.1,
        visible: true,
        activeSheet: 'more',
        ttsSupported: true,
        ttsActive: false,
        onToggleTts,
        onOpenSheet,
        onOpenFind: vi.fn(),
        onToggleFavorite: vi.fn(),
        onToggleReadingLayout: vi.fn(),
      },
    });
    await fireEvent.click(screen.getByRole('button', { name: '开始听书' }));
    expect(onToggleTts).toHaveBeenCalledTimes(1);
    expect(onOpenSheet).toHaveBeenCalledWith(null);
  });
});
