<script lang="ts">
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';

  let open = $state(false);
  let q = $state('');

  const label = $derived.by(() => {
    const a = store.active;
    return a?.providerId && a.model ? a.model : 'Select model';
  });
  const title = $derived.by(() => {
    const a = store.active;
    const p = store.providers.find((p) => p.id === a?.providerId);
    return p && a?.model ? `${p.name} / ${a.model}` : 'Select model';
  });

  const groups = $derived(
    store.providers
      .map((p) => ({ p, models: (store.models[p.id] ?? []).filter((m) => m.id.toLowerCase().includes(q.toLowerCase())) }))
      .filter((g) => g.models.length),
  );

  function pick(providerId: string, model: string) {
    open = false;
    q = '';
    store.setModel(providerId, model);
  }
</script>

<div class="anchor">
  <button class="chip model" onclick={() => (open = !open)} {title}>
    <span class="trunc">{label}</span> <Icon name="down" size={13} />
  </button>
  {#if open}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="shield" onclick={() => (open = false)}></div>
    <div class="pop up right pick-pop">
      <!-- svelte-ignore a11y_autofocus -->
      <input autofocus placeholder="Filter models…" bind:value={q} />
      <div class="pick-list">
        {#each groups as g}
          <div class="group">{g.p.name}</div>
          {#each g.models as m}
            <button class="opt" class:sel={store.active?.model === m.id && store.active?.providerId === g.p.id}
              onclick={() => pick(g.p.id, m.id)}>
              <span class="trunc">{m.id}</span><small>{Math.round(m.contextWindow / 1000)}k</small>
            </button>
          {/each}
        {:else}
          <div class="empty-note">
            No models.
            <button class="link" onclick={() => { open = false; store.showProviders = true; }}>Add a provider</button>
          </div>
        {/each}
      </div>
    </div>
  {/if}
</div>
