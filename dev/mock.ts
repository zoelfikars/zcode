// Mock minimal untuk window.__TAURI_INTERNALS__ supaya UI bisa dilihat di browser biasa.
// Meniru protokol event backend: saved / delta / usage / permission / status / done / error.

type Any = any;
const now = Date.now();
const id = () => Math.random().toString(36).slice(2, 10);
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

const providers = [
  { id: 'p1', name: '9router', kind: 'openai', baseUrl: 'http://localhost:20128/v1', hasKey: true },
  { id: 'p2', name: 'Anthropic', kind: 'anthropic', baseUrl: 'https://api.anthropic.com', hasKey: true },
];
const models: Record<string, Any[]> = {
  p1: ['cc/claude-sonnet-5-5', 'cc/claude-opus-5-5', 'gh/gpt-5', 'glm/glm-4.6', 'kimi/kimi-k2'].map((m) => ({
    providerId: 'p1', id: m, contextWindow: m.includes('gpt-5') ? 400000 : m.includes('claude') ? 200000 : 128000, contextSource: 'table',
  })),
  p2: ['claude-sonnet-5-5', 'claude-haiku-5-5'].map((m) => ({ providerId: 'p2', id: m, contextWindow: 200000, contextSource: 'api' })),
};

const T = (text: string) => ({ type: 'text', text });
const call = (cid: string, name: string, args: Any) => ({ type: 'tool_call', id: cid, name, args });
const res = (cid: string, content: string, isError = false) => ({ type: 'tool_result', id: cid, content, isError });
let t0 = now - 600000;
const msg = (role: string, parts: Any[]) => ({
  id: id(), role, parts, createdAt: (t0 += 20000),
  text: parts.filter((p) => p.type === 'text').map((p) => p.text).join(''),
});

const sessions: Any[] = [
  { id: 's1', title: 'Tambah izin untuk tool menulis', folder: 'C:\\Users\\dev\\Projects\\zcode', providerId: 'p1', model: 'cc/claude-sonnet-5-5', createdAt: now - 900000, updatedAt: now - 1000, tools: true, permission: 'ask' },
  { id: 's2', title: 'Kompaksi context', folder: 'C:\\Users\\dev\\Projects\\zcode', providerId: 'p1', model: 'cc/claude-opus-5-5', createdAt: now - 800000, updatedAt: now - 90000, tools: true, permission: 'accept_edits' },
  { id: 's3', title: 'Refactor auth service', folder: 'C:\\Users\\dev\\Projects\\esuka', providerId: 'p2', model: 'claude-sonnet-5-5', createdAt: now - 700000, updatedAt: now - 7200000, tools: true, permission: 'ask' },
  { id: 's4', title: 'Fix bug login', folder: 'C:\\Users\\dev\\Projects\\esuka', providerId: 'p2', model: 'claude-haiku-5-5', createdAt: now - 600000, updatedAt: now - 9200000, tools: false, permission: 'ask' },
];
const messages: Record<string, Any[]> = {
  s1: [
    msg('user', [T('Tambahkan validasi di fungsi `add_provider` supaya base URL kosong ditolak.')]),
    msg('assistant', [T('Saya lihat dulu implementasinya.'), call('c1', 'grep', { pattern: 'fn add_provider', path: 'crates/core/src' })]),
    msg('tool', [res('c1', 'crates/core/src/db.rs:71: pub fn add_provider(&self, name: &str, kind: Kind, base_url: &str, api_key: &str) -> Result<Provider> {')]),
    msg('assistant', [call('c2', 'read', { path: 'crates/core/src/db.rs', offset: 71, limit: 8 })]),
    msg('tool', [res('c2', '    71\t    pub fn add_provider(&self, name: &str, kind: Kind, base_url: &str, api_key: &str) -> Result<Provider> {\n    72\t        let (name, base_url) = (name.trim(), base_url.trim().trim_end_matches(\'/\'));\n    73\t        let id = new_id();')]),
    msg('assistant', [
      T('Belum ada validasi. Saya tambahkan sekarang:'),
      call('c3', 'edit', {
        path: 'crates/core/src/db.rs',
        old_string: "        let (name, base_url) = (name.trim(), base_url.trim().trim_end_matches('/'));\n        let id = new_id();",
        new_string: "        let (name, base_url) = (name.trim(), base_url.trim().trim_end_matches('/'));\n        if name.is_empty() || base_url.is_empty() {\n            return Err(Error::msg(\"nama dan base URL wajib diisi\"));\n        }\n        let id = new_id();",
      }),
    ]),
    msg('tool', [res('c3', 'Edited crates/core/src/db.rs (1 replacement)')]),
    msg('assistant', [call('c4', 'bash', { command: 'cargo test -p zcode-core' })]),
    msg('tool', [res('c4', 'running 20 tests\ntest result: ok. 20 passed; 0 failed\n')]),
    msg('assistant', [call('c5', 'write', { path: 'notes/danger.txt', content: 'x' })]),
    msg('tool', [res('c5', 'The user denied permission for this action. Do not retry it; explain what you wanted to do and ask how to proceed.', true)]),
    msg('assistant', [T('Validasi sudah ditambahkan dan semua tes lulus.\n\n```rust\nif name.is_empty() || base_url.is_empty() {\n    return Err(Error::msg("nama dan base URL wajib diisi"));\n}\n```\n\nSaya tidak jadi membuat `notes/danger.txt` karena kamu menolaknya.')]),
  ],
  s2: [
    msg('user', [T('lanjutkan kompaksi')]),
    msg('user', [{ type: 'summary', text: '- Goal: tambah kompaksi context.\n- Files: `compact.rs`, `chat.rs`.\n- Next: UI tombol Compact.' }]),
    msg('user', [T('Ok, sekarang tombolnya di mana?')]),
    msg('assistant', [T('Ada di popup context (ikon cincin) dan lewat `/compact`.')]),
  ],
  s3: [], s4: [],
};

