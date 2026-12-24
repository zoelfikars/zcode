<script lang="ts">
  import { open } from '@tauri-apps/plugin-dialog';
  import { api, errText } from '../lib/api';
  import { apiState, blankReq, formItem, kv, parseCurl, parseParamsFromUrl, syncUrlWithParams, toCurl } from '../lib/apitester.svelte';
  import type { ApiBody, FormItem, KvItem } from '../lib/types';
  import Icon from './Icon.svelte';

  let { folder }: { folder: string } = $props();

  const st = $derived(apiState(folder));
  const req = $derived(st.draft);
  const METHODS = ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS'];

  let sideTab = $state<'col' | 'hist' | 'env'>('col');
  let sideOpen = $state(true);
  let reqTab = $state<'params' | 'headers' | 'auth' | 'body'>('params');
  let resTab = $state<'body' | 'headers' | 'preview'>('body');
  let resView = $state<'pretty' | 'raw'>('pretty');
  let collapsed = $state<Record<string, boolean>>({});
  let newColName = $state('');
  let newEnvName = $state('');
  let saveColId = $state('');
  let showSavePop = $state(false);
  let showCurl = $state(false);
  let curlInput = $state('');
  let curlErr = $state('');
  let copied = $state('');
  let search = $state('');
  let revealed = $state<Record<string, boolean>>({});

  $effect(() => {
    if (!saveColId || !st.data.collections.some((c) => c.id === saveColId)) {
      saveColId = st.data.collections[0]?.id ?? '';
    }
  });

  function onUrlInput(val: string) {
    req.url = val;
    req.params = parseParamsFromUrl(val);
  }

  function syncUrl() {
    req.url = syncUrlWithParams(req.url, req.params);
  }

  function addKv(list: KvItem[], sync = false) {
    list.push(kv());
    if (sync) syncUrl();
  }

  function delKv(list: KvItem[], i: number, sync = false) {
    list.splice(i, 1);
    if (sync) syncUrl();
  }

  function setBodyType(t: ApiBody['type']) {
    if (t === req.body.type) return;
    if (t === 'none') req.body = { type: 'none' };
    else if (t === 'raw') req.body = { type: 'raw', format: 'json', text: '' };
    else if (t === 'urlencoded') req.body = { type: 'urlencoded', items: [kv()] };
    else req.body = { type: 'formdata', items: [formItem()] };
  }

  async function pickFile(item: FormItem) {
    const p = await open({ multiple: false, directory: false, defaultPath: folder });
    if (typeof p === 'string') item.value = p;
  }

  function doImportCurl() {
    try {
      const parsed = parseCurl(curlInput);
      st.openRequest(parsed, null);
      showCurl = false;
      curlInput = '';
      curlErr = '';
    } catch (e) {
      curlErr = e instanceof Error ? e.message : String(e);
    }
  }

  async function copyText(key: string, text: string) {
    await navigator.clipboard.writeText(text);
    copied = key;
    setTimeout(() => copied === key && (copied = ''), 1500);
  }

  function formatBody(body: string, ct: string, pretty: boolean): string {
    if (!pretty) return body;
    if (ct.toLowerCase().includes('json') || /^\s*[\[{]/.test(body)) {
      try { return JSON.stringify(JSON.parse(body), null, 2); } catch { /* bukan json valid */ }
    }
    return body;
  }

  function formatJsonDraft() {
    if (req.body.type !== 'raw') return;
    try { req.body.text = JSON.stringify(JSON.parse(req.body.text), null, 2); } catch { /* abaikan */ }
  }

  function fmtBytes(n: number): string {
    return n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1048576).toFixed(2)} MB`;
  }

  function statusCls(s: number | null): string {
    if (!s) return 'err';
    if (s < 300) return 'ok';
    if (s < 400) return 'warm';
    return 'err';
  }

  const activeEnv = $derived(st.activeEnv);
  const filteredCols = $derived.by(() => {
    const q = search.trim().toLowerCase();
    if (!q) return st.data.collections;
    return st.data.collections
      .map((c) => ({ ...c, requests: c.requests.filter((r) => r.name.toLowerCase().includes(q) || r.url.toLowerCase().includes(q)) }))
      .filter((c) => c.requests.length || c.name.toLowerCase().includes(q));
  });

  function saveReq() {
    if (st.activeSavedId) {
      const col = st.data.collections.find((c) => c.requests.some((r) => r.id === st.activeSavedId));
      if (col) { st.saveCurrentToCollection(col.id); return; }
    }
    showSavePop = !showSavePop;
  }

  async function toggleReveal(envId: string, v: KvItem) {
    if (revealed[v.id]) {
      revealed[v.id] = false;
      if (v.value) {
        await st.flush();
        v.value = '';
      }
      return;
    }
    if (v.hasValue && !v.value) {
      try {
        v.value = await api.apiRevealSecret(envId, v.id);
      } catch (e) {
        st.error = errText(e);
        return;
      }
    }
    revealed[v.id] = true;
  }

  function toggleSecret(v: KvItem) {
    if (v.secret) {
      if (v.hasValue && !v.value) v.hasValue = false;
      v.secret = false;
      revealed[v.id] = false;
    } else {
      v.secret = true;
      v.hasValue = !!v.value;
    }
    st.scheduleSave();
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="api-ide" onkeydown={(e) => (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's' && (e.preventDefault(), saveReq())}>
  {#if sideOpen}
  <div class="api-side">
    <div class="api-stabs">
      <button class:on={sideTab === 'col'} onclick={() => (sideTab = 'col')}>Collections</button>
      <button class:on={sideTab === 'hist'} onclick={() => (sideTab = 'hist')}>History</button>
      <button class:on={sideTab === 'env'} onclick={() => (sideTab = 'env')}>Env</button>
    </div>

    {#if sideTab === 'col'}
      <div class="api-bar">
        <input class="api-search" bind:value={search} placeholder="Filter…" spellcheck="false" />
        <button class="icon-btn" title="New request" onclick={() => st.openRequest(blankReq(), null)}><Icon name="plus" size={14} /></button>
        <button class="icon-btn" title="Import cURL" onclick={() => { showCurl = true; curlErr = ''; }}><Icon name="terminal" size={13} /></button>
      </div>
      <div class="api-new">
        <input bind:value={newColName} placeholder="New collection…" onkeydown={(e) => e.key === 'Enter' && newColName.trim() && (st.addCollection(newColName), (newColName = ''))} />
        <button class="small" disabled={!newColName.trim()} onclick={() => { st.addCollection(newColName); newColName = ''; }}>Add</button>
      </div>
      <div class="tree">
        {#each filteredCols as col (col.id)}
          <div class="trow2">
            <button class="tnode" onclick={() => (collapsed[col.id] = !collapsed[col.id])}>
              <span class="twist" class:open={!collapsed[col.id]}><Icon name="right" size={10} /></span>
              <span class="trunc">{col.name}</span>
              <small class="muted">{col.requests.length}</small>
            </button>
            {#if st.data.collections.length > 1}
              <button class="tact danger" title="Delete collection" onclick={() => st.deleteCollection(col.id)}>×</button>
            {/if}
          </div>
          {#if !collapsed[col.id]}
            {#each col.requests as r (r.id)}
              <div class="trow2 api-reqrow" class:sel={st.activeSavedId === r.id}>
                <button class="tnode" onclick={() => st.openRequest(r, r.id)} title="{r.method} {r.url}">
                  <span class="mtag m-{r.method}">{r.method.slice(0, 4)}</span>
                  <span class="trunc">{r.name || r.url || 'Untitled'}</span>
                </button>
                <button class="tact danger" title="Delete" onclick={() => st.deleteRequest(col.id, r.id)}>×</button>
              </div>
            {/each}
          {/if}
        {/each}
      </div>
    {:else if sideTab === 'hist'}
      <div class="api-bar">
        <span class="muted trunc" style="flex:1;font-size:12px">{st.data.history.length} recent</span>
        <button class="small" disabled={!st.data.history.length} onclick={() => { st.data.history = []; st.scheduleSave(); }}>Clear</button>
      </div>
      <div class="tree">
        {#each st.data.history as h (h.id)}
          <button class="tnode api-hrow" onclick={() => st.openRequest(h.request, null)} title={h.request.url}>
            <span class="mtag m-{h.request.method}">{h.request.method.slice(0, 4)}</span>
            <span class="trunc" style="flex:1">{h.request.url || 'No URL'}</span>
            <span class="sdot {statusCls(h.status)}">{h.status ?? 'ERR'}</span>
          </button>
        {:else}
          <p class="muted pad" style="font-size:12px">No requests sent yet.</p>
        {/each}
      </div>
    {:else}
      <div class="api-new">
        <input bind:value={newEnvName} placeholder="New environment…" onkeydown={(e) => e.key === 'Enter' && newEnvName.trim() && (st.addEnv(newEnvName), (newEnvName = ''))} />
        <button class="small" disabled={!newEnvName.trim()} onclick={() => { st.addEnv(newEnvName); newEnvName = ''; }}>Add</button>
      </div>
      <div class="api-env-pick">
        <select bind:value={st.data.activeEnvId} onchange={() => st.scheduleSave()}>
          <option value={null}>No Environment</option>
          {#each st.data.environments as env (env.id)}
            <option value={env.id}>{env.name}</option>
          {/each}
        </select>
        {#if activeEnv}
          <button class="icon-btn danger" title="Delete environment" onclick={() => st.deleteEnv(activeEnv.id)}><Icon name="trash" size={13} /></button>
        {/if}
      </div>
      {#if activeEnv}
        <div class="api-kvlist">
          {#each activeEnv.vars as v, i (v.id)}
            <div class="api-kv">
              <input type="checkbox" bind:checked={v.enabled} onchange={() => st.scheduleSave()} />
              <input bind:value={v.key} placeholder="KEY" oninput={() => st.scheduleSave()} />
              <input type={v.secret && !revealed[v.id] ? 'password' : 'text'} bind:value={v.value}
                placeholder={v.secret ? (v.hasValue ? '•••••• (saved)' : 'secret') : 'value'}
                oninput={() => { if (v.secret && revealed[v.id] && !v.value) v.hasValue = false; st.scheduleSave(); }}
                onblur={async () => { if (v.secret && !revealed[v.id] && v.value) { await st.flush(); v.value = ''; } }}
                autocomplete="off" />
              {#if v.secret}
                <button class="icon-btn" title={revealed[v.id] ? 'Hide' : 'Show'} onclick={() => void toggleReveal(activeEnv.id, v)}><Icon name="eye" size={13} /></button>
              {/if}
              <button class="icon-btn" class:sec-on={v.secret} title={v.secret ? 'Secret (stored in OS keyring)' : 'Mark as secret (store in OS keyring)'} onclick={() => toggleSecret(v)}><Icon name="lock" size={13} /></button>
              <button class="icon-btn" onclick={() => { activeEnv.vars.splice(i, 1); st.scheduleSave(); }}>×</button>
            </div>
          {/each}
          <div style="display:flex;gap:6px">
            <button class="small" onclick={() => { activeEnv.vars.push(kv()); st.scheduleSave(); }}>+ Variable</button>
            <button class="small" onclick={() => { activeEnv.vars.push(kv('', '', true, true)); st.scheduleSave(); }}>+ Secret</button>
          </div>
          <p class="muted" style="font-size:11.5px;margin:6px 0 0">Use <code>{'{{KEY}}'}</code> in URL, headers, auth, or body. Secrets are stored in your OS keyring, never in <code>.zcode/api.json</code>.</p>
        </div>
      {:else}
        <p class="muted pad" style="font-size:12px">Create or select an environment to define <code>{'{{variables}}'}</code>.</p>
      {/if}
    {/if}
  </div>
  {/if}

  <div class="api-main">
    <div class="api-top">
      <button class="icon-btn" title={sideOpen ? 'Hide sidebar' : 'Show sidebar'} onclick={() => (sideOpen = !sideOpen)}><Icon name="panel" size={14} /></button>
      <select class="api-env-mini" bind:value={st.data.activeEnvId} onchange={() => st.scheduleSave()} title="Active environment">
        <option value={null}>No Env</option>
        {#each st.data.environments as env (env.id)}
          <option value={env.id}>{env.name}</option>
        {/each}
      </select>
      <input class="api-rname" bind:value={req.name} placeholder="Request name" spellcheck="false" />
      <div class="anchor">
        <button class="small" onclick={saveReq}>{st.activeSavedId ? 'Update' : 'Save'}</button>
        {#if showSavePop}
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div class="shield" onclick={() => (showSavePop = false)}></div>
          <div class="pop right" style="padding:8px;width:210px">
            <select bind:value={saveColId} style="width:100%;margin-bottom:6px">
              {#each st.data.collections as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
            </select>
            <button class="primary small" style="width:100%" onclick={() => { st.saveCurrentToCollection(saveColId, req.name); showSavePop = false; }}>Save to collection</button>
          </div>
        {/if}
      </div>
      <button class="small" title="Copy as cURL" onclick={() => copyText('curl', toCurl(req))}>{copied === 'curl' ? 'Copied' : 'cURL'}</button>
    </div>

    <form class="api-urlbar" onsubmit={(e) => { e.preventDefault(); void st.send(); }}>
      <select class="m-{req.method}" bind:value={req.method}>
        {#each METHODS as m}<option value={m}>{m}</option>{/each}
      </select>
      <input value={req.url} oninput={(e) => onUrlInput(e.currentTarget.value)} placeholder="http://localhost:3000/api or https://…" spellcheck="false" />
      <button type="submit" class="primary" disabled={st.sending || !req.url.trim()}>{st.sending ? 'Sending…' : 'Send'}</button>
    </form>

    <div class="api-req">
      <div class="api-subtabs">
        <button class:on={reqTab === 'params'} onclick={() => (reqTab = 'params')}>Params {#if req.params.length}({req.params.length}){/if}</button>
        <button class:on={reqTab === 'headers'} onclick={() => (reqTab = 'headers')}>Headers {#if req.headers.length}({req.headers.length}){/if}</button>
        <button class:on={reqTab === 'auth'} onclick={() => (reqTab = 'auth')}>Auth</button>
        <button class:on={reqTab === 'body'} onclick={() => (reqTab = 'body')}>Body</button>
        <span class="sp"></span>
        <label class="api-chk" title="Skip TLS verification (self-signed local HTTPS)"><input type="checkbox" bind:checked={req.insecure} /> Insecure</label>
      </div>

      <div class="api-pane">
        {#if reqTab === 'params'}
          <div class="api-kvlist">
            {#each req.params as p, i (p.id)}
              <div class="api-kv">
                <input type="checkbox" bind:checked={p.enabled} onchange={syncUrl} />
                <input bind:value={p.key} placeholder="Key" oninput={syncUrl} />
                <input bind:value={p.value} placeholder="Value" oninput={syncUrl} />
                <button class="icon-btn" onclick={() => delKv(req.params, i, true)}>×</button>
              </div>
            {/each}
            <button class="small" onclick={() => addKv(req.params, true)}>+ Param</button>
          </div>
        {:else if reqTab === 'headers'}
          <div class="api-kvlist">
            {#each req.headers as h, i (h.id)}
              <div class="api-kv">
                <input type="checkbox" bind:checked={h.enabled} />
                <input bind:value={h.key} placeholder="Header" />
                <input bind:value={h.value} placeholder="Value" />
                <button class="icon-btn" onclick={() => delKv(req.headers, i)}>×</button>
              </div>
            {/each}
            <button class="small" onclick={() => addKv(req.headers)}>+ Header</button>
          </div>
        {:else if reqTab === 'auth'}
          <div class="api-auth">
            <select value={req.auth.type} onchange={(e) => {
              const t = e.currentTarget.value;
              req.auth = t === 'bearer' ? { type: 'bearer', token: '' } : t === 'basic' ? { type: 'basic', username: '', password: '' } : t === 'apikey' ? { type: 'apikey', key: 'X-API-Key', value: '', addTo: 'header' } : { type: 'none' };
            }}>
              <option value="none">No Auth</option>
              <option value="bearer">Bearer Token</option>
              <option value="basic">Basic Auth</option>
              <option value="apikey">API Key</option>
            </select>
            {#if req.auth.type === 'bearer'}
              <input bind:value={req.auth.token} placeholder="Token (or {'{{token}}'})" spellcheck="false" />
            {:else if req.auth.type === 'basic'}
              <input bind:value={req.auth.username} placeholder="Username" spellcheck="false" />
              <input type="password" bind:value={req.auth.password} placeholder="Password" />
            {:else if req.auth.type === 'apikey'}
              <input bind:value={req.auth.key} placeholder="Key name" spellcheck="false" />
              <input bind:value={req.auth.value} placeholder="Value" spellcheck="false" />
              <select bind:value={req.auth.addTo}>
                <option value="header">Add to Header</option>
                <option value="query">Add to Query</option>
              </select>
            {/if}
          </div>
        {:else}
          <div class="api-bhead">
            {#each [['none', 'None'], ['raw', 'Raw'], ['urlencoded', 'Form URL'], ['formdata', 'Multipart']] as [id, lbl]}
              <label><input type="radio" checked={req.body.type === id} onchange={() => setBodyType(id as ApiBody['type'])} /> {lbl}</label>
            {/each}
            {#if req.body.type === 'raw'}
              <select bind:value={req.body.format}>
                <option value="json">JSON</option>
                <option value="text">Text</option>
                <option value="xml">XML</option>
                <option value="html">HTML</option>
              </select>
              {#if req.body.format === 'json'}
                <button type="button" class="small" onclick={formatJsonDraft}>Beautify</button>
              {/if}
            {/if}
          </div>
          {#if req.body.type === 'raw'}
            <textarea class="api-raw" bind:value={req.body.text} placeholder={req.body.format === 'json' ? '{"key": "value"}' : 'Body content…'} spellcheck="false"></textarea>
          {:else if req.body.type === 'urlencoded'}
            <div class="api-kvlist">
              {#each req.body.items as item, i (item.id)}
                <div class="api-kv">
                  <input type="checkbox" bind:checked={item.enabled} />
                  <input bind:value={item.key} placeholder="Key" />
                  <input bind:value={item.value} placeholder="Value" />
                  <button class="icon-btn" onclick={() => req.body.type === 'urlencoded' && delKv(req.body.items, i)}>×</button>
                </div>
              {/each}
              <button class="small" onclick={() => req.body.type === 'urlencoded' && req.body.items.push(kv())}>+ Field</button>
            </div>
          {:else if req.body.type === 'formdata'}
            <div class="api-kvlist">
              {#each req.body.items as item, i (item.id)}
                <div class="api-kv">
                  <input type="checkbox" bind:checked={item.enabled} />
                  <input bind:value={item.key} placeholder="Key" />
                  <select bind:value={item.kind} style="width:66px;flex:none">
                    <option value="text">Text</option>
                    <option value="file">File</option>
                  </select>
                  {#if item.kind === 'file'}
                    <input bind:value={item.value} placeholder="File path" readonly />
                    <button class="small" onclick={() => pickFile(item)}>Pick</button>
                  {:else}
                    <input bind:value={item.value} placeholder="Value" />
                  {/if}
                  <button class="icon-btn" onclick={() => req.body.type === 'formdata' && req.body.items.splice(i, 1)}>×</button>
                </div>
              {/each}
              <button class="small" onclick={() => req.body.type === 'formdata' && req.body.items.push(formItem())}>+ Field</button>
            </div>
          {:else}
            <p class="muted" style="font-size:12px;margin:8px 0">This request has no body.</p>
          {/if}
        {/if}
      </div>
    </div>

    <div class="api-res">
      {#if st.error}
        <div class="api-res-head"><span class="sdot err">Error</span><span class="muted trunc">{st.error}</span></div>
      {:else if st.response}
        {@const res = st.response}
        <div class="api-res-head">
          <span class="sdot {statusCls(res.status)}">{res.status} {res.statusText}</span>
          <span class="muted">{res.durationMs} ms</span>
          <span class="muted">{fmtBytes(res.sizeBytes)}</span>
          <span class="sp"></span>
          <div class="api-rtabs">
            <button class:on={resTab === 'body'} onclick={() => (resTab = 'body')}>Body</button>
            <button class:on={resTab === 'headers'} onclick={() => (resTab = 'headers')}>Headers ({res.headers.length})</button>
            {#if res.contentType.toLowerCase().includes('html') || (res.isBase64 && res.contentType.toLowerCase().startsWith('image/'))}
              <button class:on={resTab === 'preview'} onclick={() => (resTab = 'preview')}>Preview</button>
            {/if}
          </div>
          {#if resTab === 'body' && !res.isBase64}
            <button class="small" onclick={() => (resView = resView === 'pretty' ? 'raw' : 'pretty')}>{resView === 'pretty' ? 'Raw' : 'Pretty'}</button>
            <button class="small" onclick={() => copyText('res', formatBody(res.body, res.contentType, resView === 'pretty'))}>{copied === 'res' ? 'Copied' : 'Copy'}</button>
          {/if}
        </div>
        <div class="api-res-body">
          {#if resTab === 'headers'}
            <div class="api-hgrid">
              {#each res.headers as [k, v]}
                <div class="hk">{k}</div><div class="hv">{v}</div>
              {/each}
            </div>
          {:else if resTab === 'preview' && res.contentType.toLowerCase().includes('html')}
            <iframe class="api-iframe" title="HTML Preview" srcdoc={res.body} sandbox=""></iframe>
          {:else if res.isBase64 && res.contentType.toLowerCase().startsWith('image/')}
            <img class="api-img" src="data:{res.contentType};base64,{res.body}" alt="Response" />
          {:else if res.isBase64}
            <p class="muted pad">Binary response ({res.contentType || 'application/octet-stream'}, {fmtBytes(res.sizeBytes)}).</p>
          {:else}
            <pre>{formatBody(res.body, res.contentType, resView === 'pretty')}</pre>
          {/if}
        </div>
      {:else}
        <div class="pempty"><p class="muted" style="font-size:12.5px">Enter a URL (e.g. <code>localhost:3000/api</code> or <code>https://…</code>) and press Send.</p></div>
      {/if}
    </div>
  </div>
</div>

{#if showCurl}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="overlay" onclick={(e) => e.target === e.currentTarget && (showCurl = false)}>
    <div class="dialog">
      <header><h2>Import cURL</h2><button class="x" onclick={() => (showCurl = false)}>✕</button></header>
      <textarea class="api-curlbox" bind:value={curlInput} placeholder="Paste curl command here…" spellcheck="false"></textarea>
      {#if curlErr}<p class="note">{curlErr}</p>{/if}
      <div class="arow" style="justify-content:flex-end;margin-top:10px">
        <button onclick={() => (showCurl = false)}>Cancel</button>
        <button class="primary" onclick={doImportCurl}>Import</button>
      </div>
    </div>
  </div>
{/if}
