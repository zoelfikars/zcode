<script lang="ts">
  import { api, errText } from '../lib/api';
  import { store } from '../lib/store.svelte';
  import type { Change } from '../lib/types';
  import DiffText from './DiffText.svelte';
  import Icon from './Icon.svelte';

  let { folder }: { folder: string } = $props();

  let changes = $state.raw<Change[] | null>(null);
  let error = $state('');
  let open = $state<{ change: Change; text: string } | null>(null);

  async function diffOf(c: Change) {
    try {
      return await api.gitDiff(folder, c.path, c.oldPath, c.status === '?');
    } catch (e) {
      return errText(e);
    }
  }

  async function refresh() {
    try {
      changes = await api.gitStatus(folder);
      error = '';
      if (open) {
        const still = changes.find((c) => c.path === open?.change.path);
        open = still ? { change: still, text: await diffOf(still) } : null;
      }
    } catch (e) {
      error = errText(e);
      changes = [];
    }
  }

  // Muat saat dibuka, dan lagi setiap giliran model selesai (tool mungkin mengubah file).
  $effect(() => {
    if (!store.busy) void refresh();
  });
</script>

<svelte:window onfocus={refresh} />

{#if open}
  <div class="phead">
    <button class="icon-btn" title="Back to changes" onclick={() => (open = null)}><Icon name="back" size={14} /></button>
    <span class="trunc ppath" title={open.change.path}>{open.change.path}</span>
    <button class="icon-btn" title="Refresh" onclick={refresh}><Icon name="refresh" size={14} /></button>
  </div>
  <DiffText text={open.text || 'No textual changes.'} />
{:else}
  <div class="phead">
    <span class="ppath">{changes ? `${changes.length} uncommitted file${changes.length === 1 ? '' : 's'}` : 'Loading…'}</span>
    <button class="icon-btn" title="Refresh" onclick={refresh}><Icon name="refresh" size={14} /></button>
  </div>
  {#if error}<p class="muted pad">{error}</p>
  {:else if changes && !changes.length}<p class="muted pad">Working tree clean.</p>{/if}
  <div class="tree">
    {#each changes ?? [] as c (c.path)}
      <button class="tnode" title={c.oldPath ? `${c.oldPath} → ${c.path}` : c.path}
        onclick={async () => (open = { change: c, text: await diffOf(c) })}>
        <span class="st st-{c.status === '?' ? 'new' : c.status}">{c.status === '?' ? 'U' : c.status === 'U' ? '!' : c.status}</span>
        <span class="fname">{c.path.slice(c.path.lastIndexOf('/') + 1)}</span>
        <span class="fdir trunc">{c.path.includes('/') ? c.path.slice(0, c.path.lastIndexOf('/')) : ''}</span>
        {#if c.staged}<span class="staged">staged</span>{/if}
      </button>
    {/each}
  </div>
{/if}
