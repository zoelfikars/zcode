import { open } from '@tauri-apps/plugin-dialog';
import { loadPasted, loadTexts } from './drafts';
import { api, errText } from './api';
import { closeSessionTerminals } from './terminals.svelte';
import { browser } from './browser.svelte';
import { pastedOf, readPasted } from './paste';
import type {
  RewindPreview, Pasted, ToolInfo, ContextUsage, Kind, Message, Model, PermissionMode, PermissionRequest, Provider, Session, SessionKind, TurnEvent, Decision } from './types';

const SIDEBAR_KEY = 'zcode.sidebar';
export type Pane = 'files' | 'changes' | 'terminal' | 'browser' | 'graph' | 'api';

/** Ambil nama file yang di-tag dengan `@path` / `@"path dengan spasi"` dari teks. */
export function extractTags(text: string, known: Set<string>): string[] {
  const out: string[] = [];
  for (const m of text.matchAll(/(^|\s)@("([^"]+)"|\S+)/g)) {
    const raw = m[3] ?? m[2];
    for (const cand of [raw, raw.replace(/[),.;:!?]+$/, '')]) {
      if (known.has(cand)) {
        if (!out.includes(cand)) out.push(cand);
        break;
      }
    }
  }
  return out;
}

class Store {
  providers = $state<Provider[]>([]);
  models = $state<Record<string, Model[]>>({});
  sessions = $state<Session[]>([]);
  activeId = $state<string | null>(null);
  messages = $state<Message[]>([]);
  ctx = $state<ContextUsage | null>(null);
  branch = $state<string | null>(null);
  /** sessionId -> teks jawaban yang sedang di-stream (ada = sesi sedang bekerja) */
  running = $state<Record<string, string>>({});
  /** sessionId -> permintaan izin yang menunggu jawaban */
  perm = $state<Record<string, PermissionRequest[]>>({});
  /** sessionId -> info proses ("Compacting…") */
  status = $state<Record<string, string>>({});
  /** Waktu giliran per sesi; elapsed diisi saat selesai, gagal, atau dibatalkan. */
  turnTimes = $state<Record<string, { start: number; elapsed?: number }>>({});
  /** tool call id -> output bash yang sedang mengalir */
  live = $state.raw<Record<string, string>>({});
  /** folder -> daftar file project (untuk @tag) */
  files = $state.raw<Record<string, string[]>>({}); // raw: daftar bisa puluhan ribu item, jangan dibungkus proxy
  showSkills = $state(false);
  /** Dialog command: panduan atau form buat baru. */
  commandsDialog = $state<'guide' | 'create' | null>(null);
  /** sessionId -> gambar / file tempelan yang belum dikirim */
  pastedDrafts = $state.raw<Record<string, Pasted[]>>({});
  /** sessionId -> penalaran respons yang sedang mengalir */
  thinking = $state<Record<string, string>>({});
  /** sessionId -> draft pesan yang belum dikirim */
  inputs = $state<Record<string, string>>(loadTexts());
  /** Lampiran tersimpan sudah dimuat; sebelum itu jangan menimpanya dengan yang kosong. */
  draftsLoaded = $state(false);
  error = $state('');
  search = $state('');
  showSettings = $state(false);
  panel = $state<Pane | null>(null);
  tools = $state<ToolInfo[]>([]);
  /** Alert "pilih folder dulu" muncul saat kirim pesan di sesi project tanpa folder. */
  /** 'send' = dibuka karena pengiriman pesan tertahan, jadi dilanjutkan sesudahnya. */
  folderPrompt = $state<boolean | 'send'>(false);
  private checkingSsh = false;
  toolsEnabled = $state(true);
  terminalReadAsk = $state(true);
  terminalMuted = $state(false);
  /** Saran pesan berikutnya di kotak pesan (satu panggilan model singkat tiap giliran selesai). */
  suggestionsEnabled = $state(true);
  /** sessionId -> saran pesan berikutnya */
  suggestions = $state<Record<string, string>>({});
  private skipSuggest = new Set<string>();
  maxImages = $state(4);
  maxSteps = $state(25);
  sidebarOpen = $state(typeof localStorage === 'undefined' ? true : localStorage.getItem(SIDEBAR_KEY) !== 'closed');
  ready = $state(false);

