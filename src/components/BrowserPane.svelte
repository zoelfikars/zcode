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
      return u.href;
    } catch {
      return null;
    }
  }

  function go(e: SubmitEvent) {
    e.preventDefault();
    const next = normalize(tab.address);
    if (!next) { store.error = 'Enter an http(s) address'; return; }
    tab.url = tab.address = next;
    browser.save();
    browser.run(tab.id, { type: 'go', url: next });
  }

  let view: HTMLDivElement | undefined = $state();

  // WebView asli digambar di atas HTML: ikuti posisi kotaknya, dan sembunyikan kalau ada yang menimpa.
  $effect(() => {
    const id = tab.id, url = tab.url, el = view;
    if (!el || !url || hidden) return;
    let sent = '';
    const place = () => {
      const r = el.getBoundingClientRect();
      const clear = r.width > 0 && r.height > 0 && !el.closest('.dragging') &&
        [[0.5, 0.5], [0.02, 0.02], [0.98, 0.02], [0.02, 0.98], [0.98, 0.98]]
          .every(([x, y]) => document.elementFromPoint(r.x + r.width * x, r.y + r.height * y) === el);
      const rect = clear ? [r.x, r.y, r.width, r.height] : null;
      if (String(rect) !== sent) {
        sent = String(rect);
        browser.run(id, { type: 'place', url, rect });
      }
    };
    const watch = new ResizeObserver(place);
    watch.observe(el);
    const timer = setInterval(place, 200);
    return () => {
      watch.disconnect();
      clearInterval(timer);
      browser.run(id, { type: 'place', url, rect: null });
    };
  });
</script>

<div class="browser" class:hidden>
  <div class="itabs">
    {#each browser.visible as t (t.id)}
      <div class="itab" class:on={t.id === tab.id}>
        <button class="ilabel" title={t.url} onclick={() => (browser.activeId = t.id)}>{t.title}</button>
        <button class="iclose" title="Close tab" onclick={() => browser.close(t.id)}><Icon name="x" size={11} /></button>
      </div>
    {/each}
    <button class="icon-btn" title="New tab" onclick={() => browser.add()}><Icon name="plus" size={14} /></button>
  </div>
  <form class="phead" onsubmit={go}>
    <button type="button" class="icon-btn" title="Back" disabled={!tab.url} onclick={() => browser.run(tab.id, { type: 'back' })}><Icon name="back" size={14} /></button>
    <button type="button" class="icon-btn" title="Forward" disabled={!tab.url} onclick={() => browser.run(tab.id, { type: 'forward' })}><Icon name="right" size={14} /></button>
    <button type="button" class="icon-btn" title="Reload" disabled={!tab.url} onclick={() => browser.run(tab.id, { type: 'reload' })}><Icon name="refresh" size={14} /></button>
    <input class="addr" bind:value={tab.address} placeholder="localhost:3000 or example.com" spellcheck="false" aria-label="Address" />
    <button type="button" class="icon-btn" title="Open in your default browser" disabled={!tab.url}
      onclick={() => openUrl(tab.url).catch((e) => store.fail(e))}><Icon name="external" size={14} /></button>
  </form>
  {#if tab.url}
    <div class="bview" bind:this={view}></div>
  {:else}
    <div class="pempty"><p class="muted">Enter an address, e.g. your dev server port.</p></div>
  {/if}
</div>
