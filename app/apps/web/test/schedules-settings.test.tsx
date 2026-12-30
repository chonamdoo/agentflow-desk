import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RoutineEditor } from "@/components/bots/routine-editor";
import { SchedulesSettings } from "@/components/settings/schedules-settings";
import { ScheduleCalendarRoutineSchema } from "@/lib/schedule-calendar";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

interface ServerRoutine {
  routineId: string;
  botId: string;
  botName: string;
  title: string;
  promptMd: string;
  scheduleMode: string;
  timeOfDay: string;
  daysOfWeek: string[] | null;
  cron: string | null;
  scheduleSummary: string;
  timezone: string;
  paused: boolean;
  state: string;
  nextRunAtMs: number | null;
}

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });

function setupServer(initialRoutines: ServerRoutine[]) {
  const routines: ServerRoutine[] = initialRoutines.map((r) => ({ ...r }));
  const requests: Array<{ method: string; path: string; body?: Record<string, unknown> }> = [];
  const state = {
    failCalendar: false,
    failCreate: false,
    failToggle: false,
    failStatus: false,
    routinesGate: null as null | Promise<Response>,
  };
  const bots = [
    {
      botId: "bot-alpha",
      slug: "bot-alpha",
      displayName: "알파 봇",
      kind: "specialist",
      role: "요약",
      soulSha256: "a".repeat(64),
      autonomyLevel: 0,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
    },
    {
      botId: "bot-beta",
      slug: "bot-beta",
      displayName: "베타 봇",
      kind: "specialist",
      role: "점검",
      soulSha256: "b".repeat(64),
      autonomyLevel: 0,
      execTier: 1,
      policyEpoch: 1,
      state: "active",
    },
  ];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = new URL(String(input), "http://127.0.0.1:4317");
    const method = (init?.method ?? "GET").toUpperCase();
    const body = init?.body
      ? (JSON.parse(String(init.body)) as Record<string, unknown>)
      : undefined;
    requests.push({ method, path: url.pathname, body });

    if (url.pathname === "/api/bots" && method === "GET") {
      return json({ bots });
    }
    if (url.pathname === "/api/bots/status" && method === "GET") {
      if (state.failStatus) {
        return json({ error: { code: "forbidden", message: "denied" } }, 403);
      }
      return json({ estop: false });
    }
    if (url.pathname === "/api/schedules/calendar" && method === "GET") {
      if (state.failCalendar) {
        return json({ error: { message: "calendar unavailable" } }, 503);
      }
      return json({
        timezone: "Asia/Seoul",
        startMs: Date.now() - 86_400_000,
        endMs: Date.now() + 7 * 86_400_000,
        routines,
        occurrences: [],
        upcoming: [],
      });
    }
    if (url.pathname === "/api/schedules/parse" && method === "POST") {
      return json({
        title: "아침 PR 요약",
        promptMd: "밤사이 PR 정리",
        scheduleMode: "weekdays",
        timeOfDay: "09:30",
        daysOfWeek: [1, 2, 3, 4, 5],
        dayOfMonth: null,
        cron: "30 9 * * 1-5",
        timezone: "Asia/Seoul",
        deepDrill: false,
        scheduleSummary: "평일 09:30",
        relativeMinutes: null,
      });
    }
    const listMatch = /^\/api\/bots\/([^/]+)\/routines$/.exec(url.pathname);
    if (listMatch && method === "GET") {
      if (state.routinesGate) {
        return state.routinesGate;
      }
      const botId = decodeURIComponent(listMatch[1] ?? "");
      return json({
        botId,
        routines: routines.filter((r) => r.botId === botId),
      });
    }
    if (listMatch && method === "POST") {
      if (state.failCreate) {
        return json({ error: { message: "save failed" } }, 500);
      }
      const botId = decodeURIComponent(listMatch[1] ?? "");
      const bot = bots.find((b) => b.botId === botId);
      const created: ServerRoutine = {
        routineId: "rt-created",
        botId,
        botName: bot?.displayName ?? botId,
        title: String(body?.title ?? ""),
        promptMd: String(body?.promptMd ?? ""),
        scheduleMode: String(body?.scheduleMode ?? "daily"),
        timeOfDay: String(body?.timeOfDay ?? "09:00"),
        daysOfWeek: Array.isArray(body?.daysOfWeek) ? (body.daysOfWeek as string[]) : null,
        cron: null,
        scheduleSummary: `${String(body?.scheduleMode ?? "daily")} ${String(body?.timeOfDay ?? "09:00")}`,
        timezone: String(body?.timezone ?? "Asia/Seoul"),
        paused: body?.paused !== false,
        state: body?.paused !== false ? "paused" : "enabled",
        nextRunAtMs: null,
      };
      routines.push(created);
      return json({ routine: created, routineId: created.routineId, botId }, 201);
    }
    const patchMatch = /^\/api\/bots\/([^/]+)\/routines\/([^/]+)$/.exec(url.pathname);
    if (patchMatch && method === "PATCH") {
      if (state.failToggle) {
        return json({ error: { message: "toggle failed" } }, 500);
      }
      const botId = decodeURIComponent(patchMatch[1] ?? "");
      const routineId = decodeURIComponent(patchMatch[2] ?? "");
      const target = routines.find((r) => r.botId === botId && r.routineId === routineId);
      if (!target) return json({ error: { message: "not found" } }, 404);
      if (typeof body?.paused === "boolean") {
        target.paused = body.paused;
        target.state = body.paused ? "paused" : "enabled";
        target.nextRunAtMs = body.paused ? null : Date.now() + 3_600_000;
      }
      return json({
        routine: target,
        routineId: target.routineId,
        botId,
        paused: target.paused,
        state: target.state,
      });
    }
    return json({});
  });
  return { routines, requests, state };
}

