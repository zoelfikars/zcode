import type { ApiAuth, ApiBody, ApiCollection, ApiEnv, ApiHistoryItem, ApiRequest, ApiResponse, ApiStoreData, FormItem, KvItem } from './types';
import { api, errText } from './api';

export const uid = () => Math.random().toString(36).slice(2, 10);
export const kv = (key = '', value = '', enabled = true, secret = false): KvItem => ({ id: uid(), key, value, enabled, secret });
export const formItem = (key = '', value = '', kind: 'text' | 'file' = 'text', enabled = true): FormItem => ({ id: uid(), key, value, kind, enabled });

export function blankReq(name = 'New Request'): ApiRequest {
  return {
    id: uid(), name, method: 'GET', url: '',
    params: [], headers: [], auth: { type: 'none' }, body: { type: 'none' }, insecure: false,
  };
}

export const cloneReq = (r: ApiRequest): ApiRequest => JSON.parse(JSON.stringify(r));

export function syncUrlWithParams(url: string, params: KvItem[]): string {
  const hashIdx = url.indexOf('#');
  const hash = hashIdx >= 0 ? url.slice(hashIdx) : '';
  const noHash = hashIdx >= 0 ? url.slice(0, hashIdx) : url;
  const qIdx = noHash.indexOf('?');
  const base = qIdx >= 0 ? noHash.slice(0, qIdx) : noHash;
  const active = params.filter((p) => p.enabled && p.key);
  if (!active.length) return base + hash;
  const qs = active.map((p) => `${encodeURIComponent(p.key)}=${encodeURIComponent(p.value)}`).join('&');
  return `${base}?${qs}${hash}`;
}

export function parseParamsFromUrl(url: string): KvItem[] {
  const noHash = url.split('#')[0];
  const qIdx = noHash.indexOf('?');
  if (qIdx < 0) return [];
  const raw = noHash.slice(qIdx + 1);
  if (!raw) return [];
  return raw.split('&').map((part) => {
    const eq = part.indexOf('=');
    const k = eq >= 0 ? part.slice(0, eq) : part;
    const v = eq >= 0 ? part.slice(eq + 1) : '';
    const dec = (s: string) => { try { return decodeURIComponent(s.replace(/\+/g, ' ')); } catch { return s; } };
    return kv(dec(k), dec(v), true);
  });
}

export function resolveVars(input: string, vars: Record<string, string>): string {
  return input.replace(/\{\{([^}]+)\}\}/g, (m, k) => {
    const key = k.trim();
    if (key === '$timestamp') return String(Math.floor(Date.now() / 1000));
    if (key === '$isoTimestamp') return new Date().toISOString();
    if (key === '$uuid') return crypto.randomUUID();
    return key in vars ? vars[key] : m;
  });
}

export function resolveRequest(req: ApiRequest, env: ApiEnv | undefined): ApiRequest {
  const vars: Record<string, string> = {};
  for (const v of env?.vars ?? []) if (v.enabled && !v.secret && v.key.trim()) vars[v.key.trim()] = v.value;
  const sub = (s: string) => resolveVars(s, vars);
  const subKv = (list: KvItem[]) => list.map((x) => ({ ...x, key: sub(x.key), value: sub(x.value) }));
  const auth: ApiAuth =
    req.auth.type === 'bearer' ? { type: 'bearer', token: sub(req.auth.token) }
      : req.auth.type === 'basic' ? { type: 'basic', username: sub(req.auth.username), password: sub(req.auth.password) }
        : req.auth.type === 'apikey' ? { ...req.auth, key: sub(req.auth.key), value: sub(req.auth.value) }
          : { type: 'none' };
  const body: ApiBody =
    req.body.type === 'raw' ? { ...req.body, text: sub(req.body.text) }
      : req.body.type === 'urlencoded' ? { type: 'urlencoded', items: subKv(req.body.items) }
        : req.body.type === 'formdata' ? { type: 'formdata', items: req.body.items.map((x) => ({ ...x, key: sub(x.key), value: x.kind === 'text' ? sub(x.value) : x.value })) }
          : { type: 'none' };
  const url = syncUrlWithParams(sub(req.url), subKv(req.params));
  return { ...req, url, params: [], headers: subKv(req.headers), auth, body };
}

