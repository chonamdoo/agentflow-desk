import type { AutomationTrigger } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Plus, RefreshCw, Sparkles, Workflow } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { EmptyState } from "@/components/common/bits";
import { listQueryFailed, QueryErrorAlert } from "@/components/common/query-error-alert";
import { NaraNote } from "@/components/nara";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { automationKeys, useAutomations, useProjectAutomationSettings } from "@/lib/automations";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { AutomationRow, triggerIcon } from "./automation-row";
import { ToggleSwitch } from "./form-bits";
import { TRIGGER_TYPE_LABEL } from "./meta";
import { RunConflictCard } from "./run-conflict";
import { formatStarterSetToast } from "./templates-gallery";
import { useAutomationActions } from "./use-automation-actions";

const TRIGGER_FILTERS: { id: AutomationTrigger["type"] | "all"; label: string }[] = [
  { id: "all", label: "All triggers" },
  { id: "cron", label: TRIGGER_TYPE_LABEL.cron },
  { id: "event", label: TRIGGER_TYPE_LABEL.event },
  { id: "manual", label: TRIGGER_TYPE_LABEL.manual },
];

export function AutomationSwitches({ projectId }: { projectId: string }) {
  const { lang: language } = useI18n();
  const isKo = language === "ko";
  const client = useClient();
  const queryClient = useQueryClient();
  const globalOn = useSnapshotData((s) => s.settings.automations.enabled, false);
  const settings = useProjectAutomationSettings(projectId);
  const projectOn = settings.data?.enabled ?? true;
  const refresh = () => void queryClient.invalidateQueries({ queryKey: automationKeys.all });
  const setGlobal = useMutation({
    mutationFn: (enabled: boolean) => client.updateSettings({ automations: { enabled } }),
    onSuccess: (_d, on) =>
      toast.success(
        isKo
          ? on
            ? "전체 자동화가 켜졌습니다"
            : "전체 자동화가 멈췄습니다"
          : on
            ? "Automations on"
            : "All automations paused",
      ),
  });
  const setProject = useMutation({
    mutationFn: (enabled: boolean) => client.automations.setProjectEnabled(projectId, enabled),
    onSuccess: refresh,
  });
  const reload = useMutation({
    mutationFn: () => client.automations.reload(),
    onSuccess: (res) => {
      toast.success(isKo ? "자동화 파일을 다시 읽었습니다" : "Automation files re-read", {
        description: res.errors.length ? `${res.errors.length} file(s) have errors` : undefined,
      });
      refresh();
    },
  });
  return (
    <div
      className="flex flex-wrap items-center gap-x-5 gap-y-2.5 rounded-[var(--r-lg)] bg-[var(--card)] px-4 py-3 t-2xs shadow-[var(--lift-1)]"
      data-testid="automation-switches"
    >
      <div className="flex items-center gap-2.5">
        <span className="ink2">{isKo ? "전체 프로젝트" : "All projects"}</span>
        <ToggleSwitch
          checked={globalOn}
          onCheckedChange={(v) => setGlobal.mutate(v)}
          aria-label="Automations on globally"
        />
      </div>
      <div className={cn("flex items-center gap-2.5", !globalOn && "opacity-55")}>
        <span className="ink2">{isKo ? "이 프로젝트" : "This project"}</span>
        <ToggleSwitch
          checked={projectOn}
          onCheckedChange={(v) => setProject.mutate(v)}
          aria-label="Automations on for this project"
        />
      </div>
      {(!globalOn || !projectOn) && (
        <span className="t-3xs text-[var(--refusal)]" data-tone="refusal">
          {!globalOn
            ? isKo
              ? "전체 스위치가 꺼져 있어 자동화가 실행되지 않습니다"
              : "Global switch off — no automations will fire"
            : isKo
              ? "이 프로젝트 자동화가 멈춰 있습니다"
              : "Project switch off — this project is paused"}
        </span>
      )}
      <Button
        size="sm"
        variant="outline"
        className="btn sm ml-auto"
        onClick={() => reload.mutate()}
        disabled={reload.isPending}
      >
        <RefreshCw className={cn(reload.isPending && "animate-spin")} />{" "}
        {isKo ? "파일 다시 읽기" : "Reload files"}
      </Button>
    </div>
  );
}