beforeEach(() => {
  act(() => {
    useLocaleStore.getState().setLanguage("ko");
    useConnectionStore.setState({ viewOnly: false, hostMode: "normal" });
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  act(() => {
    useLocaleStore.getState().setLanguage("en");
    useConnectionStore.setState({ viewOnly: false, hostMode: "normal", disconnected: false });
  });
});

describe("SchedulesSettings (#4288)", () => {
  it("runs list -> new (say draft, validation, failure draft preservation, paused create) -> refetch -> detail-only enable/pause/resume while preserving other items", async () => {
    const server = setupServer([
      {
        routineId: "rt-existing",
        botId: "bot-alpha",
        botName: "알파 봇",
        title: "기존 일정",
        promptMd: "기존 지침",
        scheduleMode: "daily",
        timeOfDay: "08:00",
        daysOfWeek: null,
        cron: "0 8 * * *",
        scheduleSummary: "매일 08:00",
        timezone: "Asia/Seoul",
        paused: false,
        state: "enabled",
        nextRunAtMs: Date.now() + 3_600_000,
      },
    ]);

    renderWithClient(<SchedulesSettings />, undefined, { withRouter: true });

    const existingRow = await screen.findByTestId("settings-schedule-row-rt-existing");
    expect(existingRow.textContent).toContain("기존 일정");
    expect(existingRow.textContent).toContain("활성");
    expect(within(existingRow).queryByRole("button")).toBeNull();
    expect(screen.queryByTestId("settings-schedule-detail-toggle")).toBeNull();

    fireEvent.click(screen.getByTestId("settings-schedules-create-btn"));
    fireEvent.change(screen.getByTestId("settings-schedule-bot-select"), {
      target: { value: "bot-beta" },
    });

    fireEvent.change(screen.getByTestId("routine-say-input"), {
      target: { value: "평일 오전 9시 30분 PR 요약" },
    });
    fireEvent.click(screen.getByTestId("routine-say-fill"));
    await screen.findByTestId("routine-say-filled");
    expect(
      server.requests.filter((r) => r.method === "POST" && r.path.endsWith("/routines")),
    ).toHaveLength(0);
    expect((screen.getByTestId("routine-title-input") as HTMLInputElement).value).toBe(
      "아침 PR 요약",
    );
    expect((screen.getByTestId("routine-prompt-input") as HTMLTextAreaElement).value).toBe(
      "밤사이 PR 정리",
    );
    expect(screen.getByTestId("routine-next-runs-preview").textContent).toContain("다음 3회");

    fireEvent.change(screen.getByTestId("routine-time-input"), { target: { value: "25:99" } });
    expect(screen.getByTestId("routine-next-runs-preview").textContent).toContain(
      "표현식을 확인해 주세요",
    );
    fireEvent.click(screen.getByTestId("routine-save-btn"));
    expect((await screen.findByRole("alert")).textContent).toContain("HH:MM");
    expect((screen.getByTestId("routine-title-input") as HTMLInputElement).value).toBe(
      "아침 PR 요약",
    );

    fireEvent.change(screen.getByTestId("routine-time-input"), { target: { value: "09:30" } });
    fireEvent.change(screen.getByTestId("routine-timezone-select"), { target: { value: "UTC" } });

    server.state.failCreate = true;
    fireEvent.click(screen.getByTestId("routine-save-btn"));
    expect((await screen.findByRole("alert")).textContent).toContain("save failed");
    expect((screen.getByTestId("settings-schedule-bot-select") as HTMLSelectElement).value).toBe(
      "bot-beta",
    );
    expect((screen.getByTestId("routine-title-input") as HTMLInputElement).value).toBe(
      "아침 PR 요약",
    );

    server.state.failCreate = false;
    fireEvent.click(screen.getByTestId("routine-save-btn"));

    const createdRow = await screen.findByTestId("settings-schedule-row-rt-created");
    expect(createdRow.textContent).toContain("아침 PR 요약");
    expect(createdRow.textContent).toContain("베타 봇");
    expect(createdRow.textContent).toContain("일시정지");
    const createCall = server.requests.find(
      (r) => r.method === "POST" && r.path === "/api/bots/bot-beta/routines",
    );
    expect(createCall?.body).toMatchObject({
      title: "아침 PR 요약",
      promptMd: "밤사이 PR 정리",
      timezone: "UTC",
      paused: true,
    });

    fireEvent.click(createdRow);
    const detail = await screen.findByTestId("settings-schedule-detail");
    expect(detail.textContent).toContain("베타 봇");
    expect(detail.textContent).toContain("밤사이 PR 정리");
    expect(screen.getByTestId("settings-schedule-detail-toggle").textContent).toBe("일정 켜기");

    server.state.failToggle = true;
    fireEvent.click(screen.getByTestId("settings-schedule-detail-toggle"));
    expect((await screen.findByTestId("settings-schedule-detail-error")).textContent).toContain(
      "toggle failed",
    );
    expect(screen.getByTestId("settings-schedule-detail-toggle").textContent).toBe("일정 켜기");

    server.state.failToggle = false;
    fireEvent.click(screen.getByTestId("settings-schedule-detail-toggle"));
    await waitFor(() =>
      expect(screen.getByTestId("settings-schedule-detail-toggle").textContent).toBe("일시정지"),
    );

    fireEvent.click(screen.getByTestId("settings-schedule-detail-toggle"));
    await waitFor(() =>
      expect(screen.getByTestId("settings-schedule-detail-toggle").textContent).toBe("일정 켜기"),
    );

    fireEvent.click(screen.getByTestId("settings-schedule-detail-toggle"));
    await waitFor(() =>
      expect(screen.getByTestId("settings-schedule-detail-toggle").textContent).toBe("일시정지"),
    );

    expect(server.routines.find((r) => r.routineId === "rt-existing")?.paused).toBe(false);
    expect(server.routines.find((r) => r.routineId === "rt-created")?.paused).toBe(false);
  });

  it("retries failed calendar load and locks mutations when view-only is active", async () => {
    const server = setupServer([]);
    server.state.failCalendar = true;
    renderWithClient(<SchedulesSettings />, undefined, { withRouter: true });

    await screen.findByTestId("settings-schedules-error");
    server.state.failCalendar = false;
    fireEvent.click(screen.getByTestId("settings-schedules-retry"));
    await screen.findByTestId("settings-schedules-empty");

    act(() => useConnectionStore.setState({ viewOnly: true }));
    expect(screen.getByTestId("settings-schedules-view-only")).toBeTruthy();
    expect(
      (screen.getByTestId("settings-schedules-create-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("blocks edit until full routine details load, preserves UTC+offset timezone and >59 interval, locks offline writes, and surfaces status errors", async () => {
    const server = setupServer([
      {
        routineId: "rt-rich",
        botId: "bot-alpha",
        botName: "알파 봇",
        title: "심화 간격 점검",
        promptMd: "기존 지침 유지",
        scheduleMode: "interval",
        timeOfDay: "09:00",
        daysOfWeek: null,
        cron: null,
        scheduleSummary: "90분마다",
        timezone: "UTC+05:30",
        paused: true,
        state: "paused",
        nextRunAtMs: null,
      },
    ]);
    let resolveRoutines = (_res: Response) => {};
    server.state.failStatus = true;
    server.state.routinesGate = new Promise<Response>((resolve) => {
      resolveRoutines = resolve;
    });

    const onClearSelection = vi.fn();
    renderWithClient(
      <SchedulesSettings
        initialBotId="bot-alpha"
        initialRoutineId="rt-rich"
        onClearSelection={onClearSelection}
      />,
      undefined,
      { withRouter: true },
    );

    await screen.findByTestId("settings-schedules-status-error");
    expect(
      ((await screen.findByTestId("settings-schedule-detail-toggle")) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (screen.getByTestId("settings-schedule-detail-edit") as HTMLButtonElement).disabled,
    ).toBe(true);

    server.state.failStatus = false;
    fireEvent.click(screen.getByTestId("settings-schedules-status-retry"));
    await waitFor(() => expect(screen.queryByTestId("settings-schedules-status-error")).toBeNull());
    expect(
      (screen.getByTestId("settings-schedule-detail-toggle") as HTMLButtonElement).disabled,
    ).toBe(false);
    expect(
      (screen.getByTestId("settings-schedule-detail-edit") as HTMLButtonElement).disabled,
    ).toBe(true);

    server.state.routinesGate = null;
    await act(async () => {
      resolveRoutines(
        json({
          botId: "bot-alpha",
          routines: [
            {
              routineId: "rt-rich",
              botId: "bot-alpha",
              title: "심화 간격 점검",
              promptMd: "기존 지침 유지",
              scheduleMode: "interval",
              intervalMinutes: 90,
              timezone: "UTC+05:30",
              missedPolicy: "catch_up",
              overlapPolicy: "queue",
              quietHours: { start: "22:00", end: "07:00", timezone: "Asia/Seoul" },
              workflowId: "wf-1",
              paused: true,
              state: "paused",
            },
          ],
        }),
      );
    });

    await waitFor(() =>
      expect(
        (screen.getByTestId("settings-schedule-detail-edit") as HTMLButtonElement).disabled,
      ).toBe(false),
    );
    fireEvent.click(screen.getByTestId("settings-schedule-detail-edit"));
    expect((screen.getByTestId("routine-interval-value") as HTMLInputElement).value).toBe("90");
    expect(screen.getByTestId("routine-next-runs-preview").textContent).toContain("90분마다");

    fireEvent.change(screen.getByTestId("routine-title-input"), {
      target: { value: "수정된 점검" },
    });
    fireEvent.click(screen.getByTestId("routine-save-btn"));
    await waitFor(() => {
      const patch = server.requests.find(
        (r) => r.method === "PATCH" && r.path === "/api/bots/bot-alpha/routines/rt-rich",
      );
      expect(patch?.body).toEqual({ title: "수정된 점검" });
    });

    act(() => useConnectionStore.setState({ disconnected: true }));
    expect(screen.getByTestId("settings-schedules-offline")).toBeTruthy();
    expect(
      (screen.getByTestId("settings-schedule-detail-toggle") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByTestId("settings-schedule-detail-edit") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByTestId("settings-schedule-detail-delete") as HTMLButtonElement).disabled,
    ).toBe(true);

    act(() => useConnectionStore.setState({ disconnected: false }));
    fireEvent.click(screen.getByTestId("settings-schedule-back-btn"));
    expect(onClearSelection).toHaveBeenCalledTimes(1);
  });

  it("explains when no bots exist to register a schedule", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      if (url.pathname === "/api/bots") return json({ bots: [] });
      if (url.pathname === "/api/bots/status") return json({ estop: false });
      if (url.pathname === "/api/schedules/calendar") {
        return json({
          timezone: "Asia/Seoul",
          startMs: Date.now() - 86_400_000,
          endMs: Date.now() + 7 * 86_400_000,
          routines: [],
          occurrences: [],
          upcoming: [],
        });
      }
      return json({});
    });
    renderWithClient(<SchedulesSettings />, undefined, { withRouter: true });
    expect(await screen.findByTestId("settings-schedules-no-bots")).toBeTruthy();
    expect(
      (screen.getByTestId("settings-schedules-create-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("parses numeric daysOfWeek from mobile clients and preserves UTC+05:30, interval unit switches, empty prompt clears, and weekly schedules without daysOfWeek", async () => {
    const parsed = ScheduleCalendarRoutineSchema.parse({
      routineId: "rt-mobile",
      botId: "bot-alpha",
      botName: "알파 봇",
      title: "모바일 주간",
      scheduleMode: "weekly",
      daysOfWeek: [1, 3, 5, 7],
      scheduleSummary: "매주 월·수·금·일 09:00",
      timezone: "UTC+05:30",
      paused: true,
      state: "paused",
      nextRunAtMs: null,
    });
    expect(parsed.daysOfWeek).toEqual(["mon", "wed", "fri", "sun"]);

    const server = setupServer([
      {
        routineId: "rt-weekly-empty",
        botId: "bot-alpha",
        botName: "알파 봇",
        title: "요일 미지정 주간",
        promptMd: "지울 지침",
        scheduleMode: "weekly",
        timeOfDay: "08:15",
        daysOfWeek: null,
        cron: "15 8 * * 1-5",
        scheduleSummary: "매주 평일 08:15",
        timezone: "UTC+05:30",
        paused: true,
        state: "paused",
        nextRunAtMs: null,
      },
    ]);

    renderWithClient(
      <SchedulesSettings initialBotId="bot-alpha" initialRoutineId="rt-weekly-empty" />,
      undefined,
      { withRouter: true },
    );

    await waitFor(() =>
      expect(
        (screen.getByTestId("settings-schedule-detail-edit") as HTMLButtonElement).disabled,
      ).toBe(false),
    );
    fireEvent.click(screen.getByTestId("settings-schedule-detail-edit"));
    expect((screen.getByTestId("routine-timezone-select") as HTMLSelectElement).value).toBe(
      "UTC+05:30",
    );
    fireEvent.change(screen.getByTestId("routine-title-input"), {
      target: { value: "제목만 수정" },
    });
    fireEvent.change(screen.getByTestId("routine-prompt-input"), {
      target: { value: "" },
    });
    fireEvent.click(screen.getByTestId("routine-save-btn"));
    await waitFor(() => {
      const patch = server.requests.find(
        (r) => r.method === "PATCH" && r.path === "/api/bots/bot-alpha/routines/rt-weekly-empty",
      );
      expect(patch?.body).toMatchObject({
        title: "제목만 수정",
        promptMd: "",
      });
      expect(patch?.body).not.toHaveProperty("daysOfWeek");
      expect(patch?.body).not.toHaveProperty("timezone");
      expect(patch?.body).not.toHaveProperty("timeOfDay");
    });

    await waitFor(() =>
      expect(
        (screen.getByTestId("settings-schedule-detail-edit") as HTMLButtonElement).disabled,
      ).toBe(false),
    );
    fireEvent.click(screen.getByTestId("settings-schedule-detail-edit"));
    fireEvent.change(screen.getByTestId("routine-time-input"), { target: { value: "10:00" } });
    fireEvent.click(screen.getByTestId("routine-save-btn"));
    await waitFor(() => {
      const patches = server.requests.filter(
        (r) => r.method === "PATCH" && r.path === "/api/bots/bot-alpha/routines/rt-weekly-empty",
      );
      expect(patches.at(-1)?.body).toMatchObject({
        timeOfDay: "10:00",
        timezone: "UTC+05:30",
      });
    });

    await waitFor(() =>
      expect(
        (screen.getByTestId("settings-schedule-detail-edit") as HTMLButtonElement).disabled,
      ).toBe(false),
    );
    fireEvent.click(screen.getByTestId("settings-schedule-detail-edit"));
    fireEvent.change(screen.getByTestId("routine-mode-select"), { target: { value: "interval" } });
    fireEvent.change(screen.getByTestId("routine-interval-unit"), { target: { value: "hours" } });
    fireEvent.change(screen.getByTestId("routine-interval-value"), { target: { value: "2" } });
    fireEvent.click(screen.getByTestId("routine-save-btn"));
    await waitFor(() => {
      const patches = server.requests.filter(
        (r) => r.method === "PATCH" && r.path === "/api/bots/bot-alpha/routines/rt-weekly-empty",
      );
      expect(patches.at(-1)?.body).toMatchObject({
        scheduleMode: "interval",
        intervalHours: 2,
        intervalMinutes: 0,
      });
    });
  });

  it("aligns interval preview to timezone offset (Asia/Seoul 2h -> even hours) and locks RoutineEditor offline", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-28T15:30:00Z"));
      renderWithClient(
        <RoutineEditor
          botId="bot-alpha"
          routines={[{ routineId: "rt-1", name: "점검", triggerKind: "cron", paused: true }]}
          onToggleRoutine={vi.fn()}
        />,
      );
      fireEvent.click(screen.getByTestId("routine-create-btn"));
      fireEvent.change(screen.getByTestId("routine-timezone-select"), {
        target: { value: "Asia/Seoul" },
      });
      fireEvent.change(screen.getByTestId("routine-mode-select"), {
        target: { value: "interval" },
      });
      fireEvent.change(screen.getByTestId("routine-interval-unit"), { target: { value: "hours" } });
      fireEvent.change(screen.getByTestId("routine-interval-value"), { target: { value: "2" } });
      expect(screen.getByTestId("routine-next-runs-preview").textContent).toContain("02:00");
      expect(screen.getByTestId("routine-next-runs-preview").textContent).toContain("04:00");
      expect(screen.getByTestId("routine-next-runs-preview").textContent).toContain("06:00");

      act(() => useConnectionStore.setState({ disconnected: true }));
      expect(screen.getByTestId("routine-offline-banner")).toBeTruthy();
      expect((screen.getByTestId("routine-create-btn") as HTMLButtonElement).disabled).toBe(true);
      expect((screen.getByTestId("routine-toggle-rt-1") as HTMLButtonElement).disabled).toBe(true);
      expect((screen.getByTestId("routine-test-run-rt-1") as HTMLButtonElement).disabled).toBe(
        true,
      );
    } finally {
      vi.useRealTimers();
    }
  });

  it("clears selected bot instead of silently falling back when the bot disappears on refetch", async () => {
    const bots = [
      {
        botId: "bot-a",
        slug: "bot-a",
        displayName: "봇 A",
        kind: "specialist",
        role: "a",
        soulSha256: "a".repeat(64),
        autonomyLevel: 0,
        execTier: 1,
        policyEpoch: 1,
        state: "active",
      },
      {
        botId: "bot-b",
        slug: "bot-b",
        displayName: "봇 B",
        kind: "specialist",
        role: "b",
        soulSha256: "b".repeat(64),
        autonomyLevel: 0,
        execTier: 1,
        policyEpoch: 1,
        state: "active",
      },
    ];
    let currentBots = [...bots];
    let failBots = false;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      if (url.pathname === "/api/bots") {
        if (failBots) return json({ error: { message: "bots offline" } }, 500);
        return json({ bots: currentBots });
      }
      if (url.pathname === "/api/bots/status") return json({ estop: false });
      if (url.pathname === "/api/schedules/calendar") {
        return json({
          timezone: "Asia/Seoul",
          startMs: Date.now() - 86_400_000,
          endMs: Date.now() + 7 * 86_400_000,
          routines: [],
          occurrences: [],
          upcoming: [],
        });
      }
      return json({});
    });

    const { queryClient } = renderWithClient(<SchedulesSettings />, undefined, {
      withRouter: true,
    });
    await screen.findByTestId("settings-schedules-empty");
    fireEvent.click(screen.getByTestId("settings-schedules-create-btn"));
    fireEvent.change(screen.getByTestId("settings-schedule-bot-select"), {
      target: { value: "bot-b" },
    });

    currentBots = bots.slice(0, 1);
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: ["settings", "schedules", "bots"] });
    });

    expect(await screen.findByTestId("settings-schedule-bot-missing")).toBeTruthy();
    expect((screen.getByTestId("settings-schedule-bot-select") as HTMLSelectElement).value).toBe(
      "",
    );
    failBots = true;
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: ["settings", "schedules", "bots"] });
    });
    expect(screen.getByTestId("settings-schedule-bot-missing")).toBeTruthy();
    expect((screen.getByTestId("settings-schedule-bot-select") as HTMLSelectElement).value).toBe(
      "",
    );
    fireEvent.change(screen.getByTestId("routine-title-input"), { target: { value: "테스트" } });
    fireEvent.click(screen.getByTestId("routine-save-btn"));
    expect((await screen.findByRole("alert")).textContent).toContain("담당 봇을 선택");
  });

  it("keeps unset missedPolicy as skip, maps mobile weekdays to weekly with time input, and sends only edited fields during concurrent updates", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      if (init?.method === "PATCH" && url.pathname.endsWith("/routines/rt-conc")) {
        return json({ routineId: "rt-conc", paused: true, state: "paused" });
      }
      return json({});
    });
    const { rerender } = render(
      <RoutineEditor
        botId="bot-alpha"
        routines={[
          {
            routineId: "rt-conc",
            name: "모바일 평일",
            triggerKind: "cron",
            paused: true,
            promptMd: "초기 지침",
            scheduleMode: "weekdays" as never,
            timeOfDay: "09:00",
            overlapPolicy: "queue",
            workflowId: "wf-init",
            quietHours: { start: "22:00", end: "07:00", timezone: "Asia/Seoul" },
          },
        ]}
      />,
    );
    fireEvent.click(screen.getByTestId("routine-edit-btn-rt-conc"));
    expect((screen.getByTestId("routine-mode-select") as HTMLSelectElement).value).toBe("weekly");
    expect((screen.getByTestId("routine-time-input") as HTMLInputElement).value).toBe("09:00");
    expect((screen.getByTestId("routine-missed-policy-select") as HTMLSelectElement).value).toBe(
      "skip",
    );

    rerender(
      <RoutineEditor
        botId="bot-alpha"
        routines={[
          {
            routineId: "rt-conc",
            name: "모바일 평일",
            triggerKind: "cron",
            paused: true,
            promptMd: "타 기기 수정 지침",
            scheduleMode: "weekdays" as never,
            timeOfDay: "10:00",
            overlapPolicy: "run_anyway",
            workflowId: "wf-other",
            quietHours: { start: "23:00", end: "06:00", timezone: "Asia/Seoul" },
          },
        ]}
      />,
    );

    fireEvent.change(screen.getByTestId("routine-title-input"), {
      target: { value: "제목만 변경" },
    });
    fireEvent.click(screen.getByTestId("routine-save-btn"));
    await waitFor(() => {
      const patchCall = fetchSpy.mock.calls.find(
        ([input, init]) => init?.method === "PATCH" && String(input).includes("/routines/rt-conc"),
      );
      expect(patchCall).toBeTruthy();
      expect(JSON.parse(String(patchCall?.[1]?.body))).toEqual({ title: "제목만 변경" });
    });
  });

  it("validates empty weekdays on weekly schedule in RoutineEditor", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    renderWithClient(<RoutineEditor botId="bot-alpha" routines={[]} />);
    fireEvent.click(screen.getByTestId("routine-create-btn"));
    fireEvent.change(screen.getByTestId("routine-title-input"), { target: { value: "주간 점검" } });
    fireEvent.change(screen.getByTestId("routine-mode-select"), { target: { value: "weekly" } });
    for (const day of ["mon", "tue", "wed", "thu", "fri"]) {
      fireEvent.click(screen.getByTestId(`routine-weekday-${day}`));
    }
    fireEvent.click(screen.getByTestId("routine-save-btn"));
    expect((await screen.findByRole("alert")).textContent).toContain("요일을 하나 이상");
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("defaults new routines to local timezoneRule and only switches legacy routines explicitly", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      json({
        routine: {
          routineId: "rt-new",
          title: "새 예약",
          paused: true,
          cron: "0 9 * * *",
          timezone: "Asia/Seoul",
          timezoneRule: "local",
        },
      }),
    );

    const { rerender } = renderWithClient(<RoutineEditor botId="bot-alpha" routines={[]} />);
    fireEvent.click(screen.getByTestId("routine-create-btn"));
    fireEvent.change(screen.getByTestId("routine-title-input"), { target: { value: "새 예약" } });
    fireEvent.click(screen.getByTestId("routine-save-btn"));
    await waitFor(() => {
      const postCall = fetchSpy.mock.calls.find(([, init]) => init?.method === "POST");
      expect(postCall).toBeTruthy();
      expect(JSON.parse(String(postCall?.[1]?.body))).toMatchObject({
        title: "새 예약",
        timezoneRule: "local",
      });
    });

    fetchSpy.mockClear();
    rerender(
      <RoutineEditor
        botId="bot-alpha"
        routines={[
          {
            routineId: "rt-legacy",
            name: "기존 예약",
            triggerKind: "cron",
            paused: true,
            scheduleMode: "daily",
            timeOfDay: "09:00",
            timezone: "Asia/Kolkata",
          },
        ]}
      />,
    );
    fireEvent.click(screen.getByTestId("routine-edit-btn-rt-legacy"));
    const ruleSelect = screen.getByTestId("routine-timezone-rule-select");
    expect(ruleSelect.textContent).toContain("기존 규칙 유지");
    fireEvent.keyDown(ruleSelect, { key: "ArrowDown" });
    fireEvent.click(await screen.findByRole("option", { name: "지역 시간대로 통일" }));
    fireEvent.click(screen.getByTestId("routine-save-btn"));
    await waitFor(() => {
      const patchCall = fetchSpy.mock.calls.find(
        ([input, init]) => init?.method === "PATCH" && String(input).includes("/routines/rt-legacy"),
      );
      expect(patchCall).toBeTruthy();
      expect(JSON.parse(String(patchCall?.[1]?.body))).toEqual({
        timezoneRule: "local",
        timezone: "Asia/Kolkata",
      });
    });
  });

  it("shows DST note only for DST zones, normalizes Asia/Calcutta, allows Asia/Seoul, and hides rule controls on off/first_chat", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      json({
        routine: {
          routineId: "rt-seoul",
          title: "한국 아침",
          paused: true,
          cron: "0 9 * * *",
          timezone: "Asia/Seoul",
          timezoneRule: "local",
        },
      }),
    );

    const { rerender } = renderWithClient(
      <RoutineEditor
        botId="bot-alpha"
        routines={[
          {
            routineId: "rt-legacy-dst",
            name: "기존 규칙 점검",
            triggerKind: "cron",
            paused: true,
            scheduleMode: "daily",
            timeOfDay: "09:00",
            timezone: "Asia/Calcutta",
          },
        ]}
      />,
    );
    expect(screen.getByTestId("routine-detail-timezone-rule-rt-legacy-dst").textContent).toBe(
      "기존 규칙",
    );
    fireEvent.click(screen.getByTestId("routine-edit-btn-rt-legacy-dst"));
    const tzSelect = screen.getByTestId("routine-timezone-select") as HTMLSelectElement;
    expect(tzSelect.value).toBe("Asia/Kolkata");
    expect(screen.queryByTestId("routine-dst-note")).toBeNull();

    fireEvent.change(tzSelect, { target: { value: "Asia/Seoul" } });
    expect(screen.queryByTestId("routine-dst-note")).toBeNull();

    fireEvent.change(tzSelect, { target: { value: "UTC" } });
    expect(screen.queryByTestId("routine-dst-note")).toBeNull();

    fireEvent.change(tzSelect, { target: { value: "America/New_York" } });
    expect(screen.queryByTestId("routine-dst-note")).toBeNull();
    const ruleSelectForDst = screen.getByTestId("routine-timezone-rule-select");
    fireEvent.keyDown(ruleSelectForDst, { key: "ArrowDown" });
    fireEvent.click(await screen.findByRole("option", { name: "지역 시간대로 통일" }));
    expect(screen.getByTestId("routine-dst-note").textContent).toContain("서머타임");

    fireEvent.change(tzSelect, { target: { value: "Europe/London" } });
    expect(screen.getByTestId("routine-dst-note").textContent).toContain("서머타임");

    fireEvent.change(screen.getByTestId("routine-mode-select"), { target: { value: "off" } });
    expect(screen.queryByTestId("routine-timezone-rule-select")).toBeNull();
    expect(screen.queryByTestId("routine-dst-note")).toBeNull();

    fireEvent.change(screen.getByTestId("routine-mode-select"), {
      target: { value: "first_chat" },
    });
    expect(screen.queryByTestId("routine-timezone-rule-select")).toBeNull();
    expect(screen.queryByTestId("routine-dst-note")).toBeNull();

    rerender(<RoutineEditor botId="bot-alpha" routines={[]} />);
    fireEvent.click(screen.getByTestId("routine-create-btn"));
    fireEvent.change(screen.getByTestId("routine-title-input"), { target: { value: "한국 아침" } });
    fireEvent.change(screen.getByTestId("routine-timezone-select"), {
      target: { value: "Asia/Seoul" },
    });
    fireEvent.click(screen.getByTestId("routine-save-btn"));
    await waitFor(() => {
      const postCall = fetchSpy.mock.calls.find(([, init]) => init?.method === "POST");
      expect(postCall).toBeTruthy();
      expect(JSON.parse(String(postCall?.[1]?.body))).toMatchObject({
        title: "한국 아침",
        timezone: "Asia/Seoul",
        timezoneRule: "local",
      });
    });

    const { nextRuns } = await import("@/lib/cron");
    const spring = nextRuns("30 2 * * *", "America/New_York", 3, new Date("2026-03-07T23:59:00Z"));
    expect(spring.map((d) => d.toISOString())).toEqual([
      "2026-03-08T07:00:00.000Z",
      "2026-03-09T06:30:00.000Z",
      "2026-03-10T06:30:00.000Z",
    ]);
    const fall = nextRuns("30 1 * * *", "America/New_York", 3, new Date("2026-10-31T23:59:00Z"));
    expect(fall.map((d) => d.toISOString())).toEqual([
      "2026-11-01T05:30:00.000Z",
      "2026-11-02T06:30:00.000Z",
      "2026-11-03T06:30:00.000Z",
    ]);
  });
});
