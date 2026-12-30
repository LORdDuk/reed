<script lang="ts">
  import { onMount } from 'svelte';
  import { fontFamily, fontList, importFont, matchesReaderFont, removeFont, type LocalFont } from '../reader/androidFonts';

  let { family, disabled, choose, onRemoved }: {
    onRemoved?: (font: LocalFont) => void;
    family: string; disabled: boolean; choose: (family: string) => void;
  } = $props();

  let fonts = $state<LocalFont[]>([]);
  let busy = $state(false);
  let error = $state('');
  let confirming = $state('');
  let mounted = false;

  async function run(action?: () => Promise<void>) {
    if (busy) return;
    busy = true;
    confirming = error = '';
    try {
      if (action) await action();
      if (!mounted) return;
      const listing = await fontList();
      if (!mounted) return;
      fonts = listing;
      const current = fonts.find(font => font.legacyId && family === fontFamily(font.legacyId));
      if (!action && mounted && current) choose(fontFamily(current.id));
    } catch (err) {
      if (mounted) error = String(err);
    } finally {
      busy = false;
    }
  }

  function confirmDelete(font: LocalFont) {
    if (confirming !== font.id) {
      confirming = font.id;
      return;
    }
    // The reader owns the preferences even if Back closes the settings sheet
    // during deletion. Never restore a snapshot of the old font selection.
    const notify = onRemoved;
    void run(async () => {
      await removeFont(font.id);
      if (notify) notify(font);
      else if (mounted && matchesReaderFont(family, font)) choose('');
    });
  }

  onMount(() => {
    mounted = true;
    void run();
    return () => { mounted = false; };
  });
</script>

<div class="local-fonts">
  <div>
    <span>TTF / OTF · 单款 32 MiB，最多 16 款，共 128 MiB</span>
    <button type="button" disabled={disabled || busy} onclick={() => run(async () => {
      const picked = await importFont();
      if (mounted && picked) choose(fontFamily(picked.id));
    })}>{busy ? '处理中…' : '导入本地字体'}</button>
  </div>
  {#each fonts as font (font.id)}
    {@const alias = fontFamily(font.id)}
    {@const selected = matchesReaderFont(family, font)}
    <div>
      <button type="button" disabled={busy || disabled} aria-pressed={selected}
        onclick={() => { confirming = ''; choose(alias); }}>{font.name}</button>
      <button type="button" disabled={busy || disabled} aria-label={`删除 ${font.name}`}
        onclick={() => confirmDelete(font)}>{confirming === font.id ? '确认删除' : '删除'}</button>
    </div>
  {/each}
  {#if error}<p role="alert">{error}</p>{/if}
</div>

<style>
  .local-fonts { margin: 8px 0 14px; font-size: 13px; }
  .local-fonts div { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  button { background: transparent; border: 0; color: inherit; min-height: 42px; padding: 6px; }
  button:first-child { flex: 1; text-align: left; overflow-wrap: anywhere; }
  button[aria-pressed="true"], span + button { color: var(--text-accent); font-weight: 600; }
  button[aria-pressed="true"]::before { content: '✓ '; }
  p { overflow-wrap: anywhere; }
</style>
