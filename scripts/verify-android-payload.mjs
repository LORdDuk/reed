import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const page = 16_384n;
const vault = 'Lio/github/lordduk/reed/android/SourceVault;';

/** Check the final ARM64 shared object, independently of its ZIP entry offset.
 * @param {Buffer} elf @param {string} name */
export function verifyLoadSegments(elf, name) {
  if (elf.length < 64 || elf.readUInt32BE(0) !== 0x7f454c46 ||
      elf[4] !== 2 || elf[5] !== 1 || elf.readUInt16LE(16) !== 3 || elf.readUInt16LE(18) !== 183) {
    throw new Error(name + ': expected an ARM64 ELF shared library');
  }
  const start = Number(elf.readBigUInt64LE(32));
  const size = elf.readUInt16LE(54);
  const count = elf.readUInt16LE(56);
  if (start < 64 || size < 56 || start + size * count > elf.length) {
    throw new Error(name + ': invalid ELF program headers');
  }
  let loads = 0;
  for (let i = 0; i < count; i++) {
    const at = start + i * size;
    if (elf.readUInt32LE(at) !== 1) continue;
    const offset = elf.readBigUInt64LE(at + 8);
    const vaddr = elf.readBigUInt64LE(at + 16);
    const alignment = elf.readBigUInt64LE(at + 48);
    if (alignment < page || (alignment & (alignment - 1n)) !== 0n ||
        offset % alignment !== vaddr % alignment) {
      throw new Error(name + ': PT_LOAD #' + i + ' is not 16 KiB compatible (p_align=' + alignment + ')');
    }
    loads++;
  }
  if (!loads) throw new Error(name + ': missing PT_LOAD');
  return loads;
}

/** Inspect exported class definitions, never just method-name strings in the DEX pool.
 * @param {string} dump */
export function hasSourceVault(dump) {
  const block = dump.split(/^\s*Class descriptor\s*:\s*/m).find(c => c.startsWith("'" + vault + "'"));
  if (!block) return false;
  const [header, ...methods] = block.split(/^\s*#\d+\s*:/m);
  if (!/Access flags\s*:.*\bPUBLIC\b/.test(header)) throw new Error('SourceVault must be public');
  for (const name of ['open', 'seal']) {
    if (!methods.some(method => method.match(/^\s*name\s*:\s*'([^']+)'/m)?.[1] === name &&
        /^\s*type\s*:\s*'\(\[B\)\[B'/m.test(method) &&
        /^\s*access\s*:.*\bPUBLIC STATIC\b/m.test(method))) {
      throw new Error('Missing public static SourceVault.' + name + '([B)[B in DEX');
    }
  }
  return true;
}

/** @param {string} listing */
export function payloadEntries(listing) {
  const names = listing.split(/\r?\n/);
  const libs = names.filter(n => n.endsWith('.so'));
  const dex = names.filter(n => /^classes(?:[2-9]|[1-9]\d+)?\.dex$/.test(n));
  if (!libs.includes('lib/arm64-v8a/libreed_lib.so') ||
      !libs.every(n => /^lib\/arm64-v8a\/[A-Za-z0-9_.+-]+\.so$/.test(n)) ||
      !dex.includes('classes.dex') || new Set([...libs, ...dex]).size !== libs.length + dex.length) {
    throw new Error('Missing, unexpected or duplicate native libraries or DEX files in ARM64 APK');
  }
  return { libs, dex };
}

/** zipalign -c accepts compressed entries without checking their alignment.
 * Build Tools 37 reports those as "(OK - compressed)" instead of "(OK)".
 * Require an affirmative, aligned STORED line for every library in the APK.
 * @param {string} listing @param {string[]} libs */
export function verifyNativeStorage(listing, libs) {
  const stored = new Set();
  for (const line of listing.split(/\r?\n/)) {
    const match = /^\s*(\d+)\s+(\S+\.so)\s+\(OK\)\s*$/.exec(line);
    if (match && BigInt(match[1]) % page === 0n) stored.add(match[2]);
  }
  for (const name of libs) {
    if (!stored.has(name)) throw new Error(name + ': expected a STORED, 16 KiB aligned ZIP entry');
  }
}

/** @param {string} tools @param {string} file */
export function verifyAndroidPayload(tools, file) {
  /** @param {string} name */
  const tool = name => path.resolve(tools, name + (process.platform === 'win32' ? '.exe' : ''));
  const apk = path.resolve(file);
  const alignment = execFileSync(tool('zipalign'), ['-c', '-v', '-P', '16', '4', apk],
    { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 });
  const { libs, dex } = payloadEntries(execFileSync('jar', ['tf', apk], { encoding: 'utf8' }));
  verifyNativeStorage(alignment, libs);
  const cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'reed-apk-'));
  try {
    // dexdump cannot read compressed multidex APKs on some Windows SDK versions.
    execFileSync('jar', ['xf', apk, ...libs, ...dex], { cwd });
    for (const name of libs) {
      const loads = verifyLoadSegments(fs.readFileSync(path.join(cwd, name)), name);
      console.log(name, loads, 'PT_LOAD segments compatible with 16 KiB pages');
    }
    const matches = dex.filter(name => fs.readFileSync(path.join(cwd, name)).includes(vault) &&
      hasSourceVault(execFileSync(tool('dexdump'), ['-e', name],
        { cwd, encoding: 'utf8', maxBuffer: 128 * 1024 * 1024 })));
    if (matches.length !== 1) throw new Error('Expected exactly one SourceVault definition in DEX');
    console.log('Verified STORED native libraries, ZIP alignment and SourceVault JNI signatures in', matches[0]);
  } finally {
    fs.rmSync(cwd, { recursive: true, force: true });
  }
}
