import type {
  FactoryStatus,
  FactoryWorkItem,
  PipelineStep,
  Session,
  WorkType,
} from "@codeden/contracts";
import { useNavigate } from "@tanstack/react-router";
import { AlertTriangle, ArrowRight, RotateCcw, ShieldAlert } from "lucide-react";
import type { ReactNode } from "react";
import { InfoHint } from "@/components/common/info-hint";
import { StatusDot } from "@/components/common/status-dot";
import { statusTone, type Tone } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import {
  issueHelp,
  LANE_HELP,
  REVISE_HELP,
  stepHelp,
  stepLabel,
  TYPE_LABEL,
  workTypeName,
} from "./meta";
import { Badge, type Kind } from "./node-badge";
import { ScoutNode } from "./scout-node";

/**
 * The factory's pipelines as a live diagram (§10.1): Issue → Identify type → the Bug, Feature
 * and Docs lanes, plus Other work while it has items → Merge. Every work item sits on the node
 * of its current step; clicking it
 * opens the agent session working on it (or the item, when no agent has it yet).
 */

const MAX_CHIPS = 4;

type LaneId = WorkType | "other";

const LANE_ORDER: LaneId[] = ["bug", "feature", "docs", "other"];

/** Where an item is drawn: its lane (null before classification) and its node. */
export function place(w: FactoryWorkItem): { lane: LaneId | null; node: PipelineStep } {
  const lane = w.step === "intake" ? null : (w.type ?? "other");
  return { lane, node: w.step === "queued" ? "implement" : w.step };
}

function Chip({
  w,
  projectId,
  tone,
  queued,
  typeName,
}: {
  w: FactoryWorkItem;
  projectId: string;
  tone: Tone;
  queued?: boolean;
  typeName?: string;
}) {
  const navigate = useNavigate();
  const label = w.issue ? `#${w.issue.number}` : w.pr ? `PR #${w.pr.number}` : w.title.slice(0, 18);
  const sessionId = queued ? null : w.activeSessionId;
  const open = () =>
    sessionId
      ? void navigate({ to: "/sessions/$sessionId", params: { sessionId } })
      : void navigate({
          to: "/projects/$projectId/factory/$itemId",
          params: { projectId, itemId: w.id },
        });
  const hint = [
    w.title,
    typeName,
    queued ? "Waiting for a free agent" : null,
    w.trust === "admitted" ? "Let in by hand: a person merges it" : null,
    w.attempts > 0
      ? `Revise round ${w.attempts}${w.maxFixAttempts === undefined ? "" : ` of ${w.maxFixAttempts}`}`
      : null,
    w.note,
    sessionId ? "Click to open the agent's session" : "Click to open the item",
  ]
    .filter(Boolean)
    .join("\n");
  return (
    <button
      type="button"
      onClick={open}
      title={hint}
      data-testid="pipeline-chip"
      data-step={w.step}
      className={cn(
        "flex max-w-full items-center gap-1 rounded-md border px-1.5 py-0.5 text-[length:var(--t-2xs)] leading-4 transition-colors hover:border-primary/60 hover:bg-primary/[0.06]",
        queued
          ? "border-dashed border-border text-muted-foreground"
          : "border-border bg-surface text-foreground",
        w.stage === "escalated" && "border-status-waiting/50 text-status-waiting",
      )}
    >
      {w.stage === "escalated" ? (
        <AlertTriangle className="size-2.5 shrink-0" />
      ) : (
        <StatusDot tone={queued ? "idle" : tone} className="size-1.5 [&>span]:size-1.5" />
      )}
      <span className="truncate font-mono">{label}</span>
      {typeName && <span className="max-w-24 truncate text-muted-foreground">{typeName}</span>}
      {w.trust === "admitted" && <ShieldAlert className="size-2.5 shrink-0 text-status-waiting" />}
      {w.attempts > 0 && !queued && (
        <RotateCcw className="size-2.5 shrink-0 text-muted-foreground" />
      )}
    </button>
  );
}

