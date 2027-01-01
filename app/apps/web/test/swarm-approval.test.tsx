import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SwarmApproval } from "@/components/orchestration/swarm-approval";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import type { CodeDenClient } from "@/lib/api/client";
import type {
  SwarmBatchDetail,
  SwarmBatchListResponse,
  SwarmBatchRetryResponse,
  SwarmBatchSliceDetail,
} from "@/lib/api/feature-apis";
import { ApiRequestError, createFetcher } from "@/lib/api/http";
import { httpOrchestrationApi } from "@/lib/api/http-orchestration";
import { createMockClient } from "@/lib/api/mock";
import type { ConnectionState } from "@/lib/api/realtime-socket";
import { startRealtime } from "@/lib/realtime";
import {
  dispatchSwarmBatchFrame,
  onSwarmBatchFrame,
  parseSwarmBatchFrame,
} from "@/lib/swarm-batch-events";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import sentWorkflow from "../../../../design/fixtures/pm-plan-workflow.json";
import { renderWithClient } from "./utils";

function makeBatch(overrides: Partial<SwarmBatchDetail> = {}): SwarmBatchDetail {
  return {
    batchId: "batch-1",
    planSha: "sha-v1",
    state: "proposed",
    baseOid: "abc1234",
    boardAvailable: true,
    slices: [
      {
        ref: "alpha",
        sliceId: "slice-alpha",
        attemptCount: 1,
        state: "scoped",
        status: "proposed",
        task: "Update alpha reporting",
        ownedPaths: ["alpha.ts"],
        acceptanceCommand: "pnpm test",
        provider: "claude",
        model: "claude-sonnet-4-5",
        effort: null,
        afRunId: null,
        retryable: false,
      },
      {
        ref: "beta",
        sliceId: "slice-beta",
        attemptCount: 1,
        state: "scoped",
        status: "proposed",
        task: "Update beta reporting",
        ownedPaths: ["beta.ts"],
        acceptanceCommand: "pnpm test",
        provider: "codex",
        model: "gpt-5-codex",
        effort: null,
        afRunId: null,
        retryable: false,
      },
      {
        ref: "gamma",
        sliceId: "slice-gamma",
        attemptCount: 1,
        state: "scoped",
        status: "proposed",
        task: "Update gamma reporting",
        ownedPaths: ["gamma.ts"],
        acceptanceCommand: "pnpm test",
        provider: "claude",
        model: "claude-sonnet-4-5",
        effort: null,
        afRunId: null,
        retryable: false,
      },
    ],
    ...overrides,
  };
}

function makePartialFailureBatch(overrides: Partial<SwarmBatchDetail> = {}): SwarmBatchDetail {
  return makeBatch({
    state: "partial_failure",
    approvedAt: "2026-12-16T01:00:00Z",
    consumedAt: "2026-12-16T01:00:00Z",
    slices: [
      {
        ref: "alpha",
        sliceId: "slice-alpha",
        attemptCount: 1,
        state: "submitted",
        status: "running",
        task: "Update alpha reporting",
        ownedPaths: ["alpha.ts"],
        acceptanceCommand: "pnpm test",
        provider: "claude",
        model: "claude-sonnet-4-5",
        effort: null,
        afRunId: "af-run-alpha-1",
        retryable: false,
      },
      {
        ref: "beta",
        sliceId: "slice-beta",
        attemptCount: 1,
        state: "unknown",
        status: "unknown",
        task: "Update beta reporting",
        ownedPaths: ["beta.ts"],
        acceptanceCommand: "pnpm test",
        provider: "codex",
        model: "gpt-5-codex",
        effort: null,
        afRunId: null,
        retryable: false,
      },
      {
        ref: "gamma",
        sliceId: "slice-gamma",
        attemptCount: 1,
        state: "withdrawn",
        status: "withdrawn",
        task: "Update gamma reporting",
        ownedPaths: ["gamma.ts"],
        acceptanceCommand: "pnpm test",
        provider: "claude",
        model: "claude-sonnet-4-5",
        effort: null,
        afRunId: null,
        retryable: true,
      },
    ],
    integration: {
      ready: false,
      completionWithheld: false,
      includedSliceIds: [],
      excludedCancelledSliceIds: [],
      runningSliceIds: ["slice-alpha"],
      failedSliceIds: ["slice-gamma"],
      unknownSliceIds: ["slice-beta"],
    },
    ...overrides,
  });
}

function makeSlice(
  ref: string,
  overrides: Partial<SwarmBatchSliceDetail> = {},
): SwarmBatchSliceDetail {
  return {
    ref,
    sliceId: `slice-${ref}`,
    attemptCount: 1,
    state: "submitted",
    status: "running",
    task: `Update ${ref} reporting`,
    ownedPaths: [`${ref}.ts`],
    acceptanceCommand: "pnpm test",
    provider: "claude",
    model: "claude-sonnet-4-5",
    effort: null,
    afRunId: `af-run-${ref}-1`,
    retryable: false,
    ...overrides,
  };
}

type ListResult = Awaited<ReturnType<CodeDenClient["orchestration"]["listBatches"]>>;
type DecideResult = Awaited<ReturnType<CodeDenClient["orchestration"]["decideBatch"]>>;

function clientWithOrchestration(
  overrides: Partial<CodeDenClient["orchestration"]>,
): CodeDenClient {
  const base = createMockClient();
  return {
    ...base,
    orchestration: {
      ...base.orchestration,
      ...overrides,
    },
  };
}

function renderSwarmWithRealtime(projectId: string, updatedAt: string, client: CodeDenClient) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const stop = startRealtime(client, queryClient);
  const view = (nextUpdatedAt: string) => (
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>
          <SwarmApproval projectId={projectId} updatedAt={nextUpdatedAt} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>
  );
  const rendered = render(view(updatedAt));
  return { ...rendered, queryClient, stop, view };
}

