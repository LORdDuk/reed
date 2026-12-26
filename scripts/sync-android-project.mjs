import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const INTENT_FILTER_START = '<!-- REED_INTENT_FILTERS_START -->';
const INTENT_FILTER_END = '<!-- REED_INTENT_FILTERS_END -->';
const VOLUME_HOOK_START = '// REED_VOLUME_HOOK_START';
const VOLUME_HOOK_END = '// REED_VOLUME_HOOK_END';

const SUPPORTED_MIME_TYPES = [
  'text/markdown',
  'text/x-markdown',
  'text/plain',
  'text/csv',
  'text/tab-separated-values',
  'text/html',
  'application/pdf',
  'application/epub+zip',
  'application/x-mobipocket-ebook',
  'application/vnd.amazon.ebook',
  'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
  'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
  'application/vnd.openxmlformats-officedocument.presentationml.presentation',
  'application/vnd.comicbook+zip',
  'application/x-cbz',
  'application/octet-stream',
];

/**
 * Derive a strictly monotonic Android versionCode from a SemVer string.
 * Example: "1.9.0" -> 109000, "1.0.0" -> 100000
 * @param {string} semver
 * @returns {number}
 */
export function computeAndroidVersionCode(semver) {
  const match = String(semver ?? '')
    .trim()
    .match(/^v?(\d+)\.(\d+)\.(\d+)(?:-[0-9A-Za-z.-]+)?$/);
  if (!match) {
    throw new Error(`Invalid SemVer version for Android versionCode: "${semver}"`);
  }
  const major = Number.parseInt(match[1], 10);
  const minor = Number.parseInt(match[2], 10);
  const patch = Number.parseInt(match[3], 10);
  if (minor >= 100 || patch >= 100) {
    throw new Error(
      `Android versionCode overflow risk for "${semver}": minor and patch must be < 100`,
    );
  }
  const code = major * 100000 + minor * 1000 + patch * 10;
  if (!Number.isSafeInteger(code) || code > 2100000000) {
    throw new Error(`Android versionCode exceeds int32 safe maximum for "${semver}": ${code}`);
  }
  return code;
}

function buildIntentFilterBlock() {
  const viewDataLines = SUPPORTED_MIME_TYPES.map(
    (mime) => `                <data android:mimeType="${mime}" />`,
  ).join('\n');
  const sendDataLines = SUPPORTED_MIME_TYPES.map(
    (mime) => `                <data android:mimeType="${mime}" />`,
  ).join('\n');

  return [
    `            ${INTENT_FILTER_START}`,
    '            <intent-filter>',
    '                <action android:name="android.intent.action.VIEW" />',
    '                <category android:name="android.intent.category.DEFAULT" />',
    '                <category android:name="android.intent.category.BROWSABLE" />',
    '                <data android:scheme="content" />',
    viewDataLines,
    '            </intent-filter>',
    '            <intent-filter>',
    '                <action android:name="android.intent.action.SEND" />',
    '                <category android:name="android.intent.category.DEFAULT" />',
    sendDataLines,
    '            </intent-filter>',
    '            <intent-filter>',
    '                <action android:name="android.intent.action.SEND_MULTIPLE" />',
    '                <category android:name="android.intent.category.DEFAULT" />',
    sendDataLines,
    '            </intent-filter>',
    `            ${INTENT_FILTER_END}`,
  ].join('\n');
}

/**
 * Idempotently patch AndroidManifest.xml with predictive back, singleTask launchMode,
 * and Reed document open/share intent filters.
 * @param {string} xml
 * @returns {string}
 */
export function patchAndroidManifest(xml) {
  let out = String(xml);

  // Enable predictive back callback on <application>
  if (!out.includes('android:enableOnBackInvokedCallback=')) {
    out = out.replace(
      /<application(\s+)/,
      '<application$1android:enableOnBackInvokedCallback="true"$1',
    );
  }

  // Ensure MainActivity uses singleTask launchMode
  const activityStart = out.indexOf('<activity');
  if (activityStart !== -1) {
    const mainTagMatch = out.match(/<activity\b[^>]*android:name="[^"]*\.MainActivity"[^>]*>/);
    if (mainTagMatch && !mainTagMatch[0].includes('android:launchMode=')) {
      const patchedTag = mainTagMatch[0].replace(
        /<activity\b/,
        '<activity\n            android:launchMode="singleTask"',
      );
      out = out.replace(mainTagMatch[0], patchedTag);
    }
  }

  const block = buildIntentFilterBlock();
  const startIdx = out.indexOf(INTENT_FILTER_START);
  const endIdx = out.indexOf(INTENT_FILTER_END);
  if (startIdx !== -1 && endIdx !== -1 && endIdx > startIdx) {
    const before = out.slice(0, startIdx).replace(/[ \t]*$/, '');
    const after = out.slice(endIdx + INTENT_FILTER_END.length);
    out = `${before}${block}${after}`;
  } else {
    const mainActivityMatch = out.match(
      /(<activity\b[^>]*android:name="[^"]*\.MainActivity"[^>]*>[\s\S]*?)(\s*<\/activity>)/,
    );
    if (mainActivityMatch) {
      out = out.replace(
        mainActivityMatch[0],
        `${mainActivityMatch[1]}\n${block}${mainActivityMatch[2]}`,
      );
    }
  }

  return out;
}

