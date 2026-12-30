import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { describe, expect, it, vi } from 'vitest';
import { patchAndroidManifest, syncAndroidShell } from '../scripts/sync-android-project.mjs';
import { parseApkInfo, previousRelease, verifyAndroidApk } from '../scripts/verify-android-apk.mjs';
import { createAndroidIntentQueue } from '../src/lib/reader/androidIntentQueue';
import * as bridge from '../src/lib/androidBridge';

describe('Android launcher integration', () => {
  it('attaches replacement activities to their own local window with the same mobile capabilities', () => {
    const host = fs.readFileSync('src-tauri/src/lib.rs', 'utf8');
    const capability = JSON.parse(fs.readFileSync('src-tauri/capabilities/mobile.json', 'utf8'));
    const replacement = host.slice(host.indexOf('tauri::RunEvent::ActivityRequested'));
    expect(replacement).toContain('activity_name == "MainActivity"');
    expect(replacement).toContain('mobile_reader_window(app_handle, label)');
    expect(replacement).toContain('.activity_id(*activity_id)');
    const prefix = replacement.match(/format!\("([\w-]+)\{activity_id\}"\)/)?.[1];
    expect(prefix).toBeTruthy();
    expect(capability.windows).toEqual(['main', prefix + '*']);
    expect(capability.remote).toBeUndefined();
    expect(capability.permissions).toContain('reed-android:default');
  });

  it('rejects unexpected APK metadata or a changed release signing certificate', () => {
    const id = 'io.github.lordduk.reed';
    const version = '2.0.0';
    const pkg = "package: name='" + id + "' versionCode='2000000' versionName='2.0.0'\nnative-code: 'arm64-v8a'";
    const info = parseApkInfo(pkg, 'V3.0 Signer: certificate SHA-256 digest: ' + previousRelease.signer);
    expect(() => verifyAndroidApk(info, id, version, true)).not.toThrow();
    expect(() => verifyAndroidApk({ ...info, code: 200000 }, id, version, true)).toThrow();
    expect(() => verifyAndroidApk(info, id, version, true, { ...previousRelease, code: 2000000 })).toThrow();
    expect(() => verifyAndroidApk({ ...info, signer: 'debug' }, id, version, true)).toThrow();
    expect(() => verifyAndroidApk({ ...info, signer: 'debug' }, id, version, false)).not.toThrow();
    expect(() => verifyAndroidApk({ ...info, signer: 'debug' }, id, version, true,
      { ...previousRelease, signer: 'debug' })).toThrow();
    const debug = parseApkInfo(pkg + '\napplication-debuggable',
      'Signer #1 certificate SHA-256 digest: ' + previousRelease.signer);
    expect(() => verifyAndroidApk(debug, id, version, true)).toThrow(/debuggable/);
    expect(() => parseApkInfo(pkg, '')).toThrow();
  });

  it('restricts test-key artifacts to CI and verifies release outputs before publication', () => {
    const workflow = fs.readFileSync('.github/workflows/release-android.yml', 'utf8').replaceAll('\r\n', '\n');
    expect(workflow).toMatch(/Keep manual test-key builds.*\n +if: .*env\.SIGN_MODE == 'testkey'.*\n +uses: actions\/upload-artifact/);
    expect(workflow).toMatch(/Publish Android GitHub Release.*\n +if: .*env\.SIGN_MODE == 'release'/);
    expect(workflow).toContain('node scripts/verify-android-apk.mjs "$BUILD_TOOLS" "$OUT_APK" "$VERIFY_MODE"');
    expect(workflow.indexOf('verify-android-apk.mjs')).toBeLessThan(workflow.indexOf('gh release upload'));
  });

  it('replaces a generated singleTop mode and installs filters only on MainActivity', () => {
    const input = `<manifest><application>
      <activity android:name=".Other" android:launchMode="singleTop"></activity>
      <activity android:name = '.MainActivity' android:launchMode = 'singleTop'></activity>
    </application></manifest>`;
    const patched = patchAndroidManifest(input);
    expect(patchAndroidManifest(patched)).toBe(patched);
    expect(patched).toContain('android:name=".Other" android:launchMode="singleTop"');
    expect(patched).toMatch(/\.MainActivity' android:launchMode="singleTask"/);
    expect(patched).toContain('android.intent.action.VIEW');
  });

  it('targets only the reader activity and keeps the receiver private after repeated sync', () => {
    const input = `<manifest xmlns:android="http://schemas.android.com/apk/res/android">
      <application android:theme="@style/Theme.reed">
        <activity android:name=".OtherActivity" android:theme="@style/Other"></activity>
        <activity android:name=".MainActivity" android:theme="@style/Theme.reed">
          <meta-data android:name="existing" android:value="untouched" />
          <meta-data android:name="android.app.shortcuts" android:resource="@xml/old" />
        </activity>
      </application></manifest>`;
    const xml = patchAndroidManifest(input);
    expect(patchAndroidManifest(xml)).toBe(xml);
    expect(xml).toContain('android:name=".OtherActivity" android:theme="@style/Other"');
    expect(xml).toContain('android:value="untouched"');
    expect(xml).toMatch(/<activity[^>]*\.MainActivity[^>]*@style\/ReedLaunchTheme/);
    expect(xml.match(/android\.app\.shortcuts/g)).toHaveLength(1);
    expect(xml.match(/@xml\/reed_shortcuts/g)).toHaveLength(1);
    expect(xml.match(/\.ReedShortcutActivity/g)).toHaveLength(1);
    expect(xml).toMatch(/\.ReedShortcutActivity"[^>]*android:taskAffinity=""/);
    expect(xml.match(/\.ReedContinueWidget/g)).toHaveLength(1);
    expect(xml).toMatch(/\.ReedContinueWidget"[^>]*android:exported="false"/);
    expect(xml).toContain('android.appwidget.action.APPWIDGET_UPDATE');
    expect(xml).toContain('android:fullBackupContent="@xml/reed_backup_rules"');
    expect(xml).toContain('android:dataExtractionRules="@xml/reed_extraction_rules"');
  });

  it('syncs the v31 theme, three shortcuts, static widget and activity into a fresh project', () => {
    const dir = fs.mkdtempDisposableSync(path.join(os.tmpdir(), 'reed-shell-'));
    try {
      const read = (file: string) => fs.readFileSync(path.join(dir.path, file), 'utf8');
      fs.writeFileSync(path.join(dir.path, 'existing'), 'keep');
      syncAndroidShell(process.cwd(), dir.path);
      for (const name of ['source-credentials.json', 'sources.json', 'source-vault']) {
        const rule = 'domain="root" path="' + name + '"';
        expect(read('res/xml/reed_backup_rules.xml')).toContain(rule);
        expect(read('res/xml/reed_extraction_rules.xml').split(rule)).toHaveLength(3);
      }
      const rules = read('res/xml/reed_extraction_rules.xml');
      const [cloud, transfer] = rules.split('<device-transfer>');
      for (const name of ['library', 'synced', 'reader-fonts', 'sources-library', 'dictionaries']) {
        const rule = 'domain="root" path="' + name + '"';
        expect(read('res/xml/reed_backup_rules.xml')).toContain(rule);
        expect(cloud).toContain(rule);
        expect(transfer).not.toContain(rule);
      }
      const theme = read('res/values-v31/reed_launch_theme.xml');
      expect(theme).toContain('android:windowSplashScreenBackground">#F8F4EC');
      expect(theme).toContain('android:windowSplashScreenAnimatedIcon">@drawable/ic_launcher_foreground');
      expect(read('res/values/reed_launch_theme.xml')).not.toContain('windowSplashScreen');
      const shortcuts = read('res/xml/reed_shortcuts.xml');
      expect(shortcuts.match(/<shortcut /g)).toHaveLength(3);
      for (const name of ['shelf', 'recent', 'annotations']) {
        expect(shortcuts).toContain('io.github.lordduk.reed.action.' + name.toUpperCase());
        expect(read('res/drawable/reed_' + name + '.xml')).toContain('<vector');
      }
      expect(read('res/xml/reed_continue_widget.xml')).toContain('android:updatePeriodMillis="0"');
      expect(read('res/layout/reed_continue_widget.xml')).toContain('@+id/reed_continue');
      expect(read('java/io/github/lordduk/reed/ReedLauncher.kt')).toContain('PendingIntent.FLAG_IMMUTABLE');
      syncAndroidShell(process.cwd(), dir.path);
      expect(read('existing')).toBe('keep');
      expect(read('res/values-v31/reed_launch_theme.xml')).toBe(theme);
      expect(read('res/xml/reed_shortcuts.xml')).toBe(shortcuts);
    } finally {
      dir.remove();
    }
  });

  it('never turns malformed navigation or an unknown action into an import', async () => {
    const navigate = vi.fn();
    const stage = vi.spyOn(bridge, 'importIncomingContentUris');
    const queue = createAndroidIntentQueue({
      navigation: 0, busyLabel: null, navigate, open: vi.fn(), cancelReconnect: vi.fn(), report: vi.fn(),
    });
    await queue.receive({ action: 'continue', uris: ['content://ignored'] });
    await queue.receive({ action: 'other', uris: [] });
    await queue.receive({ action: 'other', uris: ['content://unknown'] });
    await queue.receive({ action: 'view', uris: ['content://a', 'content://b'] });
    expect(navigate).not.toHaveBeenCalled();
    expect(stage).not.toHaveBeenCalled();
  });
});

describe('Android request ordering', () => {
  const view = { action: 'view', uris: ['content://view'] };
  const send = { action: 'send', uris: ['content://share'] };
  const multi = { action: 'send_multiple', uris: ['content://x', 'content://y'] };
  const second = { action: 'view', uris: ['content://second'] };

  function reader() {
    let navigation = 0;
    const shelf: string[] = [];
    const opened: string[] = [];
    const groups: string[][] = [];
    const stage = vi.spyOn(bridge, 'importIncomingContentUris').mockImplementation(
      async (uris) => groups.push(uris) - 1,
    );
    const report = vi.fn();
    const queue = createAndroidIntentQueue({
      get navigation() { return navigation; },
      busyLabel: null, cancelReconnect: vi.fn(), navigate: vi.fn(), report,
      async open(token, mode) {
        const seq = ++navigation;
        await Promise.resolve();
        if (seq === navigation) (mode === 'import' ? shelf : opened).push(...groups[token]);
      },
    });
    return { queue, stage, shelf, opened, report };
  }

  it.each([
    { items: [view, send] },
    { items: [send, view] },
    { items: [second, send, view] },
  ])('separates browsing from shelf membership for $items', async ({ items }) => {
    vi.spyOn(bridge, 'androidConsumePendingIntents').mockResolvedValue({ items, overflow: false });
    const { queue, shelf, opened, stage } = reader();
    await queue.consumeStartup(queue.captureView(), () => true);
    await vi.waitFor(() => expect([shelf, opened]).toEqual([send.uris, view.uris]));
    expect(stage).toHaveBeenCalledTimes(2);
  });

  it('keeps a later live VIEW and imports both startup and live shares exactly once in order', async () => {
    let resolve!: (batch: bridge.PendingIntentsResponse) => void;
    vi.spyOn(bridge, 'androidConsumePendingIntents').mockReturnValue(
      new Promise(done => { resolve = done; }),
    );
    const { queue, shelf, opened, stage, report } = reader();
    const startup = queue.consumeStartup(queue.captureView(), () => true);
    await queue.receive(second);
    await queue.receive(multi);
    resolve({ items: [view, send], overflow: true });
    await startup;
    await vi.waitFor(() => expect(shelf).toEqual([...send.uris, ...multi.uris]));
    expect(opened).toEqual(second.uris);
    expect(stage).toHaveBeenCalledTimes(3);
    expect(report).toHaveBeenCalledWith(expect.stringContaining('分批重试'));
  });

  it('does not let a completed import invalidate a slower browse', async () => {
    const { queue, shelf, opened, stage } = reader();
    let resolve!: () => void;
    const register = stage.getMockImplementation()!;
    stage.mockImplementationOnce((uris, mode) => new Promise(done => {
      resolve = () => done(register(uris, mode));
    }));
    const pending = queue.receive(view);
    await queue.receive(send);
    expect(shelf).toEqual(send.uris);
    resolve();
    await pending;
    expect(opened).toEqual(view.uris);
  });
});
