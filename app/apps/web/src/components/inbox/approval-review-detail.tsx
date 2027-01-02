import type {
  ApprovalDecision,
  InboxItem,
  ItemOf,
  SessionToolApprovalRecord,
} from "@codeden/contracts";
import { AlertTriangle, RefreshCw, ShieldAlert } from "lucide-react";
import { buildApprovalWarningReasons, NaraApprovalWarningSlot } from "@/components/nara";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { countInvisibleControlChars } from "@/lib/invisible-chars";
import { useProject, useSession } from "@/lib/queries";
import { normalizeSecurityWarning } from "@/lib/tool-approvals";
import { ApprovalCard } from "../thread/cards/approval-card";
import { resolveSafeApprovalTarget } from "./approval-review-model";

export {
  type ApprovalEvidenceSummary,
  type ApprovalFileEvidence,
  ApprovalFileEvidenceList,
  type ApprovalLifecyclePhase,
  type ApprovalScopeDescriptor,
  approvalPhaseLabel,
  buildApprovalScopeKey,
  dedupeApprovalInboxItems,
  extractApprovalEvidence,
  isDistinctFileVersion,
  prioritizeActionableItems,
  resolveSafeApprovalTarget,
  type SafeApprovalNavigationTarget,
  shouldDeferSuggestionsForDraft,
} from "./approval-review-model";

export function ApprovalReviewDetail({
  inboxItem,
  approvalItem,
  plan,
  approvalId,
  actionHash,
  toolApproval,
  onDecide,
  confirmedFileVersion = null,
  sessions = [],
  disconnected = false,
  onFallbackToList,
  onReloadDetail,
  reloadingDetail = false,
  onRevisionDraftReady,
}: {
  readonly inboxItem: InboxItem | undefined | null;
  readonly approvalItem?: ItemOf<"approval_request"> | null;
  readonly plan?: string;
  readonly approvalId?: string | null;
  readonly actionHash?: string | null;
  readonly toolApproval?: SessionToolApprovalRecord;
  readonly onDecide?: (decision: ApprovalDecision) => Promise<unknown>;
  readonly confirmedFileVersion?: string | number | null;
  readonly sessions?: readonly { id: string; projectId: string | null }[];
  readonly disconnected?: boolean;
  readonly onFallbackToList?: (reason: string) => void;
  readonly onReloadDetail?: () => void;
  readonly reloadingDetail?: boolean;
  readonly onRevisionDraftReady?: (sessionId: string) => void;
}) {
  const { lang, t } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const safeTarget = resolveSafeApprovalTarget(inboxItem, sessions);
  const session = useSession(safeTarget.kind === "detail" ? safeTarget.sessionId : undefined);
  const project = useProject(safeTarget.kind === "detail" ? safeTarget.projectId : undefined);
  const fallbackSecurityWarning = normalizeSecurityWarning(inboxItem?.securityWarning);
  const fallbackInvisibleCount = countInvisibleControlChars([
    inboxItem?.title,
    fallbackSecurityWarning,
  ]);
  const fallbackWarningReasons = buildApprovalWarningReasons({
    securityWarning: fallbackSecurityWarning,
    invisibleCount: fallbackInvisibleCount,
    securityLabel: t("approval.securityWarningLabel"),
    lang: locale,
    securityTestId: "approval-review-fallback-security-warning",
    invisibleTestId: "approval-review-fallback-invisible-chars-warning",
  });

  if (safeTarget.kind === "fallback_list") {
    return (
      <section
        data-testid="approval-review-ambiguous-fallback"
        className="flex flex-col gap-[var(--s3u)] rounded-xl border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-[var(--s4u)]"
      >
        <div className="flex items-center gap-[var(--s2u)] text-xs font-semibold text-[var(--needs,var(--status-waiting))]">
          <AlertTriangle className="size-4 shrink-0" />
          <span>요청 식별자를 안전하게 확인할 수 없어 목록으로 돌아가야 합니다.</span>
        </div>
        <NaraApprovalWarningSlot
          requestId={inboxItem?.id ?? "ambiguous"}
          reasons={fallbackWarningReasons}
          testId="approval-review-fallback-warning"
        />
        <div className="font-mono text-2xs text-[var(--fg3,var(--muted-foreground))]">
          reason: {safeTarget.reason}
        </div>
        {onFallbackToList ? (
          <Button
            type="button"
            variant="outline"
            size="sm"
            data-testid="approval-review-fallback-btn"
            onClick={() => onFallbackToList(safeTarget.reason)}
            className="self-start"
          >
            안전한 목록으로 돌아가기
          </Button>
        ) : null}
      </section>
    );
  }

  if (!approvalItem) {
    return (
      <section
        data-testid="approval-review-missing-detail"
        className="flex flex-col gap-[var(--s3u)] rounded-xl border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-[var(--s4u)] text-xs text-[var(--fg3,var(--muted-foreground))]"
      >
        <div className="flex items-center gap-[var(--s2u)] font-semibold text-[var(--needs,var(--status-waiting))]">
          <ShieldAlert className="size-4 shrink-0" />
          <span>승인 상세 근거를 아직 불러오지 못했습니다.</span>
        </div>
        <NaraApprovalWarningSlot
          requestId={safeTarget.requestId}
          reasons={fallbackWarningReasons}
          testId="approval-review-fallback-warning"
        />
        <p className="break-all text-[var(--fg2)]">
          프로젝트 {project?.name ?? safeTarget.projectId ?? "미지정"} · 세션{" "}
          <code>{session?.id ?? safeTarget.sessionId}</code> · 요청{" "}
          <code>{safeTarget.requestId}</code>
        </p>
        {onReloadDetail ? (
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={reloadingDetail}
            data-testid="approval-review-reload-btn"
            onClick={onReloadDetail}
            className="self-start"
          >
            <RefreshCw
              className={reloadingDetail ? "mr-1.5 size-3.5 animate-spin" : "mr-1.5 size-3.5"}
            />
            {locale === "ko" ? "다시 불러오기" : "Reload details"}
          </Button>
        ) : null}
      </section>
    );
  }

  return (
    <div
      data-testid="approval-review-detail"
      className="flex min-w-0 max-w-full flex-col gap-[var(--s3u)]"
    >
      <ApprovalCard
        key={`${safeTarget.sessionId}:${approvalItem.requestId}:${inboxItem?.updatedAt ?? "v0"}`}
        item={approvalItem}
        sessionId={safeTarget.sessionId}
        plan={plan}
        showPlanBody={approvalItem.action === "plan"}
        approvalId={approvalId ?? undefined}
        actionHash={actionHash ?? undefined}
        toolApproval={toolApproval}
        onDecide={onDecide}
        scopeRevision={inboxItem?.updatedAt ?? null}
        confirmedFileVersion={confirmedFileVersion}
        disconnected={disconnected}
        requireConfirmDialog
        onRevisionDraftReady={onRevisionDraftReady}
      />
    </div>
  );
}
