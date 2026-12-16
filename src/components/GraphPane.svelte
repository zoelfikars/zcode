<script lang="ts">
  import { api, errText } from '../lib/api';
  import { layout } from '../lib/graph';
  import { store } from '../lib/store.svelte';
  import type { Commit } from '../lib/types';
  import DiffText from './DiffText.svelte';
  import Icon from './Icon.svelte';

  let { folder }: { folder: string } = $props();

  const PAGE = 200;
  const H = 40; // tinggi baris
  const W = 14; // lebar kolom
  const COLORS = ['#d97757', '#5b9bd5', '#7bb662', '#c586c0', '#d7ba7d', '#4ec9b0', '#e06c75'];

  let commits = $state.raw<Commit[] | null>(null);
  let limit = $state(PAGE);
  let error = $state('');
  let open = $state<{ commit: Commit; text: string } | null>(null);

  async function refresh() {
    try {
      commits = await api.gitLog(folder, limit);
      error = '';
    } catch (e) {
      error = errText(e);
      commits = [];
    }
  }

  $effect(() => {
    limit;
    if (!store.busy) void refresh();
  });

  async function show(c: Commit) {
    try {
      open = { commit: c, text: await api.gitShow(folder, c.hash) };
    } catch (e) {
      open = { commit: c, text: errText(e) };
    }
  }

  const graph = $derived(layout(commits ?? []));
  const x = (col: number) => col * W + W / 2;
  const gw = $derived(Math.min(graph.width, 10) * W);
  const date = (t: number) => new Date(t * 1000).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: '2-digit' });
  const refName = (r: string) => r.replace('HEAD -> ', '').replace('tag: ', '');
</script>

<svelte:window onfocus={refresh} />

{#if open}
  <div class="phead">
    <button class="icon-btn" title="Back to graph" onclick={() => (open = null)}><Icon name="back" size={14} /></button>
    <span class="trunc ppath">{open.commit.hash.slice(0, 7)} · {open.commit.subject}</span>
  </div>
  <DiffText text={open.text} />
{:else}
  <div class="phead">
    <span class="ppath">{commits ? `${commits.length} commit${commits.length === 1 ? '' : 's'}` : 'Loading…'}</span>
    <button class="icon-btn" title="Refresh" onclick={refresh}><Icon name="refresh" size={14} /></button>
  </div>
  {#if error}<p class="muted pad">{error}</p>
  {:else if commits && !commits.length}<p class="muted pad">No commits yet.</p>{/if}
  <div class="glist">
    {#each graph.rows as r (r.commit.hash)}
      <button class="grow" style:height="{H}px" onclick={() => show(r.commit)} title="{r.commit.subject}&#10;{r.commit.author}">
        <svg width={gw} height={H} viewBox="0 0 {gw} {H}" aria-hidden="true">
          {#each r.edges as e}
            {@const y1 = e.half === 'top' ? 0 : H / 2}
            {@const y2 = e.half === 'top' ? H / 2 : H}
            <path d="M{x(e.from)} {y1} C{x(e.from)} {(y1 + y2) / 2} {x(e.to)} {(y1 + y2) / 2} {x(e.to)} {y2}"
              stroke={COLORS[e.color % COLORS.length]} stroke-width="1.8" fill="none" />
          {/each}
          <circle cx={x(r.col)} cy={H / 2} r="4" fill={COLORS[r.col % COLORS.length]} />
        </svg>
        <span class="ginfo">
          <span class="gline">
            {#each r.commit.refs as ref}<span class="gref" class:head={ref.startsWith('HEAD')}>{refName(ref)}</span>{/each}
            <span class="trunc">{r.commit.subject}</span>
          </span>
          <span class="gmeta trunc">{r.commit.hash.slice(0, 7)} · {r.commit.author} · {date(r.commit.time)}</span>
        </span>
      </button>
    {/each}
    {#if commits && commits.length >= limit && limit < 2000}
      <button class="small more" onclick={() => (limit += PAGE)}>Load more</button>
    {/if}
  </div>
{/if}
