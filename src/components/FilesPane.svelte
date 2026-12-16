<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errText } from '../lib/api';
  import { editor } from '../lib/editor.svelte';
  import { searchFiles } from '../lib/search';
  import { store } from '../lib/store.svelte';
  import type { DirEntry } from '../lib/types';
  import Icon from './Icon.svelte';
  import QuickOpen from './QuickOpen.svelte';

  let { folder }: { folder: string } = $props();

  let children = $state.raw<Record<string, DirEntry[]>>({});
  let expanded = $state<Record<string, boolean>>({});
  /** Path yang tombol hapusnya / tab yang tombol tutupnya sedang minta konfirmasi. */
  let confirming = $state('');
  /** Folder tujuan file baru (yang terakhir diklik) dan isian namanya. */
  let target = $state('');
  let creating = $state<{ dir: boolean; name: string } | null>(null);
  const tabs = $derived(editor.list(folder));
  const tab = $derived(tabs.find((t) => t.path === editor.active[folder]));
  const base = (p: string) => p.slice(p.lastIndexOf('/') + 1);
  let error = $state('');

  // ---- pencarian ----
  const PAGE = 100;
  let query = $state('');
  let shown = $state(PAGE);
  let sel = $state(0);
  const all = $derived(store.files[folder] ?? []);
  const lowered = $derived(all.map((f) => f.toLowerCase()));
  const hits = $derived(query.trim() ? searchFiles(all, lowered, query.trim()) : []);
  $effect(() => { hits; shown = PAGE; sel = 0; });

  function ask(key: string) {
    confirming = key;
    setTimeout(() => confirming === key && (confirming = ''), 3000);
  }

  function closeTab(path: string, dirty: boolean) {
    if (dirty && confirming !== `tab:${path}`) return ask(`tab:${path}`);
    editor.close(folder, path);
  }

  async function create() {
    const name = creating?.name.trim().replace(/^\/+|\/+$/g, '');
    if (!creating || !name) return;
    const path = target ? `${target}/${name}` : name;
    const isDir = creating.dir;
    try {
      await api.createPath(folder, path, isDir);
      creating = null;
      error = '';
      // buka semua folder di atasnya supaya hasilnya kelihatan
      const parts = path.split('/');
      for (let i = 1; i < parts.length + (isDir ? 1 : 0); i++) expanded[parts.slice(0, i).join('/')] = true;
      refresh();
      if (!isDir) await editor.open(folder, path);
    } catch (e) {
      error = errText(e);
    }
  }

  let renaming = $state<{ path: string; name: string } | null>(null);
  const parentOf = (p: string) => p.slice(0, Math.max(p.lastIndexOf('/'), 0));
  const startRename = (e: DirEntry) => (renaming = { path: e.path, name: e.name });

  async function rename() {
    const current = renaming;
    const name = current?.name.trim().replace(/^\/+|\/+$/g, '');
    renaming = null;
    if (!current || !name) return;
    const from = current.path;
    const to = parentOf(from) ? `${parentOf(from)}/${name}` : name;
    if (to === from) return;
    try {
      await api.renamePath(folder, from, to);
      editor.rename(folder, from, to);
      const moved = (p: string) => (p === from || p.startsWith(`${from}/`) ? to + p.slice(from.length) : p);
      expanded = Object.fromEntries(Object.entries(expanded).map(([p, v]) => [moved(p), v]));
      children = {};
      target = moved(target);
      refresh();
    } catch (err) {
      error = errText(err);
    }
  }

  async function remove(e: DirEntry) {
    if (confirming !== e.path) return ask(e.path);
    confirming = '';
    try {
      await api.deletePath(folder, e.path);
      editor.close(folder, e.path);
      if (target === e.path || target.startsWith(`${e.path}/`)) target = '';
      refresh();
    } catch (err) {
      error = errText(err);
    }
  }

  // ---- menu klik kanan (hanya di explorer) ----
  let menu = $state<{ x: number; y: number; entry: DirEntry | null } | null>(null);

  function openMenu(e: MouseEvent) {
    const el = e.target as HTMLElement;
    if (el.closest('input')) return; // biarkan menu bawaan untuk salin/tempel
    e.preventDefault();
    const path = el.closest<HTMLElement>('[data-path]')?.dataset.path;
    const entry = rows.find((r) => r.e.path === path)?.e ?? null;
    confirming = '';
    target = !entry ? '' : entry.dir ? entry.path : parentOf(entry.path);
    menu = { x: Math.min(e.clientX, window.innerWidth - 180), y: Math.min(e.clientY, window.innerHeight - 160), entry };
  }

  function choose(action: () => void) {
    menu = null;
    action();
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Escape') query = '';
    else if (e.key === 'ArrowDown' && hits.length) { e.preventDefault(); sel = Math.min(sel + 1, hits.length - 1); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); sel = Math.max(sel - 1, 0); }
    else if (e.key === 'Enter' && hits[sel]) editor.open(folder, hits[sel]);
    else return;
    if (sel >= shown - 5) shown += PAGE;
    requestAnimationFrame(() => document.querySelector('.fhit.sel')?.scrollIntoView({ block: 'nearest' }));
  }

  function onScroll(e: Event) {
    const el = e.currentTarget as HTMLElement;
    if (el.scrollTop + el.clientHeight > el.scrollHeight - 80 && shown < hits.length) shown += PAGE;
  }

  async function load(path: string) {
    try {
      children = { ...children, [path]: await api.listDir(folder, path) };
    } catch (e) {
      error = errText(e);
    }
  }

  async function click(e: DirEntry) {
    target = e.dir ? e.path : parentOf(e.path);
    if (e.dir) {
      expanded[e.path] = !expanded[e.path];
      if (expanded[e.path] && !children[e.path]) await load(e.path);
      return;
    }
    await editor.open(folder, e.path);
  }

  function refresh() {
    error = '';
    load('');
    store.loadFiles(folder, true);
    for (const p of Object.keys(expanded)) if (expanded[p]) load(p);
  }

  onMount(() => {
    load('');
    store.loadFiles(folder, true); // daftar lengkap untuk pencarian
  });

  $effect(() => {
    if (!store.busy) void editor.sync(folder);
  });
  $effect(() => () => (editor.quick = false));

  // Daftar datar dari pohon yang sedang terbuka.
  const rows = $derived.by(() => {
    const out: { e: DirEntry; depth: number }[] = [];
    const walk = (path: string, depth: number) => {
      for (const e of children[path] ?? []) {
        out.push({ e, depth });
        if (e.dir && expanded[e.path]) walk(e.path, depth + 1);
      }
    };
    walk('', 0);
    return out;
  });
