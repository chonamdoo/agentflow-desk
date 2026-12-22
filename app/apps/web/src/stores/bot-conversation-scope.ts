import { serverOrigin } from "@/lib/api";
import { sameDraftScope, useComposerDraftAuthEpoch } from "./composer-draft-storage";
import { type DraftScope, useConnectionStore } from "./connection";

export interface BotConversationScope {
  readonly host: string;
  readonly account: string;
  readonly botId: string;
  readonly conversationId: string;
  readonly scopeKey: string;
}

export interface BotConversationScopedEntry {
  readonly authEpoch: number;
  readonly host: string;
  readonly account: string;
  readonly botId: string;
  readonly conversationId: string;
}

export interface BotConversationScopeRekeyTracker {
  resolve: (scopeKey: string) => string;
  record: (fromKey: string, toKey: string) => void;
  clear: () => void;
}

export function createBotConversationScopeRekeyTracker(): BotConversationScopeRekeyTracker {
  const map = new Map<string, string>();
  return {
    resolve(scopeKey) {
      let cursor = scopeKey;
      let hops = 0;
      while (map.has(cursor) && hops < 4) {
        const next = map.get(cursor);
        if (!next || next === cursor) break;
        cursor = next;
        hops += 1;
      }
      return cursor;
    },
    record(fromKey, toKey) {
      if (fromKey !== toKey) {
        map.set(fromKey, toKey);
      }
    },
    clear() {
      map.clear();
    },
  };
}

export function resolveBotConversationHost(
  hostInstanceId?: string | null,
  origin = serverOrigin,
): string {
  return `${origin}|${hostInstanceId ?? "local"}`;
}

export function resolveBotConversationAccount(accountScope: string | null): string {
  return accountScope ?? "default";
}

export function buildBotConversationScopeKey(
  host: string,
  account: string,
  botId: string,
  conversationId: string,
): string {
  return JSON.stringify([host, account, botId, conversationId]);
}

export function resolveBotConversationScopeFromConnection(
  botId: string,
  conversationId: string,
  options: { readonly allowEmptyConversation?: boolean } = {},
): BotConversationScope | null {
  const conn = useConnectionStore.getState();
  if (conn.auth === "unauthorized") return null;
  const trimmedBotId = botId.trim();
  const trimmedConversationId = conversationId.trim();
  if (!trimmedBotId) return null;
  if (!options.allowEmptyConversation && !trimmedConversationId) return null;
  const host = resolveBotConversationHost(conn.hostInstanceId);
  const account = resolveBotConversationAccount(conn.accountScope);
  const scopeKey = buildBotConversationScopeKey(host, account, trimmedBotId, trimmedConversationId);
  return {
    host,
    account,
    botId: trimmedBotId,
    conversationId: trimmedConversationId,
    scopeKey,
  };
}

export function entryMatchesBotConversationScope(
  entry: BotConversationScopedEntry,
  authEpoch: number,
  host: string,
  account: string,
  botId: string,
  conversationId: string,
): boolean {
  return (
    entry.authEpoch === authEpoch &&
    entry.host === host &&
    entry.account === account &&
    entry.botId === botId &&
    entry.conversationId === conversationId
  );
}

export function subscribeBotConversationAuthAndScope(handlers: {
  readonly purgeAll: () => void;
  readonly rekeyHostSegment: (fromHost: string, toHost: string) => void;
  readonly purgeOnNullDraftScope?: boolean;
}): () => void {
  const purgeOnNullDraftScope = handlers.purgeOnNullDraftScope ?? true;
  let lastNonNullDraftScope: DraftScope | null = useConnectionStore.getState().draftScope;
  const unsubscribeEpoch = useComposerDraftAuthEpoch.subscribe(() => {
    lastNonNullDraftScope = useConnectionStore.getState().draftScope;
    handlers.purgeAll();
  });
  const unsubscribeConnection = useConnectionStore.subscribe((next, prev) => {
    if (next.auth === "unauthorized" || prev.auth === "unauthorized") {
      lastNonNullDraftScope = next.draftScope;
      handlers.purgeAll();
      return;
    }
    if (prev.auth === "ok" && next.auth !== "ok") {
      lastNonNullDraftScope = next.draftScope;
      handlers.purgeAll();
      return;
    }
    const hostChanged = prev.hostInstanceId !== next.hostInstanceId;
    const accountChanged = prev.accountScope !== next.accountScope;
    let draftScopeChanged = false;
    if (purgeOnNullDraftScope) {
      draftScopeChanged =
        prev.draftScope !== null &&
        (next.draftScope === null || !sameDraftScope(prev.draftScope, next.draftScope));
    } else if (next.draftScope !== null) {
      if (
        lastNonNullDraftScope !== null &&
        !sameDraftScope(lastNonNullDraftScope, next.draftScope)
      ) {
        draftScopeChanged = true;
      }
      lastNonNullDraftScope = next.draftScope;
    }
    if (
      (hostChanged && (prev.hostInstanceId !== null || next.hostInstanceId === null)) ||
      accountChanged ||
      draftScopeChanged
    ) {
      lastNonNullDraftScope = next.draftScope;
      handlers.purgeAll();
      return;
    }
    if (hostChanged && prev.hostInstanceId === null && next.hostInstanceId !== null) {
      handlers.rekeyHostSegment(
        resolveBotConversationHost(null),
        resolveBotConversationHost(next.hostInstanceId),
      );
    }
  });
  return () => {
    unsubscribeEpoch();
    unsubscribeConnection();
  };
}
