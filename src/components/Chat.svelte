<script lang="ts">
  import { tick } from 'svelte';
  import { store } from '../lib/store.svelte';
  import ContextBar from './ContextBar.svelte';
  import Markdown from './Markdown.svelte';
  import ModelPicker from './ModelPicker.svelte';

  let input = $state('');
  let scroller: HTMLDivElement | undefined = $state();
  let ta: HTMLTextAreaElement | undefined = $state();
  let stick = true;

  const a = $derived(store.active);
  const ready = $derived(!!(a?.providerId && a?.model));

  function onScroll() {
    if (!scroller) return;
    stick = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 80;
  }

  // Ikuti jawaban yang sedang mengalir, kecuali user scroll ke atas.
  $effect(() => {
    store.messages.length; store.draft;
    if (stick) tick().then(() => scroller && (scroller.scrollTop = scroller.scrollHeight));
  });
  $effect(() => { store.activeId; stick = true; ta?.focus(); });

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
    stick = true;
    store.send(t);
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); submit(); }
  }
</script>

{#if a}
  <section class="chat">
    <header class="top">
      <div class="where trunc" title={a.folder}>📁 {a.folder}</div>
      <ModelPicker />
      <ContextBar />
    </header>

    <div class="msgs" bind:this={scroller} onscroll={onScroll}>
      <div class="col">
        {#each store.messages as m (m.id)}
          <div class="msg {m.role}">
            {#if m.role === 'user'}
              <div class="bubble">{m.text}</div>
            {:else}
              <Markdown text={m.text} />
            {/if}
          </div>
        {/each}
        {#if store.busy}
          <div class="msg assistant">
            {#if store.draft}<Markdown text={store.draft} streaming />{:else}<span class="typing">●●●</span>{/if}
          </div>
        {/if}
        {#if !store.messages.length && !store.busy}
          <div class="hint">Ask something about this project.{#if !ready} <br />Pick a model above first.{/if}</div>
        {/if}
      </div>
    </div>

    <footer class="composer">
      <div class="col">
        <div class="box">
          <textarea bind:this={ta} bind:value={input} oninput={grow} onkeydown={onKey} rows="1"
            placeholder={ready ? 'Message… (Enter to send, Shift+Enter for newline)' : 'Select a model to start'}></textarea>
          {#if store.busy}
            <button class="stop" onclick={() => store.stop()} title="Stop">■</button>
          {:else}
            <button class="primary send" onclick={submit} disabled={!input.trim() || !ready} title="Send">↑</button>
          {/if}
        </div>
      </div>
    </footer>
  </section>
{:else}
  <section class="chat empty">
    <div class="welcome">
      <h1>zcode</h1>
      <ol>
        <li><button class="link" onclick={() => (store.showProviders = true)}>Add a provider</button> — URL + API key, models load automatically</li>
        <li><button class="link" onclick={() => store.newSession()}>Start a chat</button> — pick a project folder</li>
      </ol>
    </div>
  </section>
{/if}
