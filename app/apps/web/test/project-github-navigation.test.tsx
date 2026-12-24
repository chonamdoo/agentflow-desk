import type {
  GithubIssue,
  GithubIssueDetails,
  GithubPr,
  GithubPrDetails,
  Project,
  ReviewDecision,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ProjectGithub } from "@/components/github/project-github";
import type { CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { projects as fixtureProjects } from "@/lib/api/mock/fixtures/world";
import { resetProjectNavigationState } from "@/lib/project-navigation-state";
import { renderWithClient } from "./utils";

const projectA = fixtureProjects.find((p) => p.id === "p-storefront") as Project;

const connected = {
  connected: true,
  source: "gh" as const,
  login: "tester",
  message: null,
};

function makeIssue(
  projectId: string,
  number: number,
  overrides: Partial<GithubIssue> = {},
): GithubIssue {
  return {
    projectId,
    number,
    title: `Issue title ${number}`,
    state: "open",
    url: `https://github.com/example/${projectId}/issues/${number}`,
    labels: number % 2 === 0 ? ["bug"] : ["enhancement"],
    author: number % 3 === 0 ? "haneul" : "min",
    body: `Body for issue #${number}`,
    comments: 0,
    createdAt: "2026-12-10T00:00:00.000Z",
    updatedAt: "2026-12-12T00:00:00.000Z",
    closedAt: null,
    sessionIds: [],
    ...overrides,
  };
}

function makePr(projectId: string, number: number, overrides: Partial<GithubPr> = {}): GithubPr {
  const decisions: ReviewDecision[] = ["approved", "changes_requested", "review_required", "none"];
  return {
    id: `${projectId}:${number}`,
    projectId,
    number,
    title: `PR title ${number}`,
    state: "open",
    url: `https://github.com/example/${projectId}/pull/${number}`,
    author: number % 2 === 0 ? "jun" : "yoon",
    headBranch: `feat/pr-${number}`,
    baseBranch: "main",
    headSha: `sha-${number}`,
    checks: { state: "success", total: 1, passed: 1, failed: 0, pending: 0, checks: [] },
    reviewDecision: decisions[number % decisions.length] ?? "none",
    reviews: [],
    mergeable: "mergeable",
    linkedIssues: [],
    commits: [],
    sessionId: null,
    createdAt: "2026-12-10T00:00:00.000Z",
    updatedAt: "2026-12-12T00:00:00.000Z",
    mergedAt: null,
    closedAt: null,
    ...overrides,
  };
}

function makeDataset(projectId: string, issueCount: number, prCount: number) {
  const issues: GithubIssue[] = [];
  for (let i = issueCount - 1; i >= 0; i -= 1) {
    const number = 2001 + i;
    const duplicate = i === issueCount - 2 || i === 1;
    issues.push(
      makeIssue(projectId, number, {
        title: duplicate ? "로그인 화면 검토" : `Issue work item #${number}`,
      }),
    );
  }
  const prs: GithubPr[] = [];
  for (let i = prCount - 1; i >= 0; i -= 1) {
    const number = 4001 + i;
    const duplicate = i === prCount - 2 || i === 1;
    prs.push(
      makePr(projectId, number, {
        title: duplicate ? "로그인 화면 검토" : `Pull request change #${number}`,
      }),
    );
  }
  return { issues, prs };
}

function buildGithubTestClient(config: {
  issuesByProject: Record<string, GithubIssue[]>;
  prsByProject: Record<string, GithubPr[]>;
  issueDetail?: (projectId: string, number: number) => Promise<GithubIssueDetails>;
  prDetail?: (prId: string) => Promise<GithubPrDetails>;
}) {
  const base = createMockClient();
  const issuesSpy = vi.fn(async (projectId: string) => ({
    connection: connected,
    sync: {
      projectId,
      lastSyncAt: "2026-12-14T00:00:00.000Z",
      lastError: null,
      intervalMs: 60_000,
      nextSyncAt: "2026-12-14T00:01:00.000Z",
    },
    issues: config.issuesByProject[projectId] ?? [],
  }));
  const prsSpy = vi.fn(async (projectId: string) => ({
    connection: connected,
    sync: {
      projectId,
      lastSyncAt: "2026-12-14T00:00:00.000Z",
      lastError: null,
      intervalMs: 60_000,
      nextSyncAt: "2026-12-14T00:01:00.000Z",
    },
    prs: config.prsByProject[projectId] ?? [],
  }));
  const issueDetailSpy = vi.fn(
    async (projectId: string, number: number): Promise<GithubIssueDetails> => {
      if (config.issueDetail) return config.issueDetail(projectId, number);
      const found = (config.issuesByProject[projectId] ?? []).find((i) => i.number === number);
      if (!found) throw new Error(`Issue #${number} not found`);
      return { ...found, recentComments: [] };
    },
  );
  const prDetailSpy = vi.fn(async (prId: string): Promise<GithubPrDetails> => {
    if (config.prDetail) return config.prDetail(prId);
    const all = Object.values(config.prsByProject).flat();
    const found = all.find((p) => p.id === prId);
    if (!found) throw new Error(`PR ${prId} not found`);
    return {
      ...found,
      body: `Details for #${found.number}`,
      additions: 12,
      deletions: 4,
      changedFiles: 1,
      files: [],
    };
  });
  const syncSpy = vi.fn(async (projectId: string) => ({
    projectId,
    lastSyncAt: "2026-12-14T00:00:00.000Z",
    lastError: null,
    intervalMs: 60_000,
    nextSyncAt: "2026-12-14T00:01:00.000Z",
  }));
  const mergeSpy = vi.fn(async () => ({ merged: true, sha: "merged-sha" }));
  const startSessionSpy = vi.fn(base.startSession);

  const client: CodeDenClient = {
    ...base,
    startSession: startSessionSpy,
    github: {
      ...base.github,
      issues: issuesSpy,
      prs: prsSpy,
      issue: issueDetailSpy,
      pr: prDetailSpy,
      sync: syncSpy,
      merge: mergeSpy,
    },
  };

  return {
    client,
    spies: {
      issues: issuesSpy,
      prs: prsSpy,
      issueDetail: issueDetailSpy,
      prDetail: prDetailSpy,
      sync: syncSpy,
      merge: mergeSpy,
      startSession: startSessionSpy,
    },
  };
}

describe("ProjectGithub navigation (G1, G2, G3, G4, R1, U1)", () => {
  beforeEach(() => {
    resetProjectNavigationState();
  });

  it("R1: retries ONLY read GET on issue/PR detail and list errors with ZERO duplicate mutations", async () => {
    const data = makeDataset(projectA.id, 5, 5);
    let failIssueDetailOnce = true;
    let failPrDetailOnce = true;

    const { client, spies } = buildGithubTestClient({
      issuesByProject: { [projectA.id]: data.issues },
      prsByProject: { [projectA.id]: data.prs },
      issueDetail: async (projectId, number) => {
        if (failIssueDetailOnce) {
          failIssueDetailOnce = false;
          throw new Error("Offline: could not reach server");
        }
        const found = data.issues.find((i) => i.number === number);
        if (!found) throw new Error("Issue missing");
        return { ...found, projectId, recentComments: [] };
      },
      prDetail: async (prId) => {
        if (failPrDetailOnce) {
          failPrDetailOnce = false;
          throw new Error("PR detail temporarily unavailable");
        }
        const found = data.prs.find((p) => p.id === prId);
        if (!found) throw new Error("PR missing");
        return {
          ...found,
          body: "Recovered PR body",
          additions: 5,
          deletions: 2,
          changedFiles: 1,
          files: [],
        };
      },
    });

    renderWithClient(<ProjectGithub project={projectA} />, client, { withRouter: true });
    const issueRows = await screen.findAllByTestId("github-issue-row");
    const firstIssueNumber = Number(issueRows[0]?.getAttribute("data-item-id"));
    fireEvent.click(
      issueRows[0]?.querySelector('[data-github-row-trigger="true"]') as HTMLButtonElement,
    );

    const issueErr = await screen.findByTestId("issue-detail-error");
    expect(issueErr.textContent).toContain("Offline: could not reach server");
    expect(spies.issueDetail).toHaveBeenCalledTimes(1);
    expect(spies.issueDetail).toHaveBeenLastCalledWith(projectA.id, firstIssueNumber);

    fireEvent.click(screen.getByTestId("issue-detail-retry"));
    const recoveredIssue = await screen.findByTestId("issue-details");
    expect(recoveredIssue.getAttribute("data-issue-number")).toBe(String(firstIssueNumber));
    expect(spies.issueDetail).toHaveBeenCalledTimes(2);
    expect(spies.startSession).not.toHaveBeenCalled();
    expect(spies.sync).not.toHaveBeenCalled();
    expect(spies.merge).not.toHaveBeenCalled();

    fireEvent.keyDown(screen.getByTestId("issue-detail-dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("issue-detail-dialog")).toBeNull());

    fireEvent.click(screen.getByTestId("github-tab-prs"));
    const prRows = await screen.findAllByTestId("github-pr-row");
    const firstPrId = prRows[0]?.getAttribute("data-item-id") as string;
    fireEvent.click(prRows[0] as HTMLButtonElement);

    const prErr = await screen.findByTestId("pr-detail-error");
    expect(prErr.textContent).toContain("PR detail temporarily unavailable");
    expect(spies.prDetail).toHaveBeenCalledTimes(1);
    expect(spies.prDetail).toHaveBeenLastCalledWith(firstPrId);

    fireEvent.click(screen.getByTestId("pr-detail-retry"));
    expect(await screen.findByTestId("pr-details")).toBeTruthy();
    expect(spies.prDetail).toHaveBeenCalledTimes(2);
    expect(spies.merge).not.toHaveBeenCalled();
    expect(spies.sync).not.toHaveBeenCalled();
    expect(spies.startSession).not.toHaveBeenCalled();
  });
});
