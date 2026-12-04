import { MAX_ATTACHMENT_BYTES } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { filesToAttachments } from "@/components/composer/attachments";
import { SessionComposer } from "@/components/composer/composer";
import { ComposerBox, draftInput } from "@/components/composer/composer-box";
import { roleDraftKey, StartComposer } from "@/components/orchestration/role-chat";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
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
    errors: ["large.md 파일이 8 MB 제한을 초과했습니다."],
  });
});

it("resets the file input value after picking so the same file can be re-selected", async () => {
  const { container } = renderWithClient(
    <ComposerBox draftKey={draftKey} placeholder="Ask" onKeyDown={() => {}}>
      <span />
    </ComposerBox>,
  );
  const picker = container.querySelector<HTMLInputElement>('input[type="file"]');
  if (!picker) throw new Error("missing file picker");
  let valueSetTo = "unchanged";
  Object.defineProperty(picker, "value", {
    configurable: true,
    get: () => "C:\\fakepath\\same.txt",
    set: (v: string) => {
      valueSetTo = v;
    },
  });
  const file = new File(["hello"], "same.txt", { type: "text/plain" });
  fireEvent.change(picker, { target: { files: [file] } });
  await screen.findByRole("button", { name: "Remove same.txt" });
  expect(valueSetTo).toBe("");
});

it("preserves both text and attachments when SessionComposer send fails", async () => {
  const session = makeSession({ id: "s-err-att", status: "idle" });
  const client = createMockClient();
  client.sendMessage = vi.fn(async () => {
    throw new Error("Network down");
  });
  useComposerStore.getState().setText(session.id, "please inspect");
  useComposerStore.getState().addAttachments(session.id, [
    {
      id: "att-1",
      type: "file",
      name: "report.pdf",
      path: "report.pdf",
      mediaType: "application/pdf",
      data: btoa("%PDF-1.4"),
    },
  ]);

  renderWithClient(<SessionComposer session={session} running={false} />, client);
  fireEvent.click(screen.getByRole("button", { name: "Send" }));

  await waitFor(() => expect(client.sendMessage).toHaveBeenCalledTimes(1));
  await waitFor(() => {
    const draft = getDraft(useComposerStore.getState(), session.id);
    expect(draft.text).toBe("please inspect");
    expect(draft.attachments).toHaveLength(1);
    expect(draft.attachments[0]?.name).toBe("report.pdf");
  });
});

it("preserves both text and attachments when StartComposer send fails", async () => {
  const client = createMockClient();
  client.orchestration.send = vi.fn(async () => {
    throw new Error("Server rejected");
  });
  const key = roleDraftKey("orchestrator", null);
  useComposerStore.getState().setText(key, "kick off task");
  useComposerStore.getState().addAttachments(key, [
    {
      id: "att-role-1",
      type: "file",
      name: "spec.md",
      path: "spec.md",
      mediaType: "text/markdown",
      data: btoa("# spec"),
    },
  ]);

  renderWithClient(<StartComposer kind="orchestrator" projectId={null} />, client);
  fireEvent.click(screen.getByRole("button", { name: "Send" }));

  await waitFor(() => expect(client.orchestration.send).toHaveBeenCalledTimes(1));
  await waitFor(() => {
    const draft = getDraft(useComposerStore.getState(), key);
    expect(draft.text).toBe("kick off task");
    expect(draft.attachments).toHaveLength(1);
    expect(draft.attachments[0]?.name).toBe("spec.md");
  });
});
