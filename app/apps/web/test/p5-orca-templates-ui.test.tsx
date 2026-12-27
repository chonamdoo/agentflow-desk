import type {
  BOT_TEMPLATE_CATEGORIES,
  BotTemplateListingV1,
  StopReason,
  VerifiedScopeReceipt,
  WorkBoardSnapshot,
} from "@codeden/contracts";

type BotTemplateCategory = (typeof BOT_TEMPLATE_CATEGORIES)[number]["id"];

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { StrictMode, useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { dispatchBotEvent } from "@/lib/realtime";
import {
  applyWorkBoardStreamMessage,
  createEmptyWorkBoardProjection,
  formatRelativeAgeFromAsOf,
  projectWorkBoardBuckets,
} from "../src/components/bots/bot-board-projection.hot";
import { BotCreateModal } from "../src/components/bots/bot-create-modal";
import { BotPackGallery } from "../src/components/bots/bot-pack-gallery";
import {
  type BotTemplatesResponse,
  fetchBotRolePacks,
  fetchBotTemplates,
} from "../src/components/bots/bot-templates-api";
import { BotTemplatesModal } from "../src/components/bots/bot-templates-modal";
import { type BotRosterItem, BotWorkspace } from "../src/components/bots/bot-workspace";
import { approveAndCommitPackInstall } from "../src/components/bots/bots-api";
import { RoutineEditor } from "../src/components/bots/routine-editor";
import { WorkBoardPanel } from "../src/components/bots/work-board-panel";
import { BotsPage } from "../src/routes/bots";
import { useLocaleStore } from "../src/stores/locale";
import { ClientWrapper } from "./utils";

const PROHIBITED_PRIMARY_UI_RE =
  /\b(?:L0|L1|L2|L3|Class\s+B|(?:Input)?Arbiter|SOUL\s+SHA-256|native_recipe_v2|Inert)\b/;

function StrictBoardProbe() {
  const [proj, setProj] = useState(() =>
    applyWorkBoardStreamMessage(createEmptyWorkBoardProjection(1_000_000), {
      kind: "snapshot",
      epoch: 1,
      seq: 1,
      asOf: 1_700_000_000_000,
      workingCount: 0,
      needsYouCount: 0,
      bots: [
        {
          botId: "bot-strict",
          displayName: "Strict Bot",
          workingCount: 0,
          needsYouCount: 0,
          activeRing: false,
          estopped: false,
        },
      ],
      rows: [],
      nextCursor: null,
    }),
  );
  return (
    <div>
      <span data-testid="strict-working-count">{proj.workingCount}</span>
      <span data-testid="strict-bot-working">{proj.bots[0]?.workingCount ?? 0}</span>
      <button
        type="button"
        data-testid="strict-apply-delta"
        onClick={() =>
          setProj((prev) =>
            applyWorkBoardStreamMessage(prev, {
              kind: "delta",
              epoch: 1,
              seq: 2,
              asOf: 1_700_000_010_000,
              upsertedRows: [
                {
                  truth: "bot",
                  rowId: "bot:r-strict",
                  bucket: "in_progress",
                  botId: "bot-strict",
                  runId: "r-strict",
                  botRunState: "RUNNING",
                  deliverableSealed: false,
                  title: "Strict run",
                  unread: false,
                  updatedAt: 1_700_000_010_000,
                  stopReason: null,
                },
              ],
              removedRowIds: [],
            }),
          )
        }
      >
        apply
      </button>
    </div>
  );
}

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
        paused: true,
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
    { id: "all", labelKo: "전체", count: 17 },
    { id: "coding", labelKo: "개발·코드", count: 6 },
    { id: "releases_ci", labelKo: "릴리스·CI", count: 3 },
    { id: "support_triage", labelKo: "지원·분류", count: 0 },
    { id: "planning_docs", labelKo: "기획·문서", count: 2 },
    { id: "ops", labelKo: "운영·장애", count: 2 },
    { id: "personal_assistant", labelKo: "개인 비서·채널", count: 4 },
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
      { wrapper: ClientWrapper },
    );

    expect(screen.getByTestId("m4-guarantee-grade").textContent).toContain(
      "중단 보장 수준 확인 중",
    );
    expect(screen.getByTestId("stop-reason-provider-backoff")).toBeTruthy();
    expect(screen.getByTestId("review-alpha-verified").textContent).toContain(
      "단위 테스트 12건 통과",
    );
    expect(screen.getByTestId("review-alpha-unverified").textContent).toContain("운영 서버 배포");
    expect(screen.queryByTestId("bot-inspector")).toBeNull();
    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));

    const drawer = screen.getByTestId("diagnostics-drawer") as HTMLDetailsElement;
    expect(drawer.open).toBe(false);
    expect(drawer.getAttribute("data-diagnostics-drawer")).toBe("true");
    expect(drawer.textContent).toContain("SOUL SHA-256");

    const primaryText = collectPrimaryTextExcludingDiagnostics(container);
    expect(primaryText).not.toMatch(PROHIBITED_PRIMARY_UI_RE);

    const inspector = screen.getByTestId("bot-inspector");
    fireEvent.click(within(inspector).getByRole("tab", { name: "확인 기준" }));
    expect(collectPrimaryTextExcludingDiagnostics(container)).not.toMatch(PROHIBITED_PRIMARY_UI_RE);
    expect(within(inspector).getByTestId("inspector-panel-permissions").textContent).toContain(
      "바로 실행",
    );

    fireEvent.click(within(inspector).getByRole("tab", { name: "설정" }));
    const routinesDisclosure = within(inspector).getByTestId("inspector-disclosure-routines");
    fireEvent.click(routinesDisclosure.querySelector("summary") as HTMLElement);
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
      "지원·분류 (0)",
    );
    fireEvent.click(screen.getByTestId("template-category-support_triage"));
    expect(screen.getByTestId("template-category-empty")).toBeTruthy();

    fireEvent.click(screen.getByTestId("template-category-all"));
    expect(screen.getByTestId("template-list-item-tpl-1").textContent).toContain("연결 필요");

    fireEvent.click(screen.getByTestId("templates-from-link-toggle"));
    expect(screen.getByTestId("from-a-link-panel")).toBeTruthy();
  });

  it("07:38 BotTemplatesModal shows my bots, live detail preview, duplicate detection, and clone/open actions", () => {
    const data = makeTemplatesData();
    const onSelectExistingBot = vi.fn();
    const onDuplicateBot = vi.fn();
    const myBot = makeBot({
      botId: "bot-pr-existing",
      name: "템플릿 1",
      originTemplateId: "tpl-1",
      status: "thinking",
    });

    render(
      <BotTemplatesModal
        open
        data={data}
        bots={[myBot]}
        botRunsByBotId={{
          "bot-pr-existing": [
            {
              runId: "run-live-1",
              botId: "bot-pr-existing",
              prompt: "열린 PR 3건 검토",
              state: "RUNNING",
              summary: null,
              createdAt: 1_700_000_000_000,
              updatedAt: 1_700_000_000_000,
            },
          ],
        }}
        botMessagesByBotId={{
          "bot-pr-existing": [
            {
              messageId: "msg-1",
              conversationId: "conv-1",
              botId: "bot-pr-existing",
              seq: 1,
              role: "assistant",
              content: "PR #4121 체크리스트를 작성했습니다.",
              createdAt: 1_700_000_000_000,
            },
          ],
        }}
        onClose={() => {}}
        onOpenBlankBot={() => {}}
        onSelectExistingBot={onSelectExistingBot}
        onDuplicateBot={onDuplicateBot}
        onPreviewReady={() => {}}
      />,
    );

    expect(screen.getByTestId("template-already-have-tpl-1").textContent).toContain("이미 있음");
    expect(screen.getByTestId("template-duplicate-banner").textContent).toContain("이미");
    fireEvent.click(screen.getByTestId("template-open-existing-btn"));
    expect(onSelectExistingBot).toHaveBeenCalledWith("bot-pr-existing");

    fireEvent.click(screen.getByTestId("template-category-my_bots"));
    const detail = screen.getByTestId("picker-my-bot-detail");
    expect(detail.textContent).toContain("지금 하는 일");
    expect(detail.textContent).toContain("열린 PR 3건 검토");
    expect(detail.textContent).toContain("마지막 대화");
    expect(detail.textContent).toContain("PR #4121 체크리스트를 작성했습니다.");
    expect(detail.textContent).toContain("켜져 있는 것");

    fireEvent.click(screen.getByTestId("picker-clone-my-bot-btn"));
    expect(onDuplicateBot).toHaveBeenCalledWith(myBot);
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
    expect(remoteOption?.textContent).toContain("Nara 서버 필요");

    fireEvent.click(screen.getByTestId("blocked-host-resolve-remote-1"));
    expect(screen.getByTestId("blocked-hosts-list").textContent).toContain(
      "대상 컴퓨터에서 Nara 서버를 시작한 뒤 다시 선택하세요.",
    );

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

  it("M09+M13+O8+T11+MINOR1+M19: weekday RoutineEditor, server guaranteeGrade & estopEpoch, First chat accept, link import O8 isolation, gallery + Blank bot callback, and permission suggestion chip", async () => {
    const onAcceptFirstChat = vi.fn();
    const { container, rerender } = render(
      <BotWorkspace
        bots={[
          makeBot({
            guaranteeGrade: {
              grade: "B",
              containment: "sandbox",
              labelKo: "Grade B · sandbox",
            },
            firstChatProposal: {
              templateId: "pr_review",
              routineId: "pr_review_follow_up",
              title: "PR 리뷰 확인 루틴",
              promptMd: "Check PRs",
              cron: "0 9 * * 1-5",
              scheduleMode: "weekly",
              timeOfDay: "09:00",
              daysOfWeek: ["mon", "tue", "wed", "thu", "fri"],
              summaryKo: "첫 대화 시 확인",
              accepted: false,
            },
          }),
        ]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        estopActive
        estopEpoch={7}
        onDispatchTicket={() => {}}
        onAcceptFirstChatProposal={onAcceptFirstChat}
      />,
      { wrapper: ClientWrapper },
    );

    expect(screen.getByTestId("m4-guarantee-grade").textContent).toBe("Grade B · sandbox");
    expect(screen.getByTestId("stop-reason-estop").textContent).toContain("epoch 7");
    expect((screen.getByTestId("first-chat-accept-btn") as HTMLButtonElement).disabled).toBe(true);

    rerender(
      <BotWorkspace
        bots={[
          makeBot({
            guaranteeGrade: {
              grade: "B",
              containment: "sandbox",
              labelKo: "Grade B · sandbox",
            },
            firstChatProposal: {
              templateId: "pr_review",
              routineId: "pr_review_follow_up",
              title: "PR 리뷰 확인 루틴",
              promptMd: "Check PRs",
              cron: "0 9 * * 1-5",
              scheduleMode: "weekly",
              timeOfDay: "09:00",
              daysOfWeek: ["mon", "tue", "wed", "thu", "fri"],
              summaryKo: "첫 대화 시 확인",
              accepted: false,
            },
          }),
        ]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        estopActive={false}
        estopEpoch={7}
        onDispatchTicket={() => {}}
        onAcceptFirstChatProposal={onAcceptFirstChat}
      />,
    );
    fireEvent.click(screen.getByTestId("first-chat-accept-btn"));
    expect(onAcceptFirstChat).toHaveBeenCalledWith("bot-ui-1", "pr_review");
    expect(collectPrimaryTextExcludingDiagnostics(container)).not.toMatch(PROHIBITED_PRIMARY_UI_RE);

    const linkRender = render(
      <BotTemplatesModal
        open
        data={makeTemplatesData()}
        onClose={() => {}}
        onOpenBlankBot={() => {}}
        onPreviewReady={() => {}}
      />,
    );
    const linkModal = within(linkRender.container);
    fireEvent.click(linkModal.getByTestId("templates-from-link-toggle"));
    const linkPanel = linkModal.getByTestId("bot-import-panel");
    expect(within(linkPanel).getByTestId("from-a-link-panel")).toBeTruthy();
    expect(within(linkPanel).getByLabelText("선택적 무결성 해시")).toBeTruthy();
    expect(linkPanel.textContent).toContain("안전 모드로 검토한 뒤 추가합니다");
    expect(linkPanel.textContent).not.toContain("SHA-256");
    expect(linkPanel.textContent).not.toMatch(PROHIBITED_PRIMARY_UI_RE);
    linkRender.unmount();

    const onOpenCreateBot = vi.fn();
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.includes("/api/bots/templates")) {
        return new Response(JSON.stringify(makeTemplatesData()), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/bots/draft")) {
        return new Response(
          JSON.stringify({
            draft: {
              displayName: "Draft Bot",
              role: "Summarize PRs",
              instructionsMd: "Read only",
              suggestedTriggers: [
                { label: "예약 초안", scheduleMode: "weekly", cron: "0 9 * * 1-5" },
              ],
              suggestedTools: ["fs.read.inspect"],
              suggestedPermission: 0,
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(JSON.stringify({ routineId: "r1", state: "paused", paused: true }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    try {
      render(
        <BotPackGallery
          packs={[]}
          selectedBotId="bot-scoped-42"
          initialTemplatesData={makeTemplatesData()}
          onPreviewPack={() => {}}
          onOpenCreateBot={onOpenCreateBot}
        />,
      );
      fireEvent.click(screen.getByTestId("open-templates-gallery-btn"));
      const createBtn = await screen.findByTestId("templates-blank-bot-btn");
      expect(fetchSpy).toHaveBeenCalledWith(
        expect.stringContaining("botId=bot-scoped-42"),
        expect.anything(),
      );
      fireEvent.click(createBtn);
      expect(onOpenCreateBot).toHaveBeenCalledTimes(1);

      const onSubmitBot = vi.fn();
      render(
        <BotCreateModal
          open
          initialHosts={[
            {
              hostId: "local",
              kind: "local",
              label: "로컬 Mac",
              address: "127.0.0.1",
              state: "ready",
              selectable: true,
            },
            {
              hostId: "remote-ready",
              kind: "remote_agentflow",
              label: "원격 Ready 서버",
              address: "ready.local:4040",
              state: "ready",
              selectable: true,
            },
          ]}
          initialAgents={[]}
          initialImportCandidates={[]}
          onSubmit={onSubmitBot}
          onCancel={() => {}}
        />,
      );

      const hostSel = screen.getByTestId("bot-exec-host-select") as HTMLSelectElement;
      const readyOpt = Array.from(hostSel.options).find((o) => o.value === "remote-ready");
      expect(readyOpt?.disabled).toBe(false);

      fireEvent.change(screen.getByLabelText("한 문장 설명"), {
        target: { value: "PR 리뷰 요약해줘" },
      });
      fireEvent.click(screen.getByTestId("bot-nl-draft-btn"));
      const chip = await screen.findByTestId("bot-nl-permission-chip");
      fireEvent.click(chip);

      fireEvent.click(screen.getByRole("button", { name: "Create Bot" }));
      expect(onSubmitBot).toHaveBeenCalledTimes(1);
      expect(onSubmitBot.mock.calls[0]?.[0]?.autonomyLevel).toBe(0);

      render(
        <RoutineEditor
          botId="bot-ui-1"
          routines={[
            {
              routineId: "bot-ui-1:r1",
              name: "주간 리뷰",
              triggerKind: "cron",
              paused: true,
              scheduleMode: "weekly",
              daysOfWeek: ["mon"],
            },
          ]}
        />,
      );
      fireEvent.click(screen.getByTestId("routine-edit-btn-bot-ui-1:r1"));
      fireEvent.click(screen.getByTestId("routine-weekday-fri"));
      fireEvent.click(screen.getByRole("button", { name: "저장" }));
      expect(fetchSpy).toHaveBeenCalledWith(
        expect.stringContaining("/api/bots/bot-ui-1/routines/bot-ui-1%3Ar1"),
        expect.objectContaining({
          method: "PATCH",
          body: expect.stringContaining('"fri"'),
        }),
      );
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it("M16+M10+O8: bot-board-projection.hot uses copy-on-write immutability under StrictMode, approveAndCommitPackInstall fetches live policyEpoch, and BotsPage status bar hides Class B/Arbiter in diagnostics drawer", async () => {
    let state = createEmptyWorkBoardProjection(1_000_000);
    const initialBots = Object.freeze([
      Object.freeze({
        botId: "bot-m16",
        displayName: "M16 Bot",
        workingCount: 0,
        needsYouCount: 0,
        activeRing: false,
        estopped: false,
      }),
    ]);
    const initialRows = Object.freeze([]);
    state = applyWorkBoardStreamMessage(state, {
      kind: "snapshot",
      epoch: 1,
      seq: 1,
      asOf: 1_700_000_000_000,
      workingCount: 0,
      needsYouCount: 0,
      bots: initialBots.map((b) => ({ ...b })),
      rows: initialRows.slice(),
      nextCursor: null,
    });
    const rowsRef = state.rows;
    const botsRef = state.bots;
    Object.freeze(rowsRef);
    Object.freeze(botsRef);

    const deltaMsg = {
      kind: "delta" as const,
      epoch: 1,
      seq: 2,
      asOf: 1_700_000_010_000,
      upsertedRows: [
        {
          truth: "bot" as const,
          rowId: "bot:r-m16",
          bucket: "in_progress" as const,
          botId: "bot-m16",
          runId: "r-m16",
          botRunState: "RUNNING",
          deliverableSealed: false,
          title: "Running work",
          unread: false,
          updatedAt: 1_700_000_010_000,
          stopReason: null,
        },
      ],
      removedRowIds: [],
    };
    const next1 = applyWorkBoardStreamMessage(state, deltaMsg);
    const next2 = applyWorkBoardStreamMessage(state, deltaMsg);
    expect(next1.rows).not.toBe(rowsRef);
    expect(next1.bots).not.toBe(botsRef);
    expect(rowsRef).toHaveLength(0);
    expect(botsRef[0]?.workingCount).toBe(0);
    expect(next1).toEqual(next2);
    expect(next1.workingCount).toBe(1);
    expect(next1.bots[0]?.workingCount).toBe(1);
    state = next1;

    render(
      <StrictMode>
        <StrictBoardProbe />
      </StrictMode>,
    );
    fireEvent.click(screen.getByTestId("strict-apply-delta"));
    expect(screen.getByTestId("strict-working-count").textContent).toBe("1");
    expect(screen.getByTestId("strict-bot-working").textContent).toBe("1");

    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = String(input);
      if (url.includes("/api/bots/status")) {
        return new Response(
          JSON.stringify({
            estop: true,
            estopEpoch: 5,
            policyEpoch: 5,
            runDriverRunning: true,
            classBEnabled: true,
            arbiterOwner: "user:arbiter",
          }),
          {
            status: 200,
            headers: { "content-type": "application/json" },
          },
        );
      }
      if (url.includes("/api/bots/packs/install-approvals") && !url.includes("/approve")) {
        return new Response(JSON.stringify({ approval: { approvalId: "appr-live-5" } }), {
          status: 201,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/approve")) {
        return new Response(JSON.stringify({ approved: true }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/bots/packs/commit")) {
        return new Response(JSON.stringify({ status: "created", botId: "bot-live-5" }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/bots/board")) {
        return new Response(
          JSON.stringify({
            kind: "snapshot",
            epoch: 5,
            seq: 1,
            asOf: 1_700_000_000_000,
            workingCount: 0,
            needsYouCount: 0,
            bots: [],
            rows: [],
            nextCursor: null,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(
        JSON.stringify({ bots: [], cards: [], packs: [], rooms: [], library: [] }),
        {
          status: 200,
          headers: { "content-type": "application/json" },
        },
      );
    });

    try {
      const commitRes = await approveAndCommitPackInstall({
        intentId: "intent-5",
        previewSha256: "a".repeat(64),
        files: [{ relPath: "recipe.json", contentUtf8: "{}" }],
      });
      expect(commitRes).toEqual({ ok: true, botId: "bot-live-5" });
      const approvalCall = fetchSpy.mock.calls.find(
        ([u, init]) =>
          String(u).includes("/api/bots/packs/install-approvals") &&
          init?.method === "POST" &&
          !String(u).includes("/approve"),
      );
      expect(JSON.parse(String(approvalCall?.[1]?.body))).toMatchObject({ policyEpoch: 5 });

      render(<BotsPage initialBots={[makeBot({ status: "paused" })]} />, {
        wrapper: ClientWrapper,
      });
      const statusBar = await screen.findByTestId("bots-status-bar");
      expect(statusBar.textContent).toContain("전체 봇 멈춤 활성");
      const primaryTextWithoutDetails = Array.from(statusBar.childNodes)
        .filter((node) => !(node instanceof Element && node.tagName.toLowerCase() === "details"))
        .map((node) => node.textContent ?? "")
        .join(" ");
      expect(primaryTextWithoutDetails).not.toMatch(PROHIBITED_PRIMARY_UI_RE);
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it("MIN-1 & MAJ-4: BotTemplatesModal forwards selectedBotId to preview and BotsPage refreshes authoritative board snapshots on bot.status_changed without fabricating seq", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = String(input);
      if (url.includes("/api/bots/templates/tpl-1/preview")) {
        return new Response(
          JSON.stringify({
            templateId: "tpl-1",
            policyEpoch: 3,
            listing: makeTemplatesData().templates[0],
            defaultSkill: { skillId: "write-for-work", version: "1.0.0" },
            defaultSkills: [
              { skillId: "write-for-work", version: "1.0.0" },
              { skillId: "edit-manuscript", version: "1.0.0" },
            ],
            preview: {
              intentId: "intent-tpl-1",
              ownerId: "local",
              format: "native_recipe_v2",
              importerVersion: 1,
              bundleSha256: "a".repeat(64),
              previewSha256: "b".repeat(64),
              packSha256: "c".repeat(64),
              pack: {
                schema: "afdesk.scenario-pack",
                version: 1,
                packId: "tpl-1",
                packVersion: 1,
                title: "tpl-1",
                summary: "summary",
                category: "coding",
                domain: "custom",
                executionProfile: "standard",
                instructionsMd: "do work",
                setupNoteMd: "",
                sampleOutputMd: "",
                skills: [],
                routines: [],
                connectorSlots: [],
                requestedCapabilities: [],
                deliverables: [],
                pinnedLanEndpoints: [],
                autonomyLevel: 0,
                providerBinding: null,
                enabledCapabilities: [],
                execTier: 1,
              },
              hasBlockers: false,
              findings: [],
              lossReport: {
                droppedKeys: [],
                droppedMultiAgentTopology: false,
                droppedRooms: [],
                droppedChiefOfStaff: false,
                droppedRequiredApps: [],
                splitAgentPreviews: [],
              },
              expiresAt: Date.now() + 60_000,
              forced: {
                autonomyLevel: 0,
                providerBinding: null,
                enabledCapabilities: [],
                routinesPaused: true,
                scriptsInert: true,
              },
            },
            files: [],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/bots/status")) {
        return new Response(
          JSON.stringify({
            estop: false,
            estopEpoch: 1,
            runDriverRunning: true,
            classBEnabled: false,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/bots/board")) {
        return new Response(
          JSON.stringify({
            kind: "snapshot",
            epoch: 1,
            seq: 2,
            asOf: 1_700_000_020_000,
            workingCount: 0,
            needsYouCount: 0,
            bots: [],
            rows: [
              {
                truth: "bot",
                rowId: "bot:run-sealed-1",
                bucket: "closed",
                botId: "bot-ui-1",
                runId: "run-sealed-1",
                botRunState: "DONE",
                deliverableSealed: true,
                title: "Authoritative sealed deliverable",
                unread: false,
                updatedAt: 1_700_000_020_000,
                stopReason: null,
              },
            ],
            nextCursor: null,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(
        JSON.stringify({ bots: [], cards: [], packs: [], rooms: [], library: [] }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    });

    try {
      const onPreviewReady = vi.fn();
      render(
        <BotTemplatesModal
          open
          data={makeTemplatesData()}
          selectedBotId="bot-target-9"
          onClose={() => {}}
          onOpenBlankBot={() => {}}
          onPreviewReady={onPreviewReady}
        />,
      );
      fireEvent.click(screen.getByTestId("use-template-btn-tpl-1"));
      await waitFor(() => {
        expect(onPreviewReady).toHaveBeenCalledTimes(1);
      });
      expect(onPreviewReady.mock.calls[0]?.[0].preview.skillsCount).toBe(2);
      const previewCall = fetchSpy.mock.calls.find(([u]) =>
        String(u).includes("/api/bots/templates/tpl-1/preview"),
      );
      expect(JSON.parse(String(previewCall?.[1]?.body))).toMatchObject({
        packVersion: 1,
        botId: "bot-target-9",
      });

      render(<BotsPage initialBots={[makeBot()]} />, { wrapper: ClientWrapper });
      const boardFetchesBefore = fetchSpy.mock.calls.filter(([u]) =>
        String(u).includes("/api/bots/board"),
      ).length;
      for (let i = 0; i < 4; i += 1) {
        act(() => {
          dispatchBotEvent({
            type: "bot.status_changed",
            payload: {
              botId: "bot-ui-1",
              runId: "run-sealed-1",
              state: `DONE_${i}`,
            },
            ts: "2026-11-26T00:00:00.000Z",
          });
        });
      }

      await waitFor(() => {
        const boardFetchesAfter = fetchSpy.mock.calls.filter(([u]) =>
          String(u).includes("/api/bots/board"),
        ).length;
        expect(boardFetchesAfter).toBeGreaterThan(boardFetchesBefore);
      });

      const proj = applyWorkBoardStreamMessage(createEmptyWorkBoardProjection(1_700_000_020_000), {
        kind: "snapshot",
        epoch: 1,
        seq: 2,
        asOf: 1_700_000_020_000,
        workingCount: 0,
        needsYouCount: 0,
        bots: [],
        rows: [
          {
            truth: "bot",
            rowId: "bot:run-sealed-1",
            bucket: "closed",
            botId: "bot-ui-1",
            runId: "run-sealed-1",
            botRunState: "DONE",
            deliverableSealed: true,
            title: "Authoritative sealed deliverable",
            unread: false,
            updatedAt: 1_700_000_020_000,
            stopReason: null,
          },
        ],
        nextCursor: null,
      });
      useLocaleStore.setState({ language: "ko" });
      render(<WorkBoardPanel projection={proj} />);
      const sealedRow = screen.getByTestId("work-board-row-bot:run-sealed-1");
      expect(sealedRow.textContent).toContain("봇 작업 · 완료");
      expect(sealedRow.innerHTML).toContain("--done");
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it("bot-template-gallery-draft: BotsPage exposes template gallery from page and New Bot modal, and BotCreateModal applies server draft without prompt-copy fallback", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = String(input);
      if (url.includes("/api/bots/templates")) {
        return new Response(JSON.stringify(makeTemplatesData()), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/bots/draft")) {
        return new Response(
          JSON.stringify({
            draft: {
              displayName: "코드 리뷰 보조 봇",
              role: "PR 변경점을 읽기 전용으로 점검합니다",
              instructionsMd: "# 코드 리뷰 보조 봇\n\n안전하게 점검합니다.",
              suggestedTriggers: [
                { label: "예약 초안", scheduleMode: "weekly", cron: "0 9 * * 1-5" },
              ],
              suggestedTools: ["fs.read.inspect", "git_diff"],
              suggestedPermission: 0,
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/bots/status")) {
        return new Response(
          JSON.stringify({
            estop: false,
            estopEpoch: 1,
            runDriverRunning: true,
            classBEnabled: false,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/bots/board")) {
        return new Response(
          JSON.stringify({
            kind: "snapshot",
            epoch: 1,
            seq: 1,
            asOf: 1_700_000_000_000,
            workingCount: 0,
            needsYouCount: 0,
            bots: [],
            rows: [],
            nextCursor: null,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(
        JSON.stringify({ bots: [], cards: [], packs: [], rooms: [], library: [] }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    });

    try {
      render(<BotsPage initialBots={[makeBot()]} />, { wrapper: ClientWrapper });
      expect(await screen.findByTestId("bot-pack-gallery")).toBeTruthy();
      expect(screen.getByTestId("open-templates-gallery-btn")).toBeTruthy();

      fireEvent.click(screen.getByTestId("open-create-bot-btn"));
      const createDialog = await screen.findByTestId("bot-create-modal");
      fireEvent.change(within(createDialog).getByLabelText("한 문장 설명"), {
        target: { value: "PR 리뷰를 도와줘" },
      });
      fireEvent.click(within(createDialog).getByTestId("bot-nl-draft-btn"));

      await waitFor(() => {
        expect(
          (within(createDialog).getByLabelText("Bot display name") as HTMLInputElement).value,
        ).toBe("코드 리뷰 보조 봇");
      });
      expect(within(createDialog).getByTestId("bot-nl-hint").textContent).toContain("예약 초안");
      expect(within(createDialog).getByTestId("bot-nl-permission-chip").textContent).toContain(
        "매번 확인",
      );
      expect(within(createDialog).getByText("fs.read.inspect")).toBeTruthy();
      expect(within(createDialog).getByText("git_diff")).toBeTruthy();

      fireEvent.click(within(createDialog).getByTestId("create-bot-from-templates-btn"));
      expect(await screen.findByTestId("bot-templates-modal")).toBeTruthy();
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it("loads rolePacks on mount in BotPackGallery without opening templates modal", async () => {
    const payload = {
      categories: [{ id: "all", labelKo: "전체" }],
      templates: [],
      rolePacks: [
        {
          packId: "qa_engineer",
          packVersion: 1,
          title: "QA Engineer Bot",
          summary: "Verifies test reproduction read-only.",
          category: "coding",
          autonomyLevel: 0,
          skills: [{ skillId: "bug-reproduction", name: "Bug repro" }],
          routines: [{ routineId: "qa_hook" }],
        },
      ],
    };
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = String(input);
      if (url.includes("/api/bots/role-packs") || url.includes("/api/bots/templates")) {
        return Response.json(payload);
      }
      return Response.json({});
    });
    try {
      const templates = await fetchBotTemplates();
      expect(templates.rolePacks).toHaveLength(1);
      expect(templates.rolePacks?.[0]?.packId).toBe("qa_engineer");

      const rolePacks = await fetchBotRolePacks("coding");
      expect(rolePacks[0]?.skills).toHaveLength(1);

      render(<BotPackGallery packs={[]} onPreviewPack={vi.fn()} />, { wrapper: ClientWrapper });
      const section = await screen.findByTestId("bot-role-packs-section");
      expect(section.textContent).toContain("QA Engineer Bot");
      expect(within(section).getByTestId("bot-role-pack-qa_engineer")).toBeTruthy();
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it("shows alert and retries when role-packs fetch fails in BotPackGallery", async () => {
    const payload = {
      categories: [{ id: "all", labelKo: "전체" }],
      templates: [],
      rolePacks: [
        {
          packId: "qa_engineer",
          packVersion: 1,
          title: "QA Engineer Bot",
          summary: "Verifies test reproduction read-only.",
          category: "coding",
          autonomyLevel: 0,
          skills: [{ skillId: "bug-reproduction", name: "Bug repro" }],
          routines: [{ routineId: "qa_hook" }],
        },
      ],
    };
    let attempts = 0;
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      if (String(input).includes("/api/bots/role-packs")) {
        attempts += 1;
        if (attempts === 1) {
          return Response.json(
            { error: { code: "internal_error", message: "role packs unavailable" } },
            { status: 500 },
          );
        }
        return Response.json(payload);
      }
      return Response.json({});
    });
    try {
      render(<BotPackGallery packs={[]} onPreviewPack={vi.fn()} />, { wrapper: ClientWrapper });
      const alert = await screen.findByTestId("bot-role-packs-error");
      expect(alert.getAttribute("role")).toBe("alert");
      expect(alert.textContent).toContain("role packs unavailable");
      fireEvent.click(within(alert).getByTestId("bot-role-packs-retry-btn"));
      expect(await screen.findByTestId("bot-role-pack-qa_engineer")).toBeTruthy();
      expect(attempts).toBe(2);
    } finally {
      fetchSpy.mockRestore();
    }
  });
});
