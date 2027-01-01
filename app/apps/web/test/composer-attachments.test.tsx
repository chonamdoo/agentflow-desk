import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { SessionComposer } from "@/components/composer/composer";
import { roleDraftKey, StartComposer } from "@/components/orchestration/role-chat";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { getDraft, useComposerStore } from "@/stores/composer";
import { renderWithClient } from "./utils";

afterEach(() => {
  useComposerStore.setState({ drafts: {} });
  vi.restoreAllMocks();
});

it("keeps the branch and permitted paths in input tools without a workbench", async () => {
  const base = makeSession({ id: "pm-scope", status: "idle", provider: "claude" });
  const session = {
    ...base,
    role: "pm" as const,
    branch: "preview",
    baseBranch: "main",
    worktreePath: null,
    rootThreadId: null,
    scope: { ...base.scope, paths: ["src/ui", "design"] },
  };
  renderWithClient(<SessionComposer session={session} running={false} />, createMockClient());
  fireEvent.keyDown(screen.getByRole("button", { name: "Input tools" }), { key: "Enter" });
  expect(await screen.findByText("Scope src/ui, design")).toBeTruthy();
  expect(screen.getByText("Branch preview → main")).toBeTruthy();
});

it("preserves both text and attachments when SessionComposer send fails", async () => {
  const session = makeSession({ id: "s-err-att", status: "idle", provider: "claude" });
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
