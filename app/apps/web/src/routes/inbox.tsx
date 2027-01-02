import {
  type ApprovalDecision,
  type InboxItem,
  type InboxItemKind,
  isKnownInboxItemKind,
} from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useRouter } from "@tanstack/react-router";
import { AlertTriangle, ArrowDown, ArrowLeft, Check, SlidersHorizontal } from "lucide-react";
import type * as React from "react";
import { useCallback, useEffect, useRef, useState } from "react";
import { EmptyState, SectionLabel } from "@/components/common/bits";
import { InvisibleCharsWarning } from "@/components/common/invisible-chars-warning";
import { listQueryFailed, QueryErrorAlert } from "@/components/common/query-error-alert";
import { SecurityWarningBanner } from "@/components/common/security-warning-banner";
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
  inboxKindLabel,
  inboxKindMeta,
} from "@/components/inbox/inbox-entry";
import { NaraSheet } from "@/components/nara";
import { ConflictCard } from "@/components/project/conflict-card";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import {
  countWaiting,
  LIVE_BOTS,
  useBotApprovals,
  useOpenConflicts,
  usePendingToolApprovals,
  withToolApprovals,
} from "@/components/shell/sidebar/sidebar-bots";
import { findPlanBeforeApproval } from "@/components/thread/cards/plan-approval-card";
import { AuthoritySummary } from "@/components/ui/authority";
import { Badge } from "@/components/ui/badge";
import { BotCharacter } from "@/components/ui/bot-character";
import { Button } from "@/components/ui/button";
import type { KeyValueItem } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { isMockMode } from "@/lib/api";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import {
  groupInbox,
  type InboxFilter,
  isAfInboxItem,
  matchesUiInboxFilter,
  recentInboxItems,
  splitForDismiss,
  type UiInboxFilter,
} from "@/lib/inbox";
import { countInvisibleControlChars, formatVisibleApprovalText } from "@/lib/invisible-chars";
import { useProject, useSnapshot, useTranscript } from "@/lib/queries";
import {
  fetchSessionToolApprovals,
  normalizeSecurityWarning,
  sessionToolApprovalsKey,
  submitSessionToolApprovalDecision,
  toApprovalRequestItem,
} from "@/lib/tool-approvals";
import { hasLoadedRootTurn } from "@/lib/transcript/reducer";
import { cn } from "@/lib/utils";
import { useViewport, useWindowWidth } from "@/lib/viewport";
import { useConnectionStore } from "@/stores/connection";
import { useUiStore } from "@/stores/ui";

const NO_ITEMS: InboxItem[] = [];

const UI_FILTERS: { id: UiInboxFilter; labelKo: string; labelEn: string }[] = [
  { id: "all", labelKo: "모두", labelEn: "All" },
  { id: "approve", labelKo: "승인", labelEn: "Approve" },
  { id: "question", labelKo: "질문", labelEn: "Questions" },
  { id: "triage", labelKo: "모아 정하기", labelEn: "Triage" },
  { id: "merge", labelKo: "머지", labelEn: "Merge" },
];

const UI_FILTER_TO_EMPTY_FILTER: Record<UiInboxFilter, InboxFilter> = {
  all: "all",
  approve: "asks",
  question: "asks",
  triage: "asks",
  merge: "reviews",
};

