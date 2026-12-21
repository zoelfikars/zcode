<script lang="ts">
  import { tick } from 'svelte';
  import { expandCommand, matchCommands, type Command } from '../lib/commands';
  import { api } from '../lib/api';
  import { searchFiles } from '../lib/search';
  import { store } from '../lib/store.svelte';
  import type { CustomCommand } from '../lib/types';
  import ContextBar from './ContextBar.svelte';
  import Icon from './Icon.svelte';
  import ModeChip from './ModeChip.svelte';
  import ModelPicker from './ModelPicker.svelte';

  const PAGE = 60; // item yang dirender per "halaman"; sisanya muncul saat daftar di-scroll

  let ta: HTMLTextAreaElement | undefined = $state();
  let listEl: HTMLDivElement | undefined = $state();
  let caret = $state(0);
  let sel = $state(0);
  let shown = $state(PAGE);
  let dismissed = $state(false);

  const a = $derived(store.active);
  const ready = $derived(!!(a?.providerId && a?.model));
  const blocked = $derived(!!store.pending);
  const planning = $derived(a?.permission === 'plan');
  const hasFolder = $derived(a?.kind === 'project' && !!a.folder);
  const base = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

  // Fokus ke input setiap ganti sesi; muat daftar file untuk @tag.
  $effect(() => {
    store.activeId;
    ta?.focus();
    if (hasFolder && a) store.loadFiles(a.folder);
  });
  $effect(() => { store.input; grow(); });
  $effect(() => {
    if (!store.focusTick) return;
    tick().then(() => {
      if (!ta) return;
      grow();
      ta.focus();
      ta.setSelectionRange(ta.value.length, ta.value.length);
      ta.scrollTop = ta.scrollHeight;
      caret = ta.value.length;
    });
  });

  function grow() {
    if (!ta) return;
    ta.style.height = 'auto';
    ta.style.height = Math.min(ta.scrollHeight, 220) + 'px';
  }

  // ---- @file ----
  const fileToken = $derived.by(() => {
    if (!hasFolder) return null;
    const m = /(^|\s)@([^\s"]*)$/.exec(store.input.slice(0, caret));
    return m ? { start: caret - m[2].length - 1, query: m[2].toLowerCase() } : null;
  });

  // Versi huruf kecil dihitung sekali per daftar file, bukan di setiap ketikan.
  const lowered = $derived(a ? (store.files[a.folder] ?? []).map((f) => f.toLowerCase()) : []);

  const fileMatches = $derived.by((): string[] => {
    if (!fileToken || !a) return [];
    const list = store.files[a.folder] ?? [];
    return searchFiles(list, lowered, fileToken.query);
  });

  // ---- /command ----
  const cmdToken = $derived(/^\/(\S*)$/.exec(store.input));
  // Command dari file .md: dibaca ulang setiap kali user mulai mengetik "/", jadi file baru langsung muncul.
  let custom = $state.raw<CustomCommand[]>([]);
  const slash = $derived(store.input.startsWith('/'));
  const commandFolder = $derived(a?.kind === 'project' ? a.folder || null : null);
  $effect(() => {
    slash;
    const folder = commandFolder;
    api.listCommands(folder).then((list) => { if (folder === commandFolder) custom = list; }).catch(() => (custom = []));
  });
  const cmdMatches = $derived<Command[]>(cmdToken && a ? matchCommands(cmdToken[1], a.kind, custom) : []);


  const mode = $derived<'cmd' | 'file' | null>(dismissed ? null : cmdMatches.length ? 'cmd' : fileMatches.length ? 'file' : null);
  const count = $derived(mode === 'cmd' ? cmdMatches.length : fileMatches.length);

  // Query berubah -> kembali ke atas daftar.
  $effect(() => { fileMatches; cmdMatches; sel = 0; shown = PAGE; if (listEl) listEl.scrollTop = 0; });

  // Jaga item terpilih tetap terlihat; render lebih banyak kalau panah bawah mendekati ujung.
  $effect(() => {
    if (sel >= shown - 5) shown = Math.min(count, sel + PAGE);
    tick().then(() => listEl?.querySelector('.sel')?.scrollIntoView({ block: 'nearest' }));
  });

  function onListScroll() {
    if (!listEl) return;
    if (listEl.scrollTop + listEl.clientHeight > listEl.scrollHeight - 80 && shown < count) shown = Math.min(count, shown + PAGE);
  }

  const tagText = (f: string) => (/\s/.test(f) ? `@"${f}"` : `@${f}`);

  async function insert(f: string) {
    if (!fileToken) return;
    const v = store.input;
    const next = v.slice(0, fileToken.start) + tagText(f) + ' ' + v.slice(caret);
    const pos = fileToken.start + tagText(f).length + 1;
    store.input = next;
    await tick();
    ta?.focus();
    ta?.setSelectionRange(pos, pos);
    caret = pos;
  }

  async function runCommand(c: Command) {
    // Command dari file hanya diisikan dulu, supaya argumennya bisa ditambahkan sebelum dikirim.
    store.input = c.custom ? `/${c.name} ` : '';
    if (c.custom) caret = store.input.length;
    await c.run();
    ta?.focus();
  }

  async function attach() {
    const tags = await store.pickFiles();
    if (!tags.length) return;
    const v = store.input;
    store.input = v + (v && !/\s$/.test(v) ? ' ' : '') + tags.map(tagText).join(' ') + ' ';
    await tick();
    ta?.focus();
  }

  function choose(i: number) {
    if (mode === 'cmd') runCommand(cmdMatches[i]);
    else if (mode === 'file') insert(fileMatches[i]);
  }

  function onKey(e: KeyboardEvent) {
    if (mode && count) {
      if (e.key === 'ArrowDown') { e.preventDefault(); sel = (sel + 1) % count; return; }
      if (e.key === 'ArrowUp') { e.preventDefault(); sel = (sel - 1 + count) % count; return; }
      if ((e.key === 'Enter' || e.key === 'Tab') && !e.isComposing) { e.preventDefault(); choose(sel); return; }
      if (e.key === 'Escape') { e.preventDefault(); dismissed = true; return; }
    }
    // saran pesan berikutnya (placeholder): Tab atau panah kanan mengisinya ke kotak pesan
    if ((e.key === 'Tab' || e.key === 'ArrowRight') && !e.shiftKey && !e.ctrlKey && !e.altKey && !e.metaKey && !e.isComposing && store.acceptSuggestion()) {
      e.preventDefault();
      void tick().then(() => ta?.setSelectionRange(store.input.length, store.input.length));
      return;
    }
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); send(e.ctrlKey || e.metaKey); }
  }

  function onPaste(e: ClipboardEvent) {
    const files = [...(e.clipboardData?.files ?? [])];
    if (!files.length) return; // teks biasa: biarkan textarea yang menangani
    // Menyalin sel/teks dari aplikasi lain sering ikut membawa gambar tiruannya; utamakan teksnya.
    if (e.clipboardData!.getData('text/plain') && files.every((f) => f.type.startsWith('image/'))) return;
    e.preventDefault();
    void store.addFiles(files);
  }

  let dragging = $state(false);
  const hasFiles = (e: DragEvent) => !!e.dataTransfer?.types.includes('Files');

  function onDrop(e: DragEvent) {
    dragging = false;
    if (!hasFiles(e)) return;
    e.preventDefault();
    void store.addFiles([...e.dataTransfer!.files]);
  }

  function send(steer = false) {
    const t = store.input.trim();
    if (!t && !store.pasted.length) return;
    // "/nama" yang persis cocok dengan satu command dijalankan, bukan dikirim ke model.
    const m = /^\/(\S+)(?:\s+([\s\S]*))?$/.exec(t);
    const cmd = m && a ? matchCommands(m[1], a.kind, custom).find((c) => c.name === m[1].toLowerCase()) : undefined;
    if (cmd && !cmd.custom && !m![2]) return void runCommand(cmd);
    if (store.busy) return void (steer ? store.steer() : store.enqueue());
    if (!ready) return;
    if (cmd?.custom) store.input = expandCommand(cmd.custom.body, m![2] ?? '');
    store.submit();
  }

  function track() {
    caret = ta?.selectionStart ?? 0;
    dismissed = false;
  }
