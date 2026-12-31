import type {
  EventEnvelope,
  LimitNotification,
  LimitResume,
  UiServerMessage,
} from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { afterEach, expect, it, vi } from "vitest";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { emptyTranscript } from "@/lib/transcript/reducer";
import { useSessionLimitsStore } from "@/stores/session-limits";
import { useTranscriptsStore } from "@/stores/transcripts";

afterEach(() => {
  useSessionLimitsStore.getState().clear();
  useTranscriptsStore.setState({ byId: {} });
});

it("keeps the account the conversation used at the limit and forgets it when the connection ends", async () => {
  let receive: ((message: UiServerMessage) => void) | undefined;
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const session = snapshot.sessions[0];
  if (!session) throw new Error("Expected a session");
  session.accountId = null;
  snapshot.settings.sessions.autoRetry = true;
  snapshot.settings.sessions.limitResumeMode = "auto_resume";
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

async function withLimitResumeSessions(
  run: (ctx: {
    receive: (message: UiServerMessage) => void;
    queries: QueryClient;
    snapshot: Awaited<ReturnType<ReturnType<typeof createMockClient>["getSnapshot"]>>;
    withKey: readonly ["session", string, number, null];
    withoutKey: readonly ["session", string, number, null];
  }) => Promise<void>,
) {
  let receive: ((message: UiServerMessage) => void) | undefined;
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const session = snapshot.sessions[0];
  if (!session) throw new Error("Expected a session");
  snapshot.settings.sessions.autoRetry = false;
  const withId = session.id;
  const withoutId = `${session.id}-plain`;
  const scheduled: LimitResume = {
    state: "scheduled",
    failedTurnId: "t1",
    resumeAt: new Date(Date.now() + 3_600_000).toISOString(),
    reason: null,
  };
  const withTranscript = emptyTranscript(withId);
  withTranscript.limitResume = scheduled;
  const withoutTranscript = emptyTranscript(withoutId);
  withoutTranscript.limitResume = null;
  useTranscriptsStore.setState({
    byId: { [withId]: withTranscript, [withoutId]: withoutTranscript },
  });
  const queries = new QueryClient();
  queries.setQueryData(snapshotKey, snapshot);
  const withKey = ["session", withId, 20, null] as const;
  const withoutKey = ["session", withoutId, 20, null] as const;
  queries.setQueryData(withKey, { session: { ...session, id: withId, limitResume: scheduled } });
  queries.setQueryData(withoutKey, { session: { ...session, id: withoutId, limitResume: null } });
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
    if (!receive) throw new Error("Expected realtime listener");
    await run({ receive, queries, snapshot, withKey, withoutKey });
  } finally {
    stop();
  }
}

it("invalidates limitResume sessions on settings.updated even when snapshot matches", async () => {
  await withLimitResumeSessions(async ({ receive, queries, snapshot, withKey, withoutKey }) => {
    receive({
      type: "events",
      events: [
        {
          seq: snapshot.seq + 1,
          sessionId: null,
          ts: new Date().toISOString(),
          type: "settings.updated",
          payload: { settings: snapshot.settings },
        } as EventEnvelope,
      ],
    });
    await vi.waitFor(() => expect(queries.getQueryState(withKey)?.isInvalidated).toBe(true));
    expect(queries.getQueryState(withoutKey)?.isInvalidated).toBe(false);
  });
});

it("invalidates only sessions with limitResume on bot.estop_changed", async () => {
  await withLimitResumeSessions(async ({ receive, queries, withKey, withoutKey }) => {
    receive({
      type: "bot_event",
      event: {
        type: "bot.estop_changed",
        payload: {
          active: true,
          estopEpoch: 2,
          channel: "mobile",
          reason: "remote_estop",
        },
        ts: new Date().toISOString(),
      },
    });
    await vi.waitFor(() => expect(queries.getQueryState(withKey)?.isInvalidated).toBe(true));
    expect(queries.getQueryState(withoutKey)?.isInvalidated).toBe(false);
  });
});

it("does not mark provider.limit_reached as auto-resuming when split limitResumeMode is notify", async () => {
  let receive: ((message: UiServerMessage) => void) | undefined;
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const session = snapshot.sessions[0];
  if (!session) throw new Error("Expected a session");
  snapshot.settings.sessions.autoRetry = true;
  snapshot.settings.sessions.limitResumeMode = "notify";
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
    receive?.({
      type: "events",
      events: [
        {
          seq: snapshot.seq + 1,
          ts: new Date().toISOString(),
          sessionId: session.id,
          type: "agent.turn.failed",
          payload: {
            type: "turn.failed",
            threadId: "r",
            turnId: "t9",
            error: { code: "usage_limit_reached", message: "limit", retryable: false },
          },
        } as EventEnvelope,
        {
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
        } as EventEnvelope,
      ],
    });
    await vi.waitFor(() =>
      expect(useSessionLimitsStore.getState().byId[session.id]).toMatchObject({
        resumes: false,
        turnId: "t9",
      }),
    );
  } finally {
    stop();
  }
});

it("invalidates sessions with limitNotification on settings.updated", async () => {
  let receive: ((message: UiServerMessage) => void) | undefined;
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const session = snapshot.sessions[0];
  if (!session) throw new Error("Expected a session");
  const notify: LimitNotification = {
    state: "scheduled",
    failedTurnId: "t1",
    notifyAt: new Date(Date.now() + 3_600_000).toISOString(),
    notifiedAt: null,
    reason: null,
    revision: "n1",
  };
  const withTranscript = emptyTranscript(session.id);
  withTranscript.limitNotification = notify;
  useTranscriptsStore.setState({ byId: { [session.id]: withTranscript } });
  const queries = new QueryClient();
  queries.setQueryData(snapshotKey, snapshot);
  const key = ["session", session.id, 20, null] as const;
  queries.setQueryData(key, { session: { ...session, limitNotification: notify } });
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
    receive?.({
      type: "events",
      events: [
        {
          seq: snapshot.seq + 1,
          sessionId: null,
          ts: new Date().toISOString(),
          type: "settings.updated",
          payload: { settings: snapshot.settings },
        } as EventEnvelope,
      ],
    });
    await vi.waitFor(() => expect(queries.getQueryState(key)?.isInvalidated).toBe(true));
  } finally {
    stop();
  }
});
