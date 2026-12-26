import {
  type Capabilities,
  FactoryLimits,
  FactoryStatus,
  PostMergeState,
  PostMergeWatch,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { type ReactNode, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AutonomyDialog } from "@/components/factory/autonomy-dialog";
import { FactoryPanel } from "@/components/factory/factory-panel";
import { LimitsEditor, type TuningDraft } from "@/components/factory/limits-editor";
import { stepHelp } from "@/components/factory/meta";
import { PostMergeWatchCard, pausedReasonLabel } from "@/components/factory/post-merge-watch";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { modeErrorText } from "@/lib/factory";
import { useLocaleStore } from "@/stores/locale";

const initialLanguage = useLocaleStore.getState().language;

beforeEach(() => {
  useLocaleStore.setState({ language: "ko" });
});

afterEach(() => {
  useLocaleStore.setState({ language: initialLanguage });
  vi.restoreAllMocks();
});

function capabilitiesWithWatch(available: boolean): Capabilities {
  return {
    schema: 1,
    items: {
      "factory.regression_watch": available
        ? { state: "available" }
        : { state: "unavailable", reason: "disabled" },
    },
  };
}

function renderWithApp(ui: ReactNode, client = createMockClient(), caps?: Capabilities) {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false, staleTime: Number.POSITIVE_INFINITY },
      mutations: { retry: false },
    },
  });
  if (caps) {
    queryClient.setQueryData(["snapshot"], { capabilities: caps, sessions: [], projects: [] });
  }
  const rootRoute = createRootRoute({ component: () => <>{ui}</> });
  const router = createRouter({
    routeTree: rootRoute,
    history: createMemoryHistory({ initialEntries: ["/"] }),
  });
  return {
    queryClient,
    ...render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </ClientProvider>
      </QueryClientProvider>,
    ),
  };
}

function StatefulLimitsEditor({
  initial,
  onChange,
}: {
  initial: FactoryLimits;
  onChange: (l: FactoryLimits) => void;
}) {
  const [draft, setDraft] = useState(initial);
  const [tuning, setTuning] = useState<TuningDraft>({
    requireCi: true,
    auditCommand: null,
    maxFixAttempts: 2,
    watchTimeoutMin: 30,
    learnFromReviews: true,
    spotCheckPercent: 0,
    minBacklog: 0,
    discoveryIntervalMin: 360,
    discoveryPerRound: 3,
    maxIssuesPerRound: 3,
    scoutProvider: "auto" as const,
    scoutModel: null,
    builderProvider: "auto" as const,
    builderModel: null,
    docsBuilderProvider: "auto" as const,
    docsBuilderModel: null,
    reviewerProvider: "auto" as const,
    reviewerModel: null,
    reviewerFallback: "builder" as const,
  });
  return (
    <LimitsEditor
      limits={draft}
      tuning={tuning}
      onTuningChange={setTuning}
      onChange={(next) => {
        setDraft(next);
        onChange(next);
      }}
    />
  );
}

function makeProject() {
  return {
    id: "proj-1",
    name: "Demo",
    slug: "demo",
    path: "/tmp/demo",
    isGitRepo: true,
    defaultBranch: "main",
    defaultProvider: null,
    defaultModel: null,
    defaultEffort: null,
    autonomy: null,
    kind: "github" as const,
    github: {
      owner: "acme",
      repo: "demo",
      remoteUrl: "https://github.com/acme/demo.git",
      defaultBranch: "main",
    },
    autonomyMode: "software_factory" as const,
    visionPath: ".codeden/VISION.md",
    factoryLimits: FactoryLimits.parse({
      dailyBudget: { usd: 20 },
      mainCiWatchSeconds: 3600,
    }),
    killSwitch: false,
    timezone: null,
    agentCiEnv: true,
    execution: { backend: "local" as const },
    pinned: false,
    sortOrder: 0,
    archivedAt: null,
    createdAt: "2026-12-01T00:00:00.000Z",
    updatedAt: "2026-12-01T00:00:00.000Z",
  };
}

