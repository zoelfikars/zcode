<script lang="ts">
  import { store } from '../lib/store.svelte';
  import DiffView from './DiffView.svelte';
  import Icon from './Icon.svelte';
  import QuestionCard from './QuestionCard.svelte';

  const req = $derived(store.pending);
  const a = $derived((req && typeof req.args === 'object' ? req.args : {}) as Record<string, any>);
  const TITLE: Record<string, string> = { edit: 'Edit file', write: 'Write file', patch: 'Apply patch', bash: 'Run command' };
</script>

{#if req?.tool === 'ask_user'}
  {#key req.id}<QuestionCard questions={a.questions} />{/key}
{:else if req}
  <div class="perm" role="alertdialog" aria-label="Permission request">
    <div class="ph"><Icon name="shield" size={15} /> <b>{TITLE[req.tool] ?? `Allow ${req.tool.replace(/^mcp__(.+?)__/, '$1 · ')}`}?</b>
      {#if req.tool !== 'bash'}<span class="targ trunc">{a.path ?? ''}</span>{/if}
    </div>
    <div class="pb">
      {#if req.tool === 'edit'}
        <DiffView removed={String(a.old_string ?? '')} added={String(a.new_string ?? '')} max={40} />
      {:else if req.tool === 'write'}
        <DiffView added={String(a.content ?? '')} max={40} />
      {:else if req.tool === 'patch'}
        <pre class="cmd">{a.patch ?? ''}</pre>
      {:else if req.tool === 'bash'}
        <pre class="cmd">{a.command ?? ''}</pre>
        <div class="warn">Runs in the project folder with your user permissions — it is not sandboxed.</div>
      {:else}
        <pre class="cmd">{JSON.stringify(req.args, null, 2)}</pre>
      {/if}
    </div>
    <div class="pa">
      <button class="primary" onclick={() => store.respond('allow')}>Allow</button>
      <button onclick={() => store.respond('always')} title="Applies to this session until you switch back to Ask">Always allow {req.tool.replace(/^mcp__(.+?)__/, '$1 · ')}</button>
      <button class="danger" onclick={() => store.respond('deny')}>Deny</button>
    </div>
  </div>
{/if}
