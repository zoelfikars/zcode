<script lang="ts">
  let { text }: { text: string } = $props();
  const MAX = 3000;
  const lines = $derived(text.replace(/\n$/, '').split('\n'));
  const kind = (l: string) =>
    l.startsWith('@@') ? 'hunk' : /^(diff |index |\+\+\+ |--- |commit )/.test(l) ? 'meta' : l[0] === '+' ? 'add' : l[0] === '-' ? 'del' : '';
</script>

<div class="preview dtext">
  {#each lines.slice(0, MAX) as l, i (i)}<div class={kind(l)}>{l || ' '}</div>{/each}
  {#if lines.length > MAX}<div class="meta">… {(lines.length - MAX).toLocaleString()} more lines</div>{/if}
</div>
