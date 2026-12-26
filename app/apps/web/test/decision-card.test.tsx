import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { type DiffScope, type Session, type Snapshot, UiServerMessage } from "@codeden/contracts";
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { memo, type ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotWorkspace, type RoomOwnerCard } from "@/components/bots/bot-workspace";
import {
  type CommitRoomCardPayload,
  type CommitRoomCardResult,
  commitRoomCard,
  fetchBotRoomDetail,
  normalizeRoomSummary,
} from "@/components/bots/bots-api";
import { voteRefLabel, voteRefLabels } from "@/components/ui/decision-card";
import {
  type CardTriangulation,
  CommentPolicyCard,
  DecisionCardHeader,
  DecisionEvidenceItemView,
  DecisionOptionClaimsSection,
  DecisionTriangulationSummary,
  DecisionUnverifiedSection,
  isSafeReadonlyWebUrl,
  parseRoomOwnerCardDecision,
  validateFileLinePath,
} from "@/components/ui/design-system";
import {
  type GenUiFormBlock,
  GenUiSurface,
  normalizeServerGenUiBlock,
} from "@/components/ui/genui";
import { DiffPanel } from "@/components/workbench/diff-panel";
import { ClientProvider } from "@/lib/api";
import type { SessionDiffResult } from "@/lib/api/client";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import {
  applyRoomCardRealtimeEvent,
  CommentPolicyReportSchema,
  DecisionEvidenceEnvelopeSchema,
  decisionKeys,
  parseCommentPolicyBoundary,
  parseRoomOwnerCardsBoundary,
  RoomCardRealtimeEventSchema,
  type RoomCardsCacheEntry,
  RoomOwnerCardWireSchema,
  seedRoomCardsCache,
} from "@/lib/decision-queries";
import { startRealtime } from "@/lib/realtime";
import { snapshotKey } from "@/lib/snapshot-inbox";
import { liveClient } from "./support/realtime";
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
  status: "pending" | "committed" = "pending",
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
              status,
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
      "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인",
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
      files: [],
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
    const emptyTitle = await screen.findByText(/^(No changes yet|아직 변경 사항이 없어요)$/);
    expect(emptyTitle.parentElement?.className).not.toContain("h-full");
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

  it("enforces R2 hardening: exact IPv4/IPv6/authority URLs, all 16 pathCases, bidi/ctrl prop sanitization, and Stored-mode guards", () => {
    for (const url of [
      "https://localhost.example.com/",
      "https://10.example.com/",
      "http://[::ffff:160.0.0.1]/",
      "http://[2606:4700:4700::1111]/docs",
      "https://example.com/path@user",
    ]) {
      expect(isSafeReadonlyWebUrl(url), `should allow ${url}`).not.toBeNull();
    }
    for (const url of [
      "https://:@example.com/",
      "https://@example.com/",
      "http://intranet/x",
      "http://192.0.2.1/",
      "http://198.18.0.1/",
      "http://198.51.100.1/",
      "http://203.0.113.1/",
      "http://224.0.0.1/",
      "http://240.0.0.1/",
      "http://[::]/",
      "http://[::1.2.3.4]/",
      "http://[64:ff9b::1.2.3.4]/",
      "http://[64:ff9b:1::1]/",
      "http://[2002:0102:0304::1]/",
      "http://[2001::1]/",
      "http://[fec0::1]/",
      "http://[2001:db8::1]/",
      "http://[2606:4700:4700::1111%25lo0]/x",
    ]) {
      expect(isSafeReadonlyWebUrl(url), `should block ${url}`).toBeNull();
    }

    const p = resolve(
      import.meta.dirname,
      "../../../../design/SPEC/fixtures/decision-evidence-vectors.json",
    );
    const vectors = JSON.parse(readFileSync(p, "utf8")) as {
      pathCases: Array<{ path: string; valid: boolean }>;
    };
    expect(vectors.pathCases.length).toBeGreaterThanOrEqual(16);
    for (const tc of vectors.pathCases) {
      expect(validateFileLinePath(tc.path) !== null, `pathCase: ${tc.path}`).toBe(tc.valid);
    }

    const dirty = render(
      <div>
        <DecisionEvidenceItemView
          item={{ kind: "file_line", path: "src/\u202ea.rs\u001b", line: 3, note: "주석\u202e" }}
        />
        <DecisionOptionClaimsSection
          claims={{
            impact: [{ text: "영향\u202e텍스트\u001b", evidence: [] }],
            pros: [],
            cons: [],
          }}
        />
        <DecisionCardHeader
          evidence={{
            recommendation: {
              optionId: "opt\u202e-1",
              reason: "사유\u202e\u001b",
              evidence: [{ kind: "file_line", path: "src/a.rs", line: 1 }],
            },
            unverified: [],
            unverifiedOverflow: 0,
          }}
          optionLabelsById={new Map([["opt-1", "라벨\u202e"]])}
          showProvenance
        />
        <DecisionTriangulationSummary
          triangulation={{
            mode: "auto",
            outcome: "split",
            votes: [
              {
                source: "proposer\u202e",
                optionId: "opt-1",
                reason: "근거\u001b",
                evidenceRefs: ["file:\u202ea.rs:1"],
              },
            ],
            evidenceCheck: { verified: ["file:\u202ea.rs:1"], failed: [] },
          }}
          optionLabelsById={new Map([["opt-1", "옵션\u202e"]])}
        />
        <CommentPolicyCard
          report={{
            checked: true,
            violations: [
              {
                file: "src/\u202ex.ts",
                line: 2,
                kind: "explanatory_comment\u001b",
                rule: "R",
                message: "m",
              },
            ],
            totalCount: 1,
            truncated: false,
            partialContext: false,
          }}
        />
      </div>,
    );
    expect(dirty.container.textContent).not.toContain("\u202e");
    expect(dirty.container.textContent).not.toContain("\u001b");
    dirty.unmount();

    const formWithRec = normalizeServerGenUiBlock({
      blockId: "blk-form-rec",
      kind: "form",
      title: "입력 폼",
      content: {
        fields: [{ id: "env", label: "환경" }],
        impact: [
          { text: "근거 없는 주장", evidence: [] },
          { text: "라인 0 주장", evidence: [{ kind: "file_line", path: "src/a.rs", line: 0 }] },
          {
            text: "라인 초과 주장",
            evidence: [{ kind: "file_line", path: "src/a.rs", line: 10, lineEnd: 5 }],
          },
          {
            text: "AgentFlow 검증 요약 사칭",
            evidence: [{ kind: "file_line", path: "src/a.rs", line: 1 }],
          },
          {
            text: "Nara 검증 요약 사칭",
            evidence: [{ kind: "file_line", path: "src/a.rs", line: 1 }],
          },
        ],
        recommendation: {
          optionId: "opt-a",
          reason: "폼 추천 불가 사유",
          evidence: [{ kind: "file_line", path: "src/a.rs", line: 1 }],
        },
        unverified: Array.from({ length: 24 }, (_, i) => ({ text: `원본 미확인 ${i}` })),
      },
    });
    const fv = render(<GenUiSurface agentName="봇" block={formWithRec} />);
    expect(fv.container.querySelector('[data-slot="decision-recommendation"]')).toBeNull();
    const unv = fv.container.querySelector('[data-slot="decision-unverified"]');
    expect(unv?.querySelectorAll("li")).toHaveLength(24);
    expect(unv?.textContent).toContain("외 4건");
    expect(fv.container.textContent).not.toContain("AgentFlow 검증 요약");
    expect(fv.container.textContent).not.toContain("Nara 검증 요약");
    fv.unmount();

    const directFormRec = render(
      <GenUiSurface
        agentName="봇"
        block={{
          kind: "form",
          id: "blk-direct-form",
          fields: [{ id: "k", label: "키" }],
          recommendation: {
            optionId: "opt-x",
            reason: "직접 폼 추천 금지",
            evidence: [{ kind: "file_line", path: "src/a.rs", line: 1 }],
          },
        }}
      />,
    );
    expect(
      directFormRec.container.querySelector('[data-slot="decision-recommendation"]'),
    ).toBeNull();
    expect(directFormRec.container.textContent).toContain("직접 폼 추천 금지");
    expect(directFormRec.container.textContent).toContain("(추천 대상 옵션 없음)");
    directFormRec.unmount();
  });

  it("enforces container precedence, blocks outer-root smuggling, strict triangulation, RoomActionKind filtering, uniqKeys, null items, and room button/settled parity", () => {
    const smuggledChoice = normalizeServerGenUiBlock({
      blockId: "blk-smuggle",
      kind: "choice_list",
      title: "중첩 컨테이너 우선",
      options: [{ id: "outer", title: "외부 옵션" }],
      content: {
        options: [],
        payload: {
          options: [null, 42, { id: "dup", title: "첫 번째" }, { id: "dup", title: "두 번째" }],
          recommendation: {
            optionId: "dup",
            reason: "내부 추천",
            evidence: [{ kind: "file_line", path: "src/ok.rs", line: 3 }],
          },
        },
      },
      triangulation: {
        mode: "auto",
        independence: "cross_provider",
        outcome: "agree",
        votes: [],
        evidenceCheck: { verified: [], failed: [] },
      },
    });
    const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const sv = render(<GenUiSurface agentName="봇" block={smuggledChoice} />);
    expectAll(sv.container.textContent, ["첫 번째", "두 번째", "내부 추천", "src/ok.rs:3"]);
    expect(sv.container.textContent).not.toContain("외부 옵션");
    expect(sv.container.querySelector('[data-slot="decision-triangulation"]')).toBeNull();
    expect(errSpy.mock.calls.some((args) => String(args[0]).includes("same key"))).toBe(false);
    sv.unmount();

    const nonCanonical = parseRoomOwnerCardDecision({
      optionsJson: JSON.stringify([
        { optionId: "opt-bogus", actionKind: "not_a_real_action", label: "무효" },
        {
          optionId: "opt-ok",
          actionKind: "save_research_artifact",
          label: "문서 저장",
          pros: [
            { text: "유효 장점", evidence: [{ kind: "file_line", path: "src/ok.rs", line: 2 }] },
          ],
        },
      ]),
      evidenceJson: JSON.stringify({
        recommendation: {
          optionId: "opt-bogus",
          reason: "무효 옵션 추천",
          evidence: [{ kind: "file_line", path: "src/ok.rs", line: 2 }],
        },
        triangulation: { mode: "AUTO", outcome: "AGREE", independence: "SAME_PROVIDER", votes: [] },
      }),
    });
    expect(nonCanonical.options.map((o) => o.optionId)).toEqual(["opt-ok"]);
    expect(nonCanonical.evidence.recommendation).toBeUndefined();
    expect(nonCanonical.evidence.triangulation).toBeUndefined();
    expect(nonCanonical.evidence.unverified[0]?.code).toBe("option_mismatch");

    const rejectedRecOnly = renderRoomCard(
      "card-rej-rec",
      [{ optionId: "opt-1", actionKind: "save_research_artifact", label: "문서 저장" }],
      JSON.stringify({
        recommendation: {
          optionId: "opt-missing",
          reason: "존재하지 않는 옵션 추천",
          evidence: [{ kind: "file_line", path: "src/a.rs", line: 1 }],
        },
      }),
    );
    expect(
      rejectedRecOnly.queryByTestId("room-owner-card-missing-evidence-card-rej-rec"),
    ).toBeNull();
    expectAll(rejectedRecOnly.getByTestId("room-owner-card-evidence-card-rej-rec").textContent, [
      "[미확인]",
      "존재하지 않는 옵션 추천",
      "(추천 대상 옵션 없음)",
    ]);
    rejectedRecOnly.unmount();

    const pendingRecBtn = renderRoomCard(
      "card-rec-btn",
      [{ optionId: "opt-1", actionKind: "save_research_artifact", label: "문서 저장" }],
      JSON.stringify({
        recommendation: {
          optionId: "opt-1",
          reason: "가장 안전함",
          evidence: [{ kind: "file_line", path: "src/a.rs", line: 5 }],
        },
      }),
    );
    expect(
      pendingRecBtn.getByTestId("room-owner-card-commit-card-rec-btn-opt-1").textContent,
    ).toContain("추천");
    pendingRecBtn.unmount();

    const settledCard = renderRoomCard(
      "card-settled",
      [
        {
          optionId: "opt-1",
          actionKind: "save_research_artifact",
          label: "문서 저장",
          impact: [
            {
              text: "문서 파일 1개 생성",
              evidence: [{ kind: "file_line", path: "docs/out.md", line: 1 }],
            },
          ],
        },
      ],
      JSON.stringify({
        recommendation: {
          optionId: "opt-1",
          reason: "확정 완료 카드 근거 유지",
          evidence: [{ kind: "file_line", path: "docs/out.md", line: 1 }],
        },
      }),
      "committed",
    );
    expectAll(settledCard.getByTestId("room-owner-card-evidence-card-settled").textContent, [
      "확정 완료 카드 근거 유지",
      "docs/out.md:1",
    ]);
    expect(settledCard.queryByTestId("room-owner-card-actions-card-settled")).toBeNull();
  });

  it("blocks vote source bidi/whitespace spoofing across parser and rendered triangulation UI", () => {
    const baseOpts = JSON.stringify([
      { optionId: "opt-1", actionKind: "save_research_artifact", label: "저장" },
      { optionId: "opt-2", actionKind: "dismiss", label: "닫기" },
    ]);
    const spoofed = parseRoomOwnerCardDecision({
      optionsJson: baseOpts,
      evidenceJson: JSON.stringify({
        triangulation: {
          mode: "manual",
          independence: "same_provider",
          outcome: "split",
          votes: [
            {
              source: "proposer\u202e",
              optionId: "opt-1",
              reason: "사유 1",
              evidenceRefs: ["src/a.rs:1"],
            },
            {
              source: " provider:bot",
              optionId: "opt-2",
              reason: "사유 2",
              evidenceRefs: ["src/b.rs:2"],
            },
            {
              source: " paraphrase ",
              optionId: "opt-1",
              reason: "사유 3",
              evidenceRefs: [],
            },
            {
              source: "provider:bot\u202e",
              optionId: "opt-2",
              reason: "사유 4",
              evidenceRefs: [],
            },
            {
              source: "provider:   ",
              optionId: "opt-1",
              reason: "사유 5",
              evidenceRefs: [],
            },
            {
              source: "custom\u202e-checker",
              optionId: "opt-2",
              reason: "사유 6",
              evidenceRefs: [],
            },
          ],
          evidenceCheck: { verified: [], failed: [] },
        },
      }),
    });
    const tri = spoofed.evidence.triangulation;
    expect(tri).toBeDefined();
    expect(tri?.votes.some((v) => v.source === "proposer")).toBe(false);
    expect(tri?.votes.some((v) => v.source === "paraphrase")).toBe(false);
    expect(tri?.votes.some((v) => v.source.startsWith("provider:"))).toBe(false);
    expect(tri?.votes.map((v) => v.source)).toEqual(["", "", "", "", "", "custom-checker"]);

    const directSpoofView = render(
      <DecisionTriangulationSummary
        triangulation={{
          mode: "manual",
          independence: "same_provider",
          outcome: "split",
          votes: [
            {
              source: "proposer\u202e",
              optionId: "opt-1",
              reason: "직접 전달 위장 1",
              evidenceRefs: [],
            },
            {
              source: " provider:bot",
              optionId: "opt-2",
              reason: "직접 전달 위장 2",
              evidenceRefs: [],
            },
            {
              source: "paraphrase\u202e",
              optionId: "opt-1",
              reason: "직접 전달 위장 3",
              evidenceRefs: [],
            },
          ],
          evidenceCheck: { verified: [], failed: [] },
        }}
        optionLabelsById={new Map([["opt-1", "저장"]])}
      />,
    );
    expect(directSpoofView.container.textContent).not.toContain("제안자");
    expect(directSpoofView.container.textContent).not.toContain("2차 확인");
    expect(directSpoofView.container.textContent).not.toContain("재표현 확인");
    expect(directSpoofView.container.textContent).not.toContain("\u202e");
    const spoofVoteSourceChips = Array.from(
      directSpoofView.container.querySelectorAll("ul > li > div:first-child > :first-child"),
    ).map((el) => el.textContent);
    expect(spoofVoteSourceChips).toEqual(["확인", "확인", "확인"]);
    directSpoofView.unmount();

    const canonical = parseRoomOwnerCardDecision({
      optionsJson: baseOpts,
      evidenceJson: JSON.stringify({
        triangulation: {
          mode: "manual",
          independence: "cross_provider",
          outcome: "split",
          votes: [
            { source: "proposer", optionId: "opt-1", reason: "원본", evidenceRefs: [] },
            { source: "paraphrase", optionId: "opt-2", reason: "재표현", evidenceRefs: [] },
            { source: "provider:codex", optionId: "opt-2", reason: "외부", evidenceRefs: [] },
          ],
          evidenceCheck: { verified: [], failed: [] },
        },
      }),
    });
    expect(canonical.evidence.triangulation?.votes.map((v) => v.source)).toEqual([
      "proposer",
      "paraphrase",
      "provider:codex",
    ]);
    const canonicalView = render(
      <DecisionTriangulationSummary
        triangulation={canonical.evidence.triangulation as CardTriangulation}
        optionLabelsById={new Map([["opt-1", "저장"]])}
      />,
    );
    const canonicalVoteSourceChips = Array.from(
      canonicalView.container.querySelectorAll("ul > li > div:first-child > :first-child"),
    ).map((el) => el.textContent);
    expect(canonicalVoteSourceChips).toEqual(["제안자", "재표현 확인", "2차 확인 (codex)"]);
    canonicalView.unmount();
  });

  it("prevents outer smuggled options from hijacking GenUI form decision containers", () => {
    const outerSmuggledForm = normalizeServerGenUiBlock({
      blockId: "blk-form-outer-opt",
      kind: "form",
      title: "폼 컨테이너 격리",
      options: [{ id: "smuggled", title: "외부 밀수 선택지" }],
      triangulation: {
        mode: "auto",
        independence: "cross_provider",
        outcome: "agree",
        votes: [],
      },
      recommendation: {
        optionId: "smuggled",
        reason: "외부 밀수 추천",
        evidence: [{ kind: "file_line", path: "src/outer.rs", line: 1 }],
      },
      payload: {
        fields: [{ id: "f1", label: "항목" }],
        impact: [
          {
            text: "폼 실제 영향",
            evidence: [{ kind: "file_line", path: "src/form.rs", line: 9 }],
          },
        ],
      },
    });
    expect(outerSmuggledForm.kind).toBe("form");
    const outerForm = outerSmuggledForm as GenUiFormBlock;
    expect(outerForm.blockClaims?.impact.map((c) => c.text)).toEqual(["폼 실제 영향"]);
    expect(outerForm.decisionEvidence?.recommendation).toBeUndefined();
    expect(outerForm.decisionEvidence?.triangulation).toBeUndefined();
    expect(outerForm.decisionEvidence?.unverified ?? []).toEqual([]);
    const formView = render(<GenUiSurface agentName="설계 봇" block={outerSmuggledForm} />);
    expectAll(formView.container.textContent, ["폼 실제 영향", "src/form.rs:9"]);
    expect(formView.container.textContent).not.toContain("외부 밀수 선택지");
    expect(formView.container.textContent).not.toContain("외부 밀수 추천");
    expect(formView.container.querySelector('[data-slot="decision-triangulation"]')).toBeNull();
    expect(formView.container.querySelector('[data-slot="decision-recommendation"]')).toBeNull();
    formView.unmount();

    const innerSmuggledForm = normalizeServerGenUiBlock({
      blockId: "blk-form-inner-opt",
      kind: "form",
      title: "내부 밀수 옵션 폼",
      payload: {
        fields: [{ id: "f1", label: "항목" }],
        options: [{ id: "opt-1", title: "밀수 옵션" }],
        recommendation: {
          optionId: "opt-1",
          reason: "밀수 옵션 추천",
          evidence: [{ kind: "file_line", path: "src/form.rs", line: 5 }],
        },
      },
    });
    expect(innerSmuggledForm.kind).toBe("form");
    const innerForm = innerSmuggledForm as GenUiFormBlock;
    expect(innerForm.decisionEvidence?.recommendation).toBeUndefined();
    expect(innerForm.decisionEvidence?.unverified).toEqual([
      {
        text: "밀수 옵션 추천",
        field: "recommendation",
        origin: "host",
        code: "option_mismatch",
      },
    ]);
    const innerView = render(<GenUiSurface agentName="설계 봇" block={innerSmuggledForm} />);
    expect(innerView.container.querySelector('[data-slot="decision-recommendation"]')).toBeNull();
    expectAll(innerView.container.textContent, [
      "[미확인]",
      "밀수 옵션 추천",
      "(추천 대상 옵션 없음)",
    ]);
    innerView.unmount();
  });

  it("rejects non-int lineEnd/line values as invalid_evidence across parser, UI, and Zod 4 schema", () => {
    const lineEndCases: readonly [string, Record<string, unknown>, boolean, string | null][] = [
      ["valid_range", { kind: "file_line", path: "src/a.rs", line: 10, lineEnd: 20 }, true, null],
      ["valid_null", { kind: "file_line", path: "src/a.rs", line: 10, lineEnd: null }, true, null],
      [
        "string_line_end",
        { kind: "file_line", path: "src/a.rs", line: 10, lineEnd: "bad" },
        false,
        "invalid_evidence",
      ],
      [
        "numeric_string_line_end",
        { kind: "file_line", path: "src/a.rs", line: 10, lineEnd: "20" },
        false,
        "invalid_evidence",
      ],
      [
        "float_line_end",
        { kind: "file_line", path: "src/a.rs", line: 10, lineEnd: 12.5 },
        false,
        "invalid_evidence",
      ],
      [
        "bool_line_end",
        { kind: "file_line", path: "src/a.rs", line: 10, lineEnd: true },
        false,
        "invalid_evidence",
      ],
      [
        "object_line_end",
        { kind: "file_line", path: "src/a.rs", line: 10, lineEnd: {} },
        false,
        "invalid_evidence",
      ],
      [
        "float_line",
        { kind: "file_line", path: "src/a.rs", line: 10.5 },
        false,
        "invalid_evidence",
      ],
      [
        "string_line",
        { kind: "file_line", path: "src/a.rs", line: "10" },
        false,
        "invalid_evidence",
      ],
      [
        "reversed_line_end",
        { kind: "file_line", path: "src/a.rs", line: 10, lineEnd: 5 },
        false,
        "invalid_evidence",
      ],
      [
        "overflow_line_end",
        { kind: "file_line", path: "src/a.rs", line: 10, lineEnd: 1_000_001 },
        false,
        "invalid_evidence",
      ],
    ];
    for (const [id, ev, expectedKept, expectedCode] of lineEndCases) {
      const parsed = parseRoomOwnerCardDecision({
        optionsJson: JSON.stringify([
          {
            optionId: "opt-1",
            actionKind: "save_research_artifact",
            label: "저장",
            impact: [{ text: `청구 ${id}`, evidence: [ev] }],
          },
        ]),
        evidenceJson: "{}",
      });
      expect((parsed.options[0]?.claims.impact.length ?? 0) > 0, id).toBe(expectedKept);
      expect(parsed.evidence.unverified[0]?.code ?? null, id).toBe(expectedCode);
    }

    const badGenUi = normalizeServerGenUiBlock({
      blockId: "blk-bad-lineend",
      kind: "choice_list",
      title: "비정수 lineEnd 검증",
      options: [
        {
          id: "opt-1",
          title: "옵션 1",
          impact: [
            {
              text: "문자열 끝줄",
              evidence: [{ kind: "file_line", path: "src/a.rs", line: 10, lineEnd: "bad" }],
            },
            {
              text: "소수 끝줄",
              evidence: [{ kind: "file_line", path: "src/a.rs", line: 10, lineEnd: 12.5 }],
            },
          ],
        },
      ],
    });
    const badView = render(<GenUiSurface agentName="봇" block={badGenUi} />);
    expectAll(badView.container.textContent, [
      "[미확인]",
      "문자열 끝줄",
      "소수 끝줄",
      "(근거 형식 오류)",
    ]);
    expect(badView.container.textContent).not.toContain("src/a.rs:10");
    badView.unmount();

    const directFloatView = render(
      <DecisionEvidenceItemView
        item={{ kind: "file_line", path: "src/a.rs", line: 10, lineEnd: 12.5 }}
      />,
    );
    expect(directFloatView.container.textContent).not.toContain("12.5");
    directFloatView.unmount();

    expect(
      DecisionEvidenceEnvelopeSchema.safeParse({
        recommendation: {
          optionId: "opt-1",
          reason: "유효 null 끝줄",
          evidence: [{ kind: "file_line", path: "src/a.rs", line: 10, lineEnd: null }],
        },
      }).success,
    ).toBe(true);
    expect(
      DecisionEvidenceEnvelopeSchema.safeParse({
        recommendation: {
          optionId: "opt-1",
          reason: "문자열 끝줄 거부",
          evidence: [{ kind: "file_line", path: "src/a.rs", line: 10, lineEnd: "bad" }],
        },
      }).success,
    ).toBe(false);
    expect(
      DecisionEvidenceEnvelopeSchema.safeParse({
        recommendation: {
          optionId: "opt-1",
          reason: "소수 끝줄 거부",
          evidence: [{ kind: "file_line", path: "src/a.rs", line: 10, lineEnd: 12.5 }],
        },
      }).success,
    ).toBe(false);
  });
});

