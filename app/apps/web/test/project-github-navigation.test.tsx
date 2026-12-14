import type {
  GithubIssue,
  GithubIssueDetails,
  GithubPr,
  GithubPrDetails,
  Project,
  ReviewDecision,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ProjectGithub } from "@/components/github/project-github";
import type { CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { projects as fixtureProjects } from "@/lib/api/mock/fixtures/world";
import {
  createStaleRequestGuard,
  GITHUB_PAGE_SIZE,
  resetProjectNavigationState,
} from "@/lib/project-navigation-state";
import { renderWithClient } from "./utils";

const projectA = fixtureProjects.find((p) => p.id === "p-storefront") as Project;
const projectB = fixtureProjects.find((p) => p.id === "p-billing") as Project;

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

function SwitchableProjects() {
  const [current, setCurrent] = useState<Project>(projectA);
  return (
    <div>
      <button type="button" data-testid="switch-project-a" onClick={() => setCurrent(projectA)}>
        A
      </button>
      <button type="button" data-testid="switch-project-b" onClick={() => setCurrent(projectB)}>
        B
      </button>
      <ProjectGithub project={current} />
    </div>
  );
}

describe("ProjectGithub navigation (G1, G2, G3, G4, R1, U1)", () => {
  beforeEach(() => {
    resetProjectNavigationState();
  });

  it("G1: separates Issues and PRs counts/scopes and searches PRs by #number, title, branch, author, and reviewDecision", async () => {
    const data = makeDataset(projectA.id, 170, 70);
    const { client, spies } = buildGithubTestClient({
      issuesByProject: { [projectA.id]: data.issues },
      prsByProject: { [projectA.id]: data.prs },
    });

    renderWithClient(<ProjectGithub project={projectA} />, client, { withRouter: true });

    await waitFor(() => {
      expect(screen.getByTestId("github-tab-issues-count").textContent).toBe("170");
      expect(screen.getByTestId("github-tab-prs-count").textContent).toBe("70");
    });
    expect(screen.queryAllByTestId("github-pr-row")).toHaveLength(0);

    const search = screen.getByTestId("github-search-input");
    fireEvent.change(search, { target: { value: "#2001" } });

    const issueRows = screen.getAllByTestId("github-issue-row");
    expect(issueRows).toHaveLength(1);
    expect(issueRows[0]?.textContent).toContain("#2001");
    expect(screen.queryAllByTestId("github-pr-row")).toHaveLength(0);

    fireEvent.click(screen.getByTestId("github-tab-prs"));
    expect((await screen.findAllByTestId("github-pr-row")).length).toBe(GITHUB_PAGE_SIZE);
    expect(screen.queryAllByTestId("github-issue-row")).toHaveLength(0);

    fireEvent.change(screen.getByTestId("github-search-input"), { target: { value: "#4001" } });
    const prByNumber = screen.getAllByTestId("github-pr-row");
    expect(prByNumber).toHaveLength(1);
    expect(prByNumber[0]?.getAttribute("data-item-id")).toBe(`${projectA.id}:4001`);
    expect(prByNumber[0]?.textContent).toContain("#4001");

    const titleTargetPr = data.prs.find((p) => p.number === 4003);
    if (!titleTargetPr) throw new Error("Expected fixture PR #4003");
    fireEvent.change(screen.getByTestId("github-search-input"), {
      target: { value: titleTargetPr.title },
    });
    const prByTitle = screen.getAllByTestId("github-pr-row");
    expect(prByTitle.map((row) => row.getAttribute("data-item-id"))).toEqual([titleTargetPr.id]);

    const duplicatePrTitle = "로그인 화면 검토";
    const expectedDuplicatePrIds = data.prs
      .filter((p) => p.title === duplicatePrTitle)
      .map((p) => p.id);
    fireEvent.change(screen.getByTestId("github-search-input"), {
      target: { value: duplicatePrTitle },
    });
    expect(
      screen.getAllByTestId("github-pr-row").map((row) => row.getAttribute("data-item-id")),
    ).toEqual(expectedDuplicatePrIds);

    const targetAuthor = titleTargetPr.author;
    if (!targetAuthor) throw new Error("Expected fixture PR #4003 author");
    const expectedAuthorPrIds = data.prs.filter((p) => p.author === targetAuthor).map((p) => p.id);
    fireEvent.change(screen.getByTestId("github-search-input"), {
      target: { value: targetAuthor },
    });
    expect(
      screen.getAllByTestId("github-pr-row").map((row) => row.getAttribute("data-item-id")),
    ).toEqual(expectedAuthorPrIds);

    const otherAuthor = data.prs.find((p) => p.author && p.author !== targetAuthor)?.author;
    if (!otherAuthor) throw new Error("Expected second distinct fixture PR author");
    const expectedOtherAuthorPrIds = data.prs
      .filter((p) => p.author === otherAuthor)
      .map((p) => p.id);
    fireEvent.change(screen.getByTestId("github-search-input"), {
      target: { value: otherAuthor },
    });
    expect(
      screen.getAllByTestId("github-pr-row").map((row) => row.getAttribute("data-item-id")),
    ).toEqual(expectedOtherAuthorPrIds);

    fireEvent.change(screen.getByTestId("github-search-input"), {
      target: { value: "feat/pr-4001" },
    });
    expect(
      screen.getAllByTestId("github-pr-row").map((row) => row.getAttribute("data-item-id")),
    ).toEqual([`${projectA.id}:4001`]);

    fireEvent.change(screen.getByTestId("github-search-input"), { target: { value: "" } });
    fireEvent.change(screen.getByTestId("github-pr-review-filter"), {
      target: { value: "approved" },
    });
    const expectedApprovedPrIds = data.prs
      .filter((p) => p.reviewDecision === "approved")
      .map((p) => p.id);
    const approvedRows = screen.getAllByTestId("github-pr-row");
    expect(approvedRows.map((row) => row.getAttribute("data-item-id"))).toEqual(
      expectedApprovedPrIds,
    );
    for (const row of approvedRows) {
      expect(row.textContent).toContain("Approved");
    }

    fireEvent.change(screen.getByTestId("github-search-input"), {
      target: { value: otherAuthor },
    });
    const expectedApprovedOtherAuthorIds = data.prs
      .filter((p) => p.reviewDecision === "approved" && p.author === otherAuthor)
      .map((p) => p.id);
    expect(
      screen.getAllByTestId("github-pr-row").map((row) => row.getAttribute("data-item-id")),
    ).toEqual(expectedApprovedOtherAuthorIds);

    expect(spies.sync).not.toHaveBeenCalled();
    expect(spies.merge).not.toHaveBeenCalled();
    expect(spies.startSession).not.toHaveBeenCalled();
  });

  it("G1: combines issue label filter, assignee filter chip, and search query with exact intersection and clean clear/reset", async () => {
    const issues: GithubIssue[] = [
      makeIssue(projectA.id, 3112, {
        title: "Checkout timeout retry audit",
        labels: ["bug", "ui"],
        author: "haneul",
      }),
      makeIssue(projectA.id, 3111, {
        title: "Checkout payment badge alignment",
        labels: ["bug"],
        author: "haneul",
      }),
      makeIssue(projectA.id, 3110, {
        title: "Checkout receipt spacing",
        labels: ["bug", "ui"],
        author: "min",
      }),
      makeIssue(projectA.id, 3109, {
        title: "Checkout keyboard focus ring",
        labels: ["enhancement", "ui"],
        author: "haneul",
      }),
      makeIssue(projectA.id, 3108, {
        title: "Unassigned triage cleanup",
        labels: ["bug"],
        author: null,
      }),
      makeIssue(projectA.id, 3107, {
        title: "Unassigned dark contrast",
        labels: ["enhancement"],
        author: null,
      }),
    ];
    const allIssueIds = issues.map((item) => String(item.number));
    const { client, spies } = buildGithubTestClient({
      issuesByProject: { [projectA.id]: issues },
      prsByProject: { [projectA.id]: [] },
    });

    renderWithClient(<ProjectGithub project={projectA} />, client, { withRouter: true });
    await screen.findAllByTestId("github-issue-row");

    const readVisibleIssueIds = () =>
      screen.getAllByTestId("github-issue-row").map((row) => row.getAttribute("data-item-id"));

    expect(readVisibleIssueIds()).toEqual(allIssueIds);

    const labelSelect = screen.getByTestId<HTMLSelectElement>("github-issue-label-filter");
    const targetLabel = "bug";
    const expectedLabelIds = issues
      .filter((item) => item.labels.includes(targetLabel))
      .map((item) => String(item.number));
    fireEvent.change(labelSelect, { target: { value: targetLabel } });
    expect(readVisibleIssueIds()).toEqual(expectedLabelIds);

    const assigneeSeedIssue = issues.find(
      (item) => item.labels.includes(targetLabel) && item.author !== null,
    );
    if (!assigneeSeedIssue?.author) {
      throw new Error("Expected fixture issue with target label and author");
    }
    const targetAssignee = assigneeSeedIssue.author;
    fireEvent.click(screen.getByTestId(`issue-assignee-btn-${assigneeSeedIssue.number}`));
    const assigneeMenu = screen.getByTestId(`issue-assignee-menu-${assigneeSeedIssue.number}`);
    fireEvent.click(within(assigneeMenu).getByRole("button", { name: targetAssignee }));

    const assigneeChip = screen.getByTestId("github-assignee-chip");
    expect(assigneeChip.textContent).toContain(targetAssignee);
    const expectedLabelAndAssigneeIds = issues
      .filter((item) => item.labels.includes(targetLabel) && item.author === targetAssignee)
      .map((item) => String(item.number));
    expect(readVisibleIssueIds()).toEqual(expectedLabelAndAssigneeIds);

    const searchInput = screen.getByTestId<HTMLInputElement>("github-search-input");
    const queryToken = "timeout";
    const expectedTripleIds = issues
      .filter(
        (item) =>
          item.labels.includes(targetLabel) &&
          item.author === targetAssignee &&
          item.title.toLowerCase().includes(queryToken),
      )
      .map((item) => String(item.number));
    fireEvent.change(searchInput, { target: { value: queryToken } });
    expect(readVisibleIssueIds()).toEqual(expectedTripleIds);

    fireEvent.click(screen.getByTestId("github-search-clear"));
    expect(searchInput.value).toBe("");
    expect(readVisibleIssueIds()).toEqual(expectedLabelAndAssigneeIds);

    fireEvent.click(screen.getByTestId("github-assignee-chip"));
    expect(screen.queryByTestId("github-assignee-chip")).toBeNull();
    expect(readVisibleIssueIds()).toEqual(expectedLabelIds);

    fireEvent.change(labelSelect, { target: { value: "" } });
    expect(readVisibleIssueIds()).toEqual(allIssueIds);

    fireEvent.change(labelSelect, { target: { value: "enhancement" } });
    const firstEnhancement = issues.find((item) => item.labels.includes("enhancement"));
    if (!firstEnhancement) throw new Error("Expected enhancement fixture issue");
    fireEvent.click(screen.getByTestId(`issue-assignee-btn-${firstEnhancement.number}`));
    fireEvent.click(
      within(screen.getByTestId(`issue-assignee-menu-${firstEnhancement.number}`)).getByRole(
        "button",
        { name: "Unassigned" },
      ),
    );
    expect(screen.getByTestId("github-assignee-chip").textContent).toContain("Unassigned");
    const expectedUnassignedEnhancementIds = issues
      .filter((item) => item.labels.includes("enhancement") && item.author === null)
      .map((item) => String(item.number));
    expect(readVisibleIssueIds()).toEqual(expectedUnassignedEnhancementIds);

    fireEvent.change(searchInput, { target: { value: "no-match-intersection-xyz" } });
    expect(screen.getByTestId("github-empty-state")).toBeTruthy();
    fireEvent.click(screen.getByTestId("github-reset-filters"));
    expect(searchInput.value).toBe("");
    expect(labelSelect.value).toBe("");
    expect(screen.queryByTestId("github-assignee-chip")).toBeNull();
    expect(readVisibleIssueIds()).toEqual(allIssueIds);

    expect(spies.sync).not.toHaveBeenCalled();
    expect(spies.merge).not.toHaveBeenCalled();
    expect(spies.startSession).not.toHaveBeenCalled();
  });

  it("G2: ignores Enter during IME composition, focuses first row on multi-match, opens on single match, navigates via Arrow keys, and resets empty filters", async () => {
    const data = makeDataset(projectA.id, 12, 6);
    const { client } = buildGithubTestClient({
      issuesByProject: { [projectA.id]: data.issues },
      prsByProject: { [projectA.id]: data.prs },
    });

    renderWithClient(<ProjectGithub project={projectA} />, client, { withRouter: true });
    await screen.findAllByTestId("github-issue-row");

    const search = screen.getByTestId("github-search-input");
    fireEvent.change(search, { target: { value: "#2001" } });

    fireEvent.compositionStart(search);
    fireEvent.keyDown(search, { key: "Enter", keyCode: 229, isComposing: true });
    expect(screen.queryByTestId("issue-detail-dialog")).toBeNull();
    fireEvent.compositionEnd(search);

    fireEvent.keyDown(search, { key: "Enter" });
    const dialog = await screen.findByTestId("issue-detail-dialog");
    expect(dialog.textContent).toContain("#2001");

    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("issue-detail-dialog")).toBeNull());

    fireEvent.change(search, { target: { value: "로그인 화면 검토" } });
    const duplicateRows = screen.getAllByTestId("github-issue-row");
    expect(duplicateRows).toHaveLength(2);

    fireEvent.keyDown(search, { key: "Enter" });
    expect(screen.queryByTestId("issue-detail-dialog")).toBeNull();
    expect(screen.getByTestId("github-keyboard-hint")).toBeTruthy();

    const firstTrigger = within(duplicateRows[0] as HTMLElement).getByRole("button", {
      name: "로그인 화면 검토",
    });
    const secondTrigger = within(duplicateRows[1] as HTMLElement).getByRole("button", {
      name: "로그인 화면 검토",
    });
    expect(document.activeElement).toBe(firstTrigger);

    fireEvent.keyDown(firstTrigger, { key: "ArrowDown" });
    expect(document.activeElement).toBe(secondTrigger);

    fireEvent.keyDown(secondTrigger, { key: "ArrowUp" });
    expect(document.activeElement).toBe(firstTrigger);

    fireEvent.keyDown(firstTrigger, { key: "ArrowDown" });
    fireEvent.click(secondTrigger);
    expect(await screen.findByTestId("issue-detail-dialog")).toBeTruthy();
    expect(screen.getByTestId("issue-detail-dialog").textContent).toContain(
      `#${duplicateRows[1]?.getAttribute("data-item-id")}`,
    );

    fireEvent.keyDown(screen.getByTestId("issue-detail-dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("issue-detail-dialog")).toBeNull());

    fireEvent.change(search, { target: { value: "definitely-no-match-xyz" } });
    expect(screen.getByTestId("github-empty-state")).toBeTruthy();
    fireEvent.click(screen.getByTestId("github-reset-filters"));
    expect((search as HTMLInputElement).value).toBe("");
    expect(screen.getAllByTestId("github-issue-row")).toHaveLength(12);
  });

  it("G3: restores per-project and per-tab query, page, scrollTop, focus after refresh reorder, and rejects stale cross-project responses", async () => {
    const dataA = makeDataset(projectA.id, 170, 70);
    const dataB = makeDataset(projectB.id, 65, 20);
    let resolveSlowA:
      | ((res: Awaited<ReturnType<CodeDenClient["github"]["issues"]>>) => void)
      | undefined;
    let firstFetchA = true;

    const { client } = buildGithubTestClient({
      issuesByProject: { [projectA.id]: dataA.issues, [projectB.id]: dataB.issues },
      prsByProject: { [projectA.id]: dataA.prs, [projectB.id]: dataB.prs },
    });

    const baseIssues = client.github.issues;
    client.github.issues = vi.fn(
      async (
        pid: string,
        state?: "open" | "closed" | "all",
      ): ReturnType<CodeDenClient["github"]["issues"]> => {
        if (pid === projectA.id && !firstFetchA) {
          return new Promise((resolve) => {
            resolveSlowA = resolve;
          });
        }
        if (pid === projectA.id) firstFetchA = false;
        return baseIssues(pid, state);
      },
    );

    const { queryClient } = renderWithClient(<SwitchableProjects />, client, {
      withRouter: true,
    });

    await screen.findAllByTestId("github-issue-row");
    fireEvent.click(screen.getByTestId("github-page-3"));
    expect(screen.getByTestId("github-page-3").getAttribute("aria-current")).toBe("page");

    const viewport = screen.getByTestId("github-list-viewport");
    viewport.scrollTop = 320;

    fireEvent.click(screen.getByTestId("github-tab-prs"));
    await screen.findAllByTestId("github-pr-row");
    fireEvent.change(screen.getByTestId("github-search-input"), { target: { value: "#4002" } });
    expect(screen.getAllByTestId("github-pr-row")).toHaveLength(1);

    fireEvent.click(screen.getByTestId("github-tab-issues"));
    await screen.findAllByTestId("github-issue-row");
    expect(screen.getByTestId("github-page-3").getAttribute("aria-current")).toBe("page");
    expect((screen.getByTestId("github-search-input") as HTMLInputElement).value).toBe("");
    await waitFor(() => expect(screen.getByTestId("github-list-viewport").scrollTop).toBe(320));

    const targetIssueRow = screen.getAllByTestId("github-issue-row")[2] as HTMLElement;
    const targetItemId = targetIssueRow.getAttribute("data-item-id") as string;
    const targetBtn = targetIssueRow.querySelector(
      '[data-github-row-trigger="true"]',
    ) as HTMLButtonElement;
    fireEvent.click(targetBtn);
    await screen.findByTestId("issue-detail-dialog");

    const reorderedIssues = [...dataA.issues].reverse();
    queryClient.setQueryData(["github", "issues", projectA.id, "open"], {
      connection: connected,
      sync: null,
      issues: reorderedIssues,
    });

    fireEvent.keyDown(screen.getByTestId("issue-detail-dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("issue-detail-dialog")).toBeNull());

    await waitFor(() => {
      const focused = document.activeElement as HTMLElement | null;
      expect(focused?.dataset.itemId).toBe(targetItemId);
    });

    fireEvent.change(screen.getByTestId("github-search-input"), { target: { value: "#2050" } });
    void queryClient.invalidateQueries({ queryKey: ["github", "issues", projectA.id] });

    fireEvent.click(screen.getByTestId("switch-project-b"));
    await waitFor(() => {
      const rows = screen.getAllByTestId("github-issue-row");
      expect(rows[0]?.getAttribute("data-item-id")).toBe(String(dataB.issues[0]?.number));
    });
    expect((screen.getByTestId("github-search-input") as HTMLInputElement).value).toBe("");

    const settleSlowA = resolveSlowA;
    if (settleSlowA) {
      settleSlowA({
        connection: connected,
        sync: null,
        issues: dataA.issues,
      });
    }

    await waitFor(() => {
      const rows = screen.getAllByTestId("github-issue-row");
      expect(rows.length).toBe(GITHUB_PAGE_SIZE);
      expect(rows[0]?.getAttribute("data-item-id")).toBe(String(dataB.issues[0]?.number));
    });

    fireEvent.click(screen.getByTestId("switch-project-a"));
    await waitFor(() =>
      expect((screen.getByTestId("github-search-input") as HTMLInputElement).value).toBe("#2050"),
    );

    const guard = createStaleRequestGuard();
    const token1 = guard.begin("p-a:1");
    const token2 = guard.begin("p-b:2");
    expect(guard.isCurrent(token1)).toBe(false);
    expect(guard.isCurrent(token2)).toBe(true);
  });

  it("G4: paginates 170/70 and 1,000/1,000 at 50/page, finds last-page #2001/#4001 from page 1, and labels synced scope honestly", async () => {
    const baseData = makeDataset(projectA.id, 170, 70);
    const { client } = buildGithubTestClient({
      issuesByProject: { [projectA.id]: baseData.issues },
      prsByProject: { [projectA.id]: baseData.prs },
    });

    renderWithClient(<ProjectGithub project={projectA} />, client, { withRouter: true });

    const seenIssueIds: string[] = [];
    for (let page = 1; page <= 4; page += 1) {
      const rows = await screen.findAllByTestId("github-issue-row");
      expect(rows.length).toBe(page === 4 ? 20 : 50);
      expect(screen.getByTestId(`github-page-${page}`).getAttribute("aria-current")).toBe("page");
      for (const row of rows) {
        seenIssueIds.push(row.getAttribute("data-item-id") ?? "");
      }
      if (page < 4) {
        fireEvent.click(screen.getByTestId("github-page-next"));
      }
    }
    expect(seenIssueIds).toHaveLength(170);
    expect(new Set(seenIssueIds).size).toBe(170);

    const scopeNotice = screen.getByTestId("github-scope-notice");
    expect(scopeNotice.getAttribute("data-truncated")).toBe("possible");
    expect(scopeNotice.textContent).toContain("170 synced issues");
    expect(scopeNotice.textContent).toContain("repo total unknown");
    expect(scopeNotice.textContent).not.toContain("전체");

    fireEvent.click(screen.getByTestId("github-tab-prs"));
    const seenPrIds: string[] = [];
    for (let page = 1; page <= 2; page += 1) {
      const rows = await screen.findAllByTestId("github-pr-row");
      expect(rows.length).toBe(page === 2 ? 20 : 50);
      for (const row of rows) {
        seenPrIds.push(row.getAttribute("data-item-id") ?? "");
      }
      if (page < 2) {
        fireEvent.click(screen.getByTestId("github-page-next"));
      }
    }
    expect(seenPrIds).toHaveLength(70);
    expect(new Set(seenPrIds).size).toBe(70);

    const largeData = makeDataset(projectB.id, 1000, 1000);
    const largeClient = buildGithubTestClient({
      issuesByProject: { [projectB.id]: largeData.issues },
      prsByProject: { [projectB.id]: largeData.prs },
    });

    resetProjectNavigationState();
    const view = renderWithClient(<ProjectGithub project={projectB} />, largeClient.client, {
      withRouter: true,
    });
    const scope = within(view.container);
    await scope.findAllByTestId("github-issue-row");
    expect(scope.getByTestId("github-page-20")).toBeTruthy();

    fireEvent.change(scope.getByTestId("github-search-input"), { target: { value: "#2001" } });
    const foundIssue = scope.getAllByTestId("github-issue-row");
    expect(foundIssue).toHaveLength(1);
    expect(foundIssue[0]?.getAttribute("data-item-id")).toBe("2001");

    fireEvent.click(scope.getByTestId("github-tab-prs"));
    await scope.findAllByTestId("github-pr-row");
    expect(scope.getByTestId("github-page-20")).toBeTruthy();

    fireEvent.change(scope.getByTestId("github-search-input"), { target: { value: "#4001" } });
    const foundPr = scope.getAllByTestId("github-pr-row");
    expect(foundPr).toHaveLength(1);
    expect(foundPr[0]?.textContent).toContain("#4001");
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

  it("R1: retries ONLY list GET on offline/refetch list error without calling sync or mutations", async () => {
    const data = makeDataset(projectA.id, 3, 2);
    const { client, spies } = buildGithubTestClient({
      issuesByProject: { [projectA.id]: data.issues },
      prsByProject: { [projectA.id]: data.prs },
    });

    let failListOnce = true;
    const baseIssues = client.github.issues;
    client.github.issues = vi.fn(
      async (
        pid: string,
        state?: "open" | "closed" | "all",
      ): ReturnType<CodeDenClient["github"]["issues"]> => {
        if (failListOnce) {
          failListOnce = false;
          throw new Error("Network disconnected");
        }
        return baseIssues(pid, state);
      },
    );

    renderWithClient(<ProjectGithub project={projectA} />, client, { withRouter: true });

    const listErr = await screen.findByTestId("github-list-error");
    expect(listErr.textContent).toContain("Network disconnected");
    expect(client.github.issues).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("github-list-retry"));
    const rows = await screen.findAllByTestId("github-issue-row");
    expect(rows).toHaveLength(3);
    expect(client.github.issues).toHaveBeenCalledTimes(2);
    expect(spies.sync).not.toHaveBeenCalled();
    expect(spies.merge).not.toHaveBeenCalled();
    expect(spies.startSession).not.toHaveBeenCalled();
  });

  it("U1: applies 12px right chevron spacing token, mobile touch target classes, and non-overflow wrapping on long titles", async () => {
    const longIssue = makeIssue(projectA.id, 9001, {
      title: "VeryLongUnbrokenTitleSegmentWithoutSpacesThatMustWrapCleanlyAt390pxViewportWidth",
    });
    const longPr = makePr(projectA.id, 9002, {
      title: "VeryLongUnbrokenPullRequestTitleSegmentWithoutSpacesThatMustWrapCleanlyAt390px",
    });
    const { client } = buildGithubTestClient({
      issuesByProject: { [projectA.id]: [longIssue] },
      prsByProject: { [projectA.id]: [longPr] },
    });

    renderWithClient(<ProjectGithub project={projectA} />, client, { withRouter: true });
    await screen.findAllByTestId("github-issue-row");

    expect(screen.getByTestId("project-github").className).toContain("overflow-x-clip");
    const issueChevronBtn = screen.getByTestId("issue-detail-open-9001");
    expect(issueChevronBtn.className).toContain("pr-[var(--s3u)]");
    expect(issueChevronBtn.className).toContain("max-sm:min-h-11");

    fireEvent.click(screen.getByTestId("github-tab-prs"));
    const prRowBtn = await screen.findByTestId("github-pr-row");
    expect(prRowBtn.className).toContain("pr-[var(--s3u)]");
    expect(prRowBtn.className).toContain("min-h-11");
  });
});
