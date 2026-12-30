<script lang="ts">
  import SourceBrowserModal from '../components/SourceBrowserModal.svelte';
  import type { BrowserProps } from '../sourcesApi';

  let { onDownload, onClose }: BrowserProps = $props();
  let browser: SourceBrowserModal;
  export function back() { browser?.back(); }
</script>

<SourceBrowserModal mobile bind:this={browser} {onDownload} {onClose} />
