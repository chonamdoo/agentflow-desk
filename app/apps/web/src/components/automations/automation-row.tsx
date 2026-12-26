import type { AutomationListItem } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { Clock, Hand, Pause, Play, Zap } from "lucide-react";
import type { CSSProperties } from "react";
import { StatusDot } from "@/components/common/status-dot";
import { Button } from "@/components/ui/button";
import { stateIn, switchValue } from "@/lib/automations";
import { ago, until } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { OriginBadges } from "./detail-actions";
import { ToggleSwitch } from "./form-bits";
import { describeTrigger, RUN_STATUS, SKIP_REASON, TRIGGER_TYPE_LABEL } from "./meta";
import type { useAutomationActions } from "./use-automation-actions";

export const triggerIcon = { cron: Clock, event: Zap, manual: Hand };

export function AutomationRow({
  item,
  projectId,
  actions,
  compact = false,
  globalEnabled = true,
  projectEnabled = true,
}: {
  item: AutomationListItem;
  projectId: string;
  actions: ReturnType<typeof useAutomationActions>;
  compact?: boolean;
  globalEnabled?: boolean;
  projectEnabled?: boolean;
}) {
  const { lang: language, t } = useI18n();
  const isKo = language === "ko";
  const hostMode = useSnapshotData((s) => s.hostMode ?? "normal", "normal");
  const bootHold = hostMode === "boot-hold";
  const a = item.automation;
  const state = stateIn(item, projectId);
  const on = switchValue(item, projectId);
  const Icon = triggerIcon[a.trigger.type];
  const last = item.lastRun;
  const effectivelyEnabled = Boolean(state?.enabled) && globalEnabled && projectEnabled;
  const layerBlockMessage = !on
    ? null
    : !globalEnabled
      ? "off globally — won't run"
      : !projectEnabled || (state && !state.enabled)
        ? "off for this project — won't run"
        : null;

  return (
    <div
      className="lrow group transition-colors hover:bg-[var(--s2)]/50"
      data-testid="automation-row"
      data-automation={a.id}
      data-trigger-type={a.trigger.type}
    >
      <span
        className={cn(
          "g flex size-6 items-center justify-center rounded-[var(--r-sm)]",
          effectivelyEnabled && "text-[var(--ember)]",
        )}
      >
        <Icon className="size-4" />
      </span>
      <div className="min-w-0">
        <div className="flex flex-wrap items-center gap-2">
          <Link
            to="/projects/$projectId/automations/$automationId"
            params={{ projectId, automationId: a.id }}
            className="truncate t-ui font-semibold text-fg hover:underline"
          >
            {a.name}
          </Link>
          <span className="chip t-3xs py-0.5 px-2" data-trigger-chip={a.trigger.type}>
            {TRIGGER_TYPE_LABEL[a.trigger.type]}
          </span>
          <OriginBadges item={item} />
          {state?.paused && (
            <span
              className="chip t-3xs py-0.5 px-2"
              data-tone="idle"
              style={{ "--tone": "var(--idle)" } as CSSProperties}
            >
              {t("status.afRun.paused")}
            </span>
          )}
          {state?.enabledOverride != null && (
            <span className="chip t-3xs py-0.5 px-2">Project override</span>
          )}
        </div>
        {!compact && a.description && <p className="mt-1 truncate t-2xs ink3">{a.description}</p>}
        <div className="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 t-2xs ink3">
          <span>{describeTrigger(a.trigger)}</span>
          {state?.nextRunAt && (
            <span className="text-fg2">
              · {isKo ? "다음" : "next"} {until(state.nextRunAt, language)}
              {state.skipNextAt === state.nextRunAt && (
                <span className="text-[var(--refusal)]" data-tone="refusal">
                  {" "}
                  {isKo ? "(건너뜀)" : "(skipped)"}
                </span>
              )}
            </span>
          )}
          {layerBlockMessage && (
            <span
              className="text-[var(--refusal)]"
              data-testid="layer-blocked-notice"
              data-tone="refusal"
            >
              · {layerBlockMessage}
            </span>
          )}
          {last && (
            <span className="flex items-center gap-1.5 t-3xs ink4" title={last.purpose}>
              · <StatusDot tone={RUN_STATUS[last.status].tone} className="size-1.5" />
              <span
                data-tone={RUN_STATUS[last.status].tone}
                className={cn(
                  last.status === "skipped" && "text-[var(--refusal)]",
                  last.status === "failed" && "text-[var(--failed)]",
                )}
              >
                {t(RUN_STATUS[last.status].label)}
                {last.skipReason && ` (${t(SKIP_REASON[last.skipReason]).toLowerCase()})`}
              </span>{" "}
              {ago(last.startedAt, language)}
            </span>
          )}
        </div>
      </div>
      <div className="flex items-center gap-2">
        {!compact && state?.enabled && a.trigger.type !== "manual" && (
          <Button
            size="icon-xs"
            variant="ghost"
            className="text-fg3 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 touch:opacity-100"
            aria-label={state.paused ? `Resume ${a.name}` : `Pause ${a.name}`}
            onClick={() => actions.pause.mutate({ id: a.id, paused: !state.paused })}
          >
            {state.paused ? <Play /> : <Pause />}
          </Button>
        )}
        <Button
          size="sm"
          variant="outline"
          className="btn sm"
          disabled={actions.run.isPending || a.action.type === "triage" || bootHold}
          title={
            bootHold
              ? isKo
                ? "재개 대기(boot-hold) 중이라 실행할 수 없습니다"
                : "Disabled in boot-hold mode"
              : a.action.type === "triage"
                ? "Triage runs when an issue opens"
                : isKo
                  ? "지금 실행"
                  : "Run now"
          }
          onClick={() => actions.run.mutate({ id: a.id, name: a.name })}
        >
          <Play /> {isKo ? "실행" : "Run"}
        </Button>
        <ToggleSwitch
          checked={on}
          onCheckedChange={(enabled) => actions.toggle.mutate({ item, enabled })}
          aria-label={`Enable ${a.name}`}
        />
      </div>
    </div>
  );
}