export function AutomationsPanel({
  projectId,
  compact = false,
}: {
  projectId: string;
  compact?: boolean;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const globalOn = useSnapshotData((s) => s.settings.automations.enabled, false);
  const projectSettings = useProjectAutomationSettings(projectId);
  const projectOn = projectSettings.data?.enabled ?? true;
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const automationsQuery = useAutomations(projectId);
  const { data } = automationsQuery;
  const loadFailed = listQueryFailed(automationsQuery);
  const actions = useAutomationActions(projectId);
  const [triggerFilter, setTriggerFilter] = useState<AutomationTrigger["type"] | "all">("all");
  const starter = useMutation({
    mutationFn: () => {
      const existingKnown = data !== undefined;
      const existingIds = new Set(
        (data?.automations ?? [])
          .filter((item) => item.automation.target.type === "project")
          .map((item) => item.automation.id),
      );
      return client.automations
        .starterSet(projectId, false)
        .then((res) => ({ automations: res.automations, existingIds, existingKnown }));
    },
    onSuccess: ({ automations, existingIds, existingKnown }) => {
      void queryClient.invalidateQueries({ queryKey: automationKeys.all });
      toast.success(formatStarterSetToast(automations, existingIds, existingKnown, isKo));
    },
    onError: (e) =>
      toast.error(isKo ? "기본 묶음을 추가하지 못했어요" : "Couldn't add the starter set", {
        description: e.message,
      }),
  });
  const items = data?.automations ?? [];
  const sorted = [...items].sort(
    (a, b) =>
      Number(b.states[0]?.enabled ?? false) - Number(a.states[0]?.enabled ?? false) ||
      a.automation.name.localeCompare(b.automation.name),
  );
  const visible =
    triggerFilter === "all"
      ? sorted
      : sorted.filter((item) => item.automation.trigger.type === triggerFilter);

  return (
    <div className="space-y-3.5">
      {!compact && <AutomationSwitches projectId={projectId} />}
      {!compact && items.length > 0 && (
        <fieldset
          className="flex flex-wrap items-center gap-2"
          aria-label="Filter by trigger type"
          data-testid="trigger-type-filters"
        >
          {TRIGGER_FILTERS.map((f) => {
            const Icon = f.id === "all" ? null : triggerIcon[f.id];
            return (
              <button
                key={f.id}
                type="button"
                aria-pressed={triggerFilter === f.id}
                onClick={() => setTriggerFilter(f.id)}
                className="chip"
              >
                {Icon && <Icon className="size-3.5" />}
                <span>{f.label}</span>
              </button>
            );
          })}
        </fieldset>
      )}
      {actions.conflict && (
        <RunConflictCard
          conflict={actions.conflict}
          projectId={projectId}
          onClose={() => actions.setConflict(null)}
        />
      )}
      {loadFailed && (
        <QueryErrorAlert
          testId="automations-error"
          title={t("automations.loadError")}
          hint={t("automations.loadErrorHint")}
          retryLabel={t("automations.retryList")}
          retrying={automationsQuery.isFetching}
          onRetry={() => void automationsQuery.refetch()}
        />
      )}
      {items.length === 0 && loadFailed ? null : automationsQuery.isPending ? (
        <p role="status" className="px-4 py-8 text-center t-2xs ink3">
          {t("automations.loading")}
        </p>
      ) : items.length === 0 ? (
        <div className="card">
          <EmptyState
            icon={<Workflow />}
            title="No automations yet"
            className="py-14"
            action={
              <div className="flex flex-wrap justify-center gap-2">
                <Button size="sm" variant="action" className="btn action sm" asChild>
                  <Link to="/projects/$projectId/automations/new" params={{ projectId }}>
                    <Plus /> New automation
                  </Link>
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  className="btn sm"
                  data-testid="panel-add-starter-set-btn"
                  onClick={() => starter.mutate()}
                  disabled={starter.isPending}
                >
                  <Sparkles /> {isKo ? "기본 묶음 추가" : "Add the starter set"}
                </Button>
                <Button size="sm" variant="outline" className="btn sm" asChild>
                  <Link
                    to="/projects/$projectId/automations"
                    params={{ projectId }}
                    search={{ tab: "templates" }}
                  >
                    {isKo ? "템플릿 둘러보기" : "Browse templates"}
                  </Link>
                </Button>
              </div>
            }
          >
            {isKo
              ? "예약 점검, 의존성 업데이트, 분류 등을 꺼진 상태로 추가해요."
              : "Scheduled audits, dependency updates, triage and more. Everything starts off."}
          </EmptyState>
        </div>
      ) : (
        <div className="lst" data-testid="automations-list">
          {visible.length === 0 ? (
            <p className="px-4 py-8 text-center t-2xs ink3">No automations match this trigger.</p>
          ) : (
            visible.map((item) => (
              <AutomationRow
                key={item.automation.id}
                item={item}
                projectId={projectId}
                actions={actions}
                compact={compact}
                globalEnabled={globalOn}
                projectEnabled={projectOn}
              />
            ))
          )}
        </div>
      )}
      {data?.errors.map((e) => (
        <NaraNote
          key={e.path}
          tone="failed"
          title={t("automations.loadError")}
          reason={`${e.path}: ${e.message}`}
        />
      ))}
    </div>
  );
}
