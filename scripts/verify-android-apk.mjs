// Inspect what was actually signed, after both the sync script and the Tauri CLI.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { verifyAndroidPayload } from './verify-android-payload.mjs';
import { computeAndroidVersionCode, readAndroidVersion } from './sync-android-project.mjs';

const script = fileURLToPath(import.meta.url);
const root = path.resolve(path.dirname(script), '..');

// The last independently tagged Android release is android-v1.2.2. Its actual
// manifest says 1.9.1. Keep the measured upgrade floor, never infer it from the tag.
export const previousRelease = {
  name: '1.9.1', code: 1009001,
  signer: 'b87cc521c1c92fdc0dbe2dffc8eabec7713292781913b0bc4f8d86484daf5bba',
};

/** @param {string} badging @param {string} certificates */
export function parseApkInfo(badging, certificates) {
  const pkg = badging.match(/^package:.*$/m)?.[0] ?? '';
  const id = pkg.match(/\bname='([^']+)'/)?.[1];
  const name = pkg.match(/\bversionName='([^']+)'/)?.[1];
  const code = Number(pkg.match(/\bversionCode='(\d+)'/)?.[1]);
  const signers = new Set(Array.from(
    certificates.matchAll(/certificate SHA-256 digest:\s*([a-f0-9]{64})\b/gi),
    m => m[1].toLowerCase(),
  ));
  if (!id || !name || !Number.isSafeInteger(code) || signers.size !== 1 ||
      !/^native-code:.*'arm64-v8a'/m.test(badging)) {
    throw new Error('Incomplete package, ABI or signing information');
  }
  return { id, name, code, signer: [...signers][0], debuggable: /^application-debuggable\b/m.test(badging) };
}

/**
 * @param {ReturnType<typeof parseApkInfo>} info
 * @param {string} identifier
 * @param {string} version
 * @param {boolean} release
 * @param {typeof previousRelease} previous
 */
export function verifyAndroidApk(info, identifier, version, release, previous = previousRelease) {
  if (info.id !== identifier || info.name !== version || info.code !== computeAndroidVersionCode(version)) {
    throw new Error('Signed APK does not match Reed identifier, shared version or versionCode');
  }
  if (info.code <= Math.max(previousRelease.code, previous.code)) {
    throw new Error('Android versionCode did not advance');
  }
  if (release && (info.signer !== previous.signer || info.signer !== previousRelease.signer)) {
    throw new Error('Android release certificate changed');
  }
  if (release && info.debuggable) throw new Error('Android release cannot be debuggable');
}

/** @param {string} badging */
export function verifyAndroidPlatform(badging) {
  if (!/^package:.*\bcompileSdkVersion='37'/m.test(badging) ||
      !/^targetSdkVersion:\s*'37'/m.test(badging)) {
    throw new Error('Expected compileSdkVersion and targetSdkVersion 37 in signed APK');
  }
}

/** @param {string} tools @param {string} file */
function inspect(tools, file, candidate = false) {
  const ext = process.platform === 'win32' ? '.exe' : '';
  const aapt2 = path.join(tools, 'aapt2' + ext);
  const aapt = fs.existsSync(aapt2) ? aapt2 : path.join(tools, 'aapt' + ext);
  const output = execFileSync(aapt, ['dump', 'badging', file], { encoding: 'utf8' });
  if (candidate) verifyAndroidPlatform(output);
  const certs = execFileSync('java', ['-jar', path.join(tools, 'lib', 'apksigner.jar'),
    'verify', '--print-certs', file], { encoding: 'utf8' });
  return parseApkInfo(output, certs);
}

if (process.argv[1] && path.resolve(process.argv[1]) === script) {
  const [, , tools, file, mode, previousApk] = process.argv;
  if (!file || !['test', 'release'].includes(mode)) {
    throw new Error('Usage: verify-android-apk.mjs BUILD_TOOLS CANDIDATE test|release [PREVIOUS]');
  }
  const { identifier } = JSON.parse(fs.readFileSync(path.join(root, 'src-tauri/tauri.conf.json'), 'utf8'));
  const current = inspect(tools, file, true);
  const previous = previousApk ? inspect(tools, previousApk) : previousRelease;
  if ('id' in previous && previous.id !== identifier) throw new Error('Previous application ID differs');
  verifyAndroidApk(current, identifier, readAndroidVersion(root), mode === 'release', previous);
  verifyAndroidPayload(tools, file);
  console.log('Verified Android ' + mode + ' build', current, 'previous code', previous.code,
    'matching signer', current.signer === previous.signer);
}
