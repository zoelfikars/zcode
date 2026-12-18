<script lang="ts">
  import { describe, type Call, type Entry, type Result } from '../lib/blocks';
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  import Thinking from './Thinking.svelte';
  import ToolCard from './ToolCard.svelte';

  let { entries, results }: { entries: Entry[]; results: Record<string, Result> } = $props();

  let open = $state(false);
  const calls = $derived(entries.flatMap((e): Call[] => (e.type === 'call' ? [e.call] : [])));
  const info = $derived(describe(calls, results));
  const waiting = $derived(calls.some((c) => store.pending?.toolCallId === c.id));
  const running = $derived(store.busy && calls.some((c) => !results[c.id]));
</script>

{#snippet card(call: Call, grouped: boolean)}
  <ToolCard {call} result={results[call.id]} pending={store.busy} awaiting={store.pending?.toolCallId === call.id} live={store.live[call.id]} {grouped} />
{/snippet}

{#if calls.length === 1 && entries.length === 1}
  {@render card(calls[0], false)}
{:else}
  <button class="ghdr" aria-expanded={open || waiting} onclick={() => (open = !open)}>
    {#if running && !waiting}<span class="spin"></span>{/if}
    <span class="trunc">{info.text}</span>
    {#if info.failed}<span class="gfail">{info.failed} failed</span>{/if}
    {#if info.added}<span class="gadd">+{info.added}</span>{/if}
    {#if info.removed}<span class="gdel">-{info.removed}</span>{/if}
    <span class="gchev" class:open={open || waiting}><Icon name="right" size={12} /></span>
  </button>
  {#if open || waiting}
    <div class="tgroup">
      {#each entries as e}
        {#if e.type === 'call'}{@render card(e.call, true)}{:else}<Thinking text={e.text} />{/if}
      {/each}
    </div>
  {/if}
{/if}
