import {
  FactoryLimits,
  type FactoryPrEntry,
  FactoryStatus,
  type FactoryWorkItem,
  type Session,
} from "@codeden/contracts";
import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { PipelineBoard } from "@/components/factory-view/pipeline-board";
import { type SessionInfo, viewPipeline } from "@/components/factory-view/stages";
import { createMockClient } from "@/lib/api/mock";
import { FactoryViewPage } from "@/routes/factory-view";
import { renderWithClient } from "./utils";

const NOW = new Date(2026, 10, 14, 15, 0, 0).getTime();
const minutesAgo = (m: number) => new Date(NOW - m * 60_000).toISOString();

function item(id: string, n: number, patch: Partial<FactoryWorkItem> = {}): FactoryWorkItem {
  return {
    id,
    title: `Item ${n}`,
    workKey: `issue:${n}`,
    issue: { number: n, url: `https://github.com/acme/shop/issues/${n}` },
    pr: null,
    score: null,
    sessionId: null,
    reviewerSessionId: null,
    activeSessionId: null,
    stage: "verifying",
    step: "review",
    type: "feature",
    trust: "trusted",
    author: "octocat",
    source: "issue",
    specApproval: null,
    attempts: 0,
    reason: null,
    note: null,
    failureKind: null,
    stepSince: minutesAgo(30),
    mergedAt: null,
    finishedAt: null,
    checks: null,
    ownedPr: null,
    recovering: false,
    cost: null,
    updatedAt: minutesAgo(30),
    ...patch,
  };
}

function prEntry(itemId: string, n: number, patch: Partial<FactoryPrEntry> = {}): FactoryPrEntry {
  return {
    itemId,
    title: `PR ${n}`,
    pr: { number: n, url: `https://github.com/acme/shop/pull/${n}`, state: "open" },
    state: "waiting_for_you",
    queuePosition: null,
    note: null,
    ...patch,
  };
}

function emptyStatus(patch: Partial<FactoryStatus> = {}): FactoryStatus {
  return FactoryStatus.parse({
    projectId: "p-storefront",
    mode: "software_factory",
    experimental: true,
    loopState: "idle",
    pausedReason: null,
    killSwitch: false,
    globalKillSwitch: false,
    limits: FactoryLimits.parse({ dailyBudget: { usd: 20 } }),
    tuning: {},
    spendToday: { usd: 0, tokens: 0 },
    mergesToday: 0,
    consecutiveFailures: 0,
    activeSessions: 0,
    backlog: [],
    inProgress: [],
    mergeChecks: [],
    recent: [],
    viewRecent: [],
    pullRequests: [],
    visionExists: true,
    lastDigest: null,
    lastTickAt: null,
    ...patch,
  });
}

function mockWideViewport() {
  vi.spyOn(window, "matchMedia").mockImplementation(
    (query) =>
      ({
        matches: true,
        media: query,
        addEventListener: () => {},
        removeEventListener: () => {},
      }) as unknown as MediaQueryList,
  );
}

