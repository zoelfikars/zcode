export type SessionKind = 'project' | 'chat';
export interface ToolInfo { name: string; description: string; needsPermission: boolean; params: string[] }
export interface DirEntry { name: string; path: string; dir: boolean }
export type TermEvent =
  | { type: 'output'; data: string }
  | { type: 'exit'; code: number };
export interface Change { path: string; oldPath: string | null; status: string; staged: boolean; unstaged: boolean; work: string }
export interface Commit { hash: string; parents: string[]; author: string; time: number; refs: string[]; subject: string }
export interface RewindPreview { files: { path: string; action: 'restore' | 'delete'; changedSince: boolean }[]; commands: number }
export interface CustomCommand { name: string; description: string; body: string; scope: 'global' | 'project'; path: string }
export interface McpStatus {
  id: string; name: string; transport: 'stdio' | 'http'; target: string; enabled: boolean;
  vars: string[]; connected: boolean; tools: string[]; error: string | null;
}
export interface SkillCandidate { name: string; description: string; path: string }
export interface SkillRepo { id: string; skills: SkillCandidate[] }
export interface Skill { name: string; description: string; scope: 'global' | 'project'; path: string }
export type Pasted =
  | { type: 'text'; name: string; content: string }
  | { type: 'image'; name: string; mediaType: string; data: string };
export type PermissionMode = 'ask' | 'plan' | 'accept_edits' | 'bypass';
export type Kind = 'openai' | 'anthropic';

export interface Provider { id: string; name: string; kind: Kind; baseUrl: string; hasKey: boolean }
export interface Model { providerId: string; id: string; contextWindow: number; contextSource: 'api' | 'table' | 'default' | 'manual' }
export interface Session { id: string; title: string; folder: string; providerId: string | null; model: string | null; createdAt: number; updatedAt: number; kind: SessionKind; permission: PermissionMode }
export type Part =
  | { type: 'text'; text: string }
  | { type: 'thinking'; text: string }
  | { type: 'tool_call'; id: string; name: string; args: Record<string, unknown> | string }
  | { type: 'tool_result'; id: string; content: string; isError: boolean; durationMs?: number }
  | { type: 'summary'; text: string }
  | { type: 'file'; path: string; content: string; pasted?: boolean }
  | { type: 'image'; name: string; mediaType: string; data: string };
export interface Message { id: string; role: 'user' | 'assistant' | 'tool'; text: string; parts: Part[]; createdAt: number }
export interface InstructionInfo { path: string; scope: 'global' | 'project'; tokens: number }
export interface ContextUsage {
  window: number; used: number; exact: boolean;
  systemTokens: number; instructionTokens: number; toolTokens: number; messageTokens: number;
  instructions: InstructionInfo[];
}

export type Decision = 'allow' | 'always' | 'deny' | { answer: string };
export interface PermissionRequest { id: string; toolCallId: string; tool: string; args: Record<string, unknown> | string }

export type TurnEvent =
  | { type: 'saved'; message: Message }
  | { type: 'delta'; text: string }
  | { type: 'reasoning'; text: string }
  | { type: 'usage'; input: number; output: number }
  | { type: 'permission'; request: PermissionRequest }
  | { type: 'status'; text: string }
  | { type: 'output'; id: string; text: string }
  | { type: 'done' }
  | { type: 'error'; message: string };

export interface GitInfo {
  branch: string;
  branches: string[];
  upstream: boolean;
  ahead: number;
  behind: number;
  stashes: number;
}

export interface GitSshStatus {
  remote: string;
  host: string;
  keys: string[];
  isSsh: boolean;
  onRemote: boolean;
}

export type GitOp =
  | { type: 'stage' | 'unstage'; paths: string[] }
  | { type: 'discard'; tracked: string[]; untracked: string[] }
  | { type: 'commit'; message: string; amend: boolean; all: boolean }
  | { type: 'switch' | 'create'; branch: string }
  | { type: 'fetch' | 'pull' | 'push' | 'stash' | 'stashPop' };

export interface KvItem { id: string; key: string; value: string; enabled: boolean; secret?: boolean; hasValue?: boolean }
export interface FormItem { id: string; key: string; value: string; kind: 'text' | 'file'; enabled: boolean }
export type ApiAuth =
  | { type: 'none' }
  | { type: 'bearer'; token: string }
  | { type: 'basic'; username: string; password: string }
  | { type: 'apikey'; key: string; value: string; addTo: 'header' | 'query' };
export type ApiBody =
  | { type: 'none' }
  | { type: 'raw'; format: 'json' | 'text' | 'xml' | 'html'; text: string }
  | { type: 'urlencoded'; items: KvItem[] }
  | { type: 'formdata'; items: FormItem[] };
export interface ApiRequest {
  id: string; name: string; method: string; url: string;
  params: KvItem[]; headers: KvItem[]; auth: ApiAuth; body: ApiBody; insecure?: boolean;
}
export interface ApiCollection { id: string; name: string; requests: ApiRequest[] }
export interface ApiEnv { id: string; name: string; vars: KvItem[] }
export interface ApiHistoryItem {
  id: string; timestamp: number; request: ApiRequest;
  status: number | null; statusText: string; durationMs: number; sizeBytes: number; error: string | null;
}
export interface ApiStoreData {
  collections: ApiCollection[]; environments: ApiEnv[]; activeEnvId: string | null; history: ApiHistoryItem[];
}
export interface ApiResponse {
  status: number; statusText: string; headers: [string, string][]; body: string;
  isBase64: boolean; contentType: string; durationMs: number; sizeBytes: number; finalUrl: string;
}