  get active(): Session | null {
    return this.sessions.find((s) => s.id === this.activeId) ?? null;
  }
  get isProject(): boolean {
    return this.active?.kind === 'project';
  }
  get busy(): boolean {
    return this.activeId !== null && this.activeId in this.running;
  }
  get draft(): string {
    return this.activeId ? (this.running[this.activeId] ?? '') : '';
  }
  get pasted(): Pasted[] {
    return this.pastedDrafts[this.activeId ?? ''] ?? [];
  }

  private setPasted(sessionId: string, items: Pasted[]) {
    this.pastedDrafts = { ...this.pastedDrafts, [sessionId]: items };
  }

  /** Dari paste atau drag-and-drop. File yang tidak bisa dipakai dilaporkan, sisanya tetap masuk. */
  async addFiles(files: File[]) {
    const id = this.activeId;
    if (!id) return;
    for (const file of files) {
      try {
        const item = await readPasted(file);
        const list = this.pastedDrafts[id] ?? [];
        if (list.length >= 10) {
          this.error = 'At most 10 attachments per message';
          break;
        }
        this.setPasted(id, [...list, item]);
      } catch (e) {
        this.fail(e);
      }
    }
  }

  /** Chat biasa: pilih file atau folder lewat dialog, isinya dibaca backend dan masuk sebagai lampiran. */
  async pickAttachments(directory: boolean) {
    const id = this.activeId;
    if (!id) return;
    try {
      const picked = await open({ multiple: !directory, directory, title: directory ? 'Attach a folder' : 'Attach files' });
      const paths = Array.isArray(picked) ? picked : picked ? [picked] : [];
      if (!paths.length) return;
      const items = await api.readAttachments(paths);
      const list = [...(this.pastedDrafts[id] ?? []), ...items];
      if (list.length > 10) this.error = 'At most 10 attachments per message';
      else this.setPasted(id, list);
    } catch (e) {
      this.fail(e);
    }
  }

  removePasted(index: number) {
    if (this.activeId) this.setPasted(this.activeId, this.pasted.filter((_, i) => i !== index));
  }

  /** Penalaran yang sedang mengalir untuk sesi aktif. */
  get liveThinking(): string {
    return this.thinking[this.activeId ?? ''] ?? '';
  }
  get pending(): PermissionRequest | null {
    return this.activeId ? (this.perm[this.activeId]?.[0] ?? null) : null;
  }
  get statusText(): string {
    return this.activeId ? (this.status[this.activeId] ?? '') : '';
  }
  get turnTime() {
    return this.activeId ? this.turnTimes[this.activeId] : undefined;
  }
  get input(): string {
    return this.activeId ? (this.inputs[this.activeId] ?? '') : '';
  }
  set input(v: string) {
    if (this.activeId) this.inputs[this.activeId] = v;
  }

  fail(e: unknown) {
    this.error = errText(e);
  }

  togglePanel(p: Pane) {
    this.panel = this.panel === p ? null : p;
  }

  /// Naik setiap kali composer perlu difokuskan dari luar.
  focusTick = $state(0);

  /** Sisipkan kutipan (gaya Markdown) di akhir draft, lalu fokus ke composer. */
  quote(text: string) {
    const block = text.trim().split('\n').map((l) => `> ${l}`).join('\n');
    if (!block || !this.activeId) return;
    const v = this.input.replace(/\n+$/, '');
    this.input = `${v ? `${v}\n\n` : ''}${block}\n\n`;
    this.focusTick++;
  }

  /** Sisipkan @tag file ke draft pesan sesi aktif. */
  tagFile(path: string) {
    const v = this.input;
    const tag = /\s/.test(path) ? `@"${path}"` : `@${path}`;
    this.input = v + (v && !/\s$/.test(v) ? ' ' : '') + tag + ' ';
  }

  toggleSidebar() {
    this.sidebarOpen = !this.sidebarOpen;
    try { localStorage.setItem(SIDEBAR_KEY, this.sidebarOpen ? 'open' : 'closed'); } catch { /* abaikan */ }
  }

