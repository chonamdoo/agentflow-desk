import { describe, expect, it } from "vitest";
import { LspReadRequestSchema } from "../src/lsp";

describe("lsp contract", () => {
  it("accepts only read-only query operations", () => {
    const ok = LspReadRequestSchema.safeParse({
      language: "rust",
      worktreeRoot: "/w",
      operation: "definition",
      path: "src/lib.rs",
      line: 0,
      character: 3,
    });
    expect(ok.success).toBe(true);
    const write = LspReadRequestSchema.safeParse({
      language: "rust",
      worktreeRoot: "/w",
      operation: "rename",
    });
    expect(write.success).toBe(false);
    const unknownKey = LspReadRequestSchema.safeParse({
      language: "rust",
      worktreeRoot: "/w",
      operation: "hover",
      rawMethod: "workspace/applyEdit",
    });
    expect(unknownKey.success).toBe(false);
  });
});