/**
 * Idempotently update tauri.properties versionCode and versionName.
 * @param {string} content
 * @param {string} versionName
 * @param {number} versionCode
 * @returns {string}
 */
export function patchTauriProperties(content, versionName, versionCode) {
  const lines = String(content ?? '')
    .split(/\r?\n/)
    .filter(
      (line) =>
        line.trim().length > 0 &&
        !line.startsWith('tauri.android.versionCode=') &&
        !line.startsWith('tauri.android.versionName='),
    );
  lines.push(`tauri.android.versionName=${versionName}`);
  lines.push(`tauri.android.versionCode=${versionCode}`);
  return `${lines.join('\n')}\n`;
}

/** @param {string} dir */
function removeLauncherIcons(dir) {
  if (!fs.existsSync(dir)) return;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const fullPath = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      removeLauncherIcons(fullPath);
    } else if (/^ic_launcher.*\.(png|webp|xml)$/i.test(entry.name)) {
      fs.unlinkSync(fullPath);
    }
  }
}

/**
 * @param {string} src
 * @param {string} dest
 */
function copyDirRecursive(src, dest) {
  if (!fs.existsSync(src)) return;
  fs.mkdirSync(dest, { recursive: true });
  for (const entry of fs.readdirSync(src, { withFileTypes: true })) {
    const srcPath = path.join(src, entry.name);
    const destPath = path.join(dest, entry.name);
    if (entry.isDirectory()) {
      copyDirRecursive(srcPath, destPath);
    } else {
      fs.copyFileSync(srcPath, destPath);
    }
  }
}

/**
 * Idempotently patch MainActivity.kt to forward volume key events to ReedAndroidPlugin.
 * @param {string} kt
 * @returns {string}
 */
export function patchMainActivity(kt) {
  let out = String(kt);
  const importsToAdd = [
    'import android.view.KeyEvent',
    'import io.github.lordduk.reed.android.ReedAndroidPlugin',
  ];
  for (const imp of importsToAdd) {
    const impRegex = new RegExp(`^\\s*${imp.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\s*$`, 'm');
    if (!impRegex.test(out)) {
      if (/^package\s+[^\r\n]+/m.test(out)) {
        out = out.replace(/^(package\s+[^\r\n]+\r?\n)/m, `$1\n${imp}\n`);
      } else {
        out = `${imp}\n${out}`;
      }
    }
  }

  const hookBlock = [
    `  ${VOLUME_HOOK_START}`,
    '  override fun dispatchKeyEvent(event: KeyEvent): Boolean {',
    '    if (ReedAndroidPlugin.handleKeyEvent(event)) {',
    '      return true',
    '    }',
    '    return super.dispatchKeyEvent(event)',
    '  }',
    `  ${VOLUME_HOOK_END}`,
  ].join('\n');

  const startIdx = out.indexOf(VOLUME_HOOK_START);
  const endIdx = out.indexOf(VOLUME_HOOK_END);
  if (startIdx !== -1 && endIdx !== -1 && endIdx > startIdx) {
    const before = out.slice(0, startIdx).replace(/[ \t]*$/, '');
    const after = out.slice(endIdx + VOLUME_HOOK_END.length);
    out = `${before}${hookBlock}${after}`;
  } else if (/class\s+MainActivity\b/.test(out)) {
    const classMatch = out.match(/class\s+MainActivity\b[^{}\r\n]*\{/);
    if (classMatch && classMatch.index !== undefined) {
      let depth = 0;
      let closeIdx = -1;
      for (let i = classMatch.index + classMatch[0].length - 1; i < out.length; i += 1) {
        if (out[i] === '{') depth += 1;
        else if (out[i] === '}') {
          depth -= 1;
          if (depth === 0) {
            closeIdx = i;
            break;
          }
        }
      }
      if (closeIdx !== -1) {
        out = `${out.slice(0, closeIdx).trimEnd()}\n\n${hookBlock}\n${out.slice(closeIdx)}`;
      }
    } else if (/class\s+MainActivity\b[^\r\n]*/.test(out)) {
      out = out.replace(
        /(class\s+MainActivity\b[^\r\n]*)/,
        `$1 {\n${hookBlock}\n}`,
      );
    }
  }
  return out;
}

/**
 * @param {string} dir
 * @returns {string | null}
 */
function findMainActivityKt(dir) {
  if (!fs.existsSync(dir)) return null;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      const found = findMainActivityKt(full);
      if (found) return found;
    } else if (entry.name === 'MainActivity.kt') {
      return full;
    }
  }
  return null;
}

