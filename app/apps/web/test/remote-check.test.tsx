import type { Project } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ProjectGithub } from "@/components/github/project-github";
import { createMockClient } from "@/lib/api/mock";
import { projects as fixtureProjects } from "@/lib/api/mock/fixtures/world";
import { renderWithClient } from "./utils";

/** The project as the live snapshot has it, like the project page renders it. */

/** What the realtime socket does with a server event: apply it to the snapshot. */

describe("GitHub issues pre-flight sheet and non-occluding assignee menu", () => {
  it("opens pre-flight dialog on row Start without starting immediately and expands inline assignee menu", async () => {
    const client = createMockClient();
    const startSession = vi.fn(client.startSession);
    client.startSession = startSession;
    const storefront = fixtureProjects.find((p) => p.id === "p-storefront") as Project;

    renderWithClient(<ProjectGithub project={storefront} />, client, { withRouter: true });

    const issueRows = await screen.findAllByTestId("github-issue-row");
    expect(issueRows.length).toBeGreaterThan(0);

    const firstRow = issueRows[0] as HTMLElement;
    const assigneeBtn = within(firstRow).getByRole("button", { expanded: false });
    fireEvent.click(assigneeBtn);
    expect(assigneeBtn.getAttribute("aria-expanded")).toBe("true");
    expect(firstRow.querySelector('[data-testid^="issue-assignee-menu-"]')).not.toBeNull();

    const startBtn = within(firstRow).getByRole("button", { name: /Start/ });
    fireEvent.click(startBtn);
    expect(startSession).not.toHaveBeenCalled();

    const dialog = await screen.findByTestId("issue-start-dialog");
    expect(await within(dialog).findByTestId("issue-start-model")).toBeTruthy();
    expect(within(dialog).getByTestId("issue-start-permission")).toBeTruthy();
    expect(dialog.textContent).toContain("Project folder");
  });

  it("disables direct Start session and displays ConflictCard when matching work is already running", async () => {
    const client = createMockClient();
    const storefront = fixtureProjects.find((p) => p.id === "p-storefront") as Project;
    const issuesRes = await client.github.issues(storefront.id, "open");
    const targetIssue = issuesRes.issues[0];
    if (!targetIssue) throw new Error("Expected at least one fixture issue");

    client.startSession = vi.fn(async () => ({
      status: "conflict" as const,
      existing: [
        {
          kind: "session" as const,
          id: "s-active-issue",
          sessionId: "s-active-issue",
          projectId: storefront.id,
          startedBy: { kind: "pm" as const },
          purpose: targetIssue.title,
          workKey: `issue:${targetIssue.number}`,
          scope: { projectId: storefront.id },
          progress: null,
          status: "running" as const,
          startedAt: "2026-11-25T10:00:00.000Z",
        },
      ],
    }));

    renderWithClient(<ProjectGithub project={storefront} />, client, { withRouter: true });
    const startBtn = await screen.findByTestId(`issue-start-${targetIssue.number}`);
    fireEvent.click(startBtn);

    const dialog = await screen.findByTestId("issue-start-dialog");
    await within(dialog).findByTestId("issue-start-model");
    const confirmBtn = within(dialog).getByTestId<HTMLButtonElement>("issue-start-confirm");
    if (!within(dialog).queryByTestId("conflict-card")) {
      await waitFor(() => expect(confirmBtn.disabled).toBe(false));
      fireEvent.click(confirmBtn);
    }

    expect(await within(dialog).findByTestId("conflict-card")).toBeTruthy();
    expect(within(dialog).getByTestId<HTMLButtonElement>("issue-start-confirm").disabled).toBe(
      true,
    );
  });
});
