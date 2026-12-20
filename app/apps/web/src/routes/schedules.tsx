import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { AlertCircle, Calendar, FolderKanban, RefreshCw } from "lucide-react";
import { EmptyState, SectionLabel } from "@/components/common/bits";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { automationKeys } from "@/lib/automations";
import { useI18n } from "@/lib/i18n";
import { useSnapshot } from "@/lib/queries";
import { PageHeader } from "./page-header";
import { ScheduleCalendar } from "./schedule-calendar";

export function SchedulesPage() {
  const client = useClient();
  const { data: snapshot } = useSnapshot();
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const projects = snapshot?.projects ?? [];
  const projectById = new Map(projects.map((p) => [p.id, p]));

  const upcomingQuery = useQuery({
    queryKey: automationKeys.upcoming(),
    queryFn: () => client.automations.upcoming(undefined, 20),
    staleTime: 15_000,
    retry: false,
  });
  const upcoming = upcomingQuery.data ?? [];
  const headerMeta = upcomingQuery.isError
    ? isKo
      ? "일정 불러오기 실패"
      : "Failed to load schedules"
    : upcomingQuery.isLoading
      ? isKo
        ? "일정을 불러오는 중…"
        : "Loading schedules…"
      : isKo
        ? `예정된 실행 ${upcoming.length}건`
        : `${upcoming.length} upcoming runs`;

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
            {upcomingQuery.isLoading ? (
              <p className="text-[length:var(--t-body)] text-muted-foreground">
                {isKo ? "일정을 불러오는 중…" : "Loading schedules…"}
              </p>
            ) : upcomingQuery.isError ? (
              <div
                role="alert"
                data-testid="schedules-error"
                className="flex flex-wrap items-center justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border border-destructive/40 bg-destructive/5 px-[var(--s4u)] py-[var(--s3_5u)] text-[length:var(--t-body)]"
              >
                <div className="flex min-w-0 items-start gap-[var(--s2_5u)]">
                  <AlertCircle className="mt-[var(--s0_5u)] size-4 shrink-0 text-destructive" />
                  <div className="min-w-0">
                    <p className="font-medium text-foreground">
                      {isKo
                        ? "예약 실행 일정을 불러오지 못했습니다"
                        : "Failed to load upcoming schedules"}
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
                  {isKo ? "다시 시도" : "Retry"}
                </Button>
              </div>
            ) : (
              <ScheduleCalendar runs={upcoming} projects={projectById}>
                <EmptyState
                  icon={<Calendar className="size-5" />}
                  title={isKo ? "예정된 자동화 일정이 없습니다" : "No upcoming scheduled runs"}
                >
                  {isKo
                    ? "프로젝트별 자동화에서 반복 일정이나 작업을 설정하면 여기에 표시됩니다."
                    : "Configure recurring automations in any project to see upcoming runs here."}
                </EmptyState>
              </ScheduleCalendar>
            )}
          </section>

          {projects.length > 0 && (
            <section className="flex flex-col gap-[var(--s2_5u)]">
              <SectionLabel>{isKo ? "프로젝트별 자동화" : "Project automations"}</SectionLabel>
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
