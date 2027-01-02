import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { QueryClient } from "@tanstack/react-query";
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { normalizeRoomSummary } from "@/components/bots/bots-api";
import {
  isSafeReadonlyWebUrl,
  validateFileLinePath,
  voteRefLabel,
  voteRefLabels,
} from "@/components/ui/decision-card";
import {
  DecisionEvidenceItemView,
  DecisionTriangulationSummary,
  DecisionUnverifiedSection,
} from "@/components/ui/design-system";
import { GenUiSurface, normalizeServerGenUiBlock } from "@/components/ui/genui";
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
} from "@/lib/decision-queries";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const cl = (text: string, evidence: readonly Record<string, unknown>[]) => ({ text, evidence });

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

describe("decision-evidence-vectors and wire contract schemas", () => {
  it("validates every URL and path vector in design/SPEC/fixtures/decision-evidence-vectors.json", () => {
    const vectors = JSON.parse(
      readFileSync(
        resolve(
          import.meta.dirname,
          "../../../../design/SPEC/fixtures/decision-evidence-vectors.json",
        ),
        "utf8",
      ),
    ) as {
      urlCases: Array<{ url: string; valid: boolean }>;
      pathCases: Array<{ path: string; valid: boolean }>;
    };
    expect(vectors.urlCases.length).toBeGreaterThan(0);
    for (const tc of vectors.urlCases) {
      expect(isSafeReadonlyWebUrl(tc.url) !== null, tc.url).toBe(tc.valid);
    }
    for (const blocked of [
      "http://[fec0::1]/",
      "http://[2001:db8::1]/",
      "http://[2606:4700:4700::1111%25lo0]/x",
    ]) {
      expect(isSafeReadonlyWebUrl(blocked), blocked).toBeNull();
    }
    expect(vectors.pathCases.length).toBeGreaterThanOrEqual(16);
    for (const tc of vectors.pathCases) {
      expect(validateFileLinePath(tc.path) !== null, tc.path).toBe(tc.valid);
    }
  });

  it("validates Zod boundaries and rejects malformed comment-policy, card, and realtime payloads", () => {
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
      expect(parseCommentPolicyBoundary(hostile).status).toBe("error");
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

    expect(parseRoomOwnerCardsBoundary("corrupt-not-array").error).not.toBeNull();
    expect(parseRoomOwnerCardsBoundary([{ cardId: "", createdAt: "nan" }]).error).not.toBeNull();
    expect(
      normalizeRoomSummary({
        roomId: "room-bad",
        name: "오류 룸",
        ownerCards: "corrupt-owner-cards",
      }).ownerCardsParseError,
    ).toBeTruthy();
  });
});
