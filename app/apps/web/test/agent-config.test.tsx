import { EditorView } from "@codemirror/view";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MemoryEditor } from "@/components/agents/memory-editor";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

describe("ConfigFilesView on a phone", () => {
  const originalInnerWidth = window.innerWidth;

  afterEach(() => {
    Object.defineProperty(window, "innerWidth", {
      configurable: true,
      writable: true,
      value: originalInnerWidth,
    });
    vi.restoreAllMocks();
  });

  it("opens a file in the list's place and keeps its draft across Back", async () => {
    Object.defineProperty(window, "innerWidth", {
      configurable: true,
      writable: true,
      value: 390,
    });
    vi.spyOn(window, "matchMedia").mockImplementation(
      (query: string) =>
        ({
          matches: query === "(max-width: 767.98px)",
          media: query,
          onchange: null,
          addListener: () => {},
          removeListener: () => {},
          addEventListener: () => {},
          removeEventListener: () => {},
          dispatchEvent: () => false,
        }) as MediaQueryList,
    );
    renderWithClient(<MemoryEditor projectId="p-storefront" />, createMockClient());
    const rowName = /^\.claude\/rules\/testing\.md/;
    // The list comes first: no file is open.
    const row = await screen.findByRole("button", { name: rowName });
    expect(screen.queryByRole("button", { name: "Back to files" })).toBeNull();
    fireEvent.click(row);
    const back = await screen.findByRole("button", { name: "Back to files" });
    expect(screen.queryByRole("button", { name: rowName })).toBeNull();

    // Edit the open file, go back to the list and open it again: the draft is still there.
    const editor = screen.getByTestId("config-file-editor");
    await waitFor(() => expect(editor.querySelector(".cm-editor")).toBeTruthy());
    const view = EditorView.findFromDOM(editor.querySelector(".cm-editor") as HTMLElement);
    view?.dispatch({ changes: { from: 0, insert: "- Run the tests first.\n" } });
    const save = screen.getByRole("button", { name: "Review & save" }) as HTMLButtonElement;
    await waitFor(() => expect(save.disabled).toBe(false));
    fireEvent.click(back);
    expect(screen.queryByRole("button", { name: "Review & save" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: rowName }));
    expect(
      (screen.getByRole("button", { name: "Review & save" }) as HTMLButtonElement).disabled,
    ).toBe(false);
  });
});
