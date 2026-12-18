import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const projectRoot = path.resolve(__dirname, '..');

const pkgPath = path.join(projectRoot, 'node_modules', 'pdfjs-dist', 'package.json');
const srcCmapsDir = path.join(projectRoot, 'node_modules', 'pdfjs-dist', 'cmaps');
const srcStandardFontsDir = path.join(projectRoot, 'node_modules', 'pdfjs-dist', 'standard_fonts');
const dstRoot = path.join(projectRoot, 'public', 'pdfjs');
const dstCmapsDir = path.join(dstRoot, 'cmaps');
const dstStandardFontsDir = path.join(dstRoot, 'standard_fonts');
const cacheDir = path.join(projectRoot, 'node_modules', '.cache');
const markerFile = path.join(cacheDir, 'reed-pdfjs.version');
const legacyMarkerFile = path.join(dstRoot, '.version');

if (!fs.existsSync(pkgPath) || !fs.existsSync(srcCmapsDir) || !fs.existsSync(srcStandardFontsDir)) {
  console.error('pdfjs-dist cmaps or standard_fonts directory was not found in node_modules/pdfjs-dist.');
  process.exit(1);
}

fs.rmSync(legacyMarkerFile, { force: true });

const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));
const targetVersion = String(pkg.version ?? 'unknown');

if (
  fs.existsSync(markerFile) &&
  fs.existsSync(dstCmapsDir) &&
  fs.existsSync(dstStandardFontsDir)
) {
  const existing = fs.readFileSync(markerFile, 'utf8').trim();
  if (existing === targetVersion) {
    process.exit(0);
  }
}

fs.rmSync(dstCmapsDir, { recursive: true, force: true });
fs.rmSync(dstStandardFontsDir, { recursive: true, force: true });
fs.mkdirSync(dstCmapsDir, { recursive: true });
fs.mkdirSync(dstStandardFontsDir, { recursive: true });
fs.mkdirSync(cacheDir, { recursive: true });
fs.cpSync(srcCmapsDir, dstCmapsDir, { recursive: true });
fs.cpSync(srcStandardFontsDir, dstStandardFontsDir, { recursive: true });
fs.writeFileSync(markerFile, `${targetVersion}\n`, 'utf8');

console.log(`Synced pdfjs-dist ${targetVersion} CMaps & standard_fonts to public/pdfjs/`);
