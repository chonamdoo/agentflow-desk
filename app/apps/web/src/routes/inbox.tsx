import type { ApprovalDecision, InboxItem, InboxItemKind } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useRouter } from "@tanstack/react-router";
import { AlertTriangle, ArrowDown, ArrowLeft, ShieldCheck } from "lucide-react";
import type * as React from "react";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { EmptyState, SectionLabel } from "@/components/common/bits";
import { listQueryFailed, QueryErrorAlert } from "@/components/common/query-error-alert";
import {
  ApprovalReviewDetail,
  resolveSafeApprovalTarget,
} from "@/components/inbox/approval-review-detail";
import { type DecisionFailures, InboxBotApprovals } from "@/components/inbox/bot-approvals";
import { DismissView, useBulkDismiss } from "@/components/inbox/bulk-dismiss";
import { InboxEmptyState } from "@/components/inbox/inbox-empty-state";
import {
  FOCUSED_ENTRY,
  INBOX_KIND_SPEC,
  InboxEntry,
  inboxEntryId,
  inboxKindMeta,
} from "@/components/inbox/inbox-entry";
import {
  NaraNote,
  NaraSent,
  type NaraSentItem,
  NaraSift,
  type NaraSiftItem,
} from "@/components/nara";
import { ConflictCard } from "@/components/project/conflict-card";
import {
  countWaiting,
  LIVE_BOTS,
  useBotApprovals,
  useOpenConflicts,
  usePendingToolApprovals,
  withToolApprovals,
} from "@/components/shell/sidebar/sidebar-bots";
import { AuthoritySummary } from "@/components/ui/authority";
import { Badge } from "@/components/ui/badge";
import { BotCharacter } from "@/components/ui/bot-character";
import { Button } from "@/components/ui/button";
import type { KeyValueItem } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { isMockMode, useClient } from "@/lib/api";
import { ago } from "@/lib/format";
import { type MessageKey, useI18n } from "@/lib/i18n";
import {
  groupInbox,
  type InboxFilter,
  inboxCounts,
  isAfInboxItem,
  recentInboxItems,
  splitForDismiss,
} from "@/lib/inbox";
import { snapshotKey, useProject, useSnapshot, useTranscript } from "@/lib/queries";
import {
  fetchSessionToolApprovals,
  sessionToolApprovalsKey,
  submitSessionToolApprovalDecision,
  toApprovalRequestItem,
} from "@/lib/tool-approvals";
import { hasLoadedRootTurn } from "@/lib/transcript/reducer";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { useConnectionStore } from "@/stores/connection";
import { PageHeader } from "./page-header";

const NO_ITEMS: InboxItem[] = [];

const conflictFilters: ReadonlySet<InboxFilter> = new Set(["all", "asks"]);

const FILTERS: { id: InboxFilter; labelKey: MessageKey }[] = [
  { id: "all", labelKey: "inbox.filterAll" },
  { id: "asks", labelKey: "inbox.filterAsks" },
  { id: "reviews", labelKey: "inbox.filterReviews" },
  { id: "problems", labelKey: "inbox.filterProblems" },
];

const CANONICAL_INBOX_KINDS: readonly InboxItemKind[] = [
  "pr_review",
  "approval",
  "spec_approval",
  "question",
  "run_failed",
  "conflict",
  "setup_change",
  "cleanup_failed",
  "message",
];

const failedRuns = (n: number) => `${n} failed run${n === 1 ? "" : "s"}`;

function DismissFailedRuns({ items }: { items: InboxItem[] }) {
  const { t } = useI18n();
  const dismiss = useBulkDismiss(failedRuns);
  const notices = splitForDismiss(items).dismiss;
  if (notices.length < 2) return null;
  return (
    <Button
      size="sm"
      variant="ghost"
      className="ml-auto h-6 px-2 text-2xs text-muted-foreground"
      onClick={() => dismiss.mutate(notices)}
      disabled={dismiss.isPending}
    >
      {t("inbox.dismissAll")}
    </Button>
  );
}

