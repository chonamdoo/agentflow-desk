import type { Automation, AutonomyLevel } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ChevronLeft, Save, Workflow } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { AutomationForm } from "@/components/automations/automation-form";
import { DetailActions, OriginBadges } from "@/components/automations/detail-actions";
import {
  type AutomationDraft,
  draftFromAutomation,
  draftProblems,
  isCronTriggerUnchanged,
  toUpdateRequest,
} from "@/components/automations/draft";
import { ExportMenu } from "@/components/automations/export-menu";
import { describeTrigger } from "@/components/automations/meta";
import { RunConflictCard } from "@/components/automations/run-conflict";
import { RunsTable } from "@/components/automations/runs-table";
import { ScheduleCard } from "@/components/automations/schedule-card";
import { useAutomationActions } from "@/components/automations/use-automation-actions";
import { SectionLabel } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { ApiRequestError, useClient } from "@/lib/api";
import { automationKeys, useAutomation } from "@/lib/automations";
import { localTimezone } from "@/lib/cron";
import { useI18n } from "@/lib/i18n";
import { useProject, useSnapshotData } from "@/lib/queries";
import { useViewport } from "@/lib/viewport";
import { PageHeader } from "./page-header";

export function serializeAutomationDraft(draft: AutomationDraft): string {
  return JSON.stringify(draft);
}

function loadAutomation(automation: Automation) {
  const draft = draftFromAutomation(automation);
  return {
    draft,
    loaded: {
      id: automation.id,
      updatedAt: automation.updatedAt,
      text: serializeAutomationDraft(draft),
    },
  };
}

/**
 * Automation detail (§10): the same editor as New automation, always editable for automations
 * stored in CodeDen; file-based ones are read-only with "Duplicate to edit". Export, duplicate
 * and delete, the schedule and recent runs.
 */
