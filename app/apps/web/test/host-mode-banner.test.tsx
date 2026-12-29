import type { AfProjectState, HostMode, Snapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AfCardList } from "@/components/af/af-card-list";
import { StatusDot } from "@/components/common/status-dot";
import { HostDisconnectBanner, HostModeBanner } from "@/components/shell/host-mode-banner";
import { ApiRequestError, createFetcher } from "@/lib/api/http";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { probeHostHealth, startHostHeartbeat } from "@/lib/host-connection";
import { useLivePollInterval } from "@/lib/live-poll";
import { listLiveSurfaces } from "@/lib/live-surface-api";
import { isDuplicateHostReauthError } from "@/lib/offline-guard";
import { startRealtime } from "@/lib/realtime";
import {
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
} from "@/lib/snapshot-inbox";
import { purgePersistedComposerDrafts, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

const PROJECT_ID = "proj-host";

function PollProbe() {
  const ms = useLivePollInterval(15_000, true);
  return <span data-testid="poll-ms">{String(ms)}</span>;
}

async function snapshotWithMode(hostMode: HostMode): Promise<Snapshot> {
  const base = await createMockClient().getSnapshot();
  const projectState: AfProjectState = {
    id: PROJECT_ID,
    path: "/repos/proj-host",
    cards: [
      {
        key: "card:1",
        origin: "card:1",
        title: "Active card",
        run: "run-1",
        card_state: "WORKING",
      },
      {
        key: "card:2",
        origin: "card:2",
        title: "Cancelled card",
        run: "run-2",
        card_state: "CANCELLED",
      },
    ],
    runs: [
      { run: "run-1", project: PROJECT_ID, desired: "live", card_state: "WORKING" },
      { run: "run-2", project: PROJECT_ID, desired: "aborted", card_state: "CANCELLED" },
    ],
  };
  return {
    ...base,
    hostMode,
    af: {
      projects: [projectState],
      cards: projectState.cards,
      runs: projectState.runs,
    },
  };
}

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useConnectionStore.getState().resetHostConnection();
});

