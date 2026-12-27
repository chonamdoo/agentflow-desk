import type { FactoryStatus } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ChevronDown, ChevronRight, UserRound } from "lucide-react";
import { type CSSProperties, type ReactNode, useEffect, useId, useRef, useState } from "react";
import { InfoHint } from "@/components/common/info-hint";
import { FactoryGuideLink } from "@/components/factory/factory-guide-triggers";
import { GUIDE_ANCHOR } from "@/lib/factory-guide-anchors";
import { cn } from "@/lib/utils";
import { useWide } from "./hooks";
import { NeedsYouCard } from "./need-actions";
import { ScoutCard } from "./scout-card";
import {
  cardNumber,
  describeMoves,
  NEEDS_YOU_LABEL,
  placesOf,
  VIEW_STAGES,
  type ViewCard,
  type ViewPipeline,
  type ViewPlace,
  type ViewStageId,
  type ViewSupersededItem,
} from "./stages";
import { ViewCardButton } from "./view-card";

const NEEDS_TONE = { "--tone": "var(--needs)" } as CSSProperties;

function useMoveAnnouncement(pipeline: ViewPipeline): string {
  const before = useRef<Map<string, ViewPlace> | null>(null);
  const [message, setMessage] = useState("");
  useEffect(() => {
    const prev = before.current;
    before.current = placesOf(pipeline);
    if (!prev) return;
    const lines = describeMoves(prev, pipeline);
    if (lines.length === 0) return;
    setMessage(
      lines.length > 4
        ? `${lines.slice(0, 4).join(" ")} And ${lines.length - 4} more.`
        : lines.join(" "),
    );
  }, [pipeline]);
  return message;
}

function Cards({
  cards,
  now,
  onOpen,
  empty,
}: {
  cards: ViewCard[];
  now: number;
  onOpen: (card: ViewCard) => void;
  empty?: { text: string; guide: string };
}) {
  if (cards.length === 0)
    return empty ? (
      <p className="px-1 py-2 text-2xs text-fg4">
        {empty.text} ·{" "}
        <FactoryGuideLink section={empty.guide} className="text-fg3">
          how it works
        </FactoryGuideLink>
      </p>
    ) : null;
  return (
    <ul className="flex flex-col gap-1.5">
      {cards.map((c) => (
        <li key={c.item.id}>
          <ViewCardButton card={c} now={now} onOpen={onOpen} />
        </li>
      ))}
    </ul>
  );
}

function Stage({
  label,
  hint,
  count,
  wide,
  last,
  children,
}: {
  label: string;
  hint: string;
  count: number;
  wide: boolean;
  last?: boolean;
  children: ReactNode;
}) {
  const headingId = useId();
  const [open, setOpen] = useState(count > 0);
  const heading = (
    <span className="flex min-w-0 items-center gap-1.5">
      <span
        id={headingId}
        className="text-3xs leading-tight font-semibold uppercase tracking-[0.09em] text-fg3"
      >
        {label}
      </span>
      <span className="rounded-full bg-[var(--s2)] px-1.5 font-mono text-[length:var(--t-2xs)] leading-4 text-fg3 tabular-nums shadow-[inset_0_0_0_1px_var(--line)]">
        {count}
      </span>
    </span>
  );
  if (wide)
    return (
      <section
        aria-labelledby={headingId}
        className="lane relative flex min-h-0 min-w-0 flex-col p-0"
        data-testid="factory-view-stage"
        data-stage={label}
      >
        {!last && (
          <ChevronRight
            className="absolute top-2.5 -right-2.75 z-10 size-3.5 rounded-full bg-[var(--bg)] text-fg4"
            aria-hidden
          />
        )}
        <h4 className="mb-0 flex min-h-10 shrink-0 items-center gap-1 border-b border-[var(--line)] bg-[var(--sunk)]/40 px-2.5 py-1.5">
          {heading}
          <InfoHint label={label} className="ml-auto shrink-0">
            {hint}
          </InfoHint>
        </h4>
        <div className="min-h-0 flex-1 overflow-x-hidden overflow-y-auto p-2 scroll-thin">
          {children}
        </div>
      </section>
    );
  return (
    <section
      aria-labelledby={headingId}
      className="lane p-0"
      data-testid="factory-view-stage"
      data-stage={label}
    >
      <button
        type="button"
        className="flex w-full items-center gap-1.5 px-3 py-2.5 text-left"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
      >
        <ChevronDown
          className={cn("size-3.5 text-fg3 transition-transform", !open && "-rotate-90")}
          aria-hidden
        />
        {heading}
      </button>
      {open && <div className="px-2 pb-2">{children}</div>}
    </section>
  );
}