  async init() {
    this.pastedDrafts = { ...(await loadPasted()), ...this.pastedDrafts };
    this.draftsLoaded = true;
    try {
      this.toolsEnabled = (await api.getSetting('tools')) !== 'false';
      this.terminalReadAsk = (await api.getSetting('terminal_read_ask')) !== 'false';
      this.suggestionsEnabled = (await api.getSetting('suggestions')) !== 'false';
      this.maxImages = Number((await api.getSetting('max_images')) ?? 4);
      this.maxSteps = Number((await api.getSetting('max_steps')) ?? 0);
      this.tools = await api.listTools();
      await this.reloadProviders();
      await this.reloadSessions();
      if (this.sessions[0]) await this.select(this.sessions[0].id);
      else if (this.providers.length === 0) this.showSettings = true;
    } catch (e) {
      this.fail(e);
    }
    this.ready = true;
  }

  // ---- settings & providers ----
  async setSuggestionsEnabled(on: boolean) {
    try {
      await api.setSetting('suggestions', on ? 'true' : 'false');
      this.suggestionsEnabled = on;
      if (!on) this.suggestions = {};
    } catch (e) {
      this.fail(e);
    }
  }

  get suggestion(): string {
    return this.activeId && !this.busy ? (this.suggestions[this.activeId] ?? '') : '';
  }

  /** Isi kotak pesan dengan saran (Tab / panah kanan); true kalau ada yang diisi. */
  acceptSuggestion(): boolean {
    const text = this.suggestion;
    if (!text || this.input) return false;
    this.input = text;
    delete this.suggestions[this.activeId!];
    return true;
  }

  private async suggest(id: string) {
    if (!this.suggestionsEnabled || this.skipSuggest.delete(id)) return;
    try {
      const text = await api.suggestNext(id);
      if (text && !(id in this.running)) this.suggestions[id] = text;
    } catch {
      /* saran hanya pelengkap */
    }
  }

  async setToolsEnabled(on: boolean) {
    try {
      await api.setSetting('tools', on ? 'true' : 'false');
      this.toolsEnabled = on;
      await this.refreshCtx();
    } catch (e) {
      this.fail(e);
    }
  }

  async setTerminalReadAsk(on: boolean) {
    try {
      await api.setSetting('terminal_read_ask', on ? 'true' : 'false');
      this.terminalReadAsk = on;
    } catch (e) {
      this.fail(e);
    }
  }

  async setMaxImages(n: number) {
    n = Math.min(Math.max(Math.round(n) || 0, 0), 100);
    try {
      await api.setSetting('max_images', String(n));
      this.maxImages = n;
    } catch (e) {
      this.fail(e);
    }
  }

  async setMaxSteps(n: number) {
    n = Math.max(Math.round(n) || 0, 0);
    try {
      await api.setSetting('max_steps', String(n));
      this.maxSteps = n;
    } catch (e) {
      this.fail(e);
    }
  }

  async reloadProviders() {
    this.providers = await api.listProviders();
    const entries = await Promise.all(this.providers.map(async (p) => [p.id, await api.listModels(p.id)] as const));
    this.models = Object.fromEntries(entries);
  }

  /** Tambah provider lalu langsung fetch modelnya. Mengembalikan pesan error fetch (provider tetap tersimpan). */
  async addProvider(name: string, kind: Kind, baseUrl: string, apiKey: string): Promise<string | null> {
    const p = await api.addProvider(name, kind, baseUrl, apiKey);
    await this.reloadProviders();
    return this.refreshModels(p.id);
  }

  async refreshModels(id: string): Promise<string | null> {
    try {
      this.models[id] = await api.refreshModels(id);
      return null;
    } catch (e) {
      return errText(e);
    }
  }

  async deleteProvider(id: string) {
    await api.deleteProvider(id);
    await this.reloadProviders();
    await this.reloadSessions();
    if (this.active) await this.refreshCtx();
  }

  async updateProviderKey(id: string, apiKey: string) {
    await api.updateProviderKey(id, apiKey);
    await this.reloadProviders();
  }

  // ---- sessions ----
  async reloadSessions() {
    this.sessions = await api.listSessions();
  }

  /** Model default untuk sesi baru: ikut sesi aktif, kalau tidak ada pakai model pertama yang tersedia. */
  private defaultModel(): { providerId: string | null; model: string | null } {
    const a = this.active;
    if (a?.providerId && a.model) return { providerId: a.providerId, model: a.model };
    for (const p of this.providers) {
      const m = this.models[p.id]?.[0];
      if (m) return { providerId: p.id, model: m.id };
    }
    return { providerId: null, model: null };
  }

