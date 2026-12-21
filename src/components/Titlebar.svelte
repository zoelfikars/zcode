<script lang="ts">
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { store, type Pane } from '../lib/store.svelte';
  import Icon from './Icon.svelte';

  const win = getCurrentWindow();
  const a = $derived(store.active);
  const PANES: { id: Pane; icon: string; label: string }[] = [
    { id: 'files', icon: 'files', label: 'Editor' },
    { id: 'changes', icon: 'diff', label: 'Changes' },
    { id: 'terminal', icon: 'terminal', label: 'Terminal' },
    { id: 'browser', icon: 'globe', label: 'Browser' },
    { id: 'graph', icon: 'branch', label: 'Git Graph' },
    { id: 'api', icon: 'api', label: 'API Tester' },
  ];
  // Ubah judul langsung di top bar. Id disimpan supaya ganti sesi saat mengetik tidak salah sasaran.
  let editing = $state<string | null>(null);
  let draft = $state('');

  function startEdit() {
    if (!a) return;
    draft = a.title;
    editing = a.id;
  }
  function commit() {
    const id = editing;
    editing = null;
    const s = store.sessions.find((x) => x.id === id);
    if (id && s && draft.trim() && draft.trim() !== s.title) void store.rename(id, draft);
  }
  function onKey(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.isComposing) commit();
    else if (e.key === 'Escape') editing = null;
  }

  const act = (p: Promise<unknown>) => p.catch((e) => store.fail(e));
</script>

<header class="titlebar" data-tauri-drag-region>
  {#if !store.sidebarOpen}
    <button class="icon-btn" title="Show sidebar" onclick={() => store.toggleSidebar()}><Icon name="panel" size={15} /></button>
  {/if}
  {#if a}
    {#if editing === a.id}
      <!-- svelte-ignore a11y_autofocus -->
      <input class="ttl-input" autofocus bind:value={draft} onblur={commit} onkeydown={onKey}
        onfocus={(e) => e.currentTarget.select()} aria-label="Session title" spellcheck="false" />
    {:else}
      <button class="ttl trunc" title="Rename session" onclick={startEdit}>{a.title}</button>
    {/if}
    {#if a.kind === 'project'}
      <span class="path trunc" data-tauri-drag-region title={a.folder}>{a.folder || 'No folder selected'}</span>
    {:else}
      <span class="path" data-tauri-drag-region>Chat</span>
    {/if}
  {/if}
  <span class="drag" data-tauri-drag-region></span>
  {#each PANES as p}
    <button class="icon-btn" class:on={store.panel === p.id} title={p.label} aria-pressed={store.panel === p.id}
      onclick={() => store.togglePanel(p.id)}><Icon name={p.icon} size={15} /></button>
  {/each}
  <div class="winctl">
    <button title="Minimize" onclick={() => act(win.minimize())}><Icon name="minimize" size={14} /></button>
    <button title="Maximize" onclick={() => act(win.toggleMaximize())}><Icon name="maximize" size={12} /></button>
    <button class="close" title="Close" onclick={() => act(win.close())}><Icon name="x" size={14} /></button>
  </div>
</header>
