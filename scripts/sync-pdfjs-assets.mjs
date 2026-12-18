import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const projectRoot = path.resolve(__dirname, '..');

const pkgPath = path.join(projectRoot, 'node_modules', 'pdfjs-dist', 'package.json');
const srcCmapsDir = path.join(projectRoot, 'node_modules', 'pdfjs-dist', 'cmaps');
const dstRoot = path.join(projectRoot, 'public', 'pdfjs');
const dstCmapsDir = path.join(dstRoot, 'cmaps');
const markerFile = path.join(dstRoot, '.version');

if (!fs.existsSync(pkgPath) || !fs.existsSync(srcCmapsDir)) {
  console.error('pdfjs-dist cmaps directory was not found in node_modules/pdfjs-dist.');
  process.exit(1);
}

const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));
const targetVersion = String(pkg.version ?? 'unknown');

if (fs.existsSync(markerFile) && fs.existsSync(dstCmapsDir)) {
  const existing = fs.readFileSync(markerFile, 'utf8').trim();
  if (existing === targetVersion) {
    process.exit(0);
  }
}

fs.rmSync(dstCmapsDir, { recursive: true, force: true });
fs.mkdirSync(dstCmapsDir, { recursive: true });
fs.cpSync(srcCmapsDir, dstCmapsDir, { recursive: true });
fs.writeFileSync(markerFile, `${targetVersion}\n`, 'utf8');

console.log(`Synced pdfjs-dist ${targetVersion} CMaps to public/pdfjs/cmaps/`);