  /** Sesi baru langsung jadi; folder project baru diminta saat pesan pertama dikirim. */
  async newSession(kind: SessionKind) {
    try {
      const d = this.defaultModel();
      const s = await api.createSession(kind, null, d.providerId, d.model);
      this.sessions = [s, ...this.sessions];
      await this.select(s.id);
    } catch (e) {
      this.fail(e);
    }
  }

  /** Sesi project baru langsung di folder yang dipilih (dipakai tombol + per grup folder di sidebar). */
  async newSessionIn(folder: string) {
    try {
      const d = this.defaultModel();
      const s = await api.createSession('project', folder, d.providerId, d.model);
      this.sessions = [s, ...this.sessions];
      await this.select(s.id);
    } catch (e) {
      this.fail(e);
    }
  }

  async select(id: string) {
    this.activeId = id;
    this.messages = [];
    this.ctx = null;
    this.branch = null;
    try {
      const [msgs] = await Promise.all([api.getMessages(id), this.refreshMeta(id)]);
      if (this.activeId === id) this.messages = msgs;
    } catch (e) {
      this.fail(e);
    }
  }

  /** Context + branch git sesi `id` (default: sesi aktif). */
  async refreshMeta(id = this.activeId) {
    if (!id) return;
    const s = this.sessions.find((x) => x.id === id);
    try {
      const [ctx, branch] = await Promise.all([
        api.contextUsage(id),
        s?.kind === 'project' && s.folder ? api.gitBranch(s.folder) : Promise.resolve(null),
      ]);
      if (this.activeId === id) {
        this.ctx = ctx;
        this.branch = branch;
      }
    } catch (e) {
      this.fail(e);
    }
  }

  async refreshCtx() {
    await this.refreshMeta();
  }

  async rename(id: string, title: string) {
    try {
      await api.renameSession(id, title);
      await this.reloadSessions();
    } catch (e) {
      this.fail(e);
    }
  }

  async remove(id: string) {
    try {
      await api.deleteSession(id);
      closeSessionTerminals(id);
      browser.dropSession(id);
      delete this.inputs[id];
      delete this.turnTimes[id];
      this.setPasted(id, []);
      await this.reloadSessions();
      if (this.activeId === id) {
        this.activeId = null;
        this.messages = [];
        this.ctx = null;
        if (this.sessions[0]) await this.select(this.sessions[0].id);
      }
    } catch (e) {
      this.fail(e);
    }
  }

  /** Pilih / ganti folder sesi project lewat dialog. true kalau folder berhasil diset. */
  private async setFolder(sessionId: string, folder: string) {
    await api.setSessionFolder(sessionId, folder);
    closeSessionTerminals(sessionId); // shell lama masih di folder sebelumnya
    await this.reloadSessions();
    await this.refreshMeta(sessionId);
  }

  /** Folder di server lain; melempar pesan error kalau gagal. */
  async useSshFolder(host: string, path: string) {
    const a = this.active;
    if (!a || a.kind !== 'project' || a.id in this.running) return;
    const folder = `ssh://${host}${path}`;
    const send = this.folderPrompt === 'send';
    if (folder !== a.folder) await this.setFolder(a.id, folder); // folder sama = hanya login ulang
    this.folderPrompt = false;
    if (send) await this.submit();
  }

  /** Tutup terminal SSH, matikan koneksi yang masih jalan, dan lupakan password. */
  async disconnectSsh(host: string) {
    for (const s of this.sessions) if (s.folder.startsWith(`ssh://${host}/`)) closeSessionTerminals(s.id);
    await api.sshDisconnect(host);
    this.folderPrompt = false;
  }

  /** Sesi SSH memilih folder di servernya, bukan lewat dialog lokal. */
  async chooseFolder(): Promise<boolean> {
    if (!this.active?.folder.startsWith('ssh://')) return this.chooseLocalFolder();
    this.folderPrompt = true;
    return false;
  }

  private async chooseLocalFolder(): Promise<boolean> {
    const a = this.active;
    if (!a || a.kind !== 'project' || a.id in this.running) return false;
    try {
      const folder = await open({ directory: true, title: 'Select project folder', defaultPath: a.folder || undefined });
      if (typeof folder !== 'string') return false;
      await this.setFolder(a.id, folder);
      return true;
    } catch (e) {
      this.fail(e);
      return false;
    }
  }

