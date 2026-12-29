import type { ProviderInfo } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import {
  chooseModel,
  clampServiceTier,
  effectiveEffort,
  speedTierLabel,
  speedTiers,
} from "@/components/composer/model-picker/logic";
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

  it("resets unsupported serviceTier on model switch and keeps supported tier", () => {
    const provider: ProviderInfo = {
      id: "brand-x",
      displayName: "Brand X",
      capabilities: {
        resume: false,
        steer: false,
        interrupt: false,
        approvals: false,
        userQuestions: false,
        subagents: false,
        rollback: false,
        fork: false,
        images: false,
        planMode: false,
        reasoningEffort: true,
        mcp: false,
        skills: false,
      },
      models: [
        {
          id: "ultra-model",
          label: "Ultra",
          efforts: ["medium", "high"],
          defaultEffort: "medium",
          serviceTiers: [
            { id: "fast", label: "Fast", description: "2x" },
            { id: "ultrafast", label: "Ultrafast", description: "Fastest" },
          ],
        },
        {
          id: "fast-only",
          label: "Fast Only",
          efforts: ["medium"],
          defaultEffort: "medium",
          serviceTiers: [{ id: "fast", label: "Fast" }],
        },
        {
          id: "plain-model",
          label: "Plain",
          efforts: ["medium"],
          defaultEffort: "medium",
          serviceTiers: [],
        },
      ],
    };

    const ultra = provider.models[0] as ProviderInfo["models"][number];
    const fastOnly = provider.models[1] as ProviderInfo["models"][number];
    const plain = provider.models[2] as ProviderInfo["models"][number];

    expect(speedTiers(plain)).toEqual([]);
    expect(clampServiceTier(speedTiers(ultra), "ultrafast")).toBe("ultrafast");
    expect(clampServiceTier(speedTiers(fastOnly), "ultrafast")).toBeNull();
    expect(clampServiceTier(speedTiers(fastOnly), "standard")).toBeNull();
    expect(speedTierLabel("standard", speedTiers(ultra), "ko")).toBe("보통");
    expect(speedTierLabel("fast", speedTiers(ultra), "ko")).toBe("빠름");
    expect(speedTierLabel("ultrafast", speedTiers(ultra), "ko")).toBe("초고속");
    expect(speedTierLabel("turbo", [{ id: "turbo", label: "터보" }], "ko")).toBe("터보");

    expect(
      chooseModel(
        { provider: "brand-x", model: "ultra-model", effort: "high", serviceTier: "fast" },
        provider,
        fastOnly,
      ).serviceTier,
    ).toBe("fast");
    expect(
      chooseModel(
        { provider: "brand-x", model: "ultra-model", effort: "high", serviceTier: "ultrafast" },
        provider,
        fastOnly,
      ).serviceTier,
    ).toBeNull();
    expect(
      chooseModel(
        { provider: "brand-x", model: "ultra-model", effort: "high", serviceTier: "fast" },
        provider,
        plain,
      ).serviceTier,
    ).toBeNull();
  });

  it("preserves accountId on same-provider or alias switch and clears it across providers", () => {
    const agy: ProviderInfo = {
      id: "agy",
      displayName: "Antigravity",
      capabilities: {
        resume: false,
        steer: false,
        interrupt: false,
        approvals: false,
        userQuestions: false,
        subagents: false,
        rollback: false,
        fork: false,
        images: false,
        planMode: false,
        reasoningEffort: true,
        mcp: false,
        skills: false,
      },
      models: [
        { id: "m1", label: "Model One", efforts: ["medium"], defaultEffort: "medium" },
        { id: "m2", label: "Model Two", efforts: ["high"], defaultEffort: "high" },
      ],
    };
    const m2 = agy.models[1] as ProviderInfo["models"][number];
    const sameCase = chooseModel(
      { provider: " AGY ", accountId: "acc-1", model: "m1", effort: null },
      agy,
      m2,
    );
    expect(sameCase.accountId).toBe("acc-1");
    const same = chooseModel(
      { provider: "antigravity", accountId: "acc-2", model: "m1", effort: null },
      agy,
      m2,
      (id) => (id.trim().toLowerCase() === "antigravity" ? "agy" : id.trim().toLowerCase()),
    );
    expect(same.accountId).toBe("acc-2");
    const switched = chooseModel(same, claude, model(claude, "sonnet"));
    expect(switched.accountId).toBeUndefined();
  });
});
