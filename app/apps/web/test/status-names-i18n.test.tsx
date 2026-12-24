import {
  AutomationRunStatus,
  CheckStatus,
  type ItemOf,
  ItemStatus,
  NoticeType,
  SessionStatus,
  type WorkSummary,
} from "@codeden/contracts";
import { act, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { RUN_STATUS, SKIP_REASON } from "@/components/automations/meta";
import { ChecksBadge } from "@/components/github/github-bits";
import { NowNext } from "@/components/project/now-next";
import { SubagentCard } from "@/components/thread/cards/subagent-card";
import { TimelineRowView } from "@/components/thread/timeline-row";
import { AfRunBreakdownCard } from "@/components/usage/af-run-breakdown";
import { mockBreakdown } from "@/components/usage/mock-data";
import { CHECK_STATES, summaryLabel } from "@/lib/github-checks";
import { MESSAGES } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const ENGLISH = /[A-Za-z]{3,}/;

const NAMES: Record<string, string[]> = {
  session: SessionStatus.options.map((s) => `details.status.${s}`),
  subagent: ItemStatus.options.map((s) => `status.subagent.${s}`),
  check: CheckStatus.options.map((s) => `status.check.${s}`),
  automationRun: AutomationRunStatus.options.map((s) => `status.run.${s}`),
  notice: NoticeType.options.map((s) => `status.notice.${s}`),
  githubCheck: Object.values(CHECK_STATES).map((s) => s.label),
  runLabel: Object.values(RUN_STATUS).map((s) => s.label),
  skipReason: Object.values(SKIP_REASON),
};

describe("status names on a Korean screen", () => {
  beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));
  afterEach(() => act(() => useLocaleStore.getState().setLanguage("en")));

  it.each(Object.entries(NAMES))("has a Korean name for every %s status", (_, keys) => {
    const korean: Record<string, string | undefined> = MESSAGES.ko;
    for (const key of keys) {
      expect(korean[key], key).toMatch(/[가-힣]/);
      expect(korean[key], key).not.toMatch(ENGLISH);
    }
  });

  it.each(ItemStatus.options)("shows a %s subagent in Korean", (status) => {
    const item: ItemOf<"subagent"> = {
      id: "sa",
      kind: "subagent",
      status,
      childThreadId: "s1:thread-sa",
      description: "글 찾기",
    };
    renderWithClient(<SubagentCard item={item} sessionId="s1" />);
    expect(screen.getByText(MESSAGES.ko[`status.subagent.${status}`])).toBeTruthy();
  });

  it.each([
    ["interrupted", "중단됨"],
    ["completed", "완료"],
    ["failed", "답변하지 못했어요"],
  ] as const)("ends a %s answer in Korean", async (status, text) => {
    renderWithClient(
      <TimelineRowView
        sessionId="s1"
        row={{
          type: "turn-end",
          key: "end",
          durationMs: null,
          filesChanged: 0,
          latest: true,
          turn: {
            id: "t1",
            threadId: "s1:root",
            kind: "work",
            status,
            startedAt: "2026-12-23T00:00:00.000Z",
            completedAt: null,
            error: null,
            forkPoint: null,
          },
        }}
      />,
      undefined,
      { withRouter: true },
    );
    expect(await screen.findByText(text)).toBeTruthy();
  });

  it.each([...SessionStatus.options, "brand_new_state"])(
    "shows %s work in Korean, even a state it does not know",
    async (status) => {
      const work: WorkSummary = {
        id: "w1",
        workKey: "task:1",
        purpose: "포스터 만들기",
        startedBy: { kind: "user" },
        kind: "session",
        scope: { projectId: "p1" },
        projectId: "p1",
        sessionId: null,
        status,
        progress: null,
        startedAt: new Date(Date.now() - 5 * 60_000).toISOString(),
      };
      renderWithClient(<NowNext work={[work]} projectId="p1" />, undefined, { withRouter: true });
      const card = await screen.findByTestId("now-card");
      expect(within(card).getByText("task:1")).toBeTruthy();
      expect(card.textContent?.replace("task:1", "")).not.toMatch(ENGLISH);
      expect(card.textContent).not.toContain("`");
    },
  );

  it("sums up a pull request's checks in Korean", () => {
    const check = (name: string, status: string, conclusion: string | null) => ({
      name,
      status,
      conclusion,
      url: null,
    });
    const mixed = {
      state: "failure" as const,
      total: 4,
      passed: 1,
      failed: 1,
      pending: 2,
      checks: [
        check("a", "completed", "success"),
        check("b", "completed", "failure"),
        check("c", "in_progress", null),
        check("d", "queued", null),
      ],
    };
    const { container } = renderWithClient(<ChecksBadge checks={mixed} withCount={false} />);
    const text = "검사 4개 중 1개 통과, 1개 실패, 1개 실행 중, 1개 대기 중";
    expect(container.querySelector("[data-checks]")?.getAttribute("title")).toBe(text);
    expect(screen.getByRole("img", { name: text })).toBeTruthy();
    expect(summaryLabel({ ...mixed, state: "none", total: 0, checks: [] })).toBe("검사 없음");
  });

  it.each([
    ["live", "실행 중"],
    ["paused", "일시 정지"],
    ["held", "보류"],
    ["aborted", "중단됨"],
    ["brand_new_state", "완료 전"],
    [null, "완료 전"],
  ])("names a %s run without calling stopped work running", (runState, text) => {
    const breakdown = mockBreakdown({ groupBy: "af_run", from: "2026-12-01", to: "2026-12-07" });
    const afRuns = breakdown.afRuns
      ?.filter((r) => !r.completed)
      .slice(0, 1)
      .map((r) => ({ ...r, runState }));
    renderWithClient(
      <AfRunBreakdownCard
        breakdown={{ ...breakdown, afRuns }}
        groupBy="af_run"
        onGroupBy={() => {}}
      />,
    );
    expect(within(screen.getByTestId("af-run-usage-row")).getByText(text)).toBeTruthy();
  });
});
