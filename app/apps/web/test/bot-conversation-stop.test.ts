import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BotChatMessageRow } from "@/components/bots/bots-api";
import { useBotConversationStopStore } from "@/stores/bot-conversation-stop";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { type DraftScope, useConnectionStore } from "@/stores/connection";

function makeRow(
  overrides: Partial<BotChatMessageRow> & Pick<BotChatMessageRow, "messageId">,
): BotChatMessageRow {
  return {
    messageId: overrides.messageId,
    conversationId: overrides.conversationId ?? "conv-A",
    botId: overrides.botId ?? "bot-A",
    seq: overrides.seq ?? 1,
    role: overrides.role ?? "assistant",
    content: overrides.content ?? "",
    phase: overrides.phase ?? "pending",
    isFinal: overrides.isFinal ?? false,
    linkedRunId: null,
    linkedApprovalId: null,
    linkedProjectId: null,
    statusCode: overrides.statusCode ?? null,
    reasonCode: overrides.reasonCode ?? null,
    toolEvents: [],
    createdAt: overrides.createdAt ?? 1000,
  };
}

const SCOPE_S: DraftScope = {
  origin: "http://127.0.0.1:4318",
  hostEnvironmentId: "env-1",
  accountScope: "user-1",
  deviceId: "dev-1",
};

const SCOPE_T: DraftScope = {
  origin: "http://127.0.0.1:4318",
  hostEnvironmentId: "env-2",
  accountScope: "user-2",
  deviceId: "dev-2",
};

function entryAt(botId: string, conversationId: string) {
  return useBotConversationStopStore.getState().entries[`${botId}\0${conversationId}`];
}

function resetStores(): void {
  useConnectionStore.setState({
    auth: "ok",
    hostInstanceId: "host-1",
    accountScope: "user-1",
    draftScope: SCOPE_S,
    checkingDrafts: false,
    viewOnly: false,
  });
  useBotConversationStopStore.getState().purgeAll();
}

