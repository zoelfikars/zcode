<script lang="ts">
  import { store } from '../lib/store.svelte';

  let open = $state(false);
  let win = $state('');

  const fmt = (n: number) => (n >= 1_000_000 ? (n / 1e6).toFixed(1) + 'M' : n >= 1000 ? (n / 1000).toFixed(1) + 'k' : String(n));
  const ctx = $derived(store.ctx);
  const pct = $derived(ctx ? Math.min(100, (ctx.used / ctx.window) * 100) : 0);
  const level = $derived(pct > 90 ? 'hot' : pct > 70 ? 'warm' : 'ok');
  const model = $derived(store.active?.providerId && store.active?.model
    ? store.models[store.active.providerId]?.find((m) => m.id === store.active!.model) : undefined);

  function saveWindow() {
    const n = Number(win.replace(/[^\d]/g, ''));
    if (n >= 1000) store.setWindow(n);
    win = '';
  }
</script>

{#if ctx}
  <div class="ctx">
    <button class="ctx-btn" onclick={() => (open = !open)} title="Context usage">
      <span class="bar"><span class="fill {level}" style="width:{pct}%"></span></span>
      <span class="ctx-num">{ctx.exact ? '' : '~'}{fmt(ctx.used)} / {fmt(ctx.window)} · {pct.toFixed(0)}%</span>
    </button>
    {#if open}
      <div class="pop ctx-pop">
        <div class="row"><span>System prompt</span><b>~{fmt(ctx.systemTokens)}</b></div>
        <div class="row"><span>Instruction files</span><b>~{fmt(ctx.instructionTokens)}</b></div>
        {#each ctx.instructions as f}
          <div class="row sub" title={f.path}><span>{f.scope} · {f.path.split(/[\\/]/).slice(-2).join('/')}</span><b>~{fmt(f.tokens)}</b></div>
        {/each}
        {#if ctx.toolTokens}<div class="row"><span>Tool definitions</span><b>~{fmt(ctx.toolTokens)}</b></div>{/if}
        <div class="row"><span>Messages</span><b>~{fmt(ctx.messageTokens)}</b></div>
        <div class="row total"><span>{ctx.exact ? 'Used (from API usage)' : 'Used (estimate)'}</span><b>{fmt(ctx.used)}</b></div>
        <div class="row"><span>Free</span><b>{fmt(Math.max(0, ctx.window - ctx.used))}</b></div>
        {#if model}
          <div class="win">
            <span>Window · {model.contextSource}</span>
            <input placeholder={String(model.contextWindow)} bind:value={win} onkeydown={(e) => e.key === 'Enter' && saveWindow()} />
            <button onclick={saveWindow}>Set</button>
          </div>
        {/if}
      </div>
    {/if}
  </div>
{/if}
