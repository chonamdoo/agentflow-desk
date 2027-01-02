import {
  type InboxItem,
  type InboxItemKind,
  InboxSettlement,
  isKnownInboxItemKind,
  type UiLanguage,
} from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Link, useRouter } from "@tanstack/react-router";
import { ArrowUpRight, CircleDot, GitPullRequest } from "lucide-react";
import type * as React from "react";
import { AfInboxCard } from "@/components/af/af-inbox-card";
import { buildApprovalWarningReasons, NaraApprovalWarningSlot } from "@/components/nara";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { usePendingToolApprovals } from "@/components/shell/sidebar/sidebar-bots";
import { ApprovalCard } from "@/components/thread/cards/approval-card";
import { findPlanBeforeApproval } from "@/components/thread/cards/plan-approval-card";
import { QuestionCard } from "@/components/thread/cards/question-card";
import { Markdown } from "@/components/thread/markdown";
import { AuthoritySummary } from "@/components/ui/authority";
import { Badge, type DsStatusTone } from "@/components/ui/badge";
import { BotCharacter, type BotCharacterState } from "@/components/ui/bot-character";
import { Button } from "@/components/ui/button";
import type { KeyValueItem } from "@/components/ui/card";
import type { DsIconName } from "@/components/ui/ds-icon";
import { Skeleton } from "@/components/ui/skeleton";
import { ago } from "@/lib/format";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { isAfInboxItem, isBudgetAlert } from "@/lib/inbox";
import { countInvisibleControlChars, formatVisibleApprovalText } from "@/lib/invisible-chars";
import { platform } from "@/lib/platform";
import { useProject, useTranscript } from "@/lib/queries";
import {
  extractToolApprovalId,
  normalizeSecurityWarning,
  submitSessionToolApprovalDecision,
  toApprovalRequestItem,
} from "@/lib/tool-approvals";
import { hasLoadedRootTurn } from "@/lib/transcript/reducer";
import { cn } from "@/lib/utils";
import { FactoryInboxCard, factoryInboxKind, isFactoryNotice } from "./factory-inbox";
import { InboxActions, PrReviewStatus } from "./inbox-actions";
import { SettledLine } from "./settled-line";
import { TriageCard } from "./triage-card";

function MirroredFallback({ item }: { item: InboxItem }) {
  const { lang, t } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const normalizedSecurity = normalizeSecurityWarning(item.securityWarning);
  const duplicateBody =
    typeof item.body === "string" &&
    normalizedSecurity !== undefined &&
    item.body.trim() === normalizedSecurity.trim();
  const visibleBody = duplicateBody ? null : item.body;
  const invisibleCount = countInvisibleControlChars([item.title, normalizedSecurity, visibleBody]);
  const reasons = buildApprovalWarningReasons({
    securityWarning: normalizedSecurity,
    invisibleCount,
    securityLabel: t("approval.securityWarningLabel"),
    lang: locale,
    compact: true,
    securityTestId: "inbox-fallback-security-warning",
    invisibleTestId: "inbox-fallback-invisible-chars-warning",
  });
  return (
    <div className="space-y-1.5 rounded-[var(--r-xl)] bg-[var(--card)] px-4 py-3 shadow-[var(--lift-1)]">
      <h3 className="truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
        {formatVisibleApprovalText(item.title)}
      </h3>
      <NaraApprovalWarningSlot
        requestId={item.id}
        reasons={reasons}
        compact
        testId="inbox-fallback-warning"
      />
      {visibleBody ? (
        <p className="mt-1 line-clamp-1 break-words text-[length:var(--t-ui)] text-[var(--fg3)]">
          {formatVisibleApprovalText(visibleBody)}
        </p>
      ) : null}
    </div>
  );
}

