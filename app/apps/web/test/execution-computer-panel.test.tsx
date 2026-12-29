import type { Capabilities, Snapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ExecutionComputerPanel } from "@/components/shell/execution-computer-panel";
import { HostLocationRow } from "@/components/shell/host-location-row";
import type { CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function makeClient(opts: { mode?: string; capabilities?: Capabilities }): CodeDenClient {
  const base = createMockClient();
  return {
    ...base,
    getSnapshot: async (): Promise<Snapshot> => ({
      ...(await base.getSnapshot()),
      capabilities: opts.capabilities ?? {
        schema: 1,
        items: {},
      },
    }),
    diagnostics: {
      ...base.diagnostics,
      getRealtimeAuthContext: async () => ({
        mode: opts.mode ?? "loopback",
        remote: (opts.mode ?? "loopback") !== "loopback",
      }),
    },
  };
}

const enabledCaps: Capabilities = {
  schema: 1,
  items: {
    "remote.encrypted": { state: "available" },
  },
};

const statusPayload = {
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

const plansPayload = {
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

const leasesPayload = {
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
  it("stays disabled by default when remote.encrypted capability is missing", async () => {
    const fetchSpy = vi.fn(async () => jsonResponse({}, 404));
    vi.stubGlobal("fetch", fetchSpy);

    renderWithClient(
      <HostLocationRow projectId="proj-1" sessionId="sess-1" />,
      makeClient({ mode: "loopback", capabilities: { schema: 1, items: {} } }),
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("host-location-row"));
    fireEvent.click(await screen.findByTestId("host-switcher-remote-work-open"));

    const panel = await screen.findByTestId("execution-computer-panel");
    expect(within(panel).getByText("기본 비활성")).toBeTruthy();
    expect(
      within(panel).getByTestId("execution-computer-unavailable-reason").textContent,
    ).toContain("remote.encrypted");
    expect(
      (within(panel).getByTestId("execution-computer-dispatch-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (within(panel).getByTestId("execution-computer-sweep-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("shows unavailable state when server returns 503 encrypted_remote_disabled", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse({ error: { code: "encrypted_remote_disabled", message: "Disabled" } }, 503),
      ),
    );

    renderWithClient(
      <ExecutionComputerPanel
        open
        onClose={() => undefined}
        projectId="proj-1"
        sessionId="sess-1"
      />,
      makeClient({ mode: "loopback", capabilities: enabledCaps }),
      { withRouter: true },
    );

    await waitFor(() => {
      expect(screen.getByTestId("execution-computer-unavailable-reason").textContent).toContain(
        "encrypted_remote_disabled",
      );
    });
    expect((screen.getByTestId("execution-computer-sweep-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it("separates cloud web and Mac device lanes, blocks run.done overclaim, and wires stop/sweep", async () => {
    const calledUrls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        calledUrls.push(`${init?.method ?? "GET"} ${url}`);
        if (url.endsWith("/api/remote-work/status")) return jsonResponse(statusPayload);
        if (url.endsWith("/api/remote-work/plans")) return jsonResponse(plansPayload);
        if (url.includes("/api/remote-work/leases/lease-running-1/stop")) {
          return jsonResponse({
            isAfRunDone: false,
            lease: { ...leasesPayload.leases[2], stopRequested: true },
          });
        }
        if (url.endsWith("/api/remote-work/leases/sweep")) {
          return jsonResponse({
            hostId: "host-canonical-1",
            requeued: 1,
            cancelled: 0,
            markedUnknown: 0,
            isAfRunDone: false,
          });
        }
        if (url.includes("/api/remote-work/leases")) return jsonResponse(leasesPayload);
        return jsonResponse({}, 404);
      }),
    );

    renderWithClient(
      <ExecutionComputerPanel
        open
        onClose={() => undefined}
        projectId="proj-1"
        sessionId="sess-1"
      />,
      makeClient({ mode: "loopback", capabilities: enabledCaps }),
      { withRouter: true },
    );

    const cloudLane = await screen.findByTestId("execution-computer-lane-cloud-web");
    const macLane = await screen.findByTestId("execution-computer-lane-mac-device");
    await within(cloudLane).findByTestId("execution-computer-worker-cloud-web-1");
    expect(within(cloudLane).queryByTestId("execution-computer-worker-mac-qa-online")).toBeNull();
    expect(within(macLane).getByTestId("execution-computer-worker-mac-qa-online")).toBeTruthy();
    expect(within(macLane).queryByTestId("execution-computer-worker-cloud-web-1")).toBeNull();

    expect(screen.getByTestId("execution-computer-recommendation").textContent).toContain(
      "mac-qa-online",
    );

    fireEvent.click(screen.getByTestId("execution-computer-select-lane-cloud-web"));
    expect(screen.getByTestId("execution-computer-recommendation").textContent).toContain(
      "고정 실행기 계약",
    );

    fireEvent.click(screen.getByTestId("execution-computer-select-lane-mac-device"));
    fireEvent.click(screen.getByTestId("execution-computer-mode-manual"));
    fireEvent.click(screen.getByTestId("execution-computer-worker-mac-qa-offline"));
    expect(screen.getByTestId("execution-computer-manual-status").textContent).toContain(
      "오프라인",
    );

    expect(screen.getByTestId("execution-computer-plan-plan-ios-1")).toBeTruthy();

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
      expect(
        calledUrls.some((u) => u.includes("POST") && u.includes("/lease-running-1/stop")),
      ).toBe(true);
    });

    fireEvent.click(screen.getByTestId("execution-computer-sweep-btn"));
    await waitFor(() => {
      expect(calledUrls.some((u) => u.includes("POST") && u.includes("/leases/sweep"))).toBe(true);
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
});
