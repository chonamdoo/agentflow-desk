import {
  SchedulePreviewCronSchema,
  type SchedulePreviewRequest,
  SchedulePreviewRequestSchema,
  type SchedulePreviewResponse,
  SchedulePreviewResponseSchema,
  SchedulePreviewTimezoneSchema,
} from "@codeden/contracts";
import { QueryClient, QueryClientContext, useQuery } from "@tanstack/react-query";
import { useContext, useState } from "react";
import { isMockMode, useApiOrigin } from "@/lib/api";
import { ApiRequestError, createFetcher } from "@/lib/api/http";
import { canonicalizeTimezoneAlias } from "@/lib/cron";
import { offlineActionErrorMessage, useClientDisconnected } from "@/lib/offline-guard";
import { useDebouncedValue } from "@/lib/search";
import { useConnectionStore } from "@/stores/connection";

export const LOCAL_MAX_INTERVAL_MINUTES = 1_440;
export const LOCAL_MAX_INTERVAL_HOURS = 24;

const STRICT_TIME_RE = /^([01]?\d|2[0-3]):([0-5]\d)$/;

export type SchedulePreviewBuildResult =
  | { readonly ok: true; readonly request: SchedulePreviewRequest }
  | { readonly ok: false; readonly message: string };

export type SchedulePreviewState =
  | { readonly status: "idle" }
  | { readonly status: "invalid"; readonly message: string }
  | { readonly status: "offline" }
  | { readonly status: "loading" }
  | { readonly status: "ready"; readonly response: SchedulePreviewResponse }
  | { readonly status: "unsupported" }
  | { readonly status: "readonly" }
  | { readonly status: "rejected"; readonly code: string }
  | { readonly status: "error" };

export type SchedulePreviewNotice = {
  readonly tone: "muted" | "warn" | "error";
  readonly text: string;
};

export type ScheduleValidationCode =
  | "mode"
  | "timezone"
  | "timeOfDay"
  | "daysOfWeek"
  | "dayOfMonth"
  | "interval"
  | "cron"
  | "generic";

export type LocalPreviewDraftInput =
  | { readonly scheduleMode: "off" }
  | { readonly scheduleMode: "first_chat" }
  | {
      readonly scheduleMode: "daily";
      readonly timezone: string;
      readonly timeOfDay: string;
    }
  | {
      readonly scheduleMode: "weekly";
      readonly timezone: string;
      readonly timeOfDay: string;
      readonly daysOfWeek: readonly string[];
    }
  | {
      readonly scheduleMode: "monthly";
      readonly timezone: string;
      readonly timeOfDay: string;
      readonly dayOfMonth: number;
    }
  | {
      readonly scheduleMode: "interval";
      readonly timezone: string;
      readonly intervalUnit: "minutes" | "hours";
      readonly intervalValue: number;
    }
  | {
      readonly scheduleMode: "custom";
      readonly timezone: string;
      readonly cron: string;
    };

export const COMMON_TIMEZONES = [
  "Asia/Seoul",
  "UTC",
  "America/New_York",
  "Europe/London",
  "Asia/Kolkata",
  "America/Los_Angeles",
  "Asia/Tokyo",
] as const;

export function timezoneDisplayLabel(tz: string, lang: "ko" | "en"): string {
  if (lang === "en") {
    switch (tz) {
      case "Asia/Seoul":
        return "Korea Time (Seoul)";
      case "America/New_York":
        return "US Eastern (New York)";
      case "Europe/London":
        return "UK (London)";
      case "Asia/Kolkata":
        return "India (Kolkata)";
      default:
        return tz;
    }
  }
  switch (tz) {
    case "Asia/Seoul":
      return "한국 시간(서울)";
    case "America/New_York":
      return "미국 동부(뉴욕)";
    case "Europe/London":
      return "영국(런던)";
    case "Asia/Kolkata":
      return "인도(콜카타)";
    default:
      return tz;
  }
}

