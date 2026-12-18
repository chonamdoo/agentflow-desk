import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { cleanup, fireEvent, render } from "@testing-library/react";
import { compile } from "tailwindcss";
import { afterEach, describe, expect, it } from "vitest";
import {
  AF_BTN_ACTION,
  AF_BTN_DANGER,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  ToneBadge,
} from "@/components/bots/bot-design-tokens";
import { SettingRow, SettingsSection } from "@/components/settings/settings-ui";
import { HookBatchRow, HookRow } from "@/components/thread/work/hook-row";
import { DsApprovalCard } from "@/components/ui/approval-card";
import { ReadOnlyDelegationLink } from "@/components/ui/authority";
import { CoreChoiceSurface } from "@/components/ui/core-choice-surface";
import {
  CommentPolicyCard,
  DecisionCardHeader,
  DecisionOptionClaimsSection,
  DecisionUnverifiedSection,
} from "@/components/ui/decision-card";
import { EmptyView, RowSkeleton } from "@/components/ui/empty";
import { GenUiSurface } from "@/components/ui/genui";
import { ContainmentGradeBanner, GlobalHaltControl, HoldControls } from "@/components/ui/halt";
import type { HookRun } from "@/lib/transcript/timeline";

const WEB_ROOT = resolve(import.meta.dirname, "..");

const MIGRATED_FILES = [
  "src/components/ui/genui.tsx",
  "src/components/ui/core-choice-surface.tsx",
  "src/components/ui/decision-card.tsx",
  "src/components/ui/approval-card.tsx",
  "src/components/ui/halt.tsx",
  "src/components/ui/authority.tsx",
  "src/components/ui/empty.tsx",
  "src/components/bots/bot-design-tokens.tsx",
  "src/components/settings/failover-chain-editor.tsx",
  "src/components/settings/provider-accounts.tsx",
  "src/components/settings/sections-core.tsx",
  "src/components/settings/settings-ui.tsx",
  "src/components/thread/work/hook-row.tsx",
  "src/components/thread/work/work-group.tsx",
] as const;

const NINE_STEP_NUMS = new Set(["1", "2", "3", "4", "5", "6", "8", "12", "18"]);
const STATIC_SPACING_RE =
  /(?<![a-zA-Z0-9_-])(?:(?:sm|md|lg|xl|2xl|hover|focus|pointer-coarse):)?(?:p|px|py|pt|pb|pl|pr|m|mx|my|mt|mb|ml|mr|gap|gap-x|gap-y|space-x|space-y)-([0-9]+)\b(?!\.)/g;
const VAR_SPACING_RE =
  /(?<![a-zA-Z0-9_-])(?:p|px|py|pt|pb|pl|pr|m|mx|my|mt|mb|ml|mr|gap|gap-x|gap-y|space-x|space-y)-\[var\(--s(?:[0-3]_5|[1-9])u\)\]/g;

afterEach(() => {
  cleanup();
});

