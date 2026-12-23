import {
  type InboxItem,
  type InboxItemKind,
  InboxSettlement,
  isKnownInboxItemKind,
} from "@codeden/contracts";
import { Link, useRouter } from "@tanstack/react-router";
import { ArrowUpRight, CircleDot, GitPullRequest } from "lucide-react";
import type * as React from "react";
import { AfInboxCard } from "@/components/af/af-inbox-card";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { ApprovalCard } from "@/components/thread/cards/approval-card";
import { QuestionCard } from "@/components/thread/cards/question-card";
import { Markdown } from "@/components/thread/markdown";
import { AuthoritySummary } from "@/components/ui/authority";
import { Badge, type DsStatusTone } from "@/components/ui/badge";
import {
  BotCharacter,
  type BotCharacterState,
  type BotSilhouette,
} from "@/components/ui/bot-character";
import { Button } from "@/components/ui/button";
import type { KeyValueItem } from "@/components/ui/card";
import type { DsIconName } from "@/components/ui/ds-icon";
import { Skeleton } from "@/components/ui/skeleton";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { isAfInboxItem, isBudgetAlert } from "@/lib/inbox";
import { platform } from "@/lib/platform";
import { useProject, useTranscript } from "@/lib/queries";
import { hasLoadedRootTurn, type TranscriptState } from "@/lib/transcript/reducer";
import { cn } from "@/lib/utils";
import { FactoryInboxCard, factoryInboxKind, isFactoryNotice } from "./factory-inbox";
import { InboxActions, PrReviewStatus } from "./inbox-actions";
import { TriageCard } from "./triage-card";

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