</script>

{#if editor.quick}<QuickOpen {folder} />{/if}
<svelte:window onclick={() => (menu = null)} onkeydown={(e) => e.key === 'Escape' && (menu = null)} onblur={() => (menu = null)} />
{#if menu}
  {@const entry = menu.entry}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions, a11y_interactive_supports_focus -->
  <div class="ctx" role="menu" style:left="{menu.x}px" style:top="{menu.y}px" onclick={(e) => e.stopPropagation()} oncontextmenu={(e) => e.preventDefault()}>
    <button role="menuitem" onclick={() => choose(() => (creating = { dir: false, name: '' }))}>New File</button>
    <button role="menuitem" onclick={() => choose(() => (creating = { dir: true, name: '' }))}>New Folder</button>
    {#if entry}
      <hr />
      <button role="menuitem" onclick={() => choose(() => startRename(entry))}>Rename <small>F2</small></button>
      <button role="menuitem" class:danger={confirming === entry.path} onclick={() => { if (confirming === entry.path) menu = null; remove(entry); }}>
        {confirming === entry.path ? 'Confirm delete?' : 'Delete'}
      </button>
    {/if}
  </div>
{/if}
<div class="ide">
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="explorer" oncontextmenu={openMenu}>
  <div class="phead">
    <span class="trunc ppath" title={folder}>{folder.split(/[\\/]/).filter(Boolean).pop()}</span>
    <button class="icon-btn" title="New file in the selected folder" onclick={() => (creating = { dir: false, name: '' })}><Icon name="newfile" size={14} /></button>
    <button class="icon-btn" title="New folder in the selected folder" onclick={() => (creating = { dir: true, name: '' })}><Icon name="newfolder" size={14} /></button>
    <button class="icon-btn" title="Refresh" onclick={refresh}><Icon name="refresh" size={14} /></button>
  </div>
  {#if creating}
    <div class="fsearch">
      <span class="muted trunc">{target || '.'}/</span>
      <!-- svelte-ignore a11y_autofocus -->
      <input autofocus bind:value={creating.name} placeholder={creating.dir ? 'folder name, then Enter' : 'file name, then Enter'} spellcheck="false" aria-label="New name"
        onkeydown={(e) => { if (e.key === 'Enter') create(); else if (e.key === 'Escape') creating = null; }} />
      <button class="icon-btn" title="Cancel" onclick={() => (creating = null)}><Icon name="x" size={12} /></button>
    </div>
  {/if}
  <div class="fsearch">
    <Icon name="search" size={13} />
    <input bind:value={query} onkeydown={onKey} placeholder="Search files" spellcheck="false" aria-label="Search files" />
    {#if query}<span class="muted">{hits.length.toLocaleString()}</span>
      <button class="icon-btn" title="Clear search" onclick={() => (query = '')}><Icon name="x" size={12} /></button>{/if}
  </div>
  {#if error}<p class="muted pad">{error}</p>{/if}
  {#if query.trim()}
  <div class="tree" onscroll={onScroll}>
    {#each hits.slice(0, shown) as f, i (f)}
      <button class="tnode fhit" class:sel={i === sel} onclick={() => { sel = i; editor.open(folder, f); }} title={f}>
        <Icon name="file" size={13} />
        <span class="fname">{f.slice(f.lastIndexOf('/') + 1)}</span>
        <span class="fdir trunc">{f.includes('/') ? f.slice(0, f.lastIndexOf('/')) : ''}</span>
      </button>
    {:else}
      <p class="muted pad">No files match.</p>
    {/each}
  </div>
  {:else}
  <div class="tree">
    {#each rows as { e, depth } (e.path)}
      {#if renaming?.path === e.path}
        <div class="fsearch" style:padding-left="{8 + depth * 14}px">
          <!-- svelte-ignore a11y_autofocus -->
          <input autofocus bind:value={renaming.name} spellcheck="false" aria-label="Rename" onblur={() => (renaming = null)}
            onfocus={(ev) => ev.currentTarget.setSelectionRange(0, e.dir || e.name.lastIndexOf('.') < 1 ? e.name.length : e.name.lastIndexOf('.'))}
            onkeydown={(ev) => { if (ev.key === 'Enter') rename(); else if (ev.key === 'Escape') renaming = null; }} />
        </div>
      {:else}
        <div class="trow2" data-path={e.path}>
          <button class="tnode" style:padding-left="{8 + depth * 14}px" onclick={() => click(e)} onkeydown={(ev) => ev.key === 'F2' && startRename(e)} title={e.path}>
            <span class="twist" class:open={expanded[e.path]}>{#if e.dir}<Icon name="right" size={12} />{/if}</span>
            <Icon name={e.dir ? 'folder' : 'file'} size={13} />
            <span class="trunc">{e.name}</span>
          </button>
          <button class="tact" title="Rename (F2)" onclick={() => startRename(e)}><Icon name="pencil" size={12} /></button>
          <button class="tact" class:danger={confirming === e.path} title={folder.startsWith('ssh://') ? 'Delete permanently' : 'Move to Recycle Bin'} onclick={() => remove(e)}>
            {#if confirming === e.path}Delete?{:else}<Icon name="trash" size={12} />{/if}
          </button>
        </div>
      {/if}
    {/each}
  </div>
  {/if}
</div>
<div class="edarea">
  <div class="etabs">
    {#each tabs as t (t.path)}
      <span class="etab" class:on={t === tab}>
        <button title={t.path} onclick={() => (editor.active[folder] = t.path)}>{base(t.path)}</button>
        <button class="eclose" class:danger={confirming === `tab:${t.path}`} title={t.dirty ? 'Unsaved changes' : 'Close'} onclick={() => closeTab(t.path, t.dirty)}>
          {#if confirming === `tab:${t.path}`}Discard?{:else if t.dirty}●{:else}<Icon name="x" size={11} />{/if}
        </button>
      </span>
    {/each}
  </div>
  {#if editor.error}<p class="muted pad">{editor.error}</p>{/if}
  {#if tab}
    <div class="phead">
      <span class="trunc ppath" title={tab.path}>{tab.path}</span>
      <button class="small" disabled={!tab.dirty} title="Ctrl+S" onclick={() => tab && editor.save(folder, tab)}>Save</button>
      <button class="small" onclick={() => tab && store.tagFile(tab.path)}>Add to chat</button>
    </div>
    {#if tab.conflict}
      <div class="phead">
        <span class="ppath">This file changed on disk since you opened it.</span>
        <button class="small danger" onclick={() => tab && editor.save(folder, tab, true)}>Overwrite</button>
        <button class="small" onclick={() => tab && editor.revert(folder, tab)}>Reload</button>
      </div>
    {/if}
    {#await import('./CodeEditor.svelte') then { default: CodeEditor }}
      {#key `${tab.path}:${tab.version}`}<CodeEditor {folder} {tab} />{/key}
    {/await}
  {:else}
    <div class="edempty muted">
      <Icon name="files" size={34} />
      <p>Open a file from the explorer</p>
      <small>Ctrl+E go to file · Ctrl+S save · Ctrl+W close · F2 rename</small>
    </div>
  {/if}
</div>
</div>
