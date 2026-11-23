import { AsyncLocalStorage } from "node:async_hooks";

const sessions = new AsyncLocalStorage<string>();

export function withSession<T>(sessionId: string, run: () => T): T {
  return sessions.run(sessionId, run);
}

/** Run a host operation outside the current provider session's context. */
export function withoutSession<T>(run: () => T): T {
  return sessions.exit(run);
}

export function currentSession(): string | undefined {
  return sessions.getStore();
}
