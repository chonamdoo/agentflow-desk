import { describe, expect, it } from "vitest";
import {
  getHarnessEntry,
  HARNESS_MAPPINGS,
  isLocalEndpointHarness,
  isSpawnableHarness,
  resolveHarnessForProviderId,
  resolveProviderIdForHarness,
} from "../src/harness-map";

describe("harness-map", () => {
  it("resolves every bot harness id to its provider registry id", () => {
    expect(resolveProviderIdForHarness("claude-code")).toBe("claude");
    expect(resolveProviderIdForHarness("codex")).toBe("codex");
    expect(resolveProviderIdForHarness("gemini")).toBeUndefined();
    expect(resolveProviderIdForHarness("grok")).toBe("grok");
    expect(resolveProviderIdForHarness("cursor")).toBe("cursor");
    expect(resolveProviderIdForHarness("agy")).toBe("agy");
    expect(resolveProviderIdForHarness("acp")).toBe("generic-acp");
    expect(resolveProviderIdForHarness("ollama")).toBeUndefined();
    expect(resolveProviderIdForHarness("lmstudio")).toBeUndefined();
  });

  it("resolves legacy test harness ids and provider registry ids", () => {
    expect(resolveProviderIdForHarness("claude_cli")).toBe("claude");
    expect(resolveProviderIdForHarness("codex_cli")).toBe("codex");
    expect(resolveProviderIdForHarness("gemini_cli")).toBeUndefined();
    expect(resolveProviderIdForHarness("claude")).toBe("claude");
    expect(resolveProviderIdForHarness("opencode")).toBe("opencode");
    expect(resolveProviderIdForHarness("generic-acp")).toBe("generic-acp");
  });

  it("resolves provider registry ids back to canonical harness ids", () => {
    expect(resolveHarnessForProviderId("claude")).toBe("claude-code");
    expect(resolveHarnessForProviderId("codex")).toBe("codex");
    expect(resolveHarnessForProviderId("gemini")).toBeUndefined();
    expect(resolveHarnessForProviderId("grok")).toBe("grok");
    expect(resolveHarnessForProviderId("cursor")).toBe("cursor");
    expect(resolveHarnessForProviderId("agy")).toBe("agy");
    expect(resolveHarnessForProviderId("opencode")).toBe("opencode");
    expect(resolveHarnessForProviderId("generic-acp")).toBe("acp");
    expect(resolveHarnessForProviderId("ollama")).toBeUndefined();
    expect(resolveHarnessForProviderId("lmstudio")).toBeUndefined();
  });

  it("separates ollama and lmstudio as non-spawnable harnesses and marks agy spawnable", () => {
    expect(isSpawnableHarness("ollama")).toBe(false);
    expect(isSpawnableHarness("lmstudio")).toBe(false);
    expect(isSpawnableHarness("gemini")).toBe(false);
    expect(isSpawnableHarness("agy")).toBe(true);
    expect(isLocalEndpointHarness("ollama")).toBe(true);
    expect(isLocalEndpointHarness("lmstudio")).toBe(true);
    expect(isLocalEndpointHarness("agy")).toBe(false);
    expect(getHarnessEntry("agy")).toMatchObject({ kind: "provider", spawnable: true });

    for (const harness of [
      "claude-code",
      "claude_cli",
      "claude",
      "codex",
      "codex_cli",
      "agy",
      "grok",
      "cursor",
      "opencode",
      "acp",
      "generic-acp",
    ]) {
      expect(isSpawnableHarness(harness)).toBe(true);
      expect(isLocalEndpointHarness(harness)).toBe(false);
    }
  });

  it("normalizes casing and whitespace and rejects unknown or empty identifiers", () => {
    expect(resolveProviderIdForHarness("  CLAUDE-CODE ")).toBe("claude");
    expect(resolveProviderIdForHarness("  AGY\t")).toBe("agy");
    expect(resolveHarnessForProviderId(" GENERIC-ACP ")).toBe("acp");
    expect(isSpawnableHarness("  OLLAMA ")).toBe(false);
    expect(isLocalEndpointHarness(" LMStudio ")).toBe(true);

    expect(resolveProviderIdForHarness("")).toBeUndefined();
    expect(resolveProviderIdForHarness("   ")).toBeUndefined();
    expect(resolveProviderIdForHarness("unknown-agent")).toBeUndefined();
    expect(resolveHarnessForProviderId("")).toBeUndefined();
    expect(resolveHarnessForProviderId("unknown-provider")).toBeUndefined();
    expect(isSpawnableHarness("")).toBe(false);
    expect(isSpawnableHarness("unknown-agent")).toBe(false);
    expect(getHarnessEntry("unknown-agent")).toBeUndefined();
  });

  it("maintains lossless round-trip consistency across all provider mappings", () => {
    for (const entry of HARNESS_MAPPINGS) {
      if (!entry.providerId) {
        expect(entry.spawnable).toBe(false);
        expect(entry.kind).toBe("local_endpoint");
        continue;
      }
      const harness = resolveHarnessForProviderId(entry.providerId);
      expect(harness).toBe(entry.harness);
      expect(resolveProviderIdForHarness(harness ?? "")).toBe(entry.providerId);
      for (const alias of entry.aliases) {
        expect(resolveProviderIdForHarness(alias)).toBe(entry.providerId);
      }
    }
  });
});
