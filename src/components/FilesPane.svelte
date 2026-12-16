<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errText } from '../lib/api';
  import { searchFiles } from '../lib/search';
  import { store } from '../lib/store.svelte';
  import type { DirEntry } from '../lib/types';
  import Icon from './Icon.svelte';

  let { folder }: { folder: string } = $props();

  let children = $state.raw<Record<string, DirEntry[]>>({});
  let expanded = $state<Record<string, boolean>>({});
  let open = $state<{ path: string; text: string; error: boolean } | null>(null);
  let error = $state('');

  // ---- pencarian ----
  const PAGE = 100;
  let query = $state('');
  let shown = $state(PAGE);
  let sel = $state(0);
  const all = $derived(store.files[folder] ?? []);
  const lowered = $derived(all.map((f) => f.toLowerCase()));
  const hits = $derived(query.trim() ? searchFiles(all, lowered, query.trim()) : []);
  $effect(() => { hits; shown = PAGE; sel = 0; });

  async function preview(path: string) {
    try {
      open = { path, text: await api.previewFile(folder, path), error: false };
    } catch (err) {
      open = { path, text: errText(err), error: true };
    }
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Escape') query = '';
    else if (e.key === 'ArrowDown' && hits.length) { e.preventDefault(); sel = Math.min(sel + 1, hits.length - 1); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); sel = Math.max(sel - 1, 0); }
    else if (e.key === 'Enter' && hits[sel]) preview(hits[sel]);
    else return;
    if (sel >= shown - 5) shown += PAGE;
    requestAnimationFrame(() => document.querySelector('.fhit.sel')?.scrollIntoView({ block: 'nearest' }));
  }

  function onScroll(e: Event) {
    const el = e.currentTarget as HTMLElement;
    if (el.scrollTop + el.clientHeight > el.scrollHeight - 80 && shown < hits.length) shown += PAGE;
  }

  async function load(path: string) {
    try {
      children = { ...children, [path]: await api.listDir(folder, path) };
    } catch (e) {
      error = errText(e);
    }
  }

  async function click(e: DirEntry) {
    if (e.dir) {
      expanded[e.path] = !expanded[e.path];
      if (expanded[e.path] && !children[e.path]) await load(e.path);
      return;
    }
    await preview(e.path);
  }

  function refresh() {
    error = '';
    load('');
    store.loadFiles(folder, true);
    for (const p of Object.keys(expanded)) if (expanded[p]) load(p);
  }

  onMount(() => {
    load('');
    store.loadFiles(folder, true); // daftar lengkap untuk pencarian
  });

  // Daftar datar dari pohon yang sedang terbuka.
  const rows = $derived.by(() => {
    const out: { e: DirEntry; depth: number }[] = [];
    const walk = (path: string, depth: number) => {
      for (const e of children[path] ?? []) {
        out.push({ e, depth });
        if (e.dir && expanded[e.path]) walk(e.path, depth + 1);
      }
    };
    walk('', 0);
    return out;
  });
</script>

{#if open}
  <div class="phead">
    <button class="icon-btn" title="Back to files" onclick={() => (open = null)}><Icon name="back" size={14} /></button>
    <span class="trunc ppath" title={open.path}>{open.path}</span>
    {#if !open.error}<button class="small" onclick={() => open && store.tagFile(open.path)}>Add to chat</button>{/if}
  </div>
  {#if open.error}
    <p class="muted pad">{open.text}</p>
  {:else}
    <pre class="preview">{open.text}</pre>
  {/if}
{:else}
  <div class="phead">
    <span class="trunc ppath" title={folder}>{folder}</span>
    <button class="icon-btn" title="Refresh" onclick={refresh}><Icon name="refresh" size={14} /></button>
  </div>
  <div class="fsearch">
    <Icon name="search" size={13} />
    <input bind:value={query} onkeydown={onKey} placeholder="Search files" spellcheck="false" aria-label="Search files" />
    {#if query}<span class="muted">{hits.length.toLocaleString()}</span>
      <button class="icon-btn" title="Clear search" onclick={() => (query = '')}><Icon name="x" size={12} /></button>{/if}
  </div>
  {#if error}<p class="muted pad">{error}</p>{/if}
  {#if query.trim()}
  <div class="tree" onscroll={onScroll}>
    {#each hits.slice(0, shown) as f, i (f)}
      <button class="tnode fhit" class:sel={i === sel} onclick={() => { sel = i; preview(f); }} title={f}>
        <Icon name="file" size={13} />
        <span class="fname">{f.slice(f.lastIndexOf('/') + 1)}</span>
        <span class="fdir trunc">{f.includes('/') ? f.slice(0, f.lastIndexOf('/')) : ''}</span>
      </button>
    {:else}
      <p class="muted pad">No files match.</p>
    {/each}
  </div>
  {:else}
  <div class="tree">
    {#each rows as { e, depth } (e.path)}
      <button class="tnode" style:padding-left="{8 + depth * 14}px" onclick={() => click(e)} title={e.path}>
        <span class="twist" class:open={expanded[e.path]}>{#if e.dir}<Icon name="right" size={12} />{/if}</span>
        <Icon name={e.dir ? 'folder' : 'file'} size={13} />
        <span class="trunc">{e.name}</span>
      </button>
    {/each}
  </div>
  {/if}
{/if}