function Node({
  kind,
  title,
  hint,
  items,
  queued = [],
  projectId,
  toneOf,
  className,
  footer,
  nameType,
}: {
  kind: Kind;
  title: string;
  /** What happens at this step, from the title (a tooltip). */
  hint: string;
  items: FactoryWorkItem[];
  queued?: FactoryWorkItem[];
  projectId: string;
  toneOf: (w: FactoryWorkItem) => Tone;
  className?: string;
  footer?: ReactNode;
  nameType?: (w: FactoryWorkItem) => string;
}) {
  const shown = [...items, ...queued];
  const extra = shown.length - MAX_CHIPS;
  const active = items.length > 0;
  return (
    <div
      className={cn(
        "node flex min-h-16 min-w-0 flex-col items-center gap-1.5 text-center",
        active &&
          "shadow-[inset_0_1px_0_var(--hl-2),inset_0_0_0_1px_color-mix(in_oklch,var(--running)_48%,transparent),var(--lift-1)]",
        className,
      )}
      data-testid="pipeline-node"
      data-node={title}
    >
      <Badge kind={kind} />
      <span className="text-[length:var(--t-2xs)] leading-tight font-medium">
        <InfoHint label={title} term={title}>
          {hint}
        </InfoHint>
      </span>
      {shown.length > 0 && (
        <div className="flex w-full flex-wrap justify-center gap-1">
          {items.slice(0, MAX_CHIPS).map((w) => (
            <Chip
              key={w.id}
              w={w}
              projectId={projectId}
              tone={toneOf(w)}
              typeName={nameType?.(w)}
            />
          ))}
          {queued.slice(0, Math.max(0, MAX_CHIPS - items.length)).map((w) => (
            <Chip
              key={w.id}
              w={w}
              projectId={projectId}
              tone="idle"
              typeName={nameType?.(w)}
              queued
            />
          ))}
          {extra > 0 && (
            <span className="text-[length:var(--t-2xs)] text-muted-foreground">+{extra}</span>
          )}
        </div>
      )}
      {footer}
    </div>
  );
}

function Arrow({ dashed }: { dashed?: boolean }) {
  return (
    <span className="flex items-center text-muted-foreground/70" aria-hidden>
      <span
        className={cn(
          "h-px w-3",
          dashed ? "border-t border-dashed border-muted-foreground/60" : "bg-muted-foreground/60",
        )}
      />
      <ArrowRight className="-ml-1 size-3" />
    </span>
  );
}

/** The bracket that fans the type out into the lanes, or gathers them into Merge. */
function Fan({ side, lanes }: { side: "out" | "in"; lanes: 3 | 4 }) {
  return (
    <div
      className={cn(
        "relative grid w-6 shrink-0 self-stretch",
        lanes === 4 ? "grid-rows-4" : "grid-rows-3",
      )}
      aria-hidden
    >
      <span
        className={cn(
          "absolute left-1/2 border-l border-muted-foreground/50",
          lanes === 4 ? "top-[12.5%] bottom-[12.5%]" : "top-[16.6%] bottom-[16.6%]",
        )}
      />
      <span
        className={cn(
          "absolute top-1/2 h-px w-1/2 bg-muted-foreground/50",
          side === "out" ? "left-0" : "right-0",
        )}
      />
      {LANE_ORDER.slice(0, lanes).map((id) => (
        <span key={id} className="relative">
          <span
            className={cn(
              "absolute top-1/2 h-px w-1/2 bg-muted-foreground/50",
              side === "out" ? "right-0" : "left-0",
            )}
          />
        </span>
      ))}
    </div>
  );
}

function Lane({ type, children }: { type: LaneId; children: ReactNode }) {
  const { t } = useI18n();
  const label = type === "other" ? t("factory.lane.other") : TYPE_LABEL[type];
  return (
    <div
      className="relative flex items-center gap-1 rounded-lg border border-border bg-[repeating-linear-gradient(135deg,transparent,transparent_6px,var(--color-muted)_6px,var(--color-muted)_7px)] px-2 pt-5 pb-2"
      data-testid="pipeline-lane"
      data-lane={type}
    >
      <span className="absolute top-1 left-2 flex items-center gap-1 font-mono text-[length:var(--t-2xs)] tracking-widest text-muted-foreground uppercase">
        {label}
        <InfoHint label={`the ${label} lane`} side="right">
          {type === "other" ? t("factory.lane.otherHelp") : LANE_HELP[type]}
        </InfoHint>
      </span>
      {children}
    </div>
  );
}

function Revise({ count }: { count: number }) {
  return (
    <span
      className={cn(
        "absolute -bottom-2 left-1/2 flex -translate-x-1/2 items-center gap-1 rounded-full border border-dashed bg-card px-1.5 text-[length:var(--t-2xs)] leading-4",
        count > 0
          ? "border-status-waiting/60 text-status-waiting"
          : "border-border text-muted-foreground",
      )}
    >
      <RotateCcw className="size-2.5" /> Revise{count > 0 && ` · ${count}`}
      <InfoHint label="Revise" className="size-3 text-current [&_svg]:size-2.5">
        {REVISE_HELP}
      </InfoHint>
    </span>
  );
}

const EMPTY_SESSIONS: Session[] = [];

