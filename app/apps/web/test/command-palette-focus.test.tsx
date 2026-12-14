import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { CommandPalette } from "@/components/shell/command-palette";
import { createMockClient } from "@/lib/api/mock";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

afterEach(() => {
  act(() => {
    useUiStore.setState({
      paletteOpen: false,
      paletteReturnFocus: null,
      addProjectOpen: false,
      shortcutsOpen: false,
    });
  });
});

function TriggerHarness() {
  const setPaletteOpen = useUiStore((s) => s.setPaletteOpen);
  return (
    <>
      <button
        type="button"
        data-testid="palette-trigger"
        onClick={(event) => setPaletteOpen(true, event.currentTarget)}
      >
        Open Search
      </button>
      <CommandPalette />
    </>
  );
}

describe("CommandPalette Escape focus restoration", () => {
  it("restores focus to composer textarea when closed with Escape", async () => {
    renderWithClient(
      <>
        <textarea aria-label="Composer draft" defaultValue="keep my draft" />
        <CommandPalette />
      </>,
      createMockClient(),
      { withRouter: true },
    );

    const textarea = (await screen.findByLabelText("Composer draft")) as HTMLTextAreaElement;
    textarea.focus();
    expect(document.activeElement).toBe(textarea);

    act(() => {
      useUiStore.getState().setPaletteOpen(true);
    });
    const dialog = await screen.findByRole("dialog");
    expect(dialog).toBeTruthy();

    fireEvent.keyDown(dialog, { key: "Escape" });

    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(document.activeElement).toBe(textarea);
    });
    expect(textarea.value).toBe("keep my draft");
  });

  it("restores focus to explicit trigger button when clicked and closed with Escape", async () => {
    renderWithClient(<TriggerHarness />, createMockClient(), { withRouter: true });
    const trigger = await screen.findByTestId("palette-trigger");
    fireEvent.click(trigger);

    const dialog = await screen.findByRole("dialog");
    expect(dialog).toBeTruthy();

    fireEvent.keyDown(dialog, { key: "Escape" });

    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(document.activeElement).toBe(trigger);
    });
  });

  it("does not steal focus back when a palette action is selected", async () => {
    renderWithClient(
      <>
        <textarea aria-label="Composer draft" defaultValue="active draft" />
        <CommandPalette />
      </>,
      createMockClient(),
      { withRouter: true },
    );

    const textarea = (await screen.findByLabelText("Composer draft")) as HTMLTextAreaElement;
    textarea.focus();
    act(() => {
      useUiStore.getState().setPaletteOpen(true);
    });

    const switchLanguageItem = await screen.findByTestId("palette-switch-language");
    fireEvent.click(switchLanguageItem);

    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
    expect(useUiStore.getState().paletteReturnFocus).toBeNull();
    expect(document.activeElement).not.toBe(textarea);
  });

  it("handles a detached return focus element safely without throwing", async () => {
    const detached = document.createElement("button");
    document.body.appendChild(detached);
    detached.focus();

    renderWithClient(<CommandPalette />, createMockClient(), { withRouter: true });
    act(() => {
      useUiStore.getState().setPaletteOpen(true, detached);
    });
    const dialog = await screen.findByRole("dialog");
    detached.remove();

    fireEvent.keyDown(dialog, { key: "Escape" });

    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
    expect(useUiStore.getState().paletteReturnFocus).toBeNull();
  });
});
