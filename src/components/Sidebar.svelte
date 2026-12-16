<script lang="ts">
  import { store } from '../lib/store.svelte';
  import type { Session } from '../lib/types';
  import Icon from './Icon.svelte';

  let editing = $state<string | null>(null);
  let draft = $state('');
  let confirmDel = $state<string | null>(null);
  let collapsed = $state<Record<string, boolean>>({});

  const base = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

  const matches = (s: Session, q: string) => !q || s.title.toLowerCase().includes(q) || s.folder.toLowerCase().includes(q);

  // Project dikelompokkan per folder (sesi tanpa folder di grup sendiri); grup dengan aktivitas terbaru di atas.
  const groups = $derived.by(() => {
    const q = store.search.trim().toLowerCase();
    const map = new Map<string, Session[]>();
    for (const s of store.sessions) {
      if (s.kind !== 'project' || !matches(s, q)) continue;
      (map.get(s.folder) ?? map.set(s.folder, []).get(s.folder)!).push(s);
    }
    return [...map.entries()]
      .map(([folder, items]) => ({ folder, items, latest: Math.max(...items.map((i) => i.updatedAt)) }))
      .sort((a, b) => b.latest - a.latest);
  });

  const chats = $derived.by(() => {
    const q = store.search.trim().toLowerCase();
    return store.sessions.filter((s) => s.kind === 'chat' && matches(s, q));
  });

  function startEdit(id: string, title: string) { editing = id; draft = title; }
  async function commit() {
    if (editing && draft.trim()) await store.rename(editing, draft);
    editing = null;
  }
</script>

{#snippet row(s: Session)}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="sitem" class:active={s.id === store.activeId} onclick={() => store.select(s.id)} ondblclick={() => startEdit(s.id, s.title)}>
    {#if editing === s.id}
      <!-- svelte-ignore a11y_autofocus -->
      <input autofocus bind:value={draft} onblur={commit}
        onkeydown={(e) => { if (e.key === 'Enter') commit(); if (e.key === 'Escape') editing = null; }}
        onclick={(e) => e.stopPropagation()} />
    {:else}
      <span class="trunc stitle">{s.title}</span>
      {#if s.id in store.perm}<span class="dot ask" title="Waiting for you"></span>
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
{/snippet}

{#if store.sidebarOpen}
  <aside class="side">
    <div class="nav">
      <div class="navtop" data-tauri-drag-region>
        <label class="nav-item search"><Icon name="search" /><input placeholder="Search" bind:value={store.search} /></label>
        <button class="icon-btn" title="Hide sidebar" onclick={() => store.toggleSidebar()}><Icon name="panel" size={15} /></button>
      </div>
    </div>

    <div class="slist">
      <div class="sechead">
        <span>Projects</span>
        <button class="icon-btn" title="New project session" onclick={() => store.newSession('project')}><Icon name="plus" size={14} /></button>
      </div>
      {#each groups as g (g.folder)}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <span class="ghead gtitle trunc" onclick={() => (collapsed[g.folder] = !collapsed[g.folder])} title={g.folder || 'No folder selected yet'}>
          <Icon name="folder" size={13} />
          <span class="trunc">{g.folder ? base(g.folder) : 'No folder yet'}</span>
          {#if g.folder.startsWith('ssh://')}<span class="sshtag">SSH</span>{/if}
          <span class="chev" class:closed={collapsed[g.folder]}><Icon name="down" size={12} /></span>
          {#if g.folder}<button class="icon-btn" title="New session in this folder" onclick={(e) => { e.stopPropagation(); store.newSessionIn(g.folder); }}><Icon name="plus" size={13} /></button>{/if}
        </span>
        {#if !collapsed[g.folder]}
          {#each g.items as s (s.id)}{@render row(s)}{/each}
        {/if}
      {:else}
        <p class="muted pad">{store.search ? 'No matches.' : 'No project sessions.'}</p>
      {/each}

      <div class="sechead">
        <span>Chats</span>
        <button class="icon-btn" title="New chat" onclick={() => store.newSession('chat')}><Icon name="plus" size={14} /></button>
      </div>
      {#each chats as s (s.id)}{@render row(s)}{:else}
        <p class="muted pad">{store.search ? 'No matches.' : 'No chats.'}</p>
      {/each}
    </div>

    <button class="nav-item foot" onclick={() => (store.showSettings = true)}><Icon name="sliders" /> Settings</button>
  </aside>
{/if}