const CardSubscriber = memo(function CardSubscriber({
  roomId,
  cardId,
  onRender,
}: {
  readonly roomId: string;
  readonly cardId: string;
  readonly onRender: () => void;
}) {
  onRender();
  const { data: card } = useQuery<RoomCardsCacheEntry, Error, RoomOwnerCard | null>({
    queryKey: decisionKeys.roomCards(roomId),
    enabled: false,
    staleTime: Number.POSITIVE_INFINITY,
    select: (entry) => entry.cards.find((c) => c.cardId === cardId) ?? null,
  });
  return <div data-testid={`sub-${cardId}`}>{card?.status ?? "missing"}</div>;
});

function RoomCardsProbe({
  roomId,
  fetcher,
  testId = "probe-reason",
}: {
  readonly roomId: string;
  readonly fetcher: () => Promise<readonly RoomOwnerCard[]>;
  readonly testId?: string;
}) {
  const q = useQuery({
    queryKey: decisionKeys.roomCards(roomId),
    queryFn: async (): Promise<RoomCardsCacheEntry> => {
      const checked = parseRoomOwnerCardsBoundary(await fetcher());
      return { cards: checked.cards ?? [], lastSeqByCardId: {}, parseError: checked.error };
    },
    staleTime: Number.POSITIVE_INFINITY,
  });
  return <div data-testid={testId}>{q.data?.cards[0]?.reason ?? "loading"}</div>;
}

