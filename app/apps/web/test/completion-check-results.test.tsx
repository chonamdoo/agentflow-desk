import {
  type AgentEvent,
  type CompletionCheckItem,
  Item,
  type SessionCheckUsage,
  SessionSnapshot,
  SessionUsage,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TimelineRowView } from "@/components/thread/timeline-row";
import { Transcript } from "@/components/thread/transcript";
import { usageKeys } from "@/components/usage/api";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { MockWorld } from "@/lib/api/mock/world";
import {
  applyAgentEvent,
  type TranscriptState,
  transcriptFromSnapshot,
} from "@/lib/transcript/reducer";
import { buildTimeline } from "@/lib/transcript/timeline";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

vi.mock("@tanstack/react-virtual", () => ({
  useVirtualizer: ({ count }: { count: number }) => ({
    getVirtualItems: () =>
      Array.from({ length: count }, (_, index) => ({ index, key: index, start: 0 })),
    getTotalSize: () => 0,
    measureElement: () => {},
    scrollToIndex: () => {},
  }),
}));

const SESSION = "s-checkout";
const TS = "2026-12-22T04:00:00Z";
const LOG = "acme-verify failed:\n@everyone see the log";

function result(patch: Record<string, unknown> = {}) {
  return {
    id: "cc_1",
    kind: "completion_check",
    chainId: "cc_1",
    sessionId: SESSION,
    projectId: "p-storefront",
    originTurnId: "origin",
    state: "reported",
    status: "failed",
    reason: "limit_reached",
    stoppedBy: null,
    stopDetail: null,
    returnedCount: 3,
    maxReturns: 3,
    commandsHash: "a".repeat(64),
    failures: [
      { index: 0, command: "acme-verify --all", exitCode: 1, timedOut: false, logTailBytes: 8192 },
      { index: 1, command: "make slow", exitCode: null, timedOut: true, logTailBytes: 0 },
    ],
    autoTurnIds: ["auto-1", "auto-2"],
    updatedAt: TS,
    ...patch,
  };
}

function conversation(item: Record<string, unknown> = result()) {
  const snapshot = new MockWorld().sessionSnapshot(SESSION);
  const empty = transcriptFromSnapshot(
    SessionSnapshot.parse({ ...snapshot, items: [], turns: [] }),
  );
  const threadId = empty.rootThreadId ?? "";
  let seq = empty.seq;
  const apply = (state: TranscriptState, event: Record<string, unknown>) =>
    applyAgentEvent(state, event as AgentEvent, { seq: ++seq, ts: TS });
  const turn = (state: TranscriptState, turnId: string, kind?: string) =>
    apply(state, {
      type: "turn.started",
      sessionId: SESSION,
      threadId,
      turnId,
      ...(kind ? { kind } : {}),
    });
  const add = (state: TranscriptState, turnId: string, value: unknown) =>
    apply(state, {
      type: "item.completed",
      sessionId: SESSION,
      threadId,
      turnId,
      item: Item.parse(value),
    });
  const message = (id: string, input: Record<string, unknown>) => ({
    id,
    kind: "user_message",
    status: "completed",
    input: { attachments: [], ...input },
  });
  let state = turn(empty, "origin");
  state = add(state, "origin", message("m-1", { text: "Fix the build", origin: "owner" }));
  state = add(state, "origin", item);
  state = turn(state, "auto-1", "completion_check");
  state = add(state, "auto-1", message("m-2", { text: LOG, origin: "completion_check" }));
  state = turn(state, "auto-2", "completion_check");
  state = add(state, "auto-2", message("m-3", { text: LOG, origin: "completion_check" }));
  state = add(state, "auto-2", message("m-4", { text: "Stop, use pnpm", origin: "owner" }));
  return { state, threadId };
}

