import type {
  Capabilities,
  RemoteWorkLeasesResponse,
  RemoteWorkPlansResponse,
  RemoteWorkStatusResponse,
  Snapshot,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ExecutionComputerPanel } from "@/components/shell/execution-computer-panel";
import { HostLocationRow } from "@/components/shell/host-location-row";
import type { CodeDenClient } from "@/lib/api";
import { ApiRequestError, createFetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import {
  classifyRemoteWorkUnavailableError,
  httpRemoteWorkApi,
  type RemoteWorkApi,
  remoteWorkKeys,
} from "@/lib/api/remote-work-api";
import { useComposerStore } from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function makeClient(opts: {
  mode?: string;
  authenticated?: boolean;
  signedIn?: boolean;
  capabilities?: Capabilities;
  authError?: Error;
  remoteWork?: RemoteWorkApi;
}): CodeDenClient {
  const base = createMockClient();
  return {
    ...base,
    remoteWork: opts.remoteWork ?? base.remoteWork,
    getSnapshot: async (): Promise<Snapshot> => ({
      ...(await base.getSnapshot()),
      capabilities: opts.capabilities ?? {
        schema: 1,
        items: {},
      },
    }),
    diagnostics: {
      ...base.diagnostics,
      getRealtimeAuthContext: async () => {
        if (opts.authError) throw opts.authError;
        const mode = opts.mode ?? "loopback";
        return {
          mode,
          authenticated: opts.authenticated ?? true,
          ...(opts.signedIn !== undefined ? { signedIn: opts.signedIn } : {}),
          remote: mode !== "loopback",
        };
      },
    },
  };
}

const enabledCaps: Capabilities = {
  schema: 1,
  items: {
    "remote.encrypted": { state: "available" },
  },
};

const statusPayload: RemoteWorkStatusResponse = {
  enabled: true,
  hostId: "host-canonical-1",
  hostKeyEpoch: 3,
  workers: [
    {
      nodeId: "cloud-web-1",
      role: "cloud_sandbox",
      hostKeyEpoch: 3,
      deviceKeyEpoch: 1,
      permissionEpoch: 1,
      capabilities: ["linux", "rust", "web_e2e"],
      allowedExecutors: [],
      online: true,
      lastHeartbeatMs: 1_000,
      expiresAtMs: 99_999_999_999_999,
    },
    {
      nodeId: "mac-qa-online",
      role: "mac_qa_node",
      hostKeyEpoch: 3,
      deviceKeyEpoch: 2,
      permissionEpoch: 1,
      capabilities: ["macos", "xcode", "ios_simulator"],
      allowedExecutors: ["ios.simulator.qa"],
      online: true,
      lastHeartbeatMs: 1_000,
      expiresAtMs: 99_999_999_999_999,
    },
    {
      nodeId: "mac-qa-expired",
      role: "mac_qa_node",
      hostKeyEpoch: 3,
      deviceKeyEpoch: 1,
      permissionEpoch: 1,
      capabilities: ["macos", "xcode", "ios_simulator"],
      allowedExecutors: ["ios.simulator.qa"],
      online: true,
      lastHeartbeatMs: 1_000,
      expiresAtMs: 1_500,
    },
    {
      nodeId: "mac-qa-offline",
      role: "mac_qa_node",
      hostKeyEpoch: 3,
      deviceKeyEpoch: 1,
      permissionEpoch: 1,
      capabilities: ["macos", "android_emulator"],
      allowedExecutors: ["android.emulator.qa"],
      online: false,
      lastHeartbeatMs: 1_000,
      expiresAtMs: 99_999_999_999_999,
    },
  ],
  leaseCounts: { total: 3, active: 1, queued: 0, unknown: 1 },
  isAfRunDone: false,
};

const plansPayload: RemoteWorkPlansResponse = {
  isAfRunDone: false,
  plans: [
    {
      hostId: "host-canonical-1",
      planId: "plan-ios-1",
      projectId: "proj-1",
      planSha: "a".repeat(64),
      estopEpoch: 4,
      allowedExecutors: ["ios.simulator.qa"],
      allowedCommitSha: "b".repeat(40),
      ownerDeviceId: "owner-phone",
      ownerKeyEpoch: 1,
      issuedAtMs: 1_000,
      expiresAtMs: 99_999_999_999_999,
      signatureHex: "c".repeat(128),
      status: "active",
      revokedAtMs: null,
      createdAtMs: 1_000,
      updatedAtMs: 1_000,
    },
  ],
};

const leasesPayload: RemoteWorkLeasesResponse = {
  hostId: "host-canonical-1",
  isAfRunDone: false,
  leases: [
    {
      leaseId: "lease-reported-pass",
      hostId: "host-canonical-1",
      coordinatorHostId: "host-canonical-1",
      coordinatorKeyEpoch: 3,
      targetNodeId: "mac-qa-online",
      requestId: "req-pass",
      platform: "ios",
      attempt: 1,
      planId: "plan-ios-1",
      planSha: "a".repeat(64),
      projectId: "proj-1",
      sliceId: "slice-1",
      executor: "ios.simulator.qa",
      commitSha: "b".repeat(40),
      bundleSha256: "d".repeat(64),
      bundleMaxBytes: 1024,
      sessionId: "sess-1",
      issuedAtMs: 1_000,
      expiresAtMs: 99_999_999_999_999,
      state: "reported",
      stopRequested: false,
      resultResponseId: "resp-1",
      resultSha256: "e".repeat(64),
      resultPassed: true,
      resultRecordedAtMs: 2_000,
      terminalReason: null,
      ownedPaths: ["app/"],
      evidence: [],
      isAfRunDone: false,
      createdAtMs: 1_000,
      updatedAtMs: 2_000,
    },
    {
      leaseId: "lease-unknown-1",
      hostId: "host-canonical-1",
      coordinatorHostId: "host-canonical-1",
      coordinatorKeyEpoch: 3,
      targetNodeId: "mac-qa-offline",
      requestId: "req-unk",
      platform: "android",
      attempt: 1,
      planId: "plan-ios-1",
      planSha: "a".repeat(64),
      projectId: "proj-1",
      sliceId: "slice-2",
      executor: "android.emulator.qa",
      commitSha: "b".repeat(40),
      bundleSha256: "d".repeat(64),
      bundleMaxBytes: 1024,
      sessionId: "sess-1",
      issuedAtMs: 1_000,
      expiresAtMs: 99_999_999_999_999,
      state: "unknown",
      stopRequested: false,
      resultResponseId: null,
      resultSha256: null,
      resultPassed: null,
      resultRecordedAtMs: null,
      terminalReason: "heartbeat_expired",
      ownedPaths: ["mobile/"],
      evidence: [],
      isAfRunDone: false,
      createdAtMs: 1_000,
      updatedAtMs: 2_000,
    },
    {
      leaseId: "lease-running-1",
      hostId: "host-canonical-1",
      coordinatorHostId: "host-canonical-1",
      coordinatorKeyEpoch: 3,
      targetNodeId: "mac-qa-online",
      requestId: "req-run",
      platform: "ios",
      attempt: 1,
      planId: "plan-ios-1",
      planSha: "a".repeat(64),
      projectId: "proj-1",
      sliceId: "slice-3",
      executor: "ios.simulator.qa",
      commitSha: "b".repeat(40),
      bundleSha256: "d".repeat(64),
      bundleMaxBytes: 1024,
      sessionId: "sess-1",
      issuedAtMs: 1_000,
      expiresAtMs: 99_999_999_999_999,
      state: "running",
      stopRequested: false,
      resultResponseId: null,
      resultSha256: null,
      resultPassed: null,
      resultRecordedAtMs: null,
      terminalReason: null,
      ownedPaths: ["app/"],
      evidence: [],
      isAfRunDone: false,
      createdAtMs: 1_000,
      updatedAtMs: 2_000,
    },
  ],
};

beforeEach(() => {
  act(() => {
    useLocaleStore.getState().setLanguage("ko");
    useConnectionStore.setState({
      auth: "ok",
      hostInstanceId: "host-test-1",
      disconnected: false,
      viewOnly: false,
      hostResources: null,
      hostServers: [],
      hostServersLoaded: false,
    });
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("ExecutionComputerPanel", () => {
  it("hides the entry point when remote.encrypted capability is unavailable", async () => {
    renderWithClient(
      <HostLocationRow projectId="proj-1" sessionId="sess-1" />,
      makeClient({ mode: "loopback", capabilities: { schema: 1, items: {} } }),
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("host-location-row"));
    const popover = await screen.findByTestId("host-switcher-popover");
    expect(within(popover).queryByTestId("host-switcher-remote-work-open")).toBeNull();
    expect(within(popover).getByTestId("host-switcher-manage")).toBeTruthy();
  });

  it("shows entry point when remote.encrypted is available and opens the panel", async () => {
    const getStatus = vi.fn(async () => {
      throw new ApiRequestError(503, "capability_unavailable", "Disabled", {
        capability: "remote.encrypted",
        capabilityReason: "disabled",
      });
    });
    const remoteWork: RemoteWorkApi = {
      getStatus,
      listPlans: vi.fn(async () => plansPayload),
      listLeases: vi.fn(async () => leasesPayload),
      stopLease: vi.fn(),
      sweepExpiredLeases: vi.fn(),
    };

    renderWithClient(
      <HostLocationRow projectId="proj-1" sessionId="sess-1" />,
      makeClient({ mode: "loopback", capabilities: enabledCaps, remoteWork }),
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("host-location-row"));
    fireEvent.click(await screen.findByTestId("host-switcher-remote-work-open"));

    await waitFor(() => {
      expect(screen.getByTestId("execution-computer-unavailable-reason").textContent).toContain(
        "capability_unavailable",
      );
    });
    expect(getStatus).toHaveBeenCalledTimes(1);
    expect((screen.getByTestId("execution-computer-sweep-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it("shows network_error when auth context fails and request_error on 500 status failure", async () => {
    renderWithClient(
      <ExecutionComputerPanel
        open
        onClose={() => undefined}
        projectId="proj-1"
        sessionId="sess-1"
      />,
      makeClient({
        mode: "loopback",
        capabilities: enabledCaps,
        authError: new Error("auth down"),
      }),
      { withRouter: true },
    );
    await waitFor(() => {
      expect(screen.getByTestId("execution-computer-unavailable-reason").textContent).toContain(
        "불러오지 못했어요",
      );
    });

    const failingApi: RemoteWorkApi = {
      getStatus: vi.fn(async () => {
        throw new ApiRequestError(500, "http_error", "boom");
      }),
      listPlans: vi.fn(async () => plansPayload),
      listLeases: vi.fn(async () => leasesPayload),
      stopLease: vi.fn(),
      sweepExpiredLeases: vi.fn(),
    };
    renderWithClient(
      <ExecutionComputerPanel
        open
        onClose={() => undefined}
        projectId="proj-1"
        sessionId="sess-1"
      />,
      makeClient({ mode: "loopback", capabilities: enabledCaps, remoteWork: failingApi }),
      { withRouter: true },
    );
    await waitFor(() => {
      const reasons = screen.getAllByTestId("execution-computer-unavailable-reason");
      expect(reasons.some((node) => node.textContent?.includes("올바르지 않아요"))).toBe(true);
    });
  });

  it("shows explicit error and retry for plans/leases failures instead of empty state", async () => {
    const listPlans = vi.fn(async () => {
      throw new ApiRequestError(500, "http_error", "plans boom");
    });
    const listLeases = vi.fn(async () => {
      throw new ApiRequestError(500, "http_error", "leases boom");
    });
    const remoteWork: RemoteWorkApi = {
      getStatus: vi.fn(async () => statusPayload),
      listPlans,
      listLeases,
      stopLease: vi.fn(),
      sweepExpiredLeases: vi.fn(),
    };

    renderWithClient(
      <ExecutionComputerPanel
        open
        onClose={() => undefined}
        projectId="proj-1"
        sessionId="sess-1"
      />,
      makeClient({ mode: "loopback", capabilities: enabledCaps, remoteWork }),
      { withRouter: true },
    );

    const plansErr = await screen.findByTestId("execution-computer-plans-error");
    const leasesErr = await screen.findByTestId("execution-computer-leases-error");
    expect(plansErr.textContent).toContain("plans boom");
    expect(leasesErr.textContent).toContain("leases boom");
    expect(screen.queryByText("이 프로젝트에 승인된 계획이 없어요.")).toBeNull();
    expect(screen.queryByText("이 범위에 기록된 임대가 없어요.")).toBeNull();

    fireEvent.click(screen.getByTestId("execution-computer-plans-retry"));
    fireEvent.click(screen.getByTestId("execution-computer-leases-retry"));
    await waitFor(() => {
      expect(listPlans).toHaveBeenCalledTimes(2);
      expect(listLeases).toHaveBeenCalledTimes(2);
    });
  });

  it("separates lanes, enforces expiry and plan coverage, blocks run.done overclaim, and wires stop/sweep", async () => {
    const runningLease = leasesPayload.leases[2];
    if (!runningLease) throw new Error("missing running lease fixture");
    const stopLease = vi.fn(async () => ({
      isAfRunDone: false as const,
      lease: { ...runningLease, stopRequested: true },
    }));
    const sweepExpiredLeases = vi.fn(async () => ({
      hostId: "host-canonical-1",
      requeued: 1,
      cancelled: 0,
      markedUnknown: 0,
      isAfRunDone: false as const,
    }));
    const remoteWork: RemoteWorkApi = {
      getStatus: vi.fn(async () => statusPayload),
      listPlans: vi.fn(async () => plansPayload),
      listLeases: vi.fn(async () => leasesPayload),
      stopLease,
      sweepExpiredLeases,
    };

    renderWithClient(
      <ExecutionComputerPanel
        open
        onClose={() => undefined}
        projectId="proj-1"
        sessionId="sess-1"
      />,
      makeClient({ mode: "loopback", capabilities: enabledCaps, remoteWork }),
      { withRouter: true },
    );

    const cloudLane = await screen.findByTestId("execution-computer-lane-cloud-web");
    const macLane = await screen.findByTestId("execution-computer-lane-mac-device");
    await within(cloudLane).findByTestId("execution-computer-worker-cloud-web-1");
    expect(within(cloudLane).queryByTestId("execution-computer-worker-mac-qa-online")).toBeNull();
    expect(within(macLane).getByTestId("execution-computer-worker-mac-qa-online")).toBeTruthy();
    expect(within(macLane).queryByTestId("execution-computer-worker-cloud-web-1")).toBeNull();
    expect(
      within(macLane).getByTestId("execution-computer-worker-mac-qa-expired").textContent,
    ).toContain("만료됨");

    expect(await screen.findByTestId("execution-computer-plan-plan-ios-1")).toBeTruthy();
    expect(screen.getByTestId("execution-computer-recommendation").textContent).toContain(
      "mac-qa-online",
    );

    fireEvent.click(screen.getByTestId("execution-computer-select-lane-cloud-web"));
    expect(screen.getByTestId("execution-computer-recommendation").textContent).toContain(
      "고정 실행기 계약",
    );

    fireEvent.click(screen.getByTestId("execution-computer-select-lane-mac-device"));
    fireEvent.click(screen.getByTestId("execution-computer-mode-manual"));
    fireEvent.click(screen.getByTestId("execution-computer-worker-mac-qa-expired"));
    expect(screen.getByTestId("execution-computer-manual-status").textContent).toContain("만료");

    fireEvent.click(screen.getByTestId("execution-computer-worker-mac-qa-offline"));
    expect(screen.getByTestId("execution-computer-manual-status").textContent).toContain(
      "오프라인",
    );

    expect(screen.getByTestId("execution-computer-plan-plan-ios-1")).toBeTruthy();
    expect(screen.getByTestId("execution-computer-sweep-scope").textContent).toContain(
      "호스트 전체",
    );
    expect(
      screen.getByTestId("execution-computer-lease-note-lease-reported-pass").textContent,
    ).toContain("run.done 아님");
    expect(
      screen.getByTestId("execution-computer-lease-note-lease-unknown-1").textContent,
    ).toContain("자동 재실행 금지");
    expect(
      (screen.getByTestId("execution-computer-dispatch-btn") as HTMLButtonElement).disabled,
    ).toBe(true);

    fireEvent.click(screen.getByTestId("execution-computer-stop-lease-running-1"));
    await waitFor(() => {
      expect(stopLease).toHaveBeenCalledWith("lease-running-1");
    });

    fireEvent.click(screen.getByTestId("execution-computer-sweep-btn"));
    await waitFor(() => {
      expect(sweepExpiredLeases).toHaveBeenCalledTimes(1);
    });
  });

  it("renders fullscreen overlay, shows disconnection once, and keeps draft on close", async () => {
    const draftSessionId = "sess-1";
    act(() => {
      useConnectionStore.setState({ disconnected: true });
      useComposerStore.getState().setText(draftSessionId, "keep my draft");
    });

    const onClose = vi.fn();
    renderWithClient(
      <ExecutionComputerPanel
        open
        onClose={onClose}
        projectId="proj-1"
        sessionId={draftSessionId}
      />,
      makeClient({ mode: "loopback", capabilities: enabledCaps }),
      { withRouter: true },
    );

    const dialog = await screen.findByRole("dialog");
    expect(dialog.getAttribute("data-full")).toBe("true");
    expect(screen.getAllByTestId("execution-computer-offline-notice")).toHaveLength(1);
    expect((screen.getByTestId("execution-computer-sweep-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );

    fireEvent.click(within(dialog).getByRole("button", { name: "대화로 돌아가기" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(useComposerStore.getState().drafts[draftSessionId]?.text).toBe("keep my draft");
  });

  it("routes remote-work API calls through createFetcher with connection id and auth-epoch guard", async () => {
    const onAuthLoss = vi.fn();
    let seenConnectionId: string | null = null;
    let resolveDelayed401!: (res: Response) => void;
    vi.stubGlobal(
      "fetch",
      vi.fn((_input: RequestInfo | URL, init?: RequestInit) => {
        const headers = new Headers(init?.headers);
        seenConnectionId = headers.get("x-af-connection-id");
        return new Promise<Response>((resolve) => {
          resolveDelayed401 = resolve;
        });
      }),
    );

    act(() => {
      useConnectionStore.setState({ auth: "ok" });
    });
    const http = createFetcher("http://127.0.0.1:4318", {
      getConnectionId: () => "conn-test-1",
      onAuthLoss,
    });
    const api = httpRemoteWorkApi(http);
    const pending = api.getStatus();
    useComposerDraftAuthEpoch.setState((epoch) => epoch + 1);
    resolveDelayed401(
      new Response(JSON.stringify({ error: { code: "unauthorized", message: "stale" } }), {
        status: 401,
        headers: { "Content-Type": "application/json" },
      }),
    );

    await expect(pending).rejects.toMatchObject({ status: 401 });
    expect(seenConnectionId).toBe("conn-test-1");
    expect(useConnectionStore.getState().auth).toBe("ok");
    expect(onAuthLoss).not.toHaveBeenCalled();
  });

  it("blocks unauthenticated loopback, classifies 401 as unauthorized, scopes keys by hostInstanceId, and clears stale data on revocation", async () => {
    expect(classifyRemoteWorkUnavailableError(new ApiRequestError(401, "unauthorized", "no"))).toBe(
      "unauthorized",
    );
    expect(
      classifyRemoteWorkUnavailableError(
        new ApiRequestError(503, "capability_unavailable", "disabled", {
          capability: "remote.encrypted",
          capabilityReason: "disabled",
        }),
      ),
    ).toBe("disabled");
    expect(
      classifyRemoteWorkUnavailableError(
        new ApiRequestError(503, "capability_unavailable", "disabled", {
          capability: "other.feature",
          capabilityReason: "disabled",
        }),
      ),
    ).toBe("request_error");
    expect(
      classifyRemoteWorkUnavailableError(
        new ApiRequestError(503, "encrypted_remote_disabled", "disabled"),
      ),
    ).toBe("disabled");
    expect(remoteWorkKeys.status("host-a")).not.toEqual(remoteWorkKeys.status("host-b"));
    expect(remoteWorkKeys.leases("host-a", { projectId: "p1", sessionId: "s1" })).not.toEqual(
      remoteWorkKeys.leases("host-b", { projectId: "p1", sessionId: "s1" }),
    );

    const getStatus = vi.fn(async () => statusPayload);
    const listPlans = vi.fn(async () => plansPayload);
    const listLeases = vi.fn(async () => leasesPayload);
    const remoteWork: RemoteWorkApi = {
      getStatus,
      listPlans,
      listLeases,
      stopLease: vi.fn(),
      sweepExpiredLeases: vi.fn(),
    };

    renderWithClient(
      <ExecutionComputerPanel
        open
        onClose={() => undefined}
        projectId="proj-1"
        sessionId="sess-1"
      />,
      makeClient({
        mode: "loopback",
        authenticated: false,
        signedIn: false,
        capabilities: enabledCaps,
        remoteWork,
      }),
      { withRouter: true },
    );

    await waitFor(() => {
      expect(screen.getByTestId("execution-computer-unavailable-reason").textContent).toContain(
        "소유자 인증",
      );
    });
    expect(getStatus).not.toHaveBeenCalled();

    const revokeView = renderWithClient(
      <ExecutionComputerPanel
        open
        onClose={() => undefined}
        projectId="proj-1"
        sessionId="sess-1"
      />,
      makeClient({ mode: "loopback", capabilities: enabledCaps, remoteWork }),
      { withRouter: true },
    );
    expect(
      await within(revokeView.container).findByTestId("execution-computer-plan-plan-ios-1"),
    ).toBeTruthy();

    act(() => {
      useConnectionStore.setState({ auth: "unauthorized" });
    });
    await waitFor(() => {
      expect(
        within(revokeView.container).queryByTestId("execution-computer-plan-plan-ios-1"),
      ).toBeNull();
      expect(
        within(revokeView.container).queryByTestId("execution-computer-worker-mac-qa-online"),
      ).toBeNull();
      expect(
        within(revokeView.container).queryByTestId("execution-computer-lease-lease-running-1"),
      ).toBeNull();
    });
  });

  it("clears status, workers, plans, leases, and actionNotice on 403/503/404 refetch failure and host switch while keeping draft", async () => {
    let statusError: ApiRequestError | null = null;
    const runningLease = leasesPayload.leases[2];
    if (!runningLease) throw new Error("missing running lease fixture");
    const draftSessionId = "sess-1";
    act(() => {
      useComposerStore.getState().setText(draftSessionId, "draft survives revocation");
    });
    const remoteWork: RemoteWorkApi = {
      getStatus: vi.fn(async () => {
        if (statusError) throw statusError;
        return statusPayload;
      }),
      listPlans: vi.fn(async () => plansPayload),
      listLeases: vi.fn(async () => leasesPayload),
      stopLease: vi.fn(async () => ({
        isAfRunDone: false as const,
        lease: { ...runningLease, stopRequested: true },
      })),
      sweepExpiredLeases: vi.fn(),
    };

    const view = renderWithClient(
      <ExecutionComputerPanel
        open
        onClose={() => undefined}
        projectId="proj-1"
        sessionId={draftSessionId}
      />,
      makeClient({ mode: "loopback", capabilities: enabledCaps, remoteWork }),
      { withRouter: true },
    );

    expect(await screen.findByTestId("execution-computer-plan-plan-ios-1")).toBeTruthy();
    expect(screen.getByTestId("execution-computer-worker-mac-qa-online")).toBeTruthy();

    fireEvent.click(screen.getByTestId("execution-computer-stop-lease-running-1"));
    expect(await screen.findByTestId("execution-computer-action-notice")).toBeTruthy();

    statusError = new ApiRequestError(403, "forbidden", "revoked");
    await act(async () => {
      await view.queryClient.refetchQueries({
        queryKey: remoteWorkKeys.status("host-test-1"),
      });
    });

    await waitFor(() => {
      expect(screen.getByTestId("execution-computer-unavailable-reason").textContent).toContain(
        "거절",
      );
      expect(screen.queryByTestId("execution-computer-worker-mac-qa-online")).toBeNull();
      expect(screen.queryByTestId("execution-computer-plan-plan-ios-1")).toBeNull();
      expect(screen.queryByTestId("execution-computer-lease-lease-running-1")).toBeNull();
      expect(screen.queryByTestId("execution-computer-action-notice")).toBeNull();
      expect(screen.queryByText("활성")).toBeNull();
    });

    statusError = null;
    await act(async () => {
      await view.queryClient.refetchQueries({
        queryKey: remoteWorkKeys.status("host-test-1"),
      });
    });
    expect(await screen.findByTestId("execution-computer-worker-mac-qa-online")).toBeTruthy();

    statusError = new ApiRequestError(503, "encrypted_remote_disabled", "disabled");
    act(() => {
      useConnectionStore.setState({ hostInstanceId: "host-test-2" });
    });
    await waitFor(() => {
      expect(screen.getByTestId("execution-computer-unavailable-reason").textContent).toContain(
        "capability_unavailable",
      );
      expect(screen.queryByTestId("execution-computer-worker-mac-qa-online")).toBeNull();
      expect(screen.queryByTestId("execution-computer-action-notice")).toBeNull();
    });

    expect(useComposerStore.getState().drafts[draftSessionId]?.text).toBe(
      "draft survives revocation",
    );
  });

  it("blocks loopback auth response when signedIn is explicitly false", async () => {
    const getStatus = vi.fn(async () => statusPayload);
    const remoteWork: RemoteWorkApi = {
      getStatus,
      listPlans: vi.fn(async () => plansPayload),
      listLeases: vi.fn(async () => leasesPayload),
      stopLease: vi.fn(),
      sweepExpiredLeases: vi.fn(),
    };
    renderWithClient(
      <ExecutionComputerPanel
        open
        onClose={() => undefined}
        projectId="proj-1"
        sessionId="sess-1"
      />,
      makeClient({
        mode: "loopback",
        authenticated: true,
        signedIn: false,
        capabilities: enabledCaps,
        remoteWork,
      }),
      { withRouter: true },
    );

    await waitFor(() => {
      expect(screen.getByTestId("execution-computer-unavailable-reason").textContent).toContain(
        "소유자 인증",
      );
    });
    expect(getStatus).not.toHaveBeenCalled();
  });
});