function MirroredRequest({ item }: { item: InboxItem }) {
  const router = useRouter({ warn: false });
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
    return (
      <ApprovalCard
        item={mirrored}
        sessionId={item.sessionId}
        compact
        plan={plan}
        scopeRevision={item.updatedAt}
        onRevisionDraftReady={(targetSessionId) => {
          void router?.navigate({
            to: "/sessions/$sessionId",
            params: { sessionId: targetSessionId },
          });
        }}
      />
    );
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

function settledNote(item: InboxItem): string | null {
  const parsed = InboxSettlement.safeParse(item.resolution);
  return parsed.success ? parsed.data.note : null;
}

export function inboxEntryId(itemId: string): string {
  return `inbox-item-${itemId}`;
}

export const FOCUSED_ENTRY =
  "rounded-xl ring-2 ring-primary/50 ring-offset-4 ring-offset-background";

export interface InboxKindMeta {
  tone: DsStatusTone;
  icon: DsIconName;
  label: string;
  opensOn: string;
  resolvesVia: string;
  botState: BotCharacterState;
  silhouette: BotSilhouette;
}

export const INBOX_KIND_SPEC: Record<InboxItemKind, InboxKindMeta> = {
  pr_review: {
    tone: "done",
    icon: "ready",
    label: "pr_review",
    opensOn: "All required checks pass and PR is ready",
    resolvesVia: "Review and merge PR",
    botState: "READY_TO_MERGE",
    silhouette: "hex",
  },
  approval: {
    tone: "needs",
    icon: "needs",
    label: "approval",
    opensOn: "Run requested an approval gate",
    resolvesVia: "Approve or decline action",
    botState: "NEEDS_YOU",
    silhouette: "hex",
  },
  spec_approval: {
    tone: "needs",
    icon: "needs",
    label: "spec_approval",
    opensOn: "Spec draft awaits human confirmation",
    resolvesVia: "Approve spec or request revision",
    botState: "NEEDS_YOU",
    silhouette: "circle",
  },
  question: {
    tone: "needs",
    icon: "needs",
    label: "question",
    opensOn: "Worker paused on an explicit question",
    resolvesVia: "Select option or submit answer",
    botState: "NEEDS_YOU",
    silhouette: "circle",
  },
  triage: {
    tone: "needs",
    icon: "needs",
    label: "triage",
    opensOn: "PM classified an issue as ready",
    resolvesVia: "Accept or decline triage",
    botState: "NEEDS_YOU",
    silhouette: "circle",
  },
  run_failed: {
    tone: "failed",
    icon: "blocked",
    label: "run_failed",
    opensOn: "Run stopped with a failure status",
    resolvesVia: "Retry, cancel, or inspect failure",
    botState: "BLOCKED",
    silhouette: "shield",
  },
  attach_failed: {
    tone: "failed",
    icon: "blocked",
    label: "attach_failed",
    opensOn: "Could not attach to target session",
    resolvesVia: "Reconnect or close session",
    botState: "BLOCKED",
    silhouette: "shield",
  },
  attach_stalled: {
    tone: "needs",
    icon: "needs",
    label: "attach_stalled",
    opensOn: "진전 없는 턴이 이어져 워커 연결이 멈춤",
    resolvesVia: "다시 붙이기 실행 또는 작업 상태 변경",
    botState: "NEEDS_YOU",
    silhouette: "shield",
  },
  conflict: {
    tone: "refusal",
    icon: "controller",
    label: "conflict",
    opensOn: "Parallel runs modified overlapping files",
    resolvesVia: "Choose winning branch or abort",
    botState: "PAUSED",
    silhouette: "tri",
  },
  setup_change: {
    tone: "refusal",
    icon: "controller",
    label: "setup_change",
    opensOn: "Configuration or scope boundary changed",
    resolvesVia: "Acknowledge setup diff",
    botState: "PAUSED",
    silhouette: "tri",
  },
  cleanup_failed: {
    tone: "refusal",
    icon: "controller",
    label: "cleanup_failed",
    opensOn: "Worktree or process cleanup needs reconcile",
    resolvesVia: "Run af reconcile",
    botState: "PAUSED",
    silhouette: "tri",
  },
  spot_check: {
    tone: "done",
    icon: "ready",
    label: "spot_check",
    opensOn: "Completed run queued for spot check",
    resolvesVia: "Confirm or reopen",
    botState: "READY_TO_MERGE",
    silhouette: "hex",
  },
  automation_result: {
    tone: "idle",
    icon: "idle",
    label: "automation_result",
    opensOn: "Scheduled automation finished",
    resolvesVia: "Review and dismiss notice",
    botState: "IDLE",
    silhouette: "cloud",
  },
  message: {
    tone: "idle",
    icon: "idle",
    label: "message",
    opensOn: "Bot posted an unverified summary note",
    resolvesVia: "Dismiss notice",
    botState: "IDLE",
    silhouette: "circle",
  },
};

export function inboxKindMeta(kind: InboxItem["kind"]): InboxKindMeta & { known: boolean } {
  return isKnownInboxItemKind(kind)
    ? { ...INBOX_KIND_SPEC[kind], known: true }
    : { ...INBOX_KIND_SPEC.message, known: false };
}

export function InboxEntry({
  item,
  focused = false,
  selected = false,
  staggerIndex,
  onSelect,
  onOpenDetail,
}: {
  item: InboxItem;
  focused?: boolean;
  selected?: boolean;
  staggerIndex?: number;
  onSelect?: () => void;
  onOpenDetail?: () => void;
}) {
  const project = useProject(item.projectId);
  const { lang, t } = useI18n();
  const resolved = item.status !== "open";
  const isAfItem = isAfInboxItem(item);
  const mirrors = item.kind === "approval" || item.kind === "question";
  const kindMeta = inboxKindMeta(item.kind);

  const verifiedRows: KeyValueItem[] = [
    ...(item.pr
      ? [
          {
            key: "pr",
            label: t("inbox.pullRequest"),
            value: <span className="mono">#{item.pr.number}</span>,
          },
        ]
      : []),
    ...(item.issue
      ? [
          {
            key: "issue",
            label: t("inbox.kvIssue"),
            value: <span className="mono">#{item.issue.number}</span>,
          },
        ]
      : []),
  ];

  const staggerStyle =
    !resolved && staggerIndex !== undefined && staggerIndex > 0
      ? ({ animationDelay: `${Math.min(staggerIndex, 8) * 32}ms` } as React.CSSProperties)
      : undefined;

  return (
    <article
      id={inboxEntryId(item.id)}
      style={staggerStyle}
      className={cn(
        resolved ? "opacity-60" : "ds-card-enter",
        focused && FOCUSED_ENTRY,
        selected &&
          !focused &&
          "rounded-[var(--r-xl,16px)] ring-1 ring-[color-mix(in_oklch,var(--fg)_26%,transparent)] ring-offset-2 ring-offset-background",
      )}
      data-kind={item.kind}
      data-source={isAfItem ? "af" : "agent"}
      data-focused={focused || undefined}
      data-selected={selected || undefined}
      onMouseDown={onSelect}
      onFocusCapture={onSelect}
    >
      <div className="mb-1.5 flex flex-wrap items-center gap-2 text-2xs text-muted-foreground">
        <BotCharacter
          seed={item.sessionId ?? item.projectId ?? item.id}
          state={kindMeta.botState}
          silhouette={kindMeta.silhouette}
          size={20}
          ground="bg"
        />
        {project && <ProjectTile project={project} />}
        <span className="font-medium text-foreground/80">{project?.name ?? t("inbox.global")}</span>
        <span className="text-muted-foreground/40">·</span>
        <span className="tabular-nums">{ago(item.createdAt, lang)}</span>
        {kindMeta.known && (
          <Badge tone={kindMeta.tone} icon={kindMeta.icon}>
            {kindMeta.label}
          </Badge>
        )}
        <span className="badge plain" style={{ "--tone": "var(--idle)" } as React.CSSProperties}>
          {isAfItem ? t("inbox.badgeAf") : t("inbox.badgeNotice")}
        </span>
        {item.priority === "high" && <Badge tone="failed">{t("inbox.high")}</Badge>}
        <span className="ml-auto flex items-center gap-2">
          {onOpenDetail && (
            <Button
              type="button"
              size="xs"
              variant="outline"
              data-testid={`inbox-open-detail-${item.id}`}
              onClick={(e) => {
                e.stopPropagation();
                onOpenDetail();
              }}
              className="min-h-11 xl:hidden"
            >
              상세 검토
            </Button>
          )}
          {item.issue && (
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                if (item.issue) platform.openExternal(item.issue.url);
              }}
              className="flex items-center gap-1 font-mono hover:text-foreground"
            >
              <CircleDot className="size-3 text-status-done" />#{item.issue.number}
            </button>
          )}
          {item.pr && (
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                if (item.pr) platform.openExternal(item.pr.url);
              }}
              className="flex items-center gap-1 font-mono hover:text-foreground"
            >
              <GitPullRequest className="size-3 text-status-done" />#{item.pr.number}
            </button>
          )}
          {item.sessionId && (
            <Link
              to="/sessions/$sessionId"
              params={{ sessionId: item.sessionId }}
              onClick={(e) => e.stopPropagation()}
              className="flex items-center gap-0.5 hover:text-foreground"
            >
              {t("inbox.sessionLink")} <ArrowUpRight className="size-3" />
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
        <div
          className={cn(
            "space-y-2.5 rounded-[var(--r-xl,16px)] bg-[var(--s1,var(--card))] px-4 py-3.5 transition-[background-color,transform,box-shadow] duration-[var(--dur-2)] ease-[var(--e-spring)] hover:-translate-y-px hover:bg-[var(--s2)]/45 hover:shadow-[var(--lift-2)]",
            kindMeta.tone === "needs" && !resolved ? "ds-amber-rim" : "ds-lift-1",
          )}
        >
          <h3 className="text-[14px] font-semibold tracking-tight text-foreground">{item.title}</h3>
          {verifiedRows.length > 0 && (
            <AuthoritySummary heading={t("inbox.verifiedMetadata")} items={verifiedRows} />
          )}
          {item.body &&
            (item.kind === "setup_change" ? (
              <div className="rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--surface))] px-3 py-2 text-[13px]">
                <Markdown>{item.body}</Markdown>
              </div>
            ) : item.kind === "message" && !isBudgetAlert(item) && !isFactoryNotice(item) ? (
              <div className="bot-prose" data-slot="bot-prose" data-authority="untrusted-bot-text">
                <span className="bh">{t("inbox.agentReportUnverified")}</span>
                <p className="m-0 whitespace-pre-wrap break-words">{item.body}</p>
              </div>
            ) : (
              <p className="whitespace-pre-wrap break-words text-[13px] leading-relaxed text-muted-foreground">
                {item.body}
              </p>
            ))}
          {item.kind === "pr_review" && !resolved && <PrReviewStatus item={item} />}
          {!resolved && !mirrors && !isAfItem && (
            <div className="flex flex-wrap items-center gap-2 pt-0.5">
              <InboxActions item={item} />
            </div>
          )}
          {resolved && (
            <p className="text-2xs font-medium text-[var(--done,var(--status-done))]">
              {t("inbox.resolved", {
                ago: item.resolvedAt ? ago(item.resolvedAt, lang) : "",
              }).trim()}
              {settledNote(item) && ` · ${settledNote(item)}`}
            </p>
          )}
        </div>
      )}
    </article>
  );
}
