import { addPluginListener, invoke } from '@tauri-apps/api/core';

export interface LocalFont {
  id: string;
  name: string;
  legacyId?: string;
}

export const fontFamily = (id: string) => `ReedFont_${id}`;
export function matchesReaderFont(family: string | undefined, font: LocalFont): boolean {
  return family === fontFamily(font.id) || (!!font.legacyId && family === fontFamily(font.legacyId));
}
export const fontList = () => invoke<LocalFont[]>('android_list_fonts');
const imports = new Set<(font: LocalFont) => void>();

export async function importFont(recover = false) {
  const font = recover
    ? await invoke<LocalFont | null>('android_import_font', { recover: true })
    : await invoke<LocalFont | null>('android_import_font');
  if (font) for (const notify of imports) notify(font);
  return font;
}
// A restored picker has no original WebView promise. The event carries no URI.
// Consume the native result once and respect any newer preference change.
export async function listenForRecoveredFont(
  revision: () => number,
  choose: (family: string) => void,
  report: (message: string) => void,
) {
  let active = true;
  const listener = await addPluginListener('reed-android', 'reader-font-ready', async () => {
    if (!active) return;
    const before = revision();
    try {
      const font = await importFont(true);
      if (!active || !font) return;
      if (revision() === before) choose(fontFamily(font.id));
      report(`已恢复导入字体「${font.name}」`);
    } catch (err) {
      if (active) report(err instanceof Error ? err.message : String(err));
    }
  });
  return () => {
    active = false;
    void listener.unregister().catch(() => {});
  };
}

export const removeFont = (id: string) => invoke<void>('android_remove_font', { id });

// Each preferences change disposes the previous face, including in-flight reads.
export function mountReaderFont(family: string, loaded: () => void, failed: () => void) {
  const id = /^ReedFont_([a-f0-9]{16}(?:[a-f0-9]{16})?)$/.exec(family)?.[1];
  if (!id) return;
  let revision = 0;
  let face: FontFace | undefined;

  async function load() {
    const version = ++revision;
    try {
      const data = await invoke<ArrayBuffer | number[]>('android_read_font', { id });
      if (version !== revision) return;
      // Tauri's postMessage fallback returns raw responses as JSON byte arrays.
      const bytes = Array.isArray(data) ? new Uint8Array(data).buffer : data;
      const decoded = await new FontFace(family, bytes).load();
      if (version !== revision) return;
      document.fonts.add(decoded);
      face = decoded;
      loaded();
    } catch {
      if (version === revision) failed();
    }
  }

  // Repairing a selected font keeps its ID. The preferences effect won't
  // remount it, so retry a missing face and ignore any older read.
  function repaired(font: LocalFont) {
    if (!face && (font.id === id || font.legacyId === id)) void load();
  }
  imports.add(repaired);
  void load();
  return () => {
    imports.delete(repaired);
    revision++;
    if (face) document.fonts.delete(face);
  };
}
