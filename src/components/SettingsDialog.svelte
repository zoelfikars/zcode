<script lang="ts">
  import { errText } from '../lib/api';
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  import ShortcutSettings from './ShortcutSettings.svelte';
  import McpSettings from './McpSettings.svelte';
  import type { Kind } from '../lib/types';

  let name = $state('');
  let kind = $state<Kind>('openai');
  let baseUrl = $state('');
  let apiKey = $state('');
  let busy = $state(false);
  let note = $state('');
  let refreshing = $state<string | null>(null);
  let editingKey = $state<string | null>(null);
  let newKey = $state('');
  let savingKey = $state(false);
  let tab = $state<'tools' | 'mcp' | 'providers' | 'shortcuts'>('tools');

  function onKind() {
    if (!baseUrl) baseUrl = kind === 'anthropic' ? 'https://api.anthropic.com' : '';
  }

  async function add() {
    busy = true;
    note = '';
    try {
      const err = await store.addProvider(name, kind, baseUrl, apiKey);
      apiKey = '';
      note = err ? `Provider saved, but fetching models failed: ${err}` : '';
      if (!err) { name = ''; baseUrl = ''; }
    } catch (e) {
      note = errText(e);
    }
    busy = false;
  }

  async function saveKey(id: string) {
    savingKey = true;
    note = '';
    try {
      await store.updateProviderKey(id, newKey);
      newKey = '';
      editingKey = null;
    } catch (e) {
      note = errText(e);
    }
    savingKey = false;
  }

  async function refresh(id: string) {
    refreshing = id;
    const err = await store.refreshModels(id);
    note = err ? `Fetch failed: ${err}` : '';
    refreshing = null;
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && (store.showSettings = false)} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="overlay" onclick={() => (store.showSettings = false)}>
  <div class="dialog settings" onclick={(e) => e.stopPropagation()}>
    <header><h2>Settings</h2><button class="x" onclick={() => (store.showSettings = false)}>✕</button></header>

    <div class="sbody">
      <!-- svelte-ignore a11y_no_noninteractive_element_to_interactive_role -->
      <nav class="stabs" role="tablist">
        {#each [['tools', 'Tools'], ['mcp', 'MCP'], ['providers', 'Providers'], ['shortcuts', 'Shortcuts']] as [id, label]}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <button class="stab" class:on={tab === id} role="tab" aria-selected={tab === id} onclick={() => (tab = id as typeof tab)}>{label}</button>
        {/each}
      </nav>

      <div class="spane">

    {#if tab === 'tools'}
    <h3 class="first">Tools</h3>
    <label class="toggle">
      <input type="checkbox" checked={store.toolsEnabled} onchange={(e) => store.setToolsEnabled(e.currentTarget.checked)} />
      <span>
        <b>Enable tools</b>
        <small class="muted">The model can read, search and edit files and run commands in the project folder (edits and commands ask for permission). Plain chats only get web search and web page reading.</small>
      </span>
    </label>

    <label class="toggle">
      <input type="checkbox" checked={store.terminalReadAsk} onchange={(e) => store.setTerminalReadAsk(e.currentTarget.checked)} />
      <span>
        <b>Ask permission before AI reads Terminal</b>
        <small class="muted">When enabled, the model must ask before calling <code>terminal_read</code> so sensitive output in your terminal is never read silently.</small>
      </span>
    </label>

    <label class="toggle">
      <input type="checkbox" checked={store.suggestionsEnabled} onchange={(e) => store.setSuggestionsEnabled(e.currentTarget.checked)} />
      <span>
        <b>Suggest the next message</b>
        <small class="muted">After each answer, one short extra request to the session's model proposes your next message as a faint hint in the message box. Press Tab or → to use it, then Enter to send. It only sees the last exchange.</small>
      </span>
    </label>

    <div class="tset">
      <b>Images per request</b>
      <small class="muted">Some providers reject requests with too many images. Images you attached are kept first, then the newest screenshots; older ones stay in the session but are not sent. 0 sends no images.</small>
      <input class="num" type="number" min="0" max="100" value={store.maxImages}
        onchange={async (e) => { const el = e.currentTarget; await store.setMaxImages(el.valueAsNumber); el.value = String(store.maxImages); }} />
    </div>

    <div class="tset">
      <b>Tool steps per turn</b>
      <small class="muted">The turn stops after this many tool steps (subagents too). 0 means no limit; use Stop to end a runaway task.</small>
      <input class="num" type="number" min="0" value={store.maxSteps}
        onchange={async (e) => { const el = e.currentTarget; await store.setMaxSteps(el.valueAsNumber); el.value = String(store.maxSteps); }} />
    </div>

    <details class="tdet">
      <summary><Icon name="right" size={13} /> Available tools <span class="muted">({store.tools.length})</span></summary>
    <div class="tlist" aria-label="Available tools">
      {#each store.tools as t (t.name)}
        <div class="trow">
          <code>{t.name}</code>
          <span class="tdesc">{t.description}<span class="tp">{t.params.join(', ')}</span></span>
          {#if t.needsPermission}<span class="tperm">asks permission</span>{:else}<span class="free">read-only</span>{/if}
        </div>
      {/each}
    </div>
    </details>
    {:else if tab === 'shortcuts'}
    <ShortcutSettings />
    {:else if tab === 'mcp'}
    <McpSettings />
    {:else}
    <h3 class="first">Providers</h3>
    <div class="plist">
      {#each store.providers as p}
        <div class="prow">
          <div class="pinfo">
            <b>{p.name}</b> <small>{p.kind}</small>
            {#if p.hasKey}<small class="oktag">Key saved</small>{:else}<small class="muted">No key</small>{/if}
            <div class="muted trunc">{p.baseUrl}</div>
          </div>
          <span class="muted">{store.models[p.id]?.length ?? 0} models</span>
          <button onclick={() => { editingKey = editingKey === p.id ? null : p.id; newKey = ''; }}>{editingKey === p.id ? 'Cancel' : 'Key'}</button>
          <button onclick={() => refresh(p.id)} disabled={refreshing === p.id}>{refreshing === p.id ? '…' : 'Refresh'}</button>
          <button class="danger" onclick={() => store.deleteProvider(p.id)}>Delete</button>
        </div>
        {#if editingKey === p.id}
          <form class="pkeyrow" onsubmit={(e) => { e.preventDefault(); void saveKey(p.id); }}>
            <input type="password" bind:value={newKey} placeholder="New API key (leave empty to clear)" autocomplete="off" />
            <button class="primary" disabled={savingKey}>{savingKey ? '…' : 'Save key'}</button>
          </form>
        {/if}
      {:else}
        <p class="muted">No providers yet. Add one below — models are fetched automatically from <code>GET /models</code>.</p>
      {/each}
    </div>

    <form onsubmit={(e) => { e.preventDefault(); add(); }}>
      <h4>Add provider</h4>
      <div class="grid">
        <label>Name<input bind:value={name} placeholder="9router" required /></label>
        <label>API type
          <select bind:value={kind} onchange={onKind}>
            <option value="openai">OpenAI-compatible</option>
            <option value="anthropic">Anthropic</option>
          </select>
        </label>
        <label class="wide">Base URL
          <input bind:value={baseUrl} required
            placeholder={kind === 'openai' ? 'http://localhost:20128/v1' : 'https://api.anthropic.com'} />
        </label>
        <label class="wide">API key <small class="muted">(stored in OS Keyring / Credential Manager)</small>
          <input type="password" bind:value={apiKey} placeholder="sk-…" autocomplete="off" />
        </label>
      </div>
      {#if note}<p class="note">{note}</p>{/if}
      <button class="primary" disabled={busy}>{busy ? 'Adding…' : 'Add & fetch models'}</button>
    </form>
    {/if}

      </div>
    </div>
  </div>
</div>
