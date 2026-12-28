import type { FactoryStatus, Project } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { AlertTriangle, Factory, Maximize, Minimize, Play, UserRound, X } from "lucide-react";
import { type CSSProperties, type ReactNode, useEffect, useState } from "react";
import { toast } from "sonner";
import { ExperimentalBadge } from "@/components/factory/autonomy-dialog";
import { DrainChip } from "@/components/factory/drain-chip";
import { FactoryRunButtons } from "@/components/factory/factory-actions";
import { FactoryGuideButton } from "@/components/factory/factory-guide-triggers";
import { KillSwitchButton } from "@/components/factory/kill-switch";
import { LOOP_LABEL } from "@/components/factory/meta";
import { WipChip } from "@/components/factory/wip-chip";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { factoryKeys } from "@/lib/factory";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { ViewMode } from "./view-mode";
import { ViewModeToggle } from "./view-mode-toggle";

const LOOP_TONE_VAR = {
  failed: "var(--failed)",
  waiting: "var(--needs)",
  running: "var(--running)",
  done: "var(--done)",
  idle: "var(--idle)",
} as const;

function useFullscreen() {
  const supported = typeof document !== "undefined" && document.fullscreenEnabled === true;
  const [on, setOn] = useState(() => Boolean(document.fullscreenElement));
  useEffect(() => {
    const update = () => setOn(Boolean(document.fullscreenElement));
    document.addEventListener("fullscreenchange", update);
    return () => document.removeEventListener("fullscreenchange", update);
  }, []);
  const toggle = () => {
    const done = document.fullscreenElement
      ? document.exitFullscreen()
      : document.documentElement.requestFullscreen();
    void done?.catch(() => toast.error("Full screen isn't available here"));
  };
  return { supported, on, toggle };
}

function LoopChip({ f }: { f: FactoryStatus }) {
  const stopped = f.killSwitch || f.globalKillSwitch || f.loopState === "stopped";
  const loop = LOOP_LABEL[stopped ? "stopped" : f.loopState];
  const why = f.globalKillSwitch
    ? "global kill switch"
    : f.killSwitch
      ? "kill switch"
      : f.loopState === "paused"
        ? f.pausedReason
        : null;
  if (f.drain && !stopped) return <DrainChip f={f} />;
  return (
    <span
      className="chip max-w-full min-w-0 py-0.5"
      data-tone={loop.tone === "idle" ? undefined : ""}
      style={
        loop.tone === "idle" ? undefined : ({ "--tone": LOOP_TONE_VAR[loop.tone] } as CSSProperties)
      }
      data-testid="factory-view-loop"
      title={why ?? undefined}
    >
      <span className="shrink-0">Loop {loop.label.toLowerCase()}</span>
      {why && <span className="truncate font-normal">· {why}</span>}
    </span>
  );
}

function Count({
  n,
  label,
  tone,
  icon,
}: {
  n: number;
  label: string;
  tone: "waiting" | "failed";
  icon: ReactNode;
}) {
  const toneVar = tone === "waiting" ? "var(--needs)" : "var(--failed)";
  return (
    <span
      className={cn("chip py-0.5 tabular-nums", n === 0 && "text-fg4")}
      data-tone={n > 0 ? "" : undefined}
      style={n > 0 ? ({ "--tone": toneVar } as CSSProperties) : undefined}
      data-testid={`factory-view-count-${tone}`}
    >
      {icon}
      <span className="font-semibold">{n}</span> {label}
    </span>
  );
}

export function ViewHeader({
  project,
  f,
  needsPerson,
  failed,
  view,
  storeys,
}: {
  project: Project;
  f: FactoryStatus;
  needsPerson: number;
  failed: number;
  view: ViewMode;
  storeys?: ReactNode;
}) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const full = useFullscreen();
  const stopped = f.killSwitch || f.globalKillSwitch || f.loopState === "stopped";
  const resume = useMutation({
    mutationFn: () => client.factory.resume(f.projectId),
    onSuccess: () => {
      toast.success("Loop resumed");
      void queryClient.invalidateQueries({ queryKey: factoryKeys.all });
    },
    onError: (e) => toast.error("Couldn't resume", { description: e.message }),
  });
  return (
    <header
      data-mobile-topbar="true"
      className="ph flex-wrap gap-x-3 gap-y-2 bg-[var(--s1)] px-4 py-2.5"
      data-testid="factory-view-header"
    >
      <div className="flex min-w-0 items-center gap-2.5">
        <span className="flex size-8 shrink-0 items-center justify-center rounded-lg border border-[var(--line)] bg-[var(--s2)] text-[var(--ember)] shadow-[inset_0_1px_0_var(--hl)]">
          <Factory className="size-4" aria-hidden />
        </span>
        <div className="min-w-0">
          <h1 className="t truncate leading-tight">{project.name}</h1>
          <div className="m flex min-w-0 items-center gap-1.5">
            <span className="shrink-0">{t(`project.mode.${f.mode}`)}</span>
            {f.experimental && <ExperimentalBadge />}
          </div>
        </div>
      </div>
      <LoopChip f={f} />
      <WipChip f={f} />
      <div className="flex items-center gap-1.5">
        <Count
          n={needsPerson}
          label="need you"
          tone="waiting"
          icon={<UserRound className="size-3" aria-hidden />}
        />
        <Count
          n={failed}
          label="failed"
          tone="failed"
          icon={<AlertTriangle className="size-3" aria-hidden />}
        />
      </div>
      <div className="ml-auto flex flex-wrap items-center gap-1">
        {f.loopState === "paused" && !stopped && !f.drain && (
          <Button
            size="sm"
            variant="action"
            onClick={() => resume.mutate()}
            disabled={resume.isPending}
          >
            <Play /> Resume
          </Button>
        )}
        <FactoryRunButtons f={f} stopped={stopped} />
        <KillSwitchButton
          scope={{ projectId: f.projectId }}
          on={f.killSwitch}
          drain={f.drain}
          paused={f.loopState === "paused"}
        />
        <FactoryGuideButton />
        {storeys}
        {view.available && <ViewModeToggle view={view} />}
        {full.supported && (
          <Button
            size="sm"
            variant="ghost"
            onClick={full.toggle}
            aria-label={full.on ? "Exit full screen" : "Full screen"}
            data-testid="factory-view-fullscreen"
          >
            {full.on ? <Minimize /> : <Maximize />}
            <span className="hidden sm:inline">{full.on ? "Exit full screen" : "Full screen"}</span>
          </Button>
        )}
        <Button size="sm" variant="ghost" asChild>
          <Link
            to="/projects/$projectId"
            params={{ projectId: f.projectId }}
            onClick={() => full.on && void document.exitFullscreen().catch(() => {})}
            data-testid="factory-view-exit"
          >
            <X /> <span className="hidden sm:inline">Exit</span>
            <span className="sr-only sm:hidden">Exit the factory view</span>
          </Link>
        </Button>
      </div>
    </header>
  );
}
