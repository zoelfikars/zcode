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
  { id: 's1', title: 'Tambah izin untuk tool menulis', folder: 'C:\\Users\\dev\\Projects\\zcode', providerId: 'p1', model: 'cc/claude-sonnet-5-5', createdAt: now - 900000, updatedAt: now - 1000, kind: 'project', permission: 'ask' },
  { id: 's2', title: 'Kompaksi context', folder: 'C:\\Users\\dev\\Projects\\zcode', providerId: 'p1', model: 'cc/claude-opus-5-5', createdAt: now - 800000, updatedAt: now - 90000, kind: 'project', permission: 'accept_edits' },
  { id: 's3', title: 'Refactor auth service', folder: 'C:\\Users\\dev\\Projects\\esuka', providerId: 'p2', model: 'claude-sonnet-5-5', createdAt: now - 700000, updatedAt: now - 7200000, kind: 'project', permission: 'ask' },
  { id: 's4', title: 'Fix bug login', folder: 'C:\\Users\\dev\\Projects\\esuka', providerId: 'p2', model: 'claude-haiku-5-5', createdAt: now - 600000, updatedAt: now - 9200000, kind: 'project', permission: 'ask' },
  { id: 's5', title: 'Rust vs Go', folder: '', providerId: 'p1', model: 'cc/claude-sonnet-5-5', createdAt: now - 500000, updatedAt: now - 300000, kind: 'chat', permission: 'ask' },
  { id: 's6', title: 'Sesi tanpa folder', folder: '', providerId: 'p1', model: 'cc/claude-sonnet-5-5', createdAt: now - 400000, updatedAt: now - 200000, kind: 'project', permission: 'ask' },
];
// sesi demo: chat biasa (s5) dan project tanpa folder (s6)
const messages: Record<string, Any[]> = {
  s5: [msg('user', [T('Apa bedanya Rust dan Go?')]), msg('assistant', [T('Rust fokus pada keamanan memori tanpa GC; Go fokus pada kesederhanaan dan concurrency.')])],
  s6: [],
  s1: [
    msg('user', [T('Tambahkan validasi di fungsi `add_provider` supaya base URL kosong ditolak.')]),
    msg('assistant', [call('p1', 'update_plan', { title: 'Validasi base URL di add_provider.', items: [{ content: 'Cari implementasinya', status: 'completed' }, { content: 'Tambah validasi', status: 'completed' }, { content: 'Jalankan tes', status: 'completed' }] })]),
    msg('tool', [res('p1', 'Plan updated')]),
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

const settings: Record<string, string> = {};
const termCh: Record<string, Any> = {};
let pendingResolve: ((d: string) => void) | null = null;

let mcpServers: Any[] = [];
let mockSkills: Any[] = [];
const emit = (ch: Any, e: Any) => ch.onmessage?.(e);
async function streamText(ch: Any, text: string) {
  for (const w of text.match(/\S+\s*/g) ?? []) { emit(ch, { type: 'delta', text: w }); await sleep(25); }
}

async function sendMessage(a: Any) {
  const s = sessions.find((x) => x.id === a.sessionId)!;
  const ch = a.onEvent;
  const um = msg('user', [T(a.text), ...(a.pasted ?? []).map((p: Any) => (p.type === 'image' ? p : { type: 'file', path: p.name, content: p.content, pasted: true })), ...(a.attachments ?? []).map((p: string) => ({ type: 'file', path: p, content: '…' }))]);
  messages[s.id].push(um);
  emit(ch, { type: 'saved', message: um });
  await sleep(300);
  if (a.text.includes('mikir')) {
    for (const w of 'Pengguna minta saya berpikir. Saya uraikan dulu langkahnya sebelum menjawab.'.match(/\S+\s*/g) ?? []) { emit(ch, { type: 'reasoning', text: w }); await sleep(120); }
  }
  await streamText(ch, 'Baik, saya buat file `hello.txt` dulu. ');
  const c = call('n' + id(), 'write', { path: 'hello.txt', content: 'halo dari zcode\nbaris kedua\n' });
  const am = msg('assistant', [...(a.text.includes('mikir') ? [{ type: 'thinking', text: 'Pengguna minta saya berpikir. Saya uraikan dulu langkahnya sebelum menjawab.' }] : []), T('Baik, saya buat file `hello.txt` dulu. '), c]);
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
  add_provider: (a) => {
    const p = { id: id(), name: a.name, kind: a.kind, baseUrl: a.baseUrl, hasKey: !!a.apiKey };
    providers.push(p);
    return p;
  },
  delete_provider: () => null,
  update_provider_key: (a) => {
    const p = providers.find((x) => x.id === a.id);
    if (p) p.hasKey = !!a.apiKey;
  },
  set_model_window: () => null,
  list_sessions: () => [...sessions].sort((x, y) => y.updatedAt - x.updatedAt),
  create_session: (a) => {
    const s = { id: id(), title: 'New chat', kind: a.kind, folder: a.kind === 'chat' ? '' : (a.folder ?? ''), providerId: a.providerId, model: a.model, createdAt: Date.now(), updatedAt: Date.now(), kind: 'project', permission: 'ask' };
    sessions.push(s); messages[s.id] = []; return s;
  },
  rename_session: (a) => { sessions.find((s) => s.id === a.id)!.title = a.title; },
  delete_session: (a) => { sessions.splice(sessions.findIndex((s) => s.id === a.id), 1); },
  set_session_model: (a) => { Object.assign(sessions.find((s) => s.id === a.id)!, { providerId: a.providerId, model: a.model }); },
  set_session_folder: (a) => { sessions.find((s) => s.id === a.id)!.folder = a.folder; },
  list_dir: (a) =>
    a.path === ''
      ? [{ name: 'crates', path: 'crates', dir: true }, { name: 'src', path: 'src', dir: true }, { name: 'AGENTS.md', path: 'AGENTS.md', dir: false }, { name: 'Cargo.toml', path: 'Cargo.toml', dir: false }]
      : [{ name: 'lib', path: a.path + '/lib', dir: true }, { name: 'main.rs', path: a.path + '/main.rs', dir: false }],
  read_file: (a) => `// ${a.path}\nfn main() {\n    println!("halo");\n}\n`,
  write_file: () => null,
  delete_path: () => null,
  rename_path: () => null,
  create_path: () => null,
  git_info: () => ({ branch: 'main', branches: ['main', 'dev'], upstream: true, ahead: 2, behind: 0, stashes: 1 }),
  git_op: (a) => { (window as Any).gitOps = [...((window as Any).gitOps ?? []), a.op]; return null; },
  git_ssh_status: () => ({ remote: 'git@github.com:zoelfikars/zcode.git', host: 'github.com', keys: [], isSsh: true, onRemote: false }),
  git_push_with_unlock: () => null,
  git_commit_message: () => 'feat: contoh pesan commit',
  term_open: (a) => { termCh[a.id] = a.onEvent; setTimeout(() => emit(a.onEvent, { type: 'output', data: '\x1b[32m(mock shell)\x1b[0m PS> ' }), 50); },
  term_write: (a) => emit(termCh[a.id], { type: 'output', data: a.data === '\r' ? '\r\nPS> ' : a.data }),
  term_resize: () => null,
  term_close: () => null,
  'plugin:window|minimize': () => null,
  'plugin:window|toggle_maximize': () => null,
  'plugin:window|close': () => null,
  git_status: () => [
    { path: 'crates/core/src/db.rs', oldPath: null, status: 'M', work: 'M', staged: false, unstaged: true },
    { path: 'src/components/GraphPane.svelte', oldPath: null, status: '?', work: '?', staged: false, unstaged: true },
    { path: 'src/lib/graph.ts', oldPath: null, status: 'A', work: 'M', staged: true, unstaged: false },
  ],
  git_diff: () => 'diff --git a/x b/x\n@@ -1,2 +1,2 @@\n fn main() {\n-    old();\n+    new();\n',
  git_show: () => 'commit abc\n src/x | 2 +-\n@@ -1 +1 @@\n-a\n+b\n',
  git_log: () => {
    const c = (hash: string, parents: string[], subject: string, refs: string[] = []) => ({ hash, parents, subject, refs, author: 'zoelfikars', time: Math.floor(now / 1000) });
    return [
      c('1111111aaaa', ['2222222bbbb', '3333333cccc'], 'Merge branch fitur', ['HEAD -> main']),
      c('3333333cccc', ['4444444dddd'], 'Add git graph pane', ['fitur']),
      c('2222222bbbb', ['4444444dddd'], 'Fix terminal focus', ['origin/main']),
      c('4444444dddd', ['5555555eeee'], 'Add read-only agent tools'),
      c('5555555eeee', [], 'Initial scaffold'),
    ];
  },
  rewind_preview: () => ({ commands: 1, files: [{ path: 'hello.txt', action: 'delete', changedSince: false }, { path: 'crates/core/src/db.rs', action: 'restore', changedSince: true }] }),
  rewind: (a) => {
    const list = messages[a.sessionId];
    list.splice(list.findIndex((m) => m.id === a.messageId));
  },
  create_command: (a) => `${a.folder ?? 'C:\\Users\\dev'}\\.zcode\\commands\\${a.name}.md`,
  list_commands: (a) => [
    { name: 'review', description: 'Review perubahan yang belum di-commit', body: 'Review perubahan yang belum di-commit. Fokus: $ARGUMENTS', scope: a.folder ? 'project' : 'global', path: 'C:\\Users\\dev\\Projects\\zcode\\.zcode\\commands\\review.md' },
  ],
  mcp_list: () => mcpServers,
  mcp_add: (a) => { const s = { id: id(), name: a.name, transport: a.transport, target: a.target, enabled: true, vars: a.vars.map((v: string[]) => v[0]), connected: true, tools: ['resolve-library-id', 'get-library-docs'], error: null }; mcpServers = [...mcpServers, s]; return s; },
  mcp_connect: (a) => mcpServers.find((s) => s.id === a.id),
  mcp_set_enabled: (a) => { mcpServers = mcpServers.map((s) => (s.id === a.id ? { ...s, enabled: a.enabled } : s)); },
  mcp_remove: (a) => { mcpServers = mcpServers.filter((s) => s.id !== a.id); },
  list_skills: () => mockSkills,
  create_skill: (a) => { mockSkills = [...mockSkills, { name: a.name, description: a.description, scope: a.scope, path: `${a.folder}\\.zcode\\skills\\${a.name}\\SKILL.md` }]; return ''; },
  list_tools: () => [
    { name: 'read', description: 'Read a text file from the project.', needsPermission: false, params: ['path', 'offset', 'limit'] },
    { name: 'edit', description: 'Replace text in a file.', needsPermission: true, params: ['path', 'old_string', 'new_string', 'replace_all'] },
    { name: 'bash', description: 'Run a shell command.', needsPermission: true, params: ['command', 'timeout'] },
  ],
  list_project_files: () => [...Array.from({ length: 5000 }, (_, i) => `lib/feature_${i % 50}/widgets/item_${i}.dart`),
'AGENTS.md', 'Cargo.toml', 'README.md', 'crates/core/src/db.rs', 'crates/core/src/chat.rs', 'crates/core/src/tools.rs', 'src/lib/store.svelte.ts', 'src/components/Composer.svelte'],
  get_setting: (a) => settings[a.key] ?? null,
  set_setting: (a) => { settings[a.key] = a.value; },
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
  api_load: () => ({ collections: [{ id: 'c1', name: 'Default', requests: [] }], environments: [], activeEnvId: null, history: [] }),
  api_save: () => null,
  api_reveal_secret: () => 'mock-secret',
  api_send: () => ({ status: 200, statusText: 'OK', headers: [['content-type', 'application/json']], body: '{"ok":true}', isBase64: false, contentType: 'application/json', durationMs: 12, sizeBytes: 11, finalUrl: 'http://localhost' }),
  send_message: sendMessage,
  browser: () => null,
  browser_subscribe: () => null,
  ssh_connect: () => '/home/dev',
  ssh_dirs: (a: Any) => (a.path === '/home/dev' ? ['project-a', 'project-b'] : a.path === '/home' ? ['dev'] : a.path === '/srv/app' ? ['src'] : []),
  ssh_disconnect: () => null,
  ssh_needs_password: () => !!(window as Any).sshExpired,
  compact_session: compact,
  clear_session: (a) => { messages[a.sessionId] = []; },
  respond_permission: (a) => { pendingResolve?.(a.decision); pendingResolve = null; },
  reset_permissions: () => null,
  stop_generation: () => null,
  'plugin:dialog|open': (a) => (a.options?.multiple ? ['C:\\Users\\dev\\Projects\\zcode\\Cargo.toml'] : 'C:\\Users\\dev\\Projects\\newproj'),
};

let cb = 0;
(window as Any).__TAURI_INTERNALS__ = {
  metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
  invoke: async (cmd: string, args: Any = {}) => {
    const h = handlers[cmd];
    if (!h) throw `mock: perintah tidak dikenal: ${cmd}`;
    return h(args);
  },
  transformCallback: () => ++cb,
  unregisterCallback: () => {},
};
