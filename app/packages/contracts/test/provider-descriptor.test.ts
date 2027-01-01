import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import { ModelInfo, ProviderInfo, SnapshotProviderDescriptor } from "../src";

const golden = JSON.parse(
  readFileSync(
    new URL(
      "../../../../server-rs/crates/af-desk-server/tests/fixtures/snapshot_providers.golden.json",
      import.meta.url,
    ),
    "utf8",
  ),
) as { providers: Record<string, unknown>[] };

describe("provider descriptors sent by the server", () => {
  it("accepts every server field for known providers and one never seen before", () => {
    const [first] = golden.providers;
    const unseen = { ...first, id: "never-seen", displayName: "Never Seen", aliases: [] };
    for (const sent of [...golden.providers, unseen]) {
      const parsed = SnapshotProviderDescriptor.parse(sent);
      expect(parsed).toEqual(sent);
      expect(parsed.displayName).toBe(sent.displayName);
    }
  });

  it("ignores unknown model fields and accepts a model without a known context window", () => {
    const model = { id: "m", label: "M", family: "f", visualDecision: false };
    expect(ModelInfo.parse(model)).toEqual({ id: "m", label: "M", efforts: [] });
    expect(ModelInfo.safeParse({ ...model, contextWindow: null }).success).toBe(false);
  });

  it("skips one unreadable model and keeps the provider and its other models", () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const parsed = ProviderInfo.parse({
      ...golden.providers[0],
      models: [{ id: "no-label" }, null, { id: "m", label: "M" }],
    });
    expect(parsed.models).toEqual([{ id: "m", label: "M", efforts: [] }]);
    expect(logged).toHaveBeenCalledTimes(2);
    expect(logged.mock.calls[0]?.[1]).toMatchObject({ id: "no-label" });
    logged.mockRestore();
  });
});
