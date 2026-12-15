import { open } from '@tauri-apps/plugin-dialog';
import { api, errText } from './api';
import type { ContextUsage, Kind, Message, Model, Provider, Session, TurnEvent } from './types';

class Store {
  providers = $state<Provider[]>([]);
  models = $state<Record<string, Model[]>>({});
  sessions = $state<Session[]>([]);
  activeId = $state<string | null>(null);
  messages = $state<Message[]>([]);
  ctx = $state<ContextUsage | null>(null);
  /** sessionId -> teks jawaban yang sedang di-stream */
  running = $state<Record<string, string>>({});
  error = $state('');
  showProviders = $state(false);
  ready = $state(false);

  get active(): Session | null {
    return this.sessions.find((s) => s.id === this.activeId) ?? null;
  }
  get busy(): boolean {
    return this.activeId !== null && this.activeId in this.running;
  }
  get draft(): string {
    return this.activeId ? (this.running[this.activeId] ?? '') : '';
  }

  fail(e: unknown) {
    this.error = errText(e);
  }

  async init() {
    try {
      await this.reloadProviders();
      await this.reloadSessions();
      if (this.sessions[0]) await this.select(this.sessions[0].id);
      else if (this.providers.length === 0) this.showProviders = true;
    } catch (e) {
      this.fail(e);
    }
    this.ready = true;
  }

  // ---- providers ----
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

  async newSession() {
    try {
      const folder = await open({ directory: true, title: 'Pilih folder project' });
      if (typeof folder !== 'string') return;
      const d = this.defaultModel();
      const s = await api.createSession(folder, d.providerId, d.model);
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
    try {
      const [msgs, ctx] = await Promise.all([api.getMessages(id), api.contextUsage(id)]);
      if (this.activeId === id) {
        this.messages = msgs;
        this.ctx = ctx;
      }
    } catch (e) {
      this.fail(e);
    }
  }

  async refreshCtx() {
    if (!this.activeId) return;
    try {
      this.ctx = await api.contextUsage(this.activeId);
    } catch (e) {
      this.fail(e);
    }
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

  async setTools(enabled: boolean) {
    const id = this.activeId;
    if (!id) return;
    try {
      await api.setSessionTools(id, enabled);
      await this.reloadSessions();
      await this.refreshCtx();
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

  // ---- chat ----
  async send(text: string) {
    const id = this.activeId;
    if (!id || id in this.running || !text.trim()) return;
    this.error = '';
    this.running[id] = '';
    const onEvent = (e: TurnEvent) => {
      if (e.type === 'saved') {
        if (this.activeId === id) this.messages.push(e.message);
        // pesan assistant sudah tersimpan: teks yang sedang mengalir sudah masuk ke dalamnya
        if (e.message.role === 'assistant') this.running[id] = '';
      }
      else if (e.type === 'delta') this.running[id] = (this.running[id] ?? '') + e.text;
      else if (e.type === 'error') this.error = e.message;
    };
    try {
      await api.sendMessage(id, text, onEvent);
    } catch (e) {
      this.fail(e);
    }
    delete this.running[id];
    await this.reloadSessions();
    if (this.activeId === id) {
      try {
        const [msgs, ctx] = await Promise.all([api.getMessages(id), api.contextUsage(id)]);
        if (this.activeId === id) {
          this.messages = msgs;
          this.ctx = ctx;
        }
      } catch (e) {
        this.fail(e);
      }
    }
  }

  stop() {
    if (this.activeId) api.stop(this.activeId).catch((e) => this.fail(e));
  }
}

export const store = new Store();
