import type {
  DiffResult,
  DiffScope,
  FactoryItemCost,
  FactoryScorecardRow,
  Session,
  Snapshot,
} from "@codeden/contracts";
import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { costText } from "@/components/factory/item-cost";
import { costPerMerge } from "@/components/factory/scorecard";
import { LiveEffects } from "@/components/shell/live-effects";
import { DiffPanel } from "@/components/workbench/diff-panel";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

describe("Shell and page controls", () => {
  it("syncs server settings.appearance.language in LiveEffects without looping", async () => {
    const base = createMockClient();
    const client = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          settings: {
            ...snap.settings,
            appearance: { ...snap.settings.appearance, language: "ko" as const },
          },
        };
      },
    };

    renderWithClient(<LiveEffects />, client, { withRouter: true });

    await waitFor(() => {
      expect(useLocaleStore.getState().language).toBe("ko");
      expect(document.documentElement.lang).toBe("ko");
    });
  });

  it("renders cost, diff, and git bar copy in Korean when language is ko", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const unpricedItem: FactoryItemCost = {
      usd: 0,
      tokens: 1200,
      estimatedUsd: 0,
      unpricedTurns: 2,
      turns: 2,
      sessions: 1,
      apiEquivalent: false,
      cap: null,
    };
    const unpricedRow: FactoryScorecardRow = {
      key: "claude:unknown",
      builder: { provider: "claude", model: null },
      reviewer: null,
      finished: 1,
      merged: 1,
      failed: 0,
      firstPass: 1,
      reviseRounds: 0,
      reverted: 0,
      medianMergeMs: 1000,
      costUsd: 0,
      costPerMergeUsd: 0,
      estimatedUsd: 0,
      unpricedTurns: 1,
      apiEquivalent: false,
      spotChecked: 0,
      spotProblems: 0,
    };
    expect(costText(unpricedItem)).toBe("미집계");
    expect(costPerMerge(unpricedRow)).toBe("미집계");

    const session = {
      id: "s-ko",
      role: "agent",
      status: "idle",
      provider: "claude",
      projectId: "p1",
      title: "Ko diff check",
      createdAt: "2026-11-14T10:00:00.000Z",
    } as Session;
    const client = {
      ...createMockClient(),
      getSnapshot: async () => ({ sessions: [session], projects: [] }) as unknown as Snapshot,
      gitStatus: async () => ({
        branch: "main",
        baseBranch: "main",
        ahead: 0,
        behind: 0,
        files: [],
      }),
      getDiff: async (_id: string, scope: DiffScope): Promise<DiffResult> => ({
        scope,
        files: [],
        turns: [],
      }),
    };
    renderWithClient(<DiffPanel sessionId="s-ko" />, client, { withRouter: true });

    expect(await screen.findByText("아직 변경 사항이 없어요")).toBeTruthy();
    expect(screen.getByRole("button", { name: /모든 변경/ })).toBeTruthy();
    expect(await screen.findByText("변경 없음")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Commit" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Push" })).toBeTruthy();
    expect(screen.queryByText("No changes yet")).toBeNull();
    expect(screen.queryByText("clean")).toBeNull();
  });
});
