import { type InboxItem, type InboxItemKind, InboxSettlement } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import {
  AlertCircle,
  ArrowUpRight,
  CheckCircle2,
  Circle,
  CircleDot,
  GitPullRequest,
  MinusCircle,
  ShieldAlert,
} from "lucide-react";
import type { ReactNode } from "react";
import { AfInboxCard } from "@/components/af/af-inbox-card";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { ApprovalCard } from "@/components/thread/cards/approval-card";
import { QuestionCard } from "@/components/thread/cards/question-card";
import { Markdown } from "@/components/thread/markdown";
import { Skeleton } from "@/components/ui/skeleton";
import { ago } from "@/lib/format";
import { isAfInboxItem } from "@/lib/inbox";
import { platform } from "@/lib/platform";
import { useProject, useTranscript } from "@/lib/queries";
import { hasLoadedRootTurn, type TranscriptState } from "@/lib/transcript/reducer";
import { cn } from "@/lib/utils";
import { FactoryInboxCard, factoryInboxKind } from "./factory-inbox";
import { InboxActions, PrReviewStatus } from "./inbox-actions";
import { TriageCard } from "./triage-card";

/** The plan a plan approval asks about: the latest plan before it in the same turn. */
function planBefore(transcript: TranscriptState, itemId: string): string | undefined {
  const entry = transcript.items[itemId];
  if (!entry) return undefined;
  const ids = transcript.threads[entry.threadId]?.itemIds ?? [];
  for (let i = ids.indexOf(itemId) - 1; i >= 0; i--) {
    const before = transcript.items[ids[i] ?? ""];
    if (!before || before.turnId !== entry.turnId) return undefined;
    if (before.item.kind === "plan") return before.item.text;
  }
  return undefined;
}

/** The mirrored approval or question, answered with the same card as the transcript. */
function MirroredRequest({ item }: { item: InboxItem }) {
  // The latest turn, reaching back to the request if it is older.
  const { transcript, focusedTranscript } = useTranscript(item.sessionId ?? undefined, {
    turns: 1,
    ...(item.itemId ? { item: item.itemId } : {}),
  });
  const source =
    hasLoadedRootTurn(transcript, item.itemId ?? undefined) || !focusedTranscript
      ? transcript
      : focusedTranscript;
  const mirrored = item.itemId ? source?.items[item.itemId]?.item : undefined;
  if (!item.sessionId) return null;
  if (!transcript) return <Skeleton className="h-24 w-full rounded-xl" />;
  if (mirrored?.kind === "approval_request") {
    const plan =
      mirrored.action === "plan" && item.itemId && source
        ? planBefore(source, item.itemId)
        : undefined;
    return <ApprovalCard item={mirrored} sessionId={item.sessionId} compact plan={plan} />;
  }
  if (mirrored?.kind === "user_question")
    return <QuestionCard item={mirrored} sessionId={item.sessionId} />;
  return (
    <div className="rounded-xl border border-border bg-card px-4 py-3">
      <h3 className="text-[14px] font-medium">{item.title}</h3>
      {item.body && <p className="mt-1 text-[13px] text-muted-foreground">{item.body}</p>}
    </div>
  );
}

/** Why CodeDen settled the item by itself ("PR #12 merged"), when it did. */
function settledNote(item: InboxItem): string | null {
  const parsed = InboxSettlement.safeParse(item.resolution);
  return parsed.success ? parsed.data.note : null;
}

/** DOM id of an inbox entry (a conflict card too), for scrolling it into view. */
export function inboxEntryId(itemId: string): string {
  return `inbox-item-${itemId}`;
}

/** The ring around the entry a toast's Open went to. */
export const FOCUSED_ENTRY =
  "rounded-xl ring-2 ring-primary/50 ring-offset-4 ring-offset-background";

/**
 * One inbox item: context line, title, body, links, and the in-place answer (§11.1). `focused`
 * highlights the item a toast's Open went to.
 */
