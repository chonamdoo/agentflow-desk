import type { Project } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { AlertCircle, Bot, Calendar, FolderKanban, RefreshCw } from "lucide-react";
import { EmptyState, SectionLabel } from "@/components/common/bits";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { automationKeys } from "@/lib/automations";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { fetchScheduleCalendar, scheduleCalendarKey } from "@/lib/schedule-calendar";
import { PageHeader } from "./page-header";
import { ScheduleCalendar } from "./schedule-calendar";

const EMPTY_PROJECTS: Project[] = [];

export function SchedulesPage() {
  const client = useClient();
  const projects = useSnapshotData((s) => s.projects, EMPTY_PROJECTS);
  const { lang, t } = useI18n();
  const projectById = new Map(projects.map((p) => [p.id, p]));

  const upcomingQuery = useQuery({
    queryKey: automationKeys.upcoming(),
    queryFn: () => client.automations.upcoming(undefined, 20),
    staleTime: 15_000,
    retry: false,
  });
  const calendarQuery = useQuery({
    queryKey: scheduleCalendarKey(),
    queryFn: ({ signal }) => fetchScheduleCalendar(signal, 20),
    staleTime: 15_000,
    retry: false,
  });
  const upcoming = upcomingQuery.data ?? [];
  const botRoutines = calendarQuery.data?.routines ?? [];
  const botOccurrences = calendarQuery.data?.occurrences ?? [];
  const botUpcoming = calendarQuery.data?.upcoming ?? [];
  const allLoading = upcomingQuery.isLoading && calendarQuery.isLoading;
  const anyLoading = upcomingQuery.isLoading || calendarQuery.isLoading;
  const anyError = upcomingQuery.isError || calendarQuery.isError;
  const bothFailed = upcomingQuery.isError && calendarQuery.isError;
  const bothSucceeded = upcomingQuery.isSuccess && calendarQuery.isSuccess;
  const totalUpcomingCount = upcoming.length + botUpcoming.length;
  const headerMeta = anyError
    ? t("schedules.loadFailed")
    : anyLoading
      ? t("schedules.loading")
      : t("schedules.upcomingCount", { count: totalUpcomingCount });
  const nextRunFormatter = new Intl.DateTimeFormat(lang, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden" data-testid="schedules-page">
      <PageHeader
        icon={<Calendar className="size-4 text-[var(--fg3)]" />}
        title={t("nav.schedules")}
        meta={headerMeta}
      />
      <div className="min-h-0 flex-1 overflow-y-auto px-[var(--s4u)] py-[var(--s3u)] sm:px-[var(--s6u)] sm:py-[var(--s5u)]">
        <div className="mx-auto flex max-w-7xl flex-col gap-[var(--s6u)]">
          <section className="flex flex-col gap-[var(--s2_5u)]">
            {upcomingQuery.isError ? (
              <div
                role="alert"
                data-testid="schedules-error"
                className="flex flex-wrap items-center justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border border-destructive/40 bg-destructive/5 px-[var(--s4u)] py-[var(--s3_5u)] text-[length:var(--t-body)]"
              >
                <div className="flex min-w-0 items-start gap-[var(--s2_5u)]">
                  <AlertCircle className="mt-[var(--s0_5u)] size-4 shrink-0 text-destructive" />
                  <div className="min-w-0">
                    <p className="font-medium text-foreground">
                      {t("schedules.loadUpcomingFailed")}
                    </p>
                    {upcomingQuery.error instanceof Error && upcomingQuery.error.message ? (
                      <p className="mt-[var(--s0_5u)] truncate text-[length:var(--t-2xs)] text-muted-foreground">
                        {upcomingQuery.error.message}
                      </p>
                    ) : null}
                  </div>
                </div>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  data-testid="schedules-retry"
                  disabled={upcomingQuery.isFetching}
                  onClick={() => void upcomingQuery.refetch()}
                >
                  <RefreshCw className="size-3.5" />
                  {t("update.retry")}
                </Button>
              </div>
            ) : null}
            {calendarQuery.isError ? (
              <div
                role="alert"
                data-testid="schedules-bot-error"
                className="flex flex-wrap items-center justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border border-destructive/40 bg-destructive/5 px-[var(--s4u)] py-[var(--s3_5u)] text-[length:var(--t-body)]"
              >
                <div className="flex min-w-0 items-start gap-[var(--s2_5u)]">
                  <AlertCircle className="mt-[var(--s0_5u)] size-4 shrink-0 text-destructive" />
                  <div className="min-w-0">
                    <p className="font-medium text-foreground">
                      {t("schedules.loadBotCalendarFailed")}
                    </p>
                    {calendarQuery.error instanceof Error && calendarQuery.error.message ? (
                      <p className="mt-[var(--s0_5u)] truncate text-[length:var(--t-2xs)] text-muted-foreground">
                        {calendarQuery.error.message}
                      </p>
                    ) : null}
                  </div>
                </div>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  data-testid="schedules-bot-retry"
                  disabled={calendarQuery.isFetching}
                  onClick={() => void calendarQuery.refetch()}
                >
                  <RefreshCw className="size-3.5" />
                  {t("update.retry")}
                </Button>
              </div>
            ) : null}
            {allLoading ? (
              <p className="text-[length:var(--t-body)] text-muted-foreground">
                {t("schedules.loading")}
              </p>
            ) : !bothFailed ? (
              <>
                {anyLoading ? (
                  <p
                    data-testid="schedules-partial-loading"
                    className="text-[length:var(--t-2xs)] text-muted-foreground"
                  >
                    {t("schedules.loading")}
                  </p>
                ) : null}
                <ScheduleCalendar
                  runs={upcoming}
                  botOccurrences={botOccurrences}
                  botUpcoming={botUpcoming}
                  projects={projectById}
                >
                  {bothSucceeded ? (
                    <EmptyState
                      icon={<Calendar className="size-5" />}
                      title={t("schedules.emptyTitle")}
                    >
                      {t("schedules.emptyBody")}
                    </EmptyState>
                  ) : null}
                </ScheduleCalendar>
              </>
            ) : null}
          </section>

          {botRoutines.length > 0 && (
            <section
              className="flex flex-col gap-[var(--s2_5u)]"
              data-testid="schedules-bot-routines"
            >
              <SectionLabel>{t("schedules.botRoutines")}</SectionLabel>
              <div className="grid gap-[var(--s2u)] sm:grid-cols-2">
                {botRoutines.map((routine) => (
                  <Link
                    key={`${routine.botId}:${routine.routineId}`}
                    to="/bots/$botId"
                    params={{ botId: routine.botId }}
                    data-testid={`schedules-bot-routine-${routine.routineId}`}
                    className="flex min-h-11 items-center gap-[var(--s2_5u)] rounded-[var(--r-lg)] border border-border bg-card px-[var(--s3_5u)] py-[var(--s2_5u)] text-[length:var(--t-body)] transition-colors hover:bg-accent/50"
                  >
                    <Bot className="size-4 shrink-0 text-muted-foreground" />
                    <div className="min-w-0 flex-1">
                      <p className="truncate font-medium">{routine.title}</p>
                      <p className="truncate text-[length:var(--t-2xs)] text-muted-foreground">
                        {routine.botName}
                        {routine.scheduleSummary ? ` · ${routine.scheduleSummary}` : ""}
                        {routine.paused ? ` · ${t("schedules.status.paused")}` : ""}
                      </p>
                      <p className="truncate text-[length:var(--t-2xs)] text-muted-foreground">
                        {routine.nextRunAtMs !== null
                          ? t("schedules.nextRun", {
                              time: nextRunFormatter.format(new Date(routine.nextRunAtMs)),
                            })
                          : t("schedules.noNextRun")}
                      </p>
                    </div>
                  </Link>
                ))}
              </div>
            </section>
          )}

          {projects.length > 0 && (
            <section className="flex flex-col gap-[var(--s2_5u)]">
              <SectionLabel>{t("schedules.projectAutomations")}</SectionLabel>
              <div className="grid gap-[var(--s2u)] sm:grid-cols-2">
                {projects.map((project) => (
                  <Link
                    key={project.id}
                    to="/projects/$projectId/automations"
                    params={{ projectId: project.id }}
                    className="flex items-center gap-[var(--s2_5u)] rounded-[var(--r-lg)] border border-border bg-card px-[var(--s3_5u)] py-[var(--s2_5u)] text-[length:var(--t-body)] transition-colors hover:bg-accent/50"
                  >
                    <ProjectTile project={project} className="size-5 text-[length:var(--t-2xs)]" />
                    <span className="min-w-0 flex-1 truncate font-medium">{project.name}</span>
                    <FolderKanban className="size-3.5 shrink-0 text-muted-foreground" />
                  </Link>
                ))}
              </div>
            </section>
          )}
        </div>
      </div>
    </div>
  );
}
