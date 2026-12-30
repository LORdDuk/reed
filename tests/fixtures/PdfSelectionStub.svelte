<script lang="ts">
  // Only the renderer is replaced. The app, selection toolbar and dialog are real.
  export function getTotalPages() { return 2; }
  export function getCurrentPage() { return 1; }
  export function getMobileControls() { return undefined; }
  export function clearFind() {}
  export function captureCurrentPosition() { return null; }
  export function extractSelectionPageAnchor() {
    return { exact: '正文', sourceLine: 1, prefix: '', suffix: '' };
  }
  export function stepPage(delta: number) {
    window.dispatchEvent(new CustomEvent('pdf-page-step', { detail: delta }));
  }
</script>
<div class="pdf-scroll"><p class="textLayer">正文段落</p></div>
