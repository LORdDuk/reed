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
 * Match Tauri's default bundle.android.versionCode (including direct CLI builds).
 * https://v2.tauri.app/reference/config/#versioncode
 * SemVer pre-release labels share their base version's code.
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
  if (minor >= 1000 || patch >= 1000) {
    throw new Error(
      `Android versionCode overflow risk for "${semver}": minor and patch must be < 1000`,
    );
  }
  const code = major * 1000000 + minor * 1000 + patch;
  if (!Number.isSafeInteger(code) || code < 1 || code > 2100000000) {
    throw new Error(`Android versionCode outside 1..2100000000 for "${semver}": ${code}`);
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
 * playback services and Reed document open/share intent filters.
 * @param {string} xml
 * @returns {string}
 */
export function patchAndroidManifest(xml) {
  let out = String(xml);

  // The plugin passes a session ID to the in-process service, never a chapter-sized Intent.
  for (const name of ['FOREGROUND_SERVICE', 'FOREGROUND_SERVICE_MEDIA_PLAYBACK', 'WAKE_LOCK']) {
    const permission = 'android.permission.' + name;
    const declared = Array.from(out.matchAll(/<uses-permission\b[^>]*android:name\s*=\s*["']([^"']+)["']/g))
      .some((match) => match[1] === permission);
    if (!declared) {
      out = out.replace(/<application\b/, '<uses-permission android:name="' + permission + '" />\n    <application');
    }
  }
  const query = '<intent><action android:name="android.intent.action.TTS_SERVICE" /></intent>';
  if (!/<queries\b[^>]*>[\s\S]*?<action\b[^>]*android:name\s*=\s*["']android\.intent\.action\.TTS_SERVICE["']/.test(out)) {
    if (out.includes('</queries>')) {
      out = out.replace('</queries>', query + '\n    </queries>');
    } else if (/<queries\s*\/>/.test(out)) {
      out = out.replace(/<queries\s*\/>/, '<queries>' + query + '</queries>');
    } else {
      out = out.replace(/<application\b/, '<queries>' + query + '</queries>\n    <application');
    }
  }
  const serviceName = 'io.github.lordduk.reed.android.ReadingService';
  const attributes = 'android:exported="false" android:foregroundServiceType="mediaPlayback" android:stopWithTask="true"';
  const existing = /<service\b(?=[^>]*android:name\s*=\s*["']io\.github\.lordduk\.reed\.android\.ReadingService["'])[^>]*>/;
  if (existing.test(out)) {
    out = out.replace(existing, tag => tag
      .replace(/\s+android:(?:exported|foregroundServiceType|stopWithTask)\s*=\s*["'][^"']*["']/g, '')
      .replace(/\s*(\/?>)$/, ' ' + attributes + ' $1'));
  } else {
    const service = '<service android:name="' + serviceName + '" ' + attributes + ' />';
    out = out.replace('</application>', '    ' + service + '\n    </application>');
  }

  // Also handle an empty <application> tag on the first synchronization.
  out = out.replace(/<application\b[^>]*>/, tag =>
    /android:enableOnBackInvokedCallback\s*=/.test(tag) ? tag :
      tag.replace(/<application\b/, '<application android:enableOnBackInvokedCallback="true"'));

  // Keep source secrets, old plaintext and vault references out of both
  // Android backup formats and device-to-device transfers.
  out = out.replace(/<application\b[^>]*>/, tag => tag
    .replace(/\s+android:(?:fullBackupContent|dataExtractionRules)\s*=\s*["'][^"']*["']/g, '')
    .replace(/<application\b/, '<application android:fullBackupContent="@xml/reed_backup_rules" android:dataExtractionRules="@xml/reed_extraction_rules"'));

  // A second reader Activity would have a separate plugin and intent queue.
  const mainActivityTag = /<activity\b[^>]*android:name\s*=\s*["'][^"']*\.MainActivity["'][^>]*>/;
  out = out.replace(mainActivityTag, tag => {
    const mode = 'android:launchMode="singleTask"';
    return /android:launchMode\s*=/.test(tag)
      ? tag.replace(/android:launchMode\s*=\s*["'][^"']*["']/, mode)
      : tag.replace(/<activity\b/, '<activity\n            ' + mode);
  });

  const block = buildIntentFilterBlock();
  const startIdx = out.indexOf(INTENT_FILTER_START);
  const endIdx = out.indexOf(INTENT_FILTER_END);
  if (startIdx !== -1 && endIdx !== -1 && endIdx > startIdx) {
    const before = out.slice(0, startIdx).replace(/[ \t]*$/, '');
    const after = out.slice(endIdx + INTENT_FILTER_END.length);
    out = `${before}${block}${after}`;
  } else {
    const mainActivityMatch = out.match(
      /(<activity\b[^>]*android:name\s*=\s*["'][^"']*\.MainActivity["'][^>]*>[\s\S]*?)(\s*<\/activity>)/,
    );
    if (mainActivityMatch) {
      out = out.replace(
        mainActivityMatch[0],
        `${mainActivityMatch[1]}\n${block}${mainActivityMatch[2]}`,
      );
    }
  }

  return patchLauncherEntries(out);
}

// Use the platform splash attributes only on API 31+. The other resource
// configurations inherit the generated Material theme without a second Activity.
/** @param {string} xml */
function patchLauncherEntries(xml) {
  const components = [
    ['ReedShortcutActivity', '<activity android:name=".ReedShortcutActivity" android:exported="true" android:taskAffinity="" android:excludeFromRecents="true" android:theme="@android:style/Theme.NoDisplay" />'],
    ['ReedContinueWidget', [
      '<receiver android:name=".ReedContinueWidget" android:exported="false" android:label="@string/reed_widget_title">',
      '            <intent-filter><action android:name="android.appwidget.action.APPWIDGET_UPDATE" /></intent-filter>',
      '            <meta-data android:name="android.appwidget.provider" android:resource="@xml/reed_continue_widget" />',
      '        </receiver>',
    ].join('\n')],
  ];
  const declared = new Set(Array.from(xml.matchAll(
    /<(?:receiver|activity)\b[^>]*android:name\s*=\s*["']([^"']+)["']/g,
  ), match => match[1].split('.').pop()));
  for (const [name, declaration] of components) {
    if (!declared.has(name)) {
      xml = xml.replace('</application>', '    ' + declaration + '\n    </application>');
    }
  }
  const main = /(<activity\b[^>]*android:name\s*=\s*["'][^"']*\.MainActivity["'][^>]*>)([\s\S]*?)(<\/activity>)/;
  return xml.replace(main, (_, start, body, end) => {
    const theme = 'android:theme="@style/ReedLaunchTheme"';
    start = /android:theme\s*=/.test(start)
      ? start.replace(/android:theme\s*=\s*["'][^"']*["']/, theme)
      : start.replace(/>$/, '\n            ' + theme + '>');
    const meta = '<meta-data android:name="android.app.shortcuts" android:resource="@xml/reed_shortcuts" />';
    const shortcuts = /<meta-data\b[^>]*android:name\s*=\s*["']android\.app\.shortcuts["'][^>]*\/>/;
    body = shortcuts.test(body) ? body.replace(shortcuts, meta) : '\n            ' + meta + body;
    return start + body + end;
  });
}

/**
 * Idempotently update tauri.properties versionCode and versionName.
 * @param {string} content
 * @param {string} versionName
 * @returns {string}
 */
export function patchTauriProperties(content, versionName) {
  const versionCode = computeAndroidVersionCode(versionName);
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
 * Forward volume keys and floating selection lifecycle to ReedAndroidPlugin.
 * @param {string} kt
 * @returns {string}
 */
export function patchMainActivity(kt) {
  // Run intent handoff before Tauri starts loading the WebView and plugins.
  const base = /(class\s+MainActivity\s*:\s*)(?:TauriActivity|ReedIntentActivity)\s*\(\s*\)/;
  if (!base.test(kt)) {
    throw new Error('Cannot install reader lifecycle hooks in generated MainActivity');
  }
  let out = String(kt).replace(base, '$1ReedIntentActivity()');
  const importsToAdd = [
    'import android.view.KeyEvent',
    'import android.view.ActionMode',
    'import android.webkit.WebView',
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
    '  override fun onWebViewCreate(webView: WebView) {',
    '    super.onWebViewCreate(webView)',
    '    ReedAndroidPlugin.onReaderWebViewCreated(this, webView)',
    '  }',
    '',
    '  override fun dispatchKeyEvent(event: KeyEvent): Boolean {',
    '    if (ReedAndroidPlugin.handleKeyEvent(this, event)) {',
    '      return true',
    '    }',
    '    return super.dispatchKeyEvent(event)',
    '  }',
    '',
    '  override fun onActionModeStarted(mode: ActionMode?) {',
    '    if (mode == null) return',
    '    super.onActionModeStarted(mode)',
    '    ReedAndroidPlugin.onSelectionModeStarted(this, mode)',
    '  }',
    '',
    '  override fun onActionModeFinished(mode: ActionMode?) {',
    '    if (mode == null) return',
    '    ReedAndroidPlugin.onSelectionModeFinished(this, mode)',
    '    super.onActionModeFinished(mode)',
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
  if (!out.includes(hookBlock)) {
    throw new Error('Cannot install reader lifecycle hooks in generated MainActivity');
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
 * Use the same release version as the desktop app and both Rust builds.
 * @param {string} repoRoot
 * @returns {string}
 */
export function readAndroidVersion(repoRoot) {
  const versionPath = path.join(repoRoot, 'src-tauri', 'tauri.conf.json');
  const parsed = JSON.parse(fs.readFileSync(versionPath, 'utf8'));
  const raw = String(parsed?.version ?? '').trim();
  if (parsed.bundle?.android?.versionCode != null || parsed.bundle?.android?.autoIncrementVersionCode) {
    throw new Error('Reed uses the shared SemVer only. Remove Android versionCode overrides.');
  }
  if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(raw)) {
    throw new Error(`Invalid Android version in ${versionPath}: "${raw}"`);
  }
  const pkg = JSON.parse(fs.readFileSync(path.join(repoRoot, 'package.json'), 'utf8'));
  const lock = JSON.parse(fs.readFileSync(path.join(repoRoot, 'package-lock.json'), 'utf8'));
  const cargo = fs.readFileSync(path.join(repoRoot, 'Cargo.toml'), 'utf8');
  const workspace = cargo.match(/^\[workspace\.package\]\s*\r?\n([^\[]*)/m)?.[1];
  const rustVersion = workspace?.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
  if ([pkg.version, lock.version, lock.packages?.['']?.version, rustVersion].some((v) => v !== raw)) {
    throw new Error('Reed version mismatch across Tauri, npm, lockfile and Cargo workspace');
  }
  return raw;
}

/**
 * @param {string} repoRoot
 * @param {string} mainDir
 */
export function syncAndroidShell(repoRoot, mainDir) {
  const source = path.join(repoRoot, 'src-tauri', 'android-shell');
  if (!fs.existsSync(path.join(source, 'res', 'values-v31', 'reed_launch_theme.xml'))) {
    throw new Error('Missing Reed Android launcher resources');
  }
  copyDirRecursive(source, mainDir);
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

  syncAndroidShell(repoRoot, path.join(androidAppDir, 'src', 'main'));

  // 2. Patch AndroidManifest.xml
  const manifestPath = path.join(androidAppDir, 'src', 'main', 'AndroidManifest.xml');
  if (fs.existsSync(manifestPath)) {
    const original = fs.readFileSync(manifestPath, 'utf8');
    const patched = patchAndroidManifest(original);
    if (!patched.includes(INTENT_FILTER_START) || !patched.includes('android:launchMode="singleTask"') ||
        !patched.includes('io.github.lordduk.reed.android.ReadingService')) {
      throw new Error('Generated Android manifest is missing reader intents or the playback service');
    }
    fs.writeFileSync(manifestPath, patched, 'utf8');
    console.log('[sync-android-project] Patched AndroidManifest.xml (singleTask + Intent filters)');
  } else {
    throw new Error(`AndroidManifest.xml not found at ${manifestPath}`);
  }

  // 3. Patch MainActivity.kt volume key and selection hooks
  const mainActivityPath = findMainActivityKt(path.join(androidAppDir, 'src', 'main', 'java'));
  if (mainActivityPath) {
    const originalKt = fs.readFileSync(mainActivityPath, 'utf8');
    const patchedKt = patchMainActivity(originalKt);
    fs.writeFileSync(mainActivityPath, patchedKt, 'utf8');
    console.log(`[sync-android-project] Patched ${mainActivityPath} (reader lifecycle hooks)`);
  } else {
    throw new Error('MainActivity.kt not found, cannot install reader lifecycle hooks');
  }

  // 4. Patch tauri.properties with versionName & monotonic versionCode
  const propsPath = path.join(androidAppDir, 'tauri.properties');
  const prevProps = fs.existsSync(propsPath) ? fs.readFileSync(propsPath, 'utf8') : '';
  const nextProps = patchTauriProperties(prevProps, versionName);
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
