import {
  type AfPr,
  type AfRun,
  QA_EVIDENCE_SCHEMA_VERSION,
  type QaAttempt,
  type QaEvidenceListResponse,
  type QaJobResult,
  type QaNodeListResponse,
  type QaRequest,
  type QaVerdict,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfRunPanel } from "@/components/af/af-run-panel";
import {
  canMutateQaSession,
  evaluateQaOverallVerdict,
  matchingQaNodes,
  type QaNode,
  resolveCancelNotice,
  resolveRunPrCommit,
  selectPlatformAttempt,
} from "@/components/qa/qa-helpers";
import { TaskQaTab } from "@/components/qa/task-qa-tab";
import type { CodeDenClient } from "@/lib/api/client";
import type { Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { httpQaApi } from "@/lib/api/qa-api";
import { clearScopedComposerDraftStorage } from "@/stores/composer-draft-storage";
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

function makeQaNode(overrides: Partial<QaNode> = {}): QaNode {
  return {
    nodeId: "mac-qa-1",
    label: "QA Mac",
    platforms: ["android", "ios"],
    projectIds: ["proj-1"],
    online: true,
    ...overrides,
  };
}

function makeNodeListResponse(nodes: QaNode[]): QaNodeListResponse {
  return {
    nodes,
    anyOnline: nodes.some((node) => node.online),
  };
}

function makeClientWithQa(
  requests: QaRequest[],
  overrides: Partial<CodeDenClient["qa"]> = {},
  nodes: QaNode[] = [],
): CodeDenClient {
  const base = createMockClient();
  let current = structuredClone(requests);
  return {
    ...base,
    qa: {
      ...base.qa,
      listNodes: vi.fn(async () => structuredClone(makeNodeListResponse(nodes))),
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

function ProjectSwitcherHarness() {
  const [currentProjectId, setCurrentProjectId] = useState("proj-1");
  return (
    <div>
      <button
        type="button"
        data-testid="switch-project-btn"
        onClick={() => setCurrentProjectId("proj-2")}
      >
        switch
      </button>
      <button type="button" data-testid="clear-project-btn" onClick={() => setCurrentProjectId("")}>
        clear
      </button>
      <TaskQaTab
        projectId={currentProjectId}
        afRun="run-91c4"
        prs={[makePr()]}
        sessionScope="local_owner"
      />
    </div>
  );
}

function ProjectReentryHarness() {
  const [currentProjectId, setCurrentProjectId] = useState("proj-1");
  return (
    <div>
      <button
        type="button"
        data-testid="reentry-proj-1-btn"
        onClick={() => setCurrentProjectId("proj-1")}
      >
        proj-1
      </button>
      <button
        type="button"
        data-testid="reentry-proj-2-btn"
        onClick={() => setCurrentProjectId("proj-2")}
      >
        proj-2
      </button>
      <TaskQaTab
        projectId={currentProjectId}
        afRun="run-91c4"
        prs={[makePr()]}
        sessionScope="local_owner"
      />
    </div>
  );
}

afterEach(() => {
  vi.restoreAllMocks();
});

function EvidenceScopeHarness() {
  const [pid, setPid] = useState("proj-1");
  const [rid, setRid] = useState("run-1");
  return (
    <div>
      <button type="button" data-testid="ev-proj-2" onClick={() => setPid("proj-2")}>
        proj-2
      </button>
      <button type="button" data-testid="ev-proj-1" onClick={() => setPid("proj-1")}>
        proj-1
      </button>
      <button type="button" data-testid="ev-run-2" onClick={() => setRid("run-2")}>
        run-2
      </button>
      <TaskQaTab projectId={pid} afRun={rid} prs={[]} />
    </div>
  );
}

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
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      unknownClient,
    );

    const unknownVerdict = await screen.findByTestId("qa-overall-verdict");
    expect(unknownVerdict.getAttribute("data-verdict")).toBe("unknown");
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "offline",
      );
    });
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
    const emptyClient = makeClientWithQa([], {}, [makeQaNode()]);
    const { unmount } = renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[]} sessionScope="local_owner" />,
      emptyClient,
    );

    expect(await screen.findByTestId("qa-no-pr-notice")).toBeTruthy();
    expect(screen.queryByTestId("qa-commit-input")).toBeNull();
    const disabledCreate = screen.getByTestId<HTMLButtonElement>("qa-create-btn");
    expect(disabledCreate.disabled).toBe(true);
    unmount();

    const withPrClient = makeClientWithQa([], {}, [makeQaNode()]);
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
    await waitFor(() => {
      expect(createBtn.disabled).toBe(false);
    });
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
    const client = makeClientWithQa([draftReq], {}, [makeQaNode()]);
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

    const approveBtn = screen.getByTestId<HTMLButtonElement>("qa-approve-btn");
    await waitFor(() => {
      expect(approveBtn.disabled).toBe(false);
    });
    fireEvent.click(approveBtn);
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
    const liveClient = makeClientWithQa([activeReq], {}, [makeQaNode()]);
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

    const rerunBtn = screen.getByTestId<HTMLButtonElement>("qa-rerun-btn-ios");
    await waitFor(() => {
      expect(rerunBtn.disabled).toBe(false);
    });
    fireEvent.click(rerunBtn);
    await waitFor(() => {
      expect(liveClient.qa.rerunPlatform).toHaveBeenCalledWith("qa-req-live", "ios");
    });
    await waitFor(() => {
      expect(screen.getByTestId("qa-platform-card-ios").textContent).not.toContain("≠");
    });
  });

  it("switches AfRunPanel to the QA tab and fetches real QA node availability", async () => {
    const run: AfRun = {
      run: "run-91c4",
      project: "proj-1",
      card_state: "WORKING",
      worktree: "/tmp/wt/run-91c4",
    };
    const offlineClient = makeClientWithQa([]);
    const { unmount } = renderWithClient(
      <AfRunPanel run={run} projectId="proj-1" prs={[makePr()]} onClose={() => {}} />,
      offlineClient,
    );

    expect(screen.getByTestId("af-run-tab-overview").getAttribute("aria-selected")).toBe("true");
    fireEvent.click(screen.getByTestId("af-run-tab-qa"));
    expect(await screen.findByTestId("task-qa-tab")).toBeTruthy();
    expect(await screen.findByTestId("qa-pr-commit-sha")).toBeTruthy();
    await waitFor(() => {
      expect(offlineClient.qa.listNodes).toHaveBeenCalledTimes(1);
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "offline",
      );
    });
    expect(screen.getByTestId<HTMLButtonElement>("qa-create-btn").disabled).toBe(true);
    unmount();

    const onlineClient = makeClientWithQa([], {}, [makeQaNode({ label: "Real QA Runner" })]);
    renderWithClient(
      <AfRunPanel run={run} projectId="proj-1" prs={[makePr()]} onClose={() => {}} />,
      onlineClient,
    );
    fireEvent.click(screen.getByTestId("af-run-tab-qa"));
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain("Real QA Runner");
    expect(screen.getByTestId<HTMLButtonElement>("qa-create-btn").disabled).toBe(false);
  });

  it("parses httpQaApi listNodes, cancelAttempt, and rerunPlatform responses strictly", async () => {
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
    const nodePayload = makeNodeListResponse([makeQaNode()]);
    let nextGetPayload: unknown = nodePayload;
    const transportSignals: AbortSignal[] = [];
    const get = vi.fn(
      (_path: string, parse?: (raw: unknown) => unknown, init?: { signal?: AbortSignal }) =>
        new Promise<unknown>((resolve, reject) => {
          const signal = init?.signal;
          if (signal) {
            transportSignals.push(signal);
            if (signal.aborted) {
              reject(signal.reason);
              return;
            }
            signal.addEventListener("abort", () => reject(signal.reason), { once: true });
          }
          queueMicrotask(() => {
            try {
              resolve(parse ? parse(nextGetPayload) : nextGetPayload);
            } catch (err) {
              reject(err);
            }
          });
        }),
    );
    const post = vi.fn(async (path: string, _body: unknown, parse?: (raw: unknown) => unknown) => {
      const payload = path.endsWith("/cancel") ? cancelled : rerun;
      return parse ? parse(payload) : payload;
    });
    const fetcher = {
      get,
      post,
      put: vi.fn(),
      delete: vi.fn(),
      raw: vi.fn(),
    } as unknown as Fetcher;

    const api = httpQaApi(fetcher, "http://127.0.0.1:4327");
    await expect(api.listNodes()).resolves.toEqual(nodePayload);
    expect(get).toHaveBeenCalledWith("/qa/nodes", expect.any(Function));

    const timedOut = new AbortController();
    const timedOutCall = api.listNodes({ signal: timedOut.signal });
    timedOut.abort(new DOMException("QA node request timed out", "TimeoutError"));
    await expect(timedOutCall).rejects.toHaveProperty("name", "TimeoutError");
    expect(transportSignals).toHaveLength(1);
    expect(transportSignals[0]?.aborted).toBe(true);
    await expect(api.listNodes({ signal: new AbortController().signal })).resolves.toEqual(
      nodePayload,
    );
    expect(transportSignals).toHaveLength(2);
    expect(transportSignals[1]?.aborted).toBe(false);

    await expect(api.cancelAttempt("qa-req-http", "android", 1)).resolves.toEqual(cancelled);
    await expect(api.rerunPlatform("qa-req-http", "ios")).resolves.toEqual(rerun);

    nextGetPayload = {
      nodes: [{ ...makeQaNode(), online: "true" }],
      anyOnline: true,
    };
    await expect(api.listNodes()).rejects.toThrow();

    nextGetPayload = {
      nodes: [{ ...makeQaNode(), online: undefined }],
      anyOnline: true,
    };
    await expect(api.listNodes()).rejects.toThrow();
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
      const nodeCallsAfterSettled = vi.mocked(client.qa.listNodes).mock.calls.length;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(15_100);
      });
      expect(vi.mocked(client.qa.listRequests).mock.calls.length).toBe(callsAfterSettled);
      expect(vi.mocked(client.qa.listNodes).mock.calls.length).toBeGreaterThan(
        nodeCallsAfterSettled,
      );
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
    const client = makeClientWithQa([existingReq], {}, [makeQaNode()]);

    renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      client,
    );

    const toggleBtn = await screen.findByTestId("qa-new-request-btn");
    fireEvent.click(toggleBtn);
    const card = await screen.findByTestId("qa-new-request-card");
    expect(within(card).getByTestId("qa-pr-commit-sha").textContent).toContain("7c1e4d9a12b3");

    const createBtn = within(card).getByTestId<HTMLButtonElement>("qa-create-btn");
    await waitFor(() => {
      expect(createBtn.disabled).toBe(false);
    });
    fireEvent.click(createBtn);
    await waitFor(() => {
      expect(client.qa.createRequest).toHaveBeenCalledTimes(1);
    });
    expect(await screen.findByTestId("qa-request-switcher")).toBeTruthy();
  });

  it("stays fail-closed while node status is loading, empty, or errored, and preserves requests on error", async () => {
    const pendingNodes = Promise.withResolvers<QaNodeListResponse>();
    const draftReq = makeRequest({
      state: "draft",
      approvedBy: null,
      approvedAt: null,
      attempts: [],
    });
    const loadingClient = makeClientWithQa([draftReq], {
      listNodes: vi.fn(() => pendingNodes.promise),
    });
    const { unmount } = renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      loadingClient,
    );

    const statusBar = await screen.findByTestId("qa-node-status-bar");
    expect(statusBar.getAttribute("data-node-status")).toBe("loading");
    expect(statusBar.textContent).toContain("QA 노드 연결 확인 중");
    const approveBtn = await screen.findByTestId<HTMLButtonElement>("qa-approve-btn");
    expect(approveBtn.disabled).toBe(true);

    pendingNodes.resolve({ nodes: [], anyOnline: false });
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "offline",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain("QA 노드 오프라인");
    expect(approveBtn.disabled).toBe(true);
    unmount();

    const loadingRunningNodes = Promise.withResolvers<QaNodeListResponse>();
    const runningReq = makeRequest({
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
    const loadingCancelClient = makeClientWithQa([runningReq], {
      listNodes: vi.fn(() => loadingRunningNodes.promise),
    });
    const loadingCancelRender = renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      loadingCancelClient,
    );
    expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
      "loading",
    );
    expect((await screen.findByTestId<HTMLButtonElement>("qa-cancel-btn-android-1")).disabled).toBe(
      false,
    );
    loadingCancelRender.unmount();

    const errorClient = makeClientWithQa([draftReq], {
      listNodes: vi.fn(async () => {
        throw new Error("HTTP 500");
      }),
    });
    const errorRender = renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      errorClient,
    );

    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "error",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain(
      "QA 노드 상태를 확인하지 못했습니다",
    );
    expect(screen.getByTestId("qa-draft-authority")).toBeTruthy();
    expect(screen.getByTestId<HTMLButtonElement>("qa-approve-btn").disabled).toBe(true);
    expect(screen.getByTestId("qa-node-retry-btn")).toBeTruthy();

    fireEvent.click(screen.getByTestId("qa-node-retry-btn"));
    await waitFor(() => {
      expect(errorClient.qa.listNodes).toHaveBeenCalledTimes(2);
    });
    errorRender.unmount();

    const zodErr = new Error('[{"code":"invalid_type","path":["nodes",0,"online"]}]');
    zodErr.name = "ZodError";
    const schemaErrorClient = makeClientWithQa([], {
      listNodes: vi.fn(async () => {
        throw zodErr;
      }),
    });
    renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      schemaErrorClient,
    );
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "error",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain(
      "QA 노드 응답 형식을 확인하지 못했습니다",
    );
    expect(screen.getByTestId("qa-node-status-bar").textContent).not.toContain("invalid_type");
  });

  it("enforces project scoping, offline exclusion, wildcard arrays, and per-platform create/approve/rerun gating", async () => {
    const otherProjectNode = makeQaNode({ nodeId: "other-1", projectIds: ["proj-other"] });
    const offlineNode = makeQaNode({ nodeId: "offline-1", online: false });
    const wildcardProjectNode = makeQaNode({
      nodeId: "wild-proj",
      label: " ",
      projectIds: [],
      platforms: [],
    });
    expect(matchingQaNodes([otherProjectNode, offlineNode], "proj-1")).toEqual([]);
    expect(matchingQaNodes([otherProjectNode, makeQaNode()], " proj-1 ")).toHaveLength(1);
    expect(matchingQaNodes([wildcardProjectNode], "proj-1")).toEqual([wildcardProjectNode]);

    const otherOnlyClient = makeClientWithQa([], {
      listNodes: vi.fn(async () => ({ nodes: [otherProjectNode, offlineNode], anyOnline: true })),
    });
    const { unmount } = renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      otherOnlyClient,
    );
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "offline",
      );
    });
    expect(screen.getByTestId<HTMLButtonElement>("qa-create-btn").disabled).toBe(true);
    unmount();

    const androidOnlyCreateClient = makeClientWithQa([], {}, [
      makeQaNode({ nodeId: "android-only", label: "Android Runner", platforms: ["android"] }),
    ]);
    const androidCreateRender = renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      androidOnlyCreateClient,
    );
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(screen.getByTestId<HTMLButtonElement>("qa-create-btn").disabled).toBe(true);
    fireEvent.click(screen.getByTestId("qa-create-platform-ios"));
    expect(screen.getByTestId<HTMLButtonElement>("qa-create-btn").disabled).toBe(false);
    androidCreateRender.unmount();

    const draftBothPlatforms = makeRequest({
      state: "draft",
      approvedBy: null,
      approvedAt: null,
      requiredPlatforms: ["android", "ios"],
      attempts: [],
    });
    const androidOnlyApproveClient = makeClientWithQa([draftBothPlatforms], {}, [
      makeQaNode({ nodeId: "android-only", label: "Android Runner", platforms: ["android"] }),
    ]);
    const androidApproveRender = renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      androidOnlyApproveClient,
    );
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(screen.getByTestId<HTMLButtonElement>("qa-approve-btn").disabled).toBe(true);
    androidApproveRender.unmount();

    const approvedReq = makeRequest({
      attempts: [
        makeAttempt({ platform: "android", attempt: 1, state: "reported" }),
        makeAttempt({ platform: "ios", attempt: 1, state: "reported" }),
      ],
    });
    const androidOnlyClient = makeClientWithQa([approvedReq], {}, [
      makeQaNode({ nodeId: "android-only", label: "Android Runner", platforms: ["android"] }),
    ]);
    const androidRender = renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      androidOnlyClient,
    );
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain("Android Runner");
    expect(screen.getByTestId("qa-node-status-bar").textContent).not.toContain("iOS");
    expect(screen.getByTestId<HTMLButtonElement>("qa-rerun-btn-android").disabled).toBe(false);
    expect(screen.getByTestId<HTMLButtonElement>("qa-rerun-btn-ios").disabled).toBe(true);
    androidRender.unmount();

    const splitNodesClient = makeClientWithQa([approvedReq], {}, [
      makeQaNode({ nodeId: "n-android", label: " ", platforms: ["android"] }),
      makeQaNode({ nodeId: "n-ios", label: "iOS Mac", platforms: ["ios"] }),
    ]);
    const splitRender = renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      splitNodesClient,
    );
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain("n-android 외 1대");
    expect(screen.getByTestId<HTMLButtonElement>("qa-rerun-btn-android").disabled).toBe(false);
    expect(screen.getByTestId<HTMLButtonElement>("qa-rerun-btn-ios").disabled).toBe(false);
    splitRender.unmount();

    const readonlyOnlineClient = makeClientWithQa([approvedReq], {}, [wildcardProjectNode]);
    renderWithClient(
      <TaskQaTab
        projectId="proj-1"
        afRun="run-91c4"
        prs={[makePr()]}
        sessionScope="mobile:readonly"
      />,
      readonlyOnlineClient,
    );
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain("wild-proj");
    expect(screen.queryByTestId("qa-rerun-btn-android")).toBeNull();
    expect(screen.queryByTestId("qa-rerun-btn-ios")).toBeNull();
  });

  it("blocks execution immediately on online-to-error transition, recovers on offline-to-online poll, and allows cancel while offline", async () => {
    let mode: "online" | "error" | "offline" = "online";
    const runningReq = makeRequest({
      attempts: [
        makeAttempt({
          platform: "android",
          attempt: 1,
          state: "running",
          result: null,
          artifacts: [],
        }),
        makeAttempt({ platform: "ios", attempt: 1, state: "reported" }),
      ],
    });
    const client = makeClientWithQa([runningReq], {
      listNodes: vi.fn(async () => {
        if (mode === "error") throw new Error("network down");
        if (mode === "offline") return { nodes: [], anyOnline: false };
        return makeNodeListResponse([makeQaNode()]);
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
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
      expect(screen.getByTestId<HTMLButtonElement>("qa-rerun-btn-ios").disabled).toBe(false);

      mode = "error";
      await act(async () => {
        await vi.advanceTimersByTimeAsync(15_100);
      });
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "error",
      );
      expect(screen.getByTestId<HTMLButtonElement>("qa-rerun-btn-ios").disabled).toBe(true);
      expect(screen.getByTestId<HTMLButtonElement>("qa-cancel-btn-android-1").disabled).toBe(false);

      mode = "offline";
      await act(async () => {
        await vi.advanceTimersByTimeAsync(15_100);
      });
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "offline",
      );
      expect(screen.getByTestId<HTMLButtonElement>("qa-cancel-btn-android-1").disabled).toBe(false);
      fireEvent.click(screen.getByTestId("qa-cancel-btn-android-1"));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(client.qa.cancelAttempt).toHaveBeenCalledWith("qa-req-1", "android", 1);
      expect(screen.getByTestId("qa-cancel-in-flight").textContent).toContain(
        "취소 요청됨 · 노드 오프라인",
      );

      mode = "online";
      await act(async () => {
        await vi.advanceTimersByTimeAsync(15_100);
      });
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
      expect(screen.getByTestId<HTMLButtonElement>("qa-rerun-btn-ios").disabled).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  it("ignores late wildcard node responses from a previous projectId or authEpoch, rejects empty projectId, and checks per-platform cancel notice", async () => {
    const firstProjectNodes = Promise.withResolvers<QaNodeListResponse>();
    let callCount = 0;
    const client = makeClientWithQa([], {
      listNodes: vi.fn(() => {
        callCount += 1;
        if (callCount === 1) return firstProjectNodes.promise;
        return Promise.resolve({ nodes: [], anyOnline: false });
      }),
    });

    const projectRender = renderWithClient(<ProjectSwitcherHarness />, client);
    expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
      "loading",
    );

    fireEvent.click(screen.getByTestId("switch-project-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "offline",
      );
    });

    firstProjectNodes.resolve(makeNodeListResponse([makeQaNode({ projectIds: [] })]));
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "offline",
      );
    });

    fireEvent.click(screen.getByTestId("clear-project-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "error",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain(
      "프로젝트를 확인할 수 없습니다",
    );
    projectRender.unmount();

    const firstEpochNodes = Promise.withResolvers<QaNodeListResponse>();
    let epochCallCount = 0;
    const epochClient = makeClientWithQa([], {
      listNodes: vi.fn(() => {
        epochCallCount += 1;
        if (epochCallCount === 1) return firstEpochNodes.promise;
        return Promise.resolve({ nodes: [], anyOnline: false });
      }),
    });
    renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-91c4" prs={[makePr()]} sessionScope="local_owner" />,
      epochClient,
    );
    expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
      "loading",
    );

    act(() => {
      clearScopedComposerDraftStorage();
    });
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "offline",
      );
    });

    firstEpochNodes.resolve(makeNodeListResponse([makeQaNode({ projectIds: [] })]));
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "offline",
      );
    });

    const pendingAttempt = makeAttempt({
      platform: "ios",
      state: "running",
      cancelRequestedAt: "2026-11-26T09:40:00.000Z",
      result: null,
    });
    expect(resolveCancelNotice([pendingAttempt], { kind: "loading" })?.label).toBe(
      "취소 요청됨 · 노드 상태 확인 중",
    );
    expect(resolveCancelNotice([pendingAttempt], { kind: "error", message: "500" })?.label).toBe(
      "취소 요청됨 · 노드 상태 확인 불가",
    );
    expect(
      resolveCancelNotice([pendingAttempt], {
        kind: "online",
        nodes: [makeQaNode({ platforms: ["android"] })],
        platforms: ["android"],
      })?.label,
    ).toBe("취소 요청됨 · 노드 오프라인");
  });

  it("does not resurrect cached online readiness on QA → overview → QA re-entry while listNodes is pending", async () => {
    const run: AfRun = {
      run: "run-91c4",
      project: "proj-1",
      card_state: "WORKING",
      worktree: "/tmp/wt/run-91c4",
    };
    const staleNodes = makeNodeListResponse([makeQaNode({ label: "Stale QA Runner" })]);
    const reentryNodes = Promise.withResolvers<QaNodeListResponse>();
    let nodeCalls = 0;
    const client = makeClientWithQa([], {
      listNodes: vi.fn(() => {
        nodeCalls += 1;
        if (nodeCalls === 1) return Promise.resolve(staleNodes);
        return reentryNodes.promise;
      }),
    });
    renderWithClient(
      <AfRunPanel run={run} projectId="proj-1" prs={[makePr()]} onClose={() => {}} />,
      client,
    );

    fireEvent.click(screen.getByTestId("af-run-tab-qa"));
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain("Stale QA Runner");
    await waitFor(() => {
      expect(screen.getByTestId<HTMLButtonElement>("qa-create-btn").disabled).toBe(false);
    });

    fireEvent.click(screen.getByTestId("af-run-tab-overview"));
    expect(screen.queryByTestId("task-qa-tab")).toBeNull();
    fireEvent.click(screen.getByTestId("af-run-tab-qa"));

    const reentryStatus = screen.getByTestId("qa-node-status-bar");
    expect(reentryStatus.getAttribute("data-node-status")).toBe("loading");
    expect(reentryStatus.textContent).not.toContain("Stale QA Runner");
    await waitFor(() => {
      expect(client.qa.listNodes).toHaveBeenCalledTimes(2);
    });
    expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
      "loading",
    );
    expect(screen.getByTestId("qa-node-status-bar").textContent).not.toContain("Stale QA Runner");
    const pendingCreate = await screen.findByTestId<HTMLButtonElement>("qa-create-btn");
    expect(pendingCreate.disabled).toBe(true);
    fireEvent.click(pendingCreate);
    expect(client.qa.createRequest).not.toHaveBeenCalled();

    reentryNodes.resolve(makeNodeListResponse([makeQaNode({ label: "Fresh QA Runner" })]));
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain("Fresh QA Runner");
    expect(screen.getByTestId("qa-node-status-bar").textContent).not.toContain("Stale QA Runner");
    const freshCreate = screen.getByTestId<HTMLButtonElement>("qa-create-btn");
    await waitFor(() => {
      expect(freshCreate.disabled).toBe(false);
    });
    fireEvent.click(freshCreate);
    await waitFor(() => {
      expect(client.qa.createRequest).toHaveBeenCalledTimes(1);
    });
    const callArg = vi.mocked(client.qa.createRequest).mock.calls[0]?.[0];
    expect(callArg?.projectId).toBe("proj-1");
  });

  it("does not resurrect cached online readiness when switching projects away and back in the same mount", async () => {
    const staleNodes = makeNodeListResponse([
      makeQaNode({ label: "Stale QA Runner", projectIds: ["proj-1"] }),
    ]);
    const reentryNodes = Promise.withResolvers<QaNodeListResponse>();
    let nodeCalls = 0;
    const client = makeClientWithQa([], {
      listNodes: vi.fn(() => {
        nodeCalls += 1;
        if (nodeCalls === 1) return Promise.resolve(staleNodes);
        if (nodeCalls === 2) return Promise.resolve(makeNodeListResponse([]));
        return reentryNodes.promise;
      }),
    });
    renderWithClient(<ProjectReentryHarness />, client);

    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain("Stale QA Runner");
    await waitFor(() => {
      expect(screen.getByTestId<HTMLButtonElement>("qa-create-btn").disabled).toBe(false);
    });

    fireEvent.click(screen.getByTestId("reentry-proj-2-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "offline",
      );
    });
    expect(client.qa.listNodes).toHaveBeenCalledTimes(2);

    fireEvent.click(screen.getByTestId("reentry-proj-1-btn"));
    expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
      "loading",
    );
    expect(screen.getByTestId("qa-node-status-bar").textContent).not.toContain("Stale QA Runner");
    await waitFor(() => {
      expect(client.qa.listNodes).toHaveBeenCalledTimes(3);
    });
    expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
      "loading",
    );
    expect(screen.getByTestId("qa-node-status-bar").textContent).not.toContain("Stale QA Runner");
    const pendingCreate = await screen.findByTestId<HTMLButtonElement>("qa-create-btn");
    expect(pendingCreate.disabled).toBe(true);
    fireEvent.click(pendingCreate);
    expect(client.qa.createRequest).not.toHaveBeenCalled();

    reentryNodes.resolve(
      makeNodeListResponse([makeQaNode({ label: "Fresh QA Runner", projectIds: ["proj-1"] })]),
    );
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain("Fresh QA Runner");
    const freshCreate = screen.getByTestId<HTMLButtonElement>("qa-create-btn");
    await waitFor(() => {
      expect(freshCreate.disabled).toBe(false);
    });
    fireEvent.click(freshCreate);
    await waitFor(() => {
      expect(client.qa.createRequest).toHaveBeenCalledTimes(1);
    });
    const callArg = vi.mocked(client.qa.createRequest).mock.calls[0]?.[0];
    expect(callArg?.projectId).toBe("proj-1");
  });

  it("forces a fresh node request on warm A→B→A switches made before any await", async () => {
    const reentryNodes = Promise.withResolvers<QaNodeListResponse>();
    const signals: (AbortSignal | undefined)[] = [];
    const client = makeClientWithQa([], {
      listNodes: vi.fn((opts?: { signal?: AbortSignal }) => {
        signals.push(opts?.signal);
        if (signals.length === 1) {
          return Promise.resolve(makeNodeListResponse([makeQaNode({ label: "Stale QA Runner" })]));
        }
        if (signals.length === 2) return Promise.withResolvers<QaNodeListResponse>().promise;
        return reentryNodes.promise;
      }),
    });
    renderWithClient(<ProjectReentryHarness />, client);

    const warmCreate = await screen.findByTestId<HTMLButtonElement>("qa-create-btn");
    await waitFor(() => {
      expect(warmCreate.disabled).toBe(false);
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain("Stale QA Runner");

    fireEvent.click(screen.getByTestId("reentry-proj-2-btn"));
    fireEvent.click(screen.getByTestId("reentry-proj-1-btn"));
    expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
      "loading",
    );
    expect(screen.getByTestId("qa-node-status-bar").textContent).not.toContain("Stale QA Runner");

    const pendingCreate = await screen.findByTestId<HTMLButtonElement>("qa-create-btn");
    expect(pendingCreate.disabled).toBe(true);
    fireEvent.click(pendingCreate);
    expect(client.qa.createRequest).not.toHaveBeenCalled();
    await waitFor(() => {
      expect(client.qa.listNodes).toHaveBeenCalledTimes(3);
    });
    expect(signals[1]?.aborted).toBe(true);
    expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
      "loading",
    );

    reentryNodes.resolve(makeNodeListResponse([makeQaNode({ label: "Fresh QA Runner" })]));
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(screen.getByTestId("qa-node-status-bar").textContent).toContain("Fresh QA Runner");
    expect(screen.getByTestId("qa-node-status-bar").textContent).not.toContain("Stale QA Runner");
  });

  it("revokes online execution on auth epoch change, aborts the prior-account poll, and recovers under the new account", async () => {
    const priorAccountPoll = Promise.withResolvers<QaNodeListResponse>();
    const nextAccountNodes = Promise.withResolvers<QaNodeListResponse>();
    const signals: (AbortSignal | undefined)[] = [];
    const reportedReq = makeRequest({
      attempts: [
        makeAttempt({ platform: "android", attempt: 1 }),
        makeAttempt({ platform: "ios", attempt: 1 }),
      ],
    });
    const client = makeClientWithQa([reportedReq], {
      listNodes: vi.fn((opts?: { signal?: AbortSignal }) => {
        signals.push(opts?.signal);
        if (signals.length === 1) {
          return Promise.resolve(makeNodeListResponse([makeQaNode({ label: "Account A Runner" })]));
        }
        if (signals.length === 2) return priorAccountPoll.promise;
        return nextAccountNodes.promise;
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
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
      expect(screen.getByTestId<HTMLButtonElement>("qa-rerun-btn-ios").disabled).toBe(false);

      await act(async () => {
        await vi.advanceTimersByTimeAsync(15_100);
      });
      expect(client.qa.listNodes).toHaveBeenCalledTimes(2);
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );

      act(() => {
        clearScopedComposerDraftStorage();
      });
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "loading",
      );
      expect(screen.getByTestId("qa-node-status-bar").textContent).not.toContain(
        "Account A Runner",
      );
      expect(screen.getByTestId<HTMLButtonElement>("qa-rerun-btn-ios").disabled).toBe(true);
      fireEvent.click(screen.getByTestId("qa-rerun-btn-ios"));
      expect(client.qa.rerunPlatform).not.toHaveBeenCalled();
      expect(signals[1]?.aborted).toBe(true);

      priorAccountPoll.resolve(makeNodeListResponse([makeQaNode({ label: "Account A Runner" })]));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(client.qa.listNodes).toHaveBeenCalledTimes(3);
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "loading",
      );
      expect(screen.getByTestId("qa-node-status-bar").textContent).not.toContain(
        "Account A Runner",
      );
      expect(screen.getByTestId<HTMLButtonElement>("qa-rerun-btn-ios").disabled).toBe(true);

      nextAccountNodes.resolve(makeNodeListResponse([makeQaNode({ label: "Account B Runner" })]));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
      expect(screen.getByTestId("qa-node-status-bar").textContent).toContain("Account B Runner");
      expect(screen.getByTestId("qa-node-status-bar").textContent).not.toContain(
        "Account A Runner",
      );
      fireEvent.click(screen.getByTestId("qa-rerun-btn-ios"));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(client.qa.rerunPlatform).toHaveBeenCalledWith("qa-req-1", "ios");
    } finally {
      vi.useRealTimers();
    }
  });

  it("parses httpQaApi listEvidence strictly and rejects non-contract payloads", async () => {
    let nextPayload: unknown = {
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      generatedAt: "2026-12-22T02:00:00.000Z",
      records: [],
      countsByLayer: {
        release_build: 0,
        android_qa_observation: 0,
        static_preflight: 0,
        manual_verification: 0,
        store_decision: 0,
      },
    };
    const get = vi.fn(async (_path: string, parse?: (raw: unknown) => unknown) =>
      parse ? parse(nextPayload) : nextPayload,
    );
    const fetcher = {
      get,
      post: vi.fn(),
      put: vi.fn(),
      delete: vi.fn(),
      raw: vi.fn(),
    } as unknown as Fetcher;

    const api = httpQaApi(fetcher, "http://127.0.0.1:4327");
    await expect(api.listEvidence({ projectId: "proj-1", runId: "run-1" })).resolves.toEqual(
      nextPayload,
    );
    expect(get).toHaveBeenCalledWith(
      "/qa-evidence?projectId=proj-1&runId=run-1",
      expect.any(Function),
    );

    nextPayload = { items: [], records: [] };
    await expect(api.listEvidence({ projectId: "proj-1" })).rejects.toThrow();
  });

  it("loads manual QA evidence in TaskQaTab, supports layer filter restore, re-entry, and surfaces errors", async () => {
    const sha40 = "a".repeat(40);
    const sha64 = "b".repeat(64);
    const evidenceResponse: QaEvidenceListResponse = {
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      generatedAt: "2026-12-22T02:00:00.000Z",
      countsByLayer: {
        release_build: 0,
        android_qa_observation: 1,
        static_preflight: 1,
        manual_verification: 0,
        store_decision: 0,
      },
      records: [
        {
          schema: QA_EVIDENCE_SCHEMA_VERSION,
          evidenceId: "qa-android-tab-1",
          projectId: "proj-1",
          runId: "run-1",
          layer: "android_qa_observation",
          hostCli: "manual_external",
          externalManualHandoff: true,
          submittedBy: "desktop_owner:local-human",
          submittedAt: "2026-12-22T02:00:00.000Z",
          build: {
            platform: "android",
            packageName: "com.example.desk",
            sourceCommitSha: sha40,
            artifactSha256: sha64,
            versionCode: 12,
            versionName: "1.0.12",
            buildVariant: "release",
            producer: "ci",
          },
          device: null,
          triage: null,
          transitions: [],
          staticPreflight: null,
          manualVerification: null,
          storeDecision: null,
          artifacts: [],
          unverifiedScopeNote: null,
          verdict: {
            status: "observed_valid",
            reasons: ["Observed on test device"],
            blockingAndIncompleteCoexist: false,
            isStoreApproval: false,
            isAfRunDone: false,
            isM6ObserveGate: false,
          },
        },
        {
          schema: QA_EVIDENCE_SCHEMA_VERSION,
          evidenceId: "qa-static-tab-1",
          projectId: "proj-1",
          runId: "run-1",
          layer: "static_preflight",
          hostCli: "manual_external",
          externalManualHandoff: true,
          submittedBy: "desktop_owner:local-human",
          submittedAt: "2026-12-22T02:01:00.000Z",
          build: {
            platform: "android",
            packageName: "com.example.desk",
            sourceCommitSha: sha40,
            artifactSha256: null,
            versionCode: 12,
            versionName: "1.0.12",
            buildVariant: "release",
            producer: "ci",
          },
          device: null,
          triage: null,
          transitions: [],
          staticPreflight: null,
          manualVerification: null,
          storeDecision: null,
          artifacts: [],
          unverifiedScopeNote: null,
          verdict: {
            status: "blocked_or_incomplete",
            reasons: ["Blocking issue found"],
            blockingAndIncompleteCoexist: true,
            isStoreApproval: false,
            isAfRunDone: false,
            isM6ObserveGate: false,
          },
        },
      ],
    };

    const listEvidence = vi.fn(async () => structuredClone(evidenceResponse));
    const client = makeClientWithQa([], { listEvidence }, [makeQaNode()]);

    const first = renderWithClient(<TaskQaTab projectId="proj-1" afRun="run-1" prs={[]} />, client);

    expect(await screen.findByTestId("qa-evidence-panel")).toBeTruthy();
    expect(listEvidence).toHaveBeenCalledWith(
      { projectId: "proj-1", runId: "run-1" },
      expect.objectContaining({ signal: expect.any(AbortSignal) }),
    );
    expect(screen.getByTestId("qa-non-approval-disclaimer").textContent).toContain(
      "최종 완료 검증 및 스토어 승인 아님",
    );
    expect(screen.getByTestId("qa-evidence-card-qa-android-tab-1")).toBeTruthy();
    expect(screen.getByTestId("qa-evidence-card-qa-static-tab-1")).toBeTruthy();

    fireEvent.click(screen.getByTestId("qa-layer-filter-static_preflight"));
    expect(screen.queryByTestId("qa-evidence-card-qa-android-tab-1")).toBeNull();
    expect(screen.getByTestId("qa-evidence-card-qa-static-tab-1")).toBeTruthy();
    expect(
      screen.getByTestId("qa-layer-filter-static_preflight").getAttribute("aria-pressed"),
    ).toBe("true");

    fireEvent.click(screen.getByTestId("qa-layer-filter-all"));
    expect(screen.getByTestId("qa-evidence-card-qa-android-tab-1")).toBeTruthy();
    expect(screen.getByTestId("qa-evidence-card-qa-static-tab-1")).toBeTruthy();
    expect(screen.getByTestId("qa-layer-filter-all").getAttribute("aria-pressed")).toBe("true");
    first.unmount();

    const failingClient = makeClientWithQa(
      [],
      {
        listEvidence: vi.fn(async () => {
          throw new Error("evidence backend unavailable");
        }),
      },
      [makeQaNode()],
    );
    renderWithClient(<TaskQaTab projectId="proj-1" afRun="run-1" prs={[]} />, failingClient);
    expect(await screen.findByTestId("qa-manual-evidence-error")).toBeTruthy();
    expect(screen.queryByTestId("qa-evidence-panel")).toBeNull();
  });

  it("never queries or renders manual evidence when afRun is blank", async () => {
    const listEvidence = vi.fn(async () => ({
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      generatedAt: "2026-12-22T02:00:00.000Z",
      countsByLayer: {
        release_build: 0,
        android_qa_observation: 0,
        static_preflight: 0,
        manual_verification: 0,
        store_decision: 0,
      },
      records: [],
    }));
    const client = makeClientWithQa([], { listEvidence }, [makeQaNode()]);

    const empty = renderWithClient(<TaskQaTab projectId="proj-1" afRun="" prs={[]} />, client);
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(listEvidence).not.toHaveBeenCalled();
    expect(screen.queryByTestId("qa-manual-evidence-loading")).toBeNull();
    expect(screen.queryByTestId("qa-manual-evidence-error")).toBeNull();
    expect(screen.queryByTestId("qa-evidence-panel")).toBeNull();
    empty.unmount();

    renderWithClient(<TaskQaTab projectId="proj-1" afRun="   " prs={[]} />, client);
    await waitFor(() => {
      expect(screen.getByTestId("qa-node-status-bar").getAttribute("data-node-status")).toBe(
        "online",
      );
    });
    expect(listEvidence).not.toHaveBeenCalled();
    expect(screen.queryByTestId("qa-manual-evidence-loading")).toBeNull();
    expect(screen.queryByTestId("qa-manual-evidence-error")).toBeNull();
    expect(screen.queryByTestId("qa-evidence-panel")).toBeNull();
  });

  it("renders loading status, empty state with filter group, wrapping styles, and error retry including ZodError", async () => {
    const deferred = Promise.withResolvers<QaEvidenceListResponse>();
    const longAlias =
      "pixel-lab-01-very-long-unbroken-device-alias-identifier-for-narrow-drawer-wrap-check";
    const longReason = "unbroken_reason_token_".repeat(4);
    const makeEmptyResponse = (): QaEvidenceListResponse => ({
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      generatedAt: "2026-12-22T02:00:00.000Z",
      countsByLayer: {
        release_build: 0,
        android_qa_observation: 0,
        static_preflight: 0,
        manual_verification: 0,
        store_decision: 0,
      },
      records: [],
    });
    const makeLongRecordResponse = (): QaEvidenceListResponse => ({
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      generatedAt: "2026-12-22T02:00:00.000Z",
      countsByLayer: {
        release_build: 0,
        android_qa_observation: 1,
        static_preflight: 0,
        manual_verification: 0,
        store_decision: 0,
      },
      records: [
        {
          schema: QA_EVIDENCE_SCHEMA_VERSION,
          evidenceId: "qa-wrap-1",
          projectId: "proj-1",
          runId: "run-1",
          layer: "android_qa_observation",
          hostCli: "manual_external",
          externalManualHandoff: true,
          submittedBy: "desktop_owner:local-human",
          submittedAt: "2026-12-22T02:00:00.000Z",
          build: {
            platform: "android",
            packageName: "com.example.desk",
            sourceCommitSha: "a".repeat(40),
            artifactSha256: "b".repeat(64),
            versionCode: 12,
            versionName: "1.0.12",
            buildVariant: "release",
            producer: "ci",
          },
          device: {
            deviceAlias: longAlias,
            deviceSerialHash: "b".repeat(64),
            dedicatedTestDevice: true,
            dedicatedTestAccount: true,
            notificationsDisabled: true,
            preCaptureConsentRecorded: true,
            screenWidthPx: 1080,
            screenHeightPx: 2400,
            resetAfterRunStatus: "pending_human_reset",
          },
          triage: null,
          transitions: [],
          staticPreflight: null,
          manualVerification: null,
          storeDecision: null,
          artifacts: [],
          unverifiedScopeNote: null,
          verdict: {
            status: "observed_valid",
            reasons: [longReason],
            blockingAndIncompleteCoexist: false,
            isStoreApproval: false,
            isAfRunDone: false,
            isM6ObserveGate: false,
          },
        },
      ],
    });

    const emptyClient = makeClientWithQa([], { listEvidence: vi.fn(() => deferred.promise) }, [
      makeQaNode(),
    ]);
    const emptyView = renderWithClient(
      <TaskQaTab projectId="proj-1" afRun="run-1" prs={[]} />,
      emptyClient,
    );
    const loading = await screen.findByTestId("qa-manual-evidence-loading");
    expect(loading.getAttribute("role")).toBe("status");
    deferred.resolve(makeEmptyResponse());
    const panel = await screen.findByTestId("qa-evidence-panel");
    expect(within(panel).getByRole("group", { name: "자료 계층 필터" })).toBeTruthy();
    expect(within(panel).getByTestId("qa-layer-filter-all").textContent).toContain("전체 (0)");
    expect(within(panel).getByText("등록된 관찰·심사 자료가 없습니다.")).toBeTruthy();
    emptyView.unmount();

    const retryDeferred = Promise.withResolvers<QaEvidenceListResponse>();
    let callIndex = 0;
    const retryListEvidence = vi.fn(async () => {
      callIndex += 1;
      if (callIndex === 1) {
        const zodErr = new Error("invalid schema");
        zodErr.name = "ZodError";
        throw zodErr;
      }
      return retryDeferred.promise;
    });
    const retryClient = makeClientWithQa([], { listEvidence: retryListEvidence }, [makeQaNode()]);
    renderWithClient(<TaskQaTab projectId="proj-1" afRun="run-1" prs={[]} />, retryClient);

    const errBanner = await screen.findByTestId("qa-manual-evidence-error");
    expect(errBanner.getAttribute("role")).toBe("alert");
    expect(errBanner.textContent).toContain("수동 관찰·심사 자료 응답 형식을 확인하지 못했습니다.");
    fireEvent.click(within(errBanner).getByTestId("qa-manual-evidence-retry-btn"));
    expect((await screen.findByTestId("qa-manual-evidence-loading")).getAttribute("role")).toBe(
      "status",
    );
    retryDeferred.resolve(makeLongRecordResponse());
    await screen.findByTestId("qa-evidence-panel");
    expect(retryListEvidence).toHaveBeenCalledTimes(2);
    const aliasEl = screen.getByText(longAlias);
    expect(aliasEl.className).toContain("[overflow-wrap:anywhere]");
    expect(aliasEl.parentElement?.className).toContain("min-w-0");
    expect(screen.getByText(longReason).className).toContain("[overflow-wrap:anywhere]");
  });

  it("resets manual evidence filter on project, run, auth epoch scope changes and tab re-entry", async () => {
    const makeRecord = (
      id: string,
      projectId: string,
      runId: string,
      layer: "android_qa_observation" | "static_preflight",
    ) => ({
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      evidenceId: id,
      projectId,
      runId,
      layer,
      hostCli: "manual_external" as const,
      externalManualHandoff: true,
      submittedBy: "desktop_owner:local-human",
      submittedAt: "2026-12-22T02:00:00.000Z",
      build: {
        platform: "android" as const,
        packageName: "com.example.desk",
        sourceCommitSha: "a".repeat(40),
        artifactSha256: null,
        versionCode: 12,
        versionName: "1.0.12",
        buildVariant: "release" as const,
        producer: "ci",
      },
      device: null,
      triage: null,
      transitions: [],
      staticPreflight: null,
      manualVerification: null,
      storeDecision: null,
      artifacts: [],
      unverifiedScopeNote: null,
      verdict: {
        status: "observed_valid" as const,
        reasons: [],
        blockingAndIncompleteCoexist: false,
        isStoreApproval: false as const,
        isAfRunDone: false as const,
        isM6ObserveGate: false as const,
      },
    });
    const makeResp = (records: ReturnType<typeof makeRecord>[]): QaEvidenceListResponse => ({
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      generatedAt: "2026-12-22T02:00:00.000Z",
      countsByLayer: {
        release_build: 0,
        android_qa_observation: records.filter((r) => r.layer === "android_qa_observation").length,
        static_preflight: records.filter((r) => r.layer === "static_preflight").length,
        manual_verification: 0,
        store_decision: 0,
      },
      records,
    });

    const proj2Deferred = Promise.withResolvers<QaEvidenceListResponse>();
    let holdProj2 = true;
    const listEvidence = vi.fn(async (query?: { projectId?: string; runId?: string }) => {
      if (query?.projectId === "proj-2" && holdProj2) {
        return proj2Deferred.promise;
      }
      const pid = query?.projectId ?? "proj-1";
      const rid = query?.runId ?? "run-1";
      return makeResp([
        makeRecord(`ev-a-${pid}-${rid}`, pid, rid, "android_qa_observation"),
        makeRecord(`ev-s-${pid}-${rid}`, pid, rid, "static_preflight"),
      ]);
    });
    const client = makeClientWithQa([], { listEvidence }, [makeQaNode()]);

    const scopeView = renderWithClient(<EvidenceScopeHarness />, client);
    expect(await screen.findByTestId("qa-evidence-card-ev-a-proj-1-run-1")).toBeTruthy();

    fireEvent.click(screen.getByTestId("qa-layer-filter-static_preflight"));
    expect(screen.queryByTestId("qa-evidence-card-ev-a-proj-1-run-1")).toBeNull();

    fireEvent.click(screen.getByTestId("ev-proj-2"));
    expect((await screen.findByTestId("qa-manual-evidence-loading")).getAttribute("role")).toBe(
      "status",
    );
    expect(screen.queryByTestId("qa-evidence-card-ev-s-proj-1-run-1")).toBeNull();
    proj2Deferred.resolve(
      makeResp([makeRecord("ev-p2-a", "proj-2", "run-1", "android_qa_observation")]),
    );
    expect(await screen.findByTestId("qa-evidence-card-ev-p2-a")).toBeTruthy();
    expect(screen.getByTestId("qa-layer-filter-all").getAttribute("aria-pressed")).toBe("true");
    expect(
      screen.getByTestId("qa-layer-filter-static_preflight").getAttribute("aria-pressed"),
    ).toBe("false");

    holdProj2 = false;
    fireEvent.click(screen.getByTestId("ev-proj-1"));
    expect(await screen.findByTestId("qa-evidence-card-ev-a-proj-1-run-1")).toBeTruthy();
    fireEvent.click(screen.getByTestId("qa-layer-filter-static_preflight"));
    expect(screen.queryByTestId("qa-evidence-card-ev-a-proj-1-run-1")).toBeNull();

    fireEvent.click(screen.getByTestId("ev-run-2"));
    expect(await screen.findByTestId("qa-evidence-card-ev-a-proj-1-run-2")).toBeTruthy();
    expect(screen.getByTestId("qa-layer-filter-all").getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(screen.getByTestId("qa-layer-filter-static_preflight"));
    expect(screen.queryByTestId("qa-evidence-card-ev-a-proj-1-run-2")).toBeNull();

    const callsBeforeEpoch = listEvidence.mock.calls.length;
    act(() => {
      clearScopedComposerDraftStorage();
    });
    expect(await screen.findByTestId("qa-evidence-card-ev-a-proj-1-run-2")).toBeTruthy();
    expect(screen.getByTestId("qa-layer-filter-all").getAttribute("aria-pressed")).toBe("true");
    expect(
      screen.getByTestId("qa-layer-filter-static_preflight").getAttribute("aria-pressed"),
    ).toBe("false");
    expect(listEvidence.mock.calls.length).toBe(callsBeforeEpoch + 1);
    scopeView.unmount();

    const reentryCallsBefore = listEvidence.mock.calls.length;
    const run: AfRun = {
      run: "run-1",
      project: "proj-1",
      card_state: "WORKING",
      worktree: "/tmp/wt/run-1",
    };
    renderWithClient(
      <AfRunPanel run={run} projectId="proj-1" prs={[]} onClose={() => {}} />,
      client,
    );
    fireEvent.click(screen.getByTestId("af-run-tab-qa"));
    expect(await screen.findByTestId("qa-evidence-card-ev-a-proj-1-run-1")).toBeTruthy();
    fireEvent.click(screen.getByTestId("qa-layer-filter-static_preflight"));
    expect(screen.queryByTestId("qa-evidence-card-ev-a-proj-1-run-1")).toBeNull();

    fireEvent.click(screen.getByTestId("af-run-tab-overview"));
    expect(screen.queryByTestId("qa-evidence-panel")).toBeNull();
    fireEvent.click(screen.getByTestId("af-run-tab-qa"));
    expect(await screen.findByTestId("qa-evidence-card-ev-a-proj-1-run-1")).toBeTruthy();
    expect(screen.getByTestId("qa-evidence-card-ev-s-proj-1-run-1")).toBeTruthy();
    expect(screen.getByTestId("qa-layer-filter-all").getAttribute("aria-pressed")).toBe("true");
    expect(
      screen.getByTestId("qa-layer-filter-static_preflight").getAttribute("aria-pressed"),
    ).toBe("false");
    expect(listEvidence.mock.calls.length).toBe(reentryCallsBefore + 2);
  });
});
