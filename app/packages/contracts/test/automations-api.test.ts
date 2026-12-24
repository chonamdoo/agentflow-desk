import { describe, expect, it } from "vitest";
import { AutomationFileFrontmatter, AutomationGuardsPatch } from "../src";

describe("automations API (§10)", () => {
  it("keeps guard patches sparse", () => {
    expect(AutomationGuardsPatch.parse({ maxPerDay: 2 })).toEqual({ maxPerDay: 2 });
    const fm = AutomationFileFrontmatter.parse({
      name: "Audit",
      trigger: { type: "cron", expression: "0 3 * * 1" },
      guards: { overlapPolicy: "queue" },
    });
    expect(fm).toMatchObject({
      action: "start_session",
      starter: false,
      guards: { overlapPolicy: "queue" },
    });
    expect(fm.guards).not.toHaveProperty("maxConcurrent");
  });
});