function InboxLoading() {
  const { t } = useI18n();
  return (
    <div role="status" aria-label={t("inbox.loadingAria")} aria-busy className="space-y-5">
      <Skeleton className="h-3 w-28" />
      <Skeleton className="h-24 w-full rounded-xl" />
      <Skeleton className="h-24 w-full rounded-xl" />
      <Skeleton className="h-24 w-full rounded-xl" />
    </div>
  );
}

function InboxApprovalInspectorDetail({
  item,
  sessions,
  onFallbackToList,
}: {
  readonly item: InboxItem;
  readonly sessions: readonly { id: string; projectId: string | null }[];
  readonly onFallbackToList: () => void;
}) {
  const router = useRouter({ warn: false });
  const queryClient = useQueryClient();
  const disconnected = useConnectionStore((s) => s.disconnected);
  const safeTarget = resolveSafeApprovalTarget(item, sessions);
  const targetSessionId = safeTarget.kind === "detail" ? safeTarget.sessionId : undefined;

  const { data: toolApprovals = [] } = useQuery({
    queryKey: sessionToolApprovalsKey(targetSessionId ?? ""),
    queryFn: () => fetchSessionToolApprovals(targetSessionId ?? ""),
    enabled: Boolean(targetSessionId) && !isMockMode,
    refetchOnWindowFocus: true,
  });

  const { transcript, focusedTranscript } = useTranscript(targetSessionId, {
    turns: 1,
    ...(item.itemId ? { item: item.itemId } : {}),
  });
  const source =
    hasLoadedRootTurn(transcript, item.itemId ?? undefined) || !focusedTranscript
      ? transcript
      : focusedTranscript;
  const mirrored = item.itemId ? source?.items[item.itemId]?.item : undefined;

  const matchedToolApproval =
    safeTarget.kind === "detail"
      ? toolApprovals.find(
          (rec) =>
            rec.requestId === safeTarget.requestId ||
            item.id === `tool-approval:${rec.approvalId}` ||
            (Boolean(item.itemId) && rec.approvalId === item.itemId),
        )
      : undefined;

  const approvalItem = matchedToolApproval
    ? toApprovalRequestItem(matchedToolApproval)
    : mirrored?.kind === "approval_request"
      ? mirrored
      : null;

  const handleDecide =
    matchedToolApproval && targetSessionId
      ? (decision: ApprovalDecision) =>
          submitSessionToolApprovalDecision(queryClient, matchedToolApproval, decision)
      : undefined;

  return (
    <ApprovalReviewDetail
      inboxItem={item}
      approvalItem={approvalItem}
      approvalId={matchedToolApproval?.approvalId ?? null}
      actionHash={matchedToolApproval?.actionHash ?? null}
      onDecide={handleDecide}
      sessions={sessions}
      disconnected={disconnected}
      onFallbackToList={() => onFallbackToList()}
      onRevisionDraftReady={(sid) => {
        void router?.navigate({
          to: "/sessions/$sessionId",
          params: { sessionId: sid },
        });
      }}
    />
  );
}

