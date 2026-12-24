import { describe, expect, it } from "vitest";
import {
  AF_BUILTIN_COMPOSITION_IDS,
  AF_COMPOSITION_MAX_BYTES,
  AfCheckCompositionRequest,
  AfCheckCompositionResponse,
  AfCompositionDetailResponse,
  AfCompositionExpandedNode,
  AfCompositionIdParam,
  AfCompositionItem,
  AfCompositionListResponse,
  AfCustomCompositionId,
  AfDeleteCompositionResponse,
  AfSaveCompositionRequest,
  AfSaveCompositionResponse,
  isBuiltinAfCompositionId,
} from "../src/af-compositions";
import { utf8ByteLength } from "../src/tool-output";

function roundTrip<T>(schema: { parse: (v: unknown) => T }, value: T): T {
  return schema.parse(JSON.parse(JSON.stringify(value)));
}

const SAMPLE_SHA = "a".repeat(64);
const SAMPLE_EXPANDED_DIGEST = "b".repeat(64);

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

  it("enforces UTF-8 256 KiB bound and rejects null bytes or blank YAML", () => {
    expect(
      AfCheckCompositionRequest.safeParse({
        project: "proj-1",
        yaml: "id: demo\nversion: 1\n",
      }).success,
    ).toBe(true);
    expect(
      AfCheckCompositionRequest.safeParse({
        project: "proj-1",
        yaml: "   \n  ",
      }).success,
    ).toBe(false);
    expect(
      AfCheckCompositionRequest.safeParse({
        project: "proj-1",
        yaml: "id: demo\0",
      }).success,
    ).toBe(false);
    const exactLimit = "a".repeat(AF_COMPOSITION_MAX_BYTES);
    expect(utf8ByteLength(exactLimit)).toBe(AF_COMPOSITION_MAX_BYTES);
    expect(
      AfCheckCompositionRequest.safeParse({ project: "proj-1", yaml: exactLimit }).success,
    ).toBe(true);
    const overLimit = "가".repeat(Math.floor(AF_COMPOSITION_MAX_BYTES / 3) + 1);
    expect(utf8ByteLength(overLimit)).toBeGreaterThan(AF_COMPOSITION_MAX_BYTES);
    expect(
      AfCheckCompositionRequest.safeParse({ project: "proj-1", yaml: overLimit }).success,
    ).toBe(false);
  });

  it("round-trips list, detail, check, save, and delete payloads", () => {
    const check = roundTrip(AfCheckCompositionResponse, {
      ok: true,
      digest: SAMPLE_SHA,
      digestExpanded: SAMPLE_EXPANDED_DIGEST,
      fuelBound: 110,
      entry: "spec",
      graphId: "two-phase",
      version: 1,
      disposition: "pr",
      errors: [],
      nodes: [
        {
          name: "work",
          kind: "agent_step",
          phase: "executing",
          scope: "run",
          collector: true,
          roundsMax: 2,
          params: { workspace: "integration", prompt_ref: "prompts/work.md" },
        },
      ],
      edges: [
        {
          from: "work",
          key: "exited",
          to: "verify",
          edgeClass: "forward",
          collector: null,
          generated: false,
        },
      ],
    });
    expect(check.ok).toBe(true);
    expect(check.fuelBound).toBe(110);

    const item = roundTrip(AfCompositionItem, {
      id: "two-phase",
      selector: ".agent-flow/compositions/two-phase.yaml",
      source: "custom",
      readOnly: false,
      cloneable: true,
      label: "two-phase",
      summary: "Custom two-phase workflow",
      disposition: "pr",
      relPath: ".agent-flow/compositions/two-phase.yaml",
      yaml: "id: two-phase\nversion: 1\n",
      sha256: SAMPLE_SHA,
      valid: true,
      digestExpanded: SAMPLE_EXPANDED_DIGEST,
      fuelBound: 110,
      errors: [],
      nodesSummary: [{ name: "work", kind: "agent_step", collector: true }],
      hasActiveRun: false,
    });

    const list = roundTrip(AfCompositionListResponse, {
      project: "proj-1",
      kit: {
        version: "2.0.0-alpha.2",
        capabilities: ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5"],
        supportsCustomWorkflows: true,
        differsFromMachine: false,
      },
      hasLiveRuns: false,
      activeRunCount: 0,
      builtins: [],
      customs: [item],
    });
    expect(list.kit.supportsCustomWorkflows).toBe(true);

    const detail = roundTrip(AfCompositionDetailResponse, {
      project: "proj-1",
      kit: list.kit,
      hasLiveRuns: false,
      activeRunCount: 0,
      item,
    });
    expect(detail.item.id).toBe("two-phase");

    const saveReq = roundTrip(AfSaveCompositionRequest, {
      project: "proj-1",
      yaml: "id: two-phase\nversion: 1\n",
      expectedSha256: SAMPLE_SHA,
    });
    expect(saveReq.expectedSha256).toBe(SAMPLE_SHA);
    expect(
      AfSaveCompositionRequest.safeParse({
        project: "proj-1",
        yaml: "id: two-phase\n",
        expectedSha256: null,
      }).success,
    ).toBe(true);
    expect(
      AfSaveCompositionRequest.safeParse({
        project: "proj-1",
        yaml: "id: two-phase\n",
        expectedSha256: "not-a-sha",
      }).success,
    ).toBe(false);

    const saveRes = roundTrip(AfSaveCompositionResponse, {
      id: "two-phase",
      selector: ".agent-flow/compositions/two-phase.yaml",
      relPath: ".agent-flow/compositions/two-phase.yaml",
      sha256: SAMPLE_SHA,
      check,
    });
    expect(saveRes.sha256).toBe(SAMPLE_SHA);

    const delRes = roundTrip(AfDeleteCompositionResponse, {
      deleted: true,
      id: "two-phase",
      relPath: ".agent-flow/compositions/two-phase.yaml",
    });
    expect(delRes.deleted).toBe(true);
  });

  it("caps numeric roundsMax at 3 while preserving string policy keys", () => {
    const baseNode = {
      name: "work",
      kind: "agent_step",
      collector: true,
    };
    expect(AfCompositionExpandedNode.safeParse({ ...baseNode, roundsMax: 1 }).success).toBe(true);
    expect(AfCompositionExpandedNode.safeParse({ ...baseNode, roundsMax: 3 }).success).toBe(true);
    expect(
      AfCompositionExpandedNode.safeParse({ ...baseNode, roundsMax: "policy.review_rounds_max" })
        .success,
    ).toBe(true);
    expect(AfCompositionExpandedNode.safeParse({ ...baseNode, roundsMax: 0 }).success).toBe(false);
    expect(AfCompositionExpandedNode.safeParse({ ...baseNode, roundsMax: 4 }).success).toBe(false);
  });
});