const KIND_TONE: Record<InboxItemKind, { tone: string; icon: ReactNode; label: string }> = {
  pr_review: {
    tone: "var(--done, var(--status-done))",
    icon: <CheckCircle2 className="size-3 shrink-0" />,
    label: "pr_review",
  },
  approval: {
    tone: "var(--needs, var(--status-waiting))",
    icon: <AlertCircle className="size-3 shrink-0" />,
    label: "approval",
  },
  spec_approval: {
    tone: "var(--needs, var(--status-waiting))",
    icon: <AlertCircle className="size-3 shrink-0" />,
    label: "spec_approval",
  },
  question: {
    tone: "var(--needs, var(--status-waiting))",
    icon: <AlertCircle className="size-3 shrink-0" />,
    label: "question",
  },
  triage: {
    tone: "var(--needs, var(--status-waiting))",
    icon: <AlertCircle className="size-3 shrink-0" />,
    label: "triage",
  },
  run_failed: {
    tone: "var(--failed, var(--status-failed))",
    icon: <MinusCircle className="size-3 shrink-0" />,
    label: "run_failed",
  },
  attach_failed: {
    tone: "var(--failed, var(--status-failed))",
    icon: <MinusCircle className="size-3 shrink-0" />,
    label: "attach_failed",
  },
  conflict: {
    tone: "var(--refusal, var(--muted-foreground))",
    icon: <ShieldAlert className="size-3 shrink-0" />,
    label: "conflict",
  },
  setup_change: {
    tone: "var(--refusal, var(--muted-foreground))",
    icon: <ShieldAlert className="size-3 shrink-0" />,
    label: "setup_change",
  },
  cleanup_failed: {
    tone: "var(--refusal, var(--muted-foreground))",
    icon: <ShieldAlert className="size-3 shrink-0" />,
    label: "cleanup_failed",
  },
  spot_check: {
    tone: "var(--done, var(--status-done))",
    icon: <CheckCircle2 className="size-3 shrink-0" />,
    label: "spot_check",
  },
  automation_result: {
    tone: "var(--idle, var(--status-idle))",
    icon: <Circle className="size-2.5 shrink-0 fill-current" />,
    label: "automation_result",
  },
  message: {
    tone: "var(--idle, var(--status-idle))",
    icon: <Circle className="size-2.5 shrink-0 fill-current" />,
    label: "message",
  },
};