describe("bot-conversation-stop shared store", () => {
  beforeEach(() => {
    resetStores();
  });

  afterEach(() => {
    resetStores();
  });

  it("dispatches one POST when messageId is known and does NOT release on mere 200", async () => {
    const store = useBotConversationStopStore.getState();
    const deferred = Promise.withResolvers<boolean>();
    const send = vi.fn(() => deferred.promise);

    expect(store.requestStop("bot-A", "conv-A", "m1", null, send)).toBe(true);
    expect(send).toHaveBeenCalledTimes(1);
    expect(entryAt("bot-A", "conv-A")?.kind).toBe("sent");
    expect(store.requestStop("bot-A", "conv-A", "m1", null, send)).toBe(false);
    expect(send).toHaveBeenCalledTimes(1);

    deferred.resolve(true);
    await deferred.promise;
    await Promise.resolve();

    expect(entryAt("bot-A", "conv-A")?.kind).toBe("sent");
    expect(store.requestStop("bot-A", "conv-A", "m1", null, send)).toBe(false);
    expect(send).toHaveBeenCalledTimes(1);
  });

  it("releases on failure/refusal, allows retry, and ignores stale settlement", async () => {
    const store = useBotConversationStopStore.getState();
    const first = Promise.withResolvers<boolean>();
    const second = Promise.withResolvers<boolean>();
    const sendFirst = vi.fn(() => first.promise);
    const sendSecond = vi.fn(() => second.promise);

    expect(store.requestStop("bot-A", "conv-A", "m1", null, sendFirst)).toBe(true);
    first.resolve(false);
    await first.promise;
    await Promise.resolve();

    expect(entryAt("bot-A", "conv-A")).toBeUndefined();

    expect(store.requestStop("bot-A", "conv-A", "m1", null, sendSecond)).toBe(true);
    const secondToken = entryAt("bot-A", "conv-A")?.token;
    expect(sendSecond).toHaveBeenCalledTimes(1);

    const third = Promise.withResolvers<boolean>();
    const sendThird = vi.fn(() => third.promise);
    store.recordTerminal("bot-A", "conv-A", "m1");
    expect(store.requestStop("bot-A", "conv-A", "m1", null, sendThird)).toBe(true);
    const thirdToken = entryAt("bot-A", "conv-A")?.token;
    expect(thirdToken).not.toBe(secondToken);

    second.resolve(false);
    await second.promise;
    await Promise.resolve();

    expect(entryAt("bot-A", "conv-A")?.token).toBe(thirdToken);
    third.resolve(true);
    await third.promise;
  });

  it("records only intent before messageId exists, ignores baseline row, and sends exactly one POST when bound", async () => {
    const store = useBotConversationStopStore.getState();
    const send = vi.fn(() => Promise.resolve(true));

    expect(store.requestStop("bot-A", "conv-A", null, "m0", send)).toBe(true);
    expect(entryAt("bot-A", "conv-A")?.kind).toBe("intent");
    expect(send).toHaveBeenCalledTimes(0);
    expect(store.requestStop("bot-A", "conv-A", null, "m0", send)).toBe(false);

    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m0", phase: "done", isFinal: true, seq: 1 }),
    ]);
    store.observeActiveTurn("bot-A", "conv-A", "m0");
    store.recordTerminal("bot-A", "conv-A", "m0");
    expect(entryAt("bot-A", "conv-A")?.kind).toBe("intent");
    expect(send).toHaveBeenCalledTimes(0);

    store.observeActiveTurn("bot-A", "conv-A", "m1");
    expect(send).toHaveBeenCalledTimes(1);
    expect(entryAt("bot-A", "conv-A")?.kind).toBe("sent");
    expect(entryAt("bot-A", "conv-A")?.messageId).toBe("m1");

    store.observeActiveTurn("bot-A", "conv-A", "m1:pass1");
    expect(send).toHaveBeenCalledTimes(1);

    await Promise.resolve();
    expect(entryAt("bot-A", "conv-A")?.messageId).toBe("m1");
  });

  it("drops pending intent when send fails or instant terminal reply arrives without posting", () => {
    const store = useBotConversationStopStore.getState();
    const send = vi.fn(() => Promise.resolve(true));

    expect(store.requestStop("bot-A", "conv-A", null, "m0", send)).toBe(true);
    store.dropIntent("bot-A", "conv-A");
    expect(entryAt("bot-A", "conv-A")).toBeUndefined();
    expect(send).toHaveBeenCalledTimes(0);

    expect(store.requestStop("bot-A", "conv-A", null, "m0", send)).toBe(true);
    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m0", phase: "done", isFinal: true, seq: 1 }),
      makeRow({ messageId: "m1", phase: "failed", isFinal: true, seq: 2 }),
    ]);
    expect(entryAt("bot-A", "conv-A")).toBeUndefined();
    expect(send).toHaveBeenCalledTimes(0);
  });

  it("does NOT release on empty loading transcript, user-only rows, older page, or pending re-read", () => {
    const store = useBotConversationStopStore.getState();
    const send = vi.fn(() => Promise.resolve(true));
    expect(store.requestStop("bot-A", "conv-A", "m1", null, send)).toBe(true);

    store.reconcileTranscript("bot-A", "conv-A", []);
    expect(entryAt("bot-A", "conv-A")).toBeDefined();

    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "u1", role: "user", phase: "done", isFinal: true, seq: 1 }),
    ]);
    expect(entryAt("bot-A", "conv-A")).toBeDefined();

    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m1", phase: "pending", isFinal: false, seq: 2 }),
    ]);
    expect(entryAt("bot-A", "conv-A")).toBeDefined();

    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m0", phase: "done", isFinal: true, seq: 0 }),
    ]);
    expect(entryAt("bot-A", "conv-A")).toBeDefined();
  });

  it("releases on terminal event (derived id), missed-event re-read, and next response turn", () => {
    const store = useBotConversationStopStore.getState();
    const send = vi.fn(() => Promise.resolve(true));

    expect(store.requestStop("bot-A", "conv-A", "m1:pass1", null, send)).toBe(true);
    store.recordTerminal("bot-A", "conv-B", "m1");
    store.recordTerminal("bot-B", "conv-A", "m1");
    store.recordTerminal("bot-A", "conv-A", "m0");
    expect(entryAt("bot-A", "conv-A")).toBeDefined();
    store.recordTerminal("bot-A", "conv-A", "m1");
    expect(entryAt("bot-A", "conv-A")).toBeUndefined();

    expect(store.requestStop("bot-A", "conv-A", "m2", null, send)).toBe(true);
    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m2:pass1", phase: "pass1", isFinal: false, seq: 2 }),
      makeRow({ messageId: "m2", phase: "failed", isFinal: true, seq: 3 }),
    ]);
    expect(entryAt("bot-A", "conv-A")).toBeUndefined();

    expect(store.requestStop("bot-A", "conv-A", "m3", null, send)).toBe(true);
    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m3", phase: "pending", isFinal: false, seq: 4, createdAt: 1000 }),
      makeRow({ messageId: "m4", phase: "pending", isFinal: false, seq: 5, createdAt: 2000 }),
    ]);
    expect(entryAt("bot-A", "conv-A")?.messageId).toBe("m3");

    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m3", phase: "done", isFinal: true, seq: 4, createdAt: 1000 }),
      makeRow({ messageId: "m4", phase: "pending", isFinal: false, seq: 5, createdAt: 2000 }),
    ]);
    expect(entryAt("bot-A", "conv-A")).toBeUndefined();

    expect(store.requestStop("bot-A", "conv-A", "m4", null, send)).toBe(true);
    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m5", phase: "pending", isFinal: false, seq: 6, createdAt: 3000 }),
    ]);
    expect(entryAt("bot-A", "conv-A")).toBeUndefined();
  });

  it("keeps lock during reconnect null draftScope and purges when verified scope differs or fails", () => {
    const store = useBotConversationStopStore.getState();
    const send = vi.fn(() => Promise.resolve(true));

    expect(store.requestStop("bot-A", "conv-A", "m1", null, send)).toBe(true);

    useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
    expect(entryAt("bot-A", "conv-A")?.kind).toBe("sent");

    useConnectionStore.setState({ draftScope: SCOPE_S, checkingDrafts: false });
    expect(entryAt("bot-A", "conv-A")?.kind).toBe("sent");

    useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
    expect(entryAt("bot-A", "conv-A")?.kind).toBe("sent");

    useConnectionStore.setState({ draftScope: SCOPE_T, checkingDrafts: false });
    expect(entryAt("bot-A", "conv-A")).toBeUndefined();

    expect(store.requestStop("bot-A", "conv-A", "m1", null, send)).toBe(true);
    useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
    expect(entryAt("bot-A", "conv-A")).toBeDefined();

    useConnectionStore.setState({ draftScope: null, checkingDrafts: false });
    expect(entryAt("bot-A", "conv-A")).toBeUndefined();
  });

  it("isolates bots and conversations and purges on account, host, auth, and epoch changes", () => {
    const store = useBotConversationStopStore.getState();
    const send = vi.fn(() => Promise.resolve(true));

    expect(store.requestStop("bot-A", "conv-A", "m1", null, send)).toBe(true);
    expect(entryAt("bot-B", "conv-A")).toBeUndefined();
    expect(entryAt("bot-A", "conv-B")).toBeUndefined();
    expect(store.requestStop("bot-B", "conv-B", "m1", null, send)).toBe(true);

    useConnectionStore.setState({ accountScope: "user-2" });
    expect(entryAt("bot-A", "conv-A")).toBeUndefined();
    expect(entryAt("bot-B", "conv-B")).toBeUndefined();

    expect(store.requestStop("bot-A", "conv-A", "m1", null, send)).toBe(true);
    useConnectionStore.setState({ hostInstanceId: "host-2" });
    expect(entryAt("bot-A", "conv-A")).toBeUndefined();

    expect(store.requestStop("bot-A", "conv-A", "m1", null, send)).toBe(true);
    useConnectionStore.setState({ auth: "unauthorized" });
    expect(entryAt("bot-A", "conv-A")).toBeUndefined();
    expect(store.requestStop("bot-A", "conv-A", "m1", null, send)).toBe(false);

    useConnectionStore.setState({ auth: "ok" });
    expect(store.requestStop("bot-A", "conv-A", "m1", null, send)).toBe(true);
    useComposerDraftAuthEpoch.setState((epoch) => epoch + 1);
    expect(entryAt("bot-A", "conv-A")).toBeUndefined();
  });

  it("preserves store invariants across seeded random event orders", async () => {
    function makeRng(seed: number) {
      let state = seed >>> 0;
      return () => {
        state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
        return state / 0x100000000;
      };
    }

    for (let seed = 1; seed <= 25; seed += 1) {
      resetStores();
      const rand = makeRng(seed);
      const store = useBotConversationStopStore.getState();
      const turns = ["m1", "m2", "m3"] as const;
      const turnAt = (index: number): (typeof turns)[number] => {
        const value = turns[index];
        if (value === undefined) {
          throw new RangeError(`Turn index out of range: ${index}`);
        }
        return value;
      };
      let turnIdx = 0;
      let idKnown = false;
      let terminated = false;
      let seq = 1;
      const postsForTurn = new Map<string, number>();
      const postKey = (turn: string) => `${useConnectionStore.getState().accountScope}:${turn}`;
      const inflight: {
        current: {
          turn: string;
          resolve: (ok: boolean) => void;
        } | null;
      } = { current: null };

      for (let step = 0; step < 120; step += 1) {
        const curTurn = turnAt(turnIdx);
        const r = rand();

        if (r < 0.16 && !terminated && !inflight.current) {
          const activeId = idKnown ? curTurn : null;
          const prevTurn = turnIdx > 0 ? turnAt(turnIdx - 1) : null;
          const send = () => {
            const k = postKey(curTurn);
            const nextCount = (postsForTurn.get(k) ?? 0) + 1;
            postsForTurn.set(k, nextCount);
            expect(nextCount).toBeLessThanOrEqual(1);
            const d = Promise.withResolvers<boolean>();
            inflight.current = { turn: curTurn, resolve: d.resolve };
            return d.promise;
          };
          const started = store.requestStop("bot-A", "conv-A", activeId, prevTurn, send);
          if (!started) {
            expect(entryAt("bot-A", "conv-A")).toBeDefined();
          } else if (!idKnown) {
            expect(entryAt("bot-A", "conv-A")?.kind).toBe("intent");
          }
        } else if (r < 0.28 && inflight.current) {
          const current = inflight.current;
          inflight.current = null;
          current.resolve(true);
          await Promise.resolve();
        } else if (r < 0.36 && inflight.current) {
          const current = inflight.current;
          inflight.current = null;
          current.resolve(false);
          await Promise.resolve();
          postsForTurn.set(postKey(current.turn), 0);
        } else if (r < 0.48 && !idKnown && !terminated) {
          idKnown = true;
          store.observeActiveTurn("bot-A", "conv-A", curTurn);
          const entry = entryAt("bot-A", "conv-A");
          if (entry) {
            expect(entry.kind).toBe("sent");
            expect(entry.messageId).toBe(curTurn);
          }
        } else if (r < 0.56 && !idKnown && !terminated) {
          store.dropIntent("bot-A", "conv-A");
          expect(entryAt("bot-A", "conv-A")).toBeUndefined();
        } else if (r < 0.64 && !terminated) {
          const hadEntry = entryAt("bot-A", "conv-A");
          useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
          expect(entryAt("bot-A", "conv-A")?.token).toBe(hadEntry?.token);
          useConnectionStore.setState({ draftScope: SCOPE_S, checkingDrafts: false });
          expect(entryAt("bot-A", "conv-A")?.token).toBe(hadEntry?.token);
        } else if (r < 0.72 && !terminated) {
          store.reconcileTranscript("bot-A", "conv-A", []);
        } else if (r < 0.82 && !terminated) {
          terminated = true;
          if (rand() < 0.5) {
            store.recordTerminal("bot-A", "conv-A", curTurn);
          } else {
            store.reconcileTranscript("bot-A", "conv-A", [
              makeRow({
                messageId: curTurn,
                phase: "failed",
                isFinal: true,
                seq: seq++,
                createdAt: seq * 1000,
              }),
            ]);
          }
          expect(entryAt("bot-A", "conv-A")).toBeUndefined();
        } else if (r < 0.92 && turnIdx < turns.length - 1) {
          turnIdx += 1;
          terminated = false;
          idKnown = true;
          const nextTurn = turnAt(turnIdx);
          store.observeActiveTurn("bot-A", "conv-A", nextTurn);
          expect(entryAt("bot-A", "conv-A")).toBeUndefined();
        } else {
          const nextScope =
            useConnectionStore.getState().accountScope === "user-1" ? "user-2" : "user-1";
          useConnectionStore.setState({ accountScope: nextScope });
          expect(entryAt("bot-A", "conv-A")).toBeUndefined();
          postsForTurn.clear();
          inflight.current = null;
        }
      }
    }
  });
});
