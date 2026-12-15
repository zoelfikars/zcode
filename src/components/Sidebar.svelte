<script lang="ts">
  import { store } from '../lib/store.svelte';
  import type { Session } from '../lib/types';
  import Icon from './Icon.svelte';

  let editing = $state<string | null>(null);
  let draft = $state('');
  let confirmDel = $state<string | null>(null);
  let collapsed = $state<Record<string, boolean>>({});

  const base = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

  // Sesi dikelompokkan per folder project; grup dengan aktivitas terbaru di atas.
  const groups = $derived.by(() => {
    const q = store.search.trim().toLowerCase();
    const map = new Map<string, Session[]>();
    for (const s of store.sessions) {
      if (q && !s.title.toLowerCase().includes(q) && !s.folder.toLowerCase().includes(q)) continue;
      const key = s.folder;
      (map.get(key) ?? map.set(key, []).get(key)!).push(s);
    }
    return [...map.entries()]
      .map(([folder, items]) => ({ folder, items, latest: Math.max(...items.map((i) => i.updatedAt)) }))
      .sort((a, b) => b.latest - a.latest);
  });

  function startEdit(id: string, title: string) { editing = id; draft = title; }
  async function commit() {
    if (editing && draft.trim()) await store.rename(editing, draft);
    editing = null;
  }
</script>

<aside class="side">
  <div class="nav">
    <button class="nav-item" onclick={() => store.newSession()}><Icon name="plus" /> New session</button>
    <label class="nav-item search"><Icon name="search" /><input placeholder="Search" bind:value={store.search} /></label>
  </div>

  <div class="slist">
    {#each groups as g (g.folder)}
      <button class="ghead" onclick={() => (collapsed[g.folder] = !collapsed[g.folder])} title={g.folder}>
        <span class="trunc">{base(g.folder)}</span>
        <span class="chev" class:closed={collapsed[g.folder]}><Icon name="down" size={12} /></span>
      </button>
      {#if !collapsed[g.folder]}
        {#each g.items as s (s.id)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
          <div class="sitem" class:active={s.id === store.activeId} onclick={() => store.select(s.id)} ondblclick={() => startEdit(s.id, s.title)}>
            {#if editing === s.id}
              <!-- svelte-ignore a11y_autofocus -->
              <input autofocus bind:value={draft} onblur={commit}
                onkeydown={(e) => { if (e.key === 'Enter') commit(); if (e.key === 'Escape') editing = null; }}
                onclick={(e) => e.stopPropagation()} />
            {:else}
              <span class="trunc stitle">{s.title}</span>
              {#if s.id in store.perm}<span class="dot ask" title="Waiting for your permission"></span>
              {:else if s.id in store.running}<span class="dot" title="Working"></span>{/if}
              <span class="sact">
                {#if confirmDel === s.id}
                  <button class="danger" onclick={(e) => { e.stopPropagation(); confirmDel = null; store.remove(s.id); }}>Delete?</button>
                {:else}
                  <button title="Rename" onclick={(e) => { e.stopPropagation(); startEdit(s.id, s.title); }}><Icon name="pencil" size={13} /></button>
                  <button title="Delete" onclick={(e) => { e.stopPropagation(); confirmDel = s.id; setTimeout(() => (confirmDel = null), 3000); }}><Icon name="trash" size={13} /></button>
                {/if}
              </span>
            {/if}
          </div>
        {/each}
      {/if}
    {:else}
      <p class="muted pad">{store.search ? 'No matches.' : 'No sessions yet.'}</p>
    {/each}
  </div>

  <button class="nav-item foot" onclick={() => (store.showProviders = true)}><Icon name="sliders" /> Providers</button>
</aside>
