import type { EventEnvelope, UiServerMessage } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { afterEach, expect, it, vi } from "vitest";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { useSessionLimitsStore } from "@/stores/session-limits";

afterEach(() => useSessionLimitsStore.getState().clear());

it("keeps the account the conversation used at the limit and forgets it when the connection ends", async () => {
  let receive: ((message: UiServerMessage) => void) | undefined;
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const session = snapshot.sessions[0];
  if (!session) throw new Error("Expected a session");
  session.accountId = null;
  snapshot.settings.sessions.autoRetry = true;
  const queries = new QueryClient();
  queries.setQueryData(snapshotKey, snapshot);
  const stop = startRealtime(
    {
      ...base,
      getSnapshot: async () => snapshot,
      subscribe: (_from, listener) => {
        receive = listener;
        return () => {};
      },
    },
    queries,
  );
  try {
    await vi.waitFor(() => expect(receive).toBeDefined());
    const failed = {
      seq: snapshot.seq + 1,
      ts: new Date().toISOString(),
      sessionId: session.id,
      type: "agent.turn.failed",
      payload: {
        type: "turn.failed",
        threadId: "r",
        turnId: "t7",
        error: { code: "usage_limit_reached", message: "limit", retryable: false },
      },
    } as EventEnvelope;
    const event = {
      seq: snapshot.seq + 2,
      ts: new Date().toISOString(),
      sessionId: session.id,
      type: "provider.limit_reached",
      payload: {
        sessionId: session.id,
        projectId: session.projectId,
        provider: session.provider,
        message: "limit",
        resetsAt: new Date(Date.now() + 3_600_000).toISOString(),
        accountId: "a1",
      },
    } as EventEnvelope;
    receive?.({ type: "events", events: [failed, event] });
    await vi.waitFor(() =>
      expect(useSessionLimitsStore.getState().byId[session.id]).toMatchObject({
        accountId: "a1",
        sessionAccountId: null,
        resumes: true,
        turnId: "t7",
      }),
    );
  } finally {
    stop();
  }
  expect(useSessionLimitsStore.getState().byId).toEqual({});
});
