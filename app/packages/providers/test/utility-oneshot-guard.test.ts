import { describe, expect, it } from "vitest";
import { ClaudeUtilityModel } from "../src/claude/one-shot";
import { CodexUtilityModel } from "../src/codex/one-shot";
import { OpenCodeUtilityModel } from "../src/opencode/one-shot";

describe("provider utilityModel fail-closed allowedMcpTools guard", () => {
  it("refuses non-empty allowedMcpTools across Claude, Codex, and OpenCode utility models", async () => {
    const fakeExe = () => ({ kind: "native" as const, path: "/nonexistent/provider" });
    const claude = new ClaudeUtilityModel(fakeExe);
    const codex = new CodexUtilityModel(fakeExe);
    const opencode = new OpenCodeUtilityModel(fakeExe);

    for (const model of [claude, codex, opencode]) {
      await expect(
        model.runOneShot({
          prompt: "use mcp",
          allowedMcpTools: ["docs.read"],
        }),
      ).rejects.toThrow(/capability_unavailable/);
    }
  });
});