describe("Host Mode Banner & 15s Disconnect Banner (§7.4, §4.4)", () => {
  it("renders boot-hold banner, locks start controls while keeping abort enabled, and resumes via POST /api/host/resume", async () => {
    const snap = await snapshotWithMode("boot-hold");
    const resumeSpy = vi.fn();
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snap);
        if (url.endsWith("/api/host/status")) {
          return Response.json({
            mode: "boot-hold",
            headlessHost: true,
            canResume: true,
            instanceId: "inst-1",
          });
        }
        if (url.endsWith("/api/host/resume") && init?.method === "POST") {
          resumeSpy();
          return Response.json({ ok: true, mode: "normal", restarting: true });
        }
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    renderWithClient(
      <>
        <HostDisconnectBanner />
        <HostModeBanner />
        <AfCardList projectId={PROJECT_ID} />
      </>,
      createHttpClient("http://desk"),
    );

    const banner = await screen.findByTestId("host-mode-banner");
    expect(banner.getAttribute("data-mode")).toBe("boot-hold");
    expect(banner.textContent).toContain("다시 시작");
    fireEvent.click(within(banner).getByRole("button", { name: "멈춘 채로 두기" }));
    expect(banner.textContent).toContain("멈춰 있어요");
    expect(banner.textContent).not.toContain("새 작업, 봇, 예약은");
    expect(resumeSpy).not.toHaveBeenCalled();

    const newTaskBtn = screen.getByTestId<HTMLButtonElement>("af-action-new-task");
    expect(newTaskBtn.disabled).toBe(true);

    const cancelledCard = within(screen.getByTestId("af-card-card:2"));
    expect(cancelledCard.getByTestId<HTMLButtonElement>("af-action-restart").disabled).toBe(true);

    const workingCard = within(screen.getByTestId("af-card-card:1"));
    expect(workingCard.getByTestId<HTMLButtonElement>("af-action-abort").disabled).toBe(false);

    const resumeBtn =
      await within(banner).findByTestId<HTMLButtonElement>("host-mode-resume-button");
    expect(resumeBtn.disabled).toBe(false);
    fireEvent.click(resumeBtn);

    await waitFor(() => {
      expect(resumeSpy).toHaveBeenCalledTimes(1);
    });
  });

  it("hides Resume button in boot-hold when canResume is false (read-only session)", async () => {
    const snap = await snapshotWithMode("boot-hold");
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snap);
        if (url.endsWith("/api/host/status")) {
          return Response.json({
            mode: "boot-hold",
            headlessHost: true,
            canResume: false,
            instanceId: "inst-ro",
          });
        }
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    renderWithClient(<HostModeBanner />, createHttpClient("http://desk"));
    const banner = await screen.findByTestId("host-mode-banner");
    expect(banner.getAttribute("data-mode")).toBe("boot-hold");
    await waitFor(() => {
      expect(useConnectionStore.getState().hostInstanceId).toBe("inst-ro");
    });
    expect(screen.queryByTestId("host-mode-resume-button")).toBeNull();
    expect(banner.textContent).toContain("이 서버는 앱에서 다시 시작할 수 없어요");
  });

  it("renders quarantine banner as read-only with af-desk-host host adopt guidance and no resume button", async () => {
    const snap = await snapshotWithMode("quarantine");
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snap);
        if (url.endsWith("/api/host/status")) {
          return Response.json({
            mode: "quarantine",
            headlessHost: true,
            canResume: false,
            instanceId: "inst-q",
          });
        }
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    renderWithClient(
      <>
        <HostModeBanner />
        <AfCardList projectId={PROJECT_ID} />
      </>,
      createHttpClient("http://desk"),
    );

    const banner = await screen.findByTestId("host-mode-banner");
    expect(banner.getAttribute("data-mode")).toBe("quarantine");
    expect(banner.textContent).toContain("읽기만 할 수 있어요");
    expect(banner.textContent).toContain(
      "원래 컴퓨터를 없애고, 그 컴퓨터의 GitHub 로그인과 Tailscale 연결도 끊으세요",
    );
    expect(banner.textContent).toContain("Nara 서버를 멈추고");
    expect(
      within(banner)
        .getAllByRole("listitem")
        .map((item) => item.textContent),
    ).toEqual(["af-desk-host host adopt --original-retired <원래 컴퓨터 번호>"]);
    expect(screen.queryByTestId("host-mode-resume-button")).toBeNull();
    expect(screen.getByTestId<HTMLButtonElement>("af-action-new-task").disabled).toBe(true);
    const workingCard = within(screen.getByTestId("af-card-card:1"));
    expect(workingCard.getByTestId<HTMLButtonElement>("af-action-abort").disabled).toBe(true);
  });

  it("renders adopting banner as read-only with af-desk-host host adopt guidance and no resume button", async () => {
    const snap = await snapshotWithMode("adopting");
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snap);
        if (url.endsWith("/api/host/status")) {
          return Response.json({
            mode: "adopting",
            headlessHost: true,
            canResume: false,
            instanceId: "inst-a",
          });
        }
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    renderWithClient(
      <>
        <HostModeBanner />
        <AfCardList projectId={PROJECT_ID} />
      </>,
      createHttpClient("http://desk"),
    );

    const banner = await screen.findByTestId("host-mode-banner");
    expect(banner.getAttribute("data-mode")).toBe("adopting");
    expect(banner.textContent).toContain("Nara 서버를 멈춘 채로");
    expect(
      within(banner)
        .getAllByRole("listitem")
        .map((item) => item.textContent),
    ).toEqual(["af hold --global --pause", "af-desk-host host adopt --commit"]);
    expect(screen.queryByTestId("host-mode-resume-button")).toBeNull();
    expect(screen.getByTestId<HTMLButtonElement>("af-action-new-task").disabled).toBe(true);
  });

  it("detects disconnect within 15s via 5s heartbeat misses, says the connection is lost with the last contact time once, stops list dots, and locks mutating controls", async () => {
    const snap = await snapshotWithMode("normal");
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 10, 27, 9, 41, 22));
    let healthy = true;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snap);
        if (url.endsWith("/api/health")) {
          if (!healthy) throw new TypeError("Network unreachable");
          return Response.json({
            ok: true,
            name: "agentflow",
            version: "0.7.8",
            uptimeSec: 120,
            instanceId: "inst-1",
            hostMode: "normal",
          });
        }
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    const client = createHttpClient("http://desk");
    const view = renderWithClient(
      <>
        <HostDisconnectBanner />
        <HostModeBanner />
        <AfCardList projectId={PROJECT_ID} />
        <StatusDot tone="running" className="list-dot" />
      </>,
      client,
    );
    const dotMotion = () => view.container.querySelector(".list-dot .animate-ping");

    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });

    const stopHeartbeat = startHostHeartbeat(client, view.queryClient);
    try {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(5_000);
      });
      expect(screen.queryByTestId("host-disconnect-banner")).toBeNull();
      expect(dotMotion()).not.toBeNull();

      healthy = false;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10_000);
      });

      const disconnectBanner = screen.getByTestId("host-disconnect-banner");
      expect(disconnectBanner.textContent).toBe("연결이 끊겼어요마지막 09:41:27다시 연결");
      expect(disconnectBanner.querySelector(".animate-spin")).toBeNull();
      expect(within(disconnectBanner).getByTestId("host-disconnect-last").textContent).toBe(
        "마지막 09:41:27",
      );
      expect(
        within(disconnectBanner).getByRole<HTMLButtonElement>("button", { name: "다시 연결" })
          .disabled,
      ).toBe(false);
      expect(dotMotion()).toBeNull();
      expect(screen.getByTestId<HTMLButtonElement>("af-action-new-task").disabled).toBe(true);
      const workingCard = within(screen.getByTestId("af-card-card:1"));
      expect(workingCard.getByTestId<HTMLButtonElement>("af-action-abort").disabled).toBe(true);
      expect(workingCard.getByTestId<HTMLButtonElement>("af-action-pause").disabled).toBe(true);

      healthy = true;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(5_000);
      });
      expect(screen.queryByTestId("host-disconnect-banner")).toBeNull();
      expect(dotMotion()).not.toBeNull();
      expect(screen.getByTestId<HTMLButtonElement>("af-action-new-task").disabled).toBe(false);
    } finally {
      stopHeartbeat();
    }
  });

  it("delays the reconnecting line briefly, offers retry only after the connection is lost, and deduplicates retry probes", async () => {
    vi.useFakeTimers();
    let rejectProbe: (() => void) | null = null;
    const getHealth = vi.fn(
      () =>
        new Promise<never>((_, reject) => {
          rejectProbe = () => reject(new Error("offline"));
        }),
    );
    const client = { ...createMockClient(), getHealth };
    renderWithClient(<HostDisconnectBanner />, client);

    act(() => {
      useConnectionStore.getState().setSocket("closed");
    });
    expect(screen.queryByTestId("host-disconnect-banner")).toBeNull();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(450);
    });
    const banner = screen.getByTestId("host-disconnect-banner");
    expect(banner.textContent).toBe("컴퓨터에 다시 연결하는 중");
    expect(banner.querySelector(".animate-spin")).not.toBeNull();
    expect(screen.queryByTestId("host-disconnect-retry")).toBeNull();

    act(() => useConnectionStore.getState().markDisconnected(Date.now()));
    expect(banner.textContent).toContain("연결이 끊겼어요");
    expect(banner.querySelector(".animate-spin")).toBeNull();

    const retry = screen.getByTestId<HTMLButtonElement>("host-disconnect-retry");
    fireEvent.click(retry);
    fireEvent.click(retry);
    expect(getHealth).toHaveBeenCalledTimes(1);
    expect(retry.disabled).toBe(true);
    expect(banner.textContent).toContain("컴퓨터에 다시 연결하는 중");
    expect(banner.querySelector(".animate-spin")).not.toBeNull();

    await act(async () => {
      rejectProbe?.();
    });
    expect(banner.textContent).toContain("연결이 끊겼어요");
    act(() => useConnectionStore.getState().markHealthy(Date.now()));

    act(() => {
      useConnectionStore.getState().setSocket("connecting");
    });
    expect(screen.getByTestId("host-disconnect-banner")).toBeTruthy();

    act(() => {
      useConnectionStore.getState().setSocket("closed");
    });
    expect(screen.getByTestId("host-disconnect-banner")).toBeTruthy();

    act(() => {
      useConnectionStore.getState().setSocket("open");
    });
    expect(screen.queryByTestId("host-disconnect-banner")).toBeNull();
  });

  it("classifies plain-text 403 Forbidden host as reauth-required without purging drafts, and keeps Forbidden origin distinct", async () => {
    vi.useFakeTimers();
    const fetchMock = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        new Response("Forbidden origin", {
          status: 403,
          headers: { "content-type": "text/plain; charset=UTF-8" },
        }),
      )
      .mockResolvedValueOnce(
        new Response("Forbidden host", {
          status: 403,
          headers: { "content-type": "text/plain; charset=UTF-8" },
        }),
      );
    vi.stubGlobal("fetch", fetchMock);

    try {
      useConnectionStore.setState({
        auth: "ok",
        socket: "open",
        disconnected: false,
        hostOriginExpired: false,
        checkingDrafts: false,
        draftScope: {
          origin: "http://afold.localhost:4318",
          hostEnvironmentId: "env-1",
          accountScope: null,
          deviceId: null,
        },
      });
      useComposerStore.getState().setText("sess-1", "수신 화면 초안");

      const fetcher = createFetcher("http://afold.localhost:4318");
      await expect(
        fetcher.post("/sessions/sess-1/messages", { input: { text: "ping" } }),
      ).rejects.toMatchObject({
        status: 403,
        code: "forbidden_origin",
        message: "Forbidden origin",
      });
      expect(useConnectionStore.getState().hostOriginExpired).toBe(false);
      expect(useConnectionStore.getState().auth).toBe("ok");

      const baseClient = createMockClient();
      const view = renderWithClient(<HostDisconnectBanner />, baseClient);
      const getHealth = vi.fn(() => baseClient.getHealth());
      const stopHeartbeat = startHostHeartbeat({ ...baseClient, getHealth }, view.queryClient);
      try {
        await expect(
          fetcher.post("/sessions/sess-1/messages", { input: { text: "ping" } }),
        ).rejects.toMatchObject({
          status: 403,
          code: "forbidden_host",
          message: "Forbidden host",
        });

        expect(useConnectionStore.getState().hostOriginExpired).toBe(true);
        expect(useConnectionStore.getState().disconnected).toBe(true);
        expect(useConnectionStore.getState().auth).toBe("ok");
        expect(useComposerStore.getState().drafts["sess-1"]?.text).toBe("수신 화면 초안");

        const banners = screen.getAllByTestId("host-disconnect-banner");
        expect(banners).toHaveLength(1);
        const banner = banners[0];
        expect(banner?.getAttribute("data-state")).toBe("reauth-required");
        expect(banner?.textContent).toContain("만료");
        expect(banner?.querySelector(".animate-spin")).toBeNull();
        expect(screen.queryByTestId("host-disconnect-retry")).toBeNull();

        await act(async () => {
          await vi.advanceTimersByTimeAsync(15_000);
        });
        expect(getHealth).toHaveBeenCalledTimes(0);

        Object.defineProperty(document, "hidden", { configurable: true, value: false });
        document.dispatchEvent(new Event("visibilitychange"));
        window.dispatchEvent(new Event("online"));
        act(() => {
          useConnectionStore.getState().setSocket("closed");
        });
        await expect(probeHostHealth({ ...baseClient, getHealth }, view.queryClient)).resolves.toBe(
          false,
        );
        expect(getHealth).toHaveBeenCalledTimes(0);
      } finally {
        stopHeartbeat();
      }
    } finally {
      purgePersistedComposerDrafts();
      useConnectionStore.setState({ auth: "unknown", draftScope: null });
    }
  });

  it("ignores stale 403 forbidden_host and stale 200 health responses across connection transitions, and stops retry on live-surfaces 403", async () => {
    vi.useFakeTimers();
    let resolveStale403!: (res: Response) => void;
    const stale403Fetch = vi.fn<typeof fetch>(
      () =>
        new Promise<Response>((resolve) => {
          resolveStale403 = resolve;
        }),
    );
    vi.stubGlobal("fetch", stale403Fetch);

    try {
      useConnectionStore.setState({
        auth: "ok",
        socket: "open",
        disconnected: false,
        hostOriginExpired: false,
        hostInstanceId: "host-1",
      });
      const fetcher = createFetcher("http://afold.localhost:4318");
      const staleReq = fetcher.post("/sessions/sess-1/messages", { input: { text: "old" } });
      useConnectionStore.getState().resetHostConnection();
      useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-2" });
      resolveStale403(
        new Response("Forbidden host", {
          status: 403,
          headers: { "content-type": "text/plain; charset=UTF-8" },
        }),
      );
      await expect(staleReq).rejects.toMatchObject({ status: 403, code: "forbidden_host" });
      expect(useConnectionStore.getState().hostOriginExpired).toBe(false);

      const baseClient = createMockClient();
      const sampleHealth = await baseClient.getHealth();
      const view = renderWithClient(<HostDisconnectBanner />, baseClient);
      let resolveOldHealth!: () => void;
      const getHealth = vi.fn(
        () =>
          new Promise<typeof sampleHealth>((resolve) => {
            resolveOldHealth = () => resolve(sampleHealth);
          }),
      );
      const pendingHealth = probeHostHealth({ ...baseClient, getHealth }, view.queryClient);
      useConnectionStore.getState().markHostOriginExpired(Date.now());
      resolveOldHealth();
      await expect(pendingHealth).resolves.toBe(false);
      expect(useConnectionStore.getState().hostOriginExpired).toBe(true);
      expect(useConnectionStore.getState().disconnected).toBe(true);

      useConnectionStore.getState().resetHostConnection();
      useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-3" });
      vi.stubGlobal(
        "fetch",
        vi.fn<typeof fetch>().mockResolvedValueOnce(
          new Response("Forbidden host", {
            status: 403,
            headers: { "content-type": "text/plain; charset=UTF-8" },
          }),
        ),
      );
      await expect(listLiveSurfaces("sess-1")).rejects.toMatchObject({
        status: 403,
        code: "forbidden_host",
      });
      expect(useConnectionStore.getState().hostOriginExpired).toBe(true);
      expect(useConnectionStore.getState().auth).toBe("ok");
    } finally {
      useConnectionStore.setState({ auth: "unknown", draftScope: null, hostOriginExpired: false });
    }
  });

  it("blocks stale 403 forbidden_host onAuthLoss, accepts rotated-instance 200 health, blocks stale start() overwrite, and stops live-poll on hostOriginExpired", async () => {
    const clearControlsSpy = vi.spyOn(useTranscriptsStore.getState(), "clearSubagentControls");
    let resolveStale403!: (res: Response) => void;
    vi.stubGlobal(
      "fetch",
      vi.fn<typeof fetch>(
        () =>
          new Promise<Response>((resolve) => {
            resolveStale403 = resolve;
          }),
      ),
    );

    try {
      useConnectionStore.setState({
        auth: "ok",
        socket: "open",
        disconnected: false,
        hostOriginExpired: false,
        hostInstanceId: "host-1",
      });
      const httpClient = createHttpClient("http://afold.localhost:4318");
      const staleReq = httpClient.sendMessage("sess-1", { text: "old" }, "send", {
        clientMessageId: "stale-1",
      });
      useConnectionStore.getState().resetHostConnection();
      useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-2" });
      resolveStale403(
        new Response("Forbidden host", {
          status: 403,
          headers: { "content-type": "text/plain; charset=UTF-8" },
        }),
      );
      await expect(staleReq).rejects.toMatchObject({ status: 403, code: "forbidden_host" });
      expect(useConnectionStore.getState().hostOriginExpired).toBe(false);
      expect(clearControlsSpy).toHaveBeenCalledTimes(0);

      const baseClient = createMockClient();
      const baseHealth = await baseClient.getHealth();
      const view = renderWithClient(<HostDisconnectBanner />, baseClient);
      let resolveHealth!: (h: typeof baseHealth) => void;
      const getHealth = vi.fn(
        () =>
          new Promise<typeof baseHealth>((resolve) => {
            resolveHealth = resolve;
          }),
      );
      useConnectionStore.setState({
        auth: "ok",
        socket: "open",
        disconnected: true,
        hostOriginExpired: false,
        hostInstanceId: "host-1",
      });
      const healthProbe = probeHostHealth({ ...baseClient, getHealth }, view.queryClient);
      useConnectionStore.setState({ hostInstanceId: "host-2" });
      resolveHealth({ ...baseHealth, instanceId: "host-2", hostMode: "normal" });
      await expect(healthProbe).resolves.toBe(true);
      expect(useConnectionStore.getState().disconnected).toBe(false);
      expect(useConnectionStore.getState().hostInstanceId).toBe("host-2");

      useConnectionStore.setState({
        disconnected: true,
        hostOriginExpired: false,
        hostInstanceId: "boot-1",
        accountScope: "acct-1",
        draftScope: {
          origin: "http://127.0.0.1:4318",
          hostEnvironmentId: "env-1",
          accountScope: "acct-1",
          deviceId: null,
        },
      });
      useComposerStore.getState().setText("sess-restart", "재시작 초안");
      const sameOriginRestartProbe = probeHostHealth(
        {
          ...baseClient,
          getHealth: vi.fn(async () => ({
            ...baseHealth,
            instanceId: "boot-2",
            hostMode: "normal" as const,
          })),
        },
        view.queryClient,
      );
      await expect(sameOriginRestartProbe).resolves.toBe(true);
      expect(useConnectionStore.getState().disconnected).toBe(false);
      expect(useConnectionStore.getState().hostInstanceId).toBe("boot-2");
      expect(useComposerStore.getState().drafts["sess-restart"]?.text).toBe("재시작 초안");

      let resolveStaleHealth!: (h: typeof baseHealth) => void;
      useConnectionStore.setState({ disconnected: true, hostInstanceId: "boot-1" });
      const staleInstanceProbe = probeHostHealth(
        {
          ...baseClient,
          getHealth: vi.fn(
            () =>
              new Promise<typeof baseHealth>((resolve) => {
                resolveStaleHealth = resolve;
              }),
          ),
        },
        view.queryClient,
      );
      useConnectionStore.setState({ hostInstanceId: "boot-2" });
      resolveStaleHealth({ ...baseHealth, instanceId: "boot-1", hostMode: "normal" });
      await expect(staleInstanceProbe).resolves.toBe(false);
      expect(useConnectionStore.getState().disconnected).toBe(true);
      expect(useConnectionStore.getState().hostInstanceId).toBe("boot-2");

      let resolveOtherOriginHealth!: (h: typeof baseHealth) => void;
      useConnectionStore.setState({
        disconnected: true,
        hostInstanceId: "boot-2",
        accountScope: "acct-1",
        draftScope: {
          origin: "http://127.0.0.1:4318",
          hostEnvironmentId: "env-1",
          accountScope: "acct-1",
          deviceId: null,
        },
      });
      const switchedOriginProbe = probeHostHealth(
        {
          ...baseClient,
          getHealth: vi.fn(
            () =>
              new Promise<typeof baseHealth>((resolve) => {
                resolveOtherOriginHealth = resolve;
              }),
          ),
        },
        view.queryClient,
      );
      useConnectionStore.setState({
        draftScope: {
          origin: "http://other.localhost:4318",
          hostEnvironmentId: "env-2",
          accountScope: "acct-1",
          deviceId: null,
        },
      });
      resolveOtherOriginHealth({ ...baseHealth, instanceId: "boot-3", hostMode: "normal" });
      await expect(switchedOriginProbe).resolves.toBe(false);
      expect(useConnectionStore.getState().disconnected).toBe(true);
      expect(useConnectionStore.getState().hostInstanceId).toBe("boot-2");

      let resolveOtherAccountHealth!: (h: typeof baseHealth) => void;
      useConnectionStore.setState({
        disconnected: true,
        hostInstanceId: "boot-2",
        accountScope: "acct-1",
        draftScope: null,
      });
      const switchedAccountProbe = probeHostHealth(
        {
          ...baseClient,
          getHealth: vi.fn(
            () =>
              new Promise<typeof baseHealth>((resolve) => {
                resolveOtherAccountHealth = resolve;
              }),
          ),
        },
        view.queryClient,
      );
      useConnectionStore.setState({ accountScope: "acct-2" });
      resolveOtherAccountHealth({ ...baseHealth, instanceId: "boot-3", hostMode: "normal" });
      await expect(switchedAccountProbe).resolves.toBe(false);
      expect(useConnectionStore.getState().disconnected).toBe(true);
      expect(useConnectionStore.getState().hostInstanceId).toBe("boot-2");
      purgePersistedComposerDrafts();

      const guard = captureConnectionResponseGuard();
      expect(isConnectionResponseGuardCurrent(guard)).toBe(true);
      useConnectionStore.getState().markHostOriginExpired(Date.now());
      expect(isConnectionResponseGuardCurrent(guard)).toBe(false);

      const snap = await baseClient.getSnapshot();
      useConnectionStore.getState().resetHostConnection();
      useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-2" });
      let resolveSnapshot!: (s: typeof snap) => void;
      const stopRealtime = startRealtime(
        {
          ...baseClient,
          getSnapshot: vi.fn(
            () =>
              new Promise<typeof snap>((resolve) => {
                resolveSnapshot = resolve;
              }),
          ),
        },
        view.queryClient,
      );
      useConnectionStore.getState().markHostOriginExpired(Date.now());
      resolveSnapshot(snap);
      await Promise.resolve();
      await Promise.resolve();
      expect(useConnectionStore.getState().hostOriginExpired).toBe(true);
      stopRealtime();

      useConnectionStore.getState().markHostOriginExpired(Date.now());
      const pollView = renderWithClient(<PollProbe />, baseClient);
      expect(pollView.getByTestId("poll-ms").textContent).toBe("false");
      act(() => useConnectionStore.getState().resetHostConnection());
      expect(pollView.getByTestId("poll-ms").textContent).toBe("15000");
    } finally {
      useConnectionStore.setState({ auth: "unknown", draftScope: null, hostOriginExpired: false });
    }
  });

  it("suppresses duplicate send-failure toasts only when hostOriginExpired is active for reauth or offline errors", () => {
    const forbiddenHost = new ApiRequestError(403, "forbidden_host", "Forbidden host");
    const forbiddenOrigin = new ApiRequestError(403, "forbidden_origin", "Forbidden origin");
    const offline = new ApiRequestError(0, "offline", "You are offline.");
    const serverErr = new ApiRequestError(500, "internal", "boom");

    useConnectionStore.setState({ disconnected: true, hostOriginExpired: false });
    expect(isDuplicateHostReauthError()).toBe(false);
    expect(isDuplicateHostReauthError(forbiddenHost)).toBe(false);
    expect(isDuplicateHostReauthError(forbiddenOrigin)).toBe(false);
    expect(isDuplicateHostReauthError(offline)).toBe(false);
    expect(isDuplicateHostReauthError(serverErr)).toBe(false);

    act(() => useConnectionStore.getState().markHostOriginExpired(Date.now()));
    expect(isDuplicateHostReauthError()).toBe(true);
    expect(isDuplicateHostReauthError(forbiddenHost)).toBe(true);
    expect(isDuplicateHostReauthError(offline)).toBe(true);
    expect(isDuplicateHostReauthError(forbiddenOrigin)).toBe(false);
    expect(isDuplicateHostReauthError(serverErr)).toBe(false);
  });
});