  async setModel(providerId: string, model: string) {
    const id = this.activeId;
    if (!id) return;
    try {
      await api.setSessionModel(id, providerId, model);
      await this.reloadSessions();
      await this.refreshCtx();
    } catch (e) {
      this.fail(e);
    }
  }

  async setPermission(mode: PermissionMode) {
    const id = this.activeId;
    if (!id) return;
    try {
      await api.setSessionPermission(id, mode);
      if (mode === 'ask') await api.resetPermissions(id); // kembali ke "ask" = cabut semua always-allow
      await this.reloadSessions();
    } catch (e) {
      this.fail(e);
    }
  }

  async setWindow(window: number) {
    const a = this.active;
    if (!a?.providerId || !a.model) return;
    try {
      await api.setModelWindow(a.providerId, a.model, window);
      this.models[a.providerId] = await api.listModels(a.providerId);
      await this.refreshCtx();
    } catch (e) {
      this.fail(e);
    }
  }

  // ---- file tagging ----
  async loadFiles(folder: string, force = false) {
    if (!folder || (!force && this.files[folder])) return;
    try {
      this.files = { ...this.files, [folder]: await api.listProjectFiles(folder) };
    } catch (e) {
      this.fail(e);
    }
  }

  /** Dialog pilih file di dalam folder project -> daftar path relatif (untuk @tag). */
  async pickFiles(): Promise<string[]> {
    const a = this.active;
    if (!a || a.kind !== 'project' || !a.folder) return [];
    try {
      const picked = await open({ multiple: true, directory: false, title: 'Attach files', defaultPath: a.folder });
      const list = Array.isArray(picked) ? picked : typeof picked === 'string' ? [picked] : [];
      const root = a.folder.replace(/\\/g, '/').replace(/\/+$/, '');
      const out: string[] = [];
      for (const p of list) {
        const n = p.replace(/\\/g, '/');
        if (n.toLowerCase().startsWith(root.toLowerCase() + '/')) out.push(n.slice(root.length + 1));
        else this.error = `${n} is outside the project folder`;
      }
      const have = new Set(this.files[a.folder] ?? []);
      const extra = out.filter((f) => !have.has(f)); // file yang di-ignore git tetap bisa dilampirkan
      if (extra.length) this.files = { ...this.files, [a.folder]: [...(this.files[a.folder] ?? []), ...extra] };
      return out;
    } catch (e) {
      this.fail(e);
      return [];
    }
  }

  // ---- chat ----
  private handle(id: string, e: TurnEvent) {
    // Event besar (>8 KB, mis. pesan dengan penalaran panjang) dikirim Tauri lewat fetch dan bisa tiba SETELAH perintah
    // selesai. Giliran itu sudah dibersihkan dan dimuat ulang dari database, jadi event telat diabaikan; kalau
    // diproses, `running[id]` hidup lagi dan sesi tampak "Working" selamanya.
    if (!(id in this.running)) return;
    switch (e.type) {
      case 'saved':
        if (this.activeId === id) this.messages.push(e.message);
        // pesan assistant tersimpan: teks yang sedang mengalir sudah masuk ke dalamnya
        if (e.message.role === 'assistant') {
          this.running[id] = '';
          delete this.thinking[id];
        }
        if (e.message.role === 'tool') {
          delete this.perm[id];
          this.live = {};
        }
        delete this.status[id];
        break;
      case 'reasoning':
        delete this.status[id];
        this.thinking[id] = (this.thinking[id] ?? '') + e.text;
        break;
      case 'delta':
        delete this.status[id]; // respons mengalir lagi: info "retrying…" sudah basi
        this.running[id] = (this.running[id] ?? '') + e.text;
        break;
      case 'permission':
        this.perm[id] = [...(this.perm[id] ?? []), e.request]; // tool yang berjalan bersamaan bisa minta izin sekaligus
        break;
      case 'status':
        this.status[id] = e.text;
        break;
      case 'output':
        this.live = { ...this.live, [e.id]: (this.live[e.id] ?? '') + e.text };
        break;
      case 'error':
        this.error = e.message;
        break;
    }
  }

