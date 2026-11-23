import { MAX_ATTACHMENT_BYTES } from "@codeden/contracts";
import { fireEvent, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { filesToAttachments } from "@/components/composer/attachments";
import { ComposerBox, draftInput } from "@/components/composer/composer-box";
import { getDraft, useComposerStore } from "@/stores/composer";
import { renderWithClient } from "./utils";

const draftKey = "orchestrator";

afterEach(() => {
  useComposerStore.setState({ drafts: {} });
  vi.restoreAllMocks();
});

it.each(["attach", "drop"])(
  "reads Markdown bytes on %s and keeps @mentions by path",
  async (action) => {
    useComposerStore
      .getState()
      .addAttachments(draftKey, [
        { id: "mention", type: "file", path: "docs/README.md", name: "README.md" },
      ]);
    const { container } = renderWithClient(
      <ComposerBox draftKey={draftKey} placeholder="Ask the orchestrator" onKeyDown={() => {}}>
        <span />
      </ComposerBox>,
    );
    const file = new File(["# Notes\n"], "notes.md", { type: "text/markdown" });
    if (action === "attach") {
      const picker = container.querySelector<HTMLInputElement>('input[type="file"]');
      if (!picker) throw new Error("missing file picker");
      const openPicker = vi.spyOn(picker, "click");
      fireEvent.click(screen.getByRole("button", { name: "Attach files" }));
      expect(openPicker).toHaveBeenCalledOnce();
      fireEvent.change(picker, { target: { files: [file] } });
    } else {
      fireEvent.drop(screen.getByRole("textbox", { name: "Message" }), {
        dataTransfer: { files: [file] },
      });
    }

    await screen.findByRole("button", { name: "Remove notes.md" });
    expect(draftInput(getDraft(useComposerStore.getState(), draftKey)).attachments).toEqual([
      { type: "file", name: "README.md", path: "docs/README.md" },
      {
        type: "file",
        name: "notes.md",
        path: "notes.md",
        mediaType: "text/markdown",
        source: { type: "base64", data: "IyBOb3Rlcwo=" },
      },
    ]);
  },
);

it("reports oversized files while still attaching the rest of the selection", async () => {
  const large = new File(["unused"], "large.md");
  Object.defineProperty(large, "size", { value: MAX_ATTACHMENT_BYTES + 1 });
  const small = new File(["# Notes\n"], "small.md");
  const read = vi.spyOn(FileReader.prototype, "readAsDataURL");
  const result = await filesToAttachments([large, small]);
  expect(read).toHaveBeenCalledExactlyOnceWith(small);
  expect(result).toMatchObject({
    attachments: [{ name: "small.md", data: "IyBOb3Rlcwo=" }],
    errors: ["large.md is larger than 20 MB"],
  });
});
