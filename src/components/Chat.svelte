<script lang="ts">
  import { tick } from 'svelte';
  import { splitQuotes } from '../lib/quote';
  import { store } from '../lib/store.svelte';
  import type { Message, Part } from '../lib/types';
  import Composer from './Composer.svelte';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';
  import Markdown from './Markdown.svelte';
  import PermissionCard from './PermissionCard.svelte';
  import Thinking from './Thinking.svelte';
  import PlanCard from './PlanCard.svelte';
  import ToolGroup from './ToolGroup.svelte';
  import { formatElapsed, toBlocks } from '../lib/blocks';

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

  const blocks = $derived(toBlocks(store.messages, store.turnTime?.elapsed));
  let now = $state(Date.now());
  $effect(() => {
    const turn = store.turnTime;
    if (!turn || turn.elapsed !== undefined) return;
    now = Date.now();
    const clock = setInterval(() => (now = Date.now()), 100);
    return () => clearInterval(clock);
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

  let copied = $state('');
  async function copy(key: string, text: string) {
    try {
      await navigator.clipboard.writeText(text);
    } catch (e) {
      return store.fail(e);
    }
    copied = key;
    setTimeout(() => copied === key && (copied = ''), 1200);
  }

  // ---- edit pesan sendiri ----
  let editing = $state<{ id: string; text: string; removed: number[] } | null>(null);
  const isPasted = (p: Part) => p.type === 'image' || (p.type === 'file' && !!p.pasted);
  $effect(() => { store.activeId; editing = null; });

  async function saveEdit(m: Message) {
    if (!editing) return;
    const removed = editing.removed;
    const kept = { ...m, parts: m.parts.filter((_, i) => !removed.includes(i)) };
    if (await store.editMessage(kept, editing.text)) editing = null;
  }

  function onEditKey(e: KeyboardEvent, m: Message) {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); void saveEdit(m); }
    else if (e.key === 'Escape') editing = null;
  }

</script>

{#snippet copyButton(key: string, text: string)}
  <button title="Copy" onclick={() => copy(key, text)}><Icon name={copied === key ? 'check' : 'copy'} size={13} /> {copied === key ? 'Copied' : 'Copy'}</button>
{/snippet}

<svelte:document onmouseup={() => setTimeout(onSelect)} onkeyup={(e) => e.shiftKey && onSelect()} />

{#if a}
  <section class="chat">

    <div class="msgs" bind:this={scroller} onscroll={onScroll}>
      <div class="col">
        {#each blocks as block (block.key)}
          {#if block.kind === 'user'}
          {@const m = block.m}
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
                <div class="chips">
                  {#each m.parts as p, i}
                    {#if isPasted(p) && !editing.removed.includes(i)}
                      <span class="pchip">
                        {#if p.type === 'image'}<img src="data:{p.mediaType};base64,{p.data}" alt={p.name} />
                        {:else if p.type === 'file'}<Icon name="file" size={13} /> <span class="trunc">{p.path}</span>{/if}
                        <button aria-label="Remove attachment" onclick={() => editing?.removed.push(i)}>✕</button>
                      </span>
                    {/if}
                  {/each}
                </div>
                <div class="erow">
                  <button onclick={() => (editing = null)}>Cancel</button>
                  <button class="primary" disabled={(!editing.text.trim() && !m.parts.some((p, i) => isPasted(p) && !editing?.removed.includes(i))) || store.busy} onclick={() => saveEdit(m)}>Send</button>
                </div>
              </div>
            </div>
          {:else if m.role === 'user'}
            <div class="msg user">
              <Avatar role="user" />
              <div class="ucol">
                <div class="mrow">
                  <div class="ubox">
                    {#each splitQuotes(m.text) as s}{#if s.quote}<blockquote class="uquote">{s.text}</blockquote>{:else}<div>{s.text}</div>{/if}{/each}
                    {#each m.parts as p}{#if p.type === 'file'}<span class="ftag" title={p.path}><Icon name="file" size={12} /> {base(p.path)}</span>{:else if p.type === 'image'}<img class="uimg" src="data:{p.mediaType};base64,{p.data}" alt={p.name} title={p.name} />{/if}{/each}
                  </div>
                </div>
                <div class="mact">
                  <button title="Edit and resend; later messages are removed" disabled={store.busy}
                    onclick={() => (editing = { id: m.id, text: m.text, removed: [] })}><Icon name="pencil" size={13} /> Edit</button>
                  {@render copyButton(m.id, m.text)}
                  <button title="Quote this message" onclick={() => store.quote(m.text)}><Icon name="quote" size={13} /> Quote</button>
                </div>
              </div>
            </div>
          {/if}
          {:else if block.kind === 'text'}
            <div class="msg assistant">
              <Avatar role="assistant" />
              <div class="abody">
                <Markdown text={block.text} />
                <div class="mact">
                  {@render copyButton(block.key, block.text)}
                  <button title="Quote this answer" onclick={() => store.quote(block.text)}><Icon name="quote" size={13} /> Quote</button>
                </div>
              </div>
            </div>
          {:else if block.kind === 'thinking'}
            <div class="msg assistant step"><Avatar role="assistant" /><div class="abody"><Thinking text={block.text} /></div></div>
          {:else if block.kind === 'tools'}
            <div class="msg assistant step"><Avatar role="assistant" /><div class="abody"><ToolGroup entries={block.entries} {results} /></div></div>
          {:else if block.kind === 'elapsed'}
            <div class="elapsed turn-time">Elapsed {formatElapsed(block.ms)}</div>
          {:else}
            <div class="msg assistant"><Avatar role="assistant" /><div class="abody"><PlanCard title={block.title} items={block.items} live={store.busy} /></div></div>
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
            <Avatar role="assistant" />
            <div class="abody">
              {#if store.liveThinking}<Thinking text={store.liveThinking} live={!store.draft && !store.pending} />{/if}
              {#if store.draft}<Markdown text={store.draft} streaming />{/if}
              {#if !store.pending && !store.draft && !store.liveThinking}
                <div class="working"><span class="spin"></span> {store.statusText || 'Working…'}</div>
              {/if}
              <div class="elapsed turn-time">Working for {formatElapsed(store.turnTime ? now - store.turnTime.start : 0)}</div>
            </div>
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
