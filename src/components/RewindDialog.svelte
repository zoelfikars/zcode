<script lang="ts">
  import { store } from '../lib/store.svelte';

  const ask = $derived(store.rewindAsk);
  const changed = $derived(ask?.preview.files.some((f) => f.changedSince) ?? false);

  function choose(restore: boolean) {
    if (ask) void store.resend(ask.sessionId, ask.message, ask.text, restore);
  }
  const cancel = () => (store.rewindAsk = null);
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && cancel()} />

{#if ask}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="overlay" onclick={cancel}>
    <div class="dialog rewind" role="alertdialog" aria-labelledby="rw-t" tabindex="-1" onclick={(e) => e.stopPropagation()}>
      <h2 id="rw-t">Restore files too?</h2>
      <p class="muted">Messages after this one will be removed. The model changed these files since then:</p>
      <ul>
        {#each ask.preview.files as f}
          <li>
            <code>{f.path}</code>
            <span class="muted">{f.action === 'delete' ? 'will be deleted' : 'will be restored'}</span>
            {#if f.changedSince}<span class="warn">edited since</span>{/if}
          </li>
        {/each}
      </ul>
      {#if changed}<p class="warn">Files marked “edited since” were changed outside those tool calls; restoring overwrites that.</p>{/if}
      {#if ask.preview.commands}
        <p class="muted">Effects of {ask.preview.commands} bash command or MCP tool call{ask.preview.commands === 1 ? '' : 's'} cannot be undone.</p>
      {/if}
      <div class="arow">
        <button onclick={cancel}>Cancel</button>
        <button onclick={() => choose(false)}>Chat only</button>
        <button class="primary" onclick={() => choose(true)}>Chat + restore files</button>
      </div>
    </div>
  </div>
{/if}