export function isValidLocalIanaTimezone(raw: string): boolean {
  const canonical = canonicalizeTimezoneAlias(raw);
  return SchedulePreviewTimezoneSchema.safeParse(canonical).success;
}

export function parseStrictTimeOfDay(
  raw: string,
): { readonly hour: number; readonly minute: number } | null {
  const match = STRICT_TIME_RE.exec(raw.trim());
  if (!match) return null;
  return {
    hour: Number.parseInt(match[1] ?? "0", 10),
    minute: Number.parseInt(match[2] ?? "0", 10),
  };
}

export function dstTransitionNote(lang: "ko" | "en"): string {
  return lang === "en"
    ? "DST transition: skipped times run at the first valid time after the gap; repeated times run once (first occurrence)."
    : "서머타임 전환일: 사라진 시각은 전환 직후 첫 유효 시각에, 반복 시각은 첫 1회만 실행됩니다.";
}

export function timezoneRuleOptions(
  lang: "ko" | "en",
): Array<{ value: "legacy" | "local"; label: string }> {
  return [
    {
      value: "legacy",
      label: lang === "en" ? "Keep legacy rule" : "기존 규칙 유지",
    },
    {
      value: "local",
      label: lang === "en" ? "Local timezone rule" : "지역 시간대로 통일",
    },
  ];
}

export function scheduleValidationMessage(
  code: ScheduleValidationCode,
  lang: "ko" | "en",
  max?: number,
): string {
  const ko = lang === "ko";
  switch (code) {
    case "mode":
      return ko ? "미리보기 대상이 아닙니다." : "No preview for this mode.";
    case "timezone":
      return ko
        ? "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요."
        : "Invalid timezone. Choose an IANA region from the list.";
    case "timeOfDay":
      return ko
        ? "실행 시각을 HH:MM 형식(00:00~23:59)으로 입력해 주세요."
        : "Enter time as HH:MM (00:00-23:59).";
    case "daysOfWeek":
      return ko ? "실행 요일을 하나 이상 선택해 주세요." : "Select at least one weekday.";
    case "dayOfMonth":
      return ko ? "매월 일자는 1~31 사이로 입력해 주세요." : "Enter day of month (1-31).";
    case "interval":
      return ko
        ? `반복 간격은 1~${max ?? LOCAL_MAX_INTERVAL_MINUTES} 사이 정수로 입력해 주세요.`
        : `Enter an interval between 1 and ${max ?? LOCAL_MAX_INTERVAL_MINUTES}.`;
    case "cron":
      return ko ? "Cron 표현식(5필드)을 확인해 주세요." : "Enter a valid 5-field cron expression.";
    case "generic":
      return ko ? "표현식을 확인해 주세요." : "Check the schedule input.";
  }
}

function invalidBuild(
  code: ScheduleValidationCode,
  lang: "ko" | "en",
  max?: number,
): SchedulePreviewBuildResult {
  return { ok: false, message: scheduleValidationMessage(code, lang, max) };
}

