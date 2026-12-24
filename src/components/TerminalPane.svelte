<script lang="ts">
  import { onMount } from 'svelte';
  import { store } from '../lib/store.svelte';
  import { terminalGroup, type TermState } from '../lib/terminals.svelte';
  import Icon from './Icon.svelte';

  let { sessionId, folder }: { sessionId: string; folder: string } = $props();

  // Panel di-key ulang per sesi/folder, jadi nilai awal props sudah cukup.
  // svelte-ignore state_referenced_locally
  const group = terminalGroup(sessionId, folder);

  onMount(() => { if (!group.list.length) group.add(); });

  /** Pasang terminal aktif ke area ini; dilepas (bukan dimatikan) saat ganti tab. */
  function attach(node: HTMLElement, term: TermState) {
    term.mount(node);
    const watch = new ResizeObserver(() => term.refit());
    watch.observe(node);
    return { destroy() { watch.disconnect(); term.unmount(); } };
  }
</script>

<div class="itabs">
  {#each group.list as t (t.id)}
    <div class="itab" class:on={t.id === group.activeId} class:dead={!t.alive}>
      <button class="ilabel" onclick={() => (group.activeId = t.id)}>Terminal {t.num}</button>
      <button class="iclose" title="Close terminal" onclick={() => group.close(t.id)}><Icon name="x" size={11} /></button>
    </div>
  {/each}
  <button class="icon-btn" title="New terminal" onclick={() => group.add()}><Icon name="plus" size={14} /></button>
  <span class="sp"></span>
  <button class="small" class:term-muted={store.terminalMuted}
    title={store.terminalMuted ? 'AI cannot read terminal output (click to unmute)' : 'Block AI from reading terminal output'}
    onclick={() => (store.terminalMuted = !store.terminalMuted)}>
    <Icon name="lock" size={12} /> {store.terminalMuted ? 'AI Muted' : 'Mute AI'}
  </button>
</div>

{#if group.active}
  {#key group.active.id}
    <div class="term" use:attach={group.active}></div>
  {/key}
{:else}
  <div class="pempty"><p class="muted">No terminal open.</p><button onclick={() => group.add()}>New terminal</button></div>
{/if}
