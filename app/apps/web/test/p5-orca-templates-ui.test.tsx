import type {
  BOT_TEMPLATE_CATEGORIES,
  BotTemplateListingV1,
  StopReason,
  VerifiedScopeReceipt,
  WorkBoardSnapshot,
} from "@codeden/contracts";

type BotTemplateCategory = (typeof BOT_TEMPLATE_CATEGORIES)[number]["id"];

import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  applyWorkBoardStreamMessage,
  createEmptyWorkBoardProjection,
  formatRelativeAgeFromAsOf,
  projectWorkBoardBuckets,
} from "../src/components/bots/bot-board-projection.hot";
import { BotCreateModal } from "../src/components/bots/bot-create-modal";
import type { BotTemplatesResponse } from "../src/components/bots/bot-templates-api";
import { BotTemplatesModal } from "../src/components/bots/bot-templates-modal";
import { type BotRosterItem, BotWorkspace } from "../src/components/bots/bot-workspace";

const PROHIBITED_PRIMARY_UI_RE =
  /\b(?:L0|L1|L2|L3|Class\s+B|Arbiter|SOUL\s+SHA-256|native_recipe_v2|Inert)\b/;

function makeBot(overrides?: Partial<BotRosterItem>): BotRosterItem {
  return {
    botId: "bot-ui-1",
    name: "PR 리뷰 도우미",
    role: "PR 변경점을 요약합니다",
    isPrimary: false,
    status: "idle",
    autonomyLevel: 0,
    soulSha256: "a".repeat(64),
    modelLabel: "default",
    harnessLabel: "claude",
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [
      {
        routineId: "bot-ui-1:daily-pr-check",
        name: "아침 PR 요약",
        triggerKind: "cron",
        precheckStatus: "paused",
        lastTickResult: "paused",
      },
    ],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
    ...overrides,
  };
}

function makeTemplatesData(): BotTemplatesResponse {
  const categories: Array<{ id: BotTemplateCategory; labelKo: string; count: number }> = [
    { id: "all", labelKo: "모두", count: 17 },
    { id: "coding", labelKo: "Coding", count: 6 },
    { id: "releases_ci", labelKo: "Releases & CI", count: 3 },
    { id: "support_triage", labelKo: "지원 및 분류", count: 0 },
    { id: "planning_docs", labelKo: "Planning & docs", count: 2 },
    { id: "ops", labelKo: "Ops", count: 2 },
    { id: "personal_assistant", labelKo: "개인 비서", count: 4 },
  ];
  const makeListing = (
    idx: number,
    cat: Exclude<BotTemplateCategory, "all">,
    needsSetup = true,
  ): BotTemplateListingV1 => ({
    templateId: `tpl-${idx}`,
    packId: `pack-${idx}`,
    packVersion: 1,
    galleryCategory: cat,
    titleKo: `템플릿 ${idx}`,
    summaryKo: `요약 ${idx}`,
    source: "builtin",
    sampleChatMd: "질문: 변경점을 요약해 주세요.",
    firstStepsKo: ["저장소 연결", "안전 테스트 실행"],
    bundledSkills: [{ skillId: "status-brief", nameKo: "상태 브리핑" }],
    defaultTriggers: [{ label: "off", whenKo: "수동 실행", routineId: "brief" }],
    integrations: [
      {
        slot: "github",
        displayName: "GitHub",
        requirement: "required",
        state: needsSetup ? "not_connected" : "connected",
      },
    ],
    needsSetup,
  });

  const templates: BotTemplateListingV1[] = [
    ...Array.from({ length: 6 }, (_, i) => makeListing(i + 1, "coding", i === 0)),
    ...Array.from({ length: 3 }, (_, i) => makeListing(i + 7, "releases_ci", false)),
    ...Array.from({ length: 2 }, (_, i) => makeListing(i + 10, "planning_docs", false)),
    ...Array.from({ length: 2 }, (_, i) => makeListing(i + 12, "ops", true)),
    ...Array.from({ length: 4 }, (_, i) => makeListing(i + 14, "personal_assistant", true)),
  ];
  return { categories, templates };
}

function collectPrimaryTextExcludingDiagnostics(root: HTMLElement): string {
  const clone = root.cloneNode(true) as HTMLElement;
  for (const el of Array.from(clone.querySelectorAll("[data-diagnostics-drawer='true']"))) {
    el.remove();
  }
  return clone.textContent ?? "";
}

