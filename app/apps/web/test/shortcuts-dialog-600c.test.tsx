import { cleanup, fireEvent, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ShortcutsDialog } from "@/components/shell/shortcuts";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  useUiStore.setState({ shortcutsOpen: false });
});

describe("600C ShortcutsDialog close button touch target", () => {
  it("renders a >=44px touch target close button (size-11 min-h-11 min-w-11) and closes cleanly", async () => {
    useUiStore.setState({ shortcutsOpen: true });
    renderWithClient(<ShortcutsDialog />);

    const closeBtn = await screen.findByTestId("shortcuts-dialog-close-btn");
    expect(closeBtn.className).toContain("min-h-11");
    expect(closeBtn.className).toContain("min-w-11");
    expect(closeBtn.className).toContain("size-11");

    fireEvent.click(closeBtn);
    expect(useUiStore.getState().shortcutsOpen).toBe(false);
  });
});
