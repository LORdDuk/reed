import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '..');
const rawArgs = new Set(process.argv.slice(2));

const fast = rawArgs.has('--fast');
const feOnly = rawArgs.has('--fe-only');
const rustOnly = rawArgs.has('--rust-only');

if (feOnly && rustOnly) {
  console.error('[verify] --fe-only 与 --rust-only 不能同时使用。');
  process.exit(1);
}

const isWin = process.platform === 'win32';
const npmExe = isWin ? (process.env.ComSpec || 'cmd.exe') : 'npm';

const allSteps = [
  { group: 'fe', label: 'svelte-check (npm run check)', args: ['run', 'check'] },
  { group: 'fe', label: 'test types (npm run check:tests)', args: ['run', 'check:tests'] },
  { group: 'fe', label: 'frontend tests (npm test)', args: ['test'] },
  ...(!fast
    ? [{ group: 'fe', label: 'vite build (npm run build)', args: ['run', 'build'] }]
    : []),
  { group: 'rust', label: 'cargo fmt check (npm run fmt:rust)', args: ['run', 'fmt:rust'] },
  { group: 'rust', label: 'cargo clippy (npm run lint:rust)', args: ['run', 'lint:rust'] },
  { group: 'rust', label: 'cargo test (npm run test:rust)', args: ['run', 'test:rust'] },
];

const steps = allSteps.filter((step) => {
  if (feOnly) return step.group === 'fe';
  if (rustOnly) return step.group === 'rust';
  return true;
});

const summary = [];
const totalStart = performance.now();

for (const step of steps) {
  console.log(`\n==> ${step.label}`);
  const start = performance.now();
  const res = isWin
    ? spawnSync(npmExe, ['/d', '/s', '/c', 'npm.cmd', ...step.args], {
        cwd: repoRoot,
        stdio: 'inherit',
        shell: false,
      })
    : spawnSync(npmExe, step.args, {
        cwd: repoRoot,
        stdio: 'inherit',
        shell: false,
      });
  const elapsedMs = performance.now() - start;
  const ok = res.status === 0;
  summary.push({ label: step.label, ok, elapsedMs });
  if (!ok) {
    printSummary(summary, performance.now() - totalStart);
    process.exit(res.status ?? 1);
  }
}

printSummary(summary, performance.now() - totalStart);

function printSummary(rows, totalMs) {
  console.log('\n=== Verification Summary ===');
  for (const row of rows) {
    const status = row.ok ? 'PASS' : 'FAIL';
    const secs = (row.elapsedMs / 1000).toFixed(2);
    console.log(`  [${status}] ${row.label} (${secs}s)`);
  }
  console.log(`Total: ${(totalMs / 1000).toFixed(2)}s`);
}
