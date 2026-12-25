import type { ModelInfo, ProviderInfo } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { aliasFor, resolveModel, triggerText } from "@/components/composer/model-picker/logic";
import { providers } from "@/lib/api/mock/fixtures/world";

const fixture = providers.find((p) => p.id === "claude") as ProviderInfo;
const ALL = ["low", "medium", "high", "xhigh", "max"] as ModelInfo["efforts"];

/** Claude Code's list as its CLI reports it: aliases first, with the full id each one runs. */
const claude: ProviderInfo = {
  ...fixture,
  models: [
    {
      id: "default",
      resolvedId: "claude-opus-5-5",
      label: "Default (recommended)",
      description: "Opus 5.5 · Best for everyday, complex tasks",
      efforts: ALL,
      isDefault: true,
    },
    { id: "opus", resolvedId: "claude-opus-5-5", label: "Opus 5.5", efforts: ALL },
    { id: "fable", resolvedId: "claude-fable-5-2", label: "Fable 5.2", efforts: ALL },
    { id: "sonnet", resolvedId: "claude-sonnet-5-5", label: "Sonnet 5.5", efforts: ALL },
    { id: "haiku", resolvedId: "claude-haiku-5-5", label: "Haiku 5.5", efforts: [] },
    { id: "claude-fable-5-1", label: "Fable 5.1", efforts: ["low", "high"] },
  ],
};

/** The same list from a runner that doesn't report resolved ids. */

describe("full model ids and aliases", () => {
  it("matches a full id to the alias that runs it, never to the default entry", () => {
    const resolved = resolveModel(claude, "claude-opus-5-5");
    expect(resolved).toEqual({
      model: claude.models[1],
      followsDefault: false,
      missing: null,
    });
    expect(triggerText(claude, resolved)).toBe("Opus 5.5");
    expect(aliasFor(claude, "claude-fable-5-2")?.id).toBe("fable");
    // A model listed under its own id stays exact.
    expect(resolveModel(claude, "claude-fable-5-1").model?.id).toBe("claude-fable-5-1");
  });
});

/** A picker fed from the snapshot, like the composer's. */