function ApprovalListSummaryRow({
  item,
  onOpenDetail,
}: {
  item: InboxItem;
  onOpenDetail?: () => void;
}) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const approvalId = extractToolApprovalId(item.id);
  const approvalsQuery = usePendingToolApprovals();
  const matched = approvalId
    ? approvalsQuery.data?.find((rec) => rec.approvalId === approvalId)
    : undefined;
  const matchedItem = matched ? toApprovalRequestItem(matched) : null;
  const normalizedSecurity = normalizeSecurityWarning(
    item.securityWarning ?? matched?.securityWarning,
  );
  const invisibleCount = countInvisibleControlChars([
    item.title,
    item.body,
    normalizedSecurity,
    matchedItem?.title,
    matchedItem?.command,
    matchedItem?.reason,
  ]);
  const summaryParts: string[] = [];
  if (normalizedSecurity) {
    summaryParts.push(isKo ? "보안 경고 포함" : "Security warning");
  }
  if (invisibleCount > 0) {
    summaryParts.push(isKo ? `숨은 문자 ${invisibleCount}개` : `${invisibleCount} hidden chars`);
  }
  const warningHint = summaryParts.join(" · ");
  const commandSummary =
    !normalizedSecurity && typeof item.body === "string" && item.body.trim().length > 0
      ? formatVisibleApprovalText(item.body.split(/\r?\n/, 1)[0]?.trim() ?? "")
      : null;

  return (
    <button
      type="button"
      data-testid={`inbox-approval-summary-${item.id}`}
      onClick={() => onOpenDetail?.()}
      className="nara-focus-inset flex w-full flex-col gap-1 rounded-[var(--r-xl)] bg-[var(--card)] px-4 py-3 text-left shadow-[var(--lift-1)] transition-colors hover:bg-[var(--hov)]"
    >
      <span className="truncate text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
        {formatVisibleApprovalText(item.title)}
      </span>
      {warningHint ? (
        <span
          data-testid="inbox-entry-warning-summary"
          data-invisible-count={invisibleCount > 0 ? invisibleCount : undefined}
          className="truncate text-[length:var(--t-2xs)] font-medium text-[var(--failed)]"
        >
          {warningHint}
        </span>
      ) : commandSummary ? (
        <span className="truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {commandSummary}
        </span>
      ) : null}
    </button>
  );
}

function MirroredToolApproval({
  item,
  approvalId,
  onOpenDetail,
}: {
  item: InboxItem;
  approvalId: string;
  onOpenDetail?: () => void;
}) {
  const router = useRouter({ warn: false });
  const queryClient = useQueryClient();
  const approvalsQuery = usePendingToolApprovals();
  const matched = approvalsQuery.data?.find((rec) => rec.approvalId === approvalId);
  if (!item.sessionId) return null;
  if (matched) {
    return (
      <ApprovalCard
        item={toApprovalRequestItem(matched)}
        sessionId={matched.sessionId}
        approvalId={matched.approvalId}
        actionHash={matched.actionHash}
        toolApproval={matched}
        compact={!matched.notice}
        requireConfirmDialog
        scopeRevision={item.updatedAt}
        onOpenDetail={onOpenDetail}
        onDecide={(decision) => submitSessionToolApprovalDecision(queryClient, matched, decision)}
        onRevisionDraftReady={(targetSessionId) => {
          void router?.navigate({
            to: "/sessions/$sessionId",
            params: { sessionId: targetSessionId },
          });
        }}
      />
    );
  }
  if (approvalsQuery.isLoading) {
    return <Skeleton className="h-24 w-full rounded-xl" />;
  }
  return <MirroredFallback item={item} />;
}

