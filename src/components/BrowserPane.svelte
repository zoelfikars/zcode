<script lang="ts">
  import { openUrl } from '@tauri-apps/plugin-opener';
  import { browser } from '../lib/browser.svelte';
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';

  let { hidden }: { hidden: boolean } = $props();

  const tab = $derived(browser.active);

  function normalize(raw: string): string | null {
    let s = raw.trim();
    if (!s) return null;
    if (/^\d{2,5}$/.test(s)) s = `localhost:${s}`;
    if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(s)) {
      s = (/^(localhost|127\.|0\.0\.0\.0|\[::1\])/i.test(s) ? 'http://' : 'https://') + s;
    }
    try {
      const u = new URL(s);
      if (u.protocol !== 'http:' && u.protocol !== 'https:') return null;
      // Halaman app sendiri tidak boleh di-frame: iframe se-origin bisa mengakses perintah backend.
      if (u.origin === location.origin) return null;
      return u.href;
    } catch {
      return null;
    }
  }

  function go(e: SubmitEvent) {
    e.preventDefault();
    const next = normalize(tab.address);
    if (!next) { store.error = 'Enter an http(s) address'; return; }
    tab.visit(next);
    browser.save();
  }

  function step(d: number) {
    tab.step(d);
    browser.save();
  }
</script>

<div class="browser" class:hidden>
  <div class="itabs">
    {#each browser.tabs as t (t.id)}
      <div class="itab" class:on={t.id === tab.id}>
        <button class="ilabel" title={t.url} onclick={() => (browser.activeId = t.id)}>{t.title}</button>
        <button class="iclose" title="Close tab" onclick={() => browser.close(t.id)}><Icon name="x" size={11} /></button>
      </div>
    {/each}
    <button class="icon-btn" title="New tab" onclick={() => browser.add()}><Icon name="plus" size={14} /></button>
  </div>
  <form class="phead" onsubmit={go}>
    <button type="button" class="icon-btn" title="Back" disabled={tab.pos <= 0} onclick={() => step(-1)}><Icon name="back" size={14} /></button>
    <button type="button" class="icon-btn" title="Forward" disabled={tab.pos >= tab.history.length - 1} onclick={() => step(1)}><Icon name="right" size={14} /></button>
    <button type="button" class="icon-btn" title="Reload" disabled={!tab.url} onclick={() => tab.reloads++}><Icon name="refresh" size={14} /></button>
    <input class="addr" bind:value={tab.address} placeholder="localhost:3000 or example.com" spellcheck="false" aria-label="Address" />
    <button type="button" class="icon-btn" title="Open in your default browser" disabled={!tab.url}
      onclick={() => openUrl(tab.url).catch((e) => store.fail(e))}><Icon name="external" size={14} /></button>
  </form>
  <!-- Semua tab tetap ter-mount supaya halamannya tidak dimuat ulang saat berpindah. -->
  {#each browser.tabs as t (t.id)}
    {#if t.url}
      {#key t.url + t.reloads}
        <iframe class:hidden={t.id !== tab.id} src={t.url} title={t.title}
          sandbox="allow-scripts allow-same-origin allow-forms allow-popups allow-modals"></iframe>
      {/key}
    {/if}
  {/each}
  {#if tab.url}
    <p class="bnote muted">Some sites refuse to be embedded — use ↗ to open them outside.</p>
  {:else}
    <div class="pempty"><p class="muted">Enter an address, e.g. your dev server port.</p></div>
  {/if}
</div>