function NeedsYou({
  cards,
  now,
  onOpen,
  wide,
  projectId,
}: {
  cards: ViewCard[];
  now: number;
  onOpen: (card: ViewCard) => void;
  wide: boolean;
  projectId: string;
}) {
  const headingId = useId();
  if (cards.length === 0)
    return (
      <p className="flex items-center gap-1.5 px-1 text-2xs text-fg3">
        <UserRound className="size-3" aria-hidden /> Nothing waits on you.
        <FactoryGuideLink section={GUIDE_ANCHOR.needsYou} className="text-fg3">
          What lands here?
        </FactoryGuideLink>
      </p>
    );
  return (
    <section
      aria-labelledby={headingId}
      className={cn(
        "card flex flex-col border-[color-mix(in_oklch,var(--needs)_38%,transparent)] bg-[color-mix(in_oklch,var(--needs)_6%,var(--s1))] p-3",
        wide && "max-h-[min(34vh,20rem)] shrink-0",
      )}
      data-testid="factory-view-needs-you"
    >
      <h2
        id={headingId}
        className="mb-2.5 flex flex-wrap items-center gap-2 px-0.5 text-[length:var(--t-2xs)]"
      >
        <span className="badge" style={NEEDS_TONE}>
          <UserRound className="size-3 shrink-0" aria-hidden />
          <span className="whitespace-nowrap">{NEEDS_YOU_LABEL}</span>
          <span className="font-mono tabular-nums">{cards.length}</span>
        </span>
        <span className="hidden truncate text-2xs font-normal text-fg3 sm:inline">
          Work only a person can move on: merge, retry or dismiss, answer, or approve a spec
        </span>
        <FactoryGuideLink
          section={GUIDE_ANCHOR.needsYou}
          className="ml-auto shrink-0 font-normal whitespace-nowrap"
        >
          Why is this here?
        </FactoryGuideLink>
      </h2>
      <ul
        className={cn(
          "grid gap-2",
          wide ? "min-h-0 grid-cols-4 overflow-y-auto scroll-thin" : "grid-cols-1 sm:grid-cols-2",
        )}
        data-testid="factory-view-needs-you-list"
      >
        {cards.map((c) => (
          <li key={c.item.id}>
            <NeedsYouCard card={c} now={now} onOpen={onOpen} projectId={projectId} />
          </li>
        ))}
      </ul>
    </section>
  );
}

function ScopeBanner({
  projectId,
  refreshing,
  hasFactoryWork,
  activeProjectSessionsCount,
}: {
  projectId: string;
  refreshing: boolean;
  hasFactoryWork: boolean;
  activeProjectSessionsCount: number;
}) {
  if (hasFactoryWork) return null;
  if (refreshing) {
    return (
      <div
        role="status"
        data-testid="factory-view-scope-banner"
        data-scope="refreshing"
        className="card flat flex flex-wrap items-center justify-between gap-2 px-3.5 py-2 text-xs text-fg3"
      >
        <span>Refreshing factory pipeline...</span>
      </div>
    );
  }
  if (activeProjectSessionsCount > 0) {
    return (
      <div
        role="status"
        data-testid="factory-view-scope-banner"
        data-scope="project-active"
        className="card flat flex flex-wrap items-center justify-between gap-2 border-[color-mix(in_oklch,var(--running)_34%,transparent)] bg-[color-mix(in_oklch,var(--running)_6%,var(--s1))] px-3.5 py-2 text-xs"
      >
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="font-medium text-fg">No factory-owned work in progress</span>
          <span className="text-fg3">
            · {activeProjectSessionsCount} active project session
            {activeProjectSessionsCount === 1 ? "" : "s"} outside the factory
          </span>
        </div>
        <Link
          to="/projects/$projectId"
          params={{ projectId }}
          className="shrink-0 font-medium text-fg underline decoration-[var(--line-2)] underline-offset-2 hover:decoration-current"
        >
          View project activity
        </Link>
      </div>
    );
  }
  return (
    <div
      role="status"
      data-testid="factory-view-scope-banner"
      data-scope="idle"
      className="card flat flex flex-wrap items-center justify-between gap-2 px-3.5 py-2 text-xs text-fg3"
    >
      <span>No active project work</span>
    </div>
  );
}

