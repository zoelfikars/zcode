import { Channel, invoke } from '@tauri-apps/api/core';
import type { ContextUsage, Kind, Message, Model, PermissionMode, Provider, Session, SessionKind, ToolInfo, TurnEvent, DirEntry, TermEvent, Change, Commit, RewindPreview, CustomCommand, McpStatus, Skill, SkillRepo, Pasted, GitInfo, GitSshStatus, GitOp, Decision, ApiStoreData, ApiRequest, ApiResponse } from './types';

/** Perintah yang mengalirkan event lewat Channel (chat, kompaksi). */
function stream(cmd: string, args: Record<string, unknown>, onEvent: (e: TurnEvent) => void) {
  const ch = new Channel<TurnEvent>();
  ch.onmessage = onEvent;
  return invoke<void>(cmd, { ...args, onEvent: ch });
}

export const api = {
  listProviders: () => invoke<Provider[]>('list_providers'),
  addProvider: (name: string, kind: Kind, baseUrl: string, apiKey: string) =>
    invoke<Provider>('add_provider', { name, kind, baseUrl, apiKey }),
  deleteProvider: (id: string) => invoke<void>('delete_provider', { id }),
  updateProviderKey: (id: string, apiKey: string) => invoke<void>('update_provider_key', { id, apiKey }),
  listModels: (providerId: string) => invoke<Model[]>('list_models', { providerId }),
  refreshModels: (providerId: string) => invoke<Model[]>('refresh_models', { providerId }),
  setModelWindow: (providerId: string, model: string, window: number) =>
    invoke<void>('set_model_window', { providerId, model, window }),

  listSessions: () => invoke<Session[]>('list_sessions'),
  createSession: (kind: SessionKind, folder: string | null, providerId: string | null, model: string | null) =>
    invoke<Session>('create_session', { kind, folder, providerId, model }),
  setSessionFolder: (id: string, folder: string) => invoke<void>('set_session_folder', { id, folder }),
  sshConnect: (host: string, password: string, remember: boolean) => invoke<string>('ssh_connect', { host, password, remember }),
  sshDirs: (host: string, path: string) => invoke<string[]>('ssh_dirs', { host, path }),
  sshNeedsPassword: (folder: string) => invoke<boolean>('ssh_needs_password', { folder }),
  sshDisconnect: (host: string) => invoke<void>('ssh_disconnect', { host }),
  readAttachments: (paths: string[]) => invoke<Pasted[]>('read_attachments', { paths }),
  listProjectFiles: (folder: string) => invoke<string[]>('list_project_files', { folder }),
  listDir: (folder: string, path: string) => invoke<DirEntry[]>('list_dir', { folder, path }),
  readFile: (folder: string, path: string) => invoke<string>('read_file', { folder, path }),
  writeFile: (folder: string, path: string, content: string, expected: string | null) =>
    invoke<void>('write_file', { folder, path, content, expected }),
  createPath: (folder: string, path: string, dir: boolean) => invoke<void>('create_path', { folder, path, dir }),
  renamePath: (folder: string, from: string, to: string) => invoke<void>('rename_path', { folder, from, to }),
  deletePath: (folder: string, path: string) => invoke<void>('delete_path', { folder, path }),
  gitInfo: (folder: string) => invoke<GitInfo>('git_info', { folder }),
  gitOp: (folder: string, op: GitOp) => invoke<void>('git_op', { folder, op }),
  gitSshStatus: (folder: string) => invoke<GitSshStatus>('git_ssh_status', { folder }),
  gitPushWithUnlock: (folder: string, keyPath: string, passphrase: string, remember: boolean) =>
    invoke<void>('git_push_with_unlock', { folder, keyPath, passphrase, remember }),
  gitCommitMessage: (id: string) => invoke<string>('git_commit_message', { id }),
  termOpen: (id: string, folder: string, cols: number, rows: number, on: (e: TermEvent) => void) => {
    const onEvent = new Channel<TermEvent>();
    onEvent.onmessage = on;
    return invoke<void>('term_open', { id, folder, cols, rows, onEvent });
  },
  termWrite: (id: string, data: string) => invoke<void>('term_write', { id, data }),
  termResize: (id: string, cols: number, rows: number) => invoke<void>('term_resize', { id, cols, rows }),
  termClose: (id: string) => invoke<void>('term_close', { id }),
  gitStatus: (folder: string) => invoke<Change[]>('git_status', { folder }),
  gitDiff: (folder: string, path: string, oldPath: string | null, untracked: boolean, staged: boolean) =>
    invoke<string>('git_diff', { folder, path, oldPath, untracked, staged }),
  gitLog: (folder: string, limit: number) => invoke<Commit[]>('git_log', { folder, limit }),
  gitShow: (folder: string, hash: string) => invoke<string>('git_show', { folder, hash }),
  apiLoad: (folder: string) => invoke<ApiStoreData>('api_load', { folder }),
  apiSave: (folder: string, data: ApiStoreData) => invoke<void>('api_save', { folder, data }),
  apiRevealSecret: (envId: string, varId: string) => invoke<string>('api_reveal_secret', { envId, varId }),
  apiSend: (folder: string, envId: string | null, request: ApiRequest) => invoke<ApiResponse>('api_send', { folder, envId, request }),
  clear: (sessionId: string) => invoke<void>('clear_session', { sessionId }),
  rewindPreview: (sessionId: string, messageId: string) => invoke<RewindPreview>('rewind_preview', { sessionId, messageId }),
  rewind: (sessionId: string, messageId: string, restoreFiles: boolean) =>
    invoke<void>('rewind', { sessionId, messageId, restoreFiles }),
  listCommands: (folder: string | null) => invoke<CustomCommand[]>('list_commands', { folder }),
  createCommand: (folder: string | null, scope: 'global' | 'project', name: string, description: string, body: string) =>
    invoke<string>('create_command', { folder, scope, name, description, body }),
  mcpList: () => invoke<McpStatus[]>('mcp_list'),
  mcpAdd: (name: string, transport: 'stdio' | 'http', target: string, vars: [string, string][]) =>
    invoke<McpStatus>('mcp_add', { name, transport, target, vars }),
  mcpConnect: (id: string) => invoke<McpStatus>('mcp_connect', { id }),
  mcpSetEnabled: (id: string, enabled: boolean) => invoke<void>('mcp_set_enabled', { id, enabled }),
  mcpRemove: (id: string) => invoke<void>('mcp_remove', { id }),
  findSkills: (repo: string) => invoke<SkillRepo>('skills_find', { repo }),
  installSkills: (folder: string | null, scope: 'global' | 'project', id: string, paths: string[]) =>
    invoke<string[]>('skills_install', { folder, scope, id, paths }),
  discardSkills: (id: string) => invoke<void>('skills_discard', { id }),
  listSkills: (folder: string | null) => invoke<Skill[]>('list_skills', { folder }),
  createSkill: (folder: string | null, scope: 'global' | 'project', name: string, description: string, body: string) =>
    invoke<string>('create_skill', { folder, scope, name, description, body }),
  listTools: () => invoke<ToolInfo[]>('list_tools'),
  getSetting: (key: string) => invoke<string | null>('get_setting', { key }),
  setSetting: (key: string, value: string) => invoke<void>('set_setting', { key, value }),
  renameSession: (id: string, title: string) => invoke<void>('rename_session', { id, title }),
  deleteSession: (id: string) => invoke<void>('delete_session', { id }),
  setSessionModel: (id: string, providerId: string, model: string) =>
    invoke<void>('set_session_model', { id, providerId, model }),
  setSessionPermission: (id: string, mode: PermissionMode) => invoke<void>('set_session_permission', { id, mode }),
  getMessages: (sessionId: string) => invoke<Message[]>('get_messages', { sessionId }),
  contextUsage: (sessionId: string) => invoke<ContextUsage>('context_usage', { sessionId }),
  gitBranch: (folder: string) => invoke<string | null>('git_branch', { folder }),

  sendMessage: (sessionId: string, text: string, attachments: string[], pasted: Pasted[], on: (e: TurnEvent) => void) =>
    stream('send_message', { sessionId, text, attachments, pasted }, on),
  compact: (sessionId: string, on: (e: TurnEvent) => void) => stream('compact_session', { sessionId }, on),
  suggestNext: (sessionId: string) => invoke<string>('suggest_next', { sessionId }),
  steer: (sessionId: string, text: string) => invoke<void>('steer_message', { sessionId, text }),
  stop: (sessionId: string) => invoke<void>('stop_generation', { sessionId }),
  respondPermission: (requestId: string, decision: Decision) =>
    invoke<void>('respond_permission', { requestId, decision }),
  resetPermissions: (sessionId: string) => invoke<void>('reset_permissions', { sessionId }),
};

export const errText = (e: unknown) => (typeof e === 'string' ? e : e instanceof Error ? e.message : JSON.stringify(e));