export function InboxEntry({ item, focused = false }: { item: InboxItem; focused?: boolean }) {
  const project = useProject(item.projectId);
  const resolved = item.status !== "open";
  const isAfItem = isAfInboxItem(item);
  const mirrors = item.kind === "approval" || item.kind === "question";
  const kindMeta = KIND_TONE[item.kind];
  return (
    <article
      id={inboxEntryId(item.id)}
      className={cn(resolved ? "opacity-60" : "animate-rise", focused && FOCUSED_ENTRY)}
      data-kind={item.kind}
      data-source={isAfItem ? "af" : "agent"}
      data-focused={focused || undefined}
    >
      <div className="mb-1.5 flex flex-wrap items-center gap-2 text-2xs text-muted-foreground">
        {project && <ProjectTile project={project} />}
        <span className="font-medium text-foreground/80">{project?.name ?? "Global"}</span>
        <span className="text-muted-foreground/40">·</span>
        <span className="tabular-nums">{ago(item.createdAt)}</span>
        <span
          className="inline-flex items-center gap-1 rounded-full px-2 py-px font-mono text-3xs font-semibold"
          style={{
            color: kindMeta.tone,
            background: `color-mix(in oklch, ${kindMeta.tone} 14%, transparent)`,
            boxShadow: `inset 0 0 0 1px color-mix(in oklch, ${kindMeta.tone} 28%, transparent)`,
          }}
        >
          {kindMeta.icon}
          <span>{kindMeta.label}</span>
        </span>
        <span className="rounded-full bg-[var(--s2,var(--secondary))] px-2 py-px font-mono text-3xs text-muted-foreground shadow-[inset_0_0_0_1px_var(--line,var(--border))]">
          {isAfItem ? "af · computed" : "notice"}
        </span>
        {item.priority === "high" && (
          <span
            className="rounded-full px-1.5 py-px font-mono text-3xs font-semibold"
            style={{
              color: "var(--failed, var(--status-failed))",
              background:
                "color-mix(in oklch, var(--failed, var(--status-failed)) 14%, transparent)",
              boxShadow:
                "inset 0 0 0 1px color-mix(in oklch, var(--failed, var(--status-failed)) 30%, transparent)",
            }}
          >
            high
          </span>
        )}
        <span className="ml-auto flex items-center gap-2">
          {item.issue && (
            <button
              type="button"
              onClick={() => item.issue && platform.openExternal(item.issue.url)}
              className="flex items-center gap-1 font-mono hover:text-foreground"
            >
              <CircleDot className="size-3 text-status-done" />#{item.issue.number}
            </button>
          )}
          {item.pr && (
            <button
              type="button"
              onClick={() => item.pr && platform.openExternal(item.pr.url)}
              className="flex items-center gap-1 font-mono hover:text-foreground"
            >
              <GitPullRequest className="size-3 text-status-done" />#{item.pr.number}
            </button>
          )}
          {item.sessionId && (
            <Link
              to="/sessions/$sessionId"
              params={{ sessionId: item.sessionId }}
              className="flex items-center gap-0.5 hover:text-foreground"
            >
              Session <ArrowUpRight className="size-3" />
            </Link>
          )}
        </span>
      </div>
      {isAfItem && !resolved ? (
        <AfInboxCard item={item} />
      ) : mirrors && !resolved ? (
        <MirroredRequest item={item} />
      ) : item.kind === "triage" ? (
        <TriageCard item={item} />
      ) : factoryInboxKind(item) ? (
        <FactoryInboxCard item={item} />
      ) : (
        <div className="rounded-[var(--r-xl,16px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-4 py-3.5 shadow-[var(--lift-1,0_1px_2px_oklch(0_0_0/22%)),inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]">
          <h3 className="text-[14px] font-semibold tracking-tight text-foreground">{item.title}</h3>
          {item.body &&
            (item.kind === "setup_change" ? (
              <div className="mt-2.5 rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--surface))] px-3 py-2 text-[13px]">
                <Markdown>{item.body}</Markdown>
              </div>
            ) : item.kind === "message" ? (
              <div className="mt-2.5 rounded-[var(--r-lg,12px)] border border-dashed border-foreground/20 bg-foreground/[0.03] px-3 py-2.5">
                <span className="mb-1.5 block font-sans text-3xs font-bold tracking-[0.1em] text-muted-foreground/80 uppercase">
                  Agent report · unverified
                </span>
                <p className="whitespace-pre-wrap break-words font-mono text-2xs leading-relaxed text-muted-foreground">
                  {item.body}
                </p>
              </div>
            ) : (
              <p className="mt-1.5 whitespace-pre-wrap break-words text-[13px] leading-relaxed text-muted-foreground">
                {item.body}
              </p>
            ))}
          {item.kind === "pr_review" && !resolved && <PrReviewStatus item={item} />}
          {!resolved && !mirrors && !isAfItem && (
            <div className="mt-3 flex flex-wrap items-center gap-2">
              <InboxActions item={item} />
            </div>
          )}
          {resolved && (
            <p className="mt-2.5 text-2xs font-medium text-[var(--done,var(--status-done))]">
              Resolved {item.resolvedAt ? ago(item.resolvedAt) : ""}
              {settledNote(item) && ` · ${settledNote(item)}`}
            </p>
          )}
        </div>
      )}
    </article>
  );
}
