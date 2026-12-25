import { describe, expect, it } from "vitest";
import { AutonomyLevel } from "../src";

describe("permission levels (§11.2)", () => {
  it("adds read_only below the existing levels, keeping the old ones valid", () => {
    expect(AutonomyLevel.options).toEqual(["read_only", "supervised", "auto", "full"]);
    for (const level of AutonomyLevel.options) {
      expect(AutonomyLevel.parse(JSON.parse(JSON.stringify(level)))).toBe(level);
    }
    expect(AutonomyLevel.safeParse("readonly").success).toBe(false);
  });
});
