import { describe, expect, it } from "vitest";
import { PROVIDER_NAMES, resolveProviderDisplayName } from "@/components/usage/format";
import { colorSlots, SERIES_COLORS } from "@/components/usage/palette";

describe("dynamic usage provider display names and palette slots", () => {
  it("resolves display names from server descriptors without hardcoded registered ids", () => {
    expect(Object.hasOwn(PROVIDER_NAMES, "claude")).toBe(false);
    expect(Object.hasOwn(PROVIDER_NAMES, "codex")).toBe(false);
    expect(Object.hasOwn(PROVIDER_NAMES, "agy")).toBe(false);

    const descriptors = [
      { id: "future-provider-x", displayName: "Future X" },
      { id: "aurora", displayName: "Aurora CLI" },
    ];
    expect(resolveProviderDisplayName("future-provider-x", descriptors)).toBe("Future X");
    expect(resolveProviderDisplayName("aurora", descriptors)).toBe("Aurora CLI");
    expect(resolveProviderDisplayName("unlisted-cli", descriptors)).toBe("unlisted-cli");
    expect(resolveProviderDisplayName("opencode", descriptors)).toBe("OpenCode");
    expect(resolveProviderDisplayName("toString", descriptors)).toBe("toString");
  });

  it("assigns deterministic collision-free slots independent of provider order", () => {
    const first = colorSlots(["alpha", "zephyr", "beta", "future-provider-x"], { stable: true });
    const reversed = colorSlots(["future-provider-x", "beta", "zephyr", "alpha"], {
      stable: true,
    });
    expect(Object.fromEntries(first)).toEqual(Object.fromEntries(reversed));
    expect(new Set(first.values()).size).toBe(4);
    for (const slot of first.values()) {
      expect(slot).toBeGreaterThanOrEqual(0);
      expect(slot).toBeLessThan(SERIES_COLORS.length);
    }
  });

  it("skips __other and caps stable provider slots at the eight validated palette colors", () => {
    const keys = ["__other", "p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "p9", "p10"];
    const slots = colorSlots(keys, { stable: true });
    expect(slots.has("__other")).toBe(false);
    expect(slots.size).toBe(SERIES_COLORS.length);
    expect(slots.has("p9")).toBe(false);
    expect(slots.has("p10")).toBe(false);
    expect(new Set(slots.values()).size).toBe(SERIES_COLORS.length);
  });

  it("keeps sequential palette order for non-provider dimensions", () => {
    const slots = colorSlots(["__other", "m1", "m2", "m3"]);
    expect(slots.has("__other")).toBe(false);
    expect(slots.get("m1")).toBe(0);
    expect(slots.get("m2")).toBe(1);
    expect(slots.get("m3")).toBe(2);
  });
});
