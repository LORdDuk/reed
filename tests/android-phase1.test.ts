import fs from 'node:fs';
import path from 'node:path';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import {
  computeAndroidVersionCode,
  patchAndroidManifest,
  patchTauriProperties,
  readAndroidVersion,
} from '../scripts/sync-android-project.mjs';
import { resolveAndroidSystemBarStyle } from '../src/lib/androidBridge';
import MobileActionSheet from '../src/lib/components/MobileActionSheet.svelte';
import MobileBottomNav from '../src/lib/components/MobileBottomNav.svelte';
import MobileChrome from '../src/lib/components/MobileChrome.svelte';
import MobileReaderSettingsSheet from '../src/lib/components/MobileReaderSettingsSheet.svelte';
import { classifyTapZone, DEFAULT_MOBILE_READER_PREFS } from '../src/lib/platform';
import { DEFAULT_READER_PREFERENCES } from '../src/lib/typography';

describe('classifyTapZone', () => {
  it('classifies left, center, and right zones in standard mode', () => {
    expect(classifyTapZone(60, 400, 400, 800, 'standard')).toBe('prev');
    expect(classifyTapZone(200, 400, 400, 800, 'standard')).toBe('center');
    expect(classifyTapZone(340, 400, 400, 800, 'standard')).toBe('next');
    expect(classifyTapZone(200, 40, 400, 800, 'standard')).toBeNull();
  });

  it('supports left-handed and swipe-only modes', () => {
    expect(classifyTapZone(40, 400, 400, 800, 'left-handed')).toBe('next');
    expect(classifyTapZone(360, 400, 400, 800, 'left-handed')).toBe('next');
    expect(classifyTapZone(40, 400, 400, 800, 'swipe-only')).toBeNull();
    expect(classifyTapZone(200, 400, 400, 800, 'swipe-only')).toBe('center');
  });
});

describe('resolveAndroidSystemBarStyle', () => {
  it('computes darkIcons accurately for light, sepia, dark, OLED, and custom presets', () => {
    const light = resolveAndroidSystemBarStyle('light', 'default', undefined, false);
    expect(light.darkIcons).toBe(true);
    expect(light.statusBarColor).toBe('#fcfbf7');

    const sepia = resolveAndroidSystemBarStyle('sepia', 'default', undefined, false);
    expect(sepia.darkIcons).toBe(true);
    expect(sepia.statusBarColor).toBe('#f7f0de');

    const dark = resolveAndroidSystemBarStyle('dark', 'default', undefined, true);
    expect(dark.darkIcons).toBe(false);
    expect(dark.statusBarColor).toBe('#1f221f');
    expect(dark.immersive).toBe(true);

    const oled = resolveAndroidSystemBarStyle('light', 'oled', undefined, false);
    expect(oled.darkIcons).toBe(false);
    expect(oled.statusBarColor).toBe('#0a0b0d');

    const xuanzhi = resolveAndroidSystemBarStyle('dark', 'xuanzhi', undefined, false);
    expect(xuanzhi.darkIcons).toBe(true);
    expect(xuanzhi.statusBarColor).toBe('#f8f4ea');

    const customDark = resolveAndroidSystemBarStyle(
      'light',
      'custom',
      { bgPaper: '#111827' },
      false,
    );
    expect(customDark.darkIcons).toBe(false);
    expect(customDark.statusBarColor).toBe('#111827');

    // WCAG sRGB linearized luminance threshold (~0.179)
    expect(
      resolveAndroidSystemBarStyle('light', 'custom', { bgPaper: '#6e6e6e' }, false).darkIcons,
    ).toBe(false);
    expect(
      resolveAndroidSystemBarStyle('light', 'custom', { bgPaper: '#808080' }, false).darkIcons,
    ).toBe(true);
  });
});

describe('MobileBottomNav.svelte', () => {
  it('keeps counts accessible without visible tab badges and switches active tab', async () => {
    const onSelectTab = vi.fn();
    render(MobileBottomNav, {
      props: {
        activeTab: 'shelf',
        shelfCount: 12,
        recentCount: 3,
        onSelectTab,
      },
    });
    const shelfBtn = screen.getByRole('button', { name: '书架（12）' });
    expect(shelfBtn.getAttribute('aria-current')).toBe('page');
    expect(shelfBtn.textContent).not.toContain('12');
    const recentBtn = screen.getByRole('button', { name: '最近（3）' });
    expect(recentBtn.textContent).not.toContain('3');
    await fireEvent.click(screen.getByRole('button', { name: '知识' }));
    expect(onSelectTab).toHaveBeenCalledWith('knowledge');
    await fireEvent.click(screen.getByRole('button', { name: '设置' }));
    expect(onSelectTab).toHaveBeenCalledWith('settings');
  });
});

