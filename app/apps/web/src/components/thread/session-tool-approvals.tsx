import type { SessionToolApprovalRecord } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { listQueryFailed, QueryErrorAlert } from "@/components/common/query-error-alert";
import { isMockMode } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import {
  decideSessionToolApproval,
  fetchSessionToolApprovals,
  invalidatePendingToolApprovals,
  invalidateSessionToolApprovals,
  sessionToolApprovalsKey,
  toApprovalRequestItem,
} from "@/lib/tool-approvals";
import { ApprovalCard } from "./cards/approval-card";

export function SessionToolApprovalsList({
  sessionId,
  className,
}: {
  readonly sessionId: string;
  readonly className?: string;
}) {
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const approvalsQuery = useQuery({
    queryKey: sessionToolApprovalsKey(sessionId),
    queryFn: () => fetchSessionToolApprovals(sessionId),
    enabled: Boolean(sessionId) && !isMockMode,
    refetchOnWindowFocus: true,
  });
  const approvals = approvalsQuery.data ?? [];
  const failed = listQueryFailed(approvalsQuery);

  if (approvals.length === 0 && !failed) return null;

  return (
    <div
      data-testid="session-tool-approvals-list"
      className={className ?? "mt-[var(--s3u)] flex flex-col gap-[var(--s3u)]"}
    >
      {failed && (
        <QueryErrorAlert
          testId="session-tool-approvals-error"
          title={t("inbox.approvalsError")}
          hint={t("inbox.approvalsErrorHint")}
          retryLabel={t("inbox.retryApprovals")}
          retrying={approvalsQuery.isFetching}
          onRetry={() => void approvalsQuery.refetch()}
        />
      )}
      {approvals.map((rec) => (
        <ApprovalCard
          key={rec.approvalId}
          item={toApprovalRequestItem(rec)}
          sessionId={sessionId}
          approvalId={rec.approvalId}
          actionHash={rec.actionHash}
          expiresAt={rec.expiresAt}
          onDecide={async (decision) => {
            const mapped = decision === "deny" ? "deny" : "approve";
            try {
              const updated = await decideSessionToolApproval(sessionId, rec.approvalId, {
                decision: mapped,
                actionHash: rec.actionHash,
              });
              queryClient.setQueryData<SessionToolApprovalRecord[]>(
                sessionToolApprovalsKey(sessionId),
                (prev) =>
                  prev
                    ? prev.map((entry) =>
                        entry.approvalId === updated.approvalId ? updated : entry,
                      )
                    : [updated],
              );
              return updated;
            } finally {
              invalidateSessionToolApprovals(queryClient, sessionId);
              invalidatePendingToolApprovals(queryClient);
            }
          }}
        />
      ))}
    </div>
  );
}
