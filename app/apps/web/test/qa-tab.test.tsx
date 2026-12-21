import type {
  AfPr,
  AfRun,
  QaAttempt,
  QaJobResult,
  QaNodeListResponse,
  QaRequest,
  QaVerdict,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfRunPanel } from "@/components/af/af-run-panel";
import {
  canMutateQaSession,
  evaluateQaOverallVerdict,
  resolveRunPrCommit,
  selectPlatformAttempt,
} from "@/components/qa/qa-helpers";
import { TaskQaTab } from "@/components/qa/task-qa-tab";
import type { CodeDenClient } from "@/lib/api/client";
import type { Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { httpQaApi } from "@/lib/api/qa-api";
import { renderWithClient } from "./utils";

const SHA_A = "a".repeat(64);
const SHA_B = "b".repeat(64);
const SHA_C = "c".repeat(64);
const SHA_D = "d".repeat(64);
const COMMIT_SHA = "7c1e4d9a12b34c567890abcdef1234567890abcd";

function makeResult(overrides: Partial<QaJobResult> = {}): QaJobResult {
  return {
    status: "PASS",
    code: null,
    builtCommitSha: COMMIT_SHA,
    artifactSha256: SHA_A,
    installedSha256: SHA_A,
    appQaRunId: "dq-qa-req-1-android-1",
    deviceId: "pixel7_api34_afqa",
    deviceName: "Pixel 7 · API 34",
    osVersion: "Android 14",
    requiredTestIds: ["agentflow-launch-smoke"],
    tests: [{ id: "agentflow-launch-smoke", status: "PASS", durationMs: 1200 }],
    failedStep: null,
    resultSha256: SHA_B,
    isAfRunDone: false,
    ...overrides,
  };
}

function makeAttempt(overrides: Partial<QaAttempt> = {}): QaAttempt {
  return {
    requestId: "qa-req-1",
    platform: "android",
    attempt: 1,
    state: "reported",
    cause: "initial",
    cancelRequestedAt: null,
    result: makeResult(),
    artifacts: [
      {
        artifactId: "android-attempt1-summary.json",
        kind: "summary_json",
        relPath: "requests/qa-req-1/android/1/android-attempt1-summary.json",
        sha256: SHA_C,
        bytes: 512,
      },
    ],
    isAfRunDone: false,
    ...overrides,
  };
}

function makeRequest(overrides: Partial<QaRequest> = {}): QaRequest {
  return {
    requestId: "qa-req-1",
    projectId: "proj-1",
    afRun: "run-91c4",
    cardKey: "card:142",
    afRequestId: null,
    commitSha: COMMIT_SHA,
    suiteId: "p0-smoke",
    suiteVersion: "v4",
    requiredPlatforms: ["android", "ios"],
    payloadSha256: SHA_D,
    state: "approved",
    approvedBy: "local-human",
    approvedAt: "2026-11-26T09:30:00.000Z",
    attempts: [],
    isAfRunDone: false,
    ...overrides,
  };
}

function makePr(overrides: Partial<AfPr> = {}): AfPr {
  return {
    run: "run-91c4",
    sha: COMMIT_SHA,
    url: "https://github.com/org/repo/pull/142",
    merged: false,
    ...overrides,
  };
}

function makeClientWithQa(
  requests: QaRequest[],
  overrides: Partial<CodeDenClient["qa"]> = {},
): CodeDenClient {
  const base = createMockClient();
  let current = structuredClone(requests);
  return {
    ...base,
    qa: {
      listNodes: vi.fn(async () => ({ nodes: [], anyOnline: false })),
      listRequests: vi.fn(async () => ({ requests: structuredClone(current) })),
      getRequest: vi.fn(async (id: string) => {
        const found = current.find((r) => r.requestId === id);
        if (!found) throw new Error(`Missing request ${id}`);
        return structuredClone(found);
      }),
      createRequest: vi.fn(async (body) => {
        const created = makeRequest({
          requestId: body.requestId,
          projectId: body.projectId,
          afRun: body.afRun,
          suiteId: body.suiteId,
          requiredPlatforms: body.requiredPlatforms,
          state: "draft",
          approvedBy: null,
          approvedAt: null,
          attempts: [],
        });
        current = [created, ...current];
        return structuredClone(created);
      }),
      approveRequest: vi.fn(async (requestId) => {
        current = current.map((r) =>
          r.requestId === requestId
            ? {
                ...r,
                state: "approved",
                approvedBy: "local-human",
                approvedAt: "2026-11-26T09:35:00.000Z",
              }
            : r,
        );
        const found = current.find((r) => r.requestId === requestId);
        if (!found) throw new Error(`Missing request ${requestId}`);
        return structuredClone(found);
      }),
      cancelAttempt: vi.fn(async (requestId, platform, attempt) => {
        let updatedAttempt: QaAttempt | undefined;
        current = current.map((r) =>
          r.requestId === requestId
            ? {
                ...r,
                attempts: r.attempts.map((a) => {
                  if (a.platform !== platform || a.attempt !== attempt) return a;
                  updatedAttempt = {
                    ...a,
                    cancelRequestedAt: "2026-11-26T09:40:00.000Z",
                  };
                  return updatedAttempt;
                }),
              }
            : r,
        );
        if (!updatedAttempt) throw new Error(`Missing attempt ${requestId}/${platform}/${attempt}`);
        return structuredClone(updatedAttempt);
      }),
      rerunPlatform: vi.fn(async (requestId, platform) => {
        let createdAttempt: QaAttempt | undefined;
        current = current.map((r) => {
          if (r.requestId !== requestId) return r;
          const maxAttempt = r.attempts
            .filter((a) => a.platform === platform)
            .reduce((acc, a) => Math.max(acc, a.attempt), 0);
          createdAttempt = makeAttempt({
            requestId,
            platform,
            attempt: maxAttempt + 1,
            state: "queued",
            cause: "human_rerun",
            result: null,
            artifacts: [],
          });
          return {
            ...r,
            attempts: [...r.attempts, createdAttempt],
          };
        });
        if (!createdAttempt) throw new Error(`Missing request ${requestId}`);
        return structuredClone(createdAttempt);
      }),
      artifactUrl: (requestId, platform, attempt, artifactId) =>
        `/api/qa/requests/${encodeURIComponent(requestId)}/jobs/${encodeURIComponent(platform)}/${attempt}/artifacts/${encodeURIComponent(artifactId)}`,
      fetchArtifact: vi.fn(async (_requestId, _platform, _attempt, artifactId) => ({
        contentType: artifactId.endsWith(".json")
          ? "application/json; charset=utf-8"
          : "text/plain; charset=utf-8",
        sha256: SHA_C,
        blob: new Blob([JSON.stringify({ artifactId, ok: true })], {
          type: "application/json",
        }),
        text: JSON.stringify({ artifactId, ok: true }, null, 2),
      })),
      ...overrides,
    },
  };
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("QA-3 verdict & helper invariants", () => {
  it("prevents overall PASS when any required platform is BLOCKED, unknown, or missing", () => {
    const androidPass = makeAttempt({ platform: "android", attempt: 1 });
    const iosBlocked = makeAttempt({
      platform: "ios",
      attempt: 1,
      result: {
        ...makeResult(),
        status: "BLOCKED",
        code: "device_unavailable",
      },
    });
    const iosUnknown = makeAttempt({
      platform: "ios",
      attempt: 1,
      state: "unknown",
      result: null,
    });
    const androidFail = makeAttempt({
      platform: "android",
      attempt: 1,
      result: {
        ...makeResult(),
        status: "FAIL",
        failedStep: "pairing.reconnect",
      },
    });
    const iosPass = makeAttempt({
      platform: "ios",
      attempt: 1,
      result: { ...makeResult(), status: "PASS", deviceName: "iPhone 16" },
    });

    expect(evaluateQaOverallVerdict(["android", "ios"], [androidPass, iosBlocked])).toBe("BLOCKED");
    expect(evaluateQaOverallVerdict(["android", "ios"], [androidPass, iosUnknown])).toBe("unknown");
    expect(evaluateQaOverallVerdict(["android", "ios"], [androidPass])).toBe("queued");
    expect(evaluateQaOverallVerdict(["android", "ios"], [androidFail, iosBlocked])).toBe("FAIL");
    expect(evaluateQaOverallVerdict(["android", "ios"], [androidPass, iosPass])).toBe("PASS");
  });

  it("isolates attempt N from attempt M and resolves PR commit strictly from prs[].sha", () => {
    const req = makeRequest({
      attempts: [
        makeAttempt({
          platform: "ios",
          attempt: 1,
          artifacts: [
            {
              artifactId: "ios-attempt-1.png",
              kind: "screenshot",
              relPath: "requests/qa-req-1/ios/1/ios-attempt-1.png",
              sha256: SHA_A,
              bytes: 1200,
            },
          ],
          result: { ...makeResult(), status: "BLOCKED", code: "device_unavailable" },
        }),
        makeAttempt({
          platform: "ios",
          attempt: 2,
          cause: "human_rerun",
          artifacts: [
            {
              artifactId: "ios-attempt-2.png",
              kind: "screenshot",
              relPath: "requests/qa-req-1/ios/2/ios-attempt-2.png",
              sha256: SHA_B,
              bytes: 1800,
            },
          ],
          result: { ...makeResult(), status: "PASS" },
        }),
      ],
    });

    const a1 = selectPlatformAttempt(req, "ios", 1);
    const a2 = selectPlatformAttempt(req, "ios", 2);
    expect(a1?.attempt).toBe(1);
    expect(a1?.result?.status).toBe("BLOCKED");
    expect(a1?.artifacts.map((a) => a.artifactId)).toEqual(["ios-attempt-1.png"]);
    expect(a2?.attempt).toBe(2);
    expect(a2?.result?.status).toBe("PASS");
    expect(a2?.artifacts.map((a) => a.artifactId)).toEqual(["ios-attempt-2.png"]);

    expect(resolveRunPrCommit("run-91c4", [makePr()])?.sha).toBe(COMMIT_SHA);
    expect(resolveRunPrCommit("run-other", [makePr()])).toBeNull();

    expect(canMutateQaSession("local_owner")).toBe(true);
    expect(canMutateQaSession("desktop:attach")).toBe(true);
    expect(canMutateQaSession("mobile:standard")).toBe(true);
    expect(canMutateQaSession("mobile:readonly")).toBe(false);
    expect(canMutateQaSession("qa:node")).toBe(false);
    expect(canMutateQaSession("unauthorized")).toBe(false);
  });
});

describe("TaskQaTab UI", () => {
  it("never shows overall PASS when one required platform is BLOCKED or unknown", async () => {
    const blockedReq = makeRequest({
      attempts: [
        makeAttempt({ platform: "android", attempt: 1 }),
        makeAttempt({
          platform: "ios",
          attempt: 1,
          result: {
            ...makeResult(),
            status: "BLOCKED",
            code: "device_unavailable",
            deviceName: "iPhone 16 · iOS 18.2",
            osVersion: "iOS 18.2",
          },
        }),
      ],
    });
    const client = makeClientWithQa([blockedReq]);
    const { unmount } = renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      client,
    );

    const overall = await screen.findByTestId("qa-overall-verdict");
    expect(overall.getAttribute("data-verdict")).toBe("BLOCKED");
    expect(screen.getByTestId("qa-overall-verdict-badge").textContent).toBe("판정 못 함");
    expect(screen.getByTestId("qa-not-af-run-done")).toBeTruthy();
    unmount();

    const unknownReq = makeRequest({
      requestId: "qa-req-unknown",
      attempts: [
        makeAttempt({ requestId: "qa-req-unknown", platform: "android", attempt: 1 }),
        makeAttempt({
          requestId: "qa-req-unknown",
          platform: "ios",
          attempt: 1,
          state: "unknown",
          cancelRequestedAt: "2026-11-26T09:45:00.000Z",
          result: null,
          artifacts: [],
        }),
      ],
    });
    const unknownClient = makeClientWithQa([unknownReq]);
    renderWithClient(
      <TaskQaTab
        projectId="proj-1"
        afRun="run-91c4"
        prs={[makePr()]}
        sessionScope="local_owner"
        nodes={[]}
      />,
      unknownClient,
    );

    const unknownVerdict = await screen.findByTestId("qa-overall-verdict");
    expect(unknownVerdict.getAttribute("data-verdict")).toBe("unknown");
    expect(screen.getByTestId("qa-cancel-in-flight").textContent).toContain(
      "취소 요청됨 · 노드 오프라인",
    );
  });

  it("isolates attempt 1 and attempt 2 artifacts and results without mixing", async () => {
    const req = makeRequest({
      attempts: [
        makeAttempt({
          platform: "android",
          attempt: 1,
          artifacts: [
            {
              artifactId: "android-a1-fail.json",
              kind: "summary_json",
              relPath: "requests/qa-req-1/android/1/android-a1-fail.json",
              sha256: SHA_A,
              bytes: 300,
            },
          ],
          result: {
            ...makeResult(),
            status: "FAIL" as QaVerdict,
            failedStep: "attempt1.broken.step",
          },
        }),
        makeAttempt({
          platform: "android",
          attempt: 2,
          cause: "human_rerun",
          artifacts: [
            {
              artifactId: "android-a2-pass.json",
              kind: "summary_json",
              relPath: "requests/qa-req-1/android/2/android-a2-pass.json",
              sha256: SHA_B,
              bytes: 420,
            },
          ],
          result: {
            ...makeResult(),
            status: "PASS",
            failedStep: null,
          },
        }),
        makeAttempt({
          platform: "ios",
          attempt: 1,
          artifacts: [
            {
              artifactId: "ios-a1-pass.json",
              kind: "summary_json",
              relPath: "requests/qa-req-1/ios/1/ios-a1-pass.json",
              sha256: SHA_C,
              bytes: 280,
            },
          ],
        }),
      ],
    });
    const client = makeClientWithQa([req]);
    renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      client,
    );

    const androidCard = await screen.findByTestId("qa-platform-card-android");
    expect(within(androidCard).getByText("android-a2-pass.json")).toBeTruthy();
    expect(within(androidCard).queryByText("android-a1-fail.json")).toBeNull();
    expect(within(androidCard).queryByText("attempt1.broken.step")).toBeNull();

    fireEvent.click(within(androidCard).getByTestId("qa-attempt-select-android-1"));
    expect(within(androidCard).getByText("android-a1-fail.json")).toBeTruthy();
    expect(within(androidCard).getByText(/attempt1\.broken\.step/)).toBeTruthy();
    expect(within(androidCard).queryByText("android-a2-pass.json")).toBeNull();

    fireEvent.click(within(androidCard).getByTestId("qa-artifact-open-android-a1-fail.json"));
    const viewer = await screen.findByTestId("qa-evidence-viewer");
    await waitFor(() => {
      expect(viewer.textContent).toContain("android-a1-fail.json");
    });
    expect(client.qa.fetchArtifact).toHaveBeenCalledWith(
      "qa-req-1",
      "android",
      1,
      "android-a1-fail.json",
    );
  });

  it("hides Approve, Cancel, Rerun, and Create buttons completely for readonly or unauthorized sessions", async () => {
    const draftReq = makeRequest({
      state: "draft",
      approvedBy: null,
      approvedAt: null,
      attempts: [
        makeAttempt({
          platform: "android",
          attempt: 1,
          state: "running",
          result: null,
          artifacts: [],
        }),
      ],
    });
    const client = makeClientWithQa([draftReq]);

    const { unmount } = renderWithClient(
      <TaskQaTab
        projectId="proj-1"
        afRun="run-91c4"
        prs={[makePr()]}
        sessionScope="mobile:readonly"
      />,
      client,
    );

    await screen.findByTestId("qa-draft-authority");
    expect(screen.queryByTestId("qa-approve-btn")).toBeNull();
    expect(screen.queryByTestId("qa-cancel-btn-android-1")).toBeNull();
    expect(screen.queryByTestId("qa-rerun-btn-android")).toBeNull();
    expect(screen.queryByTestId("qa-create-btn")).toBeNull();
    unmount();

    renderWithClient(
      <TaskQaTab
        projectId="proj-1"
        afRun="run-91c4"
        prs={[makePr()]}
        sessionScope="unauthorized"
      />,
      client,
    );

    await screen.findByTestId("qa-draft-authority");
    expect(screen.queryByTestId("qa-approve-btn")).toBeNull();
    expect(screen.queryByTestId("qa-cancel-btn-android-1")).toBeNull();
    expect(screen.queryByTestId("qa-rerun-btn-android")).toBeNull();
    expect(screen.queryByTestId("qa-create-btn")).toBeNull();
  });

  it("keeps real-device manual check rows unautomated even when Android AVD and iOS Simulator both PASS", async () => {
    const allPassReq = makeRequest({
      attempts: [
        makeAttempt({
          platform: "android",
          attempt: 1,
          result: { ...makeResult(), status: "PASS", deviceName: "Pixel 7 (AVD)" },
        }),
        makeAttempt({
          platform: "ios",
          attempt: 1,
          result: {
            ...makeResult(),
            status: "PASS",
            deviceName: "iPhone 16 (Simulator)",
            osVersion: "iOS 18.2",
          },
        }),
      ],
    });
    const client = makeClientWithQa([allPassReq]);
    renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      client,
    );

    const overall = await screen.findByTestId("qa-overall-verdict");
    expect(overall.getAttribute("data-verdict")).toBe("PASS");

    const manualSection = screen.getByTestId("qa-real-device-manual-section");
    expect(manualSection.textContent).toContain("실기기 확인 필요 (자동 판정 없음)");
    const rows = within(manualSection).getAllByTestId(/^qa-manual-check-/);
    expect(rows.length).toBeGreaterThanOrEqual(3);
    for (const row of rows) {
      expect(row.getAttribute("data-auto-verdict")).toBe("none");
      expect(row.textContent).toContain("자동 판정 없음");
      expect(row.textContent).not.toContain("통과");
      expect(row.textContent).not.toContain("PASS");
    }
  });

  it("creates a QA request strictly from prs[].sha and blocks creation when no PR exists", async () => {
    const emptyClient = makeClientWithQa([]);
    const { unmount } = renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[]} sessionScope="local_owner" />,
      emptyClient,
    );

    expect(await screen.findByTestId("qa-no-pr-notice")).toBeTruthy();
    expect(screen.queryByTestId("qa-commit-input")).toBeNull();
    const disabledCreate = screen.getByTestId<HTMLButtonElement>("qa-create-btn");
    expect(disabledCreate.disabled).toBe(true);
    unmount();

    const withPrClient = makeClientWithQa([]);
    renderWithClient(
      <TaskQaTab
        projectId="proj-1"
        afRun="run-91c4"
        prs={[makePr()]}
        sessionScope="mobile:standard"
      />,
      withPrClient,
    );

    const createBtn = await screen.findByTestId<HTMLButtonElement>("qa-create-btn");
    expect(createBtn.disabled).toBe(false);
    expect(screen.queryByTestId("qa-commit-input")).toBeNull();
    fireEvent.click(createBtn);

    await waitFor(() => {
      expect(withPrClient.qa.createRequest).toHaveBeenCalledTimes(1);
    });
    const callArg = (withPrClient.qa.createRequest as ReturnType<typeof vi.fn>).mock.calls[0]?.[0];
    expect(callArg.projectId).toBe("proj-1");
    expect(callArg.afRun).toBe("run-91c4");
    expect(callArg.suiteId).toBe("p0-smoke");
    expect(callArg.requiredPlatforms).toEqual(["android", "ios"]);
  });

  it("allows owner approval, cancel-in-flight, and platform rerun", async () => {
    const draftReq = makeRequest({
      state: "draft",
      approvedBy: null,
      approvedAt: null,
      attempts: [],
    });
    const client = makeClientWithQa([draftReq]);
    const { unmount } = renderWithClient(
      <TaskQaTab
        projectId="proj-1"
        afRun="run-91c4"
        prs={[makePr()]}
        sessionScope="local_owner"
        draftBotNote="페어링 재연결을 고쳤습니다."
      />,
      client,
    );

    expect(await screen.findByTestId("qa-draft-authority")).toBeTruthy();
    expect(screen.getByTestId("qa-draft-bot-prose").textContent).toContain(
      "페어링 재연결을 고쳤습니다.",
    );

    fireEvent.click(screen.getByTestId("qa-approve-btn"));
    await waitFor(() => {
      expect(client.qa.approveRequest).toHaveBeenCalledWith("qa-req-1", {
        expectedPayloadSha256: SHA_D,
      });
    });
    unmount();

    const activeReq = makeRequest({
      requestId: "qa-req-live",
      attempts: [
        makeAttempt({
          requestId: "qa-req-live",
          platform: "android",
          attempt: 1,
          state: "running",
          result: null,
          artifacts: [],
        }),
        makeAttempt({
          requestId: "qa-req-live",
          platform: "ios",
          attempt: 1,
          state: "reported",
          result: {
            ...makeResult(),
            status: "BLOCKED",
            code: "binding_mismatch",
            artifactSha256: SHA_A,
            installedSha256: SHA_B,
          },
        }),
      ],
    });
    const liveClient = makeClientWithQa([activeReq]);
    renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      liveClient,
    );

    const cancelBtn = await screen.findByTestId("qa-cancel-btn-android-1");
    const bindingChain = screen.getByTestId("qa-binding-chain");
    expect(bindingChain.querySelectorAll("li[data-bad]").length).toBe(1);
    expect(screen.getByTestId("qa-platform-card-ios").textContent).toContain("≠");

    fireEvent.click(cancelBtn);
    await waitFor(() => {
      expect(liveClient.qa.cancelAttempt).toHaveBeenCalledWith("qa-req-live", "android", 1);
    });

    const rerunBtn = screen.getByTestId("qa-rerun-btn-ios");
    fireEvent.click(rerunBtn);
    await waitFor(() => {
      expect(liveClient.qa.rerunPlatform).toHaveBeenCalledWith("qa-req-live", "ios");
    });
    await waitFor(() => {
      expect(screen.getByTestId("qa-platform-card-ios").textContent).not.toContain("≠");
    });
  });

  it("switches AfRunPanel to the QA tab and loads TaskQaTab", async () => {
    const run: AfRun = {
      run: "run-91c4",
      project: "proj-1",
      card_state: "WORKING",
      worktree: "/tmp/wt/run-91c4",
    };
    const client = makeClientWithQa([]);
    renderWithClient(
      <AfRunPanel run={run} projectId="proj-1" prs={[makePr()]} onClose={() => {}} />,
      client,
    );

    expect(screen.getByTestId("af-run-tab-overview").getAttribute("aria-selected")).toBe("true");
    fireEvent.click(screen.getByTestId("af-run-tab-qa"));
    expect(await screen.findByTestId("task-qa-tab")).toBeTruthy();
    expect(await screen.findByTestId("qa-pr-commit-sha")).toBeTruthy();
  });

  it("parses httpQaApi cancelAttempt and rerunPlatform responses with QaAttempt", async () => {
    const cancelled = makeAttempt({
      requestId: "qa-req-http",
      platform: "android",
      attempt: 1,
      state: "running",
      cancelRequestedAt: "2026-11-26T09:41:00.000Z",
    });
    const rerun = makeAttempt({
      requestId: "qa-req-http",
      platform: "ios",
      attempt: 2,
      state: "queued",
      cause: "human_rerun",
    });
    const post = vi.fn(async (path: string, _body: unknown, parse?: (raw: unknown) => unknown) => {
      const payload = path.endsWith("/cancel") ? cancelled : rerun;
      return parse ? parse(payload) : payload;
    });
    const fetcher = {
      get: vi.fn(),
      post,
      put: vi.fn(),
      delete: vi.fn(),
      raw: vi.fn(),
    } as unknown as Fetcher;

    const api = httpQaApi(fetcher, "http://127.0.0.1:4327");
    await expect(api.cancelAttempt("qa-req-http", "android", 1)).resolves.toEqual(cancelled);
    await expect(api.rerunPlatform("qa-req-http", "ios")).resolves.toEqual(rerun);
  });

  it("polls unfinished requests for PASS/cancelled updates without qa.result and stops once settled", async () => {
    let settled = false;
    const client = makeClientWithQa([], {
      listRequests: vi.fn(async () => {
        if (!settled) {
          return {
            requests: [
              makeRequest({
                requestId: "qa-req-poll",
                state: "approved",
                attempts: [
                  makeAttempt({
                    requestId: "qa-req-poll",
                    platform: "android",
                    state: "running",
                    result: null,
                    artifacts: [],
                  }),
                  makeAttempt({
                    requestId: "qa-req-poll",
                    platform: "ios",
                    state: "queued",
                    result: null,
                    artifacts: [],
                  }),
                ],
              }),
            ],
          };
        }
        return {
          requests: [
            makeRequest({
              requestId: "qa-req-poll",
              state: "approved",
              attempts: [
                makeAttempt({
                  requestId: "qa-req-poll",
                  platform: "android",
                  state: "reported",
                  result: makeResult({ status: "PASS" }),
                }),
                makeAttempt({
                  requestId: "qa-req-poll",
                  platform: "ios",
                  state: "reported",
                  result: makeResult({ status: "PASS", appQaRunId: "dq-qa-req-poll-ios-1" }),
                }),
              ],
            }),
          ],
        };
      }),
    });

    vi.useFakeTimers();
    try {
      renderWithClient(
        <TaskQaTab
          projectId="proj-1"
          afRun="run-91c4"
          prs={[makePr()]}
          sessionScope="local_owner"
        />,
        client,
      );

      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(screen.getByTestId("qa-overall-verdict").getAttribute("data-verdict")).toBe("queued");

      settled = true;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2_100);
      });
      expect(screen.getByTestId("qa-overall-verdict").getAttribute("data-verdict")).toBe("PASS");

      const callsAfterSettled = vi.mocked(client.qa.listRequests).mock.calls.length;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(6_000);
      });
      expect(vi.mocked(client.qa.listRequests).mock.calls.length).toBe(callsAfterSettled);
    } finally {
      vi.useRealTimers();
    }
  });

  it("allows creating a new QA request targeting updated PR commit after an earlier request exists", async () => {
    const existingReq = makeRequest({
      requestId: "qa-req-old",
      commitSha: "1111111111111111111111111111111111111111",
      state: "approved",
      attempts: [
        makeAttempt({
          requestId: "qa-req-old",
          platform: "android",
          state: "reported",
          result: makeResult({ status: "FAIL", code: "test_failed" }),
        }),
        makeAttempt({
          requestId: "qa-req-old",
          platform: "ios",
          state: "reported",
          result: makeResult({ status: "PASS" }),
        }),
      ],
    });
    const client = makeClientWithQa([existingReq]);

    renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      client,
    );

    const toggleBtn = await screen.findByTestId("qa-new-request-btn");
    fireEvent.click(toggleBtn);
    const card = await screen.findByTestId("qa-new-request-card");
    expect(within(card).getByTestId("qa-pr-commit-sha").textContent).toContain("7c1e4d9a12b3");

    fireEvent.click(within(card).getByTestId("qa-create-btn"));
    await waitFor(() => {
      expect(client.qa.createRequest).toHaveBeenCalledTimes(1);
    });
    expect(await screen.findByTestId("qa-request-switcher")).toBeTruthy();
  });
});

