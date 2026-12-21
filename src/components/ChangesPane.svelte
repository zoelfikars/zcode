<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errText } from '../lib/api';
  import { store } from '../lib/store.svelte';
  import type { Change, GitInfo, GitOp } from '../lib/types';
  import DiffText from './DiffText.svelte';
  import Icon from './Icon.svelte';
  import SshUnlockDialog from './SshUnlockDialog.svelte';

  let { folder }: { folder: string } = $props();

  let changes = $state.raw<Change[] | null>(null);
  let info = $state.raw<GitInfo | null>(null);
  let error = $state('');
  let selected = $state<{ change: Change; staged: boolean; text: string } | null>(null);
  let diffLoading = $state(false);
  let diffRequest = 0;
  let refreshRequest = 0;
  let refreshing = $state(false);
  let message = $state('');
  let amend = $state(false);
  let busy = $state('');
  let confirming = $state('');
  let newBranch = $state<string | null>(null);
  let sshDialog = $state<{ message: string } | null>(null);

  const staged = $derived(changes?.filter((c) => c.staged) ?? []);
  const unstaged = $derived(changes?.filter((c) => c.unstaged) ?? []);
  const groups = $derived([
    { title: 'Staged Changes', staged: true, items: staged },
    { title: 'Changes', staged: false, items: unstaged },
  ]);

  async function diffOf(c: Change, isStaged: boolean) {
    try {
      return await api.gitDiff(folder, c.path, c.oldPath, c.status === '?', isStaged);
    } catch (e) {
      return errText(e);
    }
  }

  function firstChange(list: Change[]) {
    const c = list.find((x) => x.staged);
    if (c) return { change: c, staged: true };
    const first = list.find((x) => x.unstaged);
    return first ? { change: first, staged: false } : null;
  }

  async function select(change: Change, isStaged: boolean) {
    const request = ++diffRequest;
    selected = { change, staged: isStaged, text: '' };
    diffLoading = true;
    try {
      const text = await diffOf(change, isStaged);
      if (request !== diffRequest) return;
      selected = { change, staged: isStaged, text };
    } finally {
      if (request === diffRequest) diffLoading = false;
    }
  }

  async function refresh() {
    if (refreshing || !folder) return;
    refreshing = true;
    const request = ++refreshRequest;
    try {
      const [nextChanges, nextInfo] = await Promise.all([api.gitStatus(folder), api.gitInfo(folder)]);
      if (request !== refreshRequest) return;
      changes = nextChanges;
      info = nextInfo;
      error = '';
      const current = selected;
      let target = firstChange(nextChanges);
      if (current) {
        const still = nextChanges.find((c) => c.path === current.change.path && (current.staged ? c.staged : c.unstaged));
        if (still) target = { change: still, staged: current.staged };
      }
      if (target) {
        await select(target.change, target.staged);
      } else {
        diffRequest++;
        selected = null;
        diffLoading = false;
      }
    } catch (e) {
      if (request !== refreshRequest) return;
      error = errText(e);
      changes ??= [];
    } finally {
      if (request === refreshRequest) refreshing = false;
    }
  }

  async function run(label: string, task: () => Promise<unknown>) {
    if (busy) return;
    busy = label;
    error = '';
    try {
      await task();
    } catch (e) {
      error = errText(e);
    }
    await refresh();
    busy = '';
  }

  const op = (label: string, value: GitOp) => run(label, () => api.gitOp(folder, value));
  const paths = (items: Change[]) => items.flatMap((c) => (c.oldPath ? [c.oldPath, c.path] : [c.path]));

  async function push() {
    if (busy) return;
    busy = 'Pushing…';
    error = '';
    try {
      await api.gitOp(folder, { type: 'push' });
    } catch (e) {
      const message = errText(e);
      if (message.startsWith('SSH_AUTH_REQUIRED:')) {
        sshDialog = { message: message.slice('SSH_AUTH_REQUIRED:'.length) };
      } else {
        error = message;
      }
    }
    await refresh();
    busy = '';
  }

  async function unlockAndPush(keyPath: string, passphrase: string, remember: boolean) {
    await api.gitPushWithUnlock(folder, keyPath, passphrase, remember);
    sshDialog = null;
    error = '';
    await refresh();
  }

  async function retryPush() {
    await api.gitOp(folder, { type: 'push' });
    sshDialog = null;
    error = '';
    await refresh();
  }

  function discard(key: string, items: Change[]) {
    if (confirming !== key) {
      confirming = key;
      setTimeout(() => confirming === key && (confirming = ''), 3000);
      return;
    }
    confirming = '';
    const safe = items.filter((c) => c.work !== 'U');
    op('Discarding…', { type: 'discard', tracked: safe.filter((c) => c.work !== '?').map((c) => c.path), untracked: safe.filter((c) => c.work === '?').map((c) => c.path) });
  }

  const commit = () =>
    run('Committing…', async () => {
      await api.gitOp(folder, { type: 'commit', message, amend, all: !staged.length && !amend });
      message = '';
      amend = false;
    });

  const generate = () =>
    run('Writing message…', async () => {
      if (store.activeId) message = await api.gitCommitMessage(store.activeId);
    });

  async function branch(value: GitOp) {
    await op('Switching…', value);
    newBranch = null;
    if (store.activeId) await store.refreshMeta(store.activeId);
  }

  // Muat saat dibuka, dan lagi setiap giliran model selesai (tool mungkin mengubah file).
  let wasBusy = store.busy;
  $effect(() => {
    const busy = store.busy;
    if (wasBusy && !busy && !refreshing && folder) void refresh();
    wasBusy = busy;
  });

  onMount(() => {
    if (folder) void refresh();
  });
