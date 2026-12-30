import { describe, expect, it } from 'vitest';
import { hasSourceVault, payloadEntries, verifyLoadSegments, verifyNativeStorage } from '../scripts/verify-android-payload.mjs';
import { verifyAndroidPlatform } from '../scripts/verify-android-apk.mjs';

function arm64Elf(...alignments: bigint[]) {
  const elf = Buffer.alloc(64 + alignments.length * 56);
  elf.set([0x7f, 0x45, 0x4c, 0x46, 2, 1]);
  elf.writeUInt16LE(3, 16);
  elf.writeUInt16LE(183, 18);
  elf.writeBigUInt64LE(64n, 32);
  elf.writeUInt16LE(56, 54);
  elf.writeUInt16LE(alignments.length, 56);
  alignments.forEach((alignment, i) => {
    elf.writeUInt32LE(1, 64 + i * 56);
    elf.writeBigUInt64LE(alignment, 64 + i * 56 + 48);
  });
  return elf;
}

describe('Android release payload', () => {
  it('requires affirmative uncompressed alignment for every native library', () => {
    const libs = ['lib/arm64-v8a/libreed_lib.so', 'lib/arm64-v8a/libextra.so'];
    const first = '     2053 classes.dex (OK - compressed)\r\n  753664 ' + libs[0] + ' (OK)\r\n';
    const second = '  819200 ' + libs[1] + ' (OK)';
    expect(() => verifyNativeStorage(first + second, libs)).not.toThrow();
    for (const bad of ['', second.replace('(OK)', '(OK - compressed)'), second.replace('819200', '819201')]) {
      expect(() => verifyNativeStorage(first + bad, libs)).toThrow(/libextra\.so.*STORED/);
    }
  });

  it('checks all load segments, including congruence and malformed tables', () => {
    expect(verifyLoadSegments(arm64Elf(16384n, 65536n), 'ok')).toBe(2);
    for (const bad of [4096n, 0n, 24576n]) {
      expect(() => verifyLoadSegments(arm64Elf(16384n, bad), 'bad.so')).toThrow(/bad.so: PT_LOAD #1/);
    }
    const elf = arm64Elf(16384n);
    elf.writeBigUInt64LE(4096n, 64 + 16);
    expect(() => verifyLoadSegments(elf, 'bad')).toThrow(/16 KiB/);
    expect(() => verifyLoadSegments(elf.subarray(0, -1), 'short')).toThrow(/headers/);
    expect(() => verifyLoadSegments(arm64Elf(), 'empty')).toThrow(/PT_LOAD/);
    expect(() => verifyLoadSegments(Buffer.alloc(0), 'empty')).toThrow(/ELF/);
  });

  it('extracts only expected names, including additional libraries and multidex files', () => {
    const libs = ['lib/arm64-v8a/libreed_lib.so', 'lib/arm64-v8a/libc++_shared.so'];
    const dex = ['classes.dex', 'classes2.dex', 'classes10.dex'];
    const listing = [...libs, ...dex, 'res/raw/book.txt'].join('\r\n');
    expect(payloadEntries(listing)).toEqual({ libs, dex });
    for (const bad of [libs[0], dex[0], 'lib/x86/libabc.so', 'lib/arm64-v8a/../../other.so']) {
      expect(() => payloadEntries(listing + '\n' + bad)).toThrow();
    }
    expect(() => payloadEntries('classes.dex')).toThrow();
  });

  it('requires both public static JNI signatures on the actual vault class', () => {
    const header = "Class descriptor  : 'Lio/github/lordduk/reed/android/SourceVault;'\n" +
      '  Access flags      : 0x0011 (PUBLIC FINAL)\n  Direct methods    -\n';
    const method = (name: string) => "    #3              : (in Lexample;)\n" +
      "      name          : '" + name + "'\n      type          : '([B)[B'\n" +
      '      access        : 0x0019 (PUBLIC STATIC FINAL)\n';
    const other = header.replace('SourceVault', 'Unrelated');
    const dump = header + method('open') + method('seal');
    expect(hasSourceVault(other + dump.replaceAll('\n', '\r\n'))).toBe(true);
    expect(hasSourceVault(other + method('open') + method('seal'))).toBe(false);
    for (const broken of [dump.replace('STATIC', ''), dump.replace('([B)[B', '([B)V'),
      dump.replace('PUBLIC', 'PRIVATE'), header + method('open') + other + method('seal')]) {
      expect(() => hasSourceVault(broken)).toThrow(/SourceVault/);
    }
  });

  it('fails if either SDK in packaged badging drifts from the generated project', () => {
    const good = "package: name='reed' compileSdkVersion='37'\ntargetSdkVersion:'37'\n";
    expect(() => verifyAndroidPlatform(good)).not.toThrow();
    expect(() => verifyAndroidPlatform(good.replace('37', '36'))).toThrow();
    expect(() => verifyAndroidPlatform(good.split('\n')[0])).toThrow();
  });
});
