import { githubPrId } from "@codeden/contracts";
import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { toast } from "sonner";
import { afterEach, expect, it, vi } from "vitest";
import { InboxEntry } from "@/components/inbox/inbox-entry";
import { createMockClient } from "@/lib/api/mock";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

afterEach(() => {
  useConnectionStore.setState({ viewOnly: false, disconnected: false });
  vi.restoreAllMocks();
});

it.each([
  { project: true, session: false, pr: false, actions: [] },
  { project: true, session: true, pr: false, actions: ["Open PR"] },
  { project: false, session: false, pr: true, actions: ["Open PR", "GitHub"] },
  { project: true, session: false, pr: true, actions: ["Merge", "Open PR", "GitHub"] },
  { project: true, session: true, pr: true, actions: ["Merge", "Open PR", "GitHub"] },
])(
  "shows PR actions $actions for project=$project, session=$session, pr=$pr",
  async ({ project, session, pr, actions }) => {
    const client = createMockClient();
    const original = (await client.getSnapshot()).inbox.find((item) => item.kind === "pr_review");
    if (!original?.projectId || !original.sessionId || !original.pr) {
      throw new Error("Expected a PR review item with all targets");
    }
    const item = {
      ...original,
      projectId: project ? original.projectId : null,
      sessionId: session ? original.sessionId : null,
      pr: pr ? original.pr : null,
    };
    renderWithClient(<InboxEntry item={item} />, client, { withRouter: true });
    await screen.findByText(item.title);
    for (const name of ["Merge", "Open PR", "GitHub"]) {
      const button = screen.queryByRole("button", { name });
      if (actions.includes(name)) expect(button).toHaveProperty("disabled", false);
      else expect(button).toBeNull();
    }
  },
);

it("passes headSha and resolves the inbox item on merge, and blocks merge on view-only or offline", async () => {
  const user = userEvent.setup();
  const baseClient = createMockClient();
  const item = (await baseClient.getSnapshot()).inbox.find((entry) => entry.kind === "pr_review");
  if (!item?.projectId || !item.pr) {
    throw new Error("Expected a PR review item");
  }
  const prId = githubPrId(item.projectId, item.pr.number);
  const prDetail = await baseClient.github.pr(prId);
  const merge = vi.fn(async () => ({ merged: true, sha: "merged-sha-1" }));
  const resolveInbox = vi.fn(async () => ({ ...item, status: "resolved" as const }));
  const client = {
    ...baseClient,
    github: {
      ...baseClient.github,
      pr: vi.fn(async () => ({ ...prDetail, headSha: "deadbeef1234" })),
      merge,
    },
    resolveInbox,
  };

  const fixButton = async () =>
    (await screen.findByTestId("inbox-pr-feedback-fix")) as HTMLButtonElement;
  const view = renderWithClient(<InboxEntry item={item} />, client, { withRouter: true });
  expect((await fixButton()).disabled).toBe(false);
  await user.click(await screen.findByRole("button", { name: "Merge" }));
  await waitFor(() =>
    expect(merge).toHaveBeenCalledWith(prId, { method: "squash", sha: "deadbeef1234" }),
  );
  await waitFor(() => expect(resolveInbox).toHaveBeenCalledWith(item.id, { status: "resolved" }));
  view.unmount();

  useConnectionStore.setState({ viewOnly: true });
  const locked = renderWithClient(<InboxEntry item={item} />, client, { withRouter: true });
  const mergeBtn = (await screen.findByRole("button", { name: "Merge" })) as HTMLButtonElement;
  expect(mergeBtn.disabled).toBe(true);
  expect(screen.getByTestId("inbox-merge-blocked-reason").textContent).toBe(
    VIEW_ONLY_CHANGE_REASON,
  );
  expect((await fixButton()).disabled).toBe(true);
  locked.unmount();

  useConnectionStore.setState({ viewOnly: false, disconnected: true });
  renderWithClient(<InboxEntry item={item} />, client, { withRouter: true });
  expect(
    ((await screen.findByRole("button", { name: "Merge" })) as HTMLButtonElement).disabled,
  ).toBe(true);
  expect(screen.getByTestId("inbox-merge-blocked-reason").textContent?.length).toBeGreaterThan(0);
  expect((await fixButton()).disabled).toBe(true);
});

it("blocks merge in inbox when the PR headSha is missing or blank", async () => {
  const user = userEvent.setup();
  const baseClient = createMockClient();
  const item = (await baseClient.getSnapshot()).inbox.find((entry) => entry.kind === "pr_review");
  if (!item?.projectId || !item.pr) {
    throw new Error("Expected a PR review item");
  }
  const prId = githubPrId(item.projectId, item.pr.number);
  const prDetail = await baseClient.github.pr(prId);
  const merge = vi.fn(async () => ({ merged: true, sha: "merged-sha-1" }));
  const resolveInbox = vi.fn(async () => ({ ...item, status: "resolved" as const }));
  const client = {
    ...baseClient,
    github: {
      ...baseClient.github,
      pr: vi.fn(async () => ({ ...prDetail, headSha: "   " })),
      merge,
    },
    resolveInbox,
  };

  const toastError = vi.spyOn(toast, "error");
  renderWithClient(<InboxEntry item={item} />, client, { withRouter: true });
  await user.click(await screen.findByRole("button", { name: "Merge" }));
  await waitFor(() =>
    expect(toastError).toHaveBeenCalledWith("Couldn't merge", {
      description: "Couldn't verify the pull request head commit",
    }),
  );
  expect(client.github.pr).toHaveBeenCalledWith(prId);
  expect(merge).not.toHaveBeenCalled();
  expect(resolveInbox).not.toHaveBeenCalled();
});