const conflictUiFilters: ReadonlySet<UiInboxFilter> = new Set(["all", "approve"]);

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

  const planText =
    approvalItem?.action === "plan" ? findPlanBeforeApproval(source, item.itemId) : undefined;

  const handleDecide =
    matchedToolApproval && targetSessionId
      ? (decision: ApprovalDecision) =>
          submitSessionToolApprovalDecision(queryClient, matchedToolApproval, decision)
      : undefined;

  return (
    <ApprovalReviewDetail
      inboxItem={item}
      approvalItem={approvalItem}
      plan={planText}
      approvalId={matchedToolApproval?.approvalId ?? null}
      actionHash={matchedToolApproval?.actionHash ?? null}
      toolApproval={matchedToolApproval}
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
  const bindMobileSubpage = useCallback(
    (node: HTMLElement | null) => {
      if (!node || !mobileDetailOpen) return;
      useUiStore.getState().setMobileSubpageOpen(true);
      return () => {
        useUiStore.getState().setMobileSubpageOpen(false);
      };
    },
    [mobileDetailOpen],
  );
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
            value: isKnownInboxItemKind(item.kind) ? (
              <span className="mono">{inboxKindLabel(item.kind, lang)}</span>
            ) : (
              t("inbox.badgeNotice")
            ),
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
      ref={bindMobileSubpage}
      data-testid="inbox-inspector"
      aria-label={t("inbox.inspectorTitle")}
      onKeyDown={(e) => {
        if (e.nativeEvent.isComposing || e.keyCode === 229) return;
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
              size={32}
              ground="s1"
            />
            <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
              {isKnownInboxItemKind(item.kind) && (
                <Badge tone={spec.tone} icon={spec.icon}>
                  {inboxKindLabel(item.kind, lang)}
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

          {(() => {
            const showsApprovalDetail = item.kind === "approval" && item.status === "open";
            const inspectorSecurityWarning = normalizeSecurityWarning(item.securityWarning);
            const duplicateWarningBody =
              typeof item.body === "string" &&
              inspectorSecurityWarning !== undefined &&
              item.body.trim() === inspectorSecurityWarning.trim();
            const inspectorBody =
              !duplicateWarningBody && typeof item.body === "string" && item.body.trim().length > 0
                ? item.body
                : null;
            const inspectorInvisibleCount = countInvisibleControlChars(
              showsApprovalDetail ? [inspectorBody] : [inspectorBody, inspectorSecurityWarning],
            );
            return (
              <>
                {!showsApprovalDetail && (
                  <SecurityWarningBanner
                    warning={inspectorSecurityWarning}
                    compact
                    testId="inbox-inspector-security-warning"
                  />
                )}
                <InvisibleCharsWarning
                  count={inspectorInvisibleCount}
                  testId="inbox-inspector-invisible-chars-warning"
                />

                <div
                  className="bot-prose"
                  data-slot="bot-prose"
                  data-authority="untrusted-bot-text"
                >
                  <span className="bh">{t("inbox.authorityBoundary")}</span>
                  <p className="m-0">
                    {inspectorBody
                      ? formatVisibleApprovalText(inspectorBody)
                      : t("inbox.authorityBody")}
                  </p>
                </div>
              </>
            );
          })()}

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
                <span className="mono">{inboxKindLabel(kind, lang)}</span>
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
  const [uiFilter, setUiFilter] = useState<UiInboxFilter>("all");
  const [filterSheetOpen, setFilterSheetOpen] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(focusItemId ?? null);
  const [inspectorOpen, setInspectorOpen] = useState<boolean>(Boolean(focusItemId));
  const [mobileDetailOpen, setMobileDetailOpen] = useState(false);
  const filterBtnRef = useRef<HTMLButtonElement | null>(null);
  const lastSelectTriggerRef = useRef<HTMLElement | null>(null);
  const conflicts = useOpenConflicts();
  const conflictList = conflicts.data ?? [];
  const rawGroups = groupInbox(items, "all");
  const groups = rawGroups
    .map((g) => ({
      ...g,
      items: g.items.filter((item) => matchesUiInboxFilter(item, uiFilter)),
    }))
    .filter((g) => g.items.length > 0);
  const resolved = recentInboxItems(items, "all", (item) => matchesUiInboxFilter(item, uiFilter));
  const conflictsShown = conflictUiFilters.has(uiFilter);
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
      setUiFilter("all");
      setSelectedId(focusItemId);
      setInspectorOpen(true);
    }
  }, [focusItemId]);

  const viewItems = body === "list" ? groups.flatMap((g) => g.items) : NO_ITEMS;
  const selectedItem =
    viewItems.find((i) => i.id === selectedId) ??
    resolved.find((i) => i.id === selectedId) ??
    (inspectorOpen ? (viewItems[0] ?? resolved[0]) : undefined);
  const showInspector = loaded && inspectorOpen && Boolean(selectedItem);
  const showMobileDetail = mobileDetailOpen && selectedItem?.id === selectedId;
  const { phone } = useViewport();
  const isStackedInbox = useWindowWidth() < 1280;
  const empty = body === "empty" && !showInspector;
  const meta =
    loaded && !(conflictsShown && (conflicts.isPending || approvalsLoading || approvalsFailed))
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
    setInspectorOpen(true);
    setMobileDetailOpen(true);
  };

  const handleCloseMobileDetail = () => {
    const targetId = selectedItem?.id ?? selectedId;
    setMobileDetailOpen(false);
    setInspectorOpen(false);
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
    setInspectorOpen(false);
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

  const handleFilterRadioKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp" && e.key !== "Home" && e.key !== "End") return;
    const radios = Array.from(
      e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="radio"]'),
    );
    if (radios.length === 0) return;
    const currentIndex = radios.indexOf(document.activeElement as HTMLButtonElement);
    const nextIndex =
      e.key === "Home"
        ? 0
        : e.key === "End"
          ? radios.length - 1
          : currentIndex < 0
            ? 0
            : (currentIndex + (e.key === "ArrowDown" ? 1 : -1) + radios.length) % radios.length;
    const nextRadio = radios[nextIndex];
    const nextFilter = UI_FILTERS[nextIndex];
    if (!nextRadio || !nextFilter) return;
    e.preventDefault();
    setUiFilter(nextFilter.id);
    setMobileDetailOpen(false);
    nextRadio.focus();
  };

  const uiFilterButtons = (sheet: boolean) =>
    UI_FILTERS.map((f) => {
      const active = uiFilter === f.id;
      const label = lang === "ko" ? f.labelKo : f.labelEn;
      if (sheet) {
        return (
          <button
            key={f.id}
            type="button"
            role="radio"
            aria-checked={active}
            tabIndex={active ? 0 : -1}
            onClick={() => {
              setUiFilter(f.id);
              setMobileDetailOpen(false);
              setFilterSheetOpen(false);
              requestAnimationFrame(() => filterBtnRef.current?.focus());
            }}
            className="nara-focus-inset flex min-h-11 w-full items-center gap-3 rounded-[var(--r-md)] px-2 text-left text-[length:var(--t-title)] font-medium text-[var(--fg)] hover:bg-[var(--hov)]"
          >
            <span
              className={cn(
                "grid size-5 shrink-0 place-items-center rounded-full",
                active
                  ? "bg-[var(--nara-select)] text-[var(--nara-select-ink)]"
                  : "border-[length:var(--border-focus)] border-[var(--fg4)]",
              )}
              aria-hidden="true"
            >
              {active && <Check className="size-3.5 stroke-[2.5]" />}
            </span>
            <span>{label}</span>
          </button>
        );
      }
      return (
        <button
          key={f.id}
          type="button"
          aria-pressed={active}
          onClick={() => {
            setUiFilter(f.id);
            setMobileDetailOpen(false);
          }}
          className={cn(
            "nara-focus-inset flex h-7 flex-1 items-center justify-center rounded-[var(--r-pill)] px-3 text-[length:var(--t-ui)] font-medium whitespace-nowrap transition-colors",
            active
              ? "bg-[var(--s3)] text-[var(--fg)]"
              : "bg-transparent text-[var(--fg3)] hover:text-[var(--fg2)]",
          )}
        >
          {label}
        </button>
      );
    });

  const decideCount =
    (showBotApprovals ? botCards.length : 0) +
    (showConflicts ? conflictList.length : 0) +
    groups
      .filter((g) => g.id !== "run_failed" && g.id !== "attach_failed" && g.id !== "attach_stalled")
      .reduce((n, g) => n + g.items.length, 0);
  const reviewCount = groups
    .filter((g) => g.id === "run_failed" || g.id === "attach_failed" || g.id === "attach_stalled")
    .reduce((n, g) => n + g.items.length, 0);

  return (
    <>
      <header
        data-mobile-topbar="true"
        className="flex h-[52px] shrink-0 items-center gap-1 bg-[var(--bg)] px-2 max-md:h-12 md:pr-3 md:pl-6"
      >
        {isStackedInbox && showMobileDetail && selectedItem ? (
          <>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              data-testid="inbox-detail-back-btn"
              aria-label={t("search.back")}
              onClick={handleCloseMobileDetail}
              className="size-11 shrink-0 text-[var(--fg2)]"
            >
              <ArrowLeft className="size-5" aria-hidden="true" />
            </Button>
            <h1 className="min-w-0 flex-1 truncate pl-1 text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
              {formatVisibleApprovalText(selectedItem.title)}
            </h1>
          </>
        ) : (
          <>
            <MobileNavButton className="ml-0" />
            <h1 className="min-w-0 flex-1 truncate pl-1 text-[length:var(--t-body)] font-semibold text-[var(--fg)] max-md:text-[length:var(--t-title)]">
              {t("inbox.title")}
            </h1>
            {phone ? (
              <Button
                ref={filterBtnRef}
                type="button"
                variant="ghost"
                size="icon"
                data-testid="inbox-mobile-filter-btn"
                aria-label={lang === "ko" ? "필터" : "Filter"}
                onClick={() => setFilterSheetOpen(true)}
                className="relative size-11 shrink-0 text-[var(--fg3)]"
              >
                <SlidersHorizontal className="size-5" aria-hidden="true" />
                {uiFilter !== "all" && (
                  <span
                    aria-hidden="true"
                    className="absolute top-2 right-2 size-1.5 rounded-full bg-[var(--needs)]"
                  />
                )}
              </Button>
            ) : !empty ? (
              <DismissView items={viewItems} alsoStaying={alsoStaying} />
            ) : null}
          </>
        )}
      </header>
      <div
        data-testid="inbox-scroll"
        className="min-h-0 flex-1 overflow-y-auto scroll-pb-[calc(var(--s7u)+var(--s2u))] scroll-thin"
      >
        <div className="mx-auto flex min-h-full w-full max-w-[680px] flex-col px-6 pt-3 pb-8 max-md:px-4">
          <div
            className={cn(
              "grid flex-1 gap-6",
              showInspector && "xl:grid-cols-[minmax(0,1fr)_340px] xl:items-start",
            )}
          >
            <div className={cn("flex min-w-0 flex-col", showMobileDetail && "hidden xl:flex")}>
              {!phone && (
                <div
                  className="mb-6 flex h-9 items-center gap-1 rounded-[var(--r-pill)] bg-[var(--well)] p-1"
                  data-testid="inbox-filter-bar"
                >
                  {uiFilterButtons(false)}
                </div>
              )}
              <span className="sr-only">{meta}</span>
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

              {body === "loading" ? (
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
                <InboxEmptyState
                  filter={UI_FILTER_TO_EMPTY_FILTER[uiFilter]}
                  uiFilter={uiFilter}
                  sessions={sessions}
                />
              ) : (
                <div className="space-y-6 max-md:space-y-4">
                  {(decideCount > 0 || showBotApprovals || showConflicts) && (
                    <section className="flex flex-col gap-1">
                      <SectionLabel className="min-h-7 px-2 font-sans text-[length:var(--t-ui)] font-medium tracking-normal text-[var(--fg3)] normal-case">
                        {lang === "ko"
                          ? `지금 정할 것 ${decideCount}`
                          : `Decide now ${decideCount}`}
                      </SectionLabel>
                      {showBotApprovals && (
                        <InboxBotApprovals
                          cards={botCards}
                          failures={decisionFailures}
                          onFailures={setDecisionFailures}
                        />
                      )}
                      {showConflicts && (
                        <div className="space-y-2">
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
                      )}
                      {groups
                        .filter(
                          (g) =>
                            g.id !== "run_failed" &&
                            g.id !== "attach_failed" &&
                            g.id !== "attach_stalled",
                        )
                        .map((g) => (
                          <div key={g.id} className="space-y-1">
                            {g.items.map((item, idx) => (
                              <InboxEntry
                                key={item.id}
                                item={item}
                                focused={item.id === focusItemId}
                                selected={selectedItem?.id === item.id}
                                staggerIndex={idx}
                                onSelect={() => {
                                  setSelectedId(item.id);
                                  setInspectorOpen(true);
                                }}
                                onOpenDetail={() => handleOpenDetail(item.id)}
                              />
                            ))}
                          </div>
                        ))}
                    </section>
                  )}
                  {reviewCount > 0 && (
                    <section className="flex flex-col gap-1">
                      <SectionLabel className="min-h-7 px-2 font-sans text-[length:var(--t-ui)] font-medium tracking-normal text-[var(--fg3)] normal-case">
                        {lang === "ko" ? `살펴볼 것 ${reviewCount}` : `Review ${reviewCount}`}
                      </SectionLabel>
                      {groups
                        .filter(
                          (g) =>
                            g.id === "run_failed" ||
                            g.id === "attach_failed" ||
                            g.id === "attach_stalled",
                        )
                        .map((g) => (
                          <div key={g.id} className="space-y-1">
                            {g.id === "run_failed" && <DismissFailedRuns items={g.items} />}
                            {g.items.map((item, idx) => (
                              <InboxEntry
                                key={item.id}
                                item={item}
                                focused={item.id === focusItemId}
                                selected={selectedItem?.id === item.id}
                                staggerIndex={idx}
                                onSelect={() => {
                                  setSelectedId(item.id);
                                  setInspectorOpen(true);
                                }}
                                onOpenDetail={() => handleOpenDetail(item.id)}
                              />
                            ))}
                          </div>
                        ))}
                    </section>
                  )}
                </div>
              )}

              {resolved.length > 0 && (
                <section className="mt-6 flex flex-col gap-1">
                  <SectionLabel className="min-h-7 px-2 font-sans text-[length:var(--t-ui)] font-medium tracking-normal text-[var(--fg3)] normal-case">
                    {lang === "ko" ? "지난 확인" : t("inbox.recentlyResolved")}
                  </SectionLabel>
                  <div className="space-y-1">
                    {resolved.map((item) => (
                      <InboxEntry
                        key={item.id}
                        item={item}
                        focused={item.id === focusItemId}
                        selected={selectedItem?.id === item.id}
                        onSelect={() => {
                          setSelectedId(item.id);
                          setInspectorOpen(true);
                        }}
                        onOpenDetail={() => handleOpenDetail(item.id)}
                      />
                    ))}
                  </div>
                </section>
              )}
            </div>

            {showInspector && selectedItem && (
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
      {phone && (
        <NaraSheet
          open={filterSheetOpen}
          title={lang === "ko" ? "필터" : "Filter"}
          closeLabel={t("common.close")}
          onClose={() => setFilterSheetOpen(false)}
          className="rounded-t-[var(--r-xl)] bg-[var(--s1)]"
        >
          <div
            role="radiogroup"
            data-testid="inbox-filter-bar"
            onKeyDown={handleFilterRadioKeyDown}
            className="flex flex-col gap-0.5 pt-2 pb-[max(12px,env(safe-area-inset-bottom))]"
          >
            {uiFilterButtons(true)}
          </div>
        </NaraSheet>
      )}
    </>
  );
}
