import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { DiffScope, Session, Snapshot } from "@codeden/contracts";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotWorkspace } from "@/components/bots/bot-workspace";
import {
  type CardTriangulation,
  DecisionEvidenceItemView,
  isSafeReadonlyWebUrl,
  parseRoomOwnerCardDecision,
} from "@/components/ui/design-system";
import { GenUiSurface, normalizeServerGenUiBlock } from "@/components/ui/genui";
import { DiffPanel } from "@/components/workbench/diff-panel";
import type { SessionDiffResult } from "@/lib/api/client";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

vi.mock("@pierre/diffs/react", () => ({
  PatchDiff: (p: { patch: string; renderHeaderMetadata: () => ReactNode }) => (
    <div data-testid="patch">
      {p.renderHeaderMetadata()}
      <pre>{p.patch}</pre>
    </div>
  ),
}));

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const FORBIDDEN_RE = /확신|정답/;
const expectAll = (t: string | null | undefined, xs: readonly string[]) => {
  for (const s of xs) expect(t ?? "").toContain(s);
};
const renderRoomCard = (
  cardId: string,
  options: readonly Record<string, unknown>[],
  evidenceJson: string | null,
) =>
  renderWithClient(
    <BotWorkspace
      bots={[]}
      rooms={[
        {
          roomId: "room-dc",
          name: "결정 카드 룸",
          memberCount: 1,
          members: ["bot-1"],
          activeChainStatus: "idle",
          ownerCards: [
            {
              cardId,
              kind: "action_proposal",
              roomId: "room-dc",
              chainId: "c1",
              reason: "결정 필요",
              status: "pending",
              optionsJson: JSON.stringify(options),
              evidenceJson,
              createdAt: 1_700_000_000_000,
              seqOrder: 1,
            },
          ],
        },
      ]}
      needsYouCards={[]}
      studios={[]}
      afProjects={[]}
      selectedRoomId="room-dc"
      onDispatchTicket={vi.fn()}
    />,
    createMockClient(),
  );

const cl = (text: string, evidence: readonly Record<string, unknown>[]) => ({ text, evidence });
const DC1_CHOICE_PAYLOAD = {
  blockId: "blk-dc1",
  kind: "choice_list",
  title: "배포 전략 선택",
  content: {
    options: [
      {
        id: "opt-a",
        title: "단계적 배포",
        subtitle: "점진 롤아웃",
        impact: [
          cl("라우팅 설정 1개 파일 변경", [
            { kind: "file_line", path: "src/router.rs", line: 12, lineEnd: 24, note: "핵심" },
          ]),
        ],
        pros: [
          cl("기존 회귀 테스트 통과", [
            {
              kind: "command_output",
              command: "cargo test -p router",
              output: "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8",
            },
            { kind: "measured_value", metric: "p95_ms", value: "14ms" },
          ]),
        ],
        cons: [
          cl("문서 갱신 필요", [
            { kind: "link", url: "https://example.com/rollout", title: "롤아웃 가이드" },
            { kind: "future_kind", note: "확장 근거" },
          ]),
        ],
      },
      { id: "opt-b", title: "일괄 전환" },
    ],
    recommendation: {
      optionId: "opt-a",
      reason: "실측 지연이 낮고 영향 범위가 작습니다",
      evidence: [{ kind: "file_line", path: "src/router.rs", line: 12 }],
    },
    unverified: [
      { text: "트래픽 급증 영향", optionId: "opt-a", field: "impact", origin: "agent" },
      { text: "롤백 시간", optionId: "opt-b", field: "cons", code: "invalid_evidence" },
      { text: "추천 불일치", field: "recommendation", code: "option_mismatch" },
    ],
    unverifiedOverflow: 3,
  },
};

const mkTri = (
  outcome: CardTriangulation["outcome"],
  independence: CardTriangulation["independence"],
  votes: readonly [string, string, string, string[]][],
  verified: string[] = [],
  failed: string[] = [],
): CardTriangulation => ({
  mode: "auto",
  independence,
  outcome,
  votes: votes.map(([source, optionId, reason, evidenceRefs]) => ({
    source,
    optionId,
    reason,
    evidenceRefs,
  })),
  evidenceCheck: { verified, failed },
});

