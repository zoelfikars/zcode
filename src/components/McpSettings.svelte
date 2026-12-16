<script lang="ts">
  import { api, errText } from '../lib/api';
  import type { McpStatus } from '../lib/types';

  let servers = $state.raw<McpStatus[]>([]);
  let adding = $state(false);
  let name = $state('');
  let transport = $state<'stdio' | 'http'>('stdio');
  let target = $state('');
  let varText = $state('');
  let error = $state('');
  let working = $state<string | null>(null); // id server, atau "add"

  const load = async () => { servers = await api.mcpList(); };
  load().catch((e) => (error = errText(e)));

  async function act(key: string, fn: () => Promise<unknown>) {
    working = key;
    error = '';
    try {
      await fn();
      await load();
    } catch (e) {
      error = errText(e);
    }
    working = null;
  }

  /** `KEY=value` (env) atau `Header: value` per baris. */
  function parseVars(): [string, string][] {
    const sep = transport === 'http' ? ':' : '=';
    return varText.split('\n').map((l) => l.trim()).filter(Boolean).map((l) => {
      const i = l.indexOf(sep);
      if (i < 1) throw new Error(`Each line must look like ${transport === 'http' ? 'Header: value' : 'KEY=value'}`);
      return [l.slice(0, i).trim(), l.slice(i + 1).trim()];
    });
  }

  function add(e: SubmitEvent) {
    e.preventDefault();
    void act('add', async () => {
      await api.mcpAdd(name, transport, target, parseVars());
      name = target = varText = '';
      adding = false;
    });
  }
</script>

<h3>MCP servers</h3>
<p class="muted mhint">Extra tools from other programs or services (databases, browsers, issue trackers…). Used in project sessions when tools are on; every call asks permission unless the session is set to “Allow all”. Only add servers you trust: a local server is a program that runs on your computer.</p>

<div class="plist">
  {#each servers as s (s.id)}
    <div class="prow">
      <input type="checkbox" checked={s.enabled} aria-label="Enable {s.name}"
        onchange={(e) => { const on = e.currentTarget.checked; void act(s.id, async () => { await api.mcpSetEnabled(s.id, on); if (on) await api.mcpConnect(s.id); }); }} />
      <div class="pinfo">
        <b>{s.name}</b> <small>{s.transport === 'http' ? 'URL' : 'command'}</small>
        <div class="muted trunc" title={s.target}>{s.target}</div>
        {#if s.error}<div class="warn">{s.error}</div>
        {:else if s.connected}<div class="muted trunc" title={s.tools.join(', ')}>{s.tools.length} tools: {s.tools.join(', ')}</div>{/if}
      </div>
      <button onclick={() => act(s.id, () => api.mcpConnect(s.id))} disabled={!s.enabled || working === s.id}>{working === s.id ? '…' : 'Test'}</button>
      <button class="danger" onclick={() => act(s.id, () => api.mcpRemove(s.id))}>Delete</button>
    </div>
  {/each}
</div>

{#if error}<p class="warn">{error}</p>{/if}

{#if adding}
  <form class="mform" onsubmit={add}>
    <label>Name<input bind:value={name} placeholder="context7" spellcheck="false" autocomplete="off" /></label>
    <label>Type
      <select bind:value={transport}>
        <option value="stdio">Local command</option>
        <option value="http">URL (streamable HTTP)</option>
      </select>
    </label>
    <label>{transport === 'http' ? 'URL' : 'Command'}
      <input bind:value={target} spellcheck="false" autocomplete="off"
        placeholder={transport === 'http' ? 'https://example.com/mcp' : 'npx -y @upstash/context7-mcp'} />
    </label>
    <label>{transport === 'http' ? 'Headers' : 'Environment variables'} <small class="muted">(optional, one per line; stored in Credential Manager)</small>
      <textarea bind:value={varText} rows="3" spellcheck="false"
        placeholder={transport === 'http' ? 'Authorization: Bearer …' : 'API_KEY=…'}></textarea>
    </label>
    <div class="arow">
      <button type="button" onclick={() => (adding = false)}>Cancel</button>
      <button class="primary" type="submit" disabled={!name.trim() || !target.trim() || working === 'add'}>{working === 'add' ? 'Connecting…' : 'Add server'}</button>
    </div>
  </form>
{:else}
  <button onclick={() => (adding = true)}>+ Add MCP server</button>
{/if}
