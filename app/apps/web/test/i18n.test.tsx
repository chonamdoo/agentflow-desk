import type {
  DiffResult,
  DiffScope,
  FactoryItemCost,
  FactoryScorecardRow,
  FactoryWorkItem,
  LocalSttStatus,
  Session,
  Snapshot,
} from "@codeden/contracts";
import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { costText } from "@/components/factory/item-cost";
import { costPerMerge } from "@/components/factory/scorecard";
import { NeedActions } from "@/components/factory-view/need-actions";
import type { ViewCard } from "@/components/factory-view/stages";
import { WhisperModelStatus } from "@/components/settings/local-whisper";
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

  it("renders action button labels and aria-labels in both ko and en", async () => {
    const workItem: FactoryWorkItem = {
      id: "wi-7",
      title: "Fix retry copy",
      workKey: "issue:7",
      issue: { number: 7, url: "https://github.com/acme/shop/issues/7" },
      pr: null,
      score: null,
      sessionId: null,
      reviewerSessionId: null,
      activeSessionId: null,
      stage: "failed",
      step: "stopped",
      type: "bug",
      trust: "trusted",
      author: "octocat",
      source: "issue",
      specApproval: null,
      attempts: 0,
      reason: "Stopped without a PR",
      note: null,
      failureKind: "checks",
      stepSince: "2026-11-14T10:00:00.000Z",
      mergedAt: null,
      finishedAt: "2026-11-14T10:00:00.000Z",
      checks: null,
      ownedPr: null,
      recovering: false,
      cost: null,
      updatedAt: "2026-11-14T10:00:00.000Z",
    };
    const needCard: ViewCard = {
      item: workItem,
      place: "needs_you",
      state: "failed",
      pr: null,
      activity: "Stopped",
      since: "2026-11-14T10:00:00.000Z",
      sessionId: null,
      need: { kind: "retry_or_dismiss", label: "Failed" },
      waitBadge: null,
      ownerLabel: null,
    };
    const whisperStatus = (state: "failed" | "downloading" | "installed"): LocalSttStatus => ({
      supported: true,
      platform: "darwin-arm64",
      unsupportedReason: null,
      location: "/tmp/whisper",
      runtime: {
        version: "1.1.3",
        state: "installed",
        receivedBytes: 100,
        totalBytes: 100,
        sizeOnDisk: 100,
        error: null,
      },
      models: [
        {
          id: "base.en",
          label: "Base (English)",
          hint: "Fast",
          englishOnly: true,
          recommended: true,
          state,
          receivedBytes: state === "downloading" ? 50 : state === "installed" ? 100 : 0,
          totalBytes: 100,
          sizeOnDisk: state === "installed" ? 100 : null,
          error: state === "failed" ? "boom" : null,
        },
      ],
    });
    const client = createMockClient();
    const cases = [
      {
        lang: "ko" as const,
        retry: "다시 시도",
        cancel: "취소",
        needRetry: "다시 시도 #7",
        needDismiss: "닫기 #7",
        deleteLabel: "Base (English) 모델 삭제",
      },
      {
        lang: "en" as const,
        retry: "Retry",
        cancel: "Cancel",
        needRetry: "Retry #7",
        needDismiss: "Dismiss #7",
        deleteLabel: "Delete the Base (English) model",
      },
    ];
    try {
      for (const expected of cases) {
        useLocaleStore.getState().setLanguage(expected.lang);
        const view = renderWithClient(
          <div>
            <section data-testid="i18n-need">
              <NeedActions card={needCard} projectId="p1" />
            </section>
            <section data-testid="i18n-whisper-failed">
              <WhisperModelStatus status={whisperStatus("failed")} modelId="base.en" />
            </section>
            <section data-testid="i18n-whisper-downloading">
              <WhisperModelStatus status={whisperStatus("downloading")} modelId="base.en" />
            </section>
            <section data-testid="i18n-whisper-installed">
              <WhisperModelStatus status={whisperStatus("installed")} modelId="base.en" />
            </section>
          </div>,
          client,
          { withRouter: true },
        );

        const withinSection = async (id: string) => {
          const el = await screen.findByTestId(id);
          return {
            getButton: (name: string) =>
              waitFor(() => {
                const button = Array.from(el.querySelectorAll("button")).find(
                  (node) => (node.getAttribute("aria-label") ?? node.textContent?.trim()) === name,
                );
                expect(button).toBeTruthy();
                return button as HTMLButtonElement;
              }),
          };
        };

        const needRetryBtn = await (await withinSection("i18n-need")).getButton(expected.needRetry);
        expect(needRetryBtn.getAttribute("aria-label")).toContain(
          needRetryBtn.textContent?.trim() ?? "",
        );
        const needDismissBtn = await (await withinSection("i18n-need")).getButton(
          expected.needDismiss,
        );
        expect(needDismissBtn.getAttribute("aria-label")).toContain(
          needDismissBtn.textContent?.trim() ?? "",
        );
        await (await withinSection("i18n-whisper-failed")).getButton(expected.retry);
        await (await withinSection("i18n-whisper-downloading")).getButton(expected.cancel);
        const deleteBtn = await (await withinSection("i18n-whisper-installed")).getButton(
          expected.deleteLabel,
        );
        expect(deleteBtn.getAttribute("aria-label")).toContain(deleteBtn.textContent?.trim() ?? "");

        view.unmount();
      }
    } finally {
      useLocaleStore.getState().setLanguage("en");
    }
  });
});