export function buildLocalPreviewRequest(
  input: LocalPreviewDraftInput,
  lang: "ko" | "en",
): SchedulePreviewBuildResult {
  if (input.scheduleMode === "off" || input.scheduleMode === "first_chat") {
    return invalidBuild("mode", lang);
  }
  const timezone = canonicalizeTimezoneAlias(input.timezone);
  if (!SchedulePreviewTimezoneSchema.safeParse(timezone).success) {
    return invalidBuild("timezone", lang);
  }
  let raw: unknown;
  if (input.scheduleMode === "custom") {
    const cron = input.cron.trim();
    if (!SchedulePreviewCronSchema.safeParse(cron).success) {
      return invalidBuild("cron", lang);
    }
    raw = { timezoneRule: "local", timezone, scheduleMode: "custom", cron };
  } else if (input.scheduleMode === "interval") {
    const max =
      input.intervalUnit === "minutes" ? LOCAL_MAX_INTERVAL_MINUTES : LOCAL_MAX_INTERVAL_HOURS;
    if (
      !Number.isInteger(input.intervalValue) ||
      input.intervalValue < 1 ||
      input.intervalValue > max
    ) {
      return invalidBuild("interval", lang, max);
    }
    raw =
      input.intervalUnit === "minutes"
        ? {
            timezoneRule: "local",
            timezone,
            scheduleMode: "interval",
            intervalMinutes: input.intervalValue,
          }
        : {
            timezoneRule: "local",
            timezone,
            scheduleMode: "interval",
            intervalHours: input.intervalValue,
          };
  } else {
    const parsedTime = parseStrictTimeOfDay(input.timeOfDay);
    if (!parsedTime) return invalidBuild("timeOfDay", lang);
    const timeOfDay = `${String(parsedTime.hour).padStart(2, "0")}:${String(parsedTime.minute).padStart(2, "0")}`;
    if (input.scheduleMode === "daily") {
      raw = { timezoneRule: "local", timezone, scheduleMode: "daily", timeOfDay };
    } else if (input.scheduleMode === "weekly") {
      if (input.daysOfWeek.length === 0) return invalidBuild("daysOfWeek", lang);
      raw = {
        timezoneRule: "local",
        timezone,
        scheduleMode: "weekly",
        timeOfDay,
        daysOfWeek: [...input.daysOfWeek],
      };
    } else {
      const dayOfMonth = Math.trunc(input.dayOfMonth);
      if (!Number.isFinite(dayOfMonth) || dayOfMonth < 1 || dayOfMonth > 31) {
        return invalidBuild("dayOfMonth", lang);
      }
      raw = { timezoneRule: "local", timezone, scheduleMode: "monthly", timeOfDay, dayOfMonth };
    }
  }
  const parsed = SchedulePreviewRequestSchema.safeParse(raw);
  if (!parsed.success) return invalidBuild("generic", lang);
  return { ok: true, request: parsed.data };
}

export function schedulePreviewStatusNotice(
  state: Exclude<SchedulePreviewState, { readonly status: "ready" }>,
  lang: "ko" | "en",
  loadingText?: string,
): SchedulePreviewNotice {
  const ko = lang === "ko";
  switch (state.status) {
    case "loading":
    case "idle":
      return {
        tone: "muted",
        text:
          loadingText ??
          (ko ? "서버에서 다음 실행 시각 계산 중..." : "Calculating next runs on server..."),
      };
    case "offline":
      return { tone: "warn", text: offlineActionErrorMessage(lang) };
    case "unsupported":
      return {
        tone: "warn",
        text: ko
          ? "서버 미리보기를 지원하지 않아 확정 시각을 표시할 수 없습니다."
          : "Server preview is unavailable, so confirmed times cannot be shown.",
      };
    case "invalid":
      return { tone: "error", text: state.message };
    case "readonly":
      return {
        tone: "muted",
        text: ko
          ? "읽기 전용 모드에서는 서버 미리보기를 불러오지 않습니다."
          : "Server preview is skipped in read-only mode.",
      };
    case "rejected":
      return {
        tone: "error",
        text: ko
          ? "미리보기 요청이 거절되었습니다. 권한과 예약 내용을 확인해 주세요."
          : "Preview request rejected. Check your permissions and schedule.",
      };
    case "error":
      return {
        tone: "error",
        text: ko
          ? "서버 미리보기를 불러오지 못했습니다. 확정 시각을 표시할 수 없습니다."
          : "Could not load server preview. Confirmed times cannot be shown.",
      };
  }
}

