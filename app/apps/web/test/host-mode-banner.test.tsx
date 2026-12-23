import type { AfProjectState, HostMode, Snapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AfCardList } from "@/components/af/af-card-list";
import { HostDisconnectBanner, HostModeBanner } from "@/components/shell/host-mode-banner";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { startHostHeartbeat } from "@/lib/host-connection";
import { applyDomainEvent } from "@/lib/snapshot-reducer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const PROJECT_ID = "proj-host";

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

  it.each([
    [502, "host_resume_failed", "다시 시작하는 명령이 실패했어요"],
    [500, "host_resume_unavailable", "이 서버는 앱에서 다시 시작할 수 없어요"],
    [409, "host_resume_forbidden", "이미 다시 시작하는 중이거나 멈춰 있지 않아요"],
    [503, "something_new", "서버가 503번 오류로 답했어요"],
    [500, "toString", "서버가 500번 오류로 답했어요"],
    [0, "", "서버의 답을 받지 못했어요"],
  ])("tells a %i %s refusal without the raw server answer", async (status, code, text) => {
    const snap = await snapshotWithMode("boot-hold");
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snap);
        if (url.endsWith("/api/host/status")) {
          return Response.json({
            mode: "boot-hold",
            headlessHost: true,
            canResume: true,
            instanceId: "inst-1",
          });
        }
        if (status === 0) throw new TypeError("Network unreachable");
        return Response.json(
          { error: { code, message: "Command failed: /bin/sh -c secret" } },
          { status },
        );
      }),
    );

    renderWithClient(<HostModeBanner />, createHttpClient("http://desk"));
    const banner = await screen.findByTestId("host-mode-banner");
    fireEvent.click(await within(banner).findByTestId("host-mode-resume-button"));
    await waitFor(() => expect(banner.textContent).toContain(text));
    expect(banner.textContent).toContain("컴퓨터를 다시 켠 뒤 멈춰 있어요");
    expect(document.body.textContent).not.toContain("secret");
    expect(screen.getByTestId<HTMLButtonElement>("host-mode-resume-button").disabled).toBe(false);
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
    expect(banner.textContent).toContain("AgentFlow 서버를 멈추고");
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
    expect(banner.textContent).toContain("AgentFlow 서버를 멈춘 채로");
    expect(
      within(banner)
        .getAllByRole("listitem")
        .map((item) => item.textContent),
    ).toEqual(["af hold --global --pause", "af-desk-host host adopt --commit"]);
    expect(screen.queryByTestId("host-mode-resume-button")).toBeNull();
    expect(screen.getByTestId<HTMLButtonElement>("af-action-new-task").disabled).toBe(true);
  });

  it("detects disconnect within 15s via 5s heartbeat misses, shows 연결 끊김 — hh:mm:ss 기준, and locks mutating controls", async () => {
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
      </>,
      client,
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });

    const stopHeartbeat = startHostHeartbeat(client, view.queryClient);
    try {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(5_000);
      });
      expect(screen.queryByTestId("host-disconnect-banner")).toBeNull();

      healthy = false;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10_000);
      });

      const disconnectBanner = screen.getByTestId("host-disconnect-banner");
      expect(disconnectBanner.textContent).toMatch(/연결 끊김 — \d{2}:\d{2}:\d{2} 기준/);
      expect(screen.getByTestId<HTMLButtonElement>("af-action-new-task").disabled).toBe(true);
      const workingCard = within(screen.getByTestId("af-card-card:1"));
      expect(workingCard.getByTestId<HTMLButtonElement>("af-action-abort").disabled).toBe(true);
      expect(workingCard.getByTestId<HTMLButtonElement>("af-action-pause").disabled).toBe(true);

      healthy = true;
      await act(async () => {
        await vi.advanceTimersByTimeAsync(5_000);
      });
      expect(screen.queryByTestId("host-disconnect-banner")).toBeNull();
      expect(screen.getByTestId<HTMLButtonElement>("af-action-new-task").disabled).toBe(false);
    } finally {
      stopHeartbeat();
    }
  });

  it("updates snapshot hostMode when host.mode_changed domain event arrives", async () => {
    const snap = await snapshotWithMode("boot-hold");
    const updated = applyDomainEvent(snap, {
      seq: snap.seq + 1,
      ts: new Date().toISOString(),
      sessionId: null,
      type: "host.mode_changed",
      payload: { mode: "normal", instanceId: "inst-next" },
    });
    expect(updated.hostMode).toBe("normal");
    expect(updated.seq).toBe(snap.seq + 1);
  });
});
