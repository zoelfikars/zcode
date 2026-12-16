import { store } from './store.svelte';
import type { CustomCommand, SessionKind } from './types';

/**
 * Daftar slash command. Untuk menambah / mengubah command, cukup edit array ini:
 *  - `name`        : yang diketik setelah "/"
 *  - `description` : teks penjelasan di popup (bebas diganti)
 *  - `kinds`       : batasi ke jenis sesi tertentu (kosong = semua)
 *  - `run`         : aksi yang dijalankan
 */
export interface Command {
  name: string;
  description: string;
  kinds?: SessionKind[];
  run: () => void | Promise<void>;
  /** Diisi untuk command dari file `.md`; command ini tidak punya aksi, isinya dikirim sebagai prompt. */
  custom?: CustomCommand;
}

/** `$ARGUMENTS` = semua teks sesudah nama command, `$1`…`$9` = kata ke-n. Tanpa placeholder, teksnya ditambahkan di akhir. */
export function expandCommand(body: string, args: string): string {
  const rest = args.trim();
  if (!/\$(ARGUMENTS|[1-9])/.test(body)) return rest ? `${body}\n\n${rest}` : body;
  const words = rest.split(/\s+/);
  return body.replace(/\$(ARGUMENTS|[1-9])/g, (_, k: string) => (k === 'ARGUMENTS' ? rest : (words[Number(k) - 1] ?? '')));
}

export const COMMANDS: Command[] = [
  {
    name: 'clear',
    description: 'Delete every message in this session (cannot be undone)',
    run: () => store.clear(),
  },
  {
    name: 'compact',
    description: 'Summarize the earlier conversation to free up context space',
    run: () => store.compact(),
  },
  {
    name: 'commands',
    description: 'How custom commands work, and the ones you have',
    run: () => { store.commandsDialog = 'guide'; },
  },
  {
    name: 'create-command',
    description: 'Make your own / command (writes the .md file for you)',
    run: () => { store.commandsDialog = 'create'; },
  },
  {
    name: 'skills',
    description: 'Teach the model how to do a task (view, or create a skill)',
    kinds: ['project'],
    run: () => { store.showSkills = true; },
  },
  {
    name: 'mcp',
    description: 'Add MCP servers (extra tools for the model)',
    kinds: ['project'],
    run: () => { store.showSettings = true; },
  },
  {
    name: 'tools',
    description: 'Show the tools the model can use, and turn them on or off',
    kinds: ['project'],
    run: () => { store.showSettings = true; },
  },
  {
    name: 'folder',
    description: 'Choose or change the project folder for this session',
    kinds: ['project'],
    run: async () => { await store.chooseFolder(); },
  },
  {
    name: 'new',
    description: 'Start a new session of the same kind as this one',
    run: () => store.newSession(store.active?.kind ?? 'project'),
  },
  {
    name: 'chat',
    description: 'Start a new plain chat (no folder, no tools)',
    run: () => store.newSession('chat'),
  },
  {
    name: 'files',
    description: 'Open the file explorer panel',
    kinds: ['project'],
    run: () => { store.panel = 'files'; },
  },
  {
    name: 'terminal',
    description: 'Open a terminal in the project folder',
    kinds: ['project'],
    run: () => { store.panel = 'terminal'; },
  },
  {
    name: 'changes',
    description: 'Show uncommitted changes',
    kinds: ['project'],
    run: () => { store.panel = 'changes'; },
  },
  {
    name: 'graph',
    description: 'Show the git commit graph',
    kinds: ['project'],
    run: () => { store.panel = 'graph'; },
  },
  {
    name: 'browser',
    description: 'Open the built-in browser panel',
    run: () => { store.panel = 'browser'; },
  },
  {
    name: 'settings',
    description: 'Open settings: tools and providers',
    run: () => { store.showSettings = true; },
  },
];

/** Command yang tersedia untuk jenis sesi ini dan cocok dengan awalan/kata yang diketik. Bawaan menang atas file. */
export function matchCommands(query: string, kind: SessionKind, custom: CustomCommand[] = []): Command[] {
  const q = query.toLowerCase();
  const fromFiles: Command[] = custom
    .filter((c) => !COMMANDS.some((b) => b.name === c.name))
    .map((c) => ({ name: c.name, description: c.description, custom: c, run: () => {} }));
  return [...COMMANDS.filter((c) => !c.kinds || c.kinds.includes(kind)), ...fromFiles]
    .filter((c) => !q || c.name.includes(q))
    .sort((a, b) => Number(!a.name.startsWith(q)) - Number(!b.name.startsWith(q)));
}
