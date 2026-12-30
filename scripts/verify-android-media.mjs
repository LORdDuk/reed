// Run with a test book already playing. Only --exercise sends global keys.
// Never print the raw Android dumps: they include titles and other applications.
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const app = 'io.github.lordduk.reed';

/** @param {string[]} lines @param {string} target */
function sessionDetails(lines, target) {
  const expectedTag = target.split('/')[1];
  const start = lines.findIndex(line => {
    const [tag, name] = line.trim().split(/\s+/);
    return tag === expectedTag && name === target;
  });
  if (start < 0) return '';
  const indent = lines[start].search(/\S/);
  let end = start + 1;
  while (end < lines.length && lines[end].search(/\S/) > indent) end++;
  return lines.slice(start, end).join('\n');
}

/**
 * @param {string} sessions
 * @param {string} audio
 */
export function readReedMedia(sessions, audio) {
  const lines = sessions.split(/\r?\n/);
  // Telecom can temporarily own global keys while the ordinary button
  // session still points to Reed. Do not test a key during that handoff.
  const priority = sessions.match(/^\s*Global priority session is (\S+)/m)?.[1];
  if (priority && priority !== 'null' && !/\bactive=false\b/.test(sessionDetails(lines, priority))) {
    throw new Error('系统优先会话正在接管媒体键或状态未知，请在通话结束后复测');
  }
  const target = sessions.match(/^\s*Media button session is (\S+)/m)?.[1];
  if (!target?.startsWith(app + '/ReedSpeech/')) throw new Error('系统未选择 Reed 作为媒体键接收者');
  const session = sessionDetails(lines, target);
  if (!session) throw new Error('未找到对应的 Reed 会话');
  const uid = session.match(/\bownerUid=(\d+)/)?.[1];
  const state = session.match(/\bstate=PlaybackState\s*\{state=(?:\w+\()?([23])\b/)?.[1];
  if (!uid || !state || !/\bactive=true\b/.test(session)) throw new Error('Reed 会话未激活或系统格式无法识别');
  const players = audio.split(/\r?\n/).filter(line =>
    /^\s*AudioPlaybackConfiguration\b/.test(line) &&
    line.includes('u/pid:' + uid + '/') && /\bstate:started\b/.test(line) &&
    /\busage=USAGE_MEDIA\b/.test(line) && /\bcontent=CONTENT_TYPE_SPEECH\b/.test(line));
  return { target, uid, playing: state === '3', tracks: players.length };
}

/** @param {(...args: string[]) => string} shell */
export async function checkReedMedia(shell, exercise = false) {
  function inspect() {
    return readReedMedia(shell('dumpsys', 'media_session'), shell('dumpsys', 'audio'));
  }
  const current = inspect();
  if (!current.playing || current.tracks !== 1) throw new Error('请先让 Reed 播放测试书并确认只有一条朗读音轨');
  if (!exercise) return current;

  /** @param {ReturnType<typeof readReedMedia>} next */
  const same = next => {
    if (next.target !== current.target || next.uid !== current.uid) throw new Error('媒体会话已切换，停止检查');
    return next;
  };
  for (const action of ['pause', 'play']) {
    const playing = action === 'play';
    if (same(inspect()).playing === playing) throw new Error('播放状态已被外部改变，停止检查');
    shell('cmd', 'media_session', 'dispatch', action);
    const deadline = Date.now() + 8000;
    for (;;) {
      await delay(220);
      const next = same(inspect());
      if (next.playing === playing && next.tracks === Number(playing)) break;
      if (Date.now() >= deadline) throw new Error('系统全局媒体键未生效 ' + action);
    }
  }
  return current;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const { values } = parseArgs({ options: { serial: { type: 'string' }, exercise: { type: 'boolean' } } });
    if (!values.serial || values.serial.startsWith('-')) {
      throw new Error('用法 node scripts/verify-android-media.mjs --serial <测试设备序列号> [--exercise]');
    }
    const serial = values.serial;
    /** @param {...string} args */
    const shell = (...args) => execFileSync('adb', ['-s', serial, 'shell', ...args], {
      encoding: 'utf8', timeout: 10_000, maxBuffer: 8 * 1024 * 1024, windowsHide: true,
    });
    const result = await checkReedMedia(shell, values.exercise);
    console.log('已确认 Reed 媒体键路由和单条朗读音轨', result.uid, values.exercise ? '全局暂停与恢复通过' : '');
  } catch (error) {
    console.error(error instanceof Error ? error.message : '媒体键检查失败');
    process.exitCode = 1;
  }
}
