import { describe, expect, it } from "vitest";
import { useLayoutStore } from "@/stores/layout";

describe("web terminal UI removal", () => {
  it("migrates the legacy default once without overwriting a new user resize", async () => {
    const { migrate, merge } = useLayoutStore.persist.getOptions();
    const current = useLayoutStore.getState();
    const fromDefault = await migrate?.({ rightWidth: 460 }, 1);
    expect(merge?.(fromDefault, current)?.rightWidth).toBeNull();
    expect(merge?.(await migrate?.({ rightWidth: 411 }, 1), current)?.rightWidth).toBe(411);
    expect(merge?.({ rightWidth: 460 }, current)?.rightWidth).toBe(460);
    expect(merge?.({ rightWidth: Number.NaN }, current)?.rightWidth).toBeNull();
    const legacy = await migrate?.({ sidebarWidth: 268, sidebarCollapsed: true }, 0);
    expect(merge?.(legacy, current)).toMatchObject({ sidebarWidth: null, sidebarCollapsed: true });
    expect(merge?.(await migrate?.({ sidebarWidth: 313 }, 0), current)?.sidebarWidth).toBe(313);
    expect(merge?.({ sidebarWidth: 268 }, current)?.sidebarWidth).toBe(268);
    expect(merge?.({ sidebarWidth: 0 }, current)?.sidebarWidth).toBeNull();
  });
});
