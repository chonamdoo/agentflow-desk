import { type FactoryItem, MAX_FACTORY_FIX_ATTEMPTS, MAX_REVIEW_ROUNDS } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { getBuiltinScenarioPack } from "../src/bots/scenarios/builtin-packs";
import {
  fixPrompt,
  REVIEW_CONVERGENCE_RULE,
  reReviewPrompt,
  reviewerPrompt,
} from "../src/services/factory/prompts";
import { reviseRoundsAllowed } from "../src/services/factory/rereview";
import { rolePrompt } from "../src/services/orchestration/prompts";
import { createFactoryEnv, type FactoryEnv } from "./support/factory-env";
import { APPROVE, factorySteps } from "./support/factory-steps";

const makeItem = (attempts: number): FactoryItem =>
  ({
    id: "i-conv",
    projectId: "p1",
    workKey: "issue:42",
    title: "Tighten validation",
    summary: "Validate input cleanly",
    source: "issue",
    area: null,
    acceptanceCriteria: ["Rejects invalid input"],
    score: null,
    stage: "verifying",
    type: "bug",
    classification: null,
    trust: "trusted",
    author: "octocat",
    admittedBy: null,
    investigation: null,
    specApproval: null,
    issue: { number: 42, url: "https://github.com/acme/app/issues/42" },
    pr: { number: 99, url: "https://github.com/acme/app/pull/99", state: "open" },
    builderSessionId: "b1",
    builderProvider: "claude",
    reviewerSessionId: "r1",
    reviewerProvider: "codex",
    reviewerNote: null,
    review: null,
    lessonsNote: null,
    followUps: [],
    spotCheck: null,
    checks: [],
    attempts,
    reason: null,
    failureKind: null,
    rebuiltFrom: null,
    note: null,
    mergeSha: null,
    mergePath: null,
    revertOf: null,
    triageRequestedAt: null,
    nudges: {},
    largeChange: null,
    sessionsArchivedAt: null,
    earlierSessionIds: [],
    sessionIds: ["b1", "r1"],
    itemBudgetSince: null,
    stepSince: null,
    createdAt: "2026-11-28T00:00:00.000Z",
    updatedAt: "2026-11-28T00:00:00.000Z",
    mergedAt: null,
    finishedAt: null,
  }) as FactoryItem;

describe("Anthropic 3-round code review convergence guardrail", () => {
  let env: FactoryEnv | undefined;
  afterEach(() => env?.close());

  it("includes REVIEW_CONVERGENCE_RULE in reviewerPrompt with bug-class, followUps, pre-existing, and cap rules", () => {
    const prompt = reviewerPrompt(makeItem(0), "Vision", null, "main", false);
    expect(prompt).toContain(REVIEW_CONVERGENCE_RULE);
    expect(prompt).toMatch(/max 3 review rounds/i);
    expect(prompt).toContain("BLOCKING");
    expect(prompt).toContain("file:line");
    expect(prompt).toContain("class of bug");
    expect(prompt).toContain("followUps");
    expect(prompt).toContain("Pre-existing");
    expect(prompt).toContain("step back and reconsider the approach");
  });

  it("makes reReviewPrompt diff-only on round 2 and enforces final stop at round 3", () => {
    const r2 = reReviewPrompt(makeItem(1));
    expect(r2).toContain("review round 2 of 3");
    expect(r2).toContain("diff-only re-review");
    expect(r2).not.toContain("final cap");

    const r3 = reReviewPrompt(makeItem(2));
    expect(r3).toContain("review round 3 of 3 (final cap)");
    expect(r3).toContain("diff-only re-review");
    expect(r3).toContain("step back and reconsider the approach");
    expect(r3).toContain("escalate to a human");

    const rOver = reReviewPrompt(makeItem(5));
    expect(rOver).toContain(
      `review round ${MAX_REVIEW_ROUNDS} of ${MAX_REVIEW_ROUNDS} (final cap)`,
    );
  });

  it("reminds the builder on the final revise round in fixPrompt", () => {
    const first = fixPrompt(makeItem(0), [
      {
        name: "review",
        state: "fail",
        detail: "Missing validation",
        escalate: false,
        at: "2026-11-28T00:00:00.000Z",
      },
    ]);
    expect(first).not.toContain("final revise round");

    const final = fixPrompt(makeItem(1), [
      {
        name: "review",
        state: "fail",
        detail: "Still missing",
        escalate: false,
        at: "2026-11-28T00:00:00.000Z",
      },
    ]);
    expect(final).toContain("final revise round");
    expect(final).toContain("entire class of bug");
  });

  it("clamps reviseRoundsAllowed to MAX_FACTORY_FIX_ATTEMPTS even with auto re-reviews", () => {
    const withAuto = makeItem(0);
    withAuto.nudges = {
      auto_rereview_sha1: "2026-11-28T00:00:00.000Z",
      auto_rereview_sha2: "2026-11-28T01:00:00.000Z",
    };
    expect(reviseRoundsAllowed(withAuto, 2)).toBe(MAX_FACTORY_FIX_ATTEMPTS);
    expect(reviseRoundsAllowed(withAuto, 0)).toBe(MAX_FACTORY_FIX_ATTEMPTS);
    expect(reviseRoundsAllowed(makeItem(0), 1)).toBe(1);
  });

  it("comments with the 3-round code review cap and step-back guidance when rounds are exhausted", async () => {
    env = createFactoryEnv();
    const { item, tick, enable, verifying, review } = factorySteps(() => env as FactoryEnv);
    await enable("software_factory");
    const { id, pr, builder } = await verifying();

    // Round 1 review requests changes -> revise round 1 (attempts = 1)
    review(id, { ...APPROVE, verdict: "request_changes", summary: "Fix path A" });
    await tick();
    expect(item(id)).toMatchObject({ stage: "building", attempts: 1 });

    // Round 2 review requests changes -> revise round 2 (attempts = 2)
    env.gh.push(pr, "revise-1", ["src/a.ts"]);
    await env.setStatus(builder, "idle");
    await tick();
    await tick();
    review(id, { ...APPROVE, verdict: "request_changes", summary: "Fix path B" });
    await tick();
    expect(item(id)).toMatchObject({ stage: "building", attempts: 2 });

    // Round 3 review still requests changes -> stops at cap, never starts round 4
    env.gh.push(pr, "revise-2", ["src/a.ts"]);
    await env.setStatus(builder, "idle");
    await tick();
    await tick();
    review(id, { ...APPROVE, verdict: "request_changes", summary: "Fundamental design issue" });
    await tick();
    expect(item(id)).toMatchObject({ stage: "failed", attempts: 2 });
    const comment = env.gh.comments.at(-1)?.body ?? "";
    expect(comment).toContain("3-round code review cap");
    expect(comment).toContain("step back and reconsider the approach");
  });

  it("enforces the 3-round cap in PM_PROMPT, ORCHESTRATOR_PROMPT, and coding_coordinator pack", () => {
    const pm = rolePrompt("pm");
    expect(pm).toContain("max 3 rounds");
    expect(pm).toContain("step back and reconsider the approach");

    const orch = rolePrompt("orchestrator");
    expect(orch).toContain("3-round code review convergence cap");
    expect(orch).toContain("step back and reconsider the approach");

    const coding = getBuiltinScenarioPack("coding_coordinator");
    expect(coding.instructionsMd).toContain("최대 3라운드");
    expect(coding.instructionsMd).toContain("4라운드를 시작하지 말고");
    expect(coding.instructionsMd).toContain("접근 방식을 다시 검토");
  });
});
