<script lang="ts">
  import { store } from '../lib/store.svelte';

  let editing = $state<string | null>(null);
  let draft = $state('');
  let confirmDel = $state<string | null>(null);

  const base = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

  function startEdit(id: string, title: string) { editing = id; draft = title; }
  async function commit() {
    if (editing && draft.trim()) await store.rename(editing, draft);
    editing = null;
  }
</script>

<aside class="side">
  <button class="primary new" onclick={() => store.newSession()}>+ New chat</button>

  <div class="slist">
    {#each store.sessions as s (s.id)}
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
      <div class="sitem" class:active={s.id === store.activeId} onclick={() => store.select(s.id)} ondblclick={() => startEdit(s.id, s.title)}>
        {#if editing === s.id}
          <!-- svelte-ignore a11y_autofocus -->
          <input autofocus bind:value={draft} onblur={commit}
            onkeydown={(e) => { if (e.key === 'Enter') commit(); if (e.key === 'Escape') editing = null; }}
            onclick={(e) => e.stopPropagation()} />
        {:else}
          <div class="stitle">
            <span class="trunc">{s.title}</span>
            {#if s.id in store.running}<span class="dot" title="Responding"></span>{/if}
          </div>
          <div class="smeta trunc" title={s.folder}>{base(s.folder)}</div>
          <div class="sact">
            {#if confirmDel === s.id}
              <button class="danger" onclick={(e) => { e.stopPropagation(); confirmDel = null; store.remove(s.id); }}>Delete?</button>
            {:else}
              <button title="Rename" onclick={(e) => { e.stopPropagation(); startEdit(s.id, s.title); }}>✎</button>
              <button title="Delete" onclick={(e) => { e.stopPropagation(); confirmDel = s.id; setTimeout(() => (confirmDel = null), 3000); }}>✕</button>
            {/if}
          </div>
        {/if}
      </div>
    {:else}
      <p class="muted pad">No chats yet.</p>
    {/each}
  </div>

  <button class="foot" onclick={() => (store.showProviders = true)}>⚙ Providers</button>
</aside>