describe("Factory View scope clarity (#658)", () => {
  it("distinguishes refreshing, empty-with-active-project-sessions, and genuinely idle states", async () => {
    const f = emptyStatus();
    const p = viewPipeline(f, new Map(), NOW);

    const refreshingView = renderWithClient(
      <PipelineBoard
        f={f}
        pipeline={p}
        now={NOW}
        onOpen={() => {}}
        refreshing={true}
        activeProjectSessionsCount={2}
      />,
      undefined,
      { withRouter: true },
    );
    const refreshingBanner = await screen.findByTestId("factory-view-scope-banner");
    expect(refreshingBanner.dataset.scope).toBe("refreshing");
    expect(refreshingBanner.textContent).toContain("Refreshing factory pipeline");
    refreshingView.unmount();

    const activeProjectView = renderWithClient(
      <PipelineBoard
        f={f}
        pipeline={p}
        now={NOW}
        onOpen={() => {}}
        refreshing={false}
        activeProjectSessionsCount={2}
      />,
      undefined,
      { withRouter: true },
    );
    const activeBanner = await screen.findByTestId("factory-view-scope-banner");
    expect(activeBanner.dataset.scope).toBe("project-active");
    expect(activeBanner.textContent).toContain("No factory-owned work in progress");
    expect(activeBanner.textContent).toContain("2 active project sessions outside the factory");
    const link = within(activeBanner).getByRole("link", { name: "View project activity" });
    expect(link.getAttribute("href")).toBe("/projects/p-storefront");
    expect(screen.queryAllByTestId("factory-view-card")).toHaveLength(0);
    activeProjectView.unmount();

    renderWithClient(
      <PipelineBoard
        f={f}
        pipeline={p}
        now={NOW}
        onOpen={() => {}}
        refreshing={false}
        activeProjectSessionsCount={0}
      />,
      undefined,
      { withRouter: true },
    );
    const idleBanner = await screen.findByTestId("factory-view-scope-banner");
    expect(idleBanner.dataset.scope).toBe("idle");
    expect(idleBanner.textContent).toContain("No active project work");
  });

  it("counts only active non-factory agent sessions on FactoryViewPage without turning PM sessions into factory cards", async () => {
    mockWideViewport();
    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    const project = baseSnapshot.projects.find((p) => p.id === "p-storefront");
    expect(project).toBeTruthy();
    const template = baseSnapshot.sessions.find((s) => s.projectId === "p-storefront") as Session;
    const customSessions: Session[] = [
      { ...template, id: "s-pm", role: "pm", status: "running", projectId: "p-storefront" },
      { ...template, id: "s-agent-1", role: "agent", status: "running", projectId: "p-storefront" },
      { ...template, id: "s-agent-2", role: "agent", status: "waiting", projectId: "p-storefront" },
      { ...template, id: "s-done", role: "agent", status: "completed", projectId: "p-storefront" },
      { ...template, id: "s-other", role: "agent", status: "running", projectId: "p-other" },
    ];
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...baseSnapshot,
      projects: baseSnapshot.projects.map((p) =>
        p.id === "p-storefront" ? { ...p, autonomyMode: "software_factory" as const } : p,
      ),
      sessions: customSessions,
    });
    vi.spyOn(client.factory, "status").mockResolvedValue(emptyStatus());

    renderWithClient(<FactoryViewPage projectId="p-storefront" />, client, { withRouter: true });

    await waitFor(() => {
      const banner = screen.getByTestId("factory-view-scope-banner");
      expect(banner.dataset.scope).toBe("project-active");
      expect(banner.textContent).toContain("No factory-owned work in progress");
      expect(banner.textContent).toContain("2 active project sessions outside the factory");
      expect(
        within(banner).getByRole("link", { name: "View project activity" }).getAttribute("href"),
      ).toBe("/projects/p-storefront");
    });
    expect(screen.queryAllByTestId("factory-view-card")).toHaveLength(0);
  });

  it("renders a single non-duplicated active owner/reviewer label on linked issue/PR cards", async () => {
    const reviewItem = item("rev-1", 41, {
      stage: "verifying",
      step: "review",
      pr: { number: 410, url: "https://github.com/acme/shop/pull/410", state: "open" },
      sessionId: "s-builder",
      reviewerSessionId: "s-reviewer",
      activeSessionId: "s-reviewer",
    });
    const buildItem = item("bld-1", 42, {
      stage: "building",
      step: "implement",
      sessionId: "s-builder",
      activeSessionId: "s-builder",
    });
    const f = emptyStatus({ inProgress: [reviewItem, buildItem] });
    const sessions = new Map<string, SessionInfo>([
      ["s-builder", { status: "running", progress: "Writing fix", provider: "Codex" }],
      [
        "s-reviewer",
        {
          status: "running",
          progress: "Reviewing diff",
          provider: "Claude Code",
          workKey: "factory:review:410",
        },
      ],
    ]);
    const p = viewPipeline(f, sessions, NOW);
    expect(p.stages.reviewing[0]?.ownerLabel).toBe("Reviewer · Claude Code");
    expect(p.stages.building[0]?.ownerLabel).toBe("Builder · Codex");

    renderWithClient(<PipelineBoard f={f} pipeline={p} now={NOW} onOpen={() => {}} />, undefined, {
      withRouter: true,
    });
    const ownerPills = await screen.findAllByTestId("factory-view-card-owner");
    expect(ownerPills.map((el) => el.textContent)).toEqual([
      "Builder · Codex",
      "Reviewer · Claude Code",
    ]);
  });
});

