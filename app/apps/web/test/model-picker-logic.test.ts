import type { ProviderInfo } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { chooseModel, effectiveEffort } from "@/components/composer/model-picker/logic";
import { providers } from "@/lib/api/mock/fixtures/world";

const claude = providers.find((p) => p.id === "claude") as ProviderInfo;
const model = (p: ProviderInfo, id: string) => {
  const m = p.models.find((x) => x.id === id);
  if (!m) throw new Error(`no model ${id}`);
  return m;
};

describe("effort rules", () => {
  it("resolves the effort that will run", () => {
    expect(effectiveEffort(["low", "medium", "high"], null, "medium")).toBe("medium");
    expect(effectiveEffort(["low", "medium", "high"], "xhigh", "low")).toBe("low");
    expect(effectiveEffort(["low", "medium", "high"], null)).toBe("medium");
    expect(effectiveEffort([], "high", "high")).toBeNull();
  });
});

describe("chooseModel", () => {
  it("clamps to the new model's default when the effort is not supported", () => {
    const next = chooseModel(
      { provider: "claude", model: "opus", effort: "max" },
      claude,
      model(claude, "sonnet"),
    );
    expect(next.effort).toBe("medium");
  });
});