function clientWithFeature(open: boolean) {
  const client = createMockClient();
  const snapshot = client.getSnapshot.bind(client);
  vi.spyOn(client, "getSnapshot").mockImplementation(async () => ({
    ...(await snapshot()),
    capabilities: {
      schema: 1,
      items: {
        "sessions.completion_checks": open
          ? { state: "available" }
          : { state: "unavailable", reason: "disabled" },
      },
    },
  }));
  return client;
}

function card(patch: Record<string, unknown> = {}, usage?: SessionCheckUsage) {
  useLocaleStore.setState({ language: "ko" });
  const { state, threadId } = conversation(result(patch));
  const row = buildTimeline(state, threadId).find((r) => r.type === "card");
  if (!row) throw new Error("no card row");
  const queryClient = new QueryClient();
  queryClient.setQueryData(usageKeys.session(SESSION), {
    ...SessionUsage.parse({ sessionId: SESSION, totals: totals(), turns: [] }),
    ...(usage ? { completionChecks: usage } : {}),
  });
  const view = render(
    <ClientProvider client={createMockClient()}>
      <QueryClientProvider client={queryClient}>
        <TimelineRowView row={row} sessionId={SESSION} />
      </QueryClientProvider>
    </ClientProvider>,
  );
  return view.getByTestId("completion-check-card").textContent ?? "";
}

function totals(patch: Record<string, unknown> = {}) {
  return {
    inputTokens: 9000,
    outputTokens: 100,
    cacheReadTokens: 0,
    cacheWriteTokens: 0,
    reasoningTokens: 0,
    costUsd: 0.15,
    estimatedCostUsd: 0,
    unpricedTurns: 0,
    turns: 2,
    sessions: 1,
    cacheHitRate: null,
    ...patch,
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useLocaleStore.setState({ language: "en" });
});

describe("the message the server sends back after a failed check", () => {
  it("is a numbered line, never the person's own bubble", () => {
    const { state, threadId } = conversation();
    const rows = buildTimeline(state, threadId);
    expect(rows.filter((r) => r.type === "check-return")).toMatchObject([
      { attempt: 1 },
      { attempt: 2 },
    ]);
    expect(rows.flatMap((r) => (r.type === "user" ? [r.item.id] : []))).toEqual(["m-1", "m-4"]);
  });

  it("does not show the log it carries", () => {
    useLocaleStore.setState({ language: "ko" });
    const { state, threadId } = conversation();
    const rows = buildTimeline(state, threadId).filter((r) => r.type === "check-return");
    renderWithClient(
      <div>
        {rows.map((row) => (
          <TimelineRowView key={row.key} row={row} sessionId={SESSION} />
        ))}
      </div>,
    );
    expect(screen.getAllByTestId("check-return-line").map((line) => line.textContent)).toEqual([
      "검사 결과를 봇에게 저절로 돌려줬어요 · 1번째",
      "검사 결과를 봇에게 저절로 돌려줬어요 · 2번째",
    ]);
    expect(document.body.textContent).not.toContain("@everyone");
  });
});

