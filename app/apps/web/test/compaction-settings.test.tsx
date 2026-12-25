import { SessionUsage } from "@codeden/contracts";
import { cleanup, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ContextWindow } from "@/components/composer/context-window";
import { mockUsageApi } from "@/components/usage/mock-data";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { COMPACTION_SETTINGS_ANCHOR } from "@/lib/compact-session";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";
import "./focused-deeplink-setup";

let stop: (() => void) | undefined;

function close() {
  cleanup();
  stop?.();
  stop = undefined;
}

beforeEach(() => {
  localStorage.clear();
  useLocaleStore.getState().setLanguage("en");
});

afterEach(() => {
  close();
  vi.restoreAllMocks();
});

describe("compaction in the usage window", () => {
  const session = makeSession({
    id: "s-compaction-window",
    projectId: "p-storefront",
    role: "agent",
    status: "idle",
    provider: "claude",
    model: "claude-sonnet-4-6",
    purpose: "Compaction window",
    workKey: "issue:2697",
  });

  function usage(
    idle?: { wouldTrigger: boolean | null; blockedReason: string | null } | null,
    costStatus: "estimated" | "no_data" = "estimated",
  ) {
    return SessionUsage.parse({
      sessionId: session.id,
      totals: {
        inputTokens: 100_000,
        outputTokens: 1_000,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        reasoningTokens: 0,
        totalTokens: 101_000,
        costUsd: 0.4,
        resolvedCostUsd: 0.4,
        costStatus,
        usageStatus: "observed",
        estimatedCostUsd: 0.4,
        unpricedTurns: 0,
        turns: 1,
        sessions: 1,
        cacheHitRate: null,
      },
      turns: 1,
      latestTurnContextTokens: 120_000,
      contextUsage: {
        model: "claude-sonnet-4-6",
        usageStatus: "observed",
        usedTokens: 120_000,
        remainingTokens: 80_000,
        contextWindowTokens: 200_000,
        usedPercent: 60,
        compaction: {
          owner: "user",
          source: "user_setting",
          inheritedFrom: null,
          thresholdPercent: 80,
          thresholdTokens: 160_000,
          wouldTrigger: false,
          autoCompactCount: 0,
          manualCompactCount: 0,
          totalCompactCount: 0,
          ...(idle === null && { idle }),
          ...(idle && {
            idle: {
              owner: "user",
              source: "user_idle_setting",
              minUsedPercent: 50,
              minUsedTokens: 100_000,
              cacheLifetimeMs: 3_600_000,
              idleCompactCount: 2,
              ...idle,
            },
          }),
        },
      },
    });
  }

  it("gives an unseen local provider the same settings, without the button it cannot run", async () => {
    const unseen = makeSession({ ...session, provider: "unseen-local-llm", model: "local-model" });
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(
      usage({ wouldTrigger: true, blockedReason: null }, "no_data"),
    );
    const client = createMockClient();
    const { providers } = (await client.getSnapshot()).runner;
    expect(providers.some((p) => p.id === unseen.provider)).toBe(false);
    renderWithClient(<ContextWindow session={unseen} />, client, { withRouter: true });

    expect(await screen.findByTestId("session-compaction-controls")).toBeTruthy();
    expect(screen.getByTestId("context-compaction-policy").textContent).toContain("80%");
    expect(screen.getByTestId("context-compaction-idle").textContent).toContain("from 50%");
    expect(screen.getByTestId("open-compaction-settings").getAttribute("href")).toBe(
      `/settings/general#${COMPACTION_SETTINGS_ANCHOR}`,
    );
    expect(screen.queryByTestId("compact-now")).toBeNull();
  });
});