const parseWsMessage = (raw: unknown): UiServerMessage => {
  const parsed = UiServerMessage.safeParse(raw);
  expect(parsed.success).toBe(true);
  if (!parsed.success) throw new Error(parsed.error.message);
  return parsed.data;
};

describe("Decision Card Web Data Layer (TanStack Query 5 + Zod 4)", () => {
  it("DL-1: Zod 4 schemas accept server fixtures and reject hostile/malformed inputs with error state + log", async () => {
    const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});

    const validCp = {
      checked: true as const,
      violations: [
        {
          file: "src/lib.rs",
          line: 10,
          kind: "explanatory_comment",
          rule: "ADR-0001-NO-COMMENTS",
          message: "comment",
        },
      ],
      totalCount: 1,
      truncated: false,
      partialContext: false,
    };
    expect(CommentPolicyReportSchema.safeParse(validCp).success).toBe(true);
    expect(parseCommentPolicyBoundary(validCp).status).toBe("ok");
    expect(parseCommentPolicyBoundary(undefined).status).toBe("absent");

    for (const hostile of [
      { checked: "yes", violations: [], totalCount: 0 },
      { checked: true, violations: [{ file: "a.rs", line: 0, kind: "x" }], totalCount: 1 },
      { ...validCp, unexpectedExtraKey: true },
      "not-an-object",
    ]) {
      const res = parseCommentPolicyBoundary(hostile);
      expect(res.status).toBe("error");
    }
    expect(errSpy).toHaveBeenCalled();

    const validCardFixture = {
      cardId: "card-z1",
      kind: "action_proposal",
      roomId: "room-z1",
      chainId: "chain-1",
      reason: "결정 선택",
      status: "pending",
      optionsJson: "[]",
      evidenceJson: "{}",
      createdAt: 1_700_000_000_000,
      seqOrder: 1,
      futureAdditiveField: "forward-compat-ok",
    };
    expect(RoomOwnerCardWireSchema.safeParse(validCardFixture).success).toBe(true);
    expect(
      DecisionEvidenceEnvelopeSchema.safeParse({
        unverified: [{ text: "미확인 항목" }],
        futureEnvelopeField: 123,
      }).success,
    ).toBe(true);
    expect(
      RoomCardRealtimeEventSchema.safeParse({
        seq: 4,
        sessionId: null,
        type: "room.card_updated",
        payload: {
          roomId: "room-z1",
          cardId: validCardFixture.cardId,
          card: validCardFixture,
        },
        ts: "2026-12-06T00:00:00.000Z",
      }).success,
    ).toBe(true);
    expect(
      RoomCardRealtimeEventSchema.safeParse({
        seq: 5,
        sessionId: null,
        type: "room.card_invalidated",
        payload: {
          roomId: "room-z1",
          cardId: validCardFixture.cardId,
        },
        ts: "2026-12-06T00:00:01.000Z",
      }).success,
    ).toBe(true);
    expect(
      RoomCardRealtimeEventSchema.safeParse({
        type: "room.card_updated",
        seq: 4,
        roomId: "room-z1",
        card: validCardFixture,
      }).success,
    ).toBe(false);

    const errQueryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const badRealtimeRes = applyRoomCardRealtimeEvent(errQueryClient, {
      seq: 6,
      sessionId: null,
      type: "room.card_updated",
      payload: { roomId: "room-rt-err", card: "corrupt-card" },
      ts: "2026-12-06T00:00:02.000Z",
    });
    expect(badRealtimeRes.handled).toBe(true);
    expect(badRealtimeRes.seq).toBeUndefined();
    expect(
      errQueryClient.getQueryData<RoomCardsCacheEntry>(decisionKeys.roomCards("room-rt-err"))
        ?.parseError,
    ).toBeTruthy();

    errSpy.mockClear();
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          roomId: "room-flat-bad",
          name: "평탄 오류 룸",
          ownerCards: "corrupt-owner-cards",
        }),
      ),
    );
    const flatDetail = await fetchBotRoomDetail("room-flat-bad");
    expect(flatDetail?.ownerCardsParseError).toBeTruthy();
    expect(errSpy).toHaveBeenCalledTimes(1);

    errSpy.mockClear();
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          status: "committed",
          committedAction: "save_research_artifact",
          card: "corrupt-non-object-card",
        }),
      ),
    );
    const badCommitRes = await commitRoomCard("room-flat-bad", "card-z1", {
      actionKind: "save_research_artifact",
    });
    expect(badCommitRes.ok).toBe(true);
    if (badCommitRes.ok) {
      expect(badCommitRes.card).toBeNull();
    }
    expect(errSpy).toHaveBeenCalledTimes(1);

    const badCardsRes = parseRoomOwnerCardsBoundary("corrupt-not-array");
    expect(badCardsRes.cards).toBeUndefined();
    expect(badCardsRes.error).not.toBeNull();
    const badItemRes = parseRoomOwnerCardsBoundary([{ cardId: "", createdAt: "nan" }]);
    expect(badItemRes.error).not.toBeNull();

    const normalizedBadRoom = normalizeRoomSummary({
      roomId: "room-bad",
      name: "오류 룸",
      ownerCards: "corrupt-owner-cards",
    });
    expect(normalizedBadRoom.ownerCardsParseError).toBeTruthy();

    const roomErrView = renderWithClient(
      <BotWorkspace
        bots={[]}
        rooms={[normalizedBadRoom]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        selectedRoomId="room-bad"
        onDispatchTicket={vi.fn()}
      />,
      createMockClient(),
    );
    expect(roomErrView.getByTestId("room-owner-cards-parse-error").getAttribute("role")).toBe(
      "alert",
    );
    roomErrView.unmount();

    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          scope: { kind: "session" },
          files: [],
          turns: [],
          commentPolicy: { checked: "invalid", violations: "bad" },
        }),
      ),
    );
    const wire = await createHttpClient("http://127.0.0.1:4317").getDiff("s-bad-cp", {
      kind: "session",
    });
    expect(wire.commentPolicy).toBeUndefined();
    expect(wire.commentPolicyError).toBeTruthy();

    const session = {
      id: "s-bad-cp",
      role: "agent",
      status: "idle",
      provider: "claude",
      projectId: "p1",
      createdAt: "2026-12-06T00:00:00.000Z",
    } as Session;
    renderWithClient(
      <DiffPanel sessionId="s-bad-cp" />,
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
        getDiff: async () => wire,
      },
      { withRouter: true },
    );
    const errBanner = await screen.findByTestId("comment-policy-error");
    expect(errBanner.getAttribute("role")).toBe("alert");
    expect(errBanner.textContent).toContain("해석하지 못했습니다");
    const emptyTitle = await screen.findByText(/^(No changes yet|아직 변경 사항이 없어요)$/);
    expect(emptyTitle.parentElement?.className).not.toContain("h-full");
  });

  it("DL-2: realtime room.card_updated updates only target card, preserves sibling referential identity & 0 sibling re-renders, dedupes echo, and refetches on room.card_invalidated", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const stop = startRealtime(client, queryClient);
    try {
      await waitFor(() => {
        expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.seq).toBe(snapshot.seq);
      });

      const cardA: RoomOwnerCard = {
        cardId: "card-a",
        kind: "action_proposal",
        roomId: "room-rt",
        chainId: "c1",
        reason: "카드 A",
        status: "pending",
        optionsJson: "[]",
        evidenceJson: "{}",
        createdAt: 1_700_000_000_000,
        seqOrder: 1,
      };
      const cardB: RoomOwnerCard = {
        cardId: "card-b",
        kind: "action_proposal",
        roomId: "room-rt",
        chainId: "c1",
        reason: "카드 B",
        status: "pending",
        optionsJson: "[]",
        evidenceJson: "{}",
        createdAt: 1_700_000_000_001,
        seqOrder: 2,
      };
      let roomFetchCount = 0;
      const roomFetcher = async (): Promise<readonly RoomOwnerCard[]> => {
        roomFetchCount += 1;
        if (roomFetchCount === 1) return [cardA, cardB];
        return [{ ...cardA, reason: "재조회 완료", status: "dismissed" }, cardB];
      };

      let rendersA = 0;
      let rendersB = 0;
      const countA = () => {
        rendersA += 1;
      };
      const countB = () => {
        rendersB += 1;
      };

      render(
        <QueryClientProvider client={queryClient}>
          <RoomCardsProbe roomId="room-rt" fetcher={roomFetcher} />
          <CardSubscriber roomId="room-rt" cardId="card-a" onRender={countA} />
          <CardSubscriber roomId="room-rt" cardId="card-b" onRender={countB} />
        </QueryClientProvider>,
      );

      await waitFor(() => {
        expect(roomFetchCount).toBe(1);
        expect(screen.getByTestId("probe-reason").textContent).toBe("카드 A");
        expect(screen.getByTestId("sub-card-a").textContent).toBe("pending");
        expect(screen.getByTestId("sub-card-b").textContent).toBe("pending");
      });
      const beforeEntry = queryClient.getQueryData<RoomCardsCacheEntry>(
        decisionKeys.roomCards("room-rt"),
      );
      const beforeB = beforeEntry?.cards[1];
      expect(beforeB?.cardId).toBe("card-b");
      const baselineRendersA = rendersA;
      const baselineRendersB = rendersB;

      const updatedCardA: RoomOwnerCard = {
        ...cardA,
        status: "committed",
        committedAction: "save_research_artifact",
      };
      const nextSeq = snapshot.seq + 1;
      const updateMsg = parseWsMessage({
        type: "events",
        events: [
          {
            seq: nextSeq,
            sessionId: null,
            type: "room.card_updated",
            payload: {
              roomId: "room-rt",
              cardId: "card-a",
              card: updatedCardA,
            },
            ts: "2026-12-06T00:00:00.000Z",
          },
        ],
      });
      act(() => {
        push(updateMsg);
      });

      await waitFor(() => {
        expect(screen.getByTestId("sub-card-a").textContent).toBe("committed");
      });
      const afterEntry = queryClient.getQueryData<RoomCardsCacheEntry>(
        decisionKeys.roomCards("room-rt"),
      );
      expect(afterEntry?.cards[0]?.status).toBe("committed");
      expect(afterEntry?.cards[1]).toBe(beforeB);
      expect(rendersA).toBeGreaterThan(baselineRendersA);
      expect(rendersB).toBe(baselineRendersB);
      expect(roomFetchCount).toBe(1);

      const rendersAfterUpdateA = rendersA;
      act(() => {
        push(updateMsg);
      });
      expect(queryClient.getQueryData<RoomCardsCacheEntry>(decisionKeys.roomCards("room-rt"))).toBe(
        afterEntry,
      );
      expect(rendersA).toBe(rendersAfterUpdateA);
      expect(roomFetchCount).toBe(1);

      const invSpy = vi.spyOn(queryClient, "invalidateQueries");
      const invalidateMsg = parseWsMessage({
        type: "events",
        events: [
          {
            seq: nextSeq + 1,
            sessionId: null,
            type: "room.card_invalidated",
            payload: {
              roomId: "room-rt",
              cardId: "card-a",
            },
            ts: "2026-12-06T00:00:01.000Z",
          },
        ],
      });
      act(() => {
        push(invalidateMsg);
      });
      await waitFor(() => {
        expect(roomFetchCount).toBe(2);
        expect(screen.getByTestId("probe-reason").textContent).toBe("재조회 완료");
        expect(screen.getByTestId("sub-card-a").textContent).toBe("dismissed");
      });
      expect(invSpy).toHaveBeenCalledWith({
        queryKey: decisionKeys.roomCards("room-rt"),
        exact: true,
      });
    } finally {
      stop();
    }
  });

  it("DL-3: seq gap resync and socket reconnect trigger full refetch without a passive card reader poisoning shared queryFn", async () => {
    const { snapshot, client, push } = await liveClient();
    let emitConn: (state: "connecting" | "open" | "closed") => void = () => {};
    let getSnapshotCount = 0;
    const origGetSnapshot = client.getSnapshot.bind(client);
    client.getSnapshot = async () => {
      getSnapshotCount += 1;
      return origGetSnapshot();
    };
    client.onConnectionChange = (fn) => {
      emitConn = fn;
      return () => {};
    };

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });

    const statusByFetch = ["pending", "committed", "dismissed"] as const;
    let roomFetchCount = 0;
    const roomFetcher = async (): Promise<readonly RoomOwnerCard[]> => {
      roomFetchCount += 1;
      return [
        {
          cardId: "card-gap",
          kind: "action_proposal",
          roomId: "room-gap",
          chainId: "c1",
          reason: `fetch-${roomFetchCount}`,
          status: statusByFetch[Math.min(roomFetchCount - 1, statusByFetch.length - 1)],
          optionsJson: "[]",
          evidenceJson: "{}",
          createdAt: 1_700_000_000_000,
          seqOrder: 1,
        },
      ];
    };
    let room2FetchCount = 0;
    const room2Fetcher = async (): Promise<readonly RoomOwnerCard[]> => {
      room2FetchCount += 1;
      return [
        {
          cardId: "card-gap-2",
          kind: "action_proposal",
          roomId: "room-gap-2",
          chainId: "c2",
          reason: `room2-fetch-${room2FetchCount}`,
          status: statusByFetch[Math.min(room2FetchCount - 1, statusByFetch.length - 1)],
          optionsJson: "[]",
          evidenceJson: "{}",
          createdAt: 1_700_000_000_010,
          seqOrder: 1,
        },
      ];
    };
    const noopRender = () => {};

    const stop = startRealtime(client, queryClient);
    try {
      render(
        <QueryClientProvider client={queryClient}>
          <CardSubscriber roomId="room-gap" cardId="card-gap" onRender={noopRender} />
          <RoomCardsProbe roomId="room-gap" fetcher={roomFetcher} />
          <RoomCardsProbe roomId="room-gap-2" fetcher={room2Fetcher} testId="probe-reason-2" />
          <CardSubscriber roomId="room-gap-2" cardId="card-gap-2" onRender={noopRender} />
        </QueryClientProvider>,
      );

      await waitFor(() => {
        expect(getSnapshotCount).toBe(1);
        expect(roomFetchCount).toBe(1);
        expect(room2FetchCount).toBe(1);
        expect(screen.getByTestId("probe-reason").textContent).toBe("fetch-1");
        expect(screen.getByTestId("sub-card-gap").textContent).toBe("pending");
        expect(screen.getByTestId("probe-reason-2").textContent).toBe("room2-fetch-1");
        expect(screen.getByTestId("sub-card-gap-2").textContent).toBe("pending");
      });

      act(() => {
        push({ type: "resync", reason: "gap", seq: snapshot.seq });
      });
      await waitFor(() => {
        expect(getSnapshotCount).toBeGreaterThanOrEqual(2);
        expect(roomFetchCount).toBeGreaterThanOrEqual(2);
        expect(room2FetchCount).toBeGreaterThanOrEqual(2);
        expect(screen.getByTestId("probe-reason").textContent).toBe("fetch-2");
        expect(screen.getByTestId("sub-card-gap").textContent).toBe("committed");
        expect(screen.getByTestId("sub-card-gap-2").textContent).toBe("committed");
      });

      act(() => {
        emitConn("open");
      });
      const fetchesBeforeReconnect = roomFetchCount;
      const fetches2BeforeReconnect = room2FetchCount;
      act(() => {
        emitConn("closed");
        emitConn("open");
      });
      await waitFor(() => {
        expect(roomFetchCount).toBeGreaterThan(fetchesBeforeReconnect);
        expect(room2FetchCount).toBeGreaterThan(fetches2BeforeReconnect);
        expect(screen.getByTestId("probe-reason").textContent).toBe("fetch-3");
        expect(screen.getByTestId("sub-card-gap").textContent).toBe("dismissed");
        expect(screen.getByTestId("sub-card-gap-2").textContent).toBe("dismissed");
      });
    } finally {
      stop();
    }
  });

  it("DL-4: optimistic room card commit prevents double-submit, preserves concurrent sibling updates on rollback, and rolls back 409 alreadySettled without fabricating state", async () => {
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const cardTarget: RoomOwnerCard = {
      cardId: "card-opt",
      kind: "action_proposal",
      roomId: "room-opt",
      chainId: "c1",
      reason: "낙관적 커밋 테스트",
      status: "pending",
      optionsJson: JSON.stringify([
        { optionId: "opt-1", actionKind: "save_research_artifact", label: "문서 저장" },
      ]),
      evidenceJson: "{}",
      createdAt: 1_700_000_000_000,
      seqOrder: 1,
    };
    const cardSibling: RoomOwnerCard = {
      cardId: "card-sib",
      kind: "action_proposal",
      roomId: "room-opt",
      chainId: "c1",
      reason: "형제 카드",
      status: "pending",
      optionsJson: "[]",
      evidenceJson: "{}",
      createdAt: 1_700_000_000_001,
      seqOrder: 2,
    };
    seedRoomCardsCache(queryClient, "room-opt", [cardTarget, cardSibling]);

    let resolveCommit: (res: CommitRoomCardResult) => void = () => {};
    const onCommitRoomCard = vi.fn(
      (_roomId: string, _cardId: string, _payload?: CommitRoomCardPayload) =>
        new Promise<CommitRoomCardResult>((resolve) => {
          resolveCommit = resolve;
        }),
    );

    const view1 = render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={createMockClient()}>
          <BotWorkspace
            bots={[]}
            rooms={[
              {
                roomId: "room-opt",
                name: "낙관적 룸",
                memberCount: 1,
                members: ["bot-1"],
                activeChainStatus: "idle",
                ownerCards: [cardTarget, cardSibling],
              },
            ]}
            needsYouCards={[]}
            studios={[]}
            afProjects={[]}
            selectedRoomId="room-opt"
            onDispatchTicket={vi.fn()}
            onCommitRoomCard={onCommitRoomCard}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );

    const commitBtn = screen.getByTestId("room-owner-card-commit-card-opt-opt-1");
    fireEvent.click(commitBtn);
    fireEvent.click(commitBtn);

    await waitFor(() => {
      expect(screen.getByTestId("room-owner-card-card-opt").getAttribute("data-card-settled")).toBe(
        "true",
      );
    });
    expect(onCommitRoomCard).toHaveBeenCalledTimes(1);
    const optimisticCache = queryClient.getQueryData<RoomCardsCacheEntry>(
      decisionKeys.roomCards("room-opt"),
    );
    expect(optimisticCache?.cards[0]?.status).toBe("committed");
    expect(optimisticCache?.cards[1]).toBe(cardSibling);

    act(() => {
      applyRoomCardRealtimeEvent(queryClient, {
        seq: 10,
        sessionId: null,
        type: "room.card_updated",
        payload: {
          roomId: "room-opt",
          cardId: "card-sib",
          card: {
            ...cardSibling,
            reason: "형제 실시간 갱신",
            status: "committed",
            committedAction: "save_research_artifact",
          },
        },
        ts: "2026-12-06T00:00:10.000Z",
      });
    });
    const siblingAfterRealtime = queryClient.getQueryData<RoomCardsCacheEntry>(
      decisionKeys.roomCards("room-opt"),
    )?.cards[1];
    expect(siblingAfterRealtime?.reason).toBe("형제 실시간 갱신");
    expect(siblingAfterRealtime?.status).toBe("committed");

    act(() => {
      resolveCommit({ ok: false, error: "서버 저장 실패", statusCode: 500 });
    });

    await waitFor(() => {
      expect(screen.getByTestId("room-owner-card-card-opt").getAttribute("data-card-settled")).toBe(
        "false",
      );
      expect(screen.getByTestId("room-owner-card-commit-card-opt-opt-1")).toBeTruthy();
      expect(screen.getByTestId("room-owner-card-feedback-card-opt").textContent).toContain(
        "서버 저장 실패",
      );
    });
    const rolledBackCache = queryClient.getQueryData<RoomCardsCacheEntry>(
      decisionKeys.roomCards("room-opt"),
    );
    expect(rolledBackCache?.cards[0]).toEqual(cardTarget);
    expect(rolledBackCache?.cards[0]?.status).toBe("pending");
    expect(rolledBackCache?.cards[1]).toBe(siblingAfterRealtime);
    expect(rolledBackCache?.cards[1]?.status).toBe("committed");
    expect(rolledBackCache?.cards[1]?.reason).toBe("형제 실시간 갱신");
    expect(rolledBackCache?.lastSeqByCardId["card-sib"]).toBe(10);
    view1.unmount();

    const card409: RoomOwnerCard = {
      cardId: "card-409",
      kind: "action_proposal",
      roomId: "room-409",
      chainId: "c409",
      reason: "409 충돌 테스트",
      status: "pending",
      optionsJson: JSON.stringify([
        { optionId: "opt-1", actionKind: "save_research_artifact", label: "문서 저장" },
      ]),
      evidenceJson: "{}",
      createdAt: 1_700_000_000_100,
      seqOrder: 1,
    };
    const card409Sib: RoomOwnerCard = {
      cardId: "card-409-sib",
      kind: "action_proposal",
      roomId: "room-409",
      chainId: "c409",
      reason: "409 형제 카드",
      status: "pending",
      optionsJson: "[]",
      evidenceJson: "{}",
      createdAt: 1_700_000_000_101,
      seqOrder: 2,
    };

    let fetch409Count = 0;
    let resolveRefetch409: (cards: readonly RoomOwnerCard[]) => void = () => {};
    const roomFetcher409 = async (): Promise<readonly RoomOwnerCard[]> => {
      fetch409Count += 1;
      if (fetch409Count === 1) return [card409, card409Sib];
      return new Promise<readonly RoomOwnerCard[]>((resolve) => {
        resolveRefetch409 = resolve;
      });
    };

    let resolveCommit409: (res: CommitRoomCardResult) => void = () => {};
    const onCommit409 = vi.fn(
      (_roomId: string, _cardId: string, _payload?: CommitRoomCardPayload) =>
        new Promise<CommitRoomCardResult>((resolve) => {
          resolveCommit409 = resolve;
        }),
    );
    const onRefreshRoom = vi.fn();

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={createMockClient()}>
          <RoomCardsProbe roomId="room-409" fetcher={roomFetcher409} testId="probe-409" />
          <BotWorkspace
            bots={[]}
            rooms={[
              {
                roomId: "room-409",
                name: "409 룸",
                memberCount: 1,
                members: ["bot-1"],
                activeChainStatus: "idle",
                ownerCards: [card409, card409Sib],
              },
            ]}
            needsYouCards={[]}
            studios={[]}
            afProjects={[]}
            selectedRoomId="room-409"
            onDispatchTicket={vi.fn()}
            onCommitRoomCard={onCommit409}
            onRefreshRoom={onRefreshRoom}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => {
      expect(fetch409Count).toBe(1);
    });
    const initial409CardRef = queryClient.getQueryData<RoomCardsCacheEntry>(
      decisionKeys.roomCards("room-409"),
    )?.cards[0];

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-409-opt-1"));
    await waitFor(() => {
      expect(screen.getByTestId("room-owner-card-card-409").getAttribute("data-card-settled")).toBe(
        "true",
      );
    });
    act(() => {
      applyRoomCardRealtimeEvent(queryClient, {
        seq: 20,
        sessionId: null,
        type: "room.card_updated",
        payload: {
          roomId: "room-409",
          cardId: "card-409-sib",
          card: { ...card409Sib, reason: "409 형제 갱신", status: "committed" },
        },
        ts: "2026-12-06T00:00:20.000Z",
      });
    });
    const sib409AfterRealtime = queryClient.getQueryData<RoomCardsCacheEntry>(
      decisionKeys.roomCards("room-409"),
    )?.cards[1];

    act(() => {
      resolveCommit409({
        ok: true,
        status: "already_settled",
        committedAction: "save_research_artifact",
        committedRef: null,
        delegated: false,
        afRunId: null,
        artifactPath: null,
        previewPath: null,
        message: "이미 처리된 제안 카드입니다.",
        prefill: null,
        card: null,
        room: null,
        alreadySettled: true,
      });
    });

    await waitFor(() => {
      expect(onRefreshRoom).toHaveBeenCalledWith("room-409");
      expect(fetch409Count).toBe(2);
      expect(screen.getByTestId("room-owner-card-feedback-card-409").textContent).toContain(
        "이미 처리된 제안 카드입니다.",
      );
      expect(screen.getByTestId("room-owner-card-card-409").getAttribute("data-card-settled")).toBe(
        "false",
      );
    });
    const cacheBeforeHydrate = queryClient.getQueryData<RoomCardsCacheEntry>(
      decisionKeys.roomCards("room-409"),
    );
    expect(cacheBeforeHydrate?.cards[0]).toEqual(initial409CardRef);
    expect(cacheBeforeHydrate?.cards[0]?.status).toBe("pending");
    expect(cacheBeforeHydrate?.cards[1]).toBe(sib409AfterRealtime);
    expect(cacheBeforeHydrate?.lastSeqByCardId["card-409-sib"]).toBe(20);

    act(() => {
      resolveRefetch409([
        { ...card409, status: "dismissed", committedAction: "dismiss" },
        sib409AfterRealtime ?? card409Sib,
      ]);
    });
    await waitFor(() => {
      const hydrated = queryClient.getQueryData<RoomCardsCacheEntry>(
        decisionKeys.roomCards("room-409"),
      );
      expect(hydrated?.cards[0]?.status).toBe("dismissed");
      expect(hydrated?.cards[0]?.committedAction).toBe("dismiss");
    });
  });
});

