<script lang="ts">
  import { api, errText } from '../lib/api';
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';

  const current = /^ssh:\/\/([^/]+)(\/.*)$/.exec(store.active?.folder ?? '');
  let host = $state(current?.[1] ?? '');
  let password = $state('');
  let remember = $state(false);
  /** Folder yang sedang dibuka di server; kosong = belum tersambung. */
  let path = $state('');
  let dirs = $state.raw<string[]>([]);
  let busy = $state(false);
  let error = $state('');

  const join = (name: string) => `${path === '/' ? '' : path}/${name}`;
  const parent = () => path.slice(0, path.lastIndexOf('/')) || '/';

  async function run(task: () => Promise<unknown>) {
    busy = true;
    error = '';
    try {
      await task();
    } catch (e) {
      error = errText(e);
    }
    busy = false;
  }

  async function open(next: string) {
    dirs = await api.sshDirs(host.trim(), next);
    path = next;
  }

  async function signIn() {
    host = host.trim();
    const home = await api.sshConnect(host, password, remember);
    password = '';
    const last = current && current[1] === host ? current[2] : '';
    await open(last || home).catch(() => open(home));
  }

  function connect(e: SubmitEvent) {
    e.preventDefault();
    run(signIn);
  }

  // sesi SSH: langsung ke daftar folder; kalau login perlu password lagi, formnya tetap tampil
  if (current) run(signIn);
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && (store.folderPrompt = false)} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="overlay" onclick={() => (store.folderPrompt = false)}>
  <div class="dialog alert" role="alertdialog" aria-labelledby="fp-t" tabindex="-1" onclick={(e) => e.stopPropagation()}>
    <div class="aicon"><Icon name="folder" size={22} /></div>
    {#if !path}
      <h2 id="fp-t">Choose a project folder</h2>
      <p class="muted">Project sessions work inside a folder: the model reads its files and instruction files (AGENTS.md / CLAUDE.md). Use a Chat instead if you only want to talk.</p>
      <div class="arow">
        <button onclick={() => (store.folderPrompt = false)}>Cancel</button>
        <!-- svelte-ignore a11y_autofocus -->
        <button class="primary" autofocus onclick={() => store.confirmFolderPrompt()}>On this computer…</button>
      </div>
      <form class="sshform" onsubmit={connect}>
        <b>Or on a server over SSH</b>
        <input bind:value={host} placeholder="user@server, or a name from ~/.ssh/config" spellcheck="false" aria-label="SSH host" />
        <input type="password" bind:value={password} placeholder="Password (empty: SSH key or saved password)" autocomplete="off" aria-label="SSH password" />
        <label class="sshremember"><input type="checkbox" bind:checked={remember} /> Remember the password for 8 hours</label>
        {#if error}<small class="ssherr">{error}</small>{/if}
        <button class="primary" disabled={busy || !host.trim()}>{busy ? 'Connecting…' : 'Connect'}</button>
        {#if current}
          <button type="button" class="danger" onclick={() => run(() => store.disconnectSsh(current[1]))}>Disconnect {current[1]}</button>
        {/if}
      </form>
    {:else}
      <h2 id="fp-t">{host}</h2>
      <form class="sshform" onsubmit={(e) => { e.preventDefault(); run(() => open(path.trim() || '/')); }}>
        <input value={path} onchange={(e) => run(() => open(e.currentTarget.value.trim() || '/'))} spellcheck="false" aria-label="Folder on the server" />
      </form>
      <div class="sshdirs">
        {#if path !== '/'}<button disabled={busy} onclick={() => run(() => open(parent()))}><Icon name="back" size={13} /> ..</button>{/if}
        {#each dirs as name (name)}
          <button disabled={busy} onclick={() => run(() => open(join(name)))}><Icon name="folder" size={13} /> <span class="trunc">{name}</span></button>
        {:else}
          <small class="muted">No folders here.</small>
        {/each}
      </div>
      {#if error}<small class="ssherr">{error}</small>{/if}
      <div class="arow">
        <button onclick={() => run(() => store.disconnectSsh(host))}>Disconnect</button>
        <button onclick={() => store.confirmFolderPrompt()}>This computer…</button>
        <button class="primary" disabled={busy || store.busy} onclick={() => run(() => store.useSshFolder(host, path))}>Use this folder</button>
      </div>
    {/if}
  </div>
</div>
