import { store } from './store.svelte';
import type { SessionKind } from './types';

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
}

export const COMMANDS: Command[] = [
  {
    name: 'compact',
    description: 'Summarize the earlier conversation to free up context space',
    run: () => store.compact(),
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

/** Command yang tersedia untuk jenis sesi ini dan cocok dengan awalan/kata yang diketik. */
export function matchCommands(query: string, kind: SessionKind): Command[] {
  const q = query.toLowerCase();
  return COMMANDS
    .filter((c) => !c.kinds || c.kinds.includes(kind))
    .filter((c) => !q || c.name.includes(q))
    .sort((a, b) => Number(!a.name.startsWith(q)) - Number(!b.name.startsWith(q)));
}
