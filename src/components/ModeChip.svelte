<script lang="ts">
  import { store } from '../lib/store.svelte';
  import type { PermissionMode } from '../lib/types';
  import Icon from './Icon.svelte';

  let open = $state(false);
  const MODES: { id: PermissionMode; label: string; desc: string }[] = [
    { id: 'ask', label: 'Ask permissions', desc: 'Asks before editing files or running commands' },
    { id: 'accept_edits', label: 'Auto-accept edits', desc: 'Edits and writes run freely; commands still ask' },
    { id: 'bypass', label: 'Allow all', desc: 'Never asks. Commands are not sandboxed' },
  ];
  const cur = $derived(MODES.find((m) => m.id === store.active?.permission) ?? MODES[0]);
</script>

<div class="anchor">
  <button class="chip" class:danger-chip={cur.id === 'bypass'} onclick={() => (open = !open)} title={cur.desc}>
    <Icon name="shield" size={14} /> {cur.label}
  </button>
  {#if open}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="shield" onclick={() => (open = false)}></div>
    <div class="pop up">
      {#each MODES as m}
        <button class="opt two" class:sel={m.id === cur.id} onclick={() => { open = false; store.setPermission(m.id); }}>
          <span>{m.label}</span><small>{m.desc}</small>
        </button>
      {/each}
    </div>
  {/if}
</div>