describe("DS2 Web spacing SSOT reference migration", () => {
  it("migrates every 9-step static spacing class across all 14 target files and preserves non-grid editor padding", () => {
    let totalVarRefs = 0;
    const leftover: string[] = [];

    for (const relPath of MIGRATED_FILES) {
      const source = readFileSync(resolve(WEB_ROOT, relPath), "utf8");
      const varMatches = source.match(VAR_SPACING_RE) ?? [];
      totalVarRefs += varMatches.length;
      expect(varMatches.length, `${relPath} must consume --s*u CSS vars`).toBeGreaterThan(0);

      for (const match of source.matchAll(STATIC_SPACING_RE)) {
        const num = match[1];
        if (num && num !== "0" && NINE_STEP_NUMS.has(num)) {
          leftover.push(`${relPath}: ${match[0]}`);
        }
      }
    }

    expect(leftover).toEqual([]);
    expect(totalVarRefs).toBe(176);

    const editorSource = readFileSync(
      resolve(WEB_ROOT, "src/components/editor/code-editor.tsx"),
      "utf8",
    );
    expect(editorSource).toContain('padding: "14px 0"');
    expect(editorSource).toContain('padding: "0 18px"');
    expect(editorSource).toContain('padding: "0 6px 0 14px"');

    const settingsUiSource = readFileSync(
      resolve(WEB_ROOT, "src/components/settings/settings-ui.tsx"),
      "utf8",
    );
    expect(settingsUiSource).not.toContain("mb-7");
    expect(settingsUiSource).toContain('"set-g"');

    const indexCssSource = readFileSync(resolve(WEB_ROOT, "src/index.css"), "utf8");
    expect(indexCssSource).toContain(".set-g {\n    margin-bottom: var(--set-section-gap);\n  }");
    expect(indexCssSource).toContain(
      "--set-section-gap: calc(var(--s6u) + var(--s1u) + var(--shell-stroke));",
    );
    expect(indexCssSource).toContain("--set-section-gap: var(--s6u);");
  });

  it("compiles all migrated var(--s*u) utilities to direct CSS variable references", async () => {
    const candidates = new Set<string>();
    for (const relPath of MIGRATED_FILES) {
      const source = readFileSync(resolve(WEB_ROOT, relPath), "utf8");
      for (const token of source.match(VAR_SPACING_RE) ?? []) {
        candidates.add(token);
      }
    }

    const tailwindEntry = resolve(WEB_ROOT, "node_modules/tailwindcss/index.css");
    const compiler = await compile('@import "tailwindcss";', {
      loadStylesheet: async () => ({
        path: tailwindEntry,
        base: resolve(WEB_ROOT, "node_modules/tailwindcss"),
        content: readFileSync(tailwindEntry, "utf8"),
      }),
    });
    const css = compiler.build([...candidates]);

    for (const token of candidates) {
      const varName = token.match(/--s(?:[0-3]_5|[1-9])u/)?.[0];
      expect(varName).toBeTruthy();
      expect(css).toContain(`var(${varName})`);
    }
    expect(css).toContain("padding: var(--s4u)");
    expect(css).toContain("padding: var(--s5u)");
    expect(css).toContain("padding-inline: var(--s3u)");
    expect(css).toContain("padding-block: var(--s2u)");
    expect(css).toContain("gap: var(--s3u)");
    expect(css).toContain("margin-left: var(--s6u)");
  });

  it("wires A2UI GenUiSurface, CoreChoiceSurface, and DecisionCard to --s*u variables without rounding half-steps", () => {
    const { container } = render(
      <div>
        <GenUiSurface
          agentName="에이전트"
          block={{
            kind: "form",
            id: "blk-form",
            title: "배포 폼",
            fields: [{ name: "env", label: "환경", defaultValue: "staging" }],
          }}
        />
        <GenUiSurface
          agentName="에이전트"
          block={{
            kind: "preview_card",
            id: "blk-preview",
            title: "프리뷰",
            description: "설명",
            url: "https://example.com",
          }}
        />
        <CoreChoiceSurface
          block={{
            title: "선택",
            options: [
              {
                id: "opt-a",
                title: "안 A",
                subtitle: "설명",
                impact: [
                  {
                    text: "범위",
                    evidence: [{ kind: "file_line", path: "src/app.tsx", line: 1 }],
                  },
                ],
              },
            ],
            unverified: [{ text: "미확인 항목", optionId: "opt-a", field: "impact" }],
          }}
          selectable
          pending={false}
          submitted={false}
          error={false}
          onConfirm={() => undefined}
        />
        <DecisionCardHeader
          showProvenance
          optionLabelsById={new Map([["opt-a", "안 A"]])}
          evidence={{
            recommendation: {
              optionId: "opt-a",
              reason: "근거 충족",
              evidence: [{ kind: "file_line", path: "src/app.tsx", line: 10 }],
            },
            unverified: [],
            unverifiedOverflow: 0,
          }}
        />
        <DecisionOptionClaimsSection
          className="pl-0"
          claims={{
            impact: [{ text: "영향", evidence: [] }],
            pros: [],
            cons: [],
          }}
        />
        <DecisionUnverifiedSection
          items={[{ text: "보류 항목" }]}
          overflow={0}
          optionLabelsById={new Map()}
        />
        <CommentPolicyCard
          report={{
            checked: true,
            violations: [
              {
                file: "src/a.ts",
                line: 4,
                kind: "explanatory_comment",
                rule: "no-comments",
                message: "comment",
              },
            ],
            totalCount: 1,
            truncated: false,
            partialContext: false,
          }}
        />
      </div>,
    );

    const form = container.querySelector('[data-slot="genui-form"]');
    expect(form?.className).toContain("gap-[var(--s3u)]");

    const previewBody = container.querySelector(
      '[data-slot="genui-preview-card"] > div:nth-child(2)',
    );
    expect(previewBody?.className).toContain("p-[var(--s3u)]");

    const choiceBtn = container.querySelector('[data-slot="genui-choice-item"] button');
    expect(choiceBtn?.className).toContain("px-[var(--s3u)]");
    expect(choiceBtn?.className).toContain("py-[var(--s2u)]");
    expect(choiceBtn?.className).toContain("gap-[var(--s2_5u)]");

    const unverified = container.querySelector('[data-slot="decision-unverified"]');
    expect(unverified?.className).toContain("pt-[var(--s2u)]");
    expect(unverified?.className).toContain("gap-1.5");

    const recCard = container.querySelector('[data-slot="decision-recommendation"]');
    expect(recCard?.className).toContain("p-2.5");
    expect(recCard?.className).toContain("gap-1.5");

    const claimsOverride = container.querySelector(".pl-0");
    expect(claimsOverride).not.toBeNull();
    expect(claimsOverride?.className).not.toContain("pl-[var(--s3u)]");

    const policyCard = container.querySelector('[data-testid="comment-policy-card"]');
    expect(policyCard?.className).toContain("p-2.5");
    expect(policyCard?.querySelector("ul")?.className).toContain("gap-[var(--s1u)]");
  });

  it("wires shared UI, bot design tokens, settings UI, and thread hook rows while preserving non-grid and touch boundaries", () => {
    const hookRun: HookRun = {
      kind: "hook_run",
      id: "hook-1",
      status: "failed",
      event: "PreToolUse",
      label: "lint",
      outcome: "failed",
      output: "lint failed",
      source: ".claude/settings.json",
      durationMs: 120,
    };

    const { container } = render(
      <div>
        <DsApprovalCard
          botName="배포 봇"
          meta="production"
          tool="deploy.apply"
          actionClass="write_scoped"
          target="staging"
          payloadSha256="abc123"
          policyEpoch={2}
          botProse="참고 설명"
        />
        <GlobalHaltControl active={false} />
        <GlobalHaltControl active />
        <HoldControls repoName="agentflow-desk" generation={1} />
        <ContainmentGradeBanner grade="D" containment="seatbelt" />
        <ReadOnlyDelegationLink href="https://example.com" />
        <EmptyView
          brandWatermark
          title="비어 있음"
          actions={<button type="button">시작</button>}
          suggestions={[{ prompt: "첫 작업", onSelect: () => undefined }]}
          suggestionsHint="도움말"
        />
        <RowSkeleton count={1} />
        <ToneBadge tone="done">완료</ToneBadge>
        <SettingsSection title="설정" description="설명">
          <SettingRow label="항목" help="도움말" stacked>
            <span>값</span>
          </SettingRow>
        </SettingsSection>
        <HookRow run={hookRun} warn />
        <HookBatchRow runs={[hookRun]} />
      </div>,
    );

    const approval = container.querySelector('[data-slot="ds-approval-card"]');
    expect(approval?.className).toContain("p-[var(--s4u)]");
    expect(approval?.querySelector("header")?.className).toContain("mb-[var(--s4u)]");
    expect(approval?.querySelector("header")?.className).toContain("gap-2.5");
    expect(approval?.querySelector("ul")?.className).toContain("mt-[var(--s4u)]");
    expect(approval?.querySelector("ul")?.className).toContain("gap-[var(--s3u)]");

    const halts = container.querySelectorAll('[data-slot="global-halt-control"]');
    expect(halts[0]?.className).toContain("gap-[var(--s4u)]");
    expect(halts[1]?.querySelector('[role="alert"]')?.className).toContain("p-[var(--s5u)]");

    const hold = container.querySelector('[data-slot="hold-controls"]');
    expect(hold?.className).toContain("p-[var(--s5u)]");

    const banner = container.querySelector('[data-slot="containment-grade-banner"]');
    expect(banner?.className).toContain("p-[var(--s3u)]");

    const delegation = container.querySelector('[data-slot="readonly-delegation-link"]');
    expect(delegation?.className).toContain("mt-[var(--s4u)]");

    const skeletonRow = container.querySelector('[data-slot="row-skeleton"] > div');
    expect(skeletonRow?.className).toContain("p-[var(--s3u)]");
    expect(skeletonRow?.className).toContain("gap-[var(--s3u)]");

    expect(AF_BTN_ACTION).toContain("px-[var(--s3u)]");
    expect(AF_BTN_SECONDARY).toContain("px-[var(--s3u)]");
    expect(AF_BTN_DANGER).toContain("px-[var(--s3u)]");
    expect(AF_BTN_ACTION).toContain("py-[var(--s1_5u)]");
    expect(AF_INPUT_CLASS).toContain("px-[var(--s2_5u)]");

    const section = container.querySelector("section.set-g");
    expect(section?.className).toContain("set-g");
    expect(section?.className).not.toContain("mb-7");
    const settingRow = section?.querySelector(".card > div");
    expect(settingRow?.className).toContain("gap-[var(--s3u)]");
    expect(settingRow?.className).toContain("sm:gap-[var(--s5u)]");
    expect(settingRow?.className).toContain("space-y-[var(--s3u)]");
    expect(settingRow?.className).toContain("px-[var(--s4u)]");
    expect(settingRow?.className).toContain("py-[var(--s3_5u)]");

    const hookButtons = container.querySelectorAll("button[aria-expanded]");
    expect(hookButtons[0]?.className).toContain("gap-[var(--s2u)]");
    expect(hookButtons[0]?.className).toContain("pointer-coarse:h-10");
    fireEvent.click(hookButtons[0] as HTMLElement);
    const hookOutput = container.querySelector(".font-mono.wrap-anywhere");
    expect(hookOutput?.className).toContain("ml-[var(--s6u)]");
    expect(hookOutput?.className).toContain("p-2.5");
  });
});