let pendingResolve: ((d: string) => void) | null = null;

const emit = (ch: Any, e: Any) => ch.onmessage?.(e);
async function streamText(ch: Any, text: string) {
  for (const w of text.match(/\S+\s*/g) ?? []) { emit(ch, { type: 'delta', text: w }); await sleep(25); }
}

async function sendMessage(a: Any) {
  const s = sessions.find((x) => x.id === a.sessionId)!;
  const ch = a.onEvent;
  const um = msg('user', [T(a.text)]);
  messages[s.id].push(um);
  emit(ch, { type: 'saved', message: um });
  await sleep(300);
  await streamText(ch, 'Baik, saya buat file `hello.txt` dulu. ');
  const c = call('n' + id(), 'write', { path: 'hello.txt', content: 'halo dari zcode\nbaris kedua\n' });
  const am = msg('assistant', [T('Baik, saya buat file `hello.txt` dulu. '), c]);
  messages[s.id].push(am);
  emit(ch, { type: 'saved', message: am });
  const auto = s.permission === 'bypass' || s.permission === 'accept_edits';
  let ok = auto;
  if (!auto) {
    emit(ch, { type: 'permission', request: { id: 'r' + id(), toolCallId: c.id, tool: 'write', args: c.args } });
    const d = await new Promise<string>((r) => (pendingResolve = r));
    ok = d !== 'deny';
  }
  const tm = msg('tool', [ok ? res(c.id, 'Created hello.txt (2 lines)') : res(c.id, 'The user denied permission for this action. Do not retry it; explain what you wanted to do and ask how to proceed.', true)]);
  messages[s.id].push(tm);
  emit(ch, { type: 'saved', message: tm });
  await sleep(200);
  const final = ok ? 'Selesai: `hello.txt` sudah dibuat.' : 'Oke, saya tidak membuat file itu.';
  await streamText(ch, final);
  const fm = msg('assistant', [T(final)]);
  messages[s.id].push(fm);
  emit(ch, { type: 'saved', message: fm });
  s.updatedAt = Date.now();
  emit(ch, { type: 'done' });
}

async function compact(a: Any) {
  const ch = a.onEvent;
  emit(ch, { type: 'status', text: 'Compacting conversation…' });
  await sleep(1200);
  const m = msg('user', [{ type: 'summary', text: '- Goal: demo kompaksi.\n- Keputusan: pakai ringkasan.' }]);
  messages[a.sessionId].push(m);
  emit(ch, { type: 'saved', message: m });
  emit(ch, { type: 'done' });
}

const handlers: Record<string, (a: Any) => Any> = {
  list_providers: () => providers,
  list_models: (a) => models[a.providerId] ?? [],
  refresh_models: (a) => models[a.providerId] ?? [],
  add_provider: (a) => ({ id: id(), name: a.name, kind: a.kind, baseUrl: a.baseUrl, hasKey: !!a.apiKey }),
  delete_provider: () => null,
  set_model_window: () => null,
  list_sessions: () => [...sessions].sort((x, y) => y.updatedAt - x.updatedAt),
  create_session: (a) => {
    const s = { id: id(), title: 'New chat', folder: a.folder, providerId: a.providerId, model: a.model, createdAt: Date.now(), updatedAt: Date.now(), tools: true, permission: 'ask' };
    sessions.push(s); messages[s.id] = []; return s;
  },
  rename_session: (a) => { sessions.find((s) => s.id === a.id)!.title = a.title; },
  delete_session: (a) => { sessions.splice(sessions.findIndex((s) => s.id === a.id), 1); },
  set_session_model: (a) => { Object.assign(sessions.find((s) => s.id === a.id)!, { providerId: a.providerId, model: a.model }); },
  set_session_tools: (a) => { sessions.find((s) => s.id === a.id)!.tools = a.enabled; },
  set_session_permission: (a) => { sessions.find((s) => s.id === a.id)!.permission = a.mode; },
  get_messages: (a) => messages[a.sessionId] ?? [],
  context_usage: (a) => {
    const n = (messages[a.sessionId] ?? []).length;
    return {
      window: 200000, used: 4000 + n * 7000, exact: n > 2, systemTokens: 420, instructionTokens: 860, toolTokens: 1180,
      messageTokens: n * 6500,
      instructions: [{ path: 'C:\\Users\\dev\\Projects\\zcode\\AGENTS.md', scope: 'project', tokens: 860 }],
    };
  },
  git_branch: () => 'main',
  send_message: sendMessage,
  compact_session: compact,
  respond_permission: (a) => { pendingResolve?.(a.decision); pendingResolve = null; },
  reset_permissions: () => null,
  stop_generation: () => null,
  'plugin:dialog|open': () => 'C:\\Users\\dev\\Projects\\newproj',
};

let cb = 0;
(window as Any).__TAURI_INTERNALS__ = {
  invoke: async (cmd: string, args: Any = {}) => {
    const h = handlers[cmd];
    if (!h) throw `mock: perintah tidak dikenal: ${cmd}`;
    return h(args);
  },
  transformCallback: () => ++cb,
  unregisterCallback: () => {},
};
