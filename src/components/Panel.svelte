<script lang="ts">
  import { store, type Pane } from '../lib/store.svelte';
  import ApiPane from './ApiPane.svelte';
  import BrowserPane from './BrowserPane.svelte';
  import ChangesPane from './ChangesPane.svelte';
  import FilesPane from './FilesPane.svelte';
  import GraphPane from './GraphPane.svelte';
  import Icon from './Icon.svelte';
  import TerminalPane from './TerminalPane.svelte';

  const TABS: { id: Pane; label: string }[] = [
    { id: 'files', label: 'Editor' },
    { id: 'changes', label: 'Changes' },
    { id: 'terminal', label: 'Terminal' },
    { id: 'browser', label: 'Browser' },
    { id: 'graph', label: 'Git Graph' },
    { id: 'api', label: 'API Tester' },
  ];
  const KEY = 'zcode.panelWidth';
  let width = $state(Number(localStorage.getItem(KEY)) || 440);
  let dragging = $state(false);
  // Browser tetap ter-mount setelah pernah dibuka supaya halamannya tidak dimuat ulang.
  let browserSeen = $state(false);
  $effect(() => { if (store.panel === 'browser') browserSeen = true; });

  const project = $derived(store.active?.kind === 'project' && store.active.folder ? store.active : null);

  function start(e: PointerEvent) {
    e.preventDefault();
    dragging = true;
  }
  function resize(e: PointerEvent) {
    if (!dragging) return;
    width = Math.round(Math.min(Math.max(window.innerWidth - e.clientX, 280), window.innerWidth * 0.65));
  }
  function end() {
    if (!dragging) return;
    dragging = false;
    localStorage.setItem(KEY, String(width));
  }
</script>

<svelte:window onpointermove={resize} onpointerup={end} onpointercancel={end} />

<aside class="panel" class:hidden={!store.panel} class:dragging style:width="{width}px">
  <div class="grip" role="button" aria-label="Resize panel" tabindex="0" onpointerdown={start} onkeydown={(e) => { if ((e.key === 'Enter' || e.key === ' ') && !e.defaultPrevented) { e.preventDefault(); start(e as unknown as PointerEvent); } }}></div>
  <div class="ptabs">
    {#each TABS as t}
      <button class:on={store.panel === t.id} onclick={() => (store.panel = t.id)}>{t.label}</button>
    {/each}
    <span class="sp"></span>
    <button class="icon-btn" title="Close panel" onclick={() => (store.panel = null)}><Icon name="x" size={14} /></button>
  </div>

  {#if store.panel && store.panel !== 'browser'}
    {#if project}
      {#key project.id + project.folder}
        {#if store.panel === 'files'}<FilesPane folder={project.folder} />
        {:else if store.panel === 'changes'}<ChangesPane folder={project.folder} />
        {:else if store.panel === 'graph'}<GraphPane folder={project.folder} />
        {:else if store.panel === 'api'}<ApiPane folder={project.folder} />
        {:else}<TerminalPane sessionId={project.id} folder={project.folder} />{/if}
      {/key}
    {:else}
      <div class="pempty">
        <p class="muted">{store.active?.kind === 'project' ? 'Choose a project folder to use this panel.' : 'Open a project session to use this panel.'}</p>
        {#if store.active?.kind === 'project'}<button class="primary" onclick={() => store.chooseFolder()}>Choose folder…</button>{/if}
      </div>
    {/if}
  {/if}
  {#if browserSeen}<BrowserPane hidden={store.panel !== 'browser'} />{/if}
</aside>
