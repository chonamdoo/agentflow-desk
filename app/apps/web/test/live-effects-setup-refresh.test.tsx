import type { EventEnvelope, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { LiveEffects } from "@/components/shell/live-effects";
import { snapshot } from "./attention-fixtures";

const live = vi.hoisted(() => ({
  listener: null as ((env: EventEnvelope) => void) | null,
  snap: null as Snapshot | null,
}));

vi.mock("@/lib/realtime", () => ({
  onBotEvent: () => () => {},
  onLiveEvent: (listener: (env: EventEnvelope) => void) => {
    live.listener = listener;
    return () => {
      live.listener = null;
    };
  },
}));
vi.mock("@tanstack/react-router", () => ({ useNavigate: () => vi.fn() }));
vi.mock("@/lib/api", () => ({ isMockMode: true, serverOrigin: "", useClient: () => ({}) }));
vi.mock("@/lib/voice/read-aloud", () => ({ startReadAloud: () => () => {} }));
vi.mock("@/components/shell/use-attention", () => ({ useAttention: () => {} }));
vi.mock("@/lib/queries", () => ({
  snapshotKey: ["snapshot"],
  setupKey: ["setup"],
  useSnapshot: () => ({ data: live.snap }),
}));
vi.mock("@/lib/platform", () => ({
  platform: { setBadge: () => {}, isFocused: () => true, notify: () => {} },
}));

const turnFailed = (seq: number, code: string): EventEnvelope => ({
  seq,
  sessionId: "s1",
  ts: "2026-12-11T00:00:00.000Z",
  type: "agent.turn.failed",
  payload: {
    type: "turn.failed",
    threadId: "t1",
    turnId: `u${seq}`,
    error: { code, message: "failed", retryable: code !== "auth_required" },
  },
});

function setup() {
  live.snap = snapshot(1, []);
  const queryClient = new QueryClient();
  queryClient.setQueryData(["snapshot"], live.snap);
  queryClient.setQueryData(["setup"], { ready: true, checks: [] });
  queryClient.setQueryData(["setup", "claude-sdk"], { installed: true });
  render(
    <QueryClientProvider client={queryClient}>
      <LiveEffects />
    </QueryClientProvider>,
  );
  return {
    queryClient,
    emit: (env: EventEnvelope) => act(() => live.listener?.(env)),
    setupInvalidated: () => queryClient.getQueryState(["setup"])?.isInvalidated ?? false,
    sdkInvalidated: () =>
      queryClient.getQueryState(["setup", "claude-sdk"])?.isInvalidated ?? false,
  };
}

describe("setup status after a provider login expires (#672 A2)", () => {
  it("refetches setup status only when a turn fails with auth_required", () => {
    const { emit, setupInvalidated } = setup();
    emit(turnFailed(2, "cli_error"));
    emit(turnFailed(3, "usage_limit_reached"));
    expect(setupInvalidated()).toBe(false);
    emit(turnFailed(4, "auth_required"));
    expect(setupInvalidated()).toBe(true);
  });

  it("does not refetch other setup queries that only share the prefix", () => {
    const { emit, sdkInvalidated } = setup();
    emit(turnFailed(2, "auth_required"));
    expect(sdkInvalidated()).toBe(false);
  });
});
