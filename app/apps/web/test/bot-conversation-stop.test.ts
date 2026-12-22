import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { BotChatMessageRow } from "@/components/bots/bots-api";
import { useBotConversationStopStore } from "@/stores/bot-conversation-stop";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";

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

function resetStores(): void {
  useConnectionStore.setState({
    auth: "ok",
    hostInstanceId: "host-1",
    accountScope: "user-1",
    draftScope: null,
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

  it("moves requested -> accepted on 200 and does NOT release on mere 200", () => {
    const store = useBotConversationStopStore.getState();
    const handle = store.beginStop("bot-A", "conv-A", "m1");
    expect(handle).not.toBeNull();
    expect(store.getEntry("bot-A", "conv-A")?.state).toBe("requested");
    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(true);
    expect(store.beginStop("bot-A", "conv-A", "m1")).toBeNull();

    if (!handle) throw new Error("expected handle");
    expect(store.acceptStop(handle)).toBe(true);
    expect(store.getEntry("bot-A", "conv-A")?.state).toBe("accepted");
    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(true);
    expect(store.beginStop("bot-A", "conv-A", "m1")).toBeNull();
  });

  it("releases ONLY on failure/refusal, and allows explicit retry afterward", () => {
    const store = useBotConversationStopStore.getState();
    const first = store.beginStop("bot-A", "conv-A", "m1");
    expect(first).not.toBeNull();
    if (!first) throw new Error("expected first handle");
    expect(store.releaseStopOnFailure(first)).toBe(true);
    expect(store.getEntry("bot-A", "conv-A")).toBeNull();
    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(false);

    const retry = store.beginStop("bot-A", "conv-A", "m1");
    expect(retry).not.toBeNull();
    if (!retry) throw new Error("expected retry handle");
    expect(store.acceptStop(first)).toBe(false);
    expect(store.releaseStopOnFailure(first)).toBe(false);
    expect(store.getEntry("bot-A", "conv-A")?.token).toBe(retry.token);
    expect(store.getEntry("bot-A", "conv-A")?.state).toBe("requested");
  });

  it("does NOT release on empty loading transcript or still-pending re-read", () => {
    const store = useBotConversationStopStore.getState();
    const handle = store.beginStop("bot-A", "conv-A", "m1");
    if (!handle) throw new Error("expected handle");
    store.acceptStop(handle);

    store.reconcileTranscript("bot-A", "conv-A", []);
    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(true);

    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "u1", role: "user", phase: "done", isFinal: true, seq: 1 }),
    ]);
    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(true);

    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m1", phase: "pending", isFinal: false, seq: 2 }),
    ]);
    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(true);

    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m0", phase: "done", isFinal: true, seq: 0 }),
    ]);
    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(true);
  });

  it("releases on confirmed termination event (including derived turn id)", () => {
    const store = useBotConversationStopStore.getState();
    const handle = store.beginStop("bot-A", "conv-A", "m1:pass1");
    if (!handle) throw new Error("expected handle");
    store.acceptStop(handle);

    store.recordTerminal("bot-A", "conv-B", "m1");
    expect(store.isLocked("bot-A", "conv-A", "m1:pass1")).toBe(true);

    store.recordTerminal("bot-B", "conv-A", "m1");
    expect(store.isLocked("bot-A", "conv-A", "m1:pass1")).toBe(true);

    store.recordTerminal("bot-A", "conv-A", "m0");
    expect(store.isLocked("bot-A", "conv-A", "m1:pass1")).toBe(true);

    store.recordTerminal("bot-A", "conv-A", "m1");
    expect(store.getEntry("bot-A", "conv-A")).toBeNull();
    expect(store.isLocked("bot-A", "conv-A", "m1:pass1")).toBe(false);
  });

  it("releases on re-read when termination event was missed, even if derived row precedes final row", () => {
    const store = useBotConversationStopStore.getState();
    const handle = store.beginStop("bot-A", "conv-A", "m1");
    if (!handle) throw new Error("expected handle");
    store.acceptStop(handle);

    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m1:pass1", phase: "pass1", isFinal: false, seq: 2 }),
      makeRow({ messageId: "m1", phase: "failed", isFinal: true, seq: 3 }),
    ]);
    expect(store.getEntry("bot-A", "conv-A")).toBeNull();
    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(false);
  });

  it("binds late response id when unknown at click time and ignores baseline terminal row", () => {
    const store = useBotConversationStopStore.getState();
    const handle = store.beginStop("bot-A", "conv-A", null, "m0");
    if (!handle) throw new Error("expected handle");
    expect(store.getEntry("bot-A", "conv-A")?.messageId).toBeNull();
    expect(store.isLocked("bot-A", "conv-A", null)).toBe(true);

    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m0", phase: "done", isFinal: true, seq: 1 }),
    ]);
    expect(store.getEntry("bot-A", "conv-A")?.messageId).toBeNull();
    expect(store.isLocked("bot-A", "conv-A", "m0")).toBe(true);

    store.observeActiveTurn("bot-A", "conv-A", "m0");
    expect(store.getEntry("bot-A", "conv-A")?.messageId).toBeNull();

    store.recordTerminal("bot-A", "conv-A", "m0");
    expect(store.getEntry("bot-A", "conv-A")?.messageId).toBeNull();

    store.observeActiveTurn("bot-A", "conv-A", "m1");
    expect(store.getEntry("bot-A", "conv-A")?.messageId).toBe("m1");
    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(true);

    store.acceptStop(handle);
    expect(store.getEntry("bot-A", "conv-A")?.state).toBe("accepted");

    store.observeActiveTurn("bot-A", "conv-A", "m2");
    expect(store.getEntry("bot-A", "conv-A")).toBeNull();
    expect(store.isLocked("bot-A", "conv-A", "m2")).toBe(false);
  });

  it("releases unbound lock on re-read when new turn finished before being observed pending", () => {
    const store = useBotConversationStopStore.getState();
    const handle = store.beginStop("bot-A", "conv-A", null, "m0");
    if (!handle) throw new Error("expected handle");
    store.acceptStop(handle);

    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m0", phase: "done", isFinal: true, seq: 1 }),
      makeRow({ messageId: "m1", phase: "failed", isFinal: true, seq: 2 }),
    ]);
    expect(store.getEntry("bot-A", "conv-A")).toBeNull();
  });

  it("releases previous turn lock when next response turn starts", () => {
    const store = useBotConversationStopStore.getState();
    const h1 = store.beginStop("bot-A", "conv-A", "m1");
    if (!h1) throw new Error("expected h1");
    store.acceptStop(h1);

    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(true);
    expect(store.isLocked("bot-A", "conv-A", "m2")).toBe(false);

    store.reconcileTranscript("bot-A", "conv-A", [
      makeRow({ messageId: "m1", phase: "pending", isFinal: false, seq: 1, createdAt: 1000 }),
      makeRow({ messageId: "m2", phase: "pending", isFinal: false, seq: 2, createdAt: 2000 }),
    ]);
    expect(store.getEntry("bot-A", "conv-A")).toBeNull();

    const h2 = store.beginStop("bot-A", "conv-A", "m2");
    expect(h2).not.toBeNull();
    expect(store.acceptStop(h1)).toBe(false);
    expect(store.getEntry("bot-A", "conv-A")?.token).toBe(h2?.token);
  });

  it("isolates locks across bots, conversations, users, hosts, and auth boundaries", () => {
    const store = useBotConversationStopStore.getState();
    const h = store.beginStop("bot-A", "conv-A", "m1");
    if (!h) throw new Error("expected handle");
    store.acceptStop(h);

    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(true);
    expect(store.isLocked("bot-B", "conv-A", "m1")).toBe(false);
    expect(store.isLocked("bot-A", "conv-B", "m1")).toBe(false);
    expect(store.beginStop("bot-B", "conv-B", "m1")).not.toBeNull();

    useConnectionStore.setState({ accountScope: "user-2" });
    expect(store.getEntry("bot-A", "conv-A")).toBeNull();
    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(false);
    expect(store.acceptStop(h)).toBe(false);

    const h2 = store.beginStop("bot-A", "conv-A", "m1");
    if (!h2) throw new Error("expected h2");
    useConnectionStore.setState({ hostInstanceId: "host-2" });
    expect(store.getEntry("bot-A", "conv-A")).toBeNull();
    expect(store.acceptStop(h2)).toBe(false);

    const h3 = store.beginStop("bot-A", "conv-A", "m1");
    if (!h3) throw new Error("expected h3");
    useConnectionStore.setState({ auth: "unauthorized" });
    expect(store.getEntry("bot-A", "conv-A")).toBeNull();
    expect(store.beginStop("bot-A", "conv-A", "m1")).toBeNull();

    useConnectionStore.setState({ auth: "ok" });
    const h4 = store.beginStop("bot-A", "conv-A", "m1");
    if (!h4) throw new Error("expected h4");
    useComposerDraftAuthEpoch.setState((epoch) => epoch + 1);
    expect(store.getEntry("bot-A", "conv-A")).toBeNull();
    expect(store.acceptStop(h4)).toBe(false);
  });

  it("rekeys local host segment on initial host resolution without dropping active stop lock", () => {
    useConnectionStore.setState({ hostInstanceId: null });
    const store = useBotConversationStopStore.getState();
    const h = store.beginStop("bot-A", "conv-A", "m1");
    if (!h) throw new Error("expected handle");

    useConnectionStore.setState({ hostInstanceId: "resolved-host-1" });
    expect(store.isLocked("bot-A", "conv-A", "m1")).toBe(true);
    expect(store.acceptStop(h)).toBe(true);
    expect(store.getEntry("bot-A", "conv-A")?.state).toBe("accepted");
  });

  it("preserves store invariants across seeded random event orders", () => {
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
      let inflight: {
        handle: NonNullable<ReturnType<typeof store.beginStop>>;
        turn: string;
        authEpoch: number;
      } | null = null;
      let acceptedTurn: string | null = null;
      let acceptedEpoch = -1;
      const sentForTurn = new Map<string, number>();

      const key = (turn: string) => `${useConnectionStore.getState().accountScope}:${turn}`;

      for (let step = 0; step < 120; step += 1) {
        const curTurn = turnAt(turnIdx);
        const r = rand();
        const curEpoch = useBotConversationStopStore.getState().authEpoch;

        if (r < 0.18 && !terminated && !inflight) {
          const activeId = idKnown ? curTurn : null;
          const prevTurn = turnIdx > 0 ? turnAt(turnIdx - 1) : null;
          const handle = store.beginStop("bot-A", "conv-A", activeId, prevTurn);
          if (handle) {
            const count = (sentForTurn.get(key(curTurn)) ?? 0) + 1;
            sentForTurn.set(key(curTurn), count);
            expect(count).toBeLessThanOrEqual(1);
            inflight = { handle, turn: curTurn, authEpoch: curEpoch };
          } else {
            const entry = store.getEntry("bot-A", "conv-A");
            expect(entry).not.toBeNull();
          }
        } else if (r < 0.3 && inflight) {
          const res = store.acceptStop(inflight.handle);
          const stillActiveSameEpoch =
            inflight.authEpoch === useBotConversationStopStore.getState().authEpoch &&
            !terminated &&
            inflight.turn === curTurn;
          if (stillActiveSameEpoch) {
            expect(res).toBe(true);
            acceptedTurn = inflight.turn;
            acceptedEpoch = inflight.authEpoch;
            expect(store.isLocked("bot-A", "conv-A", idKnown ? curTurn : null)).toBe(true);
          } else {
            expect(res).toBe(false);
          }
          inflight = null;
        } else if (r < 0.4 && inflight) {
          const released = store.releaseStopOnFailure(inflight.handle);
          if (
            released &&
            inflight.authEpoch === useBotConversationStopStore.getState().authEpoch &&
            inflight.turn === curTurn
          ) {
            sentForTurn.set(key(curTurn), 0);
          }
          inflight = null;
        } else if (r < 0.5 && !idKnown && !terminated) {
          idKnown = true;
          store.observeActiveTurn("bot-A", "conv-A", curTurn);
          const entry = store.getEntry("bot-A", "conv-A");
          if (entry && entry.authEpoch === curEpoch) {
            expect(entry.messageId).toBe(curTurn);
          }
        } else if (r < 0.6 && !terminated) {
          store.reconcileTranscript("bot-A", "conv-A", []);
          if (
            acceptedTurn === curTurn &&
            acceptedEpoch === useBotConversationStopStore.getState().authEpoch
          ) {
            expect(store.isLocked("bot-A", "conv-A", idKnown ? curTurn : null)).toBe(true);
          }
        } else if (r < 0.72 && !terminated) {
          terminated = true;
          if (rand() < 0.5) {
            store.recordTerminal("bot-A", "conv-A", curTurn);
            expect(store.getEntry("bot-A", "conv-A")).toBeNull();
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
            expect(store.getEntry("bot-A", "conv-A")).toBeNull();
          }
          acceptedTurn = null;
          acceptedEpoch = -1;
        } else if (r < 0.85 && turnIdx < turns.length - 1) {
          turnIdx += 1;
          terminated = false;
          idKnown = true;
          const nextTurn = turnAt(turnIdx);
          if (rand() < 0.5) {
            store.observeActiveTurn("bot-A", "conv-A", nextTurn);
          } else {
            store.reconcileTranscript("bot-A", "conv-A", [
              makeRow({
                messageId: nextTurn,
                phase: "pending",
                isFinal: false,
                seq: seq++,
                createdAt: seq * 1000,
              }),
            ]);
          }
          expect(store.isLocked("bot-A", "conv-A", nextTurn)).toBe(false);
          acceptedTurn = null;
          acceptedEpoch = -1;
        } else if (r < 0.92) {
          const nextAccount =
            useConnectionStore.getState().accountScope === "user-1" ? "user-2" : "user-1";
          useConnectionStore.setState({ accountScope: nextAccount });
          expect(store.getEntry("bot-A", "conv-A")).toBeNull();
          expect(store.isLocked("bot-A", "conv-A", curTurn)).toBe(false);
          acceptedTurn = null;
          acceptedEpoch = -1;
          sentForTurn.clear();
        } else {
          expect(store.isLocked("bot-B", "conv-A", curTurn)).toBe(false);
          expect(store.isLocked("bot-A", "conv-B", curTurn)).toBe(false);
        }

        if (terminated) {
          expect(store.getEntry("bot-A", "conv-A")).toBeNull();
        }
      }
    }
  });
});