</script>

<svelte:window onfocus={refresh} />

<div class="changes-ide">
  <div class="changes-side">
    <div class="phead gitbar">
      <div class="branchbox">
    {#if info}
      {#if newBranch === null}
        <select value={info.branch} disabled={!!busy} aria-label="Branch" onchange={(e) => {
          const value = e.currentTarget.value;
          if (value) branch({ type: 'switch', branch: value });
          else newBranch = '';
        }}>
          {#if !info.branches.includes(info.branch)}<option value={info.branch}>{info.branch}</option>{/if}
          {#each info.branches as b}<option value={b}>{b}</option>{/each}
          <option value="">+ New branch…</option>
        </select>
      {:else}
        <!-- svelte-ignore a11y_autofocus -->
        <input autofocus bind:value={newBranch} placeholder="New branch name, then Enter" spellcheck="false"
          onkeydown={(e) => {
            if (e.key === 'Escape') newBranch = null;
            else if (e.key === 'Enter' && newBranch?.trim()) branch({ type: 'create', branch: newBranch.trim() });
          }} />
      {/if}
    {/if}
      </div>
      <button class="icon-btn" title="Refresh" onclick={refresh} disabled={refreshing}><Icon name="refresh" size={14} /></button>
    </div>
    <div class="git-actions">
    <button class="small" disabled={!!busy} title="Fetch" onclick={() => op('Fetching…', { type: 'fetch' })}>Fetch</button>
    <button class="small" disabled={!!busy || !info?.upstream} title="Pull" onclick={() => op('Pulling…', { type: 'pull' })}>Pull{info?.behind ? ` ↓${info.behind}` : ''}</button>
    <button class="small" disabled={!!busy} title={info?.upstream ? 'Push' : 'Publish this branch to origin'} onclick={push}>{info?.upstream === false ? 'Publish' : 'Push'}{info?.ahead ? ` ↑${info.ahead}` : ''}</button>
    </div>
    <div class="commitbox">
    <textarea bind:value={message} rows="3" placeholder="Message (Ctrl+Enter to commit)" spellcheck="false" aria-label="Commit message"
      onkeydown={(e) => e.key === 'Enter' && e.ctrlKey && commit()}></textarea>
    <div class="crow">
      <button class="primary" disabled={!!busy || (!amend && (!message.trim() || !changes?.length))} onclick={commit}>
        {amend ? 'Amend last commit' : staged.length || !unstaged.length ? 'Commit' : 'Commit All'}
      </button>
      <button class="small" disabled={!!busy || !changes?.length} title="Uses this session's model" onclick={generate}>Generate message</button>
    </div>
    <div class="crow">
      <label><input type="checkbox" bind:checked={amend} /> Amend</label>
      <span class="sp"></span>
      <button class="small" disabled={!!busy || !changes?.length} onclick={() => op('Stashing…', { type: 'stash' })}>Stash</button>
      <button class="small" disabled={!!busy || !info?.stashes} onclick={() => op('Restoring stash…', { type: 'stashPop' })}>Pop stash{info?.stashes ? ` (${info.stashes})` : ''}</button>
    </div>
    {#if busy}<small class="muted">{busy}</small>{/if}
    {#if error}<small class="ssherr">{error}</small>{/if}
  </div>
    <div class="tree">
    {#if refreshing}<p class="muted pad">Loading…</p>{:else if !changes}<p class="muted pad">Loading…</p>{:else if !changes.length}<p class="muted pad">Working tree clean.</p>{/if}
    {#each groups as g}
      {#if g.items.length}
        <div class="ghead2">
          <span>{g.title} ({g.items.length})</span>
          <span class="sp"></span>
          {#if g.staged}
            <button disabled={!!busy} title="Unstage all" onclick={() => op('Unstaging…', { type: 'unstage', paths: [] })}>−</button>
          {:else}
            <button class:danger={confirming === 'all'} disabled={!!busy} title="Discard all changes" onclick={() => discard('all', g.items)}>{confirming === 'all' ? 'Discard all?' : '↶'}</button>
            <button disabled={!!busy} title="Stage all" onclick={() => op('Staging…', { type: 'stage', paths: [] })}>+</button>
          {/if}
        </div>
        {#each g.items as c (c.path)}
          {@const letter = g.staged ? c.status : c.work}
          <div class="trow2" class:sel={selected?.change.path === c.path && selected.staged === g.staged}>
            <button class="tnode" title={c.oldPath ? `${c.oldPath} → ${c.path}` : c.path}
              onclick={() => select(c, g.staged)}>
              <span class="st st-{letter === '?' ? 'new' : letter}">{letter === '?' ? 'U' : letter === 'U' ? '!' : letter}</span>
              <span class="fname">{c.path.slice(c.path.lastIndexOf('/') + 1)}</span>
              <span class="fdir trunc">{c.path.includes('/') ? c.path.slice(0, c.path.lastIndexOf('/')) : ''}</span>
            </button>
            {#if g.staged}
              <button class="tact" disabled={!!busy} title="Unstage" onclick={() => op('Unstaging…', { type: 'unstage', paths: paths([c]) })}>−</button>
            {:else}
              {#if c.work !== 'U'}
                <button class="tact" class:danger={confirming === c.path} disabled={!!busy} title="Discard changes" onclick={() => discard(c.path, [c])}>{confirming === c.path ? 'Discard?' : '↶'}</button>
              {/if}
              <button class="tact" disabled={!!busy} title="Stage" onclick={() => op('Staging…', { type: 'stage', paths: [c.path] })}>+</button>
            {/if}
          </div>
        {/each}
      {/if}
    {/each}
    </div>
  </div>
  <div class="changes-main">
    {#if selected}
      {@const letter = selected.staged ? selected.change.status : selected.change.work}
      <div class="phead">
        <span class="st st-{letter === '?' ? 'new' : letter}">{letter === '?' ? 'U' : letter === 'U' ? '!' : letter}</span>
        <span class="trunc ppath" title={selected.change.path}>{selected.change.path}</span>
        {#if selected.staged}<span class="staged">Staged</span>{/if}
        <button class="icon-btn" title="Refresh" onclick={refresh} disabled={refreshing}><Icon name="refresh" size={14} /></button>
      </div>
      {#if diffLoading}
        <div class="edempty muted"><span class="spin"></span><p>Loading diff…</p></div>
      {:else}
        <DiffText text={selected.text || 'No textual changes.'} />
      {/if}
    {:else}
      <div class="edempty muted">
        <Icon name="diff" size={34} />
        <p>Select a changed file</p>
      </div>
    {/if}
  </div>
</div>

{#if sshDialog}
  <SshUnlockDialog
    {folder}
    message={sshDialog.message}
    onclose={() => (sshDialog = null)}
    onunlock={unlockAndPush}
    onretry={retryPush}
  />
{/if}
