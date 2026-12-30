import { fireEvent, screen, waitFor } from "@testing-library/react";
import { createElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SchedulePicker } from "@/components/automations/schedule-picker";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import {
  cronError,
  formatAt,
  nextRuns,
  timezoneOffsetMinutes,
  toIntlTimeZone,
  zoneObservesDst,
} from "@/lib/cron";
import { t } from "@/lib/i18n";
import { fromCron, type ScheduleChoice, schedulePreview, toCron } from "@/lib/schedule";
import { fetchScheduleCalendar } from "@/lib/schedule-calendar";
import { SchedulesPage } from "@/routes/schedules";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  useConnectionStore.setState({ auth: "unknown" });
});

describe("human schedule choices", () => {
  const cases: [ScheduleChoice, string, string][] = [
    [{ kind: "minutes", every: 15 }, "*/15 * * * *", "Every 15 minutes"],
    [{ kind: "hours", every: 1, minute: 30 }, "30 * * * *", "Every hour at :30"],
    [{ kind: "hours", every: 6, minute: 0 }, "0 */6 * * *", "Every 6 hours at :00"],
    [{ kind: "daily", time: "03:00" }, "0 3 * * *", "Every day at 03:00"],
    [{ kind: "weekdays", time: "09:00" }, "0 9 * * 1-5", "Every weekday at 09:00"],
    [{ kind: "weekly", day: 1, time: "08:15" }, "15 8 * * 1", "Every Monday at 08:15"],
    [{ kind: "monthly", day: 15, time: "04:00" }, "0 4 15 * *", "Monthly on the 15th at 04:00"],
  ];

  it("turns each choice into cron, a plain-English summary, and back", () => {
    for (const [choice, cron, summary] of cases) {
      expect(toCron(choice)).toBe(cron);
      expect(fromCron(cron)).toEqual(choice);
      expect(schedulePreview(cron, "UTC").summary).toBe(summary);
    }
  });

  it("normalizes UTC offsets and aliases across cron preview and SchedulePicker", () => {
    expect(toIntlTimeZone("UTC+05:30")).toBe("+05:30");
    expect(toIntlTimeZone("GMT-4")).toBe("-04:00");
    expect(toIntlTimeZone("Asia/Calcutta")).toBe("Asia/Kolkata");
    expect(toIntlTimeZone("UTC+14:01")).toBeNull();
    expect(toIntlTimeZone("Invalid/Zone")).toBeNull();
    expect(timezoneOffsetMinutes("UTC+05:30", new Date("2026-07-15T00:00:00Z"))).toBe(330);
    expect(cronError("0 9 * * *", "UTC+05:30")).toBeNull();
    expect(cronError("0 9 * * *", "UTC+14:01")).toMatch(/Invalid timezone/);
    expect(cronError("0 9 * * *", "Invalid/Zone")).toMatch(/Invalid timezone/);

    const after = new Date("2026-07-15T00:00:00Z");
    const utcOffsetRuns = nextRuns("0 9 * * *", "UTC+05:30", 2, after).map((d) => d.toISOString());
    const kolkataRuns = nextRuns("0 9 * * *", "Asia/Kolkata", 2, after).map((d) => d.toISOString());
    const calcuttaRuns = nextRuns("0 9 * * *", "Asia/Calcutta", 2, after).map((d) =>
      d.toISOString(),
    );
    expect(utcOffsetRuns).toEqual(["2026-07-15T03:30:00.000Z", "2026-07-16T03:30:00.000Z"]);
    expect(kolkataRuns).toEqual(utcOffsetRuns);
    expect(calcuttaRuns).toEqual(utcOffsetRuns);
    expect(nextRuns("0 9 * * *", "Asia/Seoul", 2, after).map((d) => d.toISOString())).toEqual([
      "2026-07-16T00:00:00.000Z",
      "2026-07-17T00:00:00.000Z",
    ]);
    expect(formatAt(new Date("2026-07-15T03:30:00.000Z"), "ko", "UTC+05:30")).toContain("09:00");

    const client = createMockClient();
    renderWithClient(
      createElement(SchedulePicker, {
        trigger: {
          type: "cron",
          expression: "0 9 * * *",
          timezone: "UTC+05:30",
          timezoneRule: "local",
        },
        onChange: () => {},
        projectTimezone: "Asia/Seoul",
        showTimezoneRule: true,
      }),
      client,
    );
    const preview = screen.getByTestId("cron-preview");
    expect(preview.textContent).not.toMatch(/Invalid time zone/i);
    expect(preview.textContent).toContain("UTC+05:30");
  });

  it("aligns fall-back repeated occurrences and detects DST across the full year", () => {
    expect(
      nextRuns("30 2 * * *", "America/New_York", 2, new Date("2026-03-08T06:00:00Z")).map((d) =>
        d.toISOString(),
      ),
    ).toEqual(["2026-03-08T07:00:00.000Z", "2026-03-09T06:30:00.000Z"]);

    expect(
      nextRuns("30 1 * * *", "America/New_York", 2, new Date("2026-11-01T04:30:00Z")).map((d) =>
        d.toISOString(),
      ),
    ).toEqual(["2026-11-01T05:30:00.000Z", "2026-11-02T06:30:00.000Z"]);

    expect(
      nextRuns("0 * * * *", "America/New_York", 4, new Date("2026-11-01T04:30:00Z")).map((d) =>
        d.toISOString(),
      ),
    ).toEqual([
      "2026-11-01T05:00:00.000Z",
      "2026-11-01T07:00:00.000Z",
      "2026-11-01T08:00:00.000Z",
      "2026-11-01T09:00:00.000Z",
    ]);

    expect(
      nextRuns("*/15 1 * * *", "America/New_York", 5, new Date("2026-11-01T04:30:00Z")).map((d) =>
        d.toISOString(),
      ),
    ).toEqual([
      "2026-11-01T05:00:00.000Z",
      "2026-11-01T05:15:00.000Z",
      "2026-11-01T05:30:00.000Z",
      "2026-11-01T05:45:00.000Z",
      "2026-11-02T06:00:00.000Z",
    ]);

    expect(
      nextRuns("*/15 1 * * *", "America/New_York", 2, new Date("2026-11-01T06:10:00Z")).map((d) =>
        d.toISOString(),
      ),
    ).toEqual(["2026-11-02T06:00:00.000Z", "2026-11-02T06:15:00.000Z"]);

    expect(
      nextRuns("*/15 1 * * *", "Australia/Lord_Howe", 4, new Date("2026-04-04T14:25:00Z")).map(
        (d) => d.toISOString(),
      ),
    ).toEqual([
      "2026-04-04T14:30:00.000Z",
      "2026-04-04T14:45:00.000Z",
      "2026-04-05T14:30:00.000Z",
      "2026-04-05T14:45:00.000Z",
    ]);

    expect(zoneObservesDst("America/New_York", new Date("2026-01-01T00:00:00Z"))).toBe(true);
    expect(zoneObservesDst("Africa/Casablanca", new Date("2026-01-01T00:00:00Z"))).toBe(true);
    expect(zoneObservesDst("Africa/Casablanca", new Date("2027-01-01T00:00:00Z"))).toBe(true);
    expect(zoneObservesDst("Australia/Lord_Howe", new Date("2026-01-01T00:00:00Z"))).toBe(true);
    expect(zoneObservesDst("Asia/Seoul", new Date("2026-01-01T00:00:00Z"))).toBe(false);
    expect(zoneObservesDst("Asia/Kolkata", new Date("2026-01-01T00:00:00Z"))).toBe(false);
    expect(zoneObservesDst("UTC+05:30", new Date("2026-01-01T00:00:00Z"))).toBe(false);
    expect(zoneObservesDst("Invalid/Zone", new Date("2026-01-01T00:00:00Z"))).toBe(false);
  });
});