describe("the completion check result", () => {
  it.each([
    [{ state: "check_pending", status: null, reason: null }, "검사를 기다리는 중"],
    [
      {
        state: "check_pending",
        status: null,
        reason: null,
        stopDetail: "check_group_unverified",
      },
      "앞선 검사가 아직 끝나지 않아",
    ],
    [{ state: "check_running", status: null, reason: null }, "검사하는 중이에요"],
    [{ state: "retry_queued", status: null, reason: null }, "실패를 돌려보내는 중"],
    [{ state: "retry_running", status: null, reason: null }, "실패한 검사를 고치고 있어요"],
    [{ status: "passed", reason: null, returnedCount: 2 }, "2번 고친 뒤 통과했어요."],
    [{}, "3번 고쳤지만 통과하지 못해서 멈췄어요."],
    [{ reason: "no_progress" }, "바뀐 것이 없어 멈췄어요."],
    [
      { reason: "retry_unavailable", stopDetail: "unattended_write_unavailable" },
      "지금 권한으로는",
    ],
    [{ reason: "retry_unavailable", stopDetail: "auto_retry_off" }, "검사만 했어요."],
    [{ status: "not_run", reason: "approval_required" }, "다시 승인해야 해요"],
    [{ status: "not_run", reason: "stopped", stoppedBy: "estop" }, "비상 정지로 멈췄어요."],
  ])("says what happened for %o", (patch, text) => {
    expect(card(patch)).toContain(text);
  });

  it.each([
    { state: "teleporting", status: null, reason: null },
    { status: "maybe", reason: null },
    { status: "passed", reason: "cosmic_rays" },
    { status: "failed", reason: "stopped", stoppedBy: "gremlins" },
  ])("says it did not run for a value it does not know: %o", (patch) => {
    expect(card(patch)).toContain("검사를 실행하지 못했어요");
  });

  it("lists the failed commands with how each ended", () => {
    const text = card();
    expect(text).toContain("마지막 결과");
    expect(text).toContain("acme-verify --all종료 코드 1");
    expect(text).toContain("make slow시간이 넘었어요");
    expect(text).toContain("3번 (최대 3번)");
  });

  it("has no usage line while the server sends none", () => {
    expect(card()).not.toContain("자동 턴에 쓴 양");
  });

  it.each([
    [{ usageStatus: "observed", unknownTurns: 0, totals: totals() }, ["토큰 9k · $0.15"]],
    [
      { usageStatus: "partial", unknownTurns: 1, totals: totals() },
      ["토큰 9k · $0.15", "1개 턴은 모름"],
    ],
    [
      {
        usageStatus: "observed",
        unknownTurns: 0,
        totals: totals({ costUsd: 0, unpricedTurns: 2 }),
      },
      ["토큰 9k · 비용 모름"],
    ],
    [{ usageStatus: "unknown", unknownTurns: 2, totals: null }, ["모름아직 받지 못한"]],
  ])("shows what the automatic turns used: %o", (usage, parts) => {
    const text = card({}, { turns: 2, ...usage } as SessionCheckUsage);
    for (const part of parts) expect(text).toContain(part);
    expect(text).not.toContain("$0.00");
  });

  it("reads a usage status it does not know as unknown", () => {
    const parsed = SessionUsage.parse({
      sessionId: SESSION,
      totals: totals(),
      turns: [],
      completionChecks: { turns: 1, unknownTurns: 0, usageStatus: "guessed", totals: null },
    });
    expect(parsed.completionChecks?.usageStatus).toBe("unknown");
  });

  it("replaces the same item as the state changes", () => {
    const { state, threadId } = conversation(
      result({ state: "check_running", status: null, reason: null }),
    );
    const after = applyAgentEvent(
      state,
      {
        type: "item.completed",
        sessionId: SESSION,
        threadId,
        turnId: "origin",
        item: Item.parse(result({ status: "passed", reason: null })) as CompletionCheckItem,
      } as unknown as AgentEvent,
      { seq: state.seq + 1, ts: TS },
    );
    const cards = buildTimeline(after, threadId).filter((r) => r.type === "card");
    expect(cards).toMatchObject([{ item: { status: "passed" }, latestCheck: true }]);
  });
});

describe("the completion check result while the feature is closed", () => {
  it.each([
    [true, 1],
    [false, 0],
  ])("open: %s, cards: %i", async (open, count) => {
    const client = clientWithFeature(open);
    const { state, threadId } = conversation();
    renderWithClient(
      <Transcript transcript={state} threadId={threadId} sessionId={SESSION} />,
      client,
    );
    await waitFor(() => expect(screen.getAllByTestId("check-return-line")).toHaveLength(2));
    await waitFor(() => expect(client.getSnapshot).toHaveBeenCalled());
    await waitFor(() =>
      expect(screen.queryAllByTestId("completion-check-card")).toHaveLength(count),
    );
  });
});
