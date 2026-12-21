import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const cargoTomlPath = path.resolve(__dirname, '..', 'src-tauri', 'Cargo.toml');
const restore = process.argv.includes('--restore');

const desktopLine = 'crate-type = ["rlib"]';
const mobileLine = 'crate-type = ["staticlib", "cdylib", "rlib"]';

const content = fs.readFileSync(cargoTomlPath, 'utf8');

if (restore) {
  if (!content.includes(mobileLine)) {
    console.log('[prepare-android-cargo] 已经是桌面端 crate-type 配置，无需还原。');
    process.exit(0);
  }
  const updated = content.replace(mobileLine, desktopLine);
  fs.writeFileSync(cargoTomlPath, updated, 'utf8');
  console.log('[prepare-android-cargo] 已还原 crate-type = ["rlib"]。');
} else {
  if (content.includes(mobileLine)) {
    console.log('[prepare-android-cargo] 已启用移动端 crate-type 配置。');
    process.exit(0);
  }
  if (!content.includes(desktopLine)) {
    console.error('[prepare-android-cargo] 未找到预期的 crate-type = ["rlib"] 配置行。');
    process.exit(1);
  }
  const updated = content.replace(desktopLine, mobileLine);
  fs.writeFileSync(cargoTomlPath, updated, 'utf8');
  console.log('[prepare-android-cargo] 已切换 crate-type = ["staticlib", "cdylib", "rlib"]。');
}
