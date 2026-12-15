export type Kind = 'openai' | 'anthropic';

export interface Provider { id: string; name: string; kind: Kind; baseUrl: string; hasKey: boolean }
export interface Model { providerId: string; id: string; contextWindow: number; contextSource: 'api' | 'table' | 'default' | 'manual' }
export interface Session { id: string; title: string; folder: string; providerId: string | null; model: string | null; createdAt: number; updatedAt: number }
export interface Message { id: string; role: 'user' | 'assistant'; text: string; createdAt: number }
export interface InstructionInfo { path: string; scope: 'global' | 'project'; tokens: number }
export interface ContextUsage {
  window: number; used: number; exact: boolean;
  systemTokens: number; instructionTokens: number; messageTokens: number;
  instructions: InstructionInfo[];
}

export type TurnEvent =
  | { type: 'userMessage'; message: Message }
  | { type: 'delta'; text: string }
  | { type: 'usage'; input: number; output: number }
  | { type: 'done'; message: Message | null }
  | { type: 'error'; message: string };
