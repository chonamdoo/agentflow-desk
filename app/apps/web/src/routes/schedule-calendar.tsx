import type { ScheduledRun } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { type ReactNode, useState } from "react";
import { InfoHint } from "@/components/common/info-hint";
import { useNow } from "@/components/factory-view/hooks";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import type { ScheduleCalendarOccurrence, ScheduleCalendarUpcoming } from "@/lib/schedule-calendar";

type Mode = "day" | "week" | "month";
type BotScheduleEntry = ScheduleCalendarOccurrence | ScheduleCalendarUpcoming;
type CalendarEntry =
  | {
      readonly kind: "automation";
      readonly key: string;
      readonly atMs: number;
      readonly run: ScheduledRun;
    }
  | {
      readonly kind: "bot";
      readonly key: string;
      readonly atMs: number;
      readonly item: BotScheduleEntry;
    };

function botStatusLabel(status: string, t: ReturnType<typeof useI18n>["t"]): string {
  switch (status) {
    case "upcoming":
      return t("schedules.status.upcoming");
    case "running":
      return t("schedules.status.running");
    case "needs_you":
      return t("schedules.status.needsYou");
    case "paused":
      return t("schedules.status.paused");
    case "completed":
      return t("schedules.status.completed");
    case "failed":
      return t("schedules.status.failed");
    case "cancelled":
    case "canceled":
      return t("schedules.status.cancelled");
    default:
      return status;
  }
}

function calendarEntryKey(...parts: readonly (string | number | null | undefined)[]): string {
  return parts
    .map((part) => {
      if (part === null) return "null";
      if (part === undefined) return "undef";
      const text = String(part);
      return `${typeof part === "string" ? "s" : "n"}${text.length}:${text}`;
    })
    .join("|");
}

function deviceDay(instant: Date) {
  return new Date(Date.UTC(instant.getFullYear(), instant.getMonth(), instant.getDate(), 12));
}
function day(d: Date, offset = 0) {
  return new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate() + offset, 12));
}

export function moveCalendar(date: Date, mode: Mode, direction: number) {
  if (mode !== "month") return day(date, direction * (mode === "week" ? 7 : 1));
  const start = new Date(Date.UTC(date.getUTCFullYear(), date.getUTCMonth() + direction, 1, 12));
  const end = new Date(Date.UTC(start.getUTCFullYear(), start.getUTCMonth() + 1, 0, 12));
  return day(start, Math.min(date.getUTCDate(), end.getUTCDate()) - 1);
}

export function calendarDays(date: Date, mode: Mode) {
  if (mode === "day") return [day(date)];
  const first = mode === "week" ? day(date) : day(date, 1 - date.getUTCDate());
  const pad = (first.getUTCDay() + 6) % 7;
  const daysInMonth = new Date(
    Date.UTC(date.getUTCFullYear(), date.getUTCMonth() + 1, 0),
  ).getUTCDate();
  const length = mode === "week" ? 7 : Math.ceil((daysInMonth + pad) / 7) * 7;
  return Array.from({ length }, (_, i) => day(first, i - pad));
}