/** The live pipeline diagram of a software or dark factory. */
export function PipelineDiagram({ f }: { f: FactoryStatus }) {
  const sessions = useSnapshotData((s) => s.sessions, EMPTY_SESSIONS);
  useI18n();
  const projectId = f.projectId;
  const sessionStatus = new Map(sessions.map((s) => [s.id, s.status]));
  const toneOf = (w: FactoryWorkItem): Tone => {
    const status = w.activeSessionId ? sessionStatus.get(w.activeSessionId) : undefined;
    if (w.step === "merge") return w.stage === "watching" ? "running" : "waiting";
    return status ? statusTone[status] : "idle";
  };
  const live = [...f.backlog, ...f.inProgress, ...f.recent.filter((w) => w.stage === "escalated")];
  const at = (lane: LaneId | null, node: PipelineStep) =>
    live.filter((w) => {
      const p = place(w);
      return p.lane === lane && p.node === node && w.step !== "queued";
    });
  const queuedAt = (lane: LaneId, node: PipelineStep) =>
    live.filter((w) => {
      const p = place(w);
      return w.step === "queued" && p.lane === lane && p.node === node;
    });
  const revising = (lane: WorkType) =>
    live.filter((w) => w.type === lane && w.step === "implement" && w.attempts > 0).length;
  const merge = live.filter((w) => w.step === "merge");
  const hasOther = live.some((w) => {
    const p = place(w);
    return p.lane === "other" && p.node !== "merge";
  });
  const lanes = hasOther ? 4 : 3;
  const node = (lane: LaneId, step: PipelineStep, kind: Kind, className?: string) => (
    <Node
      kind={kind}
      title={stepLabel(step, lane === "other" ? null : lane)}
      hint={stepHelp(step, lane === "other" ? null : lane, f.limits.autoMerge)}
      nameType={lane === "other" ? (w) => workTypeName(w.workType) : undefined}
      items={at(lane, step)}
      queued={queuedAt(lane, step)}
      projectId={projectId}
      toneOf={toneOf}
      className={cn("flex-1", className)}
    />
  );
  const dark = f.mode === "dark_factory" && f.scout;
  const ignored = f.ignored.length;

  return (
    <div className="overflow-x-auto scroll-thin" data-testid="pipeline-diagram">
      <div className="flex min-w-220 items-stretch gap-1 py-2">
        {dark && f.scout && (
          <div className="flex items-center gap-1">
            <ScoutNode projectId={projectId} scout={f.scout} scheduled={f.tuning.minBacklog > 0} />
            <Arrow dashed />
          </div>
        )}
        <div className="flex items-center gap-1">
          <Node
            kind={dark ? "humanOrScout" : "human"}
            title="Issue"
            hint={issueHelp(Boolean(dark))}
            items={[]}
            projectId={projectId}
            toneOf={toneOf}
            className="w-24 shrink-0"
            footer={
              <span
                className={cn(
                  "text-[length:var(--t-2xs)]",
                  ignored > 0 ? "text-status-waiting" : "text-muted-foreground",
                )}
                title="Issues from authors who aren't trusted are ignored until you let them in"
              >
                {ignored > 0 ? `${ignored} ignored` : "trusted authors"}
              </span>
            }
          />
          <Arrow dashed />
          <Node
            kind="llm"
            title={stepLabel("intake", null)}
            hint={stepHelp("intake", null, f.limits.autoMerge)}
            items={at(null, "intake")}
            projectId={projectId}
            toneOf={toneOf}
            className="w-28 shrink-0"
          />
        </div>
        <Fan side="out" lanes={lanes} />
        <div
          className={cn("grid min-w-0 flex-1 gap-2.5", hasOther ? "grid-rows-4" : "grid-rows-3")}
        >
          <Lane type="bug">
            {node("bug", "reproduce", "workspace")}
            <Arrow />
            {node("bug", "implement", "workspace")}
            <Arrow />
            <div className="relative flex flex-1">
              {node("bug", "review", "workspace")}
              <Revise count={revising("bug")} />
            </div>
          </Lane>
          <Lane type="feature">
            {node("feature", "analyze", "agent")}
            <Arrow />
            {node("feature", "implement", "workspace")}
            <Arrow />
            <div className="relative flex flex-1">
              {node("feature", "review", "workspace")}
              <Revise count={revising("feature")} />
            </div>
          </Lane>
          <Lane type="docs">
            {node("docs", "implement", "workspace", "flex-[2]")}
            <Arrow dashed />
            {node("docs", "review", "checks", "flex-1")}
          </Lane>
          {hasOther && (
            <Lane type="other">
              {node("other", "implement", "workspace", "flex-[2]")}
              <Arrow dashed />
              {node("other", "review", "checks", "flex-1")}
            </Lane>
          )}
        </div>
        <Fan side="in" lanes={lanes} />
        <div className="flex items-center">
          <Node
            kind={f.limits.autoMerge ? "auto" : "human"}
            title={stepLabel("merge", null)}
            hint={stepHelp("merge", null, f.limits.autoMerge)}
            items={merge}
            projectId={projectId}
            toneOf={toneOf}
            className="w-30 shrink-0"
            footer={
              <span className="text-[length:var(--t-2xs)] text-muted-foreground">
                {f.limits.autoMerge ? "when every check passes" : "ready for you on GitHub"}
              </span>
            }
          />
        </div>
      </div>
    </div>
  );
}
