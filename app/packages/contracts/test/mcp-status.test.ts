import { describe, expect, it } from "vitest";
import { MCP_SERVER_ERROR_MAX, McpServerState, mcpServerError } from "../src";

describe("MCP server live state contracts", () => {
  it("keeps the first line of an error, secrets masked and clipped", () => {
    expect(mcpServerError("Connection refused\n  at connect (net.js:1)")).toBe(
      "Connection refused",
    );
    const leaked = mcpServerError(
      "401 from https://mcp.example.com with Authorization: Bearer sk-ant-abcdefghijklmnopqrstuvwxyz0123456789",
    );
    expect(leaked).not.toContain("sk-ant-abcdefghijklmnopqrstuvwxyz0123456789");
    const clipped = mcpServerError("x".repeat(1000));
    expect(clipped?.length).toBe(MCP_SERVER_ERROR_MAX);
    expect(McpServerState.parse({ name: "x", state: "failed", error: clipped }).error).toBe(
      clipped,
    );
    expect(mcpServerError("   ")).toBeUndefined();
    expect(mcpServerError(undefined)).toBeUndefined();
  });
});