describe("Factory View Needs you vs non-actionable waits & superseded stops (#656)", () => {
  it("keeps draft PRs, prerequisite waits, and superseded duplicates out of Needs you while preserving genuine Needs you items", async () => {
    const draftPrRef = {
      number: 501,
      url: "https://github.com/acme/shop/pull/501",
      state: "draft" as const,
    };
    const depPrRef = {
      number: 502,
      url: "https://github.com/acme/shop/pull/502",
      state: "open" as const,
    };
    const failPrRef = {
      number: 503,
      url: "https://github.com/acme/shop/pull/503",
      state: "open" as const,
    };

    const f = emptyStatus({
      inProgress: [
        item("draft-verifying", 51, {
          stage: "verifying",
          step: "review",
          pr: draftPrRef,
          ownedPr: draftPrRef,
        }),
        item("dep-blocked", 52, {
          stage: "verifying",
          step: "review",
          pr: depPrRef,
          ownedPr: depPrRef,
          note: "Waiting on prerequisite PR #40",
        }),
        item("spec-wait", 53, {
          stage: "building",
          step: "analyze",
          specApproval: "pending",
        }),
      ],
      recent: [
        item("draft-stopped", 54, {
          stage: "failed",
          step: "stopped",
          failureKind: "checks",
          pr: { ...draftPrRef, number: 504 },
          ownedPr: { ...draftPrRef, number: 504 },
          reason: "Draft pull request is not ready for checks",
          finishedAt: minutesAgo(20),
        }),
        item("superseded-dup", 55, {
          stage: "failed",
          step: "stopped",
          failureKind: "checks",
          reason: "Intentionally stopped: duplicate of #42",
          finishedAt: minutesAgo(15),
        }),
        item("genuine-fail", 56, {
          stage: "failed",
          step: "stopped",
          failureKind: "checks",
          attempts: 2,
          pr: failPrRef,
          ownedPr: failPrRef,
          reason: "Merge checks failed after 2 review rounds",
          finishedAt: minutesAgo(10),
        }),
      ],
      pullRequests: [
        prEntry("draft-verifying", 501, { pr: draftPrRef, state: "waiting_for_you" }),
        prEntry("dep-blocked", 502, {
          pr: depPrRef,
          state: "waiting_for_you",
          note: "Waiting on prerequisite PR #40",
        }),
        prEntry("genuine-fail", 503, { pr: failPrRef, state: "waiting_for_you" }),
      ],
    });

    const p = viewPipeline(f, new Map(), NOW);
    expect(p.needsYou.map((c) => c.item.id)).toEqual(["spec-wait", "genuine-fail"]);
    expect(p.needsPerson).toBe(2);
    expect(p.failed).toBe(1);
    expect(p.stages.reviewing.map((c) => c.item.id)).toEqual([
      "draft-verifying",
      "dep-blocked",
      "draft-stopped",
    ]);
    expect(p.stages.reviewing.map((c) => [c.item.id, c.state, c.waitBadge])).toEqual([
      ["draft-verifying", "waiting", "Draft PR"],
      ["dep-blocked", "waiting", "Blocked by PR #40"],
      ["draft-stopped", "waiting", "Draft PR"],
    ]);
    expect(p.superseded).toHaveLength(1);
    expect(p.superseded[0]).toMatchObject({
      item: { id: "superseded-dup" },
      originalRef: "#42",
      label: "Superseded by #42",
    });

    renderWithClient(<PipelineBoard f={f} pipeline={p} now={NOW} onOpen={() => {}} />, undefined, {
      withRouter: true,
    });
    const needsLane = await screen.findByTestId("factory-view-needs-you");
    expect(within(needsLane).queryByText(/#51/)).toBeNull();
    expect(within(needsLane).queryByText(/#52/)).toBeNull();
    expect(within(needsLane).queryByText(/#54/)).toBeNull();
    expect(within(needsLane).queryByText(/#55/)).toBeNull();
    expect(within(needsLane).getByText(/#53/)).toBeTruthy();
    expect(within(needsLane).getByText(/#56/)).toBeTruthy();

    const waitBadges = screen.getAllByTestId("factory-view-card-wait").map((el) => el.textContent);
    expect(waitBadges).toEqual(["Draft PR", "Blocked by PR #40", "Draft PR"]);

    const supersededStrip = screen.getByTestId("factory-view-superseded");
    expect(supersededStrip.textContent).toContain("#55");
    expect(supersededStrip.textContent).toContain("Superseded by #42");
  });

  it("keeps escalated items and technical duplicate/dependency failures in Needs you", () => {
    const escalatedPrRef = {
      number: 601,
      url: "https://github.com/acme/shop/pull/601",
      state: "open" as const,
    };
    const dupFailPrRef = {
      number: 602,
      url: "https://github.com/acme/shop/pull/602",
      state: "open" as const,
    };
    const depCheckFailPrRef = {
      number: 603,
      url: "https://github.com/acme/shop/pull/603",
      state: "open" as const,
    };

    const f = emptyStatus({
      inProgress: [
        item("escalated-superseded-pr", 61, {
          stage: "escalated",
          step: "review",
          pr: escalatedPrRef,
          ownedPr: null,
          reason: "Escalated after superseded PR #601",
        }),
      ],
      recent: [
        item("duplicate-key-fail", 62, {
          stage: "failed",
          step: "stopped",
          failureKind: "checks",
          pr: dupFailPrRef,
          ownedPr: dupFailPrRef,
          reason: "Migration failed: duplicate key value violates unique constraint",
          finishedAt: minutesAgo(12),
        }),
        item("dep-check-fail", 63, {
          stage: "failed",
          step: "stopped",
          failureKind: "checks",
          pr: depCheckFailPrRef,
          ownedPr: depCheckFailPrRef,
          reason: "Dependency check failed: vulnerability found in lockfile",
          finishedAt: minutesAgo(8),
        }),
      ],
      pullRequests: [
        prEntry("escalated-superseded-pr", 601, {
          pr: escalatedPrRef,
          state: "superseded",
          note: "Superseded by PR #699",
        }),
        prEntry("duplicate-key-fail", 602, {
          pr: dupFailPrRef,
          state: "waiting_for_you",
        }),
        prEntry("dep-check-fail", 603, {
          pr: depCheckFailPrRef,
          state: "waiting_for_you",
        }),
      ],
    });

    const p = viewPipeline(f, new Map(), NOW);
    expect(p.needsYou.map((c) => c.item.id)).toEqual([
      "escalated-superseded-pr",
      "duplicate-key-fail",
      "dep-check-fail",
    ]);
    expect(p.needsPerson).toBe(3);
    expect(p.superseded).toHaveLength(0);
    expect(p.stages.reviewing).toHaveLength(0);
    expect(p.failed).toBe(2);
    expect(p.needsYou.map((c) => [c.item.id, c.state, c.waitBadge])).toEqual([
      ["escalated-superseded-pr", "person", null],
      ["duplicate-key-fail", "failed", null],
      ["dep-check-fail", "failed", null],
    ]);
  });

  it("keeps retried live items, stuck draft PRs, and no-PR failures visible and avoids stale builder badges on merged cards", () => {
    const oldPrRef = {
      number: 701,
      url: "https://github.com/acme/shop/pull/701",
      state: "open" as const,
    };
    const stuckDraftRef = {
      number: 702,
      url: "https://github.com/acme/shop/pull/702",
      state: "draft" as const,
    };
    const mergedPrRef = {
      number: 703,
      url: "https://github.com/acme/shop/pull/703",
      state: "merged" as const,
    };

    const f = emptyStatus({
      inProgress: [
        item("retried-building", 71, {
          stage: "building",
          step: "implement",
          pr: null,
          ownedPr: null,
          reason: "Retried",
          sessionId: "s-builder",
          activeSessionId: "s-builder",
        }),
        item("retried-spec-wait", 72, {
          stage: "building",
          step: "analyze",
          pr: null,
          ownedPr: null,
          reason: "Retried",
          specApproval: "pending",
        }),
      ],
      recent: [
        item("stuck-draft", 73, {
          stage: "failed",
          step: "stopped",
          failureKind: "stuck",
          pr: stuckDraftRef,
          ownedPr: stuckDraftRef,
          reason: "Stuck after rebuild",
          finishedAt: minutesAgo(10),
        }),
        item("no-pr-dep-text", 74, {
          stage: "failed",
          step: "stopped",
          failureKind: "checks",
          pr: null,
          ownedPr: null,
          reason: "Waiting on prerequisite PR #40 before merge checks can pass",
          finishedAt: minutesAgo(10),
        }),
        item("merged-card", 75, {
          stage: "merged",
          step: "done",
          pr: mergedPrRef,
          sessionId: "s-old-builder",
          activeSessionId: null,
          mergedAt: minutesAgo(5),
        }),
      ],
      pullRequests: [
        prEntry("retried-building", 701, {
          pr: oldPrRef,
          state: "superseded",
          note: "Superseded: closes once the new pull request is open",
        }),
        prEntry("retried-spec-wait", 704, {
          pr: { ...oldPrRef, number: 704 },
          state: "superseded",
          note: "Superseded: closes once the new pull request is open",
        }),
        prEntry("stuck-draft", 702, {
          pr: stuckDraftRef,
          state: "stuck",
        }),
      ],
    });

    const sessions = new Map<string, SessionInfo>([
      ["s-builder", { status: "running", progress: "Rebuilding", provider: "Codex" }],
      ["s-old-builder", { status: "completed", progress: null, provider: "Codex" }],
    ]);

    const p = viewPipeline(f, sessions, NOW);
    expect(p.superseded).toHaveLength(0);
    expect(p.stages.building.map((c) => c.item.id)).toEqual(["retried-building"]);
    expect(p.needsYou.map((c) => [c.item.id, c.need?.kind, c.state])).toEqual([
      ["retried-spec-wait", "approve_spec", "person"],
      ["stuck-draft", "retry", "person"],
      ["no-pr-dep-text", "retry_or_dismiss", "failed"],
    ]);
    expect(p.stages.merged.map((c) => [c.item.id, c.ownerLabel])).toEqual([
      ["merged-card", "Author @octocat"],
    ]);
  });
});
