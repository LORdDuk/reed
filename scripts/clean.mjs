import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const projectRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const generatedDirectories = ['target', 'dist', path.join('public', 'pdfjs')];

for (const relativePath of generatedDirectories) {
  const absolutePath = path.join(projectRoot, relativePath);
  fs.rmSync(absolutePath, { recursive: true, force: true });
  console.log(`[clean] removed ${relativePath}`);
}

console.log('[clean] kept node_modules/ and release/ (developer dependencies and release artifacts).');