export function ScheduleCalendar({
  projects,
  runs,
  botOccurrences = [],
  botUpcoming = [],
  children,
}: {
  runs: readonly ScheduledRun[];
  botOccurrences?: readonly ScheduleCalendarOccurrence[];
  botUpcoming?: readonly ScheduleCalendarUpcoming[];
  projects: ReadonlyMap<string, { id: string; name: string }>;
  children: ReactNode;
}) {
  const { lang, t } = useI18n();
  const ko = lang === "ko";
  const [mode, setMode] = useState<Mode>("week");
  const [selected, setSelected] = useState<Date | null>(null);
  const now = useNow();
  const today = deviceDay(new Date(now));
  const anchor = selected ?? today;
  const days = calendarDays(anchor, mode);
  const dateFormat = new Intl.DateTimeFormat(lang, {
    timeZone: "UTC",
    year:
      mode === "week" && days[0]?.getUTCFullYear() === days[6]?.getUTCFullYear()
        ? undefined
        : "numeric",
    month: "long",
    day: mode === "month" ? undefined : "numeric",
    weekday: mode === "day" ? "short" : undefined,
  });
  const weekday = new Intl.DateTimeFormat(lang, { timeZone: "UTC", weekday: "short" });
  const time = new Intl.DateTimeFormat(lang, {
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });
  const current =
    mode === "week"
      ? dateFormat.formatRange(days[0] ?? anchor, days[6] ?? anchor)
      : dateFormat.format(anchor);
  const modes = {
    day: ko ? "일간" : "Day",
    week: ko ? "주간" : "Week",
    month: ko ? "월간" : "Month",
  };
  const grouped = new Map<number, CalendarEntry[]>();
  const pushGrouped = (entry: CalendarEntry) => {
    const key = deviceDay(new Date(entry.atMs)).getTime();
    const group = grouped.get(key) ?? [];
    group.push(entry);
    grouped.set(key, group);
  };
  for (const run of runs) {
    pushGrouped({
      kind: "automation",
      key: calendarEntryKey("automation", run.automationId, run.projectId, run.at),
      atMs: Date.parse(run.at),
      run,
    });
  }
  for (const occ of botOccurrences) {
    pushGrouped({
      kind: "bot",
      key: calendarEntryKey("bot-occ", occ.id),
      atMs: occ.scheduledAtMs,
      item: occ,
    });
  }
  for (const group of grouped.values()) {
    group.sort((a, b) => a.atMs - b.atMs);
  }

  const date = new Intl.DateTimeFormat(lang, {
    timeZone: "UTC",
    month: "long",
    day: "numeric",
    weekday: "short",
  });
  const entries = grouped.get(anchor.getTime()) ?? [];
  const laterMap = new Map<string, CalendarEntry>();
  for (const run of runs) {
    const atMs = Date.parse(run.at);
    if (deviceDay(new Date(atMs)).getTime() <= anchor.getTime()) continue;
    const key = calendarEntryKey("automation", run.automationId, run.projectId, run.at);
    laterMap.set(key, { kind: "automation", key, atMs, run });
  }
  for (const item of botUpcoming) {
    if (deviceDay(new Date(item.scheduledAtMs)).getTime() <= anchor.getTime()) continue;
    const key = calendarEntryKey("bot-up", item.botId, item.routineId, item.scheduledAtMs);
    laterMap.set(key, { kind: "bot", key, atMs: item.scheduledAtMs, item });
  }
  const later = [...laterMap.values()].sort((a, b) => a.atMs - b.atMs);
  const hasAnyItems = runs.length > 0 || botOccurrences.length > 0 || botUpcoming.length > 0;
  const zone = time.resolvedOptions().timeZone;
  function list(items: readonly CalendarEntry[], preview: boolean) {
    if (!items.length)
      return (
        <p className="rounded-[var(--r-lg)] bg-[var(--card)] p-[var(--s4u)] text-[length:var(--t-body)] text-[var(--fg3)] shadow-[var(--lift-1)]">
          {preview
            ? ko
              ? "이후에 표시할 일정이 없습니다."
              : "No later runs to display."
            : ko
              ? "이 날짜에 표시할 일정이 없습니다."
              : "No runs to display on this date."}
        </p>
      );
    return (
      <ul className="divide-y divide-[var(--line)] rounded-[var(--r-lg)] bg-[var(--card)] shadow-[var(--lift-1)]">
        {items.map((entry) => {
          if (entry.kind === "bot") {
            const { item } = entry;
            const at = new Date(item.scheduledAtMs);
            const iso = at.toISOString();
            return (
              <li
                key={entry.key}
                data-testid={`schedule-bot-item-${item.routineId}`}
                className="flex items-center gap-[var(--s3u)] p-[var(--s4u)] text-sm"
              >
                {!preview && (
                  <time className="text-xl font-bold text-[var(--fg)] tabular-nums" dateTime={iso}>
                    {time.format(at)}
                  </time>
                )}
                <div className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                  <p className="font-semibold">{item.title}</p>
                  <div className="mt-[var(--s1u)] flex flex-wrap items-center gap-x-[var(--s1_5u)] gap-y-[var(--s0_5u)] text-xs text-muted-foreground">
                    {preview && (
                      <time dateTime={iso}>
                        {date.format(deviceDay(at))} · {time.format(at)} ·
                      </time>
                    )}
                    <span>{item.botName}</span>
                    {item.scheduleSummary && <span>· {item.scheduleSummary}</span>}
                    <span>· {botStatusLabel(item.status, t)}</span>
                  </div>
                </div>
                <Link
                  to="/settings/$section"
                  params={{ section: "schedules" }}
                  search={{ bot: item.botId, routine: item.routineId }}
                  title={t("schedules.botScheduleLink")}
                  aria-label={t("schedules.botScheduleLink")}
                  className="nara-focus-inset grid size-11 shrink-0 place-items-center rounded-[var(--r-pill)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                >
                  <ChevronRight className="size-4" />
                </Link>
              </li>
            );
          }
          const { run } = entry;
          const project = run.projectId ? projects.get(run.projectId) : null;
          const at = new Date(run.at);
          return (
            <li
              key={entry.key}
              className="flex items-center gap-[var(--s3u)] p-[var(--s4u)] text-sm"
            >
              {!preview && (
                <time className="text-xl font-bold text-[var(--fg)] tabular-nums" dateTime={run.at}>
                  {time.format(at)}
                </time>
              )}
              <div className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                <p className={`font-semibold ${run.skipped ? "line-through" : ""}`}>{run.name}</p>
                {run.skipped && <span className="text-xs">{ko ? "건너뜀" : "Skipped"}</span>}
                <div className="mt-[var(--s1u)] text-xs text-muted-foreground">
                  {preview && (
                    <time dateTime={run.at}>
                      {date.format(deviceDay(at))} · {time.format(at)} ·{" "}
                    </time>
                  )}
                  {project?.name ??
                    (run.projectId
                      ? ko
                        ? "프로젝트 미확인"
                        : "Unknown project"
                      : ko
                        ? "전체 프로젝트"
                        : "All projects")}
                </div>
              </div>
              {project && (
                <Link
                  to="/projects/$projectId/automations"
                  params={{ projectId: project.id }}
                  title={ko ? "일정 관리" : "Manage"}
                  aria-label={ko ? "일정 관리" : "Manage"}
                  className="nara-focus-inset grid size-11 shrink-0 place-items-center rounded-[var(--r-pill)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                >
                  <ChevronRight className="size-4" />
                </Link>
              )}
            </li>
          );
        })}
      </ul>
    );
  }
  return (
    <div className="grid min-w-0 items-start gap-[var(--s5u)] lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
      <section
        data-part="cal"
        data-testid="schedule-calendar"
        className="min-w-0 space-y-[var(--s3u)]"
        aria-label={ko ? "일정 달력" : "Schedule calendar"}
      >
        <div className="flex items-center justify-between gap-[var(--s1u)]">
          <h2 aria-live="polite" className="text-base font-bold tracking-tight sm:text-xl">
            {current}
          </h2>
          <div className="flex shrink-0 items-center">
            <Button
              variant="ghost"
              size="icon"
              className="size-11"
              aria-label={ko ? "이전" : "Previous"}
              onClick={() => setSelected(moveCalendar(anchor, mode, -1))}
            >
              <ChevronLeft />
            </Button>
            <Button
              variant="outline"
              size="sm"
              className="min-h-11 min-w-11"
              onClick={() => setSelected(null)}
            >
              {ko ? "오늘" : "Today"}
            </Button>
            <Button
              variant="ghost"
              size="icon"
              className="size-11"
              aria-label={ko ? "다음" : "Next"}
              onClick={() => setSelected(moveCalendar(anchor, mode, 1))}
            >
              <ChevronRight />
            </Button>
          </div>
        </div>
        <div className="flex items-center gap-[var(--s1_5u)]">
          <fieldset
            aria-label={ko ? "일정 보기" : "View"}
            className="grid min-w-0 flex-1 grid-cols-3 rounded-[var(--r-lg)] bg-[var(--sunk)] p-[var(--s1u)] max-md:gap-[var(--s2u)] max-md:bg-transparent"
          >
            {(["day", "week", "month"] as const).map((value) => (
              <button
                key={value}
                type="button"
                aria-pressed={mode === value}
                onClick={() => setMode(value)}
                className="nara-focus-inset min-h-11 rounded-[var(--r-md)] text-[length:var(--t-body)] font-semibold text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] aria-pressed:bg-[var(--sel)] aria-pressed:text-[var(--fg)] max-md:bg-[var(--sunk)] max-md:aria-pressed:bg-[var(--sel)]"
              >
                {modes[value]}
              </button>
            ))}
          </fieldset>
          <InfoHint
            label={ko ? "시간 표시 기준" : "Time zone"}
            side="bottom"
            className="size-11 after:inset-0 pointer-coarse:after:inset-0 [&_svg]:size-4"
          >
            {ko ? "이 기기의 시간으로 표시합니다." : "Times use this device’s time zone."}
            {zone ? ` (${zone})` : ""}
          </InfoHint>
        </div>
        {mode !== "day" && (
          <div className="grid grid-cols-7 items-center rounded-[var(--r-lg)] bg-[var(--card)] py-[var(--s2u)] text-center text-[length:var(--t-body)] shadow-[var(--lift-1)]">
            {days.slice(0, 7).map((d) => (
              <span key={d.getUTCDay()} className="py-[var(--s1u)] text-xs text-[var(--fg4)]">
                {weekday.format(d)}
              </span>
            ))}
            {days.map((d) => {
              const key = d.getTime();
              if (mode === "month" && d.getUTCMonth() !== anchor.getUTCMonth())
                return <span key={key} />;
              const busy = grouped.has(key);
              const full = d.toLocaleDateString(lang, { timeZone: "UTC", dateStyle: "full" });
              return (
                <button
                  key={key}
                  type="button"
                  className="nara-focus-inset group relative grid min-h-11 place-items-center rounded-[var(--r-md)] hover:bg-[var(--hov)]"
                  aria-label={busy ? full + (ko ? " 일정 있음" : " has runs") : full}
                  aria-current={key === today.getTime() ? "date" : undefined}
                  aria-pressed={key === anchor.getTime()}
                  onClick={() => setSelected(d)}
                >
                  <span className="grid size-8 place-items-center rounded-[var(--r-pill)] tabular-nums group-aria-pressed:bg-[var(--action)] group-aria-pressed:font-semibold group-aria-pressed:text-[var(--action-ink)]">
                    {d.getUTCDate()}
                  </span>
                  {busy && (
                    <span
                      aria-hidden
                      className="absolute bottom-0 size-1.5 rounded-[var(--r-pill)] bg-[var(--needs)]"
                    />
                  )}
                </button>
              );
            })}
          </div>
        )}
        {!hasAnyItems ? (
          children
        ) : (
          <div className="space-y-[var(--s2u)]">
            <div className="flex items-center justify-between gap-[var(--s2u)]">
              <h3 aria-live="polite" className="font-semibold">
                {mode === "day"
                  ? ko
                    ? "선택한 날의 일정"
                    : "Selected day"
                  : ko
                    ? `${date.format(anchor)} 일정`
                    : date.format(anchor)}
              </h3>
              <span className="rounded-[var(--r-pill)] bg-[var(--hov)] px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-2xs)] font-semibold text-[var(--fg2)] tabular-nums">
                {ko ? `${entries.length}건` : entries.length}
              </span>
            </div>
            {list(entries, false)}
          </div>
        )}
      </section>
      <aside className="min-w-0 space-y-[var(--s3u)]">
        <h2 className="text-base font-semibold">{ko ? "이후 예정" : "Later runs"}</h2>
        {list(later, true)}
        <p className="text-xs text-muted-foreground">
          {ko
            ? "서버가 제공한 다음 실행만 최대 20건 표시합니다."
            : "Only the next runs supplied by the server are shown (up to 20)."}
        </p>
      </aside>
    </div>
  );
}
