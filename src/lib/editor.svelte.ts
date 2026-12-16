import { api, errText } from './api';

/** Satu file yang terbuka. Disimpan di luar komponen supaya tidak hilang saat pindah panel atau sesi. */
export class Tab {
  dirty = $state(false);
  conflict = $state(false);
  /** Naik saat isi dimuat ulang dari disk, supaya editor dibuat ulang. */
  version = $state(0);
  /** State CodeMirror (kursor, undo) dan dokumen yang terakhir tersimpan. */
  state: any = null;
  savedDoc: any = null;
  path = $state('');
  constructor(path: string, public base: string) {
    this.path = path;
  }

  reload(text: string) {
    this.base = text;
    this.state = null;
    this.dirty = this.conflict = false;
    this.version++;
  }
}

class Editor {
  tabs = $state.raw<Record<string, Tab[]>>({});
  active = $state<Record<string, string>>({});
  error = $state('');
  /** Kotak "cari file" (Ctrl+E) sedang terbuka. */
  quick = $state(false);

  list = (folder: string) => this.tabs[folder] ?? [];

  async open(folder: string, path: string) {
    this.error = '';
    if (!this.list(folder).some((t) => t.path === path)) {
      try {
        const text = await api.readFile(folder, path);
        if (!this.list(folder).some((t) => t.path === path)) this.tabs = { ...this.tabs, [folder]: [...this.list(folder), new Tab(path, text)] };
      } catch (e) {
        this.error = `${path}: ${errText(e)}`;
        return;
      }
    }
    this.active[folder] = path;
  }

  /** Tutup file itu, atau semua di bawahnya kalau folder. */
  close(folder: string, path: string) {
    const list = this.list(folder);
    const at = list.findIndex((t) => t.path === this.active[folder]);
    const rest = list.filter((t) => t.path !== path && !t.path.startsWith(`${path}/`));
    this.tabs = { ...this.tabs, [folder]: rest };
    if (!rest.some((t) => t.path === this.active[folder])) this.active[folder] = rest[Math.min(at, rest.length - 1)]?.path ?? '';
  }

  /** Tab ikut nama baru, termasuk semua file di bawah folder yang diganti namanya. */
  rename(folder: string, from: string, to: string) {
    const moved = (p: string) => (p === from || p.startsWith(`${from}/`) ? to + p.slice(from.length) : p);
    for (const t of this.list(folder)) t.path = moved(t.path);
    if (this.active[folder]) this.active[folder] = moved(this.active[folder]);
  }

  async save(folder: string, tab: Tab, force = false) {
    if (!tab.state || (!tab.dirty && !force)) return;
    const doc = tab.state.doc;
    const text = doc.toString();
    const content = tab.base.includes('\r\n') ? text.replaceAll('\n', '\r\n') : text;
    try {
      await api.writeFile(folder, tab.path, content, force ? null : tab.base);
      tab.base = content;
      tab.savedDoc = doc;
      tab.dirty = !tab.state.doc.eq(doc);
      tab.conflict = false;
      this.error = '';
    } catch (e) {
      if (errText(e) === 'CHANGED') tab.conflict = true;
      else this.error = errText(e);
    }
  }

  async revert(folder: string, tab: Tab) {
    try {
      tab.reload(await api.readFile(folder, tab.path));
    } catch (e) {
      this.error = errText(e);
    }
  }

  /** File yang belum diedit mengikuti perubahan di disk (mis. setelah model selesai). */
  async sync(folder: string) {
    for (const tab of this.list(folder).filter((t) => !t.dirty)) {
      const text = await api.readFile(folder, tab.path).catch(() => null);
      if (text !== null && text !== tab.base && !tab.dirty) tab.reload(text);
    }
  }
}

export const editor = new Editor();