function tokenizeShell(cmd: string): string[] {
  const cleaned = cmd.replace(/\\\r?\n/g, ' ').trim();
  const out: string[] = [];
  let cur = '';
  let quote: '"' | "'" | null = null;
  let has = false;
  for (let i = 0; i < cleaned.length; i++) {
    const c = cleaned[i];
    if (quote) {
      if (c === quote) quote = null;
      else if (quote === '"' && c === '\\' && i + 1 < cleaned.length) { cur += cleaned[++i]; }
      else cur += c;
      has = true;
    } else if (c === '"' || c === "'") {
      quote = c; has = true;
    } else if (/\s/.test(c)) {
      if (has) { out.push(cur); cur = ''; has = false; }
    } else if (c === '\\' && i + 1 < cleaned.length) {
      cur += cleaned[++i]; has = true;
    } else {
      cur += c; has = true;
    }
  }
  if (has) out.push(cur);
  return out;
}

export function parseCurl(input: string): ApiRequest {
  const tokens = tokenizeShell(input);
  if (!tokens.length) throw new Error('Empty cURL command');
  let i = tokens[0].toLowerCase() === 'curl' ? 1 : 0;
  const req = blankReq('Imported cURL');
  let methodSet = false;
  const rawBodies: string[] = [];
  const formItems: FormItem[] = [];

  const next = () => tokens[++i] ?? '';
  for (; i < tokens.length; i++) {
    const t = tokens[i];
    if (t === '-X' || t === '--request') {
      req.method = next().toUpperCase() || 'GET';
      methodSet = true;
    } else if (t === '-H' || t === '--header') {
      const h = next();
      const idx = h.indexOf(':');
      if (idx > 0) {
        const k = h.slice(0, idx).trim();
        const v = h.slice(idx + 1).trim();
        if (k.toLowerCase() === 'authorization' && v.toLowerCase().startsWith('bearer ')) {
          req.auth = { type: 'bearer', token: v.slice(7).trim() };
        } else {
          req.headers.push(kv(k, v));
        }
      }
    } else if (t === '-u' || t === '--user') {
      const u = next();
      const idx = u.indexOf(':');
      req.auth = { type: 'basic', username: idx >= 0 ? u.slice(0, idx) : u, password: idx >= 0 ? u.slice(idx + 1) : '' };
    } else if (t === '-d' || t === '--data' || t === '--data-raw' || t === '--data-binary' || t === '--data-urlencode') {
      rawBodies.push(next());
    } else if (t === '-F' || t === '--form') {
      const f = next();
      const idx = f.indexOf('=');
      if (idx > 0) {
        const k = f.slice(0, idx);
        const v = f.slice(idx + 1);
        if (v.startsWith('@')) formItems.push(formItem(k, v.slice(1), 'file'));
        else formItems.push(formItem(k, v, 'text'));
      }
    } else if (t === '-k' || t === '--insecure') {
      req.insecure = true;
    } else if (!t.startsWith('-') && !req.url) {
      req.url = t;
    }
  }
  if (!req.url) throw new Error('No URL found in cURL command');
  req.params = parseParamsFromUrl(req.url);
  if (formItems.length) {
    if (!methodSet) req.method = 'POST';
    req.body = { type: 'formdata', items: formItems };
  } else if (rawBodies.length) {
    if (!methodSet) req.method = 'POST';
    const joined = rawBodies.join('&');
    const ct = req.headers.find((h) => h.key.toLowerCase() === 'content-type')?.value.toLowerCase() ?? '';
    if (ct.includes('x-www-form-urlencoded')) {
      req.body = {
        type: 'urlencoded',
        items: joined.split('&').map((p) => {
          const eq = p.indexOf('=');
          return kv(eq >= 0 ? decodeURIComponent(p.slice(0, eq)) : p, eq >= 0 ? decodeURIComponent(p.slice(eq + 1)) : '');
        }),
      };
    } else {
      const trimmed = joined.trim();
      const format = ct.includes('json') || trimmed.startsWith('{') || trimmed.startsWith('[') ? 'json' : ct.includes('xml') ? 'xml' : 'text';
      req.body = { type: 'raw', format, text: joined };
    }
  }
  try {
    const u = new URL(req.url.includes('://') ? req.url : `http://${req.url}`);
    req.name = `${req.method} ${u.pathname === '/' ? u.host : u.pathname}`;
  } catch { /* abaikan */ }
  return req;
}