function makeStatus(overrides: Partial<FactoryStatus> = {}): FactoryStatus {
  return FactoryStatus.parse({
    projectId: "proj-1",
    mode: "software_factory",
    experimental: true,
    loopState: "paused",
    pausedReason: "regression",
    killSwitch: false,
    globalKillSwitch: false,
    limits: FactoryLimits.parse({ dailyBudget: { usd: 20 } }),
    tuning: {},
    wip: { openPrs: 0, limit: 2, holding: false },
    spendToday: { tokens: 0, usd: 0 },
    mergesToday: 1,
    consecutiveFailures: 1,
    activeSessions: 0,
    backlog: [],
    inProgress: [],
    mergeChecks: [],
    recent: [],
    ignored: [],
    visionExists: true,
    lastDigest: null,
    lastTickAt: null,
    ...overrides,
  });
}

describe("post-merge watch contracts and copy", () => {
  it("parses strict PostMergeWatch settings and rejects unknown keys", () => {
    expect(PostMergeWatch.parse({})).toEqual({
      enabled: false,
      environments: [],
      healthUrl: null,
      migrationPaths: null,
    });
    expect(
      PostMergeWatch.safeParse({
        enabled: true,
        unexpectedKey: true,
      }).success,
    ).toBe(false);
  });

  it("keeps unknown future PostMergeState values readable", async () => {
    const parsed = PostMergeState.parse({
      result: "future_state",
      source: "future_signal",
      humanReason: "future_reason",
      revert: {
        number: 99,
        url: "https://github.com/acme/demo/pull/99",
        check: "future_check",
      },
    });
    renderWithApp(<PostMergeWatchCard postMerge={parsed} />);
    expect((await screen.findByTestId("factory-post-merge-status")).textContent).toBe("확인 못 함");
    expect(screen.getByTestId("factory-post-merge-reason").textContent).toBe("확인 못 함");
    expect(screen.getByTestId("factory-post-merge-revert-check").textContent).toBe("확인 못 함");
    expect(screen.getByText("실패 신호: 확인 못 함")).toBeTruthy();
  });

  it("documents post-merge watch truthfully in merge help and error messages", () => {
    const help = stepHelp("merge", null, true);
    expect(help).toContain("draft revert pull request");
    expect(help).toContain("pauses the factory");
    expect(help).not.toContain("a regression opens a revert and pauses the factory");
    expect(modeErrorText(new ApiRequestError(403, "owner_required", "forbidden"))).toContain(
      "owner",
    );
    expect(modeErrorText(new ApiRequestError(503, "capability_unavailable", "disabled"))).toContain(
      "turned off",
    );
    expect(pausedReasonLabel("regression", true)).not.toContain("Paused: regression");
    expect(pausedReasonLabel("daily_budget", true)).toBe("Paused: daily_budget");
    expect(pausedReasonLabel("daily budget reached", true, "paused")).toBe(
      "paused: daily budget reached",
    );
    expect(
      FactoryLimits.parse({
        dailyBudget: { usd: 10 },
        postMergeWatch: { unexpected: 123 },
      }).postMergeWatch,
    ).toBeUndefined();
  });
});

