import type {
  SecretRequestAnswer,
  SecretRequestRecord,
  SessionSecretRequestUpdatedPayload,
} from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { SecretRequestCard, SecretRequestLockedCard } from "@/components/a2ui/secret-request-card";
import { listQueryFailed, QueryErrorAlert } from "@/components/common/query-error-alert";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import {
  liveSecretRequestKey,
  patchSecretRequest,
  reloadSecretRequests,
  type SecretRequestLock,
  secretRequestLockFrom,
  secretRequestsKey,
} from "@/lib/secret-requests";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { useWriteBlockedReason } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";

const LIST = "mt-[var(--s3u)] flex min-w-0 flex-col gap-[var(--s3u)]";

function latestTurnId(transcript: TranscriptState | undefined): string | undefined {
  const root = transcript?.rootThreadId;
  return root ? transcript.threads[root]?.turnIds.at(-1) : undefined;
}

function isAskingForSecret(transcript: TranscriptState | undefined): boolean {
  return Object.values(transcript?.items ?? {}).some(
    ({ item }) =>
      item.kind === "tool_call" &&
      item.toolKind === "mcp" &&
      item.status === "in_progress" &&
      item.server === "afdesk_secret" &&
      item.tool === "request_secret",
  );
}

export function SessionSecretRequests({
  sessionId,
  archived,
}: {
  readonly sessionId: string;
  readonly archived: boolean;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const unauthorized = useConnectionStore((s) => s.auth === "unauthorized");
  const blockedReason = useWriteBlockedReason();
  const currentTurn = useTranscriptsStore((s) => latestTurnId(s.byId[sessionId]));
  const query = useQuery({
    queryKey: secretRequestsKey(sessionId),
    queryFn: ({ signal }) => client.secretRequests.list(sessionId, signal),
    enabled: !viewOnly && !unauthorized,
    refetchOnWindowFocus: true,
  });

  if (unauthorized) return null;

  const records = query.data ?? [];
  const lock = viewOnly ? "readonly" : secretRequestLockFrom(query.error);
  if (lock) return <LockedRequest sessionId={sessionId} lock={lock} records={records} />;

  const failed = listQueryFailed(query);
  const visible = records.filter(
    (record) =>
      record.status === "pending" || currentTurn === undefined || record.turnId === currentTurn,
  );
  if (visible.length === 0 && !failed) return null;

  const answer = async (requestId: string, value: SecretRequestAnswer) => {
    try {
      const result = await client.secretRequests.answer(sessionId, requestId, value);
      await queryClient.cancelQueries({ queryKey: secretRequestsKey(sessionId) });
      patchSecretRequest(queryClient, sessionId, requestId, result);
    } finally {
      await reloadSecretRequests(queryClient, sessionId);
    }
  };

  return (
    <div data-testid="session-secret-requests" className={LIST}>
      {failed && (
        <QueryErrorAlert
          testId="session-secret-requests-error"
          title={t("secretRequest.error.load")}
          hint={t("secretRequest.error.loadHint")}
          retryLabel={t("inbox.tryAgain")}
          retrying={query.isFetching}
          onRetry={() => void query.refetch()}
        />
      )}
      {visible.map((record) => (
        <SecretRequestCard
          key={record.requestId}
          request={record}
          lock={archived ? "replayed" : null}
          blockedReason={blockedReason}
          onAnswer={(value) => answer(record.requestId, value)}
        />
      ))}
    </div>
  );
}

function LockedRequest({
  sessionId,
  lock,
  records,
}: {
  readonly sessionId: string;
  readonly lock: SecretRequestLock;
  readonly records: readonly SecretRequestRecord[];
}) {
  const { data: live } = useQuery<SessionSecretRequestUpdatedPayload | null>({
    queryKey: liveSecretRequestKey(sessionId),
    queryFn: () => null,
    enabled: false,
  });
  const asking = useTranscriptsStore((s) => isAskingForSecret(s.byId[sessionId]));
  const pending = records.find(
    (record) =>
      record.status === "pending" &&
      !(live?.requestId === record.requestId && live.status !== "pending"),
  );
  if (!pending && !asking && live?.status !== "pending") return null;
  return (
    <div className={LIST}>
      <SecretRequestLockedCard lock={lock} title={pending?.label} />
    </div>
  );
}