describe("SchedulesPage bot routine calendar", () => {
  it("shows bot routines and occurrences alongside project automations and tolerates unknown statuses", async () => {
    const now = Date.now();
    const client = createMockClient();
    vi.spyOn(client.automations, "upcoming").mockResolvedValue([
      {
        automationId: "auto-1",
        projectId: null,
        name: "Nightly build",
        workKey: "automation:nightly",
        at: new Date(now + 3_600_000).toISOString(),
        skipped: false,
      },
    ]);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        if (String(input).includes("/api/schedules/calendar")) {
          return new Response(
            JSON.stringify({
              timezone: "UTC",
              startMs: now - 86_400_000,
              endMs: now + 7 * 86_400_000,
              routines: [
                {
                  routineId: "rt-1",
                  botId: "bot-1",
                  botName: "Daily Bot",
                  title: "Morning brief",
                  scheduleSummary: "Every day 09:00",
                  timezone: "UTC",
                  paused: false,
                  state: "enabled",
                  nextRunAtMs: now + 7_200_000,
                },
              ],
              occurrences: [
                {
                  id: "occ:rt-1:1",
                  routineId: "rt-1",
                  botId: "bot-1",
                  botName: "Daily Bot",
                  title: "Morning brief",
                  scheduledAtMs: now + 7_200_000,
                  status: "custom_status",
                  runId: null,
                  scheduleSummary: "Every day 09:00",
                },
              ],
              upcoming: [
                {
                  routineId: "rt-1",
                  botId: "bot-1",
                  botName: "Daily Bot",
                  title: "Morning brief",
                  scheduledAtMs: now + 7_200_000,
                  status: "custom_status",
                  scheduleSummary: "Every day 09:00",
                },
              ],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          );
        }
        return new Response("{}", { status: 404 });
      }),
    );

    renderWithClient(createElement(SchedulesPage), client, { withRouter: true });
    expect(await screen.findByText("Nightly build")).toBeTruthy();
    expect(await screen.findByTestId("schedules-bot-routine-rt-1")).toBeTruthy();
    expect(screen.getAllByText("Morning brief").length).toBeGreaterThanOrEqual(2);
    expect(screen.getAllByText(/custom_status/).length).toBeGreaterThanOrEqual(1);
  });

  it("keeps project automations visible and shows a retry alert when bot calendar loading fails", async () => {
    const now = Date.now();
    const client = createMockClient();
    vi.spyOn(client.automations, "upcoming").mockResolvedValue([
      {
        automationId: "auto-1",
        projectId: null,
        name: "Nightly build",
        workKey: "automation:nightly",
        at: new Date(now + 3_600_000).toISOString(),
        skipped: false,
      },
    ]);
    let calls = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        if (String(input).includes("/api/schedules/calendar")) {
          calls += 1;
          if (calls === 1) {
            return new Response(JSON.stringify({ error: { message: "calendar offline" } }), {
              status: 503,
              headers: { "content-type": "application/json" },
            });
          }
          return new Response(
            JSON.stringify({
              timezone: "UTC",
              startMs: now - 86_400_000,
              endMs: now + 7 * 86_400_000,
              routines: [],
              occurrences: [],
              upcoming: [],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          );
        }
        return new Response("{}", { status: 404 });
      }),
    );

    renderWithClient(createElement(SchedulesPage), client, { withRouter: true });
    expect(await screen.findByText("Nightly build")).toBeTruthy();
    expect(await screen.findByTestId("schedules-bot-error")).toBeTruthy();
    fireEvent.click(screen.getByTestId("schedules-bot-retry"));
    await waitFor(() => expect(screen.queryByTestId("schedules-bot-error")).toBeNull());
    expect(calls).toBe(2);
  });

  it("marks auth unauthorized and throws ApiRequestError with the same fallback text on 401", async () => {
    useConnectionStore.setState({ auth: "ok" });
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response("{}", { status: 401, headers: { "content-type": "application/json" } }),
      ),
    );

    await expect(fetchScheduleCalendar()).rejects.toMatchObject({
      name: ApiRequestError.name,
      status: 401,
      message: "Failed to load bot schedules (401)",
    });
    expect(useConnectionStore.getState().auth).toBe("unauthorized");
  });

  it("hides empty state and zero count while one query fails or is still loading", async () => {
    const client = createMockClient();
    vi.spyOn(client.automations, "upcoming").mockResolvedValue([]);
    let resolveCalendar: (res: Response) => void = () => undefined;
    let mode: "error" | "pending" = "error";
    vi.stubGlobal(
      "fetch",
      vi.fn((input: RequestInfo | URL) => {
        if (String(input).includes("/api/schedules/calendar")) {
          if (mode === "error") {
            return Promise.resolve(
              new Response(JSON.stringify({ error: { message: "calendar down" } }), {
                status: 503,
                headers: { "content-type": "application/json" },
              }),
            );
          }
          return new Promise<Response>((resolve) => {
            resolveCalendar = resolve;
          });
        }
        return Promise.resolve(new Response("{}", { status: 404 }));
      }),
    );

    const errView = renderWithClient(createElement(SchedulesPage), client, { withRouter: true });
    expect(await screen.findByTestId("schedules-bot-error")).toBeTruthy();
    expect(screen.getByText(t("schedules.loadFailed"))).toBeTruthy();
    expect(screen.queryByText(t("schedules.emptyTitle"))).toBeNull();
    expect(screen.queryByText(t("schedules.upcomingCount", { count: 0 }))).toBeNull();
    errView.unmount();

    mode = "pending";
    renderWithClient(createElement(SchedulesPage), client, { withRouter: true });
    expect(await screen.findByTestId("schedules-partial-loading")).toBeTruthy();
    expect(screen.queryByText(t("schedules.emptyTitle"))).toBeNull();
    expect(screen.queryByText(t("schedules.upcomingCount", { count: 0 }))).toBeNull();
    resolveCalendar(
      new Response(
        JSON.stringify({
          timezone: "UTC",
          startMs: Date.now() - 86_400_000,
          endMs: Date.now() + 7 * 86_400_000,
          routines: [],
          occurrences: [],
          upcoming: [],
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
    );
    expect(await screen.findByText(t("schedules.emptyTitle"))).toBeTruthy();
    expect(screen.getByText(t("schedules.upcomingCount", { count: 0 }))).toBeTruthy();
  });
});