describe("Decision Card Web Rendering (dc1 + dc2 + ncp)", () => {
  it("renders all dc1 fields, 4 evidence kinds, recommendation, and [미확인] on GenUiSurface", () => {
    const block = normalizeServerGenUiBlock(DC1_CHOICE_PAYLOAD, "blk-dc1");
    const onSelect = vi.fn();
    const { container, unmount } = render(
      <GenUiSurface agentName="설계 봇" block={block} onSelectChoice={onSelect} />,
    );
    expectAll(container.textContent, [
      "에이전트 제시 근거 · 호스트는 형식만 확인",
      "영향 범위",
      "장점",
      "단점",
      "src/router.rs:12-24",
      "$ cargo test -p router",
      "l6\n…",
      "p95_ms = 14ms",
      "future_kind",
      "확장 근거",
    ]);
    expect(container.textContent).not.toContain("l7");
    const anchor = container.querySelector('a[href="https://example.com/rollout"]');
    expect(anchor).not.toBeNull();
    expect(anchor?.closest("button")).toBeNull();
    expectAll(container.querySelector('[data-slot="decision-recommendation"]')?.textContent, [
      "추천",
      "단계적 배포",
      "실측 지연이 낮고 영향 범위가 작습니다",
    ]);
    expectAll(container.querySelector('[data-slot="decision-unverified"]')?.textContent, [
      "[미확인]",
      "단계적 배포 · 영향 범위",
      "(근거 형식 오류)",
      "(추천 대상 옵션 없음)",
      "외 3건",
    ]);
    fireEvent.click(screen.getByRole("button", { name: /단계적 배포/ }));
    expect(onSelect).toHaveBeenCalledWith("opt-a", "blk-dc1");
    expect(container.textContent).not.toMatch(FORBIDDEN_RE);
    unmount();

    const formBlock = normalizeServerGenUiBlock({
      blockId: "blk-form",
      kind: "form",
      title: "배포 옵션 입력",
      fields: [{ id: "env", label: "환경" }],
      impact: [
        { text: "설정 갱신", evidence: [{ kind: "file_line", path: "deploy.toml", line: 4 }] },
      ],
      unverified: [{ text: "대기열 길이", field: "impact" }],
    });
    const fv = render(<GenUiSurface agentName="설계 봇" block={formBlock} />);
    expectAll(fv.container.textContent, ["deploy.toml:4", "[미확인]"]);
    expect(fv.container.textContent).not.toMatch(FORBIDDEN_RE);
  });

  it("distinguishes room card empty evidenceJson '{}' ('근거 미제시') from legacy NULL", () => {
    const opts = [{ optionId: "opt-1", actionKind: "save_research_artifact", label: "문서 저장" }];
    const legacy = renderRoomCard("card-legacy", opts, null);
    expect(legacy.queryByTestId("room-owner-card-missing-evidence-card-legacy")).toBeNull();
    expect(legacy.queryByTestId("room-owner-card-evidence-card-legacy")).toBeNull();
    expect(legacy.container.textContent).not.toContain("근거 미제시");
    legacy.unmount();

    const empty = renderRoomCard("card-empty", opts, "{}");
    expect(empty.getByTestId("room-owner-card-missing-evidence-card-empty").textContent).toBe(
      "근거 미제시",
    );
    expect(empty.container.textContent).not.toMatch(FORBIDDEN_RE);
  });

  it("renders dc2 triangulation agree/split/abstain, independence labels, and zero forbidden wording", () => {
    const opts = [
      { optionId: "opt-1", actionKind: "start_coding_new_branch", label: "새 브랜치 구현" },
      { optionId: "opt-2", actionKind: "save_research_artifact", label: "조사만 저장" },
    ];
    const rec = {
      optionId: "opt-1",
      reason: "변경 지점이 한 곳에 모임",
      evidence: [{ kind: "file_line", path: "src/a.rs", line: 1 }],
    };
    const cases: readonly [string, CardTriangulation, string, string, boolean][] = [
      [
        "agree_cross",
        mkTri(
          "agree",
          "cross_provider",
          [
            ["proposer", "opt-1", "일치", ["file:a.rs:1"]],
            ["provider:other", "opt-1", "동일", ["file:a.rs:1"]],
          ],
          ["file:a.rs:1"],
          ["file:missing.rs:9 (not_found)"],
        ),
        "합의",
        "서로 다른 프로바이더 확인",
        false,
      ],
      [
        "split_same",
        mkTri("split", "same_provider", [
          ["proposer", "opt-1", "빠름", ["file:shared.rs:1", "file:only-a.rs:10"]],
          ["paraphrase", "opt-2", "분리", ["file:shared.rs:1", "file:only-b.rs:20"]],
        ]),
        "갈림",
        "같은 프로바이더 확인",
        true,
      ],
      [
        "abstain_same",
        mkTri("abstain", "same_provider", [["proposer", "opt-1", "초안", []]]),
        "교차 확인 실패",
        "같은 프로바이더 확인",
        true,
      ],
    ];
    for (const [name, triangulation, expOutcome, expInd, forbidAgree] of cases) {
      const { container, unmount } = renderRoomCard(
        `card-${name}`,
        opts,
        JSON.stringify({ recommendation: rec, triangulation }),
      );
      const tri = container.querySelector('[data-slot="decision-triangulation"]');
      expect(tri).not.toBeNull();
      const outEl = tri?.querySelector('[data-slot="decision-triangulation-outcome"]');
      expect(outEl?.textContent).toContain(expOutcome);
      expect(outEl?.getAttribute("data-tone")).not.toBe("done");
      expect(
        tri?.querySelector('[data-slot="decision-triangulation-independence"]')?.textContent,
      ).toBe(expInd);
      if (forbidAgree) expect(tri?.textContent).not.toContain("합의");
      if (triangulation.outcome === "split") {
        const q = (d: string) =>
          Array.from(tri?.querySelectorAll(`[data-split-diff="${d}"]`) ?? []).map(
            (e) => e.textContent,
          );
        expect(q("true")).toEqual(["file:only-a.rs:10", "file:only-b.rs:20"]);
        expect(q("false")).toEqual(["file:shared.rs:1", "file:shared.rs:1"]);
      }
      if (triangulation.evidenceCheck.verified.length > 0) {
        expectAll(tri?.textContent, ["파일 위치 일치 1건", "파일 위치 불일치 1건"]);
      }
      expect(container.textContent).not.toMatch(FORBIDDEN_RE);
      unmount();
    }
  });

  it("degrades unknown/malformed fields cleanly and never renders unsafe links as clickable", () => {
    const p = resolve(
      import.meta.dirname,
      "../../../../design/SPEC/fixtures/decision-evidence-vectors.json",
    );
    const vectors = JSON.parse(readFileSync(p, "utf8")) as {
      urlCases: Array<{ url: string; valid: boolean }>;
    };
    for (const tc of vectors.urlCases)
      expect(isSafeReadonlyWebUrl(tc.url) !== null, tc.url).toBe(tc.valid);
    for (const url of [
      "javascript:alert(1)",
      "data:text/html,<h1>x</h1>",
      "file:///etc/passwd",
      "http://localhost/admin",
    ]) {
      const { container, unmount } = render(
        <DecisionEvidenceItemView item={{ kind: "link", url, title: "위험" }} />,
      );
      expect(container.querySelector("a")).toBeNull();
      expect(container.textContent).toContain(url);
      unmount();
    }
    const badRoom = parseRoomOwnerCardDecision({
      optionsJson: "{corrupt",
      evidenceJson: JSON.stringify({ triangulation: { mode: "auto", outcome: "consensus_v99" } }),
    });
    expect(badRoom.evidenceState).toBe("legacy");
    expect(badRoom.evidence.triangulation).toBeUndefined();

    const unknownBlock = normalizeServerGenUiBlock({
      blockId: "blk-unknown-tri",
      kind: "choice_list",
      title: "일반 선택",
      options: [{ id: "a", title: "옵션 A", pros: "not-an-array" }],
      triangulation: { mode: "auto", outcome: "invented_outcome" },
    });
    const { container } = render(<GenUiSurface agentName="봇" block={unknownBlock} />);
    expect(container.textContent).toContain("옵션 A");
    expect(container.querySelector('[data-slot="decision-triangulation"]')).toBeNull();
    expect(container.textContent).not.toContain("합의");
    expect(container.textContent).not.toMatch(FORBIDDEN_RE);
  });

  it("renders read-only ncp commentPolicy in DiffPanel and preserves it in httpClient.getDiff", async () => {
    const session = {
      id: "s-ncp",
      role: "agent",
      status: "idle",
      provider: "claude",
      projectId: "p1",
      createdAt: "2026-12-06T00:00:00.000Z",
    } as Session;
    const v = (file: string, line: number, kind: string) => ({
      file,
      line,
      kind,
      rule: "ADR-0001-NO-COMMENTS",
      message: kind,
    });
    const baseDiff: SessionDiffResult = {
      scope: { kind: "session" },
      files: [
        {
          path: "src/auth.rs",
          change: "modify",
          additions: 2,
          deletions: 0,
          patch: "@@ -1 +1 @@\n+let x = 1;\n",
        },
      ],
      turns: [],
    };
    const withViolations: SessionDiffResult = {
      ...baseDiff,
      commentPolicy: {
        checked: true,
        violations: [
          v("src/auth.rs", 42, "explanatory_comment"),
          v("src/auth.rs", 55, "lint_suppression"),
          v("src/other.ts", 8, "future_comment_kind"),
        ],
        totalCount: 5,
        truncated: true,
        partialContext: true,
      },
    };
    const renderDiff = (res: SessionDiffResult) =>
      renderWithClient(
        <DiffPanel sessionId="s-ncp" />,
        {
          ...createMockClient(),
          getSnapshot: async () => ({ sessions: [session], projects: [] }) as unknown as Snapshot,
          gitStatus: async () => ({
            branch: "main",
            baseBranch: "main",
            ahead: 0,
            behind: 0,
            files: [],
          }),
          getDiff: async (_id: string, _scope: DiffScope) => res,
        },
        { withRouter: true },
      );

    const view = renderDiff(withViolations);
    const card = await screen.findByTestId("comment-policy-card");
    expectAll(card.textContent, [
      "주석 규칙 확인 5건",
      "표시 전용 · 완료를 막지 않으며 자동 수정하지 않습니다",
      "src/auth.rs:42",
      "설명 주석",
      "src/auth.rs:55",
      "린트 억제 주석",
      "src/other.ts:8",
      "기타 주석 위반",
      "상위 3건만 표시했습니다 (전체 5건)",
      "일부 파일은 변경 구간만 확인해",
    ]);
    expect(within(card).queryAllByRole("button")).toHaveLength(0);
    expect(card.textContent).not.toMatch(FORBIDDEN_RE);
    view.unmount();

    const passView = renderDiff({
      ...baseDiff,
      commentPolicy: {
        checked: true,
        violations: [],
        totalCount: 0,
        truncated: false,
        partialContext: false,
      },
    });
    expect((await screen.findByTestId("comment-policy-card")).textContent).toContain(
      "주석 규칙 통과",
    );
    passView.unmount();

    renderDiff(baseDiff);
    await screen.findByTestId("patch");
    expect(screen.queryByTestId("comment-policy-card")).toBeNull();

    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      new Response(JSON.stringify(withViolations)),
    );
    const wire = await createHttpClient("http://127.0.0.1:4317").getDiff("s-ncp", {
      kind: "session",
    });
    expect(wire.commentPolicy?.totalCount).toBe(5);
    expect(wire.commentPolicy?.violations).toHaveLength(3);
  });
});
