import { Channel, invoke } from '@tauri-apps/api/core';
import { store } from './store.svelte';
import { readTerminal } from './terminals.svelte';

const KEY = 'zcode.browserTabs';
const AGENT = 'agent-'; // + sessionId: tab milik model di sesi itu
let seq = 0;

export type BrowserOp =
  | { type: 'place'; url: string; rect: number[] | null }
  | { type: 'go'; url: string }
  | { type: 'back' | 'forward' | 'reload' | 'close' };

type HostEvent =
  | { type: 'page'; id: string; url: string; agent: boolean }
  | { type: 'terminal'; request: number; session: string; terminal: number | null; lines: number };

export class BrowserTab {
  url = $state('');
  address = $state('');

  constructor(url = '', readonly id = String(++seq)) {
    this.url = this.address = url;
  }
  get agent(): boolean {
    return this.id.startsWith(AGENT);
  }
  get title(): string {
    if (this.agent) return 'Agent';
    try { return this.url ? new URL(this.url).host : 'New tab'; } catch { return 'New tab'; }
  }
}

function restore(): BrowserTab[] {
  try {
    const urls: unknown = JSON.parse(localStorage.getItem(KEY) ?? '[]');
    if (Array.isArray(urls)) return urls.filter((u) => typeof u === 'string').map((u) => new BrowserTab(u));
  } catch { /* data lama/rusak: mulai kosong */ }
  return [];
}

class Browser {
  tabs = $state.raw<BrowserTab[]>([]);
  activeId = $state('');

  constructor() {
    this.tabs = restore();
    if (!this.tabs.length) this.tabs = [new BrowserTab()];
    this.activeId = this.tabs[0].id;
  }
  /** Tab biasa plus tab Agent milik sesi yang sedang dibuka. */
  get visible(): BrowserTab[] {
    const mine = AGENT + store.activeId;
    return this.tabs.filter((t) => !t.agent || t.id === mine);
  }
  get active(): BrowserTab {
    const list = this.visible;
    return list.find((t) => t.id === this.activeId)
      ?? (this.activeId.startsWith(AGENT) ? list.find((t) => t.agent) : undefined)
      ?? list[0];
  }
  /** Ikuti navigasi di WebView, tampilkan halaman yang dibuka model, dan jawab permintaan isi terminal. */
  listen() {
    const on = new Channel<HostEvent>();
    on.onmessage = (e) => {
      if (e.type === 'terminal') {
        const text = store.terminalMuted
          ? 'Terminal reading is muted by the user.'
          : readTerminal(e.session, e.terminal, e.lines);
        invoke('terminal_reply', { request: e.request, text }).catch((err) => store.fail(err));
        return;
      }
      let tab = this.tabs.find((t) => t.id === e.id);
      if (e.agent) {
        if (!tab) this.tabs = [...this.tabs, (tab = new BrowserTab('', e.id))];
        // jangan rebut tampilan kalau yang bekerja sesi lain
        if (e.id === AGENT + store.activeId) {
          this.activeId = e.id;
          store.panel = 'browser';
        }
      }
      if (!tab) return;
      tab.url = tab.address = e.url;
      this.save();
    };
    invoke('browser_subscribe', { on }).catch((e) => store.fail(e));
  }
  run(id: string, op: BrowserOp) {
    invoke('browser', { id, op }).catch((e) => store.fail(e));
  }
  add() {
    const t = new BrowserTab();
    this.tabs = [...this.tabs, t];
    this.activeId = t.id;
  }
  close(id: string) {
    const i = this.tabs.findIndex((t) => t.id === id);
    if (i < 0) return;
    this.run(id, { type: 'close' });
    const next = this.tabs.filter((t) => t.id !== id);
    if (!next.some((t) => !t.agent)) next.unshift(new BrowserTab());
    this.tabs = next;
    if (this.activeId === id) this.activeId = this.visible[Math.min(i, this.visible.length - 1)].id;
    this.save();
  }
  /** Sesi dihapus: tab Agent-nya ikut ditutup. */
  dropSession(sessionId: string) {
    this.close(AGENT + sessionId);
  }
  save() {
    const urls = this.tabs.filter((t) => !t.agent).map((t) => t.url).filter(Boolean);
    try { localStorage.setItem(KEY, JSON.stringify(urls)); } catch { /* abaikan */ }
  }
}

export const browser = new Browser();
