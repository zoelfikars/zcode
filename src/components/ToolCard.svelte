<script lang="ts">
  import type { Part } from '../lib/types';
  import DiffView from './DiffView.svelte';
  import Icon from './Icon.svelte';

  type Call = Extract<Part, { type: 'tool_call' }>;
  type Result = Extract<Part, { type: 'tool_result' }>;
  let {
    call,
    result,
    pending = false,
    awaiting = false,
    grouped = false,
  }: { call: Call; result?: Result; pending?: boolean; awaiting?: boolean; grouped?: boolean } = $props();

  const MAX = 6000;
  const LABEL: Record<string, string> = { read: 'Read', glob: 'Find files', grep: 'Search', edit: 'Edit', write: 'Write', bash: 'Run', task: 'Subagent', skill: 'Skill', browser_open: 'Open page', browser_screenshot: 'Screenshot', browser_click: 'Click', browser_type: 'Type', browser_scroll: 'Scroll', terminal_read: 'Read terminal', web_search: 'Search web', web_fetch: 'Fetch page', ask_user: 'Question' };
  const ICON: Record<string, string> = { read: 'file', glob: 'search', grep: 'search', edit: 'pencil', write: 'file', bash: 'terminal', task: 'search', skill: 'file', web_search: 'globe', web_fetch: 'globe', ask_user: 'chat' };

  const a = $derived((typeof call.args === 'object' && call.args ? call.args : {}) as Record<string, any>);
  const summary = $derived.by(() => {
    switch (call.name) {
      case 'ask_user': return String(a.questions?.[0]?.question ?? '');
      case 'web_search': return String(a.query ?? '');
      case 'web_fetch':
      case 'browser_open': return String(a.url ?? '');
      case 'browser_click': return `${a.x}, ${a.y}`;
      case 'browser_type': return String(a.text ?? '');
      case 'browser_scroll': return `${a.pixels} px`;
      case 'terminal_read': return a.terminal ? `Terminal ${a.terminal}` : '';
      case 'bash': return String(a.command ?? '').split('\n')[0];
      case 'grep': return `${a.pattern ?? ''}${a.path ? ` in ${a.path}` : ''}`;
      case 'glob': return String(a.pattern ?? '');
      case 'task': return String(a.description ?? String(a.prompt ?? '').split('\n')[0]);
      case 'skill': return `${a.name ?? ''}${a.file ? ` / ${a.file}` : ''}`;
      case 'read': return `${a.path ?? ''}${a.offset ? `:${a.offset}` : ''}`;
      default: return call.name.startsWith('mcp__') ? JSON.stringify(a) : String(a.path ?? '');
    }
  });
  const denied = $derived(!!result?.isError && /denied permission/i.test(result.content));
  const state = $derived(
    awaiting ? 'wait' : denied ? 'denied' : result ? (result.isError ? 'err' : 'ok') : pending ? 'run' : 'idle',
  );
  const out = $derived(result ? (result.content.length > MAX ? result.content.slice(0, MAX) + '\n…' : result.content) : '');
  const showsDiff = $derived((call.name === 'edit' || call.name === 'write') && !denied);
</script>

<details class="tool {state}" open={!grouped && showsDiff && state !== 'idle' && !awaiting}>
  <summary>
    <span class="ti">
      {#if state === 'run'}<span class="spin"></span>
      {:else if state === 'wait'}<Icon name="shield" size={13} />
      {:else if state === 'ok'}<Icon name="check" size={13} />
      {:else if state === 'err' || state === 'denied'}<Icon name="x" size={13} />
      {:else}<Icon name={ICON[call.name] ?? 'wrench'} size={13} />{/if}
    </span>
    <b>{LABEL[call.name] ?? call.name.replace(/^mcp__(.+?)__/, '$1 · ')}</b>
    <span class="targ trunc">{summary}</span>
    {#if awaiting}<span class="badge wait">needs permission</span>{/if}
    {#if denied}<span class="badge">denied</span>{/if}
  </summary>
  {#if !awaiting}
    <div class="tbody">
      {#if call.name === 'edit'}
        <DiffView removed={String(a.old_string ?? '')} added={String(a.new_string ?? '')} />
      {:else if call.name === 'write'}
        <DiffView added={String(a.content ?? '')} />
      {:else if call.name === 'bash'}
        <pre class="cmd">{a.command ?? ''}</pre>
      {/if}
      {#if result && !(showsDiff && !result.isError)}
        <pre class="res">{out}</pre>
      {:else if result}
        <div class="rline">{result.content}</div>
      {:else if pending}
        <div class="rline">Waiting…</div>
      {/if}
    </div>
  {/if}
</details>
