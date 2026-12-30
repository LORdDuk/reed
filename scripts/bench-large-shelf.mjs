// Opt-in, local-only benchmark. The Rust fixture owns a fresh temporary shelf.
// --input replays a saved Rust test log. Add --ui to also measure today's UI.
import { spawnSync } from 'node:child_process';
import { mkdirSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const root = fileURLToPath(new URL('../', import.meta.url));
const tmp = fileURLToPath(new URL('../target/.tmp/', import.meta.url));
const { values } = parseArgs({ options: { input: { type: 'string' }, ui: { type: 'boolean' } } });

function run(args) {
  mkdirSync(tmp, { recursive: true });
  const command = spawnSync(process.execPath, args, {
    cwd: root, encoding: 'utf8', maxBuffer: 8 * 1024 * 1024,
    env: { ...process.env, TEMP: tmp, TMP: tmp, TMPDIR: tmp, NO_COLOR: '1', VITE_REED_BENCH_UI: '1' },
  });
  if (command.error) throw command.error;
  if (command.status !== 0) throw new Error(command.stdout + command.stderr);
  return command.stdout + '\n' + command.stderr;
}

function samples(log, marker) {
  return log.split(/\r?\n/).filter((line) => line.includes(marker))
    .map((line) => JSON.parse(line.slice(line.indexOf(marker) + marker.length)));
}

function summarize(values) {
  if (values.length < 20 || values.some((v) => !Number.isFinite(v) || v < 0)) {
    throw new Error('缺少有效的 20 轮样本');
  }
  const sorted = values.toSorted((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  const median = (sorted[mid] + sorted[Math.floor((sorted.length - 1) / 2)]) / 2;
  const p95 = sorted[Math.ceil(sorted.length * .95) - 1];
  return { n: sorted.length, median: +median.toFixed(3), p95: +p95.toFixed(3) };
}

function readLog(path) {
  const buf = readFileSync(path);
  return buf.toString(buf[0] === 0xff && buf[1] === 0xfe ? 'utf16le' : 'utf8');
}

const log = values.input ? readLog(values.input) : run([
  'scripts/run-cargo.mjs', 'test', '-p', 'reed', '--lib', '--locked', '--offline',
  'benchmark_large_shelf', '--', '--ignored', '--nocapture',
]);
const rows = samples(log, 'REED_BENCH ');
if (rows.length !== 20 || rows.some((r, i) => r.round !== i || r.switchMs.length !== 50)) {
  throw new Error('需要同一轮基准的 20 个冷会话，每个会话连续切书 50 次');
}
const report = {
  source: values.input ?? 'local',
  fixture: { standalone: 1000, folders: 20, candidates: 2000, switchesPerSession: 50 },
  coldSessionMs: summarize(rows.map((r) => r.coldMs)),
  switchMs: summarize(rows.flatMap((r) => r.switchMs)),
  firstSearchMs: summarize(rows.map((r) => r.searchMs)),
  workerReleaseMs: summarize(rows.map((r) => r.releaseMs)),
  processPeakMiB: rows.every((r) => r.peakMiB > 0) ? summarize(rows.map((r) => r.peakMiB)) : null,
};
if (!values.input || values.ui) {
  const output = run(['node_modules/vitest/vitest.mjs', 'run', 'tests/search-and-shelf.test.ts', '-t', 'stop ignores', '--reporter=verbose']);
  const ui = samples(output, 'REED_UI ');
  for (const client of ['desktop', 'mobile']) {
    report[client + 'UiStopMs'] = summarize(ui.find((r) => r.client === client)?.times ?? []);
  }
}
console.log(JSON.stringify(report, null, 2));
