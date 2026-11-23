import { screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { InboxEntry } from "@/components/inbox/inbox-entry";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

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