function InboxInspector({
  item,
  openItems,
  sessions,
  mobileDetailOpen,
  onCloseMobileDetail,
  onFallbackToList,
  onSelectNext,
}: {
  item: InboxItem | undefined;
  openItems: InboxItem[];
  sessions: readonly { id: string; projectId: string | null }[];
  mobileDetailOpen: boolean;
  onCloseMobileDetail: () => void;
  onFallbackToList: () => void;
  onSelectNext: () => void;
}) {
  const project = useProject(item?.projectId);
  const { lang, t } = useI18n();
  const kindCounts = new Map<InboxItem["kind"], number>();
  for (const entry of openItems) {
    kindCounts.set(entry.kind, (kindCounts.get(entry.kind) ?? 0) + 1);
  }

  const spec = item ? inboxKindMeta(item.kind) : null;
  const isAf = item ? isAfInboxItem(item) : false;
  const afPayload = item
    ? (item.resolution as unknown as { af?: Record<string, unknown> })?.af
    : undefined;
  const op = typeof afPayload?.op === "string" ? afPayload.op : null;

  const kvItems: KeyValueItem[] =
    item && spec
      ? [
          {
            key: "kind",
            label: t("inbox.kvKind"),
            value: spec.known ? <span className="mono">{spec.label}</span> : t("inbox.badgeNotice"),
          },
          {
            key: "source",
            label: t("inbox.kvSource"),
            value: isAf ? t("inbox.sourceAf") : t("inbox.sourceAgent"),
          },
          {
            key: "project",
            label: t("inbox.kvProject"),
            value: project?.name ?? t("inbox.global"),
          },
          { key: "status", label: t("inbox.kvStatus"), value: item.status },
          { key: "priority", label: t("inbox.kvPriority"), value: item.priority },
          { key: "created", label: t("inbox.kvOpened"), value: ago(item.createdAt, lang) },
          ...(spec.known
            ? [
                { key: "opens", label: t("inbox.kvOpensOn"), value: t(spec.opensOn) },
                { key: "resolves", label: t("inbox.kvResolvesVia"), value: t(spec.resolvesVia) },
              ]
            : []),
          ...(op
            ? [
                {
                  key: "op",
                  label: t("inbox.kvLedgerOp"),
                  value: <span className="mono">{op}</span>,
                },
              ]
            : []),
          ...(item.pr
            ? [
                {
                  key: "pr",
                  label: t("inbox.kvPr"),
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
        ]
      : [];

  const isNeedsAttention = spec?.tone === "needs" && item?.status === "open";

  return (
    <section
      data-testid="inbox-inspector"
      aria-label={t("inbox.inspectorTitle")}
      onKeyDown={(e) => {
        if (e.key === "Escape" && mobileDetailOpen && e.target === e.currentTarget) {
          onCloseMobileDetail();
        }
      }}
      className={cn(
        "ds-drawer-enter space-y-4 rounded-[var(--r-xl)] bg-[var(--card)] p-4 xl:sticky xl:top-5",
        isNeedsAttention ? "shadow-[var(--lift-2)]" : "shadow-[var(--lift-1)]",
        mobileDetailOpen ? "block" : "hidden xl:block",
      )}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2">
          {mobileDetailOpen && (
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="inbox-detail-back-btn"
              onClick={onCloseMobileDetail}
              className="nara-focus-inset min-h-11 min-w-11 shrink-0 xl:hidden"
            >
              <ArrowLeft className="size-4" />
              <span>{lang === "ko" ? "목록으로" : "Back to list"}</span>
            </Button>
          )}
          <span className="t-kicker text-[var(--fg3)]">{t("inbox.inspectorTitle")}</span>
        </div>
        <span
          data-testid="inbox-inspector-af-badge"
          className="badge plain"
          style={{ "--tone": "var(--idle)" } as React.CSSProperties}
        >
          {t("inbox.badgeAf")}
        </span>
      </div>

      {item && spec ? (
        <div key={item.id} className="ds-card-enter space-y-3">
          {item.kind === "approval" && item.status === "open" && (
            <InboxApprovalInspectorDetail
              item={item}
              sessions={sessions}
              onFallbackToList={onFallbackToList}
            />
          )}
          <div className="flex items-center gap-2.5">
            <BotCharacter
              seed={item.sessionId ?? item.projectId ?? item.id}
              state={spec.botState}
              silhouette={spec.silhouette}
              size={32}
              ground="s1"
            />
            <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
              {spec.known && (
                <Badge tone={spec.tone} icon={spec.icon}>
                  {spec.label}
                </Badge>
              )}
              <span
                className="badge plain"
                style={{ "--tone": "var(--idle)" } as React.CSSProperties}
              >
                {isAf ? t("inbox.badgeAf") : t("inbox.badgeNotice")}
              </span>
            </div>
          </div>

          <AuthoritySummary heading={t("inbox.verifiedSummary")} items={kvItems} />

          <div className="bot-prose" data-slot="bot-prose" data-authority="untrusted-bot-text">
            <span className="bh">{t("inbox.authorityBoundary")}</span>
            <p className="m-0">{item.body?.trim() ? item.body : t("inbox.authorityBody")}</p>
          </div>

          <div className="flex flex-wrap items-center gap-2 pt-1">
            <Button
              size="xs"
              variant="outline"
              onClick={() =>
                document
                  .getElementById(inboxEntryId(item.id))
                  ?.scrollIntoView({ block: "center", behavior: "smooth" })
              }
            >
              <ArrowDown className="size-3" />
              {t("inbox.focusInQueue")}
            </Button>
            {openItems.length > 1 && (
              <Button size="xs" variant="ghost" onClick={onSelectNext}>
                {t("inbox.nextWaiting")}
              </Button>
            )}
          </div>
        </div>
      ) : (
        <p className="text-xs leading-relaxed text-[var(--fg3)]">{t("inbox.inspectorEmpty")}</p>
      )}

      <div
        className="border-t border-[var(--line,var(--border))] pt-3"
        data-testid="inbox-kind-breakdown"
      >
        <div className="mb-2 t-kicker text-[var(--fg4)]">{t("inbox.kindsHeading")}</div>
        <div className="flex flex-wrap gap-1.5">
          {CANONICAL_INBOX_KINDS.map((kind) => {
            const count = kindCounts.get(kind) ?? 0;
            const meta = INBOX_KIND_SPEC[kind];
            return (
              <span
                key={kind}
                data-inbox-kind={kind}
                className="chip"
                style={
                  count > 0
                    ? ({ "--tone": `var(--${meta.tone})` } as React.CSSProperties)
                    : undefined
                }
              >
                <span className="mono">{meta.label}</span>
                <span className="mono tabular-nums opacity-75">{count}</span>
              </span>
            );
          })}
        </div>
      </div>
    </section>
  );
}

export function InboxPage({ focusItemId }: { focusItemId?: string }) {
  const { data: snapshot } = useSnapshot();
  const { lang, t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const router = useRouter({ warn: false });
  const disconnected = useConnectionStore((s) => s.disconnected);
  const loaded = snapshot !== undefined;
  const sessions = snapshot?.sessions ?? [];
  const approvalsQuery = usePendingToolApprovals();
  const pendingToolApprovals = approvalsQuery.data ?? [];
  const botApprovalsQuery = useBotApprovals();
  const botCards = botApprovalsQuery.data ?? [];
  const [decisionFailures, setDecisionFailures] = useState<DecisionFailures>({});
  const toolApprovalsFailed = listQueryFailed(approvalsQuery);
  const botApprovalsFailed = listQueryFailed(botApprovalsQuery);
  const approvalsFailed = toolApprovalsFailed || botApprovalsFailed;
  const approvalsLoading =
    (!isMockMode && approvalsQuery.isPending && !toolApprovalsFailed) ||
    (LIVE_BOTS && botApprovalsQuery.isPending && !botApprovalsFailed);
  const items = withToolApprovals(snapshot?.inbox ?? NO_ITEMS, pendingToolApprovals, sessions);
  const [filter, setFilter] = useState<InboxFilter>("all");
  const [viewMode, setViewMode] = useState<"list" | "sift" | "sent">("list");
  const [siftIndex, setSiftIndex] = useState(0);
  const [siftDecisions, setSiftDecisions] = useState<Record<string, string>>({});
  const [siftApplying, setSiftApplying] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(focusItemId ?? null);
  const [mobileDetailOpen, setMobileDetailOpen] = useState(false);
  const lastSelectTriggerRef = useRef<HTMLElement | null>(null);
  const conflicts = useOpenConflicts();
  const conflictList = conflicts.data ?? [];
  const groups = groupInbox(items, filter);
  const counts = inboxCounts(items, conflictList.length + botCards.length);
  const resolved = recentInboxItems(items, filter);
  const countKnown = (f: InboxFilter) =>
    loaded &&
    !(conflictFilters.has(f) && (conflicts.isPending || approvalsLoading || approvalsFailed));
  const conflictsShown = conflictFilters.has(filter);
  const showConflicts = conflictsShown && conflictList.length > 0;
  const showApprovalsError = conflictsShown && approvalsFailed;
  const showBotApprovals =
    conflictsShown &&
    (botCards.length > 0 || Object.values(decisionFailures).some((failure) => !failure.cardOnly));
  const nothingListed = groups.length === 0 && !showConflicts && !showBotApprovals;
  const body =
    !loaded || (nothingListed && conflictsShown && (conflicts.isPending || approvalsLoading))
      ? "loading"
      : !nothingListed
        ? "list"
        : conflictsShown && conflicts.isError
          ? "conflicts-error"
          : showApprovalsError
            ? "approvals-error"
            : "empty";

  useEffect(() => {
    if (focusItemId) {
      setFilter("all");
      setSelectedId(focusItemId);
    }
  }, [focusItemId]);

  const viewItems = body === "list" ? groups.flatMap((g) => g.items) : NO_ITEMS;
  const selectedItem =
    viewItems.find((i) => i.id === selectedId) ??
    resolved.find((i) => i.id === selectedId) ??
    viewItems[0] ??
    resolved[0];
  const showMobileDetail = mobileDetailOpen && selectedItem?.id === selectedId;
  const { drawerNav } = useViewport();
  const empty = body === "empty" && !selectedItem && !drawerNav;
  const meta = countKnown("all")
    ? t("inbox.waitingMeta", { count: countWaiting(items, conflictList, botCards.length) })
    : approvalsFailed
      ? t("inbox.countUnavailable")
      : t("inbox.loading");

  const focusRendered =
    focusItemId !== undefined &&
    [
      ...(body === "list" && showConflicts ? conflictList.map((c) => c.id) : []),
      ...(body === "list" ? groups.flatMap((g) => g.items.map((i) => i.id)) : []),
      ...resolved.map((i) => i.id),
    ].includes(focusItemId);

  useEffect(() => {
    if (!focusItemId || !focusRendered) return;
    const frame = requestAnimationFrame(() =>
      document
        .getElementById(inboxEntryId(focusItemId))
        ?.scrollIntoView({ block: "center", behavior: "smooth" }),
    );
    return () => cancelAnimationFrame(frame);
  }, [focusItemId, focusRendered]);

  const alsoStaying = [
    ...(showBotApprovals
      ? botCards.map((c) => ({ id: c.cardId, title: `${c.botName}: ${c.descriptor.tool}` }))
      : []),
    ...(body === "list" && showConflicts
      ? conflictList.map((c) => ({ id: c.id, title: `Already running: ${c.request.purpose}` }))
      : []),
  ];

  const retryApprovals = () => {
    if (toolApprovalsFailed) void approvalsQuery.refetch();
    if (botApprovalsFailed) void botApprovalsQuery.refetch();
  };

  const handleOpenDetail = (itemId: string) => {
    lastSelectTriggerRef.current =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setSelectedId(itemId);
    setMobileDetailOpen(true);
  };

  const handleCloseMobileDetail = () => {
    const targetId = selectedItem?.id ?? selectedId;
    setMobileDetailOpen(false);
    requestAnimationFrame(() => {
      const trigger = lastSelectTriggerRef.current;
      if (trigger?.isConnected) {
        trigger.focus();
        return;
      }
      if (targetId) {
        document.getElementById(inboxEntryId(targetId))?.focus();
      }
    });
  };

  const handleFallbackToList = () => {
    setSelectedId(null);
    setMobileDetailOpen(false);
  };

  const handleSelectNext = () => {
    if (viewItems.length === 0) return;
    const currentIndex = selectedItem
      ? viewItems.findIndex((entry) => entry.id === selectedItem.id)
      : -1;
    const next = viewItems[(currentIndex + 1) % viewItems.length];
    if (next) setSelectedId(next.id);
  };

  const siftItems: NaraSiftItem[] = viewItems.map((entry) => {
    const spec = inboxKindMeta(entry.kind);
    return {
      id: entry.id,
      title: entry.title,
      summary: entry.body?.trim() || undefined,
      aiGuess: spec.known ? spec.label : undefined,
      reason: ago(entry.createdAt, lang),
      decision: siftDecisions[entry.id],
    };
  });

  const sentItems: NaraSentItem[] = resolved.map((entry) => {
    const isFailed = entry.kind === "run_failed" || entry.kind === "attach_failed";
    const status = entry.status === "dismissed" ? "recalled" : isFailed ? "failed" : "sent";
    const sessionId = entry.sessionId;
    return {
      id: entry.id,
      recipient: entry.projectId
        ? (sessions.find((s) => s.projectId === entry.projectId)?.title ?? entry.projectId)
        : t("inbox.global"),
      subject: entry.title,
      status,
      timeLabel: ago(entry.resolvedAt ?? entry.updatedAt, lang),
      reason: isFailed ? entry.body?.trim() || undefined : undefined,
      recallable: false,
      onResend:
        isFailed && sessionId
          ? () => {
              void router?.navigate({
                to: "/sessions/$sessionId",
                params: { sessionId },
              });
            }
          : undefined,
    };
  });

  const protectedKinds: ReadonlySet<InboxItem["kind"]> = new Set([
    "approval",
    "spec_approval",
    "question",
    "pr_review",
  ]);

  const handleBulkApplySift = async () => {
    if (disconnected || siftApplying) return;
    const decided = viewItems.filter((entry) => {
      const choice = siftDecisions[entry.id];
      return choice === "고르기" || choice === "빼기";
    });
    if (decided.length === 0) return;
    setSiftApplying(true);
    const failedDecisions: Record<string, string> = {};
    let changed = false;
    let needsListReview: string | null = null;
    try {
      for (const entry of decided) {
        const choice = siftDecisions[entry.id];
        if (!choice) continue;
        if (isAfInboxItem(entry) || protectedKinds.has(entry.kind)) {
          needsListReview = entry.id;
          continue;
        }
        try {
          await client.resolveInbox(entry.id, {
            status: choice === "빼기" ? "dismissed" : "resolved",
          });
          changed = true;
        } catch (error) {
          failedDecisions[entry.id] = choice;
          toast.error(lang === "ko" ? "일부 항목을 반영하지 못했어요" : "Couldn't apply an item", {
            description: error instanceof Error ? error.message : undefined,
          });
        }
      }
      if (changed) {
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
      }
      setSiftDecisions(failedDecisions);
      setSiftIndex(0);
      if (needsListReview) {
        setSelectedId(needsListReview);
        setViewMode("list");
      }
    } finally {
      setSiftApplying(false);
    }
  };

  return (
    <>
      {!empty && (
        <PageHeader
          icon={<ShieldCheck />}
          title={t("inbox.title")}
          meta={meta}
          actions={<DismissView items={viewItems} alsoStaying={alsoStaying} />}
        />
      )}
      <div className="min-h-0 flex-1 overflow-y-auto scroll-pb-14 scroll-thin">
        <div className="mx-auto flex min-h-full w-full max-w-6xl flex-col px-4 pt-5 pb-8 sm:px-[calc(var(--s6u)+2*var(--border-hairline))] sm:pt-[calc(var(--s5u)-var(--border-hairline))]">
          {disconnected && (
            <NaraNote
              tone="offline"
              title={lang === "ko" ? "오프라인 상태예요" : "You're offline"}
              reason={
                lang === "ko"
                  ? "연결이 복구될 때까지 결정을 보낼 수 없어요."
                  : "Decisions are locked until the connection returns."
              }
              className="mb-4"
            />
          )}
          <div
            className={cn(
              "grid flex-1 gap-6",
              viewMode === "list" &&
                selectedItem &&
                "xl:grid-cols-[minmax(0,1fr)_340px] xl:items-start",
            )}
          >
            <div
              className={cn(
                "flex min-w-0 flex-col",
                viewMode === "list" && showMobileDetail && "hidden xl:flex",
              )}
            >
              <div
                className="mb-5 flex flex-wrap items-center gap-x-3 font-[family-name:var(--set-font)] tracking-[var(--set-tracking)] border-b border-[var(--line)] sm:gap-x-[calc(var(--s6u)-var(--border-hairline))]"
                data-testid="inbox-filter-bar"
              >
                {FILTERS.map((f) => {
                  const active = filter === f.id;
                  return (
                    <button
                      key={f.id}
                      type="button"
                      aria-pressed={active}
                      onClick={() => {
                        setFilter(f.id);
                        setMobileDetailOpen(false);
                      }}
                      className={cn(
                        "nara-focus-inset ds-press min-h-[calc(var(--sz-control-lg)-2*var(--border-hairline))] min-w-[var(--sz-control-md)] rounded-[var(--r-sm)] px-[calc(var(--s1u)-var(--border-hairline))] text-[length:var(--t-body)] whitespace-nowrap pointer-coarse:min-h-11 pointer-coarse:min-w-11",
                        active
                          ? "bg-[var(--sel)] font-[number:var(--interface-active-weight)] text-[var(--fg)]"
                          : "font-[number:var(--interface-action-weight)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
                      )}
                    >
                      <span>{t(f.labelKey)}</span>
                      {countKnown(f.id) && <span className="sr-only">{counts[f.id]}</span>}
                    </button>
                  );
                })}
                <div
                  className="ml-auto flex items-center gap-1 py-1"
                  data-testid="inbox-view-mode-switch"
                >
                  {(
                    [
                      { id: "list", label: lang === "ko" ? "목록" : "List" },
                      { id: "sift", label: lang === "ko" ? "모아 정하기" : "Sift" },
                      { id: "sent", label: lang === "ko" ? "보낸 것" : "Sent" },
                    ] as const
                  ).map((mode) => (
                    <button
                      key={mode.id}
                      type="button"
                      aria-pressed={viewMode === mode.id}
                      data-testid={`inbox-view-${mode.id}`}
                      onClick={() => setViewMode(mode.id)}
                      className={cn(
                        "nara-focus-inset rounded-[var(--r-md)] px-2.5 py-1 text-[length:var(--t-2xs)] font-medium pointer-coarse:min-h-11 pointer-coarse:min-w-11",
                        viewMode === mode.id
                          ? "bg-[var(--sel)] text-[var(--fg)]"
                          : "text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
                      )}
                    >
                      {mode.label}
                    </button>
                  ))}
                </div>
              </div>
              {viewMode === "sift" && (
                <div className="mb-6" data-testid="inbox-sift-view">
                  <NaraSift
                    items={siftItems}
                    activeIndex={siftIndex}
                    onActiveIndexChange={setSiftIndex}
                    onDecide={(id, decision) => {
                      setSiftDecisions((prev) => ({ ...prev, [id]: decision }));
                      if (siftIndex < siftItems.length - 1) setSiftIndex((prev) => prev + 1);
                    }}
                    onBulkApply={() => void handleBulkApplySift()}
                    offline={disconnected || siftApplying}
                    emptyText={lang === "ko" ? "정할 것이 없어요." : "Nothing left to sift."}
                  />
                </div>
              )}
              {viewMode === "sent" && (
                <div
                  className="mb-6 rounded-[var(--r-xl)] bg-[var(--card)] p-4 shadow-[var(--lift-1)]"
                  data-testid="inbox-sent-view"
                >
                  <NaraSent
                    items={sentItems}
                    offline={disconnected}
                    emptyText={
                      lang === "ko" ? "아직 보낸 결정이 없어요." : "No sent decisions yet."
                    }
                  />
                </div>
              )}
              {empty && (
                <div
                  className={cn(
                    "flex flex-wrap items-center justify-between gap-2",
                    filter !== "all" && "sr-only",
                  )}
                >
                  <h1 className="text-[length:var(--lh-title)] tracking-[var(--interface-heading-tracking)] leading-[var(--interface-leading)] font-bold text-fg">
                    {t("inbox.title")}
                  </h1>
                  <span className="sr-only">{meta}</span>
                  <span className="text-[length:var(--set-small-size)] tracking-[var(--set-tracking)] text-fg3">
                    {t("inbox.summary")}
                  </span>
                </div>
              )}
              {showApprovalsError && (
                <QueryErrorAlert
                  testId="inbox-approvals-error"
                  className="mb-5"
                  title={t("inbox.approvalsError")}
                  hint={t("inbox.approvalsErrorHint")}
                  retryLabel={t("inbox.retryApprovals")}
                  retrying={
                    (toolApprovalsFailed && approvalsQuery.isFetching) ||
                    (botApprovalsFailed && botApprovalsQuery.isFetching)
                  }
                  onRetry={retryApprovals}
                />
              )}
              {body === "list" && (
                <p className="mb-5 text-2xs text-muted-foreground">
                  {t("inbox.ruleBefore")} {t("inbox.ruleMid")} {t("inbox.ruleAfter")}
                </p>
              )}

              {viewMode === "list" &&
                (body === "loading" ? (
                  <InboxLoading />
                ) : body === "conflicts-error" ? (
                  <EmptyState
                    icon={<AlertTriangle />}
                    title={t("inbox.conflictsError")}
                    className="py-[var(--s9u)]"
                    action={
                      <Button
                        size="sm"
                        variant="outline"
                        onClick={() => void conflicts.refetch()}
                        disabled={conflicts.isFetching}
                      >
                        {t("inbox.tryAgain")}
                      </Button>
                    }
                  >
                    {conflicts.error?.message}
                  </EmptyState>
                ) : body === "approvals-error" ? null : body === "empty" ? (
                  <InboxEmptyState filter={filter} sessions={sessions} />
                ) : (
                  <div className="space-y-[var(--s7u)]">
                    {showBotApprovals && (
                      <InboxBotApprovals
                        cards={botCards}
                        failures={decisionFailures}
                        onFailures={setDecisionFailures}
                      />
                    )}
                    {showConflicts && (
                      <section>
                        <SectionLabel className="mb-3">
                          {t("inbox.conflictsSection", { count: conflictList.length })}
                        </SectionLabel>
                        <div className="space-y-4">
                          {conflictList.map((c) => (
                            <div
                              key={c.id}
                              id={inboxEntryId(c.id)}
                              className={cn(c.id === focusItemId && FOCUSED_ENTRY)}
                              data-focused={c.id === focusItemId || undefined}
                            >
                              <ConflictCard conflict={c} />
                            </div>
                          ))}
                        </div>
                      </section>
                    )}
                    {groups.map((g) => (
                      <section key={g.id}>
                        <div className="mb-3 flex items-center gap-2">
                          <SectionLabel>
                            {t(`inbox.group.${g.id}`)} · {g.items.length}
                          </SectionLabel>
                          {g.id === "run_failed" && <DismissFailedRuns items={g.items} />}
                        </div>
                        <div className="space-y-5">
                          {g.items.map((item, idx) => (
                            <InboxEntry
                              key={item.id}
                              item={item}
                              focused={item.id === focusItemId}
                              selected={selectedItem?.id === item.id}
                              staggerIndex={idx}
                              onSelect={() => setSelectedId(item.id)}
                              onOpenDetail={() => handleOpenDetail(item.id)}
                            />
                          ))}
                        </div>
                      </section>
                    ))}
                  </div>
                ))}

              {viewMode === "list" && resolved.length > 0 && (
                <section className="mt-12">
                  <SectionLabel className="mb-3">{t("inbox.recentlyResolved")}</SectionLabel>
                  <div className="space-y-3">
                    {resolved.map((item) => (
                      <InboxEntry
                        key={item.id}
                        item={item}
                        focused={item.id === focusItemId}
                        selected={selectedItem?.id === item.id}
                        onSelect={() => setSelectedId(item.id)}
                        onOpenDetail={() => handleOpenDetail(item.id)}
                      />
                    ))}
                  </div>
                </section>
              )}
            </div>

            {viewMode === "list" && loaded && selectedItem && (
              <InboxInspector
                item={selectedItem}
                openItems={viewItems}
                sessions={sessions}
                mobileDetailOpen={showMobileDetail}
                onCloseMobileDetail={handleCloseMobileDetail}
                onFallbackToList={handleFallbackToList}
                onSelectNext={handleSelectNext}
              />
            )}
          </div>
        </div>
      </div>
    </>
  );
}