async function fetchSchedulePreview(
  origin: string,
  input: SchedulePreviewRequest,
  signal: AbortSignal,
): Promise<SchedulePreviewState> {
  try {
    const response = await createFetcher(origin).post(
      "/schedules/preview",
      input,
      (payload) => SchedulePreviewResponseSchema.parse(payload),
      { signal },
    );
    if (response.timezone !== input.timezone) return { status: "error" };
    return { status: "ready", response };
  } catch (error) {
    if (error instanceof ApiRequestError) {
      if (error.status === 404 || error.status === 405) return { status: "unsupported" };
      if (error.status === 0 || error.code === "network" || error.code === "offline") {
        return { status: "offline" };
      }
      if ([400, 401, 403, 422].includes(error.status)) {
        return { status: "rejected", code: error.code };
      }
    }
    return { status: "error" };
  }
}

export function useSchedulePreview(opts: {
  readonly enabled: boolean;
  readonly request: SchedulePreviewBuildResult;
  readonly targetKey: string;
}): SchedulePreviewState {
  const { enabled, request, targetKey } = opts;
  const contextClient = useContext(QueryClientContext);
  const [fallbackClient] = useState(
    () => new QueryClient({ defaultOptions: { queries: { retry: false } } }),
  );
  const activeClient = contextClient ?? fallbackClient;
  const origin = useApiOrigin();
  const scope = useConnectionStore((s) =>
    JSON.stringify([
      origin,
      s.connectionPeriod,
      s.hostInstanceId,
      s.accountScope,
      s.draftScope,
      targetKey,
    ]),
  );
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const [unsupportedScope, setUnsupportedScope] = useState<string>();
  const unsupported = isMockMode || unsupportedScope === scope;
  const input =
    enabled && !disconnected && !viewOnly && !unsupported && request.ok ? request.request : null;
  const key = input && JSON.stringify([scope, input]);
  const [armed, setArmed] = useState(false);
  if (!armed && key !== null) {
    setArmed(true);
  }
  const settledKey = useDebouncedValue(armed ? key : null, 150);
  const queryEnabled = key !== null && settledKey === key;

  const query = useQuery(
    {
      queryKey: ["schedule-preview", queryEnabled ? key : null],
      enabled: queryEnabled,
      queryFn: async ({ signal }) => {
        if (!input) return { status: "loading" } satisfies SchedulePreviewState;
        const state = await fetchSchedulePreview(origin, input, signal);
        if (signal.aborted) return { status: "loading" } satisfies SchedulePreviewState;
        if (state.status === "unsupported") {
          setUnsupportedScope(scope);
        }
        return state;
      },
      networkMode: "always",
      staleTime: 0,
      gcTime: 0,
      refetchOnMount: "always",
      refetchInterval: false,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
      retry: false,
    },
    activeClient,
  );

  if (!enabled) return { status: "idle" };
  if (!request.ok) return { status: "invalid", message: request.message };
  if (disconnected) return { status: "offline" };
  if (viewOnly) return { status: "readonly" };
  if (unsupported) return { status: "unsupported" };
  if (queryEnabled && !query.isFetching) {
    if (query.data) return query.data;
    if (query.isError) return { status: "error" };
  }
  return { status: "loading" };
}

export function renderLocalPreviewText(
  state: SchedulePreviewState,
  timezone: string,
  lang: "ko" | "en",
  formatTime: (ms: number, timezone: string, lang: "ko" | "en") => string | null,
): SchedulePreviewNotice {
  const ko = lang === "ko";
  if (state.status !== "ready") {
    return schedulePreviewStatusNotice(
      state,
      lang,
      ko ? "다음 3회: 서버에서 계산 중..." : "Next 3 runs: calculating on server...",
    );
  }
  if (state.response.nextRunsMs.length === 0) {
    return {
      text: ko ? "다음 3회: 예정된 실행 시각 없음" : "Next 3 runs: no upcoming runs",
      tone: "muted",
    };
  }
  const formatted = state.response.nextRunsMs
    .map((ms) => formatTime(ms, timezone, lang))
    .filter(Boolean)
    .join(" · ");
  return {
    text: ko ? `다음 3회: ${formatted}` : `Next 3 runs: ${formatted}`,
    tone: "muted",
  };
}
