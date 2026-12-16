<script lang="ts">
  import { api, errText } from '../lib/api';
  import { COMMANDS } from '../lib/commands';
  import { store } from '../lib/store.svelte';
  import type { CustomCommand } from '../lib/types';

  const folder = store.active?.kind === 'project' ? store.active.folder || null : null;

  let list = $state.raw<CustomCommand[]>([]);
  let name = $state('');
  let description = $state('');
  let body = $state('');
  let scope = $state<'project' | 'global'>(folder ? 'project' : 'global');
  let error = $state('');
  let busy = $state(false);

  api.listCommands(folder).then((l) => (list = l)).catch((e) => (error = errText(e)));

  const problem = $derived(
    !name ? '' : !/^[a-z0-9_-]{1,40}$/.test(name) ? 'Use a-z, 0-9, - or _ (no spaces).'
      : COMMANDS.some((c) => c.name === name) ? `/${name} is a built-in command.` : '',
  );
  const ready = $derived(!!name && !problem && !!body.trim() && !busy);

  const close = () => (store.commandsDialog = null);

  async function create(e: SubmitEvent) {
    e.preventDefault();
    if (!ready) return;
    busy = true;
    error = '';
    try {
      await api.createCommand(folder, scope, name, description, body);
      // Langsung siap dipakai: isikan ke composer kalau belum ada ketikan lain.
      if (!store.input.trim()) store.input = `/${name} `;
      store.focusTick++;
      close();
    } catch (err) {
      error = errText(err);
    }
    busy = false;
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && close()} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="overlay" onclick={close}>
  <div class="dialog cmds" role="dialog" aria-labelledby="cmd-t" tabindex="-1" onclick={(e) => e.stopPropagation()}>
    <header><h2 id="cmd-t">Custom commands</h2><button class="x" onclick={close} aria-label="Close">✕</button></header>
    <div class="ctabs">
      <button class:on={store.commandsDialog === 'guide'} onclick={() => (store.commandsDialog = 'guide')}>Guide</button>
      <button class:on={store.commandsDialog === 'create'} onclick={() => (store.commandsDialog = 'create')}>New command</button>
    </div>

    {#if store.commandsDialog === 'guide'}
      <p>A custom command is a saved prompt. Each <code>.md</code> file becomes one <code>/command</code>: type it, add any extra text, press Enter.</p>
      <dl class="rules">
        <dt>Where</dt><dd><code>.zcode/commands</code> or <code>.claude/commands</code>, in the project folder (this project) or your home folder (every session, including chats).</dd>
        <dt>Name</dt><dd>The file name: <code>review.md</code> is <code>/review</code>. Project beats home; built-in commands beat files.</dd>
        <dt>Arguments</dt><dd><code>$ARGUMENTS</code> is all the text after the command, <code>$1</code>–<code>$9</code> are single words. With neither, your text is added at the end.</dd>
        <dt>Files</dt><dd><code>@path</code> inside the prompt attaches that project file.</dd>
      </dl>
      <pre class="example">---
description: Review uncommitted changes
---
Review the uncommitted changes. Focus on: $ARGUMENTS</pre>
      <h3>Your commands</h3>
      {#each list as c (c.name)}
        <div class="crow"><code>/{c.name}</code><span class="cdesc">{c.description}<small class="muted">{c.path}</small></span><span class="mscope">{c.scope}</span></div>
      {:else}
        <p class="muted">None yet. Make one in “New command”.</p>
      {/each}
    {:else}
      <form onsubmit={create}>
        <label>Name<input bind:value={name} placeholder="review" autocomplete="off" spellcheck="false" /></label>
        {#if problem}<p class="warn">{problem}</p>{/if}
        <label>Description <small class="muted">(optional, shown in the / list)</small><input bind:value={description} placeholder="Review uncommitted changes" /></label>
        <label>Prompt<textarea bind:value={body} rows="6" placeholder="Review the uncommitted changes. Focus on: $ARGUMENTS"></textarea></label>
        <p class="muted small">Use <code>$ARGUMENTS</code> where the text you type after the command should go, and <code>@path</code> to attach a file.</p>
        <label>Save to
          <select bind:value={scope}>
            {#if folder}<option value="project">This project (.zcode/commands)</option>{/if}
            <option value="global">All sessions (home folder)</option>
          </select>
        </label>
        {#if error}<p class="warn">{error}</p>{/if}
        <div class="arow">
          <button type="button" onclick={close}>Cancel</button>
          <button class="primary" type="submit" disabled={!ready}>Create command</button>
        </div>
      </form>
    {/if}
  </div>
</div>
