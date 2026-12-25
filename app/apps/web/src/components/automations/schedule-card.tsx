import type { AutomationListItem } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import {
  Eraser,
  FileCode2,
  Pause,
  Play,
  RefreshCw,
  SkipForward,
  Trash2,
  Undo2,
} from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { automationKeys, stateIn, switchValue } from "@/lib/automations";
import { formatAt } from "@/lib/cron";
import { until } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { ToggleSwitch } from "./form-bits";
import { SOURCE_LABEL, TRIGGER_TYPE_LABEL } from "./meta";
import type { useAutomationActions } from "./use-automation-actions";

export function ScheduleCard({
  item,
  projectId,
  actions,
}: {
  item: AutomationListItem;
  projectId: string;
  actions: ReturnType<typeof useAutomationActions>;
}) {
  const { lang: language } = useI18n();
  const isKo = language === "ko";
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const globalOn = useSnapshotData((s) => s.settings.automations.enabled, false);
  const hostMode = useSnapshotData((s) => s.hostMode ?? "normal", "normal");
  const bootHold = hostMode === "boot-hold";
  const a = item.automation;
  const state = stateIn(item, projectId);
  const on = switchValue(item, projectId);
  const scheduled = a.trigger.type === "cron";
  const layerBlocked = on && (!globalOn || (state !== null && !state.enabled));
  const why = !on
    ? "Switched off"
    : !globalOn
      ? "Automations are off globally"
      : state && !state.enabled
        ? "Off for this project"
        : state?.paused
          ? "Paused in this project"
          : "On";
  const reload = useMutation({
    mutationFn: () => client.automations.reload(),
    onSuccess: () => {
      toast.success("Re-read automation files");
      void queryClient.invalidateQueries({ queryKey: automationKeys.all });
    },
  });
  const remove = useMutation({
    mutationFn: () => client.automations.remove(a.id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: automationKeys.all });
      toast.success(`${a.name} deleted`);
      void navigate({ to: "/projects/$projectId/automations", params: { projectId } });
    },
    onError: (e) => toast.error("Couldn't delete", { description: e.message }),
  });

  return (
    <div className="card space-y-3 p-4" data-testid="schedule-card">
      <div className="flex items-center gap-2.5">
        <ToggleSwitch
          checked={on}
          onCheckedChange={(enabled) => actions.toggle.mutate({ item, enabled })}
          aria-label={`Enable ${a.name}`}
        />
        <span className="t-ui font-semibold text-fg">{on ? "Enabled" : "Disabled"}</span>
        <span
          className={cn("ml-auto t-3xs", layerBlocked ? "text-[var(--refusal)]" : "ink3")}
          data-tone={layerBlocked ? "refusal" : undefined}
        >
          {why}
        </span>
      </div>
      <dl className="kv border-t border-line pt-3">
        {scheduled && (
          <>
            <dt>Next run</dt>
            <dd className="text-right">
              {state?.nextRunAt ? (
                <span className="tabular-nums" title={formatAt(state.nextRunAt, language)}>
                  {until(state.nextRunAt, language)}
                  {state.skipNextAt === state.nextRunAt && (
                    <span className="text-[var(--refusal)]" data-tone="refusal">
                      {" "}
                      · will skip
                    </span>
                  )}
                </span>
              ) : (
                <span className="ink4">Not scheduled</span>
              )}
            </dd>
          </>
        )}
        <dt>Trigger</dt>
        <dd className="text-right">
          <span className="chip t-3xs py-0.5 px-2" data-trigger-chip={a.trigger.type}>
            {TRIGGER_TYPE_LABEL[a.trigger.type]}
          </span>
        </dd>
        <dt>Source</dt>
        <dd className="text-right">
          {SOURCE_LABEL[a.source]}
          {a.templateId && <span className="ink4"> · {a.templateId}</span>}
        </dd>
        <dt>Work key</dt>
        <dd className="text-right">
          <code className="font-mono text-2xs">{a.workKey ?? `automation:${a.templateId}`}</code>
        </dd>
        <dt>Applies to</dt>
        <dd className="text-right">
          {a.target.type === "project" ? "This project" : "All projects"}
        </dd>
      </dl>
      {item.path && (
        <div className="well px-3 py-2.5 t-2xs">
          <div className="flex items-center gap-1.5 ink3">
            <FileCode2 className="size-3.5" /> Defined in a file; edit it there
          </div>
          <code className="mt-1 block font-mono break-all text-fg">{item.path}</code>
          <Button
            size="xs"
            variant="outline"
            className="btn sm mt-2"
            onClick={() => reload.mutate()}
            disabled={reload.isPending}
          >
            <RefreshCw /> Reload
          </Button>
        </div>
      )}
      <div className="flex flex-wrap gap-1.5 border-t border-line pt-3">
        <Button
          size="sm"
          variant="action"
          className="btn action sm"
          onClick={() => actions.run.mutate({ id: a.id, name: a.name })}
          disabled={actions.run.isPending || a.action.type === "triage" || bootHold}
        >
          <Play /> {isKo ? "지금 실행" : "Run now"}
        </Button>
        {scheduled &&
          state?.enabled &&
          (state.nextRunAt && state.skipNextAt === state.nextRunAt ? (
            <Button
              size="sm"
              variant="outline"
              className="btn sm"
              onClick={() => actions.unskipNext.mutate(a.id)}
              disabled={actions.unskipNext.isPending}
            >
              <Undo2 /> {isKo ? "건너뜀 취소" : "Undo skip"}
            </Button>
          ) : (
            <Button
              size="sm"
              variant="outline"
              className="btn sm"
              onClick={() => actions.skipNext.mutate(a.id)}
              disabled={!state.nextRunAt || actions.skipNext.isPending}
            >
              <SkipForward /> {isKo ? "다음 1회 건너뛰기" : "Skip next"}
            </Button>
          ))}
        {a.target.type === "all_projects" && state?.enabledOverride != null && (
          <Button
            size="sm"
            variant="ghost"
            className="btn ghost sm"
            onClick={() => actions.clearOverride.mutate(a.id)}
            disabled={actions.clearOverride.isPending}
            title="Follow the automation's own switch in this project again"
          >
            <Eraser /> Clear project override
          </Button>
        )}
        {state?.enabled && a.trigger.type !== "manual" && (
          <Button
            size="sm"
            variant="ghost"
            className="btn ghost sm"
            onClick={() => actions.pause.mutate({ id: a.id, paused: !state.paused })}
          >
            {state.paused ? <Play /> : <Pause />} {state.paused ? "Resume" : "Pause"}
          </Button>
        )}
        {a.source === "database" && (
          <Button
            size="sm"
            variant="ghost"
            className="ml-auto text-fg3 hover:text-[var(--failed)]"
            aria-label="Delete automation"
            onClick={() => {
              if (window.confirm(`Delete "${a.name}"? Its run history stays.`)) remove.mutate();
            }}
          >
            <Trash2 />
          </Button>
        )}
      </div>
    </div>
  );
}