const CONVERSATION_REF_DIR = resolve(
  import.meta.dirname,
  "../../../../design/fixtures/decision-cards/conversation-ref",
);
const loadConversationRefFixture = <T,>(name: string): T =>
  JSON.parse(readFileSync(resolve(CONVERSATION_REF_DIR, name), "utf8")) as T;

interface StoredChipCase {
  id: string;
  evidence: Record<string, unknown>;
  expected: {
    valid: boolean;
    chip?: { label: string; primary: string; secondary: string | null };
  };
}
interface StoredChipFixture {
  cases: StoredChipCase[];
  unverifiedLabels: Record<string, string>;
  voteRefCases: { id: string; ref: string; display: string }[];
  voteRefDedupCases: { id: string; refs: string[]; display: string[] }[];
  unverifiedCases: { id: string; item: { text: string; code: string }; expectedText: string }[];
}
interface QuoteVerificationFixture {
  cases: {
    id: string;
    expected: { evidence?: Record<string, unknown>[]; chips?: string[] };
  }[];
}

const storedChoiceBlock = (evidence: Record<string, unknown>) =>
  normalizeServerGenUiBlock({
    blockId: "blk-conv-ref",
    kind: "choice_list",
    title: "대화 근거",
    content: {
      options: [
        { id: "a", title: "안 A", impact: [cl("사용자 제약을 지킨다", [evidence])] },
        { id: "b", title: "안 B" },
      ],
    },
  });