export function AutomationPage({
  projectId,
  automationId,
}: {
  projectId: string;
  automationId: string;
}) {
  const { t } = useI18n();
  const { phone } = useViewport();
  const client = useClient();
  const queryClient = useQueryClient();
  const project = useProject(projectId);
  const defaultAutonomy = useSnapshotData<AutonomyLevel>(
    (s) => s.settings.autonomy.default,
    "auto",
  );
  const { data: item, isLoading, error } = useAutomation(automationId);
  const actions = useAutomationActions(projectId);
  const [draft, setDraft] = useState<AutomationDraft | null>(null);
  const [precheckError, setPrecheckError] = useState<string | null>(null);
  const handleDraftChange = (next: AutomationDraft) => {
    setPrecheckError(null);
    setDraft(next);
  };
  const loadedRef = useRef<ReturnType<typeof loadAutomation>["loaded"] | null>(null);
  useEffect(() => {
    if (!item) return;
    const loaded = loadedRef.current;
    if (loaded?.id === automationId) {
      if (item.automation.updatedAt <= loaded.updatedAt) return;
      if (draft && serializeAutomationDraft(draft) !== loaded.text) return;
    }
    const next = loadAutomation(item.automation);
    loadedRef.current = next.loaded;
    setDraft(next.draft);
  }, [item, automationId, draft]);
  const revert = (automation: Automation) => {
    const next = loadAutomation(automation);
    loadedRef.current = next.loaded;
    setDraft(next.draft);
  };

  const save = useMutation({
    mutationFn: async (d: AutomationDraft) => {
      const hasProjectTz = Boolean(project?.timezone?.trim());
      const resolvedTz = project?.timezone?.trim() || localTimezone();
      const baselineTrigger = item?.automation.trigger;
      const draftToSave =
        !hasProjectTz &&
        d.trigger.type === "cron" &&
        d.trigger.timezoneRule === "local" &&
        !d.trigger.timezone?.trim() &&
        !isCronTriggerUnchanged(d.trigger, baselineTrigger)
          ? { ...d, trigger: { ...d.trigger, timezone: resolvedTz } }
          : d;
      const req = toUpdateRequest(draftToSave, projectId);
      await client.automations.validateArgs({
        ...(req as Record<string, unknown>),
        ...(req.guards?.quietHours ? { quietHours: req.guards.quietHours } : {}),
      });
      return client.automations.update(automationId, req);
    },
    onSuccess: (saved, sent) => {
      setPrecheckError(null);
      const next = loadAutomation(saved.automation);
      loadedRef.current = next.loaded;
      setDraft((current) =>
        current && serializeAutomationDraft(current) !== serializeAutomationDraft(sent)
          ? current
          : next.draft,
      );
      toast.success("Automation saved");
      void queryClient.invalidateQueries({ queryKey: automationKeys.all });
    },
    onError: (e) => {
      if (e instanceof ApiRequestError && e.code === "invalid_datetime") {
        setPrecheckError(t("automations.precheck.invalid"));
      } else {
        setPrecheckError(e.message);
      }
      toast.error(t("automations.new.saveFailed"), { description: e.message });
    },
  });

  const savedAutomation = item?.automation;
  const savedDraftSnapshot = useMemo(
    () => (savedAutomation ? serializeAutomationDraft(draftFromAutomation(savedAutomation)) : null),
    [savedAutomation],
  );
  const currentDraftSnapshot = useMemo(
    () => (draft ? serializeAutomationDraft(draft) : null),
    [draft],
  );

  if (error) {
    return <div className="p-8 text-sm text-muted-foreground">{error.message}</div>;
  }
  if (isLoading || !item || !draft || !project) {
    return <Skeleton className="m-6 h-64 rounded-xl" />;
  }
  const a = item.automation;
  const readOnly = item.readOnly;
  const hasProjectTimezone = Boolean(project.timezone?.trim());
  const tz = project.timezone?.trim() || localTimezone();
  const dirty = savedDraftSnapshot !== currentDraftSnapshot;
  const problems = draftProblems(draft, tz, a.trigger);

  const primaryAction = !readOnly ? (
    <Button
      size="sm"
      variant="action"
      className="btn action sm shrink-0 whitespace-nowrap max-sm:min-h-11"
      disabled={!dirty || problems.length > 0 || save.isPending}
      title={problems.join(" ")}
      onClick={() => save.mutate(draft)}
    >
      <Save /> {t(save.isPending ? "automations.new.saving" : "automations.new.save")}
    </Button>
  ) : null;
  const secondaryActions = (
    <>
      <DetailActions item={item} projectId={projectId} />
      <ExportMenu automationId={a.id} />
      {!readOnly && dirty && (
        <Button size="sm" variant="ghost" className="btn ghost sm" onClick={() => revert(a)}>
          Revert
        </Button>
      )}
    </>
  );

  return (
    <>
      <PageHeader
        icon={<Workflow />}
        title={
          <span className="flex min-w-0 items-center gap-1.5">
            <Link
              to="/projects/$projectId/automations"
              params={{ projectId }}
              className="flex min-w-0 shrink items-center text-muted-foreground hover:text-foreground"
            >
              <ChevronLeft className="size-4 shrink-0" />
              <span className="truncate">{project.name}</span>
            </Link>
            <span className="shrink-0 text-muted-foreground">/</span>
            <span className="min-w-0 truncate">{a.name}</span>
            {!phone && <OriginBadges item={item} />}
          </span>
        }
        meta={`${describeTrigger(a.trigger)} · ${t(`automations.action.${a.action.type}`)}`}
        actions={
          phone ? (
            primaryAction
          ) : (
            <>
              {secondaryActions}
              {primaryAction}
            </>
          )
        }
      />
      {phone && (
        <div
          data-testid="automation-mobile-actions"
          className="flex shrink-0 flex-wrap items-center gap-2 border-b border-line bg-[var(--paper)] px-3 py-1.5 sm:px-6"
        >
          <OriginBadges item={item} />
          {secondaryActions}
        </div>
      )}
      <div className="min-h-0 flex-1 overflow-y-auto scroll-pb-14 scroll-thin">
        <div className="mx-auto grid w-full max-w-280 gap-6 px-6 pt-6 pb-[var(--s8u)] lg:grid-cols-[minmax(0,1fr)_320px]">
          <div className="min-w-0 space-y-3">
            {readOnly && (
              <p className="card rounded-[var(--r-lg)] px-3.5 py-2.5 t-2xs ink3">
                This automation comes from{" "}
                <code className="font-mono text-fg">{item.path ?? "a built-in template"}</code>.
                Edit the file, or use <span className="font-medium text-fg">Duplicate to edit</span>{" "}
                for a copy you can change here.
              </p>
            )}
            {a.createdBy === "pm" && (
              <p className="card rounded-[var(--r-lg)] border-[color-mix(in_oklch,var(--ember)_28%,var(--line))] bg-[color-mix(in_oklch,var(--ember)_6%,var(--s1))] px-3.5 py-2.5 t-2xs ink3">
                Created by the PM. It stays off until you switch it on; check the prompt and
                permissions first.
              </p>
            )}
            <AutomationForm
              draft={draft}
              onChange={handleDraftChange}
              disabled={readOnly}
              projectTimezone={tz}
              projectTimezoneUnset={!hasProjectTimezone}
              defaultAutonomy={defaultAutonomy}
              docKey={a.id}
              defaultWorkKey={`automation:${a.templateId ?? "name"}`}
              showTimezoneRule
            />
            {save.isPending && (
              <p className="text-2xs text-muted-foreground" role="status">
                {t("automations.precheck.pending")}
              </p>
            )}
            {precheckError && (
              <p
                className="text-2xs text-[var(--failed)]"
                role="alert"
                data-testid="automation-precheck-error"
              >
                {precheckError}
              </p>
            )}
          </div>
          <aside className="space-y-4">
            <ScheduleCard item={item} projectId={projectId} actions={actions} />
            {actions.conflict && (
              <RunConflictCard
                conflict={actions.conflict}
                projectId={projectId}
                onClose={() => actions.setConflict(null)}
              />
            )}
            <div>
              <SectionLabel className="mb-2">Recent runs</SectionLabel>
              <RunsTable projectId={projectId} automationId={a.id} limit={20} />
            </div>
          </aside>
        </div>
      </div>
    </>
  );
}
