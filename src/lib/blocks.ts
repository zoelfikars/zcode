import type { Message, Part } from './types';

export type Call = Extract<Part, { type: 'tool_call' }>;
export type Result = Extract<Part, { type: 'tool_result' }>;
export type Entry = { type: 'call'; call: Call } | { type: 'thinking'; text: string };
export interface PlanItem { content: string; status: 'pending' | 'in_progress' | 'completed' }

export function formatElapsed(ms: number): string {
  if (ms < 1_000) return `${ms}ms`;
  if (ms < 60_000) return `${(ms / 1_000).toFixed(1)}s`;
  const minutes = Math.floor(ms / 60_000);
  const seconds = Math.round((ms % 60_000) / 1_000);
  return seconds ? `${minutes}m ${seconds}s` : `${minutes}m`;
}

export type Block =
  | { kind: 'user'; key: string; m: Message }
  | { kind: 'text'; key: string; text: string }
  | { kind: 'thinking'; key: string; text: string }
  | { kind: 'tools'; key: string; entries: Entry[] }
  | { kind: 'plan'; key: string; title: string; items: PlanItem[] }
  | { kind: 'elapsed'; key: string; ms: number };

/** Susun pesan jadi blok tampilan: tool call berurutan (lintas langkah agent) jadi satu kelompok. */
export function toBlocks(messages: Message[], finalElapsed?: number): Block[] {
  const out: Block[] = [];
  let group: Extract<Block, { kind: 'tools' }> | null = null;
  let plan: Extract<Block, { kind: 'plan' }> | null = null; // hanya checklist terakhir tiap giliran yang tampil
  let prompt: Message | undefined;
  let elapsed: number | undefined;
  const endTurn = (finished = false) => {
    group = null;
    if (plan) out.push(plan);
    plan = null;
    if (prompt && elapsed !== undefined) {
      out.push({ kind: 'elapsed', key: `elapsed:${prompt.id}`, ms: finished ? (finalElapsed ?? elapsed) : elapsed });
    }
    prompt = undefined;
    elapsed = undefined;
  };

  for (const m of messages) {
    if (prompt && m.role !== 'user') elapsed = Math.max(elapsed ?? 0, m.createdAt - prompt.createdAt);
    if (m.role === 'tool') continue;
    if (m.role === 'user') {
      // ringkasan di tengah giliran (kompaksi) tidak mengakhiri checklist
      if (m.parts[0]?.type === 'summary') group = null;
      else endTurn();
      out.push({ kind: 'user', key: m.id, m });
      if (m.parts[0]?.type !== 'summary') prompt = m;
      continue;
    }
    m.parts.forEach((p, i) => {
      const key = `${m.id}:${i}`;
      if (p.type === 'text') {
        group = null;
        out.push({ kind: 'text', key, text: p.text });
      } else if (p.type === 'thinking') {
        if (group) group.entries.push({ type: 'thinking', text: p.text });
        else out.push({ kind: 'thinking', key, text: p.text });
      } else if (p.type === 'tool_call') {
        const args = typeof p.args === 'object' ? p.args : {};
        if (p.name === 'update_plan' && Array.isArray(args.items)) {
          plan = { kind: 'plan', key: `plan:${p.id}`, title: String(args.title ?? ''), items: args.items as PlanItem[] };
          return;
        }
        if (!group) out.push((group = { kind: 'tools', key: `tools:${p.id}`, entries: [] }));
        group.entries.push({ type: 'call', call: p });
      }
    });
  }
  endTurn(true);
  return out;
}

const PHRASES: Record<string, [string, string]> = {
  read: ['read a file', 'read # files'],
  glob: ['searched files', 'searched # times'],
  grep: ['searched files', 'searched # times'],
  edit: ['edited a file', 'made # edits'],
  write: ['created a file', 'created # files'],
  bash: ['ran a command', 'ran # commands'],
  task: ['ran a subagent', 'ran # subagents'],
  skill: ['loaded a skill', 'loaded # skills'],
  browser_open: ['opened a page', 'opened # pages'],
  browser_screenshot: ['captured the page', 'captured the page # times'],
  browser_click: ['clicked', 'clicked # times'],
  browser_type: ['typed text', 'typed # times'],
  browser_scroll: ['scrolled', 'scrolled # times'],
  terminal_read: ['read the terminal', 'read the terminal # times'],
  web_search: ['searched the web', 'searched the web # times'],
  web_fetch: ['read a web page', 'read # web pages'],
  ask_user: ['asked you', 'asked you # times'],
  update_plan: ['updated the plan', 'updated the plan'],
};

const lines = (v: unknown) => (typeof v === 'string' && v ? v.replace(/\n$/, '').split('\n').length : 0);

/** Ringkasan satu kelompok, mis. "Read 2 files, ran a command" + jumlah baris yang berubah. */
export function describe(calls: Call[], results: Record<string, Result>) {
  const counts = new Map<string, number>(); // frasa -> jumlah, sesuai urutan kemunculan
  let failed = 0, added = 0, removed = 0;
  for (const c of calls) {
    const kind = c.name === 'glob' ? 'grep' : c.name.startsWith('mcp__') ? 'mcp' : c.name;
    counts.set(kind, (counts.get(kind) ?? 0) + 1);
    const result = results[c.id];
    if (result?.isError) failed++;
    else if (result && typeof c.args === 'object') {
      if (c.name === 'write') added += lines(c.args.content);
      if (c.name === 'edit') { added += lines(c.args.new_string); removed += lines(c.args.old_string); }
    }
  }
  const text = [...counts]
    .map(([kind, n]) => {
      const [one, many] = PHRASES[kind] ?? ['used a tool', 'used # tools'];
      return n === 1 ? one : many.replace('#', String(n));
    })
    .join(', ');
  return { text: text.charAt(0).toUpperCase() + text.slice(1), failed, added, removed };
}
