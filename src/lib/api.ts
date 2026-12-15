import { Channel, invoke } from '@tauri-apps/api/core';
import type { ContextUsage, Kind, Message, Model, PermissionMode, Provider, Session, TurnEvent } from './types';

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
  listModels: (providerId: string) => invoke<Model[]>('list_models', { providerId }),
  refreshModels: (providerId: string) => invoke<Model[]>('refresh_models', { providerId }),
  setModelWindow: (providerId: string, model: string, window: number) =>
    invoke<void>('set_model_window', { providerId, model, window }),

  listSessions: () => invoke<Session[]>('list_sessions'),
  createSession: (folder: string, providerId: string | null, model: string | null) =>
    invoke<Session>('create_session', { folder, providerId, model }),
  renameSession: (id: string, title: string) => invoke<void>('rename_session', { id, title }),
  deleteSession: (id: string) => invoke<void>('delete_session', { id }),
  setSessionModel: (id: string, providerId: string, model: string) =>
    invoke<void>('set_session_model', { id, providerId, model }),
  setSessionTools: (id: string, enabled: boolean) => invoke<void>('set_session_tools', { id, enabled }),
  setSessionPermission: (id: string, mode: PermissionMode) => invoke<void>('set_session_permission', { id, mode }),
  getMessages: (sessionId: string) => invoke<Message[]>('get_messages', { sessionId }),
  contextUsage: (sessionId: string) => invoke<ContextUsage>('context_usage', { sessionId }),
  gitBranch: (folder: string) => invoke<string | null>('git_branch', { folder }),

  sendMessage: (sessionId: string, text: string, on: (e: TurnEvent) => void) =>
    stream('send_message', { sessionId, text }, on),
  compact: (sessionId: string, on: (e: TurnEvent) => void) => stream('compact_session', { sessionId }, on),
  stop: (sessionId: string) => invoke<void>('stop_generation', { sessionId }),
  respondPermission: (requestId: string, decision: 'allow' | 'always' | 'deny') =>
    invoke<void>('respond_permission', { requestId, decision }),
  resetPermissions: (sessionId: string) => invoke<void>('reset_permissions', { sessionId }),
};

export const errText = (e: unknown) => (typeof e === 'string' ? e : e instanceof Error ? e.message : JSON.stringify(e));
