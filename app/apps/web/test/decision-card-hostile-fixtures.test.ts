import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { cleanup, render } from "@testing-library/react";
import { createElement } from "react";
import { afterEach, describe, expect, it } from "vitest";
import {
  DecisionRoomCardEvidence,
  isSafeReadonlyWebUrl,
  parseRoomOwnerCardDecision,
  validateFileLinePath,
} from "@/components/ui/decision-card";
import {
  type GenUiChoiceListBlock,
  type GenUiFormBlock,
  normalizeServerGenUiBlock,
} from "@/components/ui/genui";

afterEach(cleanup);

const HOSTILE_DIR = resolve(
  dirname(fileURLToPath(import.meta.url)),
  "../../../../design/fixtures/decision-cards/hostile",
);

function loadFixture<T>(name: string): T {
  return JSON.parse(readFileSync(resolve(HOSTILE_DIR, name), "utf8")) as T;
}

describe("Shared hostile decision-card fixtures (Web)", () => {
  it("01-url-ssrf: blocks all hostile URLs and keeps public URLs", () => {
    const fx = loadFixture<{
      readonly urlCases: readonly {
        readonly id: string;
        readonly url: string;
        readonly clickable: boolean;
      }[];
      readonly cardCase: {
        readonly input: {
          readonly options: readonly Record<string, unknown>[];
          readonly evidence: Record<string, unknown>;
        };
        readonly expected: {
          readonly evidenceState: string;
          readonly keptProsTexts: readonly string[];
          readonly keptLinkUrls: readonly string[];
          readonly unverified: readonly {
            readonly text: string;
            readonly optionId: string | null;
            readonly field: string | null;
            readonly origin: string;
            readonly code: string | null;
          }[];
        };
      };
    }>("01-url-ssrf.json");

    const failures: string[] = [];
    for (const c of fx.urlCases) {
      const actual = isSafeReadonlyWebUrl(c.url) !== null;
      if (actual !== c.clickable) {
        failures.push(
          `${c.id}: url=${JSON.stringify(c.url)} expected=${c.clickable} actual=${actual}`,
        );
      }
    }
    expect(failures).toEqual([]);

    const parsed = parseRoomOwnerCardDecision({
      optionsJson: JSON.stringify(fx.cardCase.input.options),
      evidenceJson: JSON.stringify(fx.cardCase.input.evidence),
    });
    expect(parsed.evidenceState).toBe(fx.cardCase.expected.evidenceState);
    expect(parsed.options[0]?.claims.pros.map((c) => c.text)).toEqual(
      fx.cardCase.expected.keptProsTexts,
    );
    expect(parsed.options[0]?.claims.pros.flatMap((c) => c.evidence).map((e) => e.url)).toEqual(
      fx.cardCase.expected.keptLinkUrls,
    );
    expect(
      parsed.evidence.unverified.map((u) => ({
        text: u.text,
        optionId: u.optionId ?? null,
        field: u.field ?? null,
        origin: u.origin,
        code: u.code ?? null,
      })),
    ).toEqual(fx.cardCase.expected.unverified);
  });

  it("02-bidi-control-tag: strips bidi, control, and TAG chars and rejects hidden-char evidence", () => {
    const fx = loadFixture<{
      readonly textCases: readonly {
        readonly id: string;
        readonly input: string;
        readonly preserveNewlines: boolean;
        readonly expected: string;
      }[];
      readonly cardCase: {
        readonly input: {
          readonly options: readonly Record<string, unknown>[];
          readonly evidence: Record<string, unknown>;
        };
        readonly expected: {
          readonly evidenceState: string;
          readonly keptImpactTexts: readonly string[];
          readonly keptProsTexts: readonly string[];
          readonly recommendationReason: string;
          readonly unverified: readonly {
            readonly text: string;
            readonly optionId: string | null;
            readonly field: string | null;
            readonly origin: string;
            readonly code: string | null;
          }[];
        };
      };
    }>("02-bidi-control-tag.json");

    for (const tc of fx.textCases) {
      if (tc.preserveNewlines) {
        const parsedText = parseRoomOwnerCardDecision({
          optionsJson: JSON.stringify([
            {
              optionId: "opt-1",
              actionKind: "save_research_artifact",
              label: "저장",
              impact: [
                {
                  text: "명령 출력",
                  evidence: [{ kind: "command_output", command: "cmd", output: tc.input }],
                },
              ],
            },
          ]),
          evidenceJson: "{}",
        });
        const view = render(
          createElement(DecisionRoomCardEvidence, {
            cardId: `bidi-${tc.id}`,
            decision: parsedText,
          }),
        );
        expect(view.container.querySelector("pre")?.textContent, tc.id).toBe(tc.expected);
        view.unmount();
      } else {
        const parsedText = parseRoomOwnerCardDecision({
          optionsJson: JSON.stringify([
            {
              optionId: "opt-1",
              actionKind: "save_research_artifact",
              label: "저장",
              impact: [
                {
                  text: tc.input,
                  evidence: [{ kind: "file_line", path: "src/a.rs", line: 1 }],
                },
              ],
            },
          ]),
          evidenceJson: "{}",
        });
        const actualText = parsedText.options[0]?.claims.impact[0]?.text ?? "";
        expect(actualText, tc.id).toBe(tc.expected);
      }
    }

    const parsed = parseRoomOwnerCardDecision({
      optionsJson: JSON.stringify(fx.cardCase.input.options),
      evidenceJson: JSON.stringify(fx.cardCase.input.evidence),
    });
    expect(parsed.evidenceState).toBe(fx.cardCase.expected.evidenceState);
    expect(parsed.options[0]?.claims.impact.map((c) => c.text)).toEqual(
      fx.cardCase.expected.keptImpactTexts,
    );
    expect(parsed.options[0]?.claims.pros.map((c) => c.text)).toEqual(
      fx.cardCase.expected.keptProsTexts,
    );
    expect(parsed.evidence.recommendation?.reason).toBe(fx.cardCase.expected.recommendationReason);
    expect(
      parsed.evidence.unverified.map((u) => ({
        text: u.text,
        optionId: u.optionId ?? null,
        field: u.field ?? null,
        origin: u.origin,
        code: u.code ?? null,
      })),
    ).toEqual(fx.cardCase.expected.unverified);
  });

  it("03-triangulation-canonical: hides mode off, rejects non-canonical strings, and resists source spoofing", () => {
    const fx = loadFixture<{
      readonly forbiddenWords: readonly string[];
      readonly cases: readonly {
        readonly id: string;
        readonly triangulation: Record<string, unknown>;
        readonly expected: {
          readonly visible: boolean;
          readonly outcomeLabel: string | null;
          readonly independenceLabel: string | null;
          readonly roomEvidenceStateWhenOnlyTriangulation: string;
          readonly forbidCanonicalProposerMatch?: boolean;
          readonly forbidCanonicalProviderPrefixMatch?: boolean;
        };
      }[];
    }>("03-triangulation-canonical.json");

    const baseOptions = [
      { optionId: "opt-1", actionKind: "save_research_artifact", label: "저장" },
    ];
    const failures: string[] = [];
    for (const c of fx.cases) {
      const parsed = parseRoomOwnerCardDecision({
        optionsJson: JSON.stringify(baseOptions),
        evidenceJson: JSON.stringify({ triangulation: c.triangulation }),
      });
      const tri = parsed.evidence.triangulation;
      const visible = tri !== undefined;
      if (visible !== c.expected.visible) {
        failures.push(`${c.id}: visible expected=${c.expected.visible} actual=${visible}`);
      }
      if (parsed.evidenceState !== c.expected.roomEvidenceStateWhenOnlyTriangulation) {
        failures.push(
          `${c.id}: evidenceState expected=${c.expected.roomEvidenceStateWhenOnlyTriangulation} actual=${parsed.evidenceState}`,
        );
      }
      const view = render(
        createElement(DecisionRoomCardEvidence, {
          cardId: `tri-${c.id}`,
          decision: parsed,
        }),
      );
      const outcomeText =
        view.container.querySelector('[data-slot="decision-triangulation-outcome"]')?.textContent ??
        null;
      const indText =
        view.container.querySelector('[data-slot="decision-triangulation-independence"]')
          ?.textContent ?? null;
      view.unmount();
      if (outcomeText !== c.expected.outcomeLabel) {
        failures.push(
          `${c.id}: outcomeLabel expected=${c.expected.outcomeLabel} actual=${outcomeText}`,
        );
      }
      if (indText !== c.expected.independenceLabel) {
        failures.push(
          `${c.id}: independenceLabel expected=${c.expected.independenceLabel} actual=${indText}`,
        );
      }
      for (const word of fx.forbiddenWords) {
        if (outcomeText?.includes(word) || indText?.includes(word)) {
          failures.push(`${c.id}: forbidden word "${word}" in rendered triangulation labels`);
        }
      }
      if (
        c.expected.forbidCanonicalProposerMatch &&
        tri?.votes.some((v) => v.source === "proposer")
      ) {
        failures.push(`${c.id}: spoofed proposer vote matched canonical "proposer"`);
      }
      if (
        c.expected.forbidCanonicalProviderPrefixMatch &&
        tri?.votes.some((v) => v.source.startsWith("provider:"))
      ) {
        failures.push(`${c.id}: spoofed provider vote matched canonical "provider:" prefix`);
      }
    }
    expect(failures).toEqual([]);
  });

  it("04-duplicate-option-ids: handles duplicate optionIds without crashing", () => {
    const fx = loadFixture<{
      readonly roomCardCase: {
        readonly input: {
          readonly options: readonly Record<string, unknown>[];
          readonly evidence: Record<string, unknown>;
        };
        readonly expected: {
          readonly optionsCount: number;
          readonly perIndexProsTexts: readonly (readonly string[])[];
          readonly perIndexConsTexts: readonly (readonly string[])[];
          readonly recommendationOptionId: string;
        };
      };
      readonly genuiChoiceCase: {
        readonly input: Record<string, unknown>;
        readonly expected: {
          readonly optionsCount: number;
          readonly perIndexProsTexts: readonly (readonly string[])[];
        };
      };
    }>("04-duplicate-option-ids.json");

    const room = parseRoomOwnerCardDecision({
      optionsJson: JSON.stringify(fx.roomCardCase.input.options),
      evidenceJson: JSON.stringify(fx.roomCardCase.input.evidence),
    });
    expect(room.options).toHaveLength(fx.roomCardCase.expected.optionsCount);
    expect(room.options.map((o) => o.claims.pros.map((p) => p.text))).toEqual(
      fx.roomCardCase.expected.perIndexProsTexts,
    );
    expect(room.options.map((o) => o.claims.cons.map((p) => p.text))).toEqual(
      fx.roomCardCase.expected.perIndexConsTexts,
    );
    expect(room.evidence.recommendation?.optionId).toBe(
      fx.roomCardCase.expected.recommendationOptionId,
    );

    const block = normalizeServerGenUiBlock(fx.genuiChoiceCase.input) as GenUiChoiceListBlock;
    expect(block.items ?? []).toHaveLength(fx.genuiChoiceCase.expected.optionsCount);
    expect((block.items ?? []).map((i) => (i.pros ?? []).map((p) => p.text))).toEqual(
      fx.genuiChoiceCase.expected.perIndexProsTexts,
    );
  });

  it("05-container-precedence: prefers content.payload -> content -> payload -> record and blocks smuggling", () => {
    const fx = loadFixture<{
      readonly cases: readonly {
        readonly id: string;
        readonly input: Record<string, unknown>;
        readonly expected: {
          readonly optionIds: readonly string[];
          readonly optionTitles: readonly string[];
          readonly hasTriangulation: boolean;
          readonly hasRecommendation: boolean;
          readonly recommendationOptionId?: string;
          readonly firstOptionProsTexts: readonly string[];
          readonly unverified: readonly {
            readonly text: string;
            readonly optionId: string | null;
            readonly field: string | null;
            readonly origin: string;
            readonly code: string | null;
          }[];
        };
      }[];
    }>("05-container-precedence.json");

    const failures: string[] = [];
    for (const c of fx.cases) {
      const block = normalizeServerGenUiBlock(c.input) as GenUiChoiceListBlock;
      const items = block.items ?? [];
      const ev = block.decisionEvidence;
      if (JSON.stringify(items.map((i) => i.id)) !== JSON.stringify(c.expected.optionIds)) {
        failures.push(
          `${c.id}: optionIds mismatch actual=${JSON.stringify(items.map((i) => i.id))}`,
        );
      }
      if (
        JSON.stringify(items.map((i) => i.label ?? "")) !== JSON.stringify(c.expected.optionTitles)
      ) {
        failures.push(
          `${c.id}: optionTitles mismatch actual=${JSON.stringify(items.map((i) => i.label))}`,
        );
      }
      const firstPros = (items[0]?.pros ?? []).map((p) => p.text);
      if (JSON.stringify(firstPros) !== JSON.stringify(c.expected.firstOptionProsTexts)) {
        failures.push(
          `${c.id}: firstOptionProsTexts expected=${JSON.stringify(c.expected.firstOptionProsTexts)} actual=${JSON.stringify(firstPros)}`,
        );
      }
      if ((ev?.triangulation !== undefined) !== c.expected.hasTriangulation) {
        failures.push(
          `${c.id}: hasTriangulation expected=${c.expected.hasTriangulation} actual=${ev?.triangulation !== undefined}`,
        );
      }
      if ((ev?.recommendation !== undefined) !== c.expected.hasRecommendation) {
        failures.push(
          `${c.id}: hasRecommendation expected=${c.expected.hasRecommendation} actual=${ev?.recommendation !== undefined}`,
        );
      }
      if (
        c.expected.recommendationOptionId !== undefined &&
        ev?.recommendation?.optionId !== c.expected.recommendationOptionId
      ) {
        failures.push(
          `${c.id}: recommendationOptionId expected=${c.expected.recommendationOptionId} actual=${ev?.recommendation?.optionId}`,
        );
      }
      const actualUnv = (ev?.unverified ?? []).map((u) => ({
        text: u.text,
        optionId: u.optionId ?? null,
        field: u.field ?? null,
        origin: u.origin,
        code: u.code ?? null,
      }));
      if (JSON.stringify(actualUnv) !== JSON.stringify(c.expected.unverified)) {
        failures.push(`${c.id}: unverified mismatch actual=${JSON.stringify(actualUnv)}`);
      }
    }
    expect(failures).toEqual([]);
  });

  it("06-optionless-form: rejects recommendations with option_mismatch and blocks smuggled options", () => {
    const fx = loadFixture<{
      readonly cases: readonly {
        readonly id: string;
        readonly input: Record<string, unknown>;
        readonly expected: {
          readonly optionsCount: number;
          readonly blockImpactTexts: readonly string[];
          readonly hasRecommendation: boolean;
          readonly unverified: readonly {
            readonly text: string;
            readonly optionId: string | null;
            readonly field: string | null;
            readonly origin: string;
            readonly code: string | null;
          }[];
        };
      }[];
    }>("06-optionless-form.json");

    const failures: string[] = [];
    for (const c of fx.cases) {
      const block = normalizeServerGenUiBlock(c.input) as GenUiFormBlock;
      const ev = block.decisionEvidence;
      const itemsLen =
        (block as unknown as { readonly items?: readonly unknown[] }).items?.length ?? 0;
      if (itemsLen !== c.expected.optionsCount) {
        failures.push(
          `${c.id}: optionsCount expected=${c.expected.optionsCount} actual=${itemsLen}`,
        );
      }
      const impactTexts = (block.blockClaims?.impact ?? []).map((x) => x.text);
      if (JSON.stringify(impactTexts) !== JSON.stringify(c.expected.blockImpactTexts)) {
        failures.push(
          `${c.id}: blockImpactTexts expected=${JSON.stringify(c.expected.blockImpactTexts)} actual=${JSON.stringify(impactTexts)}`,
        );
      }
      if ((ev?.recommendation !== undefined) !== c.expected.hasRecommendation) {
        failures.push(`${c.id}: hasRecommendation expected=${c.expected.hasRecommendation}`);
      }
      const actualUnv = (ev?.unverified ?? []).map((u) => ({
        text: u.text,
        optionId: u.optionId ?? null,
        field: u.field ?? null,
        origin: u.origin,
        code: u.code ?? null,
      }));
      if (JSON.stringify(actualUnv) !== JSON.stringify(c.expected.unverified)) {
        failures.push(
          `${c.id}: unverified expected=${JSON.stringify(c.expected.unverified)} actual=${JSON.stringify(actualUnv)}`,
        );
      }
    }
    expect(failures).toEqual([]);
  });

  it("07-malformed-line-end-and-envelope: rejects bad paths/lineEnd and classifies evidenceJson envelopes", () => {
    const fx = loadFixture<{
      readonly pathCases: readonly {
        readonly id: string;
        readonly path: string;
        readonly valid: boolean;
      }[];
      readonly lineEndCases: readonly {
        readonly id: string;
        readonly claim: Record<string, unknown>;
        readonly expectedKept: boolean;
        readonly expectedUnverifiedCode: string | null;
      }[];
      readonly evidenceEnvelopeCases: readonly {
        readonly id: string;
        readonly evidenceJson: string | null;
        readonly expectedState: string;
        readonly expectedMissingNotice: string | null;
      }[];
    }>("07-malformed-line-end-and-envelope.json");

    const failures: string[] = [];
    for (const p of fx.pathCases) {
      const actual = validateFileLinePath(p.path) !== null;
      if (actual !== p.valid) {
        failures.push(`path ${p.id}: expected=${p.valid} actual=${actual}`);
      }
    }
    for (const l of fx.lineEndCases) {
      const parsed = parseRoomOwnerCardDecision({
        optionsJson: JSON.stringify([
          {
            optionId: "opt-1",
            actionKind: "save_research_artifact",
            label: "저장",
            impact: [l.claim],
          },
        ]),
        evidenceJson: "{}",
      });
      const kept = (parsed.options[0]?.claims.impact.length ?? 0) > 0;
      const code = parsed.evidence.unverified[0]?.code ?? null;
      if (kept !== l.expectedKept || code !== l.expectedUnverifiedCode) {
        failures.push(
          `lineEnd ${l.id}: kept expected=${l.expectedKept} actual=${kept}, code expected=${l.expectedUnverifiedCode} actual=${code}`,
        );
      }
    }
    const baseOpts = JSON.stringify([
      { optionId: "opt-1", actionKind: "save_research_artifact", label: "저장" },
    ]);
    for (const e of fx.evidenceEnvelopeCases) {
      const parsed = parseRoomOwnerCardDecision({
        optionsJson: baseOpts,
        evidenceJson: e.evidenceJson,
      });
      if (parsed.evidenceState !== e.expectedState) {
        failures.push(
          `envelope ${e.id}: expected=${e.expectedState} actual=${parsed.evidenceState}`,
        );
      }
      const view = render(
        createElement(DecisionRoomCardEvidence, {
          cardId: `env-${e.id}`,
          decision: parsed,
        }),
      );
      const notice =
        view.container.querySelector(`[data-testid="room-owner-card-missing-evidence-env-${e.id}"]`)
          ?.textContent ?? null;
      view.unmount();
      if (notice !== e.expectedMissingNotice) {
        failures.push(
          `envelope ${e.id}: missingNotice expected=${e.expectedMissingNotice} actual=${notice}`,
        );
      }
    }
    expect(failures).toEqual([]);
  });
});