  /** Jalankan satu operasi streaming untuk sesi `id`, lalu sinkronkan state dari database. */
  private async run(id: string, op: (on: (e: TurnEvent) => void) => Promise<void>) {
    this.error = '';
    this.running[id] = '';
    delete this.suggestions[id];
    this.turnTimes[id] = { start: Date.now() };
    delete this.thinking[id];
    try {
      await op((e) => this.handle(id, e));
    } catch (e) {
      this.fail(e);
    }
    this.turnTimes[id].elapsed = Date.now() - this.turnTimes[id].start;
    delete this.running[id];
    delete this.thinking[id];
    delete this.perm[id];
    delete this.status[id];
    this.live = {};
    try {
      await this.reloadSessions();
      const folder = this.sessions.find((s) => s.id === id)?.folder;
      if (folder && this.files[folder]) void this.loadFiles(folder, true); // tool mungkin membuat/menghapus file
      if (this.activeId === id) {
        const msgs = await api.getMessages(id);
        if (this.activeId === id) this.messages = msgs;
        await this.refreshMeta(id);
      }
    } catch (e) {
      this.fail(e);
    }
    // pesan yang antre dikirim sebagai giliran berikutnya
    const [next, ...rest] = this.queued[id] ?? [];
    if (rest.length) this.queued[id] = rest;
    else delete this.queued[id];
    const session = this.sessions.find((s) => s.id === id);
    if (next && session) await this.send(session, next.text, [], next.pasted);
    else if (!this.error) void this.suggest(id);
  }

  /** Dipanggil tombol kirim / Enter. Sesi project tanpa folder memunculkan alert dulu. */
  /** sessionId -> pesan yang menunggu giliran selesai; dikirim satu per satu sesudahnya */
  queued = $state<Record<string, { text: string; pasted: Pasted[] }[]>>({});

  get queue() {
    return this.queued[this.activeId ?? ''] ?? [];
  }

  /** Pesan saat agent bekerja: dikirim sebagai giliran berikutnya, begitu yang sekarang selesai. */
  enqueue() {
    const a = this.active;
    const text = this.input.trim();
    if (!a || (!text && !this.pasted.length) || !(a.id in this.running) || text.startsWith('/')) return;
    this.queued[a.id] = [...(this.queued[a.id] ?? []), { text, pasted: this.pasted }];
    this.input = '';
    this.setPasted(a.id, []);
  }

  unqueue(i: number) {
    if (!this.activeId) return;
    const rest = this.queue.filter((_, n) => n !== i);
    if (rest.length) this.queued[this.activeId] = rest;
    else delete this.queued[this.activeId];
  }

  /** Pesan saat agent bekerja: disisipkan di langkah berikutnya, tanpa menghentikan giliran. */
  async steer() {
    const a = this.active;
    const text = this.input.trim();
    if (!a || !text || !(a.id in this.running) || text.startsWith('/')) return;
    this.input = '';
    try {
      await api.steer(a.id, text);
    } catch (e) {
      this.inputs[a.id] ||= text;
      this.fail(e);
    }
  }

  async submit() {
    const a = this.active;
    if (!a || (!this.input.trim() && !this.pasted.length) || a.id in this.running || this.checkingSsh) return;
    if (a.kind === 'project' && !a.folder) {
      this.folderPrompt = 'send';
      return;
    }
    if (a.folder.startsWith('ssh://') && ((await this.loginExpired(a.folder, 'send')) || this.activeId !== a.id)) return;
    const text = this.input;
    const pasted = this.pasted;
    this.input = '';
    this.setPasted(a.id, []);
    // Gagal sebelum pesan tersimpan: kembalikan, jangan sampai ketikan dan lampiran hilang.
    if (!(await this.send(a, text, [], pasted))) {
      this.inputs[a.id] ||= text;
      if (!this.pastedDrafts[a.id]?.length) this.setPasted(a.id, pasted);
    }
  }

  /** Password SSH sudah tidak berlaku: buka form login sebelum ada yang dikirim. */
  private async loginExpired(folder: string, prompt: boolean | 'send'): Promise<boolean> {
    this.checkingSsh = true;
    try {
      if (!(await api.sshNeedsPassword(folder))) return false;
      this.folderPrompt = prompt;
      return true;
    } catch (e) {
      this.fail(e);
      return false;
    } finally {
      this.checkingSsh = false;
    }
  }