type QaNodeRow = QaNodeListResponse["nodes"][number];

const PANEL_RUN: AfRun = {
  run: "run-91c4",
  project: "proj-1",
  card_state: "WORKING",
  worktree: "/tmp/wt/run-91c4",
};

function makeNode(overrides: Partial<QaNodeRow> = {}): QaNodeRow {
  return {
    nodeId: "node-studio",
    label: "스튜디오 맥",
    platforms: ["ios"],
    projectIds: ["proj-1"],
    online: true,
    ...overrides,
  };
}

const NON_MATCHING_NODES: QaNodeRow[] = [
  makeNode({ nodeId: "node-other-project", label: "다른 프로젝트 노드", projectIds: ["proj-9"] }),
  makeNode({ nodeId: "node-android-only", label: "안드로이드 전용 노드", platforms: ["android"] }),
  makeNode({ nodeId: "node-sleeping", label: "꺼진 iOS 노드", online: false }),
];

function renderPanel(listNodes: CodeDenClient["qa"]["listNodes"], run: AfRun = PANEL_RUN) {
  const client = makeClientWithQa([makeRequest({ requiredPlatforms: ["ios"] })], { listNodes });
  renderWithClient(<AfRunPanel run={run} prs={[makePr()]} onClose={() => {}} />, client);
}

