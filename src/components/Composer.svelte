<script lang="ts">
  import { tick } from 'svelte';
  import { store } from '../lib/store.svelte';
  import ContextBar from './ContextBar.svelte';
  import Icon from './Icon.svelte';
  import ModeChip from './ModeChip.svelte';
  import ModelPicker from './ModelPicker.svelte';

  let input = $state('');
  let ta: HTMLTextAreaElement | undefined = $state();

  const a = $derived(store.active);
  const ready = $derived(!!(a?.providerId && a?.model));
  const blocked = $derived(!!store.pending);
  const base = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

  $effect(() => { store.activeId; ta?.focus(); });

  function grow() {
    if (!ta) return;
    ta.style.height = 'auto';
    ta.style.height = Math.min(ta.scrollHeight, 220) + 'px';
  }

  function submit() {
    const t = input;
    if (!t.trim() || store.busy || !ready) return;
    input = '';
    tick().then(grow);
    store.send(t);
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); submit(); }
  }
</script>

{#if a}
  <footer class="composer">
    <div class="col">
      <div class="cbox">
        <textarea bind:this={ta} bind:value={input} oninput={grow} onkeydown={onKey} rows="1"
          placeholder={!ready ? 'Select a model to start' : blocked ? 'Waiting for your permission…' : 'Ask anything about this project…  (/compact to free up context)'}></textarea>
        <div class="ctools">
          <span class="chip static" title={a.folder}><Icon name="folder" size={14} /> {base(a.folder)}</span>
          {#if store.branch}<span class="chip static" title="Current git branch"><Icon name="branch" size={14} /> {store.branch}</span>{/if}
          <ModeChip />
          <button class="chip" class:on={a.tools} onclick={() => store.setTools(!a.tools)}
            title={a.tools ? 'Tools on: the model can read, search, edit files and run commands' : 'Tools off: plain chat'}>
            <Icon name="wrench" size={14} /> Tools {a.tools ? 'on' : 'off'}
          </button>
          <span class="sp"></span>
          <ContextBar />
          <ModelPicker />
          {#if store.busy}
            <button class="send stop" onclick={() => store.stop()} title="Stop"><Icon name="stop" size={14} /></button>
          {:else}
            <button class="send" onclick={submit} disabled={!input.trim() || !ready} title="Send"><Icon name="up" size={16} /></button>
          {/if}
        </div>
      </div>
    </div>
  </footer>
{/if}
