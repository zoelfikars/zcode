<script lang="ts">
  import type { Part } from '../lib/types';

  type Call = Extract<Part, { type: 'tool_call' }>;
  type Result = Extract<Part, { type: 'tool_result' }>;
  let { call, result, pending = false }: { call: Call; result?: Result; pending?: boolean } = $props();

  const MAX = 6000;
  // Ringkasan argumen yang paling informatif untuk tiap tool.
  const summary = $derived.by(() => {
    const a = (typeof call.args === 'object' && call.args ? call.args : {}) as Record<string, unknown>;
    const main = a.path ?? a.pattern ?? '';
    const extra = call.name === 'grep' && a.path ? ` in ${a.path}` : call.name === 'read' && a.offset ? `:${a.offset}` : '';
    return `${main}${extra}`;
  });
  const out = $derived(result ? (result.content.length > MAX ? result.content.slice(0, MAX) + '\n…' : result.content) : '');
  const state = $derived(result ? (result.isError ? 'err' : 'ok') : pending ? 'run' : 'idle');
</script>

<details class="tool {state}">
  <summary>
    <span class="ti">{state === 'run' ? '◌' : state === 'err' ? '✕' : state === 'ok' ? '✓' : '·'}</span>
    <b>{call.name}</b>
    <span class="targ trunc">{summary}</span>
  </summary>
  {#if result}<pre>{out}</pre>{:else if pending}<div class="muted pad">Running…</div>{/if}
</details>