  /** true kalau pesan user sempat tersimpan. */
  private async send(a: Session, text: string, extraFiles: string[] = [], pasted: Pasted[] = []): Promise<boolean> {
    let attachments: string[] = [];
    if (a.kind === 'project') {
      await this.loadFiles(a.folder);
      attachments = extractTags(text, new Set([...(this.files[a.folder] ?? []), ...extraFiles]));
    }
    let saved = false;
    await this.run(a.id, (on) =>
      api.sendMessage(a.id, text, attachments, pasted, (e) => {
        // ringkasan kompaksi juga berperan "user", tapi bukan pesan yang dikirim
        if (e.type === 'saved' && e.message.role === 'user' && e.message.parts[0]?.type !== 'summary') saved = true;
        on(e);
      }),
    );
    return saved;
  }

  // ---- edit pesan ----
  /** Edit yang menunggu pilihan user karena ada file yang bisa dikembalikan. */
  rewindAsk = $state<{ sessionId: string; message: Message; text: string; preview: RewindPreview } | null>(null);

  /** true kalau edit diterima (langsung dikirim ulang, atau menunggu pilihan di dialog). */
  async editMessage(message: Message, text: string): Promise<boolean> {
    const a = this.active;
    if (!a || (!text.trim() && !pastedOf(message).length) || a.id in this.running) return false;
    // Dicek sebelum riwayat dipotong, supaya teks tidak hilang karena belum bisa dikirim.
    if (!a.providerId || !a.model) {
      this.error = 'Select a model first';
      return false;
    }
    // juga sebelum dipotong: login dulu, baru kirim ulang
    if (a.folder.startsWith('ssh://') && (await this.loginExpired(a.folder, true))) return false;
    try {
      const preview = await api.rewindPreview(a.id, message.id);
      if (preview.files.length) this.rewindAsk = { sessionId: a.id, message, text, preview };
      else void this.resend(a.id, message, text, false);
      return true;
    } catch (e) {
      this.fail(e);
      return false;
    }
  }

  async resend(sessionId: string, message: Message, text: string, restoreFiles: boolean) {
    this.rewindAsk = null;
    const a = this.sessions.find((s) => s.id === sessionId);
    if (!a) return;
    try {
      await api.rewind(sessionId, message.id, restoreFiles);
      if (this.activeId === sessionId) this.messages = await api.getMessages(sessionId);
      if (a.kind === 'project') await this.loadFiles(a.folder, true); // rewind bisa menghapus file
    } catch (e) {
      this.fail(e);
      return;
    }
    const previous = message.parts.flatMap((p) => (p.type === 'file' && !p.pasted ? [p.path] : []));
    const present = new Set(this.files[a.folder] ?? []);
    const pasted = pastedOf(message);
    if (!(await this.send(a, text, previous.filter((p) => present.has(p)), pasted))) {
      this.inputs[sessionId] = text;
      this.setPasted(sessionId, pasted);
    }
  }

  /** Dari alert: pilih folder, lalu lanjutkan pengiriman yang tertunda. */
  async confirmFolderPrompt() {
    const send = this.folderPrompt === 'send';
    this.folderPrompt = false;
    if ((await this.chooseLocalFolder()) && send) await this.submit();
  }

  async clear() {
    const id = this.activeId;
    if (!id || id in this.running) return;
    try {
      await api.clear(id);
      const messages = await api.getMessages(id);
      if (this.activeId === id) this.messages = messages;
      await this.refreshMeta(id);
    } catch (e) {
      this.fail(e);
    }
  }

  async compact() {
    const id = this.activeId;
    if (!id || id in this.running) return;
    await this.run(id, (on) => api.compact(id, on));
  }

  async respond(decision: Decision) {
    const id = this.activeId;
    const [req, ...rest] = (id && this.perm[id]) || [];
    if (!id || !req) return;
    if (rest.length) this.perm[id] = rest;
    else delete this.perm[id];
    try {
      await api.respondPermission(req.id, decision);
    } catch (e) {
      this.fail(e);
    }
  }

  stop() {
    if (!this.activeId) return;
    delete this.queued[this.activeId]; // berhenti berarti antrean ikut dibatalkan
    this.skipSuggest.add(this.activeId);
    api.stop(this.activeId).catch((e) => this.fail(e));
  }
}

export const store = new Store();
