export type Kind = 'openai' | 'anthropic';

export interface Provider { id: string; name: string; kind: Kind; baseUrl: string; hasKey: boolean }
export interface Model { providerId: string; id: string; contextWindow: number; contextSource: 'api' | 'table' | 'default' | 'manual' }
export interface Session { id: string; title: string; folder: string; providerId: string | null; model: string | null; createdAt: number; updatedAt: number; tools: boolean }
export type Part =
  | { type: 'text'; text: string }
  | { type: 'tool_call'; id: string; name: string; args: Record<string, unknown> | string }
  | { type: 'tool_result'; id: string; content: string; isError: boolean };
export interface Message { id: string; role: 'user' | 'assistant' | 'tool'; text: string; parts: Part[]; createdAt: number }
export interface InstructionInfo { path: string; scope: 'global' | 'project'; tokens: number }
export interface ContextUsage {
  window: number; used: number; exact: boolean;
  systemTokens: number; instructionTokens: number; toolTokens: number; messageTokens: number;
  instructions: InstructionInfo[];
}

export type TurnEvent =
  | { type: 'saved'; message: Message }
  | { type: 'delta'; text: string }
  | { type: 'usage'; input: number; output: number }
  | { type: 'done' }
  | { type: 'error'; message: string };