function statusBarText(): string {
  return screen.getByTestId("qa-node-status-bar").textContent ?? "";
}

function statusTone(): string | null {
  return screen.getByTestId("qa-node-status-bar").getAttribute("data-t");
}

describe("QA node status wire", () => {
  it("queries nodes only after the QA tab opens and shows only the scoped online node label", async () => {
    const listNodes = vi.fn(async () => ({
      nodes: [...NON_MATCHING_NODES, makeNode()],
      anyOnline: true,
    }));
    renderPanel(listNodes);

    expect(screen.getByTestId("af-run-tab-overview").getAttribute("aria-selected")).toBe("true");
    expect(listNodes).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("af-run-tab-qa"));
    await waitFor(() => {
      expect(statusBarText()).toContain("QA 노드 연결됨");
    });
    expect(listNodes).toHaveBeenCalled();
    expect(statusBarText()).toContain("스튜디오 맥");
    for (const node of NON_MATCHING_NODES) {
      expect(statusBarText()).not.toContain(node.label);
    }
  });

  it("treats empty project and platform lists as wildcard", async () => {
    const listNodes = vi.fn(async () => ({
      nodes: [
        makeNode({ nodeId: "node-shared", label: "공용 노드", platforms: [], projectIds: [] }),
      ],
      anyOnline: true,
    }));
    renderPanel(listNodes);

    fireEvent.click(screen.getByTestId("af-run-tab-qa"));
    await waitFor(() => {
      expect(statusBarText()).toContain("QA 노드 연결됨");
    });
    expect(statusBarText()).toContain("공용 노드");
  });

  it("shows offline when only unrelated-project, wrong-platform, or offline nodes exist despite anyOnline", async () => {
    const listNodes = vi.fn(async () => ({ nodes: NON_MATCHING_NODES, anyOnline: true }));
    renderPanel(listNodes);

    fireEvent.click(screen.getByTestId("af-run-tab-qa"));
    await waitFor(() => {
      expect(statusBarText()).toContain("QA 노드 오프라인");
    });
    const text = statusBarText();
    expect(text).not.toContain("QA 노드 연결됨");
    expect(text).not.toContain("QA 노드 확인 불가");
    expect(statusTone()).not.toBe("ok");
  });

  it("keeps node status unknown, not online or offline, when the node query is rejected", async () => {
    const listNodes = vi.fn(async () => {
      throw new Error("노드 조회 실패");
    });
    renderPanel(listNodes);

    fireEvent.click(screen.getByTestId("af-run-tab-qa"));
    await waitFor(() => {
      expect(statusBarText()).toContain("QA 노드 확인 불가");
    });
    expect(listNodes).toHaveBeenCalled();
    const text = statusBarText();
    expect(text).not.toContain("QA 노드 연결됨");
    expect(text).not.toContain("QA 노드 오프라인");
    expect(statusTone()).not.toBe("ok");
  });

  it("refetches on QA re-entry and drops the stale online label when the next node query rejects", async () => {
    const listNodes = vi.fn(async () => ({ nodes: [makeNode()], anyOnline: true }));
    renderPanel(listNodes);

    fireEvent.click(screen.getByTestId("af-run-tab-qa"));
    await waitFor(() => {
      expect(statusBarText()).toContain("QA 노드 연결됨");
    });
    expect(statusBarText()).toContain("스튜디오 맥");
    expect(listNodes).toHaveBeenCalledTimes(1);

    listNodes.mockRejectedValue(new Error("노드 재조회 실패"));
    fireEvent.click(screen.getByTestId("af-run-tab-overview"));
    expect(screen.queryByTestId("qa-node-status-bar")).toBeNull();
    fireEvent.click(screen.getByTestId("af-run-tab-qa"));

    await waitFor(() => {
      expect(listNodes).toHaveBeenCalledTimes(2);
    });
    await waitFor(() => {
      expect(statusBarText()).toContain("QA 노드 확인 불가");
    });
    const text = statusBarText();
    expect(text).not.toContain("QA 노드 연결됨");
    expect(text).not.toContain("스튜디오 맥");
    expect(text).not.toContain("QA 노드 오프라인");
    expect(statusTone()).not.toBe("ok");
  });

  it("does not query nodes when the run has no real project", async () => {
    const listNodes = vi.fn(async () => ({ nodes: [makeNode()], anyOnline: true }));
    renderPanel(listNodes, { ...PANEL_RUN, project: "" });

    fireEvent.click(screen.getByTestId("af-run-tab-qa"));
    await act(async () => {
      await Promise.resolve();
    });
    expect(listNodes).not.toHaveBeenCalled();
    expect(screen.queryByText(/QA 노드 연결됨/)).toBeNull();
  });

  it("httpQaApi.listNodes GETs /qa/nodes and rejects malformed node lists", async () => {
    const node = makeNode({ projectIds: [] });
    let payload: unknown = {
      nodes: [{ ...node, heartbeatAt: "2026-12-22T00:00:00.000Z", token: "secret" }],
      anyOnline: true,
      serverOnly: "x",
    };
    const get = vi.fn(async (_path: string, parse?: (raw: unknown) => unknown) =>
      parse ? parse(payload) : payload,
    );
    const fetcher = {
      get,
      post: vi.fn(),
      put: vi.fn(),
      delete: vi.fn(),
      raw: vi.fn(),
    } as unknown as Fetcher;
    const api = httpQaApi(fetcher, "http://127.0.0.1:4327");

    await expect(api.listNodes()).resolves.toEqual({ nodes: [node], anyOnline: true });
    expect(get.mock.calls[0]?.[0]).toBe("/qa/nodes");

    for (const bad of [
      { nodes: [{ ...node, online: "yes" }], anyOnline: true },
      { nodes: [{ ...node, platforms: ["windows"] }], anyOnline: true },
      { nodes: [node] },
    ]) {
      payload = bad;
      await expect(api.listNodes()).rejects.toThrow();
    }
  });
});