function SupersededStrip({ items }: { items: ViewSupersededItem[] }) {
  if (items.length === 0) return null;
  return (
    <section
      aria-label="Stopped and superseded items"
      data-testid="factory-view-superseded"
      className="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--refusal)_28%,transparent)] bg-[var(--s1)] px-3 py-1.5 text-2xs text-fg3"
    >
      <span className="font-medium text-[var(--refusal)]">
        Stopped / superseded ({items.length})
      </span>
      {items.map((entry) => (
        <span key={entry.item.id} className="truncate font-mono text-3xs">
          {cardNumber(entry.item)} · {entry.label}
        </span>
      ))}
    </section>
  );
}

export function PipelineBoard({
  f,
  pipeline,
  now,
  onOpen,
  refreshing = false,
  activeProjectSessionsCount = 0,
}: {
  f: FactoryStatus;
  pipeline: ViewPipeline;
  now: number;
  onOpen: (card: ViewCard) => void;
  refreshing?: boolean;
  activeProjectSessionsCount?: number;
}) {
  const wide = useWide();
  const announcement = useMoveAnnouncement(pipeline);
  const scout = f.mode === "dark_factory" ? f.scout : null;
  const ignored = f.ignored.length;
  const extra = (id: ViewStageId) => (id === "intake" ? (scout ? 1 : 0) : 0);
  const hasFactoryWork =
    pipeline.needsYou.length > 0 ||
    VIEW_STAGES.some((stage) => pipeline.stages[stage.id].length > 0) ||
    Boolean(scout);
  return (
    <div className={cn("flex min-h-0 flex-col gap-3", wide && "flex-1")}>
      <div
        aria-live="polite"
        aria-atomic="true"
        className="sr-only"
        data-testid="factory-view-live"
      >
        {announcement}
      </div>
      <NeedsYou
        cards={pipeline.needsYou}
        now={now}
        onOpen={onOpen}
        wide={wide}
        projectId={f.projectId}
      />
      <ScopeBanner
        projectId={f.projectId}
        refreshing={refreshing}
        hasFactoryWork={hasFactoryWork}
        activeProjectSessionsCount={activeProjectSessionsCount}
      />
      <SupersededStrip items={pipeline.superseded} />
      <div
        className={cn(
          wide
            ? "grid min-h-[20rem] flex-1 grid-cols-[repeat(6,minmax(9rem,1fr))] gap-2 overflow-x-auto scroll-thin"
            : "flex flex-col gap-2",
        )}
        data-testid="factory-view-pipeline"
      >
        {VIEW_STAGES.map((stage, i) => {
          const cards = pipeline.stages[stage.id];
          return (
            <Stage
              key={stage.id}
              label={stage.label}
              hint={stage.hint}
              count={cards.length + extra(stage.id)}
              wide={wide}
              last={i === VIEW_STAGES.length - 1}
            >
              <div className="flex flex-col gap-1.5">
                {stage.id === "intake" && scout && (
                  <ScoutCard scout={scout} projectId={f.projectId} />
                )}
                <Cards
                  cards={cards}
                  now={now}
                  onOpen={onOpen}
                  empty={
                    stage.id === "intake" && scout
                      ? undefined
                      : { text: "Nothing here", guide: GUIDE_ANCHOR[stage.id] }
                  }
                />
                {stage.id === "intake" && ignored > 0 && (
                  <p
                    className="px-1 text-[length:var(--t-2xs)] text-[var(--refusal)]"
                    title="Issues from authors who aren't trusted. Let them in from the factory panel."
                  >
                    {ignored} ignored (untrusted authors)
                  </p>
                )}
              </div>
            </Stage>
          );
        })}
      </div>
    </div>
  );
}
