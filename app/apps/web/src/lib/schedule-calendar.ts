import { z } from "zod";
import { isMockMode, serverOrigin } from "@/lib/api";
import { ApiRequestError, createFetcher } from "@/lib/api/http";

const DOW_KEYS = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"] as const;
const DOW_ALIASES: Readonly<Record<string, string>> = {
  "0": "sun",
  "1": "mon",
  "2": "tue",
  "3": "wed",
  "4": "thu",
  "5": "fri",
  "6": "sat",
  "7": "sun",
  sun: "sun",
  sunday: "sun",
  mon: "mon",
  monday: "mon",
  tue: "tue",
  tues: "tue",
  tuesday: "tue",
  wed: "wed",
  wednesday: "wed",
  thu: "thu",
  thur: "thu",
  thurs: "thu",
  thursday: "thu",
  fri: "fri",
  friday: "fri",
  sat: "sat",
  saturday: "sat",
};

export function normalizeDaysOfWeek(raw: readonly (string | number)[]): string[] {
  const out: string[] = [];
  for (const item of raw) {
    let key: string | undefined;
    if (typeof item === "number") {
      if (Number.isInteger(item) && item >= 0 && item <= 7) {
        key = DOW_KEYS[item === 7 ? 0 : item];
      }
    } else if (typeof item === "string") {
      key = DOW_ALIASES[item.trim().toLowerCase()];
    }
    if (key && !out.includes(key)) out.push(key);
  }
  return out;
}

export const ScheduleCalendarRoutineSchema = z.object({
  routineId: z.string(),
  botId: z.string(),
  botName: z.string(),
  title: z.string(),
  promptMd: z.string().nullish(),
  scheduleMode: z.string().nullish(),
  timeOfDay: z.string().nullish(),
  daysOfWeek: z
    .array(z.union([z.string(), z.number()]))
    .nullish()
    .transform((v) => (v == null ? v : normalizeDaysOfWeek(v))),
  dayOfMonth: z.number().nullish(),
  cron: z.string().nullish(),
  scheduleSummary: z.string(),
  timezone: z.string(),
  timezoneRule: z.enum(["legacy", "local"]).nullish(),
  paused: z.boolean(),
  state: z.string(),
  deepDrill: z.boolean().nullish(),
  nextRunAtMs: z.number().nullable(),
});

export const ScheduleCalendarOccurrenceSchema = z.object({
  id: z.string(),
  routineId: z.string(),
  botId: z.string(),
  botName: z.string(),
  title: z.string(),
  scheduledAtMs: z.number(),
  status: z.string(),
  runId: z.string().nullish(),
  scheduleSummary: z.string(),
});

export const ScheduleCalendarUpcomingSchema = z.object({
  routineId: z.string(),
  botId: z.string(),
  botName: z.string(),
  title: z.string(),
  scheduledAtMs: z.number(),
  status: z.string(),
  scheduleSummary: z.string(),
});

export const ScheduleCalendarSnapshotSchema = z.object({
  timezone: z.string(),
  startMs: z.number(),
  endMs: z.number(),
  routines: z.array(ScheduleCalendarRoutineSchema),
  occurrences: z.array(ScheduleCalendarOccurrenceSchema),
  upcoming: z.array(ScheduleCalendarUpcomingSchema),
});

export type ScheduleCalendarRoutine = z.infer<typeof ScheduleCalendarRoutineSchema>;
export type ScheduleCalendarOccurrence = z.infer<typeof ScheduleCalendarOccurrenceSchema>;
export type ScheduleCalendarUpcoming = z.infer<typeof ScheduleCalendarUpcomingSchema>;
export type ScheduleCalendarSnapshot = z.infer<typeof ScheduleCalendarSnapshotSchema>;

const CALENDAR_WINDOW_MS = 62 * 86_400_000;
const CALENDAR_PAST_MS = 7 * 86_400_000;
let scheduleHttp: ReturnType<typeof createFetcher> | undefined;

function getScheduleHttp() {
  if (!scheduleHttp) scheduleHttp = createFetcher(serverOrigin);
  return scheduleHttp;
}

export const scheduleCalendarKey = () => ["schedules", "calendar"] as const;

export async function fetchScheduleCalendar(
  signal?: AbortSignal,
  upcomingLimit = 20,
): Promise<ScheduleCalendarSnapshot> {
  const now = new Date();
  const tzOffsetMinutes = Math.max(-720, Math.min(840, -now.getTimezoneOffset()));
  const startOfTodayMs = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const startMs = startOfTodayMs - CALENDAR_PAST_MS;
  const endMs = startMs + CALENDAR_WINDOW_MS;
  if (isMockMode) {
    return {
      timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
      startMs,
      endMs,
      routines: [],
      occurrences: [],
      upcoming: [],
    };
  }
  const params = new URLSearchParams({
    startMs: String(startMs),
    endMs: String(endMs),
    tzOffsetMinutes: String(tzOffsetMinutes),
    upcomingLimit: String(upcomingLimit),
  });
  try {
    return await getScheduleHttp().get(
      `/schedules/calendar?${params.toString()}`,
      (payload) => ScheduleCalendarSnapshotSchema.parse(payload),
      signal ? { signal } : undefined,
    );
  } catch (err) {
    if (
      err instanceof ApiRequestError &&
      err.status > 0 &&
      /^GET .+ failed \(\d+\)$/.test(err.message)
    ) {
      throw new ApiRequestError(
        err.status,
        err.code,
        `Failed to load bot schedules (${err.status})`,
      );
    }
    throw err;
  }
}