/**
 * Read independent Android version from src-tauri/android-version.json.
 * @param {string} repoRoot
 * @returns {string}
 */
export function readAndroidVersion(repoRoot) {
  const versionPath = path.join(repoRoot, 'src-tauri', 'android-version.json');
  const parsed = JSON.parse(fs.readFileSync(versionPath, 'utf8'));
  const raw = String(parsed?.version ?? '').trim();
  if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(raw)) {
    throw new Error(`Invalid Android version in ${versionPath}: "${raw}"`);
  }
  return raw;
}

function runCli() {
  const __dirname = path.dirname(fileURLToPath(import.meta.url));
  const repoRoot = path.resolve(__dirname, '..');
  const versionName = readAndroidVersion(repoRoot);
  const versionCode = computeAndroidVersionCode(versionName);

  const androidAppDir = path.join(repoRoot, 'src-tauri', 'gen', 'android', 'app');
  if (!fs.existsSync(androidAppDir)) {
    console.error(
      `[sync-android-project] Android project directory not found: ${androidAppDir}. Run "npx tauri android init" first.`,
    );
    process.exit(1);
  }

  // 1. Sync adaptive launcher icons
  const resDir = path.join(androidAppDir, 'src', 'main', 'res');
  const iconSrcDir = path.join(repoRoot, 'src-tauri', 'icons', 'android');
  removeLauncherIcons(resDir);
  copyDirRecursive(iconSrcDir, resDir);
  console.log(`[sync-android-project] Synced launcher icons from ${iconSrcDir}`);

  // 2. Patch AndroidManifest.xml
  const manifestPath = path.join(androidAppDir, 'src', 'main', 'AndroidManifest.xml');
  if (fs.existsSync(manifestPath)) {
    const original = fs.readFileSync(manifestPath, 'utf8');
    const patched = patchAndroidManifest(original);
    fs.writeFileSync(manifestPath, patched, 'utf8');
    console.log('[sync-android-project] Patched AndroidManifest.xml (singleTask + Intent filters)');
  } else {
    console.warn(`[sync-android-project] AndroidManifest.xml not found at ${manifestPath}`);
  }

  // 3. Patch MainActivity.kt volume key hook
  const mainActivityPath = findMainActivityKt(path.join(androidAppDir, 'src', 'main', 'java'));
  if (mainActivityPath) {
    const originalKt = fs.readFileSync(mainActivityPath, 'utf8');
    const patchedKt = patchMainActivity(originalKt);
    fs.writeFileSync(mainActivityPath, patchedKt, 'utf8');
    console.log(`[sync-android-project] Patched ${mainActivityPath} (volume key hook)`);
  } else {
    console.warn('[sync-android-project] MainActivity.kt not found; skipped volume key hook');
  }

  // 4. Patch tauri.properties with versionName & monotonic versionCode
  const propsPath = path.join(androidAppDir, 'tauri.properties');
  const prevProps = fs.existsSync(propsPath) ? fs.readFileSync(propsPath, 'utf8') : '';
  const nextProps = patchTauriProperties(prevProps, versionName, versionCode);
  fs.writeFileSync(propsPath, nextProps, 'utf8');
  console.log(
    `[sync-android-project] Updated tauri.properties: versionName=${versionName}, versionCode=${versionCode}`,
  );
}

const isDirectExec =
  process.argv[1] &&
  path.resolve(process.argv[1]) === path.resolve(fileURLToPath(import.meta.url));
if (isDirectExec) {
  runCli();
}
