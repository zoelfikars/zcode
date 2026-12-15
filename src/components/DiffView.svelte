<script lang="ts">
  let { removed = '', added = '', max = 60 }: { removed?: string; added?: string; max?: number } = $props();

  const split = (s: string) => (s === '' ? [] : s.replace(/\r\n/g, '\n').replace(/\n$/, '').split('\n'));
  const del = $derived(split(removed));
  const add = $derived(split(added));
</script>

<div class="diff">
  {#each del.slice(0, max) as l}<div class="d del"><span class="g">−</span><span class="t">{l || ' '}</span></div>{/each}
  {#if del.length > max}<div class="d more">… {del.length - max} more removed lines</div>{/if}
  {#each add.slice(0, max) as l}<div class="d add"><span class="g">+</span><span class="t">{l || ' '}</span></div>{/each}
  {#if add.length > max}<div class="d more">… {add.length - max} more added lines</div>{/if}
</div>