function MirroredTranscriptRequest({
  item,
  onOpenDetail,
}: {
  item: InboxItem;
  onOpenDetail?: () => void;
}) {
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
        ? findPlanBeforeApproval(source, item.itemId)
        : undefined;
    return (
      <ApprovalCard
        item={mirrored}
        sessionId={item.sessionId}
        compact
        plan={plan}
        scopeRevision={item.updatedAt}
        onOpenDetail={onOpenDetail}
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
  return <MirroredFallback item={item} />;
}

function MirroredRequest({ item, onOpenDetail }: { item: InboxItem; onOpenDetail?: () => void }) {
  const approvalId = item.kind === "approval" ? extractToolApprovalId(item.id) : null;
  if (approvalId !== null) {
    return <MirroredToolApproval item={item} approvalId={approvalId} onOpenDetail={onOpenDetail} />;
  }
  return <MirroredTranscriptRequest item={item} onOpenDetail={onOpenDetail} />;
}

export function inboxEntryId(itemId: string): string {
  return `inbox-item-${itemId}`;
}

export const FOCUSED_ENTRY =
  "relative rounded-[var(--r-xl)] bg-[var(--sel)] after:pointer-events-none after:absolute after:inset-0 after:z-10 after:rounded-[var(--r-xl)] after:shadow-[inset_0_0_0_var(--border-focus)_var(--fg3)]";

export interface InboxKindMeta {
  tone: DsStatusTone;
  icon: DsIconName;
  label: string;
  opensOn: MessageKey;
  resolvesVia: MessageKey;
  botState: BotCharacterState;
}

export const INBOX_KIND_SPEC: Record<InboxItemKind, InboxKindMeta> = {
  pr_review: {
    tone: "done",
    icon: "ready",
    label: "pr_review",
    opensOn: "inbox.opensOn.pr_review",
    resolvesVia: "inbox.resolvesVia.pr_review",
    botState: "READY_TO_MERGE",
  },
  approval: {
    tone: "needs",
    icon: "needs",
    label: "approval",
    opensOn: "inbox.opensOn.approval",
    resolvesVia: "inbox.resolvesVia.approval",
    botState: "NEEDS_YOU",
  },
  spec_approval: {
    tone: "needs",
    icon: "needs",
    label: "spec_approval",
    opensOn: "inbox.opensOn.spec_approval",
    resolvesVia: "inbox.resolvesVia.spec_approval",
    botState: "NEEDS_YOU",
  },
  question: {
    tone: "needs",
    icon: "needs",
    label: "question",
    opensOn: "inbox.opensOn.question",
    resolvesVia: "inbox.resolvesVia.question",
    botState: "NEEDS_YOU",
  },
  triage: {
    tone: "needs",
    icon: "needs",
    label: "triage",
    opensOn: "inbox.opensOn.triage",
    resolvesVia: "inbox.resolvesVia.triage",
    botState: "NEEDS_YOU",
  },
  run_failed: {
    tone: "failed",
    icon: "blocked",
    label: "run_failed",
    opensOn: "inbox.opensOn.run_failed",
    resolvesVia: "inbox.resolvesVia.run_failed",
    botState: "BLOCKED",
  },
  attach_failed: {
    tone: "failed",
    icon: "blocked",
    label: "attach_failed",
    opensOn: "inbox.opensOn.attach_failed",
    resolvesVia: "inbox.resolvesVia.attach_failed",
    botState: "BLOCKED",
  },
  attach_stalled: {
    tone: "needs",
    icon: "needs",
    label: "attach_stalled",
    opensOn: "inbox.opensOn.attach_stalled",
    resolvesVia: "inbox.resolvesVia.attach_stalled",
    botState: "NEEDS_YOU",
  },
  conflict: {
    tone: "refusal",
    icon: "controller",
    label: "conflict",
    opensOn: "inbox.opensOn.conflict",
    resolvesVia: "inbox.resolvesVia.conflict",
    botState: "PAUSED",
  },
  setup_change: {
    tone: "refusal",
    icon: "controller",
    label: "setup_change",
    opensOn: "inbox.opensOn.setup_change",
    resolvesVia: "inbox.resolvesVia.setup_change",
    botState: "PAUSED",
  },
  cleanup_failed: {
    tone: "refusal",
    icon: "controller",
    label: "cleanup_failed",
    opensOn: "inbox.opensOn.cleanup_failed",
    resolvesVia: "inbox.resolvesVia.cleanup_failed",
    botState: "PAUSED",
  },
  spot_check: {
    tone: "done",
    icon: "ready",
    label: "spot_check",
    opensOn: "inbox.opensOn.spot_check",
    resolvesVia: "inbox.resolvesVia.spot_check",
    botState: "READY_TO_MERGE",
  },
  automation_result: {
    tone: "idle",
    icon: "idle",
    label: "automation_result",
    opensOn: "inbox.opensOn.automation_result",
    resolvesVia: "inbox.resolvesVia.automation_result",
    botState: "IDLE",
  },
  message: {
    tone: "idle",
    icon: "idle",
    label: "message",
    opensOn: "inbox.opensOn.message",
    resolvesVia: "inbox.resolvesVia.message",
    botState: "IDLE",
  },
};

const INBOX_KIND_KO_LABELS: Record<InboxItemKind, string> = {
  pr_review: "머지",
  approval: "승인",
  spec_approval: "계획 승인",
  question: "질문",
  triage: "분류",
  run_failed: "실행 실패",
  attach_failed: "연결 실패",
  attach_stalled: "연결 지연",
  conflict: "충돌",
  setup_change: "설정 변경",
  cleanup_failed: "정리 실패",
  spot_check: "점검",
  automation_result: "자동화 결과",
  message: "알림",
};

export function inboxKindLabel(kind: InboxItemKind, lang: UiLanguage = "en"): string {
  return lang === "ko" ? INBOX_KIND_KO_LABELS[kind] : INBOX_KIND_SPEC[kind].label;
}

export function inboxKindMeta(kind: InboxItem["kind"]): InboxKindMeta & { known: boolean } {
  return isKnownInboxItemKind(kind)
    ? { ...INBOX_KIND_SPEC[kind], known: true }
    : { ...INBOX_KIND_SPEC.message, known: false };
}

export function InboxEntry({
  item,
  focused = false,
  selected = false,
  listSummaryMode = false,
  staggerIndex,
  onSelect,
  onOpenDetail,
}: {
  item: InboxItem;
  focused?: boolean;
  selected?: boolean;
  listSummaryMode?: boolean;
  staggerIndex?: number;
  onSelect?: () => void;
  onOpenDetail?: () => void;
}) {
  const project = useProject(item.projectId);
  const { lang, t } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const resolved = item.status !== "open";
  const isAfItem = isAfInboxItem(item);
  const mirrors = item.kind === "approval" || item.kind === "question";
  const kindMeta = inboxKindMeta(item.kind);
  const entryInvisibleCount = countInvisibleControlChars([
    item.title,
    item.body,
    resolved
      ? (() => {
          const settled = InboxSettlement.safeParse(item.resolution);
          return settled.success ? settled.data.note : null;
        })()
      : null,
  ]);
  const entryWarningReasons = buildApprovalWarningReasons({
    invisibleCount: entryInvisibleCount,
    securityLabel: t("approval.securityWarningLabel"),
    lang: locale,
    compact: true,
    invisibleTestId: "inbox-entry-invisible-chars-warning",
  });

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
        selected && !focused && "rounded-[var(--r-xl)] bg-[var(--hov)]",
      )}
      data-kind={item.kind}
      data-source={isAfItem ? "af" : "agent"}
      data-focused={focused || undefined}
      data-selected={selected || undefined}
      onMouseDown={(event) => {
        if (
          event.target instanceof Element &&
          !event.target.closest("button, a, input, select, textarea, [role=button]")
        )
          onSelect?.();
      }}
      onClickCapture={onSelect}
      onFocusCapture={(event) => {
        if (event.target.matches(":focus-visible")) onSelect?.();
      }}
    >
      <div className="mb-1.5 flex flex-wrap items-center gap-2 text-2xs text-muted-foreground">
        <BotCharacter
          seed={item.sessionId ?? item.projectId ?? item.id}
          state={kindMeta.botState}
          size={20}
          ground="bg"
        />
        {project && <ProjectTile project={project} />}
        <span className="font-medium text-foreground/80">
          {project?.name ? formatVisibleApprovalText(project.name) : t("inbox.global")}
        </span>
        <span className="text-muted-foreground/40">·</span>
        <span className="tabular-nums">{ago(item.createdAt, lang)}</span>
        {kindMeta.known && (
          <Badge tone={kindMeta.tone} icon={kindMeta.icon}>
            {isKnownInboxItemKind(item.kind) ? inboxKindLabel(item.kind, lang) : kindMeta.label}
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
              className="nara-focus-inset min-h-11 xl:hidden"
            >
              {lang === "ko" ? "상세 검토" : "Review details"}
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
      ) : listSummaryMode && item.kind === "approval" && !resolved ? (
        <ApprovalListSummaryRow item={item} onOpenDetail={onOpenDetail ?? onSelect} />
      ) : mirrors && !resolved ? (
        <MirroredRequest item={item} onOpenDetail={onOpenDetail} />
      ) : item.kind === "triage" ? (
        <TriageCard item={item} />
      ) : factoryInboxKind(item) ? (
        <FactoryInboxCard item={item} />
      ) : (
        <div
          className={cn(
            "space-y-2.5 rounded-[var(--r-xl)] bg-[var(--card)] px-4 py-3.5 transition-colors duration-[var(--dur-1)] hover:bg-[var(--hov)]",
            kindMeta.tone === "needs" && !resolved
              ? "shadow-[var(--lift-2)]"
              : "shadow-[var(--lift-1)]",
          )}
        >
          <h3 className="text-[length:var(--t-body)] font-semibold tracking-tight text-foreground">
            {formatVisibleApprovalText(item.title)}
          </h3>
          <NaraApprovalWarningSlot
            requestId={item.id}
            reasons={entryWarningReasons}
            compact
            testId="inbox-entry-unified-warning"
          />
          {verifiedRows.length > 0 && (
            <AuthoritySummary heading={t("inbox.verifiedMetadata")} items={verifiedRows} />
          )}
          {item.body &&
            (item.kind === "setup_change" ? (
              <div className="rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--surface))] px-3 py-2 text-[length:var(--t-ui)]">
                <Markdown visualizeInvisibleChars>{item.body}</Markdown>
              </div>
            ) : item.kind === "message" && !isBudgetAlert(item) && !isFactoryNotice(item) ? (
              <div className="bot-prose" data-slot="bot-prose" data-authority="untrusted-bot-text">
                <span className="bh">{t("inbox.agentReportUnverified")}</span>
                <p className="m-0 whitespace-pre-wrap break-words">
                  {formatVisibleApprovalText(item.body)}
                </p>
              </div>
            ) : (
              <p className="whitespace-pre-wrap break-words text-[length:var(--t-ui)] leading-relaxed text-muted-foreground">
                {formatVisibleApprovalText(item.body)}
              </p>
            ))}
          {item.kind === "pr_review" && !resolved && <PrReviewStatus item={item} />}
          {!resolved && !mirrors && !isAfItem && (
            <div className="flex flex-wrap items-center gap-2 pt-0.5">
              <InboxActions item={item} />
            </div>
          )}
          {resolved && <SettledLine item={item} />}
        </div>
      )}
    </article>
  );
}