describe("P5 Working Bots 2.0 UI, O8 Isolation, Hot Projection & Safe Modal Flows", () => {
  it("O8 & M4 & Review Alpha & StopReason: isolates technical tokens inside collapsed DiagnosticsDrawer", () => {
    const receipt: VerifiedScopeReceipt = {
      verifiedScope: [
        {
          check: "단위 테스트 12건 통과",
          gitSha: "162f571a",
          environment: "local",
          result: "pass",
        },
        {
          check: "타입 검사 통과",
          gitSha: "162f571a",
          environment: "local",
          result: "pass",
        },
      ],
      unverifiedScope: [
        {
          check: "운영 서버 배포",
          reason: "미확인",
        },
      ],
    };
    const stopReason: StopReason = {
      kind: "provider_backoff",
      retryAt: 1_700_000_060_000,
      autoResumeEligible: true,
    };
    const boardSnapshot: WorkBoardSnapshot = {
      kind: "snapshot",
      epoch: 2,
      seq: 5,
      asOf: 1_700_000_000_000,
      workingCount: 1,
      needsYouCount: 1,
      bots: [
        {
          botId: "bot-ui-1",
          displayName: "PR 리뷰 도우미",
          workingCount: 1,
          needsYouCount: 1,
          activeRing: true,
          estopped: false,
        },
      ],
      rows: [
        {
          truth: "af",
          rowId: "af:del-1",
          bucket: "in_progress",
          botId: "bot-ui-1",
          delegationId: "del-1",
          projectId: "proj-1",
          afRunId: "af-1",
          cardKey: "bot:step-1",
          cardState: "WORKING",
          title: "PR 리뷰 위임 실행",
          unread: false,
          updatedAt: 1_699_999_940_000,
          stopReason: null,
        },
        {
          truth: "bot",
          rowId: "bot:run-dry-1",
          bucket: "needs_you",
          botId: "bot-ui-1",
          runId: "run-dry-1",
          botRunState: "NEEDS_YOU",
          deliverableSealed: false,
          title: "안전 테스트 확인 대기",
          unread: true,
          updatedAt: 1_699_999_970_000,
          stopReason,
        },
      ],
      nextCursor: null,
    };

    const { container } = render(
      <BotWorkspace
        bots={[makeBot()]}
        rooms={[
          {
            roomId: "room-1",
            name: "리뷰 룸",
            memberCount: 2,
            activeChainStatus: "halted_loop",
          },
        ]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        boardSnapshot={boardSnapshot}
        activeStopReason={stopReason}
        reviewReceipt={receipt}
        onDispatchTicket={() => {}}
        onToggleRoutine={() => {}}
      />,
    );

    expect(screen.getByTestId("m4-guarantee-grade").textContent).toContain("Grade D");
    expect(screen.getByTestId("stop-reason-provider-backoff")).toBeTruthy();
    expect(screen.getByTestId("review-alpha-verified").textContent).toContain(
      "단위 테스트 12건 통과",
    );
    expect(screen.getByTestId("review-alpha-unverified").textContent).toContain("운영 서버 배포");
    expect(screen.getByTestId("sidebar-bot-working-bot-ui-1").textContent).toBe("1");

    const drawer = screen.getByTestId("diagnostics-drawer") as HTMLDetailsElement;
    expect(drawer.open).toBe(false);
    expect(drawer.getAttribute("data-diagnostics-drawer")).toBe("true");
    expect(drawer.textContent).toContain("SOUL SHA-256");

    const primaryText = collectPrimaryTextExcludingDiagnostics(container);
    expect(primaryText).not.toMatch(PROHIBITED_PRIMARY_UI_RE);

    const inspector = screen.getByTestId("bot-inspector");
    fireEvent.click(within(inspector).getByRole("tab", { name: "Permissions" }));
    expect(collectPrimaryTextExcludingDiagnostics(container)).not.toMatch(PROHIBITED_PRIMARY_UI_RE);
    expect(within(inspector).getByTestId("inspector-panel-permissions").textContent).toContain(
      "팀 위임 실행",
    );

    fireEvent.click(within(inspector).getByRole("tab", { name: "Routines" }));
    expect(
      within(inspector).getByTestId("routine-test-run-bot-ui-1:daily-pr-check").textContent,
    ).toBe("안전 테스트 실행");
  });

  it("BotTemplatesModal renders 17 templates, 7 pills with empty support_triage, Needs setup, and From a link toggle", () => {
    const data = makeTemplatesData();
    render(
      <BotTemplatesModal
        open
        data={data}
        onClose={() => {}}
        onOpenBlankBot={() => {}}
        onPreviewReady={() => {}}
      />,
    );

    expect(screen.getByTestId("bot-templates-modal")).toBeTruthy();
    expect(screen.getByTestId("template-category-support_triage").textContent).toContain(
      "지원 및 분류 (0)",
    );
    fireEvent.click(screen.getByTestId("template-category-support_triage"));
    expect(screen.getByTestId("template-category-empty")).toBeTruthy();

    fireEvent.click(screen.getByTestId("template-category-all"));
    expect(screen.getByTestId("template-list-item-tpl-1").textContent).toContain("Needs setup");

    fireEvent.click(screen.getByTestId("templates-from-link-toggle"));
    expect(screen.getByTestId("from-a-link-panel")).toBeTruthy();
  });

  it("N-TPL-3 & N-TPL-6: BotCreateModal renders declared non-external agents, Korean slug salt, and NL chips never auto-elevate permission", () => {
    const onSubmit = vi.fn();
    render(
      <BotCreateModal
        open
        initialHosts={[
          {
            hostId: "local",
            kind: "local",
            label: "로컬 Mac (macOS)",
            address: "127.0.0.1",
            state: "ready",
            selectable: true,
          },
          {
            hostId: "remote-1",
            kind: "remote_agentflow",
            label: "원격 빌드 서버",
            address: "build.local:4040",
            state: "server_required",
            selectable: false,
          },
        ]}
        initialAgents={[
          { harness: "claude", label: "Claude", tier: "scoped", installed: true },
          { harness: "codex", label: "Codex", tier: "scoped", installed: true },
        ]}
        initialImportCandidates={[{ sourceId: "hermes", label: "이전 로컬 봇", detected: true }]}
        onSubmit={onSubmit}
        onCancel={() => {}}
      />,
    );

    const dialog = screen.getByTestId("bot-create-modal");
    expect(screen.getByTestId("bring-it-over-banner")).toBeTruthy();

    const hostSelect = screen.getByTestId("bot-exec-host-select") as HTMLSelectElement;
    const remoteOption = Array.from(hostSelect.options).find((o) => o.value === "remote-1");
    expect(remoteOption?.disabled).toBe(true);
    expect(remoteOption?.textContent).toContain("AgentFlow 서버 필요");

    fireEvent.click(screen.getByTestId("nl-chip-PR 체크리스트 정리"));
    expect(screen.getByTestId("bot-nl-hint")).toBeTruthy();

    fireEvent.change(within(dialog).getByLabelText("Bot display name"), {
      target: { value: "한글 리뷰 봇" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create Bot" }));

    expect(onSubmit).toHaveBeenCalledTimes(1);
    const submitted = onSubmit.mock.calls[0]?.[0] as {
      slug: string;
      autonomyLevel: number;
      execHostId?: string;
    };
    expect(submitted.slug).toMatch(/^bot-[0-9a-f]{6}$/);
    expect(submitted.autonomyLevel).toBe(1);
    expect(submitted.execHostId).toBe("local");
  });

  it("bot-board-projection.hot applies monotonic (epoch, seq) guard, separates af/bot truth, and formats relative age from asOf", () => {
    let state = createEmptyWorkBoardProjection(1_000_000);
    state = applyWorkBoardStreamMessage(state, {
      kind: "snapshot",
      epoch: 2,
      seq: 3,
      asOf: 1_700_000_000_000,
      workingCount: 0,
      needsYouCount: 0,
      bots: [],
      rows: [],
      nextCursor: null,
    });

    state = applyWorkBoardStreamMessage(state, {
      kind: "delta",
      epoch: 1,
      seq: 99,
      asOf: 1_700_000_010_000,
      upsertedRows: [],
      removedRowIds: [],
    });
    expect(state.epoch).toBe(2);
    expect(state.seq).toBe(3);

    state = applyWorkBoardStreamMessage(state, {
      kind: "delta",
      epoch: 2,
      seq: 4,
      asOf: 1_700_000_120_000,
      upsertedRows: [
        {
          truth: "af",
          rowId: "af:d1",
          bucket: "in_progress",
          botId: "bot-1",
          delegationId: "d1",
          projectId: "p1",
          afRunId: "r1",
          cardKey: "bot:s1",
          cardState: "WORKING",
          title: "AF task",
          unread: false,
          updatedAt: 1_700_000_000_000,
          stopReason: null,
        },
        {
          truth: "bot",
          rowId: "bot:b1",
          bucket: "needs_you",
          botId: "bot-1",
          runId: "b1",
          botRunState: "NEEDS_YOU",
          deliverableSealed: false,
          title: "Bot check",
          unread: true,
          updatedAt: 1_700_000_060_000,
          stopReason: null,
        },
      ],
      removedRowIds: [],
    });

    expect(state.seq).toBe(4);
    expect(state.workingCount).toBe(1);
    expect(state.needsYouCount).toBe(1);
    const buckets = projectWorkBoardBuckets(state.rows);
    expect(buckets.in_progress[0]?.truth).toBe("af");
    expect(buckets.needs_you[0]?.truth).toBe("bot");
    expect(formatRelativeAgeFromAsOf(1_700_000_000_000, 1_700_000_120_000)).toBe("2분 전");
  });
});