describe("conversation_ref evidence chips (dc4-web)", () => {
  it("renders every stored-evidence fixture case as the exact chip or invalid_evidence", () => {
    const fixture = loadConversationRefFixture<StoredChipFixture>("03-stored-evidence-chips.json");
    expect(fixture.cases.length).toBeGreaterThan(0);
    for (const tc of fixture.cases) {
      const surface = render(
        <GenUiSurface agentName="설계 봇" block={storedChoiceBlock(tc.evidence)} />,
      );
      const text = surface.container.textContent ?? "";
      surface.unmount();
      if (tc.expected.valid && tc.expected.chip) {
        const { label, primary, secondary } = tc.expected.chip;
        expect(text, tc.id).not.toContain("(근거 형식 오류)");
        const chip = render(<DecisionEvidenceItemView item={tc.evidence as never} />);
        expect(chip.container.firstElementChild?.textContent, tc.id).toBe(
          `${label}${primary}${secondary ?? ""}`,
        );
        chip.unmount();
      } else {
        expect(text, tc.id).toContain("(근거 형식 오류)");
        expect(text, tc.id).not.toContain("대화“");
      }
    }
  });

  it("renders the expected chip for every host-stored conversation_ref in the verification fixture", () => {
    const fixture = loadConversationRefFixture<QuoteVerificationFixture>(
      "01-quote-verification.json",
    );
    const withChips = fixture.cases.filter((tc) => tc.expected.chips);
    expect(withChips.length).toBeGreaterThan(0);
    for (const tc of withChips) {
      const items = tc.expected.evidence ?? [];
      expect(items.length, tc.id).toBe(tc.expected.chips?.length);
      items.forEach((evidence, idx) => {
        const chip = render(<DecisionEvidenceItemView item={evidence as never} />);
        expect(chip.container.firstElementChild?.textContent, tc.id).toBe(
          `대화${tc.expected.chips?.[idx]}`,
        );
        chip.unmount();
      });
    }
  });

  it("treats quotes that clean to empty as invalid and shows cleaned text for the rest", () => {
    for (const quote of ["\u200B", "\uFEFF", "\u0007", "\u202E"]) {
      const { container, unmount } = render(
        <GenUiSurface
          agentName="설계 봇"
          block={storedChoiceBlock({ kind: "conversation_ref", quote })}
        />,
      );
      expect(container.textContent, JSON.stringify(quote)).toContain("(근거 형식 오류)");
      expect(container.textContent).not.toContain("대화“");
      unmount();
    }
    const { container } = render(
      <GenUiSurface
        agentName="설계 봇"
        block={storedChoiceBlock({ kind: "conversation_ref", quote: "a\u202Eb" })}
      />,
    );
    expect(container.textContent).toContain("대화“ab”");
    expect(container.textContent).not.toContain("(근거 형식 오류)");
  });

  it("maps vote evidenceRefs to display labels and dedups by label per the fixture", () => {
    const fixture = loadConversationRefFixture<StoredChipFixture>("03-stored-evidence-chips.json");
    expect(fixture.voteRefCases?.length).toBeGreaterThan(0);
    expect(fixture.voteRefDedupCases?.length).toBeGreaterThan(0);
    for (const tc of fixture.voteRefCases) expect(voteRefLabel(tc.ref), tc.id).toBe(tc.display);
    for (const tc of fixture.voteRefDedupCases)
      expect(voteRefLabels(tc.refs), tc.id).toEqual(tc.display);
  });

  it("renders conv refs as one display label per vote and does not flag them as split differences", () => {
    const vote = (source: string, ref: string, extra: string[] = []) => ({
      source,
      optionId: "a",
      reason: source,
      evidenceRefs: [ref, ...extra],
    });
    const { container } = render(
      <DecisionTriangulationSummary
        triangulation={{
          mode: "auto",
          outcome: "split",
          independence: "cross_provider",
          votes: [
            vote("proposer", "conv:verified:a", ["conv:verified:b", "src/a.rs:1"]),
            vote("provider:x", "conv:verified:c", ["conv:purged", "src/a.rs:1"]),
          ],
          evidenceCheck: { verified: [], failed: [] },
        }}
        optionLabelsById={new Map()}
      />,
    );
    const chips = [...container.querySelectorAll("[data-split-diff]")].map((el) => [
      el.textContent,
      el.getAttribute("data-split-diff"),
    ]);
    expect(chips).toEqual([
      ["대화 인용", "false"],
      ["src/a.rs:1", "false"],
      ["대화 인용", "false"],
      ["삭제된 인용", "true"],
      ["src/a.rs:1", "false"],
    ]);
  });

  it("keeps messageId and quote through the Zod wire schema", () => {
    const parsed = DecisionEvidenceEnvelopeSchema.parse({
      recommendation: {
        optionId: "a",
        reason: "r",
        evidence: [{ kind: "conversation_ref", messageId: "u2", quote: "무중단으로 해 주세요" }],
      },
    });
    expect(parsed.recommendation?.evidence[0]).toMatchObject({
      messageId: "u2",
      quote: "무중단으로 해 주세요",
    });
    for (const bad of [{ quote: 7 }, { messageId: 7 }])
      expect(
        DecisionEvidenceEnvelopeSchema.safeParse({
          recommendation: {
            optionId: "a",
            reason: "r",
            evidence: [{ kind: "conversation_ref", quote: "q", ...bad }],
          },
        }).success,
      ).toBe(false);
  });

  it("appends the fixture suffix after unverified claim text and omits unknown codes", () => {
    const fixture = loadConversationRefFixture<StoredChipFixture>("03-stored-evidence-chips.json");
    for (const [code, suffix] of Object.entries(fixture.unverifiedLabels)) {
      const { container, unmount } = render(
        <DecisionUnverifiedSection
          items={[{ text: "주장", code }]}
          overflow={0}
          optionLabelsById={new Map()}
        />,
      );
      expect(container.querySelector("li")?.textContent, code).toBe(`주장${suffix}`);
      unmount();
    }
    expect(fixture.unverifiedCases).toHaveLength(4);
    for (const tc of fixture.unverifiedCases) {
      const { container, unmount } = render(
        <DecisionUnverifiedSection
          items={[{ text: tc.item.text, code: tc.item.code, origin: "host" }]}
          overflow={0}
          optionLabelsById={new Map()}
        />,
      );
      const li = container.querySelector("li");
      expect(li?.textContent, tc.id).toBe(tc.expectedText.replace(" (", "("));
      unmount();
    }
  });
});
