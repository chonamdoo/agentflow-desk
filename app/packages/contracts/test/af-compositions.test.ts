import { describe, expect, it } from "vitest";
import {
  AF_BUILTIN_COMPOSITION_IDS,
  AfCompositionIdParam,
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
});