</script>

{#if a}
  <footer class="composer">
    <div class="col">
      {#if mode}
        <div class="mention" role="listbox" bind:this={listEl} onscroll={onListScroll}>
          {#if mode === 'cmd'}
            {#each cmdMatches as c, i (c.name)}
              <!-- svelte-ignore a11y_click_events_have_key_events -->
              <div class="mopt cmd" class:sel={i === sel} role="option" aria-selected={i === sel} tabindex="-1"
                onmousedown={(e) => { e.preventDefault(); runCommand(c); }} onmouseenter={() => (sel = i)}>
                <span class="mname">/{c.name}</span>
                <span class="mdesc">{c.description}</span>
                {#if c.custom}<span class="mscope">{c.custom.scope}</span>{/if}
              </div>
            {/each}
          {:else}
            {#each fileMatches.slice(0, shown) as f, i (f)}
              <!-- svelte-ignore a11y_click_events_have_key_events -->
              <div class="mopt" class:sel={i === sel} role="option" aria-selected={i === sel} tabindex="-1"
                onmousedown={(e) => { e.preventDefault(); insert(f); }} onmouseenter={() => (sel = i)}>
                <Icon name="file" size={13} />
                <span class="mname">{base(f)}</span>
                <span class="mpath trunc">{f.includes('/') ? f.slice(0, f.lastIndexOf('/')) : ''}</span>
              </div>
            {/each}
            <div class="mcount">{fileMatches.length.toLocaleString()} file{fileMatches.length === 1 ? '' : 's'}</div>
          {/if}
        </div>
      {/if}

      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="cbox" class:dragging ondrop={onDrop}
        ondragover={(e) => { if (hasFiles(e)) { e.preventDefault(); dragging = true; } }}
        ondragleave={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node)) dragging = false; }}>
        {#if store.queue.length}
          <div class="chips">
            {#each store.queue as q, i}
              <span class="pchip" title="Queued: sent after the current turn"><span class="trunc">Queued · {q.text || q.pasted[0]?.name}</span>
                <button aria-label="Remove queued message" onclick={() => store.unqueue(i)}>✕</button></span>
            {/each}
          </div>
        {/if}
        {#if store.pasted.length}
          <div class="chips">
            {#each store.pasted as p, i}
              <span class="pchip" title={p.name}>
                {#if p.type === 'image'}<img src="data:{p.mediaType};base64,{p.data}" alt={p.name} />
                {:else}<Icon name="file" size={13} /> <span class="trunc">{p.name}</span>{/if}
                <button aria-label="Remove {p.name}" onclick={() => store.removePasted(i)}>✕</button>
              </span>
            {/each}
          </div>
        {/if}
        <textarea bind:this={ta} bind:value={store.input} onpaste={onPaste} oninput={track} onkeydown={onKey} onkeyup={track} onclick={track} rows="1"
          placeholder={!ready ? 'Select a model to start'
            : blocked ? 'Waiting for your permission…'
            : store.busy ? 'Working… Enter queues the message, Ctrl+Enter steers the agent at its next step'
            : store.suggestion ? store.suggestion
            : planning ? 'Plan mode — the agent will not change anything…'
            : a.kind === 'chat' ? 'Message…  (/ for commands)'
            : hasFolder ? 'Ask about this project…  (@ to tag a file, / for commands)'
            : 'Ask anything — you will pick a project folder when you send'}></textarea>
        <div class="cfoot">
          {#if hasFolder}
            <button class="icon-btn" title="Attach a file from the project" onclick={attach}><Icon name="paperclip" size={16} /></button>
          {:else if a.kind === 'chat'}
            <button class="icon-btn" title="Attach files" onclick={() => store.pickAttachments(false)}><Icon name="paperclip" size={16} /></button>
            <button class="icon-btn" title="Attach a folder" onclick={() => store.pickAttachments(true)}><Icon name="folder" size={16} /></button>
          {/if}
          <span class="sp"></span>
          {#if store.busy}
            <button class="send stop" onclick={() => store.stop()} title="Stop"><Icon name="stop" size={14} /></button>
          {:else}
            <button class="send" onclick={() => send()} disabled={(!store.input.trim() && !store.pasted.length) || !ready} title="Send"><Icon name="up" size={16} /></button>
          {/if}
        </div>
      </div>

      <div class="cmeta">
        {#if a.kind === 'project'}
          <button class="chip" title={a.folder || 'Select the project folder'} onclick={() => store.chooseFolder()} disabled={store.busy}>
            <Icon name="folder" size={14} /> {a.folder ? base(a.folder) : 'Select folder'}
          </button>
          <button class="chip" title="Work in a folder on a server over SSH" onclick={() => (store.folderPrompt = true)} disabled={store.busy}>SSH</button>
          {#if store.branch}<span class="chip static" title="Current git branch"><Icon name="branch" size={14} /> {store.branch}</span>{/if}
          {#if store.toolsEnabled || planning}<ModeChip />{/if}
        {:else}
          <span class="chip static"><Icon name="chat" size={14} /> Chat</span>
        {/if}
        <span class="sp"></span>
        <ModelPicker />
        <ContextBar />
      </div>
    </div>
  </footer>
{/if}
