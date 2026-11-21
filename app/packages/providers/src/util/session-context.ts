import { AsyncLocalStorage } from "node:async_hooks";

const sessions = new AsyncLocalStorage<string>();

export function withSession<T>(sessionId: string, run: () => T): T {
  return sessions.run(sessionId, run);
}

export function currentSession(): string | undefined {
  return sessions.getStore();
}