beforeEach(() => {
  useLocaleStore.setState({ language: "ko" });
  useConnectionStore.getState().resetHostConnection();
  useConnectionStore.setState({ auth: "ok", checkingDrafts: false, hostMode: "normal" });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("SwarmApproval C21/C53 approval, partial failure, unknown state, and explicit retry", () => {
  it("shows the workflow of each slice before approval and nothing for a slice without one", async () => {
    const [alpha, beta, gamma] = makeBatch().slices;
    const wireBatch = makeBatch({
      slices: [
        {
          ...alpha,
          composition: {
            selector: "figure-out",
            label: "조사 보고서",
            disposition: "report",
            sha256: "a1b2c3d4e5f6a7b8",
          },
        },
        { ...beta, composition: sentWorkflow },
        { ...gamma, composition: null },
      ] as SwarmBatchSliceDetail[],
    });
    const sent: { path: string; body: unknown }[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const path = new URL(String(input)).pathname;
      if (init?.method !== "POST") return Response.json({ batches: [wireBatch] });
      sent.push({ path: path.split("/").at(-1) ?? "", body: JSON.parse(String(init.body)) });
      return Response.json({ slices: [] });
    });
    const { listBatches, decideBatch } = httpOrchestrationApi(
      createFetcher("http://127.0.0.1:4318"),
    );

    renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-23T01:00:00Z" />,
      clientWithOrchestration({ listBatches, decideBatch }),
    );

    const builtin = await screen.findByTestId("swarm-slice-workflow-alpha");
    expect(builtin.textContent).toBe(
      "작업 흐름: 조사 보고서 · 보고서로 끝남figure-out · a1b2c3d4e5f6",
    );
    expect(screen.getByTestId("swarm-slice-workflow-beta").textContent).toBe(
      "작업 흐름: ad-copy · PR로 끝남.agent-flow/compositions/ad-copy.yaml · 903c6b7b73db",
    );
    expect(screen.queryByTestId("swarm-slice-workflow-gamma")).toBeNull();

    const press = async (id: string) => {
      const button = screen.getByTestId(id) as HTMLButtonElement;
      await waitFor(() => expect(button.disabled).toBe(false));
      fireEvent.click(button);
    };
    await press("swarm-batch-approve");
    await waitFor(() =>
      expect(sent).toEqual([
        { path: "approve", body: { planSha: "sha-v1", compositionsShown: true } },
      ]),
    );
    await press("swarm-batch-reject");
    await waitFor(() => expect(sent[1]).toEqual({ path: "reject", body: { planSha: "sha-v1" } }));
  });

  it.each([
    [
      "composition_changed",
      /계획을 만든 뒤 작업 흐름이 바뀌었거나 지워져.*되돌리고 다시 승인/,
      /승인한 작업 흐름이 바뀌었거나 지워져.*되돌리고 다시 시도.*start_session.*둘 이상/,
    ],
    ["composition_not_shown", /작업 흐름을 보여 주지 못해/, /작업 흐름을 보여 주지 못해/],
    [
      "composition_not_found",
      /작업 흐름을 찾지 못했습니다.*되돌리거나 복원한 뒤 다시 시도/,
      /작업 흐름을 찾지 못했습니다.*되돌리거나 복원한 뒤 다시 시도/,
    ],
    [
      "composition_invalid",
      /작업 흐름을 지금은 쓸 수 없습니다.*원래대로 되돌린 뒤 다시 시도/,
      /작업 흐름을 지금은 쓸 수 없습니다.*원래대로 되돌린 뒤 다시 시도/,
    ],
    [
      "composition_needs_managed",
      /관리 모드로만 시작할 수 있습니다/,
      /관리 모드로만 시작할 수 있습니다/,
    ],
  ])(
    "explains %s in plain words and keeps the original reason",
    async (code, expectedBeforeApproval, expectedAfterApproval) => {
      const showError = vi.spyOn(toast, "error").mockReturnValue("toast");
      const decideBatch = vi
        .fn<CodeDenClient["orchestration"]["decideBatch"]>()
        .mockRejectedValueOnce(new ApiRequestError(409, code, "raw reason from the server"))
        .mockResolvedValueOnce({
          slices: [{ sliceId: "slice-alpha", state: "submitted", afRunId: "af-run-alpha-1" }],
          dispatchError: { code, message: "raw reason before a start" },
        });
      renderWithClient(
        <SwarmApproval projectId="p1" updatedAt="2026-12-23T01:00:00Z" />,
        clientWithOrchestration({
          listBatches: async () => ({ batches: [makeBatch()] }),
          decideBatch,
        }),
      );
      const approve = async () => {
        const button = (await screen.findByTestId("swarm-batch-approve")) as HTMLButtonElement;
        await waitFor(() => expect(button.disabled).toBe(false));
        fireEvent.click(button);
      };

      await approve();
      await waitFor(() => expect(showError).toHaveBeenCalledTimes(1));
      expect(showError).toHaveBeenLastCalledWith(expect.stringMatching(expectedBeforeApproval), {
        description: "raw reason from the server",
      });

      await approve();
      await waitFor(() => expect(showError).toHaveBeenCalledTimes(2));
      expect(showError).toHaveBeenLastCalledWith(expect.stringMatching(expectedAfterApproval), {
        description: "워커 1개 시작 · raw reason before a start",
      });
    },
  );

  it("shows before approval why the work would stop and one link to fix it", async () => {
    const message = "이 프로젝트에 ‘자동’ 이상 권한이 정해지지 않아 작업자가 혼자 일할 수 없어요.";
    const warnings = [
      { code: "worker_permission", message, unblock: "project_permission" },
      { code: "reviewers_missing", message: "제공자 2곳을 준비해 주세요.", unblock: null },
    ];
    vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
      Response.json({ batches: [makeBatch({ warnings })] }),
    );
    const { listBatches } = httpOrchestrationApi(createFetcher("http://127.0.0.1:4318"));
    const client = clientWithOrchestration({ listBatches });
    renderWithClient(<SwarmApproval projectId="project" updatedAt="now" />, client, {
      withRouter: true,
    });

    const permission = await screen.findByTestId("swarm-batch-warning-worker_permission");
    expect(permission.textContent).toContain(message);
    expect(screen.getByTestId("pm-unblock-project_permission").getAttribute("href")).toBe(
      "/projects/project?tab=settings",
    );
    expect(screen.getByTestId("swarm-batch-warning-reviewers_missing")).toBeTruthy();
    expect(screen.getAllByTestId(/^pm-unblock-/)).toHaveLength(1);
    expect((screen.getByTestId("swarm-batch-approve") as HTMLButtonElement).disabled).toBe(false);
  });

  it("explains post-approval composition_changed recovery and start_session on retry and in English", async () => {
    const showError = vi.spyOn(toast, "error").mockReturnValue("toast");
    const retryBatch = vi
      .fn<CodeDenClient["orchestration"]["retryBatch"]>()
      .mockResolvedValueOnce({
        slices: [],
        retried: [],
        preserved: [],
        unknown: [],
        excludedCancelled: [],
        dispatchError: { code: "composition_changed", message: "raw retry dispatch reason" },
      })
      .mockRejectedValueOnce(
        new ApiRequestError(409, "composition_changed", "raw retry error reason"),
      );
    renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-23T01:00:00Z" />,
      clientWithOrchestration({
        listBatches: async () => ({ batches: [makePartialFailureBatch()] }),
        retryBatch,
      }),
    );

    const retryGamma = async () => {
      const button = (await screen.findByTestId("swarm-slice-retry-gamma")) as HTMLButtonElement;
      await waitFor(() => expect(button.disabled).toBe(false));
      fireEvent.click(button);
    };

    await retryGamma();
    await waitFor(() => expect(showError).toHaveBeenCalledTimes(1));
    expect(showError).toHaveBeenLastCalledWith(
      expect.stringMatching(
        /승인한 작업 흐름이 바뀌었거나 지워져.*되돌리고 다시 시도.*start_session.*둘 이상/,
      ),
      { description: "재시도 0건, 기존 유지 0건, 미상 0건 · raw retry dispatch reason" },
    );

    act(() => {
      useLocaleStore.setState({ language: "en" });
    });
    await retryGamma();
    await waitFor(() => expect(showError).toHaveBeenCalledTimes(2));
    expect(showError).toHaveBeenLastCalledWith(
      expect.stringMatching(
        /workflow for this approved change was changed or removed.*Restore the file and try again.*single change with start_session.*two or more changes/i,
      ),
      { description: "raw retry error reason" },
    );
  });

  it("explains pre-approval composition_changed, not_found, and invalid with restore guidance in English", async () => {
    const showError = vi.spyOn(toast, "error").mockReturnValue("toast");
    act(() => {
      useLocaleStore.setState({ language: "en" });
    });
    const decideBatch = vi
      .fn<CodeDenClient["orchestration"]["decideBatch"]>()
      .mockRejectedValueOnce(new ApiRequestError(409, "composition_changed", "raw changed"))
      .mockRejectedValueOnce(new ApiRequestError(409, "composition_not_found", "raw missing"))
      .mockRejectedValueOnce(new ApiRequestError(409, "composition_invalid", "raw invalid"));
    renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-23T01:00:00Z" />,
      clientWithOrchestration({
        listBatches: async () => ({ batches: [makeBatch()] }),
        decideBatch,
      }),
    );

    const approve = async () => {
      const button = (await screen.findByTestId("swarm-batch-approve")) as HTMLButtonElement;
      await waitFor(() => expect(button.disabled).toBe(false));
      fireEvent.click(button);
    };

    await approve();
    await waitFor(() => expect(showError).toHaveBeenCalledTimes(1));
    expect(showError).toHaveBeenLastCalledWith(
      expect.stringMatching(/Restore the workflow file and approve again.*new plan/),
      { description: "raw changed" },
    );

    await approve();
    await waitFor(() => expect(showError).toHaveBeenCalledTimes(2));
    expect(showError).toHaveBeenLastCalledWith(
      expect.stringMatching(/Restore the workflow file and try again.*new plan/),
      { description: "raw missing" },
    );

    await approve();
    await waitFor(() => expect(showError).toHaveBeenCalledTimes(3));
    expect(showError).toHaveBeenLastCalledWith(
      expect.stringMatching(/Restore the workflow file and try again.*new plan/),
      { description: "raw invalid" },
    );
  });

  it("shows the original reason when it does not know the code", async () => {
    const showError = vi.spyOn(toast, "error").mockReturnValue("toast");
    renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-23T01:00:00Z" />,
      clientWithOrchestration({
        listBatches: async () => ({ batches: [makeBatch()] }),
        decideBatch: async () => ({
          slices: [],
          dispatchError: { code: "af_start_failed", message: "af: start: a new core reason" },
        }),
      }),
    );

    const button = (await screen.findByTestId("swarm-batch-approve")) as HTMLButtonElement;
    await waitFor(() => expect(button.disabled).toBe(false));
    fireEvent.click(button);
    await waitFor(() =>
      expect(showError).toHaveBeenCalledWith("af: start: a new core reason", {
        description: "워커 0개 시작",
      }),
    );
  });

  it("executes approve only once on rapid double click and never auto-retries on error", async () => {
    const pendingDecisions: Array<{
      resolve: (value: DecideResult) => void;
      reject: (reason: Error) => void;
    }> = [];
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(async () => ({
      batches: [makeBatch()],
    }));
    const decideBatch = vi.fn<CodeDenClient["orchestration"]["decideBatch"]>(
      () =>
        new Promise<DecideResult>((resolve, reject) => {
          pendingDecisions.push({ resolve, reject });
        }),
    );
    const retryBatch = vi.fn<CodeDenClient["orchestration"]["retryBatch"]>();
    const approveButton = () => screen.getByTestId("swarm-batch-approve") as HTMLButtonElement;

    renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-16T01:00:00Z" />,
      clientWithOrchestration({ listBatches, decideBatch, retryBatch }),
    );

    await screen.findByTestId("swarm-batch-approve");
    await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(1));
    fireEvent.click(approveButton());
    fireEvent.click(approveButton());
    fireEvent.click(approveButton());

    await waitFor(() => expect(decideBatch).toHaveBeenCalledTimes(1));
    expect(decideBatch).toHaveBeenCalledWith("p1", "batch-1", "sha-v1", "approve");
    await waitFor(() => expect(approveButton().disabled).toBe(true));
    expect((screen.getByTestId("swarm-batch-reject") as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(approveButton());
    expect(decideBatch).toHaveBeenCalledTimes(1);
    expect(retryBatch).not.toHaveBeenCalled();

    pendingDecisions[0]?.reject(new Error("dispatch failed"));
    await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(approveButton().disabled).toBe(false));
    expect(decideBatch).toHaveBeenCalledTimes(1);
    expect(retryBatch).not.toHaveBeenCalled();

    fireEvent.click(approveButton());
    await waitFor(() => expect(decideBatch).toHaveBeenCalledTimes(2));
    expect(decideBatch).toHaveBeenLastCalledWith("p1", "batch-1", "sha-v1", "approve");
    await waitFor(() => expect(approveButton().disabled).toBe(true));

    pendingDecisions[1]?.resolve({
      slices: [
        { sliceId: "slice-alpha", state: "submitted", afRunId: "af-run-alpha-1" },
        { sliceId: "slice-beta", state: "submitted", afRunId: "af-run-beta-1" },
        { sliceId: "slice-gamma", state: "submitted", afRunId: "af-run-gamma-1" },
      ],
    });
    await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(3));
    expect(decideBatch).toHaveBeenCalledTimes(2);
    expect(pendingDecisions).toHaveLength(2);
    expect(retryBatch).not.toHaveBeenCalled();
  });

  it("displays unknown status and preserved run ID after partial failure without auto-retrying", async () => {
    let currentBatches: SwarmBatchListResponse = {
      batches: [makePartialFailureBatch()],
    };
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(
      async () => currentBatches,
    );
    const retryBatch = vi.fn<CodeDenClient["orchestration"]["retryBatch"]>(async () => {
      currentBatches = {
        batches: [
          makePartialFailureBatch({
            slices: [
              {
                ref: "alpha",
                sliceId: "slice-alpha",
                attemptCount: 1,
                state: "submitted",
                status: "running",
                task: "Update alpha reporting",
                ownedPaths: ["alpha.ts"],
                acceptanceCommand: "pnpm test",
                provider: "claude",
                model: "claude-sonnet-4-5",
                effort: null,
                afRunId: "af-run-alpha-1",
                retryable: false,
              },
              {
                ref: "beta",
                sliceId: "slice-beta",
                attemptCount: 1,
                state: "unknown",
                status: "unknown",
                task: "Update beta reporting",
                ownedPaths: ["beta.ts"],
                acceptanceCommand: "pnpm test",
                provider: "codex",
                model: "gpt-5-codex",
                effort: null,
                afRunId: null,
                retryable: false,
              },
              {
                ref: "gamma",
                sliceId: "slice-gamma-2",
                attemptCount: 2,
                state: "submitted",
                status: "running",
                task: "Update gamma reporting",
                ownedPaths: ["gamma.ts"],
                acceptanceCommand: "pnpm test",
                provider: "claude",
                model: "claude-sonnet-4-5",
                effort: null,
                afRunId: "af-run-gamma-2",
                retryable: false,
              },
            ],
            integration: {
              ready: false,
              completionWithheld: false,
              includedSliceIds: [],
              excludedCancelledSliceIds: [],
              runningSliceIds: ["slice-alpha", "slice-gamma-2"],
              failedSliceIds: [],
              unknownSliceIds: ["slice-beta"],
            },
          }),
        ],
      };
      const outcome: SwarmBatchRetryResponse = {
        slices: [{ sliceId: "slice-gamma-2", state: "submitted", afRunId: "af-run-gamma-2" }],
        retried: [{ sliceId: "slice-gamma-2", state: "submitted", afRunId: "af-run-gamma-2" }],
        preserved: [{ sliceId: "slice-alpha", state: "submitted", afRunId: "af-run-alpha-1" }],
        unknown: [{ sliceId: "slice-beta", state: "unknown", afRunId: null }],
        excludedCancelled: [],
      };
      return outcome;
    });

    renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-16T01:00:00Z" />,
      clientWithOrchestration({ listBatches, retryBatch }),
    );

    const card = await screen.findByTestId("swarm-batch-batch-1");
    expect(card.getAttribute("data-batch-state")).toBe("partial_failure");
    expect(screen.getByTestId("swarm-unknown-notice").textContent).toContain("미상(unknown)");
    expect(screen.getByTestId("swarm-slice-status-beta").textContent).toBe("미상");
    expect(screen.getByTestId("swarm-slice-run-id-alpha").textContent).toContain("af-run-alpha-1");
    expect(screen.queryByTestId("swarm-slice-retry-alpha")).toBeNull();
    expect(screen.queryByTestId("swarm-slice-retry-beta")).toBeNull();
    expect(screen.getByTestId("swarm-slice-retry-gamma")).toBeTruthy();
    expect(retryBatch).not.toHaveBeenCalled();

    const retryAllBtn = screen.getByTestId("swarm-batch-retry-failed");
    fireEvent.click(retryAllBtn);
    fireEvent.click(retryAllBtn);

    await waitFor(() => expect(retryBatch).toHaveBeenCalledTimes(1));
    expect(retryBatch).toHaveBeenCalledWith("p1", "batch-1", "sha-v1", ["gamma"]);
    await waitFor(() =>
      expect(screen.getByTestId("swarm-slice-run-id-gamma").textContent).toContain(
        "af-run-gamma-2",
      ),
    );
    expect(screen.getByTestId("swarm-slice-run-id-alpha").textContent).toContain("af-run-alpha-1");
    expect(screen.getByTestId("swarm-slice-status-beta").textContent).toBe("미상");
    expect(screen.queryByTestId("swarm-batch-retry-failed")).toBeNull();
  });

  it("supports explicit per-slice retry once an unknown slice becomes retryable", async () => {
    const batch = makePartialFailureBatch({
      slices: [
        {
          ref: "alpha",
          sliceId: "slice-alpha",
          attemptCount: 1,
          state: "submitted",
          status: "running",
          task: "Update alpha reporting",
          ownedPaths: ["alpha.ts"],
          acceptanceCommand: "pnpm test",
          provider: "claude",
          model: "claude-sonnet-4-5",
          effort: null,
          afRunId: "af-run-alpha-1",
          retryable: false,
        },
        {
          ref: "beta",
          sliceId: "slice-beta",
          attemptCount: 1,
          state: "unknown",
          status: "unknown",
          task: "Update beta reporting",
          ownedPaths: ["beta.ts"],
          acceptanceCommand: "pnpm test",
          provider: "codex",
          model: "gpt-5-codex",
          effort: null,
          afRunId: null,
          retryable: true,
        },
      ],
    });
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(async () => ({
      batches: [batch],
    }));
    const retryBatch = vi.fn<CodeDenClient["orchestration"]["retryBatch"]>(async () => ({
      slices: [{ sliceId: "slice-beta-2", state: "submitted", afRunId: "af-run-beta-2" }],
      retried: [{ sliceId: "slice-beta-2", state: "submitted", afRunId: "af-run-beta-2" }],
      preserved: [{ sliceId: "slice-alpha", state: "submitted", afRunId: "af-run-alpha-1" }],
      unknown: [],
      excludedCancelled: [],
    }));

    renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-16T01:00:00Z" />,
      clientWithOrchestration({ listBatches, retryBatch }),
    );

    const retryBetaBtn = await screen.findByTestId("swarm-slice-retry-beta");
    expect(screen.getByTestId("swarm-slice-status-beta").textContent).toBe("미상");
    expect(retryBatch).not.toHaveBeenCalled();

    fireEvent.click(retryBetaBtn);
    await waitFor(() => expect(retryBatch).toHaveBeenCalledTimes(1));
    expect(retryBatch).toHaveBeenCalledWith("p1", "batch-1", "sha-v1", ["beta"]);
  });

  it("refreshes only the project's batches on realtime invalidation and session update without an extra dispatch", async () => {
    const pendingLists: Array<(value: ListResult) => void> = [];
    let listCalls = 0;
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(() => {
      listCalls += 1;
      if (listCalls === 1) return Promise.resolve({ batches: [makeBatch()] });
      return new Promise<ListResult>((resolve) => {
        pendingLists.push(resolve);
      });
    });
    const decideBatch = vi.fn<CodeDenClient["orchestration"]["decideBatch"]>();
    const client = clientWithOrchestration({ listBatches, decideBatch });
    const { queryClient, rerender } = renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-16T01:00:00Z" />,
      client,
    );
    const view = (updatedAt: string) => (
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <SwarmApproval projectId="p1" updatedAt={updatedAt} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>
    );
    const approveButton = () => screen.getByTestId("swarm-batch-approve") as HTMLButtonElement;

    await screen.findByTestId("swarm-batch-approve");
    expect(listBatches).toHaveBeenCalledTimes(1);

    await queryClient.invalidateQueries({ queryKey: ["swarm-batches", "p2"] });
    expect(listBatches).toHaveBeenCalledTimes(1);

    rerender(view("2026-12-16T01:00:00Z"));
    expect(listBatches).toHaveBeenCalledTimes(1);

    rerender(view("2026-12-16T01:05:00Z"));
    await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(2));
    expect(listBatches).toHaveBeenLastCalledWith("p1", { state: "all" });
    expect(approveButton().disabled).toBe(true);
    fireEvent.click(approveButton());
    expect(decideBatch).not.toHaveBeenCalled();

    pendingLists[0]?.({ batches: [makeBatch({ planSha: "sha-v2" })] });
    await waitFor(() => expect(approveButton().disabled).toBe(false));

    void queryClient.invalidateQueries({ queryKey: ["swarm-batches", "p1"] });
    await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(3));
    pendingLists[1]?.({ batches: [makeBatch({ planSha: "sha-v2" })] });
    await waitFor(() => expect(approveButton().disabled).toBe(false));
    expect(decideBatch).not.toHaveBeenCalled();
  });

  it("keeps approve and reject locked until the post-approval list refresh lands", async () => {
    const pendingLists: Array<(value: ListResult) => void> = [];
    let listCalls = 0;
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(() => {
      listCalls += 1;
      if (listCalls === 1) return Promise.resolve({ batches: [makeBatch()] });
      return new Promise<ListResult>((resolve) => {
        pendingLists.push(resolve);
      });
    });
    const decideBatch = vi.fn<CodeDenClient["orchestration"]["decideBatch"]>(async () => ({
      slices: [
        { sliceId: "slice-alpha", state: "submitted", afRunId: "af-run-alpha-1" },
        { sliceId: "slice-beta", state: "submitted", afRunId: "af-run-beta-1" },
        { sliceId: "slice-gamma", state: "submitted", afRunId: "af-run-gamma-1" },
      ],
    }));
    const retryBatch = vi.fn<CodeDenClient["orchestration"]["retryBatch"]>();
    const approveButton = () => screen.getByTestId("swarm-batch-approve") as HTMLButtonElement;
    const rejectButton = () => screen.getByTestId("swarm-batch-reject") as HTMLButtonElement;

    renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-16T01:00:00Z" />,
      clientWithOrchestration({ listBatches, decideBatch, retryBatch }),
    );

    await screen.findByTestId("swarm-batch-approve");
    fireEvent.click(approveButton());
    await waitFor(() => expect(decideBatch).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(2));

    expect(approveButton().disabled).toBe(true);
    expect(rejectButton().disabled).toBe(true);
    fireEvent.click(approveButton());
    fireEvent.click(rejectButton());
    expect(decideBatch).toHaveBeenCalledTimes(1);

    pendingLists[0]?.({
      batches: [
        makeBatch({
          state: "active",
          approvedAt: "2026-12-16T01:00:00Z",
          slices: [makeSlice("alpha"), makeSlice("beta"), makeSlice("gamma")],
        }),
      ],
    });
    await waitFor(() => expect(screen.queryByTestId("swarm-batch-approve")).toBeNull());
    expect(screen.getByTestId("swarm-slice-run-id-beta").textContent).toContain("af-run-beta-1");
    expect(decideBatch).toHaveBeenCalledTimes(1);
    expect(retryBatch).not.toHaveBeenCalled();
  });

  it("keeps retry controls locked until the post-retry list refresh lands", async () => {
    const pendingLists: Array<(value: ListResult) => void> = [];
    let listCalls = 0;
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(() => {
      listCalls += 1;
      if (listCalls === 1) return Promise.resolve({ batches: [makePartialFailureBatch()] });
      return new Promise<ListResult>((resolve) => {
        pendingLists.push(resolve);
      });
    });
    const retryBatch = vi.fn<CodeDenClient["orchestration"]["retryBatch"]>(async () => ({
      slices: [{ sliceId: "slice-gamma-2", state: "submitted", afRunId: "af-run-gamma-2" }],
      retried: [{ sliceId: "slice-gamma-2", state: "submitted", afRunId: "af-run-gamma-2" }],
      preserved: [{ sliceId: "slice-alpha", state: "submitted", afRunId: "af-run-alpha-1" }],
      unknown: [{ sliceId: "slice-beta", state: "unknown", afRunId: null }],
      excludedCancelled: [],
    }));
    const bulkButton = () => screen.getByTestId("swarm-batch-retry-failed") as HTMLButtonElement;
    const gammaButton = () => screen.getByTestId("swarm-slice-retry-gamma") as HTMLButtonElement;

    renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-16T01:00:00Z" />,
      clientWithOrchestration({ listBatches, retryBatch }),
    );

    await screen.findByTestId("swarm-batch-retry-failed");
    fireEvent.click(bulkButton());
    await waitFor(() => expect(retryBatch).toHaveBeenCalledTimes(1));
    expect(retryBatch).toHaveBeenCalledWith("p1", "batch-1", "sha-v1", ["gamma"]);
    await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(2));

    expect(bulkButton().disabled).toBe(true);
    expect(gammaButton().disabled).toBe(true);
    fireEvent.click(bulkButton());
    fireEvent.click(gammaButton());
    expect(retryBatch).toHaveBeenCalledTimes(1);

    pendingLists[0]?.({
      batches: [
        makePartialFailureBatch({
          state: "active",
          slices: [
            makeSlice("alpha"),
            makeSlice("beta", { state: "unknown", status: "unknown", afRunId: null }),
            makeSlice("gamma", {
              sliceId: "slice-gamma-2",
              attemptCount: 2,
              afRunId: "af-run-gamma-2",
            }),
          ],
        }),
      ],
    });
    await waitFor(() => expect(screen.queryByTestId("swarm-batch-retry-failed")).toBeNull());
    expect(screen.queryByTestId("swarm-slice-retry-gamma")).toBeNull();
    expect(screen.getByTestId("swarm-slice-run-id-gamma").textContent).toContain("af-run-gamma-2");
    expect(screen.getByTestId("swarm-slice-run-id-alpha").textContent).toContain("af-run-alpha-1");
    expect(retryBatch).toHaveBeenCalledTimes(1);
  });

  it("drops a stale list started by an updatedAt change during a pending approve", async () => {
    const pendingLists: Array<(value: ListResult) => void> = [];
    let listCalls = 0;
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(() => {
      listCalls += 1;
      if (listCalls === 1) return Promise.resolve({ batches: [makeBatch()] });
      return new Promise<ListResult>((resolve) => {
        pendingLists.push(resolve);
      });
    });
    const pendingDecisions: Array<(value: DecideResult) => void> = [];
    const decideBatch = vi.fn<CodeDenClient["orchestration"]["decideBatch"]>(
      () =>
        new Promise<DecideResult>((resolve) => {
          pendingDecisions.push(resolve);
        }),
    );
    const retryBatch = vi.fn<CodeDenClient["orchestration"]["retryBatch"]>();
    const client = clientWithOrchestration({ listBatches, decideBatch, retryBatch });
    const { queryClient, rerender } = renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-16T01:00:00Z" />,
      client,
    );
    const view = (updatedAt: string) => (
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <SwarmApproval projectId="p1" updatedAt={updatedAt} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>
    );
    const approveButton = () => screen.getByTestId("swarm-batch-approve") as HTMLButtonElement;
    const rejectButton = () => screen.getByTestId("swarm-batch-reject") as HTMLButtonElement;

    await screen.findByTestId("swarm-batch-approve");
    await waitFor(() => expect(approveButton().disabled).toBe(false));
    fireEvent.click(approveButton());
    await waitFor(() => expect(decideBatch).toHaveBeenCalledTimes(1));

    rerender(view("2026-12-16T01:05:00Z"));
    await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(2));
    expect(approveButton().disabled).toBe(true);

    pendingDecisions[0]?.({
      slices: [
        { sliceId: "slice-alpha", state: "submitted", afRunId: "af-run-alpha-1" },
        { sliceId: "slice-beta", state: "submitted", afRunId: "af-run-beta-1" },
        { sliceId: "slice-gamma", state: "submitted", afRunId: "af-run-gamma-1" },
      ],
    });
    await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(3));
    expect(approveButton().disabled).toBe(true);
    expect(rejectButton().disabled).toBe(true);

    await act(async () => {
      pendingLists[0]?.({ batches: [makeBatch()] });
    });
    expect(approveButton().disabled).toBe(true);
    expect(rejectButton().disabled).toBe(true);
    fireEvent.click(approveButton());
    fireEvent.click(rejectButton());
    expect(decideBatch).toHaveBeenCalledTimes(1);

    pendingLists[1]?.({
      batches: [
        makeBatch({
          state: "active",
          approvedAt: "2026-12-16T01:00:00Z",
          slices: [makeSlice("alpha"), makeSlice("beta"), makeSlice("gamma")],
        }),
      ],
    });
    await waitFor(() => expect(screen.queryByTestId("swarm-batch-approve")).toBeNull());
    expect(screen.queryByTestId("swarm-batch-reject")).toBeNull();
    expect(screen.getByTestId("swarm-slice-run-id-beta").textContent).toContain("af-run-beta-1");
    expect(listBatches).toHaveBeenCalledTimes(3);
    expect(decideBatch).toHaveBeenCalledTimes(1);
    expect(retryBatch).not.toHaveBeenCalled();
  });

  it("drops a stale list started by an updatedAt change during a pending retry", async () => {
    const pendingLists: Array<(value: ListResult) => void> = [];
    let listCalls = 0;
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(() => {
      listCalls += 1;
      if (listCalls === 1) return Promise.resolve({ batches: [makePartialFailureBatch()] });
      return new Promise<ListResult>((resolve) => {
        pendingLists.push(resolve);
      });
    });
    const pendingRetries: Array<(value: SwarmBatchRetryResponse) => void> = [];
    const retryBatch = vi.fn<CodeDenClient["orchestration"]["retryBatch"]>(
      () =>
        new Promise<SwarmBatchRetryResponse>((resolve) => {
          pendingRetries.push(resolve);
        }),
    );
    const client = clientWithOrchestration({ listBatches, retryBatch });
    const { queryClient, rerender } = renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-16T01:00:00Z" />,
      client,
    );
    const view = (updatedAt: string) => (
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <SwarmApproval projectId="p1" updatedAt={updatedAt} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>
    );
    const bulkButton = () => screen.getByTestId("swarm-batch-retry-failed") as HTMLButtonElement;
    const gammaButton = () => screen.getByTestId("swarm-slice-retry-gamma") as HTMLButtonElement;

    await screen.findByTestId("swarm-batch-retry-failed");
    await waitFor(() => expect(bulkButton().disabled).toBe(false));
    fireEvent.click(bulkButton());
    await waitFor(() => expect(retryBatch).toHaveBeenCalledTimes(1));
    expect(retryBatch).toHaveBeenCalledWith("p1", "batch-1", "sha-v1", ["gamma"]);

    rerender(view("2026-12-16T01:05:00Z"));
    await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(2));
    expect(bulkButton().disabled).toBe(true);

    pendingRetries[0]?.({
      slices: [{ sliceId: "slice-gamma-2", state: "submitted", afRunId: "af-run-gamma-2" }],
      retried: [{ sliceId: "slice-gamma-2", state: "submitted", afRunId: "af-run-gamma-2" }],
      preserved: [{ sliceId: "slice-alpha", state: "submitted", afRunId: "af-run-alpha-1" }],
      unknown: [{ sliceId: "slice-beta", state: "unknown", afRunId: null }],
      excludedCancelled: [],
    });
    await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(3));
    expect(bulkButton().disabled).toBe(true);
    expect(gammaButton().disabled).toBe(true);

    await act(async () => {
      pendingLists[0]?.({ batches: [makePartialFailureBatch()] });
    });
    expect(bulkButton().disabled).toBe(true);
    expect(gammaButton().disabled).toBe(true);
    fireEvent.click(bulkButton());
    fireEvent.click(gammaButton());
    expect(retryBatch).toHaveBeenCalledTimes(1);

    pendingLists[1]?.({
      batches: [
        makePartialFailureBatch({
          state: "active",
          slices: [
            makeSlice("alpha"),
            makeSlice("beta", { state: "unknown", status: "unknown", afRunId: null }),
            makeSlice("gamma", {
              sliceId: "slice-gamma-2",
              attemptCount: 2,
              afRunId: "af-run-gamma-2",
            }),
          ],
        }),
      ],
    });
    await waitFor(() => expect(screen.queryByTestId("swarm-batch-retry-failed")).toBeNull());
    expect(screen.queryByTestId("swarm-slice-retry-gamma")).toBeNull();
    expect(screen.getByTestId("swarm-slice-run-id-gamma").textContent).toContain("af-run-gamma-2");
    expect(screen.getByTestId("swarm-slice-run-id-alpha").textContent).toContain("af-run-alpha-1");
    expect(listBatches).toHaveBeenCalledTimes(3);
    expect(retryBatch).toHaveBeenCalledTimes(1);
  });

  it("blocks every action after a failed refresh until a refresh succeeds", async () => {
    let listCalls = 0;
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(() => {
      listCalls += 1;
      if (listCalls === 2) return Promise.reject(new Error("list failed"));
      return Promise.resolve({ batches: [makePartialFailureBatch()] });
    });
    const retryBatch = vi.fn<CodeDenClient["orchestration"]["retryBatch"]>(async () => ({
      slices: [],
      retried: [],
      preserved: [],
      unknown: [],
      excludedCancelled: [],
    }));
    const bulkButton = () => screen.getByTestId("swarm-batch-retry-failed") as HTMLButtonElement;
    const gammaButton = () => screen.getByTestId("swarm-slice-retry-gamma") as HTMLButtonElement;
    const refreshButton = () => screen.getByTestId("swarm-batch-refresh") as HTMLButtonElement;

    renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-16T01:00:00Z" />,
      clientWithOrchestration({ listBatches, retryBatch }),
    );

    await screen.findByTestId("swarm-batch-retry-failed");
    fireEvent.click(refreshButton());
    await screen.findByTestId("swarm-load-error");
    expect(listBatches).toHaveBeenCalledTimes(2);
    expect(bulkButton().disabled).toBe(true);
    expect(gammaButton().disabled).toBe(true);
    fireEvent.click(bulkButton());
    fireEvent.click(gammaButton());
    expect(retryBatch).not.toHaveBeenCalled();

    await waitFor(() => expect(refreshButton().disabled).toBe(false));
    fireEvent.click(refreshButton());
    await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(3));
    await waitFor(() => expect(screen.queryByTestId("swarm-load-error")).toBeNull());
    await waitFor(() => expect(bulkButton().disabled).toBe(false));
    fireEvent.click(bulkButton());
    await waitFor(() => expect(retryBatch).toHaveBeenCalledTimes(1));
    expect(retryBatch).toHaveBeenCalledWith("p1", "batch-1", "sha-v1", ["gamma"]);
  });

  it("bulk retry sends only retryable known failed refs and never unknown or non-failed slices", async () => {
    const batch = makePartialFailureBatch({
      slices: [
        makeSlice("alpha"),
        makeSlice("beta", { state: "unknown", status: "unknown", afRunId: null, retryable: true }),
        makeSlice("gamma", { status: "failed", afRunId: null, retryable: true }),
        makeSlice("delta", {
          state: "withdrawn",
          status: "withdrawn",
          afRunId: null,
          retryable: true,
        }),
        makeSlice("epsilon", { status: "failed", afRunId: null, retryable: false }),
        makeSlice("zeta", { status: "cancelled", afRunId: null, retryable: false }),
        makeSlice("eta", { status: "done", retryable: true }),
        makeSlice("theta", { status: "running", retryable: true }),
        makeSlice("iota", { status: "merged", retryable: true }),
        makeSlice("kappa", { status: "cancelled", afRunId: null, retryable: true }),
      ],
    });
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(async () => ({
      batches: [batch],
    }));
    const retryBatch = vi.fn<CodeDenClient["orchestration"]["retryBatch"]>(async () => ({
      slices: [],
      retried: [],
      preserved: [],
      unknown: [],
      excludedCancelled: [],
    }));

    renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-16T01:00:00Z" />,
      clientWithOrchestration({ listBatches, retryBatch }),
    );

    const bulk = await screen.findByTestId("swarm-batch-retry-failed");
    expect(screen.getByTestId("swarm-slice-status-beta").textContent).toBe("미상");
    expect(screen.getByTestId("swarm-slice-beta").getAttribute("data-slice-status")).toBe(
      "unknown",
    );
    expect(screen.getByTestId("swarm-slice-retry-beta")).toBeTruthy();
    expect(screen.queryByTestId("swarm-slice-retry-epsilon")).toBeNull();
    expect(screen.queryByTestId("swarm-slice-retry-zeta")).toBeNull();
    expect(screen.queryByTestId("swarm-slice-retry-alpha")).toBeNull();
    expect(screen.getByTestId("swarm-slice-status-eta").textContent).toBe("완료");
    expect(screen.queryByTestId("swarm-slice-retry-eta")).toBeNull();
    expect(screen.queryByTestId("swarm-slice-retry-theta")).toBeNull();
    expect(screen.queryByTestId("swarm-slice-retry-iota")).toBeNull();
    expect(screen.queryByTestId("swarm-slice-retry-kappa")).toBeNull();
    expect(screen.getByTestId("swarm-slice-retry-gamma")).toBeTruthy();
    expect(screen.getByTestId("swarm-slice-retry-delta")).toBeTruthy();

    fireEvent.click(bulk);
    await waitFor(() => expect(retryBatch).toHaveBeenCalledTimes(1));
    expect(retryBatch).toHaveBeenCalledWith("p1", "batch-1", "sha-v1", ["gamma", "delta"]);
  });

  it("hides bulk retry when only unknown slices are retryable and names per-slice retry by ref in both languages", async () => {
    const batch = makePartialFailureBatch({
      slices: [
        makeSlice("alpha"),
        makeSlice("beta", { state: "unknown", status: "unknown", afRunId: null, retryable: true }),
      ],
    });
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(async () => ({
      batches: [batch],
    }));
    const retryBatch = vi.fn<CodeDenClient["orchestration"]["retryBatch"]>(async () => ({
      slices: [],
      retried: [],
      preserved: [],
      unknown: [],
      excludedCancelled: [],
    }));

    renderWithClient(
      <SwarmApproval projectId="p1" updatedAt="2026-12-16T01:00:00Z" />,
      clientWithOrchestration({ listBatches, retryBatch }),
    );

    await screen.findByRole("button", { name: "다시 시도 beta" });
    expect(screen.queryByTestId("swarm-batch-retry-failed")).toBeNull();
    expect(screen.getByTestId("swarm-slice-status-beta").textContent).toBe("미상");

    act(() => {
      useLocaleStore.setState({ language: "en" });
    });
    const retryBeta = await screen.findByRole("button", { name: "Retry beta" });
    expect(screen.queryByTestId("swarm-batch-retry-failed")).toBeNull();
    expect(retryBatch).not.toHaveBeenCalled();

    fireEvent.click(retryBeta);
    await waitFor(() => expect(retryBatch).toHaveBeenCalledTimes(1));
    expect(retryBatch).toHaveBeenCalledWith("p1", "batch-1", "sha-v1", ["beta"]);
  });

  it("wires HTTP listBatches, inspectBatch, retryBatch and swarm_batch realtime frame parsing", async () => {
    const calls: Array<{ url: string; method: string; body?: string }> = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = init?.method ?? "GET";
      const body = typeof init?.body === "string" ? init.body : undefined;
      calls.push({ url, method, body });
      if (url.includes("/swarm/batches?state=all")) {
        return new Response(JSON.stringify({ batches: [makePartialFailureBatch()] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.endsWith("/swarm/batches/batch-1/retry")) {
        return new Response(
          JSON.stringify({
            slices: [{ sliceId: "slice-gamma-2", state: "submitted", afRunId: "af-run-gamma-2" }],
            retried: [{ sliceId: "slice-gamma-2", state: "submitted", afRunId: "af-run-gamma-2" }],
            preserved: [{ sliceId: "slice-alpha", state: "submitted", afRunId: "af-run-alpha-1" }],
            unknown: [{ sliceId: "slice-beta", state: "unknown", afRunId: null }],
            excludedCancelled: [],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(JSON.stringify(makePartialFailureBatch()), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    const api = httpOrchestrationApi(createFetcher("http://127.0.0.1:4318"));
    const listed = await api.listBatches("p1", { state: "all" });
    expect(listed.batches).toHaveLength(1);
    expect(listed.batches[0]?.state).toBe("partial_failure");

    const inspected = await api.inspectBatch("p1", "batch-1");
    expect(inspected.batchId).toBe("batch-1");

    const retriedAll = await api.retryBatch("p1", "batch-1", "sha-v1", ["gamma", "delta"]);
    expect(retriedAll.preserved[0]?.afRunId).toBe("af-run-alpha-1");
    expect(retriedAll.unknown).toHaveLength(1);

    await api.retryBatch("p1", "batch-1", "sha-v1", ["gamma"]);
    await expect(api.retryBatch("p1", "batch-1", "sha-v1", [])).rejects.toThrow("sliceRefs");
    await expect(api.retryBatch("p1", "batch-1", "sha-v1", ["   "])).rejects.toThrow("sliceRefs");
    await expect(api.retryBatch("p1", "batch-1", "sha-v1", ["gamma", ""])).rejects.toThrow(
      "sliceRefs",
    );
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET http://127.0.0.1:4318/api/projects/p1/swarm/batches?state=all",
      "GET http://127.0.0.1:4318/api/projects/p1/swarm/batches/batch-1",
      "POST http://127.0.0.1:4318/api/projects/p1/swarm/batches/batch-1/retry",
      "POST http://127.0.0.1:4318/api/projects/p1/swarm/batches/batch-1/retry",
    ]);
    expect(JSON.parse(calls[2]?.body ?? "{}")).toEqual({
      planSha: "sha-v1",
      sliceRefs: ["gamma", "delta"],
    });
    expect(JSON.parse(calls[3]?.body ?? "{}")).toEqual({
      planSha: "sha-v1",
      sliceRefs: ["gamma"],
    });

    const received: string[] = [];
    const unsubscribe = onSwarmBatchFrame((frame) => {
      received.push(`${frame.action}:${frame.state}`);
    });
    const parsed = parseSwarmBatchFrame({
      type: "swarm_batch",
      action: "retried",
      projectId: "p1",
      batchId: "batch-1",
      planSha: "sha-v1",
      state: "partial_failure",
      at: "2026-12-16T01:05:00Z",
    });
    expect(parsed).not.toBeNull();
    if (parsed) dispatchSwarmBatchFrame(parsed);
    unsubscribe();
    expect(received).toEqual(["retried:partial_failure"]);
  });

  it("cancels an in-flight initial load and never shows approve or reject buttons when another tab approves concurrently", async () => {
    const pendingLists: Array<(value: ListResult) => void> = [];
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(
      () =>
        new Promise<ListResult>((resolve) => {
          pendingLists.push(resolve);
        }),
    );
    const decideBatch = vi.fn<CodeDenClient["orchestration"]["decideBatch"]>();
    const client = clientWithOrchestration({ listBatches, decideBatch });
    const { stop } = renderSwarmWithRealtime("p1", "2026-12-16T01:00:00Z", client);
    try {
      await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(1));
      expect(screen.queryByTestId("swarm-batch-approve")).toBeNull();

      act(() => {
        dispatchSwarmBatchFrame({
          type: "swarm_batch",
          action: "approved",
          projectId: "p1",
          batchId: "batch-1",
          planSha: "sha-v1",
          state: "active",
          at: "2026-12-16T01:00:05Z",
        });
      });

      await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(2));

      await act(async () => {
        pendingLists[0]?.({ batches: [makeBatch()] });
      });
      expect(screen.queryByTestId("swarm-batch-approve")).toBeNull();
      expect(screen.queryByTestId("swarm-batch-reject")).toBeNull();

      await act(async () => {
        pendingLists[1]?.({
          batches: [
            makeBatch({
              state: "active",
              approvedAt: "2026-12-16T01:00:05Z",
              consumedAt: "2026-12-16T01:00:05Z",
              slices: [makeSlice("alpha"), makeSlice("beta"), makeSlice("gamma")],
            }),
          ],
        });
      });

      const card = await screen.findByTestId("swarm-batch-batch-1");
      expect(card.getAttribute("data-batch-state")).toBe("active");
      expect(screen.getByTestId("swarm-slice-run-id-alpha").textContent).toContain(
        "af-run-alpha-1",
      );
      expect(screen.queryByTestId("swarm-batch-approve")).toBeNull();
      expect(screen.queryByTestId("swarm-batch-reject")).toBeNull();
      expect(decideBatch).not.toHaveBeenCalled();
    } finally {
      stop();
    }
  });

  it("enforces monotonic terminal rejection when another tab rejects during initial load even against stale fetch results", async () => {
    const pendingLists: Array<(value: ListResult) => void> = [];
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(
      () =>
        new Promise<ListResult>((resolve) => {
          pendingLists.push(resolve);
        }),
    );
    const decideBatch = vi.fn<CodeDenClient["orchestration"]["decideBatch"]>();
    const client = clientWithOrchestration({ listBatches, decideBatch });
    const { stop } = renderSwarmWithRealtime("p1", "2026-12-16T01:00:00Z", client);
    try {
      await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(1));

      act(() => {
        dispatchSwarmBatchFrame({
          type: "swarm_batch",
          action: "rejected",
          projectId: "p1",
          batchId: "batch-1",
          planSha: "sha-v1",
          state: "rejected",
          at: "2026-12-16T01:00:06Z",
        });
      });

      await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(2));

      await act(async () => {
        pendingLists[0]?.({ batches: [makeBatch()] });
      });
      expect(screen.queryByTestId("swarm-batch-approve")).toBeNull();
      expect(screen.queryByTestId("swarm-batch-reject")).toBeNull();

      await act(async () => {
        pendingLists[1]?.({ batches: [makeBatch()] });
      });
      await waitFor(() => expect(screen.queryByTestId("swarm-batches-panel")).toBeNull());
      expect(screen.queryByTestId("swarm-batch-approve")).toBeNull();
      expect(screen.queryByTestId("swarm-batch-reject")).toBeNull();
      expect(decideBatch).not.toHaveBeenCalled();
    } finally {
      stop();
    }
  });

  it("immediately hides approve and reject buttons and cancels an in-flight updatedAt re-query on concurrent cross-tab approval", async () => {
    const pendingLists: Array<(value: ListResult) => void> = [];
    let listCalls = 0;
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(() => {
      listCalls += 1;
      if (listCalls === 1) return Promise.resolve({ batches: [makeBatch()] });
      return new Promise<ListResult>((resolve) => {
        pendingLists.push(resolve);
      });
    });
    const decideBatch = vi.fn<CodeDenClient["orchestration"]["decideBatch"]>();
    const client = clientWithOrchestration({ listBatches, decideBatch });
    const { rerender, stop, view } = renderSwarmWithRealtime("p1", "2026-12-16T01:00:00Z", client);
    try {
      await screen.findByTestId("swarm-batch-approve");
      expect(listBatches).toHaveBeenCalledTimes(1);

      rerender(view("2026-12-16T01:05:00Z"));
      await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(2));

      act(() => {
        dispatchSwarmBatchFrame({
          type: "swarm_batch",
          action: "approved",
          projectId: "p1",
          batchId: "batch-1",
          planSha: "sha-v1",
          state: "active",
          at: "2026-12-16T01:05:01Z",
        });
      });

      await waitFor(() => expect(screen.queryByTestId("swarm-batch-approve")).toBeNull());
      expect(screen.queryByTestId("swarm-batch-reject")).toBeNull();
      await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(3));

      await act(async () => {
        pendingLists[0]?.({ batches: [makeBatch()] });
      });
      expect(screen.queryByTestId("swarm-batch-approve")).toBeNull();
      expect(screen.queryByTestId("swarm-batch-reject")).toBeNull();

      await act(async () => {
        pendingLists[1]?.({
          batches: [
            makeBatch({
              state: "active",
              approvedAt: "2026-12-16T01:05:01Z",
              consumedAt: "2026-12-16T01:05:01Z",
              slices: [makeSlice("alpha"), makeSlice("beta"), makeSlice("gamma")],
            }),
          ],
        });
      });

      await waitFor(() =>
        expect(screen.getByTestId("swarm-slice-run-id-beta").textContent).toContain(
          "af-run-beta-1",
        ),
      );
      expect(screen.queryByTestId("swarm-batch-approve")).toBeNull();
      expect(screen.queryByTestId("swarm-batch-reject")).toBeNull();
      expect(decideBatch).not.toHaveBeenCalled();
    } finally {
      stop();
    }
  });

  it("coalesces back-to-back realtime frames during initial load without re-exposing approve or reject buttons", async () => {
    const pendingLists: Array<(value: ListResult) => void> = [];
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(
      () =>
        new Promise<ListResult>((resolve) => {
          pendingLists.push(resolve);
        }),
    );
    const client = clientWithOrchestration({ listBatches });
    const { stop } = renderSwarmWithRealtime("p1", "2026-12-16T01:00:00Z", client);
    try {
      await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(1));

      act(() => {
        dispatchSwarmBatchFrame({
          type: "swarm_batch",
          action: "revised",
          projectId: "p1",
          batchId: "batch-1",
          planSha: "sha-v2",
          state: "proposed",
          at: "2026-12-16T01:00:02Z",
        });
        dispatchSwarmBatchFrame({
          type: "swarm_batch",
          action: "approved",
          projectId: "p1",
          batchId: "batch-1",
          planSha: "sha-v2",
          state: "active",
          at: "2026-12-16T01:00:03Z",
        });
      });

      await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(2));

      await act(async () => {
        pendingLists[0]?.({ batches: [makeBatch({ planSha: "sha-v1", state: "proposed" })] });
      });
      expect(screen.queryByTestId("swarm-batch-approve")).toBeNull();
      expect(screen.queryByTestId("swarm-batch-reject")).toBeNull();

      await act(async () => {
        pendingLists[1]?.({
          batches: [
            makeBatch({
              planSha: "sha-v2",
              state: "active",
              approvedAt: "2026-12-16T01:00:03Z",
              consumedAt: "2026-12-16T01:00:03Z",
              slices: [makeSlice("alpha"), makeSlice("beta"), makeSlice("gamma")],
            }),
          ],
        });
      });

      const card = await screen.findByTestId("swarm-batch-batch-1");
      expect(card.getAttribute("data-batch-state")).toBe("active");
      expect(screen.queryByTestId("swarm-batch-approve")).toBeNull();
      expect(screen.queryByTestId("swarm-batch-reject")).toBeNull();
    } finally {
      stop();
    }
  });

  it("re-queries active swarm batches when the realtime socket opens after a pre-open initial fetch", async () => {
    const connectionListeners = new Set<(state: ConnectionState) => void>();
    let listCalls = 0;
    const listBatches = vi.fn<CodeDenClient["orchestration"]["listBatches"]>(async () => {
      listCalls += 1;
      if (listCalls === 1) return { batches: [makeBatch()] };
      return {
        batches: [
          makeBatch({
            state: "active",
            approvedAt: "2026-12-16T01:00:04Z",
            consumedAt: "2026-12-16T01:00:04Z",
            slices: [makeSlice("alpha"), makeSlice("beta"), makeSlice("gamma")],
          }),
        ],
      };
    });
    const base = clientWithOrchestration({ listBatches });
    const client: CodeDenClient = {
      ...base,
      onConnectionChange(listener) {
        connectionListeners.add(listener);
        listener("connecting");
        return () => connectionListeners.delete(listener);
      },
    };
    const { stop } = renderSwarmWithRealtime("p1", "2026-12-16T01:00:00Z", client);
    try {
      await screen.findByTestId("swarm-batch-approve");
      expect(listBatches).toHaveBeenCalledTimes(1);

      act(() => {
        for (const listener of connectionListeners) listener("open");
      });

      await waitFor(() => expect(listBatches).toHaveBeenCalledTimes(2));
      await waitFor(() => expect(screen.queryByTestId("swarm-batch-approve")).toBeNull());
      expect(screen.queryByTestId("swarm-batch-reject")).toBeNull();
      expect(screen.getByTestId("swarm-batch-batch-1").getAttribute("data-batch-state")).toBe(
        "active",
      );
    } finally {
      stop();
    }
  });
});
