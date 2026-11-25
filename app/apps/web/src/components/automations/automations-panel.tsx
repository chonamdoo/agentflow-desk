import type { AutomationTrigger } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { AlertTriangle, Plus, RefreshCw, Sparkles, Workflow } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { EmptyState } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { automationKeys, useAutomations, useProjectAutomationSettings } from "@/lib/automations";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { AutomationRow, triggerIcon } from "./automation-row";
import { ToggleSwitch } from "./form-bits";
import { TRIGGER_TYPE_LABEL } from "./meta";
import { RunConflictCard } from "./run-conflict";
import { useAutomationActions } from "./use-automation-actions";

const TRIGGER_FILTERS: { id: AutomationTrigger["type"] | "all"; label: string }[] = [
  { id: "all", label: "All triggers" },
  { id: "cron", label: TRIGGER_TYPE_LABEL.cron },
  { id: "event", label: TRIGGER_TYPE_LABEL.event },
  { id: "manual", label: TRIGGER_TYPE_LABEL.manual },
];

export function AutomationSwitches({ projectId }: { projectId: string }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const globalOn = useSnapshotData((s) => s.settings.automations.enabled, false);
  const settings = useProjectAutomationSettings(projectId);
  const projectOn = settings.data?.enabled ?? true;
  const refresh = () => void queryClient.invalidateQueries({ queryKey: automationKeys.all });
  const setGlobal = useMutation({
    mutationFn: (enabled: boolean) => client.updateSettings({ automations: { enabled } }),
    onSuccess: (_d, on) => toast.success(on ? "Automations on" : "All automations paused"),
  });
  const setProject = useMutation({
    mutationFn: (enabled: boolean) => client.automations.setProjectEnabled(projectId, enabled),
    onSuccess: refresh,
  });
  const reload = useMutation({
    mutationFn: () => client.automations.reload(),
    onSuccess: (res) => {
      toast.success("Automation files re-read", {
        description: res.errors.length ? `${res.errors.length} file(s) have errors` : undefined,
      });
      refresh();
    },
  });
  return (
    <div
      className="card flex flex-wrap items-center gap-x-5 gap-y-2.5 rounded-[var(--r-lg)] px-4 py-3 t-2xs"
      data-testid="automation-switches"
    >
      <div className="flex items-center gap-2.5">
        <span className="ink2">All projects</span>
        <ToggleSwitch
          checked={globalOn}
          onCheckedChange={(v) => setGlobal.mutate(v)}
          aria-label="Automations on globally"
        />
      </div>
      <div className={cn("flex items-center gap-2.5", !globalOn && "opacity-55")}>
        <span className="ink2">This project</span>
        <ToggleSwitch
          checked={projectOn}
          onCheckedChange={(v) => setProject.mutate(v)}
          aria-label="Automations on for this project"
        />
      </div>
      {(!globalOn || !projectOn) && (
        <span className="t-3xs text-[var(--refusal)]" data-tone="refusal">
          {!globalOn
            ? "Global switch off — no automations will fire"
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
        <RefreshCw className={cn(reload.isPending && "animate-spin")} /> Reload files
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
  const { data, isLoading } = useAutomations(projectId);
  const actions = useAutomationActions(projectId);
  const [triggerFilter, setTriggerFilter] = useState<AutomationTrigger["type"] | "all">("all");
  const starter = useMutation({
    mutationFn: () => client.automations.starterSet(projectId, false),
    onSuccess: () => void queryClient.invalidateQueries({ queryKey: automationKeys.all }),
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
      {!isLoading && items.length === 0 ? (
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
                  onClick={() => starter.mutate()}
                  disabled={starter.isPending}
                >
                  <Sparkles /> Add the starter set
                </Button>
                <Button size="sm" variant="outline" className="btn sm" asChild>
                  <Link
                    to="/projects/$projectId/automations"
                    params={{ projectId }}
                    search={{ tab: "templates" }}
                  >
                    Browse templates
                  </Link>
                </Button>
              </div>
            }
          >
            Scheduled audits, dependency updates, triage and more. Everything starts off.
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
        <div
          key={e.path}
          className="card flex items-start gap-2.5 p-4 t-2xs shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--failed)_28%,transparent)]"
        >
          <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-[var(--failed)]" />
          <span className="min-w-0">
            <code className="font-mono font-semibold text-[var(--failed)]">{e.path}</code>
            <span className="mt-1 block ink3">{e.message}</span>
          </span>
        </div>
      ))}
    </div>
  );
}
