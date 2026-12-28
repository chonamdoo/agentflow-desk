import { describe, expect, it } from "vitest";
import {
  AF_BUILTIN_COMPOSITION_IDS,
  AF_BUILTIN_COMPOSITION_SEEDS,
  AfCompositionIdParam,
  AfCompositionItem,
  AfCompositionKitStatus,
  AfCustomCompositionId,
  isBuiltinAfCompositionId,
} from "../src/af-compositions";

describe("af-compositions contracts", () => {
  it("validates custom composition IDs and rejects built-ins, traversal, flags, and uppercase", () => {
    expect(AfCustomCompositionId.parse("two-phase")).toBe("two-phase");
    expect(AfCustomCompositionId.parse("a1-flow-2")).toBe("a1-flow-2");
    for (const builtin of AF_BUILTIN_COMPOSITION_IDS) {
      expect(isBuiltinAfCompositionId(builtin)).toBe(true);
      expect(AfCompositionIdParam.safeParse(builtin).success).toBe(true);
      expect(AfCustomCompositionId.safeParse(builtin).success).toBe(false);
    }
    expect(isBuiltinAfCompositionId("two-phase")).toBe(false);
    for (const bad of [
      "",
      "-flag",
      "../escape",
      "dir/sub",
      "dir\\sub",
      "TwoPhase",
      "my_flow",
      "two-phase.yaml",
      "two-phase@1",
      "a".repeat(65),
    ]) {
      expect(AfCustomCompositionId.safeParse(bad).success).toBe(false);
      expect(AfCompositionIdParam.safeParse(bad).success).toBe(false);
    }
  });

  it("exposes optional afdesk/12 kit flag and non-cloneable report seeds with doc_gates cloneYaml", () => {
    expect(
      AfCompositionKitStatus.parse({
        version: "2.0.0",
        capabilities: ["afdesk/5"],
        supportsCustomWorkflows: true,
        differsFromMachine: false,
      }).supportsCustomReportWorkflows,
    ).toBeUndefined();
    expect(
      AfCompositionKitStatus.parse({
        version: "2.0.0",
        capabilities: ["afdesk/5", "afdesk/12"],
        supportsCustomWorkflows: true,
        supportsCustomReportWorkflows: true,
        differsFromMachine: false,
      }).supportsCustomReportWorkflows,
    ).toBe(true);

    const figureOut = AF_BUILTIN_COMPOSITION_SEEDS.find((s) => s.id === "figure-out");
    const docStage1 = AF_BUILTIN_COMPOSITION_SEEDS.find((s) => s.id === "doc-stage1");
    expect(figureOut?.cloneable).toBe(false);
    expect(figureOut?.cloneYaml).toBeUndefined();
    expect(docStage1?.cloneable).toBe(false);
    expect(docStage1?.yaml).not.toContain("doc_gates");
    expect(docStage1?.cloneYaml).toContain(
      "findings: {kind: findings, phase: verifying, doc_gates: true}",
    );

    const parsed = AfCompositionItem.parse({
      id: "doc-stage1",
      selector: "doc-stage1",
      source: "builtin",
      readOnly: true,
      cloneable: false,
      label: "문서 작성",
      summary: "요약",
      disposition: "report",
      relPath: null,
      yaml: docStage1?.yaml ?? null,
      cloneYaml: docStage1?.cloneYaml,
      sha256: "a".repeat(64),
      valid: true,
      errors: [],
    });
    expect(parsed.cloneYaml).toContain("doc_gates: true");
  });
});
