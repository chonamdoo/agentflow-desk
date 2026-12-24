import type { ProviderInfo, Session } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { toast } from "sonner";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useClient } from "./api";
import { useI18n } from "./i18n";
import { useSnapshotData } from "./queries";
import { checksRunning } from "./transcript/checks";

export const COMPACTION_SETTINGS_ANCHOR = "compaction";

const NOT_STARTED = new Set<Session["status"]>(["created", "queued", "starting"]);

/**
 * Whether "Compact now" applies to a session at all: its provider reports `capabilities.compact`
 * (Principle 5: never the provider's name) and it isn't archived.
 */
export const compactSupported = (
  session: Pick<Session, "archivedAt">,
  provider: Pick<ProviderInfo, "capabilities"> | undefined,
) => provider?.capabilities.compact === true && !session.archivedAt;

/**
 * Why a session that supports compaction can't compact right now, or null when it can (the
 * server checks the same, and also refuses while messages wait in its queue). `checking`: the
 * project's checks are running after its last turn.
 */
export function compactBlocked(
  session: Pick<Session, "status" | "resumeToken">,
  checking = false,
  isKo = false,
): string | null {
  if (session.status === "waiting")
    return isKo ? "대기 중인 질문에 먼저 답해 주세요" : "Answer what it's waiting on first";
  if (session.status === "running")
    return isKo ? "답변을 마친 뒤 압축할 수 있습니다" : "Wait for the running turn to finish";
  if (NOT_STARTED.has(session.status))
    return isKo ? "대화가 아직 시작되지 않았습니다" : "The session hasn't started yet";
  if (!session.resumeToken)
    return isKo ? "압축할 대화가 없습니다" : "No conversation to compact yet";
  if (checking)
    return isKo
      ? "프로젝트 검사가 끝난 뒤 압축할 수 있습니다"
      : "Wait for the project's checks to finish";
  return null;
}

const message = (error: unknown) => (error instanceof Error ? error.message : String(error));

/**
 * "Compact now" (§7.1): the provider summarizes the conversation to free up context, as a turn of
 * its own whose notice shows in the transcript. `supported` says whether to show the action,
 * `blocked` why it can't run right now (null when it can).
 */
export function useCompactSession(session: Session) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const client = useClient();
  const provider = useSnapshotData(
    (s) => s.runner.providers.find((p) => p.id === session.provider),
    undefined,
  );
  const checking = useTranscriptsStore((s) => {
    const transcript = s.byId[session.id];
    const threadId = transcript?.rootThreadId ?? session.rootThreadId;
    return Boolean(transcript && threadId && checksRunning(transcript, threadId));
  });
  const compact = useMutation({
    mutationFn: () => client.compactSession(session.id),
    onSuccess: () => toast(isKo ? "문맥 압축을 요청했습니다" : "Compaction requested"),
    onError: (error) =>
      toast.error(isKo ? "문맥 압축을 요청하지 못했습니다" : "Couldn't compact the session", {
        description: message(error),
      }),
  });
  const supported = compactSupported(session, provider);
  return {
    supported,
    blocked: supported
      ? compact.isPending
        ? isKo
          ? "압축 요청 중…"
          : "Requesting compaction…"
        : compactBlocked(session, checking, isKo)
      : null,
    pending: compact.isPending,
    compact: () => compact.mutate(),
  };
}
