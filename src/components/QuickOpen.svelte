<script lang="ts">
  import { editor } from '../lib/editor.svelte';
  import { searchFiles } from '../lib/search';
  import { store } from '../lib/store.svelte';

  let { folder }: { folder: string } = $props();

  const MAX = 50;
  let query = $state('');
  let sel = $state(0);
  let inputEl: HTMLInputElement | undefined = $state();
  const all = $derived(store.files[folder] ?? []);
  const lowered = $derived(all.map((f) => f.toLowerCase()));
  // kosong: file yang sedang terbuka dulu, lalu sisanya
  const hits = $derived.by(() => {
    if (query.trim()) return searchFiles(all, lowered, query.trim()).slice(0, MAX);
    const open = editor.list(folder).map((t) => t.path);
    return [...new Set([...open, ...all.slice(0, MAX)])].slice(0, MAX);
  });
  $effect(() => { query; sel = 0; });
  $effect(() => { editor.quick; inputEl?.focus(); });

  function close() {
    editor.quick = false;
    requestAnimationFrame(() => document.querySelector<HTMLElement>('.cm-content')?.focus());
  }
  async function pick(path: string) {
    await editor.open(folder, path);
    close();
  }
  function onKey(e: KeyboardEvent) {
    if (e.key === 'Escape') close();
    else if (e.key === 'Enter') hits[sel] && pick(hits[sel]);
    else if (e.key === 'ArrowDown') sel = Math.min(sel + 1, hits.length - 1);
    else if (e.key === 'ArrowUp') sel = Math.max(sel - 1, 0);
    else return;
    e.preventDefault();
    e.stopPropagation();
    requestAnimationFrame(() => document.querySelector('.qo .sel')?.scrollIntoView({ block: 'nearest' }));
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="qoback" onclick={close}>
  <div class="qo" onclick={(e) => e.stopPropagation()}>
    <!-- svelte-ignore a11y_autofocus -->
    <input bind:this={inputEl} bind:value={query} onkeydown={onKey} placeholder="Go to file…" spellcheck="false" aria-label="Go to file" />
    <div class="qolist">
      {#each hits as f, i (f)}
        <button class="tnode" class:sel={i === sel} title={f} onclick={() => pick(f)}>
          <span class="fname">{f.slice(f.lastIndexOf('/') + 1)}</span>
          <span class="fdir trunc">{f.includes('/') ? f.slice(0, f.lastIndexOf('/')) : ''}</span>
        </button>
      {:else}
        <small class="muted pad">No files match.</small>
      {/each}
    </div>
  </div>
</div>
