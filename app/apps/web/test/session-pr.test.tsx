import type { Project, Session, Snapshot } from "@codeden/contracts";
import { screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { GitBar } from "@/components/workbench/git-bar";
import { GitHubPanel } from "@/components/workbench/github-panel";
import { PushToastPrAction } from "@/components/workbench/push-toast-pr-action";
import type { CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { projects } from "@/lib/api/mock/fixtures/world";
import { withCreatedProject } from "@/lib/snapshot-reducer";
import { renderWithClient } from "./utils";

const github = projects.find((p) => p.id === "p-billing") as Project;
const local = projects.find((p) => p.id === "p-notes") as Project;

const session = makeSession({
  id: "s-pr",
  projectId: github.id,
  role: "agent",
  status: "idle",
  provider: "claude",
  purpose: "Add rate limiting to the invoices API",
  workKey: "ask:rate-limit",
  cwd: "C:\\wt\\billing\\rate-limit",
  worktreePath: "C:\\wt\\billing\\rate-limit",
  branch: "codeden/rate-limit",
  baseBranch: "main",
});
const pr = (state: "draft" | "open" | "closed" | "merged") => ({
  number: 7,
  url: "https://github.com/hearth-co/billing-api/pull/7",
  state,
});

function clientFor(subject: Session) {
  const base = createMockClient();
  const sendMessage = vi.fn(async (..._args: Parameters<CodeDenClient["sendMessage"]>) => {});
  const client: CodeDenClient = {
    ...base,
    sendMessage,
    getSnapshot: async () => {
      const s: Snapshot = await base.getSnapshot();
      return { ...s, sessions: [...s.sessions, subject] };
    },
  };
  return { client, sendMessage };
}

describe("withCreatedProject", () => {
  it("adds a just-created project once, keeping the live event's copy when it came first", async () => {
    const snap = await createMockClient().getSnapshot();
    const created: Project = { ...local, id: "p-new", name: "new-app", slug: "new-app" };
    const added = withCreatedProject(snap, created);
    expect(added.projects.filter((p) => p.id === "p-new")).toHaveLength(1);
    expect(added.seq).toBe(snap.seq);
    const fromEvent = { ...created, name: "renamed by the server" };
    const live = { ...snap, projects: [...snap.projects, fromEvent] };
    expect(withCreatedProject(live, created)).toBe(live);
  });
});

describe("the session's pull request", () => {
  it("offers no request the server cannot carry out when there is no PR", async () => {
    const { client, sendMessage } = clientFor(session);
    renderWithClient(
      <>
        <GitBar sessionId={session.id} title="Rate limiting" />
        <GitHubPanel sessionId={session.id} />
        <PushToastPrAction sessionId={session.id} />
      </>,
      client,
    );
    expect(await screen.findByText("No issue or PR linked")).toBeTruthy();
    await screen.findByRole("button", { name: "Push" });
    expect(screen.queryByRole("button", { name: /PR|pull request/i })).toBeNull();
    expect(sendMessage).not.toHaveBeenCalled();
  });

  it.each(["draft", "open"] as const)(
    "shows a %s PR in the Git bar and the Push toast",
    async (state) => {
      const { client } = clientFor({ ...session, pr: pr(state) });
      renderWithClient(
        <>
          <GitBar sessionId={session.id} title="Rate limiting" />
          <PushToastPrAction sessionId={session.id} />
        </>,
        client,
      );
      expect(await screen.findByRole("button", { name: "PR #7" })).toBeTruthy();
      expect(await screen.findByRole("button", { name: "View PR #7" })).toBeTruthy();
    },
  );

  it.each(["closed", "merged"] as const)(
    "does not show a %s PR as the current one",
    async (state) => {
      const { client } = clientFor({ ...session, pr: pr(state) });
      renderWithClient(<GitBar sessionId={session.id} title="Rate limiting" />, client);
      await screen.findByRole("button", { name: "Push" });
      expect(screen.queryByRole("button", { name: /PR #7/ })).toBeNull();
    },
  );
});