describe("post-merge watch UI", () => {
  it("hides settings when capability is disabled and shows them when available", async () => {
    const limits = FactoryLimits.parse({
      dailyBudget: { usd: 20 },
      mainCiWatchSeconds: 1800,
    });
    const onChange = vi.fn();
    const { unmount } = renderWithApp(
      <LimitsEditor limits={limits} onChange={onChange} />,
      createMockClient(),
      capabilitiesWithWatch(false),
    );
    await screen.findByTestId("limits-editor");
    expect(screen.queryByTestId("factory-post-merge-settings")).toBeNull();
    unmount();

    renderWithApp(
      <StatefulLimitsEditor initial={limits} onChange={onChange} />,
      createMockClient(),
      capabilitiesWithWatch(true),
    );
    expect(await screen.findByTestId("factory-post-merge-settings")).toBeTruthy();
    fireEvent.click(screen.getByTestId("factory-post-merge-toggle"));
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({
        postMergeWatch: expect.objectContaining({ enabled: true }),
      }),
    );
    fireEvent.change(screen.getByTestId("factory-post-merge-environments"), {
      target: { value: "production, staging" },
    });
    fireEvent.change(screen.getByTestId("factory-post-merge-health-url"), {
      target: { value: "https://example.com/health" },
    });
    fireEvent.change(screen.getByTestId("factory-post-merge-duration"), {
      target: { value: "45" },
    });
    fireEvent.click(screen.getByTestId("factory-post-merge-no-migrations"));
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({
        mainCiWatchSeconds: 2700,
        postMergeWatch: expect.objectContaining({
          environments: ["production", "staging"],
          healthUrl: "https://example.com/health",
          migrationPaths: [],
        }),
      }),
    );
  });

  it("omits postMergeWatch when unchanged or disabled on AutonomyDialog save", async () => {
    const base = createMockClient();
    const setMode = vi.fn(async (projectId: string, req: { mode: "software_factory" }) => ({
      projectId,
      mode: req.mode,
      limits: makeProject().factoryLimits,
      experimental: true,
    }));
    const client = {
      ...base,
      factory: {
        ...base.factory,
        vision: async () => ({
          projectId: "proj-1",
          path: ".codeden/VISION.md",
          exists: true,
          vision: "# Vision",
          rev: "r1",
          updatedAt: "2026-12-01T00:00:00.000Z",
        }),
        status: async () => makeStatus(),
        setMode,
      },
    };
    const projectWithEnabledWatch = {
      ...makeProject(),
      factoryLimits: FactoryLimits.parse({
        dailyBudget: { usd: 20 },
        mainCiWatchSeconds: 3600,
        postMergeWatch: {
          enabled: true,
          environments: ["production"],
          healthUrl: null,
          migrationPaths: [],
        },
      }),
    };
    const { unmount } = renderWithApp(
      <AutonomyDialog project={projectWithEnabledWatch} open onOpenChange={() => undefined} />,
      client,
      capabilitiesWithWatch(false),
    );
    const saveBtn = await screen.findByRole("button", { name: /저장|Save/ });
    await waitFor(() => expect((saveBtn as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(saveBtn);
    await waitFor(() => expect(setMode).toHaveBeenCalledTimes(1));
    const disabledPayload = setMode.mock.calls[0]?.[1] as { limits?: Record<string, unknown> };
    expect(disabledPayload.limits).not.toHaveProperty("postMergeWatch");
    unmount();

    setMode.mockClear();
    const unchanged = renderWithApp(
      <AutonomyDialog project={projectWithEnabledWatch} open onOpenChange={() => undefined} />,
      client,
      capabilitiesWithWatch(true),
    );
    await screen.findByTestId("factory-post-merge-settings");
    const unchangedSave = screen.getByRole("button", { name: /저장|Save/ });
    await waitFor(() => expect((unchangedSave as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(unchangedSave);
    await waitFor(() => expect(setMode).toHaveBeenCalledTimes(1));
    const unchangedPayload = setMode.mock.calls[0]?.[1] as { limits?: Record<string, unknown> };
    expect(unchangedPayload.limits).not.toHaveProperty("postMergeWatch");
    unchanged.unmount();

    setMode.mockClear();
    renderWithApp(
      <AutonomyDialog project={makeProject()} open onOpenChange={() => undefined} />,
      client,
      capabilitiesWithWatch(true),
    );
    fireEvent.click(await screen.findByTestId("factory-post-merge-toggle"));
    const enabledSaveBtn = screen.getByRole("button", { name: /저장|Save/ });
    await waitFor(() => expect((enabledSaveBtn as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(enabledSaveBtn);
    await waitFor(() => expect(setMode).toHaveBeenCalledTimes(1));
    const enabledPayload = setMode.mock.calls[0]?.[1] as {
      limits?: { postMergeWatch?: { enabled: boolean } };
    };
    expect(enabledPayload.limits?.postMergeWatch?.enabled).toBe(true);
  });

  it("renders regression pause reason, resume button, watching/unknown badges, and safe revert PR links", async () => {
    const base = createMockClient();
    const client = {
      ...base,
      factory: {
        ...base.factory,
        getGlobalKillSwitch: async () => ({ killSwitch: false, killSwitchRevision: 1 }),
        status: async () =>
          makeStatus({
            inProgress: [
              {
                id: "item-watch",
                title: "Watching deploy",
                workKey: "issue:acme/demo#10",
                issue: null,
                pr: null,
                score: null,
                sessionId: null,
                reviewerSessionId: null,
                activeSessionId: null,
                stage: "watching",
                step: "merge",
                type: "bug",
                trust: "trusted",
                author: null,
                source: "issue",
                specApproval: null,
                attempts: 0,
                reason: null,
                note: null,
                failureKind: null,
                stepSince: null,
                mergedAt: null,
                finishedAt: null,
                ownedPr: null,
                recovering: false,
                checks: null,
                cost: null,
                postMerge: {
                  result: "watching",
                  source: null,
                  since: "2026-12-26T00:00:00Z",
                  until: "2026-12-26T02:00:00Z",
                  humanReason: null,
                  deploymentRecord: null,
                  revert: null,
                },
                updatedAt: "2026-12-26T00:00:00.000Z",
              },
            ],
            recent: [
              {
                id: "item-failed",
                title: "Broken deploy",
                workKey: "issue:acme/demo#11",
                issue: null,
                pr: null,
                score: null,
                sessionId: null,
                reviewerSessionId: null,
                activeSessionId: null,
                stage: "merged",
                step: "done",
                type: "feature",
                trust: "trusted",
                author: null,
                source: "issue",
                specApproval: null,
                attempts: 0,
                reason: null,
                note: null,
                failureKind: null,
                stepSince: null,
                mergedAt: null,
                finishedAt: null,
                ownedPr: null,
                recovering: false,
                checks: null,
                cost: null,
                postMerge: {
                  result: "failed",
                  source: "deployment",
                  since: "2026-12-26T00:00:00Z",
                  until: "2026-12-26T02:00:00Z",
                  humanReason: "migration_changed",
                  deploymentRecord: "none",
                  revert: {
                    number: 42,
                    url: "https://github.com/acme/demo/pull/42",
                    check: "exact",
                  },
                },
                updatedAt: "2026-12-26T00:01:00.000Z",
              },
            ],
          }),
      },
    };
    const disabledView = renderWithApp(
      <FactoryPanel project={makeProject()} />,
      client,
      capabilitiesWithWatch(false),
    );
    const disabledBanner = await screen.findByTestId("factory-paused-banner");
    expect(disabledBanner.textContent).toContain("병합 뒤 실패가 확인돼 공장을 멈췄어요");
    expect(screen.getByRole("button", { name: /Resume/ })).toBeTruthy();
    expect(screen.queryByTestId("factory-post-merge-section")).toBeNull();
    disabledView.unmount();

    renderWithApp(<FactoryPanel project={makeProject()} />, client, capabilitiesWithWatch(true));
    const banner = await screen.findByTestId("factory-paused-banner");
    expect(banner.textContent).toContain("병합 뒤 실패가 확인돼 공장을 멈췄어요");
    expect(banner.textContent).not.toContain("Paused: regression");
    expect(screen.getByRole("button", { name: /Resume/ })).toBeTruthy();
    const section = screen.getByTestId("factory-post-merge-section");
    expect(section.textContent).toContain("감시 중");
    expect(section.textContent).toContain("실패 신호: 배포");
    expect(section.textContent).toContain("지정한 환경의 배포 기록이 없습니다.");
    expect(section.textContent).toContain("DB 마이그레이션");
    expect(screen.getByTestId("factory-post-merge-revert-link").textContent).toContain("#42");
    expect(screen.getByTestId("factory-post-merge-revert-check").textContent).toContain(
      "그대로 되돌리는 내용",
    );

    renderWithApp(
      <PostMergeWatchCard
        postMerge={{
          result: "failed",
          source: "ci",
          since: null,
          until: null,
          humanReason: null,
          deploymentRecord: null,
          revert: {
            number: 77,
            url: "javascript:alert(1)",
            check: "conflict",
          },
        }}
      />,
    );
    const unsafeLink = await screen.findByText("되돌리기 PR #77");
    expect(unsafeLink.tagName).toBe("SPAN");
  });
});
