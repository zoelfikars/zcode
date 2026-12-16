<script lang="ts">
  import { tick } from 'svelte';
  import { splitQuotes } from '../lib/quote';
  import { store } from '../lib/store.svelte';
  import type { Message, Part } from '../lib/types';
  import Composer from './Composer.svelte';
  import Icon from './Icon.svelte';
  import Markdown from './Markdown.svelte';
  import PermissionCard from './PermissionCard.svelte';
  import Thinking from './Thinking.svelte';
  import ToolCard from './ToolCard.svelte';

  let scroller: HTMLDivElement | undefined = $state();
  let stick = true;

  const a = $derived(store.active);
  const base = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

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
    picked = null;
  }

  // Ikuti jawaban yang sedang mengalir, kecuali user scroll ke atas.
  $effect(() => {
    store.messages.length; store.draft; store.liveThinking; store.pending;
    if (stick) tick().then(() => scroller && (scroller.scrollTop = scroller.scrollHeight));
  });
  $effect(() => { store.activeId; stick = true; });

  // ---- kutip teks yang diseleksi ----
  let picked = $state<{ text: string; x: number; y: number } | null>(null);

  function onSelect() {
    const sel = window.getSelection();
    const text = sel?.toString().trim();
    if (!sel || !text || !sel.rangeCount || !scroller?.contains(sel.anchorNode) || !scroller.contains(sel.focusNode)) {
      picked = null;
      return;
    }
    const r = sel.getRangeAt(0).getBoundingClientRect();
    picked = { text, x: r.left + r.width / 2, y: Math.max(r.top - 6, 60) };
  }

  function quotePicked() {
    if (!picked) return;
    store.quote(picked.text);
    window.getSelection()?.removeAllRanges();
    picked = null;
  }

  // Regenerate = kirim ulang pesan user terakhir; jalurnya sama dengan edit, termasuk tanya soal file.
  const lastPrompt = $derived(store.messages.filter((m) => m.role === 'user' && m.parts[0]?.type !== 'summary').at(-1));

  // ---- edit pesan sendiri ----
  let editing = $state<{ id: string; text: string } | null>(null);
  $effect(() => { store.activeId; editing = null; });

  async function saveEdit(m: Message) {
    if (!editing) return;
    if (await store.editMessage(m, editing.text)) editing = null;
  }

  function onEditKey(e: KeyboardEvent, m: Message) {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); void saveEdit(m); }
    else if (e.key === 'Escape') editing = null;
  }

  const answerText = (parts: Part[]) => parts.flatMap((p) => (p.type === 'text' ? [p.text] : [])).join('\n\n');
</script>

<svelte:document onmouseup={() => setTimeout(onSelect)} onkeyup={(e) => e.shiftKey && onSelect()} />

{#if a}
  <section class="chat">

    <div class="msgs" bind:this={scroller} onscroll={onScroll}>
      <div class="col">
        {#each store.messages as m (m.id)}
          {#if m.role === 'user' && m.parts[0]?.type === 'summary'}
            <details class="compacted">
              <summary><Icon name="compact" size={13} /> Conversation compacted <span class="muted">— earlier messages are summarized</span></summary>
              <div class="sumbody"><Markdown text={m.parts[0].text} /></div>
            </details>
          {:else if m.role === 'user' && editing?.id === m.id}
            <div class="msg user">
              <div class="ubox editbox">
                <!-- svelte-ignore a11y_autofocus -->
                <textarea autofocus bind:value={editing.text} onkeydown={(e) => onEditKey(e, m)} aria-label="Edit message"></textarea>
                <div class="erow">
                  <button onclick={() => (editing = null)}>Cancel</button>
                  <button class="primary" disabled={!editing.text.trim() || store.busy} onclick={() => saveEdit(m)}>Send</button>
                </div>
              </div>
            </div>
          {:else if m.role === 'user'}
            <div class="msg user">
              <div class="ubox">
                {#each splitQuotes(m.text) as s}{#if s.quote}<blockquote class="uquote">{s.text}</blockquote>{:else}<div>{s.text}</div>{/if}{/each}
                {#each m.parts as p}{#if p.type === 'file'}<span class="ftag" title={p.path}><Icon name="file" size={12} /> {base(p.path)}</span>{/if}{/each}
              </div>
              <div class="mact">
                <button title="Edit and resend; later messages are removed" disabled={store.busy}
                  onclick={() => (editing = { id: m.id, text: m.text })}><Icon name="pencil" size={13} /> Edit</button>
                <button title="Quote this message" onclick={() => store.quote(m.text)}><Icon name="quote" size={13} /> Quote</button>
              </div>
            </div>
          {:else if m.role === 'assistant'}
            <div class="msg assistant">
              {#each m.parts as p}
                {#if p.type === 'thinking'}
                  <Thinking text={p.text} />
                {:else if p.type === 'text'}
                  <Markdown text={p.text} />
                {:else if p.type === 'tool_call'}
                  <ToolCard call={p} result={results[p.id]} pending={store.busy} awaiting={store.pending?.toolCallId === p.id} />
                {/if}
              {/each}
              {#if answerText(m.parts)}
                <div class="mact">
                  <button title="Quote this answer" onclick={() => store.quote(answerText(m.parts))}><Icon name="quote" size={13} /> Quote</button>
                </div>
              {/if}
            </div>
          {/if}
        {/each}

        {#if !store.busy && lastPrompt && !editing}
          <div class="regen">
            <button title="Drop the answer to your last message and ask again"
              onclick={() => lastPrompt && store.editMessage(lastPrompt, lastPrompt.text)}><Icon name="refresh" size={13} /> Regenerate</button>
          </div>
        {/if}

        {#if store.busy}
          <div class="msg assistant">
            {#if store.liveThinking}<Thinking text={store.liveThinking} live={!store.draft && !store.pending} />{/if}
            {#if store.draft}<Markdown text={store.draft} streaming />{/if}
            {#if !store.pending && !store.draft && !store.liveThinking}
              <div class="working"><span class="spin"></span> {store.statusText || 'Working…'}</div>
            {/if}
          </div>
        {/if}
        <PermissionCard />

        {#if !store.messages.length && !store.busy}
          <div class="hint">{a.kind === 'chat' ? 'Start a conversation.' : a.folder ? 'Ask something about this project.' : 'Ask anything. You will choose a project folder when you send.'}</div>
        {/if}
      </div>
    </div>

    {#if picked}
      <button class="qfloat" style:left="{picked.x}px" style:top="{picked.y}px"
        onmousedown={(e) => e.preventDefault()} onclick={quotePicked}><Icon name="quote" size={13} /> Quote</button>
    {/if}

    <Composer />
  </section>
{:else}
  <section class="chat empty">
    <div class="welcome">
      <div class="logo">z</div>
      <h1>zcode</h1>
      <p class="muted">A light harness for any OpenAI-compatible or Anthropic API.</p>
      <ol>
        <li><button class="link" onclick={() => (store.showSettings = true)}>Add a provider</button> — URL + API key, models load automatically</li>
        <li><button class="link" onclick={() => store.newSession('chat')}>Start a chat</button> — plain conversation</li>
        <li><button class="link" onclick={() => store.newSession('project')}>Start a project session</button> — pick a folder when you send</li>
      </ol>
    </div>
  </section>
{/if}
