<script lang="ts">
  import { tick } from 'svelte';
  import { store } from '../lib/store.svelte';
  import type { Part } from '../lib/types';
  import Composer from './Composer.svelte';
  import Icon from './Icon.svelte';
  import Markdown from './Markdown.svelte';
  import PermissionCard from './PermissionCard.svelte';
  import ToolCard from './ToolCard.svelte';

  let scroller: HTMLDivElement | undefined = $state();
  let stick = true;

  const a = $derived(store.active);

  // tool_call.id -> tool_result, diambil dari pesan role "tool"
  const results = $derived.by(() => {
    const m: Record<string, Extract<Part, { type: 'tool_result' }>> = {};
    for (const msg of store.messages)
      if (msg.role === 'tool') for (const p of msg.parts) if (p.type === 'tool_result') m[p.id] = p;
    return m;
  });

  function onScroll() {
    if (!scroller) return;
    stick = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 80;
  }

  // Ikuti jawaban yang sedang mengalir, kecuali user scroll ke atas.
  $effect(() => {
    store.messages.length; store.draft; store.pending;
    if (stick) tick().then(() => scroller && (scroller.scrollTop = scroller.scrollHeight));
  });
  $effect(() => { store.activeId; stick = true; });
</script>

{#if a}
  <section class="chat">
    <header class="top">
      <span class="ttl trunc">{a.title}</span>
      <span class="path trunc" title={a.folder}>{a.folder}</span>
    </header>

    <div class="msgs" bind:this={scroller} onscroll={onScroll}>
      <div class="col">
        {#each store.messages as m (m.id)}
          {#if m.role === 'user' && m.parts[0]?.type === 'summary'}
            <details class="compacted">
              <summary><Icon name="compact" size={13} /> Conversation compacted <span class="muted">— earlier messages are summarized</span></summary>
              <div class="sumbody"><Markdown text={m.parts[0].text} /></div>
            </details>
          {:else if m.role === 'user'}
            <div class="msg user"><div class="ubox">{m.text}</div></div>
          {:else if m.role === 'assistant'}
            <div class="msg assistant">
              {#each m.parts as p}
                {#if p.type === 'text'}
                  <Markdown text={p.text} />
                {:else if p.type === 'tool_call'}
                  <ToolCard call={p} result={results[p.id]} pending={store.busy} awaiting={store.pending?.toolCallId === p.id} />
                {/if}
              {/each}
            </div>
          {/if}
        {/each}

        {#if store.busy}
          <div class="msg assistant">
            {#if store.draft}<Markdown text={store.draft} streaming />{/if}
            {#if !store.pending && !store.draft}
              <div class="working"><span class="spin"></span> {store.statusText || 'Working…'}</div>
            {/if}
          </div>
        {/if}
        <PermissionCard />

        {#if !store.messages.length && !store.busy}
          <div class="hint">Ask something about this project.</div>
        {/if}
      </div>
    </div>

    <Composer />
  </section>
{:else}
  <section class="chat empty">
    <div class="welcome">
      <div class="logo">z</div>
      <h1>zcode</h1>
      <p class="muted">A light harness for any OpenAI-compatible or Anthropic API.</p>
      <ol>
        <li><button class="link" onclick={() => (store.showProviders = true)}>Add a provider</button> — URL + API key, models load automatically</li>
        <li><button class="link" onclick={() => store.newSession()}>Start a session</button> — pick a project folder</li>
      </ol>
    </div>
  </section>
{/if}
