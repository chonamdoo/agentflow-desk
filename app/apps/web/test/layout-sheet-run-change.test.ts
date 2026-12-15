import { beforeEach, describe, expect, it } from "vitest";
import { useLayoutStore } from "@/stores/layout";

describe("panel sheet across run changes", () => {
  beforeEach(() => {
    useLayoutStore.setState({
      activeRightSessionId: null,
      rightSheetOpen: false,
      childThread: null,
      sideChat: null,
    });
  });

  it("closes the sheet when the active run changes to another run", () => {
    const layout = useLayoutStore.getState();
    layout.setActiveRightSessionId("a");
    layout.openRightTab("details");
    expect(useLayoutStore.getState().rightSheetOpen).toBe(true);
    layout.setActiveRightSessionId("b");
    expect(useLayoutStore.getState().rightSheetOpen).toBe(false);
  });

  it("keeps the sheet when the first run becomes active", () => {
    const layout = useLayoutStore.getState();
    layout.openRightTab("details");
    layout.setActiveRightSessionId("a");
    expect(useLayoutStore.getState().rightSheetOpen).toBe(true);
  });

  it("keeps a child thread opened for the run being navigated to", () => {
    const layout = useLayoutStore.getState();
    layout.setActiveRightSessionId("a");
    layout.openChildThread("b", "thread-1");
    layout.setActiveRightSessionId("b");
    expect(useLayoutStore.getState().rightSheetOpen).toBe(true);
    expect(useLayoutStore.getState().rightTab).toBe("thread");
  });

  it("keeps a side chat opened for the run being navigated to", () => {
    const layout = useLayoutStore.getState();
    layout.setActiveRightSessionId("a");
    layout.openSideChat("b", "side-1");
    layout.setActiveRightSessionId("b");
    expect(useLayoutStore.getState().rightSheetOpen).toBe(true);
  });
});
