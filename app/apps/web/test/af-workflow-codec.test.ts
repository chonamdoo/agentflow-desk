import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { AF_BUILTIN_COMPOSITION_SEEDS, PlannedWorkflow } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import {
  applyCollectorToStage,
  defaultStageForKind,
  explainStartRefusal,
  formatCompositionFinding,
  formatRouteKeyLabel,
  formatStageKindLabel,
  formatStartRefusal,
  parseAfWorkflowYaml,
  pickCycleCollectorTarget,
  serializeAfWorkflowYaml,
  suggestClonedCompositionId,
} from "@/components/af/af-workflow-codec";

describe("af-workflow-codec", () => {
  it("parses all 7 built-in v2 YAML seeds cleanly", () => {
    for (const seed of AF_BUILTIN_COMPOSITION_SEEDS) {
      const parsed = parseAfWorkflowYaml(seed.yaml);
      expect(parsed.ok, `Expected seed ${seed.id} to parse`).toBe(true);
      if (!parsed.ok) continue;
      expect(parsed.doc.id).toBe(seed.id);
      expect(parsed.doc.version).toBe(1);
      expect(parsed.doc.kind).toBe("graph");
      expect(parsed.doc.entry).toBe("spec");
      expect(parsed.doc.stages.length).toBe(seed.nodes.length);
      const serialized = serializeAfWorkflowYaml(parsed.doc);
      const reparsed = parseAfWorkflowYaml(serialized);
      expect(reparsed.ok).toBe(true);
      if (reparsed.ok) {
        expect(reparsed.doc.stages.map((s) => s.name)).toEqual(
          parsed.doc.stages.map((s) => s.name),
        );
      }
    }
  });

  it("parses block-style v2 YAML and preserves unknown stage parameters without writing model/effort", () => {
    const yaml = [
      "id: custom-two-phase",
      "version: 1",
      "kind: graph",
      "description: two phase test",
      "entry: spec",
      "model: forbidden-top-level",
      "effort: high",
      "nodes:",
      "  spec:",
      "    kind: spec",
      "    phase: spec_pending",
      "  work:",
      "    kind: agent_step",
      "    phase: executing",
      "    workspace: integration",
      "    prompt_ref: prompts/work.md",
      "    collector: true",
      "    rounds_max: 4",
      "    model: forbidden-node-model",
      "    effort: xhigh",
      "  done:",
      "    kind: done",
      "    disposition: pr",
      "routes:",
      "  spec:",
      "    baselined: work",
      "  work:",
      "    exited: done",
      "",
    ].join("\n");

    const parsed = parseAfWorkflowYaml(yaml);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;
    expect(parsed.doc.stages[1]?.collector).toBe(true);
    expect(parsed.doc.stages[1]?.roundsMax).toBe(4);
    expect(parsed.doc.stages[1]?.promptRef).toBe("prompts/work.md");
    expect(parsed.doc.stages[1]?.extraParams.workspace).toBe("integration");

    const out = serializeAfWorkflowYaml(parsed.doc);
    expect(out).not.toMatch(/\bmodel:/);
    expect(out).not.toMatch(/\beffort:/);
    expect(out).toContain("workspace: integration");
    expect(out).toContain("rounds_max: 4");
  });

  it("rejects YAML syntax errors and structural errors with line numbers", () => {
    const cases = [
      "id: bad\nnodes:\n  spec: {kind: spec\n",
      "id: bad\n\tnodes: {}\n",
      "id: bad\nversion: 2\nkind: graph\nnodes: {}\n",
      "id: bad\nversion: 1\nkind: linear\nnodes: {}\n",
      "- just a list\n",
      "id: bad\nnodes:\n  spec: {kind: spec, kind: plan}\n",
    ];
    for (const bad of cases) {
      const result = parseAfWorkflowYaml(bad);
      expect(result.ok).toBe(false);
    }
  });

  it("applies collector to cycle target for V07 findings and formats Korean labels", () => {
    const parsed = parseAfWorkflowYaml(
      [
        "id: cycle-flow",
        "version: 1",
        "kind: graph",
        "entry: work",
        "nodes:",
        "  work: {kind: agent_step, phase: executing}",
        "  verify: {kind: verify, phase: verifying}",
        "  done: {kind: done, disposition: pr}",
        "routes:",
        "  work: {exited: verify}",
        "  verify: {green: done, fail: work, error: '@blocked'}",
        "",
      ].join("\n"),
    );
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;

    const target = pickCycleCollectorTarget(parsed.doc, {
      code: "V07",
      path: "routes.verify.fail",
      message: "Forward cycle detected",
      cycle: ["work", "verify"],
    });
    expect(target).toBe("work");
    if (!target) throw new Error("expected target");
    const fixed = applyCollectorToStage(parsed.doc, target);
    expect(fixed.stages[0]?.collector).toBe(true);
    expect(fixed.stages[0]?.roundsMax).toBe("policy.review_rounds_max");

    expect(formatStageKindLabel("agent_step")).toBe("에이전트 작업");
    expect(formatStageKindLabel("review")).toBe("코드 리뷰");
    expect(formatRouteKeyLabel("request-changes")).toBe("수정 요청 시");
    expect(suggestClonedCompositionId("core-stage1", ["core-stage1", "custom-core-stage1"])).toBe(
      "custom-core-stage1-2",
    );

    const formattedFinding = formatCompositionFinding({
      code: "V07",
      path: "routes.verify.fail",
      message: "Forward cycle detected",
      cycle: ["work", "verify"],
    });
    expect(formattedFinding.isCycle).toBe(true);
    expect(formattedFinding.summary).toContain("반복 허용");

    const formattedRefusal = formatStartRefusal({
      code: "kit_too_old",
      exitCode: 78,
      message: "af: kit_too_old",
    });
    expect(formattedRefusal.actionKind).toBe("upgrade_kit");
    expect(formattedRefusal.title).toContain("프로젝트 엔진 업데이트");
  });

  it("preserves stored min_approvals values, keeps absent key unset, and defaults newly created review stages to 2", () => {
    const customThreeYaml = [
      "id: custom-review-three",
      "version: 1",
      "kind: graph",
      "entry: work",
      "nodes:",
      "  work: {kind: agent_step, phase: executing}",
      "  review: {kind: review, phase: verifying, scope: run, min_approvals: 3}",
      "  done: {kind: done, disposition: pr}",
      "routes:",
      "  work: {exited: review}",
      "  review: {approve: done, request-changes: work}",
      "",
    ].join("\n");

    const parsedThree = parseAfWorkflowYaml(customThreeYaml);
    expect(parsedThree.ok).toBe(true);
    if (!parsedThree.ok) return;

    const reviewStageThree = parsedThree.doc.stages.find((stage) => stage.name === "review");
    expect(reviewStageThree?.minApprovals).toBe(3);

    const serializedThree = serializeAfWorkflowYaml(parsedThree.doc);
    expect(serializedThree).toContain("min_approvals: 3");
    expect(serializedThree).not.toContain("min_approvals: 2");

    const absentYaml = [
      "id: custom-review-absent",
      "version: 1",
      "kind: graph",
      "entry: work",
      "nodes:",
      "  work: {kind: agent_step, phase: executing}",
      "  review: {kind: review, phase: verifying, scope: run}",
      "  done: {kind: done, disposition: pr}",
      "routes:",
      "  work: {exited: review}",
      "  review: {approve: done, request-changes: work}",
      "",
    ].join("\n");

    const parsedAbsent = parseAfWorkflowYaml(absentYaml);
    expect(parsedAbsent.ok).toBe(true);
    if (!parsedAbsent.ok) return;
    const reviewStageAbsent = parsedAbsent.doc.stages.find((stage) => stage.name === "review");
    expect(reviewStageAbsent?.minApprovals).toBeNull();

    const createdReview = defaultStageForKind(
      "review",
      parsedAbsent.doc.stages.map((stage) => stage.name),
    );
    expect(createdReview.minApprovals).toBe(2);
    const withNewReview = serializeAfWorkflowYaml({
      ...parsedAbsent.doc,
      stages: [...parsedAbsent.doc.stages, createdReview],
    });
    expect(withNewReview).toContain(`${createdReview.name}: {`);
    expect(withNewReview).toContain("min_approvals: 2");
  });

  it("matches every core start refusal fixture in design/fixtures/af-start-refusals.json", () => {
    const samples = JSON.parse(
      readFileSync(
        resolve(import.meta.dirname, "../../../../design/fixtures/af-start-refusals.json"),
        "utf8",
      ),
    ) as readonly {
      readonly name: string;
      readonly stdout: string;
      readonly shows: string | null;
    }[];
    expect(samples.length).toBeGreaterThanOrEqual(11);
    for (const sample of samples) {
      expect(explainStartRefusal(sample.stdout), sample.name).toBe(sample.shows);
    }
  });

  it("parses design/fixtures/pm-plan-workflow.json with PlannedWorkflow schema", () => {
    const raw = JSON.parse(
      readFileSync(
        resolve(import.meta.dirname, "../../../../design/fixtures/pm-plan-workflow.json"),
        "utf8",
      ),
    ) as unknown;
    const parsed = PlannedWorkflow.safeParse(raw);
    expect(parsed.success).toBe(true);
    if (parsed.success) {
      expect(parsed.data).toMatchObject({
        selector: ".agent-flow/compositions/ad-copy.yaml",
        label: "ad-copy",
        disposition: "pr",
      });
      expect(parsed.data.sha256).toHaveLength(64);
    }
  });
});
