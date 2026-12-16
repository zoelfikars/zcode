const KEY = 'zcode.browserTabs';
let seq = 0;

export class BrowserTab {
  readonly id = ++seq;
  address = $state('');
  // Riwayat hanya mencatat alamat yang diketik: isi iframe lintas-origin tidak bisa dibaca.
  history = $state.raw<string[]>([]);
  pos = $state(-1);
  reloads = $state(0);

  constructor(url = '') {
    if (url) {
      this.address = url;
      this.history = [url];
      this.pos = 0;
    }
  }
  get url(): string {
    return this.history[this.pos] ?? '';
  }
  get title(): string {
    try { return this.url ? new URL(this.url).host : 'New tab'; } catch { return 'New tab'; }
  }
  visit(url: string) {
    this.history = [...this.history.slice(0, this.pos + 1), url];
    this.pos = this.history.length - 1;
    this.address = url;
  }
  step(d: number) {
    this.pos += d;
    this.address = this.url;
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
  activeId = $state(0);

  constructor() {
    this.tabs = restore();
    if (!this.tabs.length) this.tabs = [new BrowserTab()];
    this.activeId = this.tabs[0].id;
  }
  get active(): BrowserTab {
    return this.tabs.find((t) => t.id === this.activeId) ?? this.tabs[0];
  }
  add() {
    const t = new BrowserTab();
    this.tabs = [...this.tabs, t];
    this.activeId = t.id;
  }
  close(id: number) {
    const i = this.tabs.findIndex((t) => t.id === id);
    if (i < 0) return;
    const next = this.tabs.filter((t) => t.id !== id);
    this.tabs = next.length ? next : [new BrowserTab()];
    if (this.activeId === id) this.activeId = this.tabs[Math.min(i, this.tabs.length - 1)].id;
    this.save();
  }
  save() {
    try { localStorage.setItem(KEY, JSON.stringify(this.tabs.map((t) => t.url).filter(Boolean))); } catch { /* abaikan */ }
  }
}

export const browser = new Browser();
