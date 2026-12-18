<script lang="ts">
  import { onMount } from 'svelte';
  import { open } from '@tauri-apps/plugin-dialog';
  import { api, errText } from '../lib/api';
  import type { GitSshStatus } from '../lib/types';
  import Icon from './Icon.svelte';

  let {
    folder,
    message,
    onclose,
    onunlock,
    onretry,
  }: {
    folder: string;
    message: string;
    onclose: () => void;
    onunlock: (keyPath: string, passphrase: string, remember: boolean) => Promise<void>;
    onretry: () => Promise<void>;
  } = $props();

  let status = $state<GitSshStatus | null>(null);
  let keyPath = $state('');
  let passphrase = $state('');
  let remember = $state(true);
  let busy = $state(false);
  let error = $state('');

  const base = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;

  onMount(async () => {
    try {
      status = await api.gitSshStatus(folder);
      keyPath = status.keys[0] ?? '';
    } catch (e) {
      error = errText(e);
    }
  });

  async function browse() {
    try {
      const picked = await open({ multiple: false, directory: false, title: 'Select SSH private key', defaultPath: keyPath || undefined });
      if (typeof picked === 'string') keyPath = picked;
    } catch (e) {
      error = errText(e);
    }
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (busy || !keyPath.trim() || !passphrase) return;
    busy = true;
    error = '';
    try {
      await onunlock(keyPath.trim(), passphrase, remember);
      passphrase = '';
    } catch (e) {
      error = errText(e).replace(/^SSH_AUTH_REQUIRED:/, '');
    } finally {
      busy = false;
    }
  }

  async function retry() {
    if (busy) return;
    busy = true;
    error = '';
    try {
      await onretry();
    } catch (e) {
      error = errText(e).replace(/^SSH_AUTH_REQUIRED:/, '');
    } finally {
      busy = false;
    }
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && !busy && onclose()} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="overlay" onclick={() => !busy && onclose()}>
  <div class="dialog sshunlock" role="dialog" aria-labelledby="ssh-t" tabindex="-1" onclick={(e) => e.stopPropagation()}>
    <header>
      <h2 id="ssh-t">SSH authentication required</h2>
      <button class="x" onclick={onclose} disabled={busy} aria-label="Close">✕</button>
    </header>

    <div class="ssh-message">
      <div class="aicon"><Icon name="shield" size={22} /></div>
      <p>Git could not authenticate to the remote repository.</p>
      <code class="trunc" title={status?.remote}>{status?.remote || 'Loading remote…'}</code>
    </div>

    {#if status?.onRemote}
      <p class="muted">This project is on an SSH server, so GitHub authentication must be unlocked on that server. Add its key to <code>ssh-agent</code> there, then retry the push.</p>
      <div class="arow">
        <button onclick={onclose} disabled={busy}>Cancel</button>
        <button class="primary" onclick={retry} disabled={busy}>{busy ? 'Retrying…' : 'Retry push'}</button>
      </div>
    {:else}
      <form onsubmit={submit}>
        <label>Private key
          <div class="ssh-keyrow">
            <input bind:value={keyPath} list="ssh-keys" placeholder="~/.ssh/id_ed25519" spellcheck="false" autocomplete="off" required />
            <button type="button" onclick={browse} disabled={busy}>Browse…</button>
          </div>
        </label>
        {#if status?.keys.length}
          <datalist id="ssh-keys">
            {#each status.keys as key}<option value={key}>{base(key)}</option>{/each}
          </datalist>
          <small class="muted">Detected keys: {status.keys.map(base).join(', ')}</small>
        {/if}
        <label>Key passphrase
          <input type="password" bind:value={passphrase} placeholder="Passphrase for this private key" autocomplete="off" required />
        </label>
        <label class="sshremember"><input type="checkbox" bind:checked={remember} /> Keep this key unlocked while zcode is running</label>
        <p class="muted small">The passphrase is sent only to the local SSH process. It is never written to the repository or remote server.</p>
        {#if error}<p class="warn">{error}</p>{/if}
        <div class="arow">
          <button type="button" onclick={onclose} disabled={busy}>Cancel</button>
          <button class="primary" type="submit" disabled={busy || !keyPath.trim() || !passphrase}>{busy ? 'Unlocking…' : 'Unlock & push'}</button>
        </div>
      </form>
    {/if}

    {#if !status?.onRemote && error}
      <p class="ssh-original muted small">{message}</p>
    {/if}
  </div>
</div>
