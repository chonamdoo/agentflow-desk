import type { AutonomyLevel } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { ChevronLeft, Play, Save, Workflow } from "lucide-react";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { AutomationForm } from "@/components/automations/automation-form";
import {
  type AutomationDraft,
  blankDraft,
  draftFromSession,
  draftFromTemplate,
  draftProblems,
  toCreateRequest,
} from "@/components/automations/draft";
import { ToggleSwitch } from "@/components/automations/form-bits";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { ApiRequestError, useClient } from "@/lib/api";
import { automationKeys, runResultText, useAutomationTemplates } from "@/lib/automations";
import { localTimezone } from "@/lib/cron";
import { useI18n } from "@/lib/i18n";
import { useProject, useSnapshotData } from "@/lib/queries";
import { useViewport } from "@/lib/viewport";
import { PageHeader } from "./page-header";

/**
 * New automation (§10): one editor for name, target, schedule, prompt, agent and permissions,
 * blank or prefilled from a template or from a session ("Make an automation…"). Saved off unless
 * switched on here; "Save and run now" also starts a run in this project.
 */
export function NewAutomationPage({
  projectId,
  templateId,
  sessionId,
}: {
  projectId: string;
  templateId?: string;
  /** Prefill from this session: its opening message, agent and permissions. */
  sessionId?: string;
}) {
  const { t } = useI18n();
  const { phone } = useViewport();
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const project = useProject(projectId);
  const defaultAutonomy = useSnapshotData<AutonomyLevel>(
    (s) => s.settings.autonomy.default,
    "auto",
  );
  const templates = useAutomationTemplates();
  const template = templateId ? templates.data?.find((t) => t.id === templateId) : undefined;
  // Read once, fresh: the draft is built from the transcript as it is now.
  const source = useQuery({
    queryKey: ["automation-from-session", sessionId],
    queryFn: () => client.getSessionSnapshot(sessionId ?? ""),
    enabled: Boolean(sessionId),
    retry: false,
    staleTime: 0,
    gcTime: 0,
  });
  const fromSession = source.data?.session;
  const [draft, setDraft] = useState<AutomationDraft | null>(
    templateId || sessionId ? null : blankDraft(defaultAutonomy),
  );
  const [enabled, setEnabled] = useState(false);
  const [precheckError, setPrecheckError] = useState<string | null>(null);
  const handleDraftChange = (next: AutomationDraft) => {
    setPrecheckError(null);
    setDraft(next);
  };
  useEffect(() => {
    if (draft) return;
    if (sessionId) {
      if (source.data) setDraft(draftFromSession(source.data.session, source.data.items));
      else if (source.error) {
        toast.error(t("automations.new.sessionFailed"), { description: source.error.message });
        setDraft(blankDraft(defaultAutonomy));
      }
      return;
    }
    if (templateId && template) setDraft(draftFromTemplate(template, defaultAutonomy));
    else if (templateId && templates.isSuccess) setDraft(blankDraft(defaultAutonomy));
  }, [
    sessionId,
    source.data,
    source.error,
    templateId,
    template,
    templates.isSuccess,
    draft,
    defaultAutonomy,
    t,
  ]);

  const create = useMutation({
    mutationFn: async (v: { draft: AutomationDraft; run: boolean }) => {
      const hasProjectTz = Boolean(project?.timezone?.trim());
      const resolvedTz = project?.timezone?.trim() || localTimezone();
      const draftToSave =
        !hasProjectTz &&
        v.draft.trigger.type === "cron" &&
        v.draft.trigger.timezoneRule === "local" &&
        !v.draft.trigger.timezone?.trim()
          ? { ...v.draft, trigger: { ...v.draft.trigger, timezone: resolvedTz } }
          : v.draft;
      const req = toCreateRequest(draftToSave, projectId, enabled);
      await client.automations.validateArgs({
        ...(req as Record<string, unknown>),
        ...(req.guards?.quietHours ? { quietHours: req.guards.quietHours } : {}),
      });
      const item = await client.automations.create(req);
      let run: Awaited<ReturnType<typeof client.automations.run>> | Error | null = null;
      if (v.run) {
        try {
          await client.automations.validateArgs({
            projectId,
            trigger: item.automation.trigger,
          });
          run = await client.automations.run(item.automation.id, { projectId });
        } catch (e) {
          run = e instanceof Error ? e : new Error(String(e));
        }
      }
      return { item, run };
    },
    onSuccess: ({ item, run }) => {
      setPrecheckError(null);
      void queryClient.invalidateQueries({ queryKey: automationKeys.all });
      toast.success(
        t(item.automation.enabled ? "automations.new.savedOn" : "automations.new.savedOff", {
          name: item.automation.name,
        }),
      );
      if (run instanceof Error)
        toast.error(t("automations.new.runFailed"), { description: run.message });
      else if (run?.status === "conflict") {
        toast.warning(t("automations.new.conflict"), {
          description: t("automations.new.conflictHint"),
        });
      } else if (run) toast.success(runResultText(run));
      void navigate({
        to: "/projects/$projectId/automations/$automationId",
        params: { projectId, automationId: item.automation.id },
        replace: true,
      });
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

  if (!project) return null;
  const hasProjectTimezone = Boolean(project.timezone?.trim());
  const tz = project.timezone?.trim() || localTimezone();
  const problems = draft ? draftProblems(draft, tz) : [t("automations.problem.loading")];
  const submit = (run: boolean) => draft && create.mutate({ draft, run });

  const primaryAction = (
    <Button
      size="sm"
      variant="action"
      className="btn action sm shrink-0 whitespace-nowrap max-sm:min-h-11"
      disabled={problems.length > 0 || create.isPending}
      title={problems.join(" ")}
      onClick={() => submit(false)}
    >
      <Save /> {t(create.isPending ? "automations.new.saving" : "automations.new.save")}
    </Button>
  );
  const secondaryActions = (
    <>
      <span className="mr-2 flex items-center gap-2 t-2xs ink3">
        <ToggleSwitch
          checked={enabled}
          onCheckedChange={setEnabled}
          aria-label={t("automations.new.startEnabled")}
        />
        {t(enabled ? "automations.new.startsOn" : "automations.new.startsOff")}
      </span>
      <Button
        size="sm"
        variant="outline"
        className="btn sm shrink-0 whitespace-nowrap"
        disabled={problems.length > 0 || create.isPending}
        onClick={() => submit(true)}
      >
        <Play /> {t("automations.new.saveAndRun")}
      </Button>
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
            <span className="min-w-0 truncate">
              {template
                ? t("automations.new.from", { name: template.name })
                : fromSession
                  ? t("automations.new.from", { name: fromSession.title ?? fromSession.purpose })
                  : t("automations.new.title")}
            </span>
          </span>
        }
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
          data-testid="automation-new-mobile-actions"
          className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-line bg-[var(--paper)] px-3 py-1.5 sm:px-6"
        >
          {secondaryActions}
        </div>
      )}
      <div className="min-h-0 flex-1 overflow-y-auto scroll-pb-14 scroll-thin">
        <div className="mx-auto w-full max-w-230 space-y-3 px-6 pt-6 pb-[var(--s8u)]">
          {draft ? (
            <>
              <AutomationForm
                draft={draft}
                onChange={handleDraftChange}
                projectTimezone={tz}
                projectTimezoneUnset={!hasProjectTimezone}
                defaultAutonomy={defaultAutonomy}
                docKey={`new:${sessionId ? `session:${sessionId}` : (templateId ?? "blank")}`}
                defaultWorkKey="automation:<name>"
              />
              {create.isPending && (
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
              {problems.length > 0 && (
                <p className="text-2xs text-muted-foreground" data-testid="draft-problems">
                  {t("automations.new.toSave", { problems: problems.join(" ") })}
                </p>
              )}
            </>
          ) : (
            <Skeleton className="h-96 rounded-xl" />
          )}
        </div>
      </div>
    </>
  );
}
