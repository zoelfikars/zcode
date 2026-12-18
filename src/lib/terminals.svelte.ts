import { FitAddon } from '@xterm/addon-fit';
import { Terminal } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';
import { api, errText } from './api';
import type { TermEvent } from './types';

let seq = 0;

function theme() {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string) => css.getPropertyValue(name).trim();
  return { background: v('--bg'), foreground: v('--text'), cursor: v('--accent'), selectionBackground: '#7a7a7a55' };
}

/** Satu instance terminal. xterm dan shell-nya tetap hidup saat panel ditutup atau tab diganti. */
export class TermState {
  alive = $state(true);
  readonly id: string;
  private readonly el = document.createElement('div');
  private xterm: Terminal | null = null;
  private fit = new FitAddon();
  private ready = false;
  private queued = '';

  constructor(sessionId: string, readonly folder: string, readonly num: number) {
    this.id = `${sessionId}:${++seq}`;
    this.el.className = 'xhost';
  }

  /** Pasang ke DOM; shell baru dijalankan saat pertama kali terlihat (ukurannya baru diketahui). */
  mount(host: HTMLElement) {
    host.appendChild(this.el);
    if (this.xterm) {
      this.refit();
      this.xterm.focus();
      return;
    }
    const x = new Terminal({
      fontFamily: 'ui-monospace, "Cascadia Mono", Consolas, monospace',
      fontSize: 12.5,
      cursorBlink: true,
      scrollback: 5000,
      theme: theme(),
    });
    this.xterm = x;
    x.loadAddon(this.fit);
    x.open(this.el);
    // Ctrl+C menyalin kalau ada seleksi (selain itu diteruskan ke shell); Ctrl+V memakai paste browser.
    x.attachCustomKeyEventHandler((e) => {
      if (e.type !== 'keydown' || !e.ctrlKey) return true;
      const key = e.key.toLowerCase();
      if (key === 'c' && x.hasSelection()) {
        void navigator.clipboard.writeText(x.getSelection());
        if (!e.shiftKey) x.clearSelection(); // Ctrl+C: seleksi dilepas supaya Ctrl+C berikutnya jadi interrupt
        return false;
      }
      return key !== 'v';
    });
    x.onData((d) => this.send(d));
    x.onResize(({ cols, rows }) => {
      if (this.ready) api.termResize(this.id, cols, rows).catch(() => {});
    });
    this.fit.fit();
    x.focus();
    void this.start(x);
  }

  unmount() {
    this.el.remove();
  }

  refit() {
    if (this.el.isConnected && this.el.clientWidth > 0) this.fit.fit();
  }

  private send(data: string) {
    if (!this.alive) return;
    // Jawaban xterm atas pertanyaan awal ConPTY bisa datang sebelum shell terdaftar.
    if (!this.ready) this.queued += data;
    else api.termWrite(this.id, data).catch(() => {});
  }

  private handle(x: Terminal, e: TermEvent) {
    if (e.type === 'output') x.write(e.data);
    else {
      this.alive = false;
      x.write(`\r\n\x1b[2m[process exited with code ${e.code}]\x1b[0m\r\n`);
    }
  }

  private async start(x: Terminal) {
    try {
      const { cols, rows } = x;
      await api.termOpen(this.id, this.folder, cols, rows, (e) => this.handle(x, e));
      this.ready = true;
      if (this.queued) await api.termWrite(this.id, this.queued);
      this.queued = '';
      if (x.cols !== cols || x.rows !== rows) await api.termResize(this.id, x.cols, x.rows);
    } catch (e) {
      this.alive = false;
      x.write(`\x1b[31m${errText(e)}\x1b[0m\r\n`);
    }
  }

  /** Teks yang tampil (termasuk scrollback), baris yang terlipat digabung lagi. */
  text(lines: number): string {
    const b = this.xterm?.buffer.active;
    if (!b) return '';
    const out: string[] = [];
    for (let i = 0; i < b.length; i++) {
      const line = b.getLine(i);
      if (!line) continue;
      const s = line.translateToString(true);
      if (line.isWrapped && out.length) out[out.length - 1] += s;
      else out.push(s);
    }
    while (out.length && !out[out.length - 1]) out.pop();
    return out.slice(-lines).join('\n');
  }

  dispose() {
    api.termClose(this.id).catch(() => {});
    this.xterm?.dispose();
    this.el.remove();
  }
}

/** Kumpulan terminal milik satu sesi. */
export class TermGroup {
  list = $state.raw<TermState[]>([]);
  activeId = $state('');
  private count = 0;

  constructor(readonly sessionId: string, readonly folder: string) {}

  get active(): TermState | undefined {
    return this.list.find((t) => t.id === this.activeId);
  }

  add() {
    const t = new TermState(this.sessionId, this.folder, ++this.count);
    this.list = [...this.list, t];
    this.activeId = t.id;
  }

  close(id: string) {
    const i = this.list.findIndex((t) => t.id === id);
    if (i < 0) return;
    this.list[i].dispose();
    this.list = this.list.filter((t) => t.id !== id);
    if (this.activeId === id) this.activeId = this.list[Math.min(i, this.list.length - 1)]?.id ?? '';
  }

  disposeAll() {
    for (const t of this.list) t.dispose();
    this.list = [];
  }
}

const groups = new Map<string, TermGroup>();

export function terminalGroup(sessionId: string, folder: string): TermGroup {
  let g = groups.get(sessionId);
  if (!g) {
    g = new TermGroup(sessionId, folder);
    groups.set(sessionId, g);
  }
  return g;
}

export function closeSessionTerminals(sessionId: string) {
  groups.get(sessionId)?.disposeAll();
  groups.delete(sessionId);
}

/** Untuk tool `terminal_read`: isi salah satu terminal sesi. */
export function readTerminal(sessionId: string, num: number | null, lines: number): string {
  const g = groups.get(sessionId);
  if (!g?.list.length) return 'No terminal is open in this session. Ask the user to open one in the Terminal panel.';
  const open = g.list.map((t) => t.num).join(', ');
  const t = num == null ? g.active : g.list.find((t) => t.num === num);
  if (!t) return `There is no terminal ${num}. Open terminals: ${open}.`;
  return `Terminal ${t.num}${t.alive ? '' : ' (process exited)'}; open terminals: ${open}.\n\n${t.text(lines) || '(no output yet)'}`;
}
