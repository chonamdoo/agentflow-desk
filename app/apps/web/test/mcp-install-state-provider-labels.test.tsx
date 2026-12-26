import { describe, expect, it } from "vitest";
import { MCP_PROVIDER_LABELS } from "@/components/mcp-marketplace/mcp-install-state";
import { providerDisplayName } from "@/lib/provider-choices";

describe("MCP_PROVIDER_LABELS dynamic resolution", () => {
  it("delegates labels to server provider descriptors including future providers", () => {
    const descriptors = [
      { id: "claude", displayName: "Claude" },
      { id: "codex", displayName: "Codex" },
      { id: "agy", displayName: "Antigravity" },
      { id: "future-provider-x", displayName: "Future X" },
    ];
    expect(MCP_PROVIDER_LABELS).toEqual({});
    expect(providerDisplayName(descriptors, "claude", MCP_PROVIDER_LABELS)).toBe("Claude");
    expect(providerDisplayName(descriptors, "future-provider-x", MCP_PROVIDER_LABELS)).toBe(
      "Future X",
    );
    expect(providerDisplayName(descriptors, "unknown-provider", MCP_PROVIDER_LABELS)).toBe(
      "unknown-provider",
    );
  });
});
