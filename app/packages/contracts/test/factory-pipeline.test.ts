import { describe, expect, it } from "vitest";
import {
  FactoryLimits,
  type Investigation,
  pipelineStep,
  type SpecApprovalState,
  specHeld,
} from "../src";
import { ts } from "./fixtures";

const base = {
  stage: "building",
  type: "bug" as const,
  investigation: null as Investigation | null,
  checks: [] as Array<{ state: string }>,
  review: null,
};
const reproduced: Investigation = {
  kind: "reproduction",
  outcome: "reproduced",
  summary: "Throws",
  details: null,
  testPath: "test/a.test.ts",
  at: ts,
};

describe("factory pipelines (§10.1)", () => {
  it("defaults to manual merging and no trusted authors besides the GitHub account", () => {
    const limits = FactoryLimits.parse({});
    expect(limits.autoMerge).toBe(false);
    expect(limits.trustedAuthors).toEqual([]);
    expect(FactoryLimits.parse({ trustedAuthors: ["@octocat"] }).trustedAuthors).toEqual([
      "octocat",
    ]);
  });

  it("keeps a feature at Analyze while its spec waits for a person or is revised", () => {
    const analyzed = { ...base, type: "feature" as const, investigation: reproduced };
    const at = (state: SpecApprovalState) => pipelineStep({ ...analyzed, specApproval: { state } });
    expect(at("pending")).toBe("analyze");
    expect(at("changes_requested")).toBe("analyze");
    expect(at("approved")).toBe("implement");
    expect(pipelineStep({ ...analyzed, specApproval: null })).toBe("implement");
    expect(specHeld({ specApproval: { state: "pending" } })).toBe(true);
    expect(specHeld({ specApproval: null })).toBe(false);
  });
});