describe('MobileActionSheet.svelte', () => {
  it('invokes action and closes on backdrop or Escape', async () => {
    const onClose = vi.fn();
    const onFav = vi.fn();
    render(MobileActionSheet, {
      props: {
        open: true,
        title: '三体.epub',
        subtitle: '三体.epub',
        actions: [{ id: 'fav', label: '收藏书籍', onSelect: onFav }],
        onClose,
      },
    });
    expect(screen.getByRole('dialog', { name: '三体.epub' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: '收藏书籍' }));
    expect(onFav).toHaveBeenCalledTimes(1);
    expect(onClose).toHaveBeenCalledTimes(1);

    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});

describe('MobileChrome.svelte Phase 1 additions', () => {
  it('shows back-to-library button and progress scrubber when callbacks provided', async () => {
    const onBackToLibrary = vi.fn();
    const onSeekProgress = vi.fn();
    render(MobileChrome, {
      props: {
        title: '测试书',
        hasDocument: true,
        progress: 0.25,
        visible: true,
        activeSheet: null,
        onOpenSheet: vi.fn(),
        onBackToLibrary,
        onSeekProgress,
        onOpenFind: vi.fn(),
        onToggleFavorite: vi.fn(),
        onToggleReadingLayout: vi.fn(),
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: '返回书架' }));
    expect(onBackToLibrary).toHaveBeenCalledTimes(1);

    const slider = screen.getByRole('slider', { name: '阅读进度' });
    await fireEvent.input(slider, { target: { value: '60' } });
    expect(onSeekProgress).toHaveBeenCalledWith(0.6);
  });
});

describe('MobileReaderSettingsSheet.svelte', () => {
  it('emits OLED preset, tap zone mode, and keep-screen-on updates', async () => {
    const onChangePreferences = vi.fn();
    const onChangeMobilePrefs = vi.fn();
    render(MobileReaderSettingsSheet, {
      props: {
        theme: 'light',
        preferences: { ...DEFAULT_READER_PREFERENCES },
        mobilePrefs: { ...DEFAULT_MOBILE_READER_PREFS },
        onChangeTheme: vi.fn(),
        onChangePreferences,
        onChangeMobilePrefs,
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: '夜间纯黑' }));
    expect(onChangePreferences).toHaveBeenCalledWith(
      expect.objectContaining({ paperPreset: 'oled' }),
    );

    await fireEvent.click(screen.getByRole('tab', { name: '阅读交互' }));
    await fireEvent.click(screen.getByRole('button', { name: '左手单手' }));
    expect(onChangeMobilePrefs).toHaveBeenCalledWith(
      expect.objectContaining({ tapZoneMode: 'left-handed' }),
    );
  });
});

describe('sync-android-project.mjs helpers', () => {
  it('uses the desktop release version and advances from the last independent Android build', () => {
    const release = readAndroidVersion(process.cwd());
    const desktop = JSON.parse(fs.readFileSync(path.join(process.cwd(), 'package.json'), 'utf8'));
    expect(release).toBe(desktop.version);
    expect(computeAndroidVersionCode(release)).toBeGreaterThan(computeAndroidVersionCode('1.2.2'));
    expect(computeAndroidVersionCode('0.1.0')).toBe(1000);
    expect(computeAndroidVersionCode('1.0.0')).toBe(1000000);
    expect(computeAndroidVersionCode('1.2.2')).toBe(1002002);
    expect(computeAndroidVersionCode('1.9.1')).toBe(1009001);
    expect(computeAndroidVersionCode('1.999.999')).toBe(1999999);
    expect(computeAndroidVersionCode('v2.0.0')).toBe(2000000);
    expect(computeAndroidVersionCode('2.0.1')).toBe(2000001);
    expect(computeAndroidVersionCode('2100.0.0')).toBe(2100000000);
    for (const bad of ['1.1000.0', '1.0.1000', '0.0.0', '2100.0.1']) {
      expect(() => computeAndroidVersionCode(bad)).toThrow();
    }
    expect(() => computeAndroidVersionCode('1.0.0abc')).toThrow();
    expect(() => computeAndroidVersionCode('21001.0.0')).toThrow();
  });

  it('preserves unrelated manifest entries and completes a partial playback setup', () => {
    const xml = patchAndroidManifest(`<manifest>
      <uses-permission android:name = 'android.permission.FOREGROUND_SERVICE' />
      <queries><package android:name="some.provider" /></queries>
      <application android:label="Reed">
        <service android:name="other.Example" />
        <service android:name='io.github.lordduk.reed.android.ReadingService' android:exported="true">
          <meta-data android:name="existing" android:value="ok" />
        </service>
      </application></manifest>`);
    expect(patchAndroidManifest(xml)).toBe(xml);
    expect(xml.match(/FOREGROUND_SERVICE['"]/g)).toHaveLength(1);
    expect(xml.match(/<queries>/g)).toHaveLength(1);
    expect(xml).toContain('some.provider');
    expect(xml).toContain('other.Example');
    expect(xml).toContain('android:name="existing"');
    expect(xml.match(/ReadingService/g)).toHaveLength(1);
    expect(xml).toContain('android:exported="false"');
  });

  it('patches AndroidManifest.xml and tauri.properties idempotently', () => {
    const sampleXml = `<manifest>
    <application android:label="Reed">
        <activity android:name=".MainActivity">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
    </application>
</manifest>`;

    const once = patchAndroidManifest(sampleXml);
    const twice = patchAndroidManifest(once);
    expect(once).toContain('android:enableOnBackInvokedCallback="true"');
    expect(once).toContain('android:launchMode="singleTask"');
    expect(once).toContain('android.intent.action.VIEW');
    expect(once).toContain('android.intent.action.SEND_MULTIPLE');
    expect(once).toContain('application/epub+zip');
    expect(once).toContain('android.permission.FOREGROUND_SERVICE"');
    expect(once).toContain('android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK"');
    expect(once).toContain('android.permission.WAKE_LOCK"');
    expect(once).toContain('android.intent.action.TTS_SERVICE');
    expect(once).toMatch(/<application\b[^]*<service android:name="io\.github\.lordduk\.reed\.android\.ReadingService" android:exported="false" android:foregroundServiceType="mediaPlayback" android:stopWithTask="true" \/>[^]*<\/application>/);
    expect(once).toContain('application/vnd.comicbook+zip');
    expect(twice).toBe(once);

    const propsOnce = patchTauriProperties('foo=bar\n', '1.0.0');
    const propsTwice = patchTauriProperties(propsOnce, '1.1.0');
    expect(propsOnce).toContain('tauri.android.versionName=1.0.0');
    expect(propsOnce).toContain('tauri.android.versionCode=1000000\n');
    expect(propsTwice).toContain('tauri.android.versionName=1.1.0');
    expect(propsTwice).toContain('tauri.android.versionCode=1001000\n');
    expect(propsTwice).not.toContain('1000000');
  });

  it('ships vector adaptive launcher icons inside the safe zone and 5-density legacy PNGs', () => {
    const iconRoot = path.join(process.cwd(), 'src-tauri', 'icons', 'android');

    for (const file of ['ic_launcher.xml', 'ic_launcher_round.xml']) {
      const xml = fs.readFileSync(path.join(iconRoot, 'mipmap-anydpi-v26', file), 'utf8');
      expect(xml).toContain('android:drawable="@drawable/ic_launcher_background"');
      expect(xml).toContain('android:drawable="@drawable/ic_launcher_foreground"');
      expect(xml).toContain('android:drawable="@drawable/ic_launcher_monochrome"');
    }

    const bgDrawable = fs.readFileSync(
      path.join(iconRoot, 'drawable', 'ic_launcher_background.xml'),
      'utf8',
    );
    expect(bgDrawable).toContain('<shape');
    expect(bgDrawable).toContain('<gradient');
    expect(fs.existsSync(path.join(iconRoot, 'values', 'ic_launcher_background.xml'))).toBe(true);

    for (const file of ['ic_launcher_foreground.xml', 'ic_launcher_monochrome.xml']) {
      const vec = fs.readFileSync(path.join(iconRoot, 'drawable', file), 'utf8');
      expect(vec).toContain('android:width="108dp"');
      expect(vec).toContain('android:height="108dp"');
      expect(vec).toContain('android:viewportWidth="108"');
      expect(vec).toContain('android:viewportHeight="108"');
      expect(vec).not.toContain('<circle');
      const paths = [...vec.matchAll(/android:pathData="([^"]+)"/g)].map((m) => m[1]);
      expect(paths.length).toBeGreaterThanOrEqual(3);
      for (const d of paths) {
        const coords = [...d.matchAll(/-?\d+(?:\.\d+)?/g)].map((m) => Number(m[0]));
        expect(coords.length % 2).toBe(0);
        for (let i = 0; i < coords.length; i += 2) {
          const x = coords[i];
          const y = coords[i + 1];
          expect(x).toBeGreaterThanOrEqual(21);
          expect(x).toBeLessThanOrEqual(87);
          expect(y).toBeGreaterThanOrEqual(21);
          expect(y).toBeLessThanOrEqual(87);
        }
      }
    }

    const expectedSizes: Record<string, number> = {
      mdpi: 48,
      hdpi: 72,
      xhdpi: 96,
      xxhdpi: 144,
      xxxhdpi: 192,
    };
    for (const [density, size] of Object.entries(expectedSizes)) {
      const dir = path.join(iconRoot, `mipmap-${density}`);
      for (const legacy of ['ic_launcher.png', 'ic_launcher_round.png']) {
        const buf = fs.readFileSync(path.join(dir, legacy));
        expect(buf.readUInt32BE(16)).toBe(size);
        expect(buf.readUInt32BE(20)).toBe(size);
      }
      expect(fs.existsSync(path.join(dir, 'ic_launcher_foreground.png'))).toBe(false);
      expect(fs.existsSync(path.join(dir, 'ic_launcher_monochrome.png'))).toBe(false);
    }
  });
});
