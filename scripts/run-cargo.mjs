import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '..');
const isWin = process.platform === 'win32';
const cargoExe = isWin ? 'cargo.exe' : 'cargo';

function hasCargoInPath(env) {
  const probe = spawnSync('cargo', ['--version'], {
    env,
    stdio: 'ignore',
    shell: false,
  });
  return probe.status === 0;
}

function isInsideDir(targetPath, baseDir) {
  const rel = path.relative(path.resolve(baseDir), path.resolve(targetPath));
  return rel === '' || (!rel.startsWith('..') && !path.isAbsolute(rel));
}

function isDirWritable(dir) {
  if (!dir) return false;
  const probe = path.join(
    dir,
    `.reed-tmp-probe-${process.pid}-${Date.now()}-${Math.random().toString(16).slice(2)}`,
  );
  try {
    const fd = fs.openSync(probe, 'wx+', 0o600);
    fs.closeSync(fd);
    fs.unlinkSync(probe);
    return true;
  } catch {
    try {
      fs.unlinkSync(probe);
    } catch {
      // ignore cleanup errors on unwritable directories
    }
    return false;
  }
}

function ensureWritableTempEnv(env) {
  if (env.REED_USE_SYSTEM_TEMP === '1') {
    return;
  }
  const tempKeys = ['TEMP', 'TMP', 'TMPDIR'];
  const existingKey = Object.keys(env).find((k) => tempKeys.includes(k.toUpperCase()));
  const currentDir = (existingKey ? env[existingKey] : '') || os.tmpdir();
  // On Windows, sandboxed runners and Defender rules can allow basic Node writes
  // in AppData\Local\Temp while denying Cargo/MinGW/tempfile exclusive creates
  // outside the repository. Keep Cargo temp files inside target/.tmp.
  if (isDirWritable(currentDir) && (!isWin || isInsideDir(currentDir, repoRoot))) {
    return;
  }
  const fallback = path.join(repoRoot, 'target', '.tmp');
  fs.mkdirSync(fallback, { recursive: true });
  for (const k of Object.keys(env)) {
    if (tempKeys.includes(k.toUpperCase())) {
      delete env[k];
    }
  }
  env.TEMP = fallback;
  env.TMP = fallback;
  env.TMPDIR = fallback;
}

function resolveCargoEnv() {
  const env = { ...process.env };
  ensureWritableTempEnv(env);
  if (hasCargoInPath(env)) {
    return { cmd: 'cargo', env };
  }

  const candidateRoots = [
    process.env.REED_RUST_ROOT,
    path.resolve(repoRoot, '..'),
  ].filter(Boolean);

  for (const root of candidateRoots) {
    const cargoHome = path.join(root, 'rust', 'cargo');
    const rustupHome = path.join(root, 'rust', 'rustup');
    const cargoBin = path.join(cargoHome, 'bin');
    const cargoPath = path.join(cargoBin, cargoExe);

    if (fs.existsSync(cargoPath)) {
      const pathEntries = [cargoBin];
      const mingwBin = path.join(root, 'mingw64', 'bin');
      if (fs.existsSync(mingwBin)) {
        pathEntries.push(mingwBin);
      }
      const pathKey = Object.keys(env).find((k) => k.toLowerCase() === 'path') ?? 'PATH';
      if (env[pathKey]) {
        pathEntries.push(env[pathKey]);
      }

      env.CARGO_HOME = env.CARGO_HOME || cargoHome;
      env.RUSTUP_HOME = env.RUSTUP_HOME || rustupHome;
      env[pathKey] = pathEntries.join(path.delimiter);
      return { cmd: cargoPath, env };
    }
  }

  console.error(
    '[run-cargo] 未找到 cargo。请将 Rust 加入 PATH，或设置环境变量 REED_RUST_ROOT 指向包含 rust/cargo 与 mingw64 的目录。',
  );
  process.exit(1);
}

const args = process.argv.slice(2);
const { cmd, env } = resolveCargoEnv();

const result = spawnSync(cmd, args, {
  cwd: repoRoot,
  env,
  stdio: 'inherit',
  shell: false,
});

if (result.error) {
  console.error(`[run-cargo] 执行失败: ${result.error.message}`);
  process.exit(1);
}

process.exit(result.status ?? 1);