export function toCurl(req: ApiRequest): string {
  const q = (s: string) => `'${s.replace(/'/g, `'\\''`)}'`;
  const parts = [`curl -X ${req.method} ${q(syncUrlWithParams(req.url, req.params) || 'http://localhost')}`];
  for (const h of req.headers) if (h.enabled && h.key.trim()) parts.push(`-H ${q(`${h.key}: ${h.value}`)}`);
  if (req.auth.type === 'bearer' && req.auth.token) parts.push(`-H ${q(`Authorization: Bearer ${req.auth.token}`)}`);
  else if (req.auth.type === 'basic') parts.push(`-u ${q(`${req.auth.username}:${req.auth.password}`)}`);
  else if (req.auth.type === 'apikey' && req.auth.addTo === 'header' && req.auth.key) parts.push(`-H ${q(`${req.auth.key}: ${req.auth.value}`)}`);
  if (req.body.type === 'raw' && req.body.text) parts.push(`-d ${q(req.body.text)}`);
  else if (req.body.type === 'urlencoded') {
    for (const i of req.body.items) if (i.enabled && i.key) parts.push(`--data-urlencode ${q(`${i.key}=${i.value}`)}`);
  } else if (req.body.type === 'formdata') {
    for (const i of req.body.items) if (i.enabled && i.key) parts.push(`-F ${q(`${i.key}=${i.kind === 'file' ? '@' : ''}${i.value}`)}`);
  }
  if (req.insecure) parts.push('-k');
  return parts.join(' \\\n  ');
}

export class ApiProjectState {
  data = $state<ApiStoreData>({ collections: [], environments: [], activeEnvId: null, history: [] });
  draft = $state<ApiRequest>(blankReq());
  activeSavedId = $state<string | null>(null);
  response = $state.raw<ApiResponse | null>(null);
  error = $state('');
  sending = $state(false);
  loaded = $state(false);
  private saveTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(readonly folder: string) {}

  get activeEnv(): ApiEnv | undefined {
    return this.data.environments.find((e) => e.id === this.data.activeEnvId);
  }

  async load() {
    try {
      const d = await api.apiLoad(this.folder);
      this.data = d;
      if (!this.data.collections.length) {
        this.data.collections = [{ id: uid(), name: 'Default', requests: [] }];
      }
      const first = this.data.collections.find((c) => c.requests.length)?.requests[0];
      if (first) {
        this.draft = cloneReq(first);
        this.activeSavedId = first.id;
      }
      this.loaded = true;
    } catch (e) {
      this.error = errText(e);
      this.loaded = true;
    }
  }

  scheduleSave() {
    if (!this.loaded) return;
    clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(() => void this.flush(), 250);
  }

  async flush() {
    clearTimeout(this.saveTimer);
    this.saveTimer = undefined;
    try {
      await api.apiSave(this.folder, $state.snapshot(this.data));
      for (const env of this.data.environments) {
        for (const v of env.vars) {
          if (v.secret && v.value) v.hasValue = true;
          else if (!v.secret) v.hasValue = !!v.value;
        }
      }
    } catch (e) {
      this.error = errText(e);
    }
  }

  openRequest(r: ApiRequest, savedId: string | null) {
    this.draft = cloneReq(r);
    this.activeSavedId = savedId;
    this.response = null;
    this.error = '';
  }

  saveCurrentToCollection(collectionId: string, name?: string) {
    const col = this.data.collections.find((c) => c.id === collectionId) ?? this.data.collections[0];
    if (!col) return;
    if (name !== undefined) this.draft.name = name.trim() || this.draft.url || 'Untitled';
    const copy = cloneReq(this.draft);
    const existingCol = this.data.collections.find((c) => c.requests.some((r) => r.id === copy.id));
    if (existingCol && existingCol.id === col.id) {
      const idx = existingCol.requests.findIndex((r) => r.id === copy.id);
      existingCol.requests[idx] = copy;
    } else {
      if (existingCol) existingCol.requests = existingCol.requests.filter((r) => r.id !== copy.id);
      else copy.id = uid();
      this.draft.id = copy.id;
      col.requests = [...col.requests, copy];
    }
    this.activeSavedId = copy.id;
    this.scheduleSave();
  }

  addCollection(name: string) {
    const trimmed = name.trim();
    if (!trimmed) return;
    this.data.collections = [...this.data.collections, { id: uid(), name: trimmed, requests: [] }];
    this.scheduleSave();
  }

  deleteCollection(id: string) {
    this.data.collections = this.data.collections.filter((c) => c.id !== id);
    if (!this.data.collections.length) this.data.collections = [{ id: uid(), name: 'Default', requests: [] }];
    this.scheduleSave();
  }

  deleteRequest(colId: string, reqId: string) {
    const col = this.data.collections.find((c) => c.id === colId);
    if (!col) return;
    col.requests = col.requests.filter((r) => r.id !== reqId);
    if (this.activeSavedId === reqId) this.activeSavedId = null;
    this.scheduleSave();
  }

  addEnv(name: string) {
    const trimmed = name.trim();
    if (!trimmed) return;
    const env: ApiEnv = { id: uid(), name: trimmed, vars: [kv()] };
    this.data.environments = [...this.data.environments, env];
    this.data.activeEnvId = env.id;
    this.scheduleSave();
  }

  deleteEnv(id: string) {
    this.data.environments = this.data.environments.filter((e) => e.id !== id);
    if (this.data.activeEnvId === id) this.data.activeEnvId = null;
    this.scheduleSave();
  }

  async send() {
    if (this.sending) return;
    this.sending = true;
    this.error = '';
    if (this.saveTimer) await this.flush();
    const resolved = resolveRequest($state.snapshot(this.draft), $state.snapshot(this.activeEnv));
    const started = Date.now();
    try {
      const res = await api.apiSend(this.folder, this.data.activeEnvId, resolved);
      this.response = res;
      this.pushHistory($state.snapshot(this.draft), res.status, res.statusText, res.durationMs, res.sizeBytes, null);
    } catch (e) {
      const msg = errText(e);
      this.error = msg;
      this.response = null;
      this.pushHistory($state.snapshot(this.draft), null, 'Error', Date.now() - started, 0, msg);
    } finally {
      this.sending = false;
    }
  }

  private pushHistory(request: ApiRequest, status: number | null, statusText: string, durationMs: number, sizeBytes: number, error: string | null) {
    const item: ApiHistoryItem = { id: uid(), timestamp: Date.now(), request: cloneReq(request), status, statusText, durationMs, sizeBytes, error };
    this.data.history = [item, ...this.data.history].slice(0, 50);
    this.scheduleSave();
  }
}

const cache = new Map<string, ApiProjectState>();
export function apiState(folder: string): ApiProjectState {
  let s = cache.get(folder);
  if (!s) {
    s = new ApiProjectState(folder);
    cache.set(folder, s);
    void s.load();
  }
  return s;
}
