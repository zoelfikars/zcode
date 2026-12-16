<script lang="ts">
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';

  let open = $state(false);
  let win = $state('');

  const fmt = (n: number) => (n >= 1_000_000 ? (n / 1e6).toFixed(1) + 'M' : n >= 1000 ? (n / 1000).toFixed(1) + 'k' : String(n));
  const ctx = $derived(store.ctx);
  const pct = $derived(ctx ? Math.min(100, (ctx.used / ctx.window) * 100) : 0);
  const level = $derived(pct > 90 ? 'hot' : pct > 70 ? 'warm' : 'ok');
  const model = $derived(
    store.active?.providerId && store.active?.model
      ? store.models[store.active.providerId]?.find((m) => m.id === store.active!.model)
      : undefined,
  );
  const R = 7;
  const C = 2 * Math.PI * R;

  function saveWindow() {
    const n = Number(win.replace(/[^\d]/g, ''));
    if (n >= 1000) store.setWindow(n);
    win = '';
  }
  function compact() {
    open = false;
    store.compact();
  }
</script>

{#if ctx}
  <div class="anchor">   
    {#if open}
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
      <div class="shield" onclick={() => (open = false)}></div>
      <div class="pop up right ctx-pop">
        <div class="ctx-head"><b>{ctx.exact ? '' : '~'}{fmt(ctx.used)}</b> / {fmt(ctx.window)} tokens
          <span class="muted">· {ctx.exact ? 'from API usage' : 'estimate'}</span></div>
        <div class="bar"><span class="fill {level}" style="width:{pct}%"></span></div>
        <div class="row"><span>System prompt</span><b>~{fmt(ctx.systemTokens)}</b></div>
        <div class="row"><span>Instruction files</span><b>~{fmt(ctx.instructionTokens)}</b></div>
        {#each ctx.instructions as f}
          <div class="row sub" title={f.path}><span>{f.scope} · {f.path.split(/[\\/]/).slice(-2).join('/')}</span><b>~{fmt(f.tokens)}</b></div>
        {/each}
        {#if ctx.toolTokens}<div class="row"><span>Tool definitions</span><b>~{fmt(ctx.toolTokens)}</b></div>{/if}
        <div class="row"><span>Messages</span><b>~{fmt(ctx.messageTokens)}</b></div>
        <div class="row total"><span>Free</span><b>{fmt(Math.max(0, ctx.window - ctx.used))}</b></div>
        <button class="wide-btn" onclick={compact} disabled={store.busy || store.messages.length < 2}
          title="Summarize the conversation to free up context (also: type /compact)">
          <Icon name="compact" size={14} /> Compact conversation
        </button>
        {#if model}
          <div class="win">
            <span>Window · {model.contextSource}</span>
            <input placeholder={String(model.contextWindow)} bind:value={win} onkeydown={(e) => e.key === 'Enter' && saveWindow()} />
            <button onclick={saveWindow}>Set</button>
          </div>
        {/if}
      </div>
    {/if}
    <button class="chip" onclick={() => (open = !open)} title="Context usage">
      <svg width="18" height="18" viewBox="0 0 18 18" aria-hidden="true">
        <circle cx="9" cy="9" r={R} fill="none" stroke="var(--line)" stroke-width="2.5" />
        <circle class="ring {level}" cx="9" cy="9" r={R} fill="none" stroke-width="2.5" stroke-linecap="round"
          stroke-dasharray="{(C * pct) / 100} {C}" transform="rotate(-90 9 9)" />
      </svg>
      {ctx.exact ? '' : '~'}{pct.toFixed(0)}%
    </button>
  </div>
{/if}
