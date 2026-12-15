<script lang="ts">
  import { store } from '../lib/store.svelte';

  let open = $state(false);
  let q = $state('');

  const label = $derived.by(() => {
    const a = store.active;
    if (!a?.providerId || !a.model) return 'Select model';
    const p = store.providers.find((p) => p.id === a.providerId);
    return `${p?.name ?? '?'} / ${a.model}`;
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

<div class="picker">
  <button class="pick-btn" onclick={() => (open = !open)} title={label}>
    <span class="trunc">{label}</span> <span class="caret">▾</span>
  </button>
  {#if open}
    <div class="pop pick-pop">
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
