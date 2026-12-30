import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { describe, expect, it } from 'vitest';
import { checkReleaseTag, previousAndroidTag } from '../scripts/android-release-tag.mjs';

describe('Android release gates', () => {
  it('uses only stable Android tags on previous commits, including annotated tags', () => {
    const refs = [
      'android-v8.0.0\tother',
      'android-v2.0.0\thead',
      'android-v1.9.2-rc.1\tlatest',
      'v1.9.2\tlatest',
      'android-v1.9.1\ttag\tprevious',
      'android-v1.9.0\tolder',
    ].join('\r\n');
    expect(previousAndroidTag(refs, 'latest\nprevious\nolder')).toBe('android-v1.9.1');
    expect(previousAndroidTag(refs, 'older')).toBe('android-v1.9.0');
    expect(previousAndroidTag(refs, 'latest')).toBe('');
  });

  it('checks the exact tag, source versions and push commit before using real git history', () => {
    const fixture = fs.mkdtempDisposableSync(path.join(os.tmpdir(), 'reed-test-tag-'));
    try {
      const root = fixture.path;
      const git = (...args: string[]) => execFileSync('git', [
        '-c', 'user.name=Local fixture', '-c', 'user.email=test@example.invalid',
        '-c', 'tag.gpgSign=false', '-c', 'commit.gpgSign=false', ...args,
      ], { cwd: root, input: '', encoding: 'utf8' }).trim();
      const write = (name: string, data: string) => fs.writeFileSync(path.join(root, name), data);
      fs.mkdirSync(path.join(root, 'src-tauri'));
      const version = '2.0.0';
      write('src-tauri/tauri.conf.json', JSON.stringify({ version }));
      write('package.json', JSON.stringify({ version }));
      write('package-lock.json', JSON.stringify({ version, packages: { '': { version } } }));
      write('Cargo.toml', '[workspace.package]\nversion = "2.0.0"\n');

      git('init', '--quiet');
      const tree = git('mktree');
      const first = git('commit-tree', tree, '-m', 'first');
      const branch = git('commit-tree', tree, '-m', 'parallel', '-p', first);
      const second = git('commit-tree', tree, '-m', 'second', '-p', first);
      const head = git('commit-tree', tree, '-m', 'candidate', '-p', second);
      git('update-ref', 'HEAD', head);
      git('tag', 'android-v2.0.0', head);
      git('tag', 'android-v9.0.0', branch);
      git('tag', 'android-v1.9.2-rc.1', second);
      git('tag', 'android-v1.9.2', head);
      expect(checkReleaseTag(root, 'android-v2.0.0', head)).toBe('');
      git('tag', '-a', 'android-v1.9.1', '-m', 'previous', first);
      expect(checkReleaseTag(root, 'android-v2.0.0', head)).toBe('android-v1.9.1');
      expect(() => checkReleaseTag(root, 'android-v1.9.2')).toThrow(/shared stable version/);
      expect(() => checkReleaseTag(root, 'android-v2.0.0', branch)).toThrow(/commit/);
      git('update-ref', 'HEAD', second);
      expect(() => checkReleaseTag(root, 'android-v2.0.0')).toThrow(/commit/);
      write('package.json', '{"version":"2.0.1"}');
      expect(() => checkReleaseTag(root, 'android-v2.0.0')).toThrow(/version mismatch/);
    } finally {
      fixture.remove();
    }
  }, 20_000);

  it('checks both APK workflows before signing and restoring the desktop manifest', () => {
    const read = (name: string) => fs.readFileSync(name, 'utf8').replaceAll('\r\n', '\n');
    for (const name of ['android', 'release-android']) {
      const workflow = read('.github/workflows/' + name + '.yml');
      const signing = workflow.indexOf('ANDROID_KEYSTORE_BASE64:');
      const gate = workflow.indexOf('bash scripts/check-android-build.sh');
      const build = workflow.indexOf('npx tauri android build --apk --split-per-abi --target aarch64 --ci -- --locked');
      expect(workflow).toContain('bash scripts/setup-android-sdk.sh');
      expect(gate).toBeGreaterThan(workflow.indexOf('uses: actions/setup-node@'));
      expect(build).toBeGreaterThan(gate);
      expect(signing).toBeGreaterThan(build);
      expect(workflow).toContain('git diff --exit-code -- src-tauri/Cargo.toml');
      expect(workflow.slice(signing)).toMatch(/umask 077[\s\S]*base64 --decode/);
      expect(workflow).toContain('"$ZIPALIGN" -f -P 16 4');
      expect(workflow).toContain('node scripts/verify-android-apk.mjs "$BUILD_TOOLS" "$OUT_APK" "$VERIFY_MODE"');
    }
    const release = read('.github/workflows/release-android.yml');
    expect(release.indexOf('node scripts/android-release-tag.mjs')).toBeGreaterThan(release.indexOf('uses: actions/setup-node@'));
    expect(release).toContain('fetch-depth: 0');
    const sdk = read('scripts/setup-android-sdk.sh');
    for (const key of ['platforms;android-37.0', 'build-tools;37.0.0', 'ndk;27.2.12479018',
      'lib/apksigner.jar', '$build_tools/aapt2', '$build_tools/aapt']) expect(sdk).toContain(key);
    const gate = read('scripts/check-android-build.sh');
    for (const key of [
      'bash scripts/check-android-runtime.sh',
      'npm run verify -- --fe-only',
      'fmt:rust',
      'clippy --workspace --all-targets --target aarch64-linux-android --locked -- -D warnings',
      'test -p reader-core -p reed-sources --locked',
    ]) {
      expect(gate).toContain(key);
    }
  });
});
