import { describe, expect, it } from "vitest";
import { SHORTCUTS } from "@/lib/shortcuts";
import { useLayoutStore } from "@/stores/layout";

describe("web terminal UI removal", () => {
  it("removes terminal and tab4 shortcuts from the registry", () => {
    const ids = SHORTCUTS.map((s) => s.id as string);
    const combos = SHORTCUTS.map((s) => s.combo);
    expect(ids).not.toContain("terminal");
    expect(ids).not.toContain("tab4");
    expect(combos).not.toContain("mod+j");
    expect(combos).not.toContain("alt+4");
  });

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

  it("coerces legacy persisted terminal rightTab to diff and drops drawer fields", () => {
    const persistApi = useLayoutStore.persist;
    const options = persistApi.getOptions();
    const merged = options.merge?.(
      {
        rightTab: "terminal",
        drawerOpen: true,
        drawerHeight: 320,
        sidebarWidth: 300,
      },
      useLayoutStore.getState(),
    );
    expect(merged?.rightTab).toBe("diff");
    expect(merged?.sidebarWidth).toBe(300);
    expect("drawerOpen" in (merged ?? {})).toBe(false);
    expect("drawerHeight" in (merged ?? {})).toBe(false);

    const preserved = options.merge?.({ rightTab: "files" }, useLayoutStore.getState());
    expect(preserved?.rightTab).toBe("files");
  });
});
