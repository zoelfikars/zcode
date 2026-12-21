import { editor } from './editor.svelte';
import { store, type Pane } from './store.svelte';
import { terminalGroup } from './terminals.svelte';

const KEY = 'zcode.shortcuts';
const focus = (selector: string) => requestAnimationFrame(() => document.querySelector<HTMLElement>(selector)?.focus());
const pane = (id: Pane) => () => (store.panel = store.panel === id ? null : id);

const hasProject = () => store.active?.kind === 'project' && !!store.active.folder;
const editorOpen = () => store.panel === 'files' && hasProject();

function newTerminal() {
  const s = store.active!;
  const g = terminalGroup(s.id, s.folder!);
  const open = store.panel === 'terminal';
  store.panel = 'terminal';
  if (open || g.list.length) g.add(); // grup kosong dibuatkan terminal pertamanya oleh panel saat dibuka
}

/** `when` = shortcut hanya berlaku selama itu benar; di luar itu tombolnya dibiarkan lewat. */
export const ACTIONS: { id: string; label: string; keys: string; run: () => void; when?: () => boolean }[] = [
  { id: 'quickOpen', label: 'Go to file (in the Editor)', keys: 'Ctrl+E', run: () => (editor.quick = !editor.quick), when: editorOpen },
  { id: 'newSession', label: 'New project session', keys: 'Ctrl+N', run: () => store.newSession('project') },
  { id: 'newChat', label: 'New chat', keys: 'Ctrl+Shift+N', run: () => store.newSession('chat') },
  { id: 'search', label: 'Search sessions', keys: 'Ctrl+K', run: () => { if (!store.sidebarOpen) store.toggleSidebar(); focus('.search input'); } },
  { id: 'composer', label: 'Focus the message box', keys: 'Ctrl+L', run: () => focus('.cbox textarea') },
  { id: 'stop', label: 'Stop answering', keys: 'Ctrl+.', run: () => store.stop() },
  { id: 'sidebar', label: 'Show or hide the sidebar', keys: 'Ctrl+B', run: () => store.toggleSidebar() },
  { id: 'settings', label: 'Settings', keys: 'Ctrl+,', run: () => (store.showSettings = !store.showSettings) },
  { id: 'files', label: 'Editor panel', keys: 'Ctrl+Shift+E', run: pane('files') },
  { id: 'changes', label: 'Changes panel', keys: 'Ctrl+Shift+D', run: pane('changes') },
  { id: 'terminal', label: 'Terminal panel', keys: 'Ctrl+`', run: pane('terminal') },
  { id: 'newTerminal', label: 'New terminal', keys: 'Ctrl+Shift+`', run: newTerminal, when: hasProject },
  { id: 'browser', label: 'Browser panel', keys: 'Ctrl+Shift+B', run: pane('browser') },
  { id: 'graph', label: 'Git Graph panel', keys: 'Ctrl+Shift+G', run: pane('graph') },
  { id: 'api', label: 'API Tester panel', keys: 'Ctrl+Shift+A', run: pane('api') },
];

const NAMES: Record<string, string> = { Backquote: '`', Comma: ',', Period: '.', Slash: '/', Semicolon: ';', Minus: '-', Equal: '=', Space: 'Space' };

/** "Ctrl+Shift+N"; kosong kalau bukan kombinasi yang aman dipakai (tanpa Ctrl/Alt akan mengganggu ketikan). */
export function combo(e: KeyboardEvent): string {
  if (['Control', 'Shift', 'Alt', 'Meta'].includes(e.key)) return '';
  const key = NAMES[e.code] ?? (/^(Key|Digit)/.test(e.code) ? e.code.replace(/^(Key|Digit)/, '') : e.key);
  if (!e.ctrlKey && !e.altKey && !/^F\d+$/.test(key)) return '';
  return [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', key].filter(Boolean).join('+');
}

function load(): Record<string, string> {
  const keys = Object.fromEntries(ACTIONS.map((a) => [a.id, a.keys]));
  try {
    return { ...keys, ...JSON.parse(localStorage.getItem(KEY) ?? '{}') };
  } catch {
    return keys;
  }
}

class Shortcuts {
  keys = $state(load());
  /** Id aksi yang sedang direkam di Settings. */
  recording = $state('');

  set(id: string, keys: string) {
    // satu kombinasi hanya untuk satu aksi
    for (const a of ACTIONS) if (keys && this.keys[a.id] === keys) this.keys[a.id] = '';
    this.keys[id] = keys;
    this.save();
  }
  reset() {
    for (const a of ACTIONS) this.keys[a.id] = a.keys;
    this.save();
  }
  private save() {
    try { localStorage.setItem(KEY, JSON.stringify(this.keys)); } catch { /* abaikan */ }
  }
  handle(e: KeyboardEvent) {
    if (this.recording || e.repeat) return;
    const pressed = combo(e);
    const action = pressed && ACTIONS.find((a) => this.keys[a.id] === pressed);
    // di dalam terminal, kombinasi Ctrl milik shell; hanya tombol panel terminal yang tetap jalan
    if (!action || (!action.id.toLowerCase().endsWith('terminal') && (e.target as Element).closest?.('.xterm')) || action.when?.() === false) return;
    e.preventDefault();
    e.stopPropagation();
    action.run();
  }
}

export const shortcuts = new Shortcuts();
