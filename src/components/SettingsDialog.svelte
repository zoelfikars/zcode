<script lang="ts">
  import { errText } from '../lib/api';
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  import McpSettings from './McpSettings.svelte';
  import type { Kind } from '../lib/types';

  let name = $state('');
  let kind = $state<Kind>('openai');
  let baseUrl = $state('');
  let apiKey = $state('');
  let busy = $state(false);
  let note = $state('');
  let refreshing = $state<string | null>(null);

  function onKind() {
    if (!baseUrl) baseUrl = kind === 'anthropic' ? 'https://api.anthropic.com' : '';
  }

  async function add() {
    busy = true;
    note = '';
    try {
      const err = await store.addProvider(name, kind, baseUrl, apiKey);
      note = err ? `Provider saved, but fetching models failed: ${err}` : '';
      if (!err) { name = ''; baseUrl = ''; apiKey = ''; }
    } catch (e) {
      note = errText(e);
    }
    busy = false;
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
  <div class="dialog" onclick={(e) => e.stopPropagation()}>
    <header><h2>Settings</h2><button class="x" onclick={() => (store.showSettings = false)}>✕</button></header>

    <h3 class="first">Tools</h3>
    <label class="toggle">
      <input type="checkbox" checked={store.toolsEnabled} onchange={(e) => store.setToolsEnabled(e.currentTarget.checked)} />
      <span>
        <b>Enable tools in project sessions</b>
        <small class="muted">The model can read, search and edit files and run commands in the project folder (edits and commands ask for permission). Plain chats never use tools.</small>
      </span>
    </label>

    <details class="tdet">
      <summary><Icon name="right" size={13} /> Available tools <span class="muted">({store.tools.length})</span></summary>
    <div class="tlist" aria-label="Available tools">
      {#each store.tools as t (t.name)}
        <div class="trow">
          <code>{t.name}</code>
          <span class="tdesc">{t.description}<span class="tp">{t.params.join(', ')}</span></span>
          {#if t.needsPermission}<span class="perm">asks permission</span>{:else}<span class="free">read-only</span>{/if}
        </div>
      {/each}
    </div>
    </details>

    <McpSettings />

    <h3>Providers</h3>
    <div class="plist">
      {#each store.providers as p}
        <div class="prow">
          <div class="pinfo">
            <b>{p.name}</b> <small>{p.kind}</small>
            <div class="muted trunc">{p.baseUrl}</div>
          </div>
          <span class="muted">{store.models[p.id]?.length ?? 0} models</span>
          <button onclick={() => refresh(p.id)} disabled={refreshing === p.id}>{refreshing === p.id ? '…' : 'Refresh'}</button>
          <button class="danger" onclick={() => store.deleteProvider(p.id)}>Delete</button>
        </div>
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
        <label class="wide">API key <small class="muted">(stored in Windows Credential Manager)</small>
          <input type="password" bind:value={apiKey} placeholder="sk-…" autocomplete="off" />
        </label>
      </div>
      {#if note}<p class="note">{note}</p>{/if}
      <button class="primary" disabled={busy}>{busy ? 'Adding…' : 'Add & fetch models'}</button>
    </form>
  </div>
</div>
