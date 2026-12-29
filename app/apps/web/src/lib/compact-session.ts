import type { ProviderInfo, Session, UiLanguage } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { usageKeys } from "@/components/usage/api";
import { latestTurnIdOf, useCompactionStatusStore } from "@/stores/compaction-status";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useClient } from "./api";
import { ApiRequestError } from "./api/http";
import { type MessageKey, type MessageParams, t, translate, useI18n } from "./i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
  useClientDisconnected,
} from "./offline-guard";
import { useSnapshotData } from "./queries";
import { checksRunning } from "./transcript/checks";
import { VIEW_ONLY_CHANGE_REASON } from "./view-only";

export const COMPACTION_SETTINGS_ANCHOR = "compaction";
export const COMPACTION_THRESHOLD_MIN = 1;
export const COMPACTION_THRESHOLD_MAX = 100;
export const IDLE_COMPACTION_MIN_PERCENT = 40;
export const IDLE_COMPACTION_MAX_PERCENT = 90;

export function parseCompactionPercent(raw: string, min: number, max: number): number | null {
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const value = Number(trimmed);
  if (!Number.isSafeInteger(value) || value < min || value > max) return null;
  return value;
}

export function formatCompactionThresholdError(error: unknown, lang?: UiLanguage): string | null {
  if (!(error instanceof ApiRequestError) || error.code !== "invalid_compaction_threshold") {
    return null;
  }
  const say = (key: MessageKey, params?: MessageParams) =>
    lang ? translate(lang, key, params) : t(key, params);
  const message = error.message;
  if (message.includes("idleCompactMinUsedPercent")) {
    return say("settings.compaction.rangeError", {
      min: IDLE_COMPACTION_MIN_PERCENT,
      max: IDLE_COMPACTION_MAX_PERCENT,
    });
  }
  if (message.includes("idleCompactEnabled")) {
    return say("settings.compaction.idleInvalidError");
  }
  if (
    message.includes("autoCompactThresholdPercent cannot be set") ||
    message.includes("autoCompactMode must be one of")
  ) {
    return say("settings.compaction.modeInvalidError");
  }
  if (message.includes("autoCompactThresholdPercent")) {
    return say("settings.compaction.rangeError", {
      min: COMPACTION_THRESHOLD_MIN,
      max: COMPACTION_THRESHOLD_MAX,
    });
  }
  return say("settings.compaction.invalidError");
}

const NOT_STARTED = new Set<Session["status"]>(["created", "starting"]);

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
 * server only refuses an archived session). `checking`: the project's checks are running after
 * its last turn.
 */
export function compactBlocked(
  session: Pick<Session, "status" | "resumeToken">,
  checking = false,
  isKo = false,
): string | null {
  if (session.status === "waiting")
    return isKo ? "대기 중인 질문에 먼저 답해 주세요" : "Answer what it's waiting on first";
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
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const queryClient = useQueryClient();
  const provider = useSnapshotData(
    (s) => s.runner.providers.find((p) => p.id === session.provider),
    undefined,
  );
  const checking = useTranscriptsStore((s) => {
    const transcript = s.byId[session.id];
    const threadId = transcript?.rootThreadId ?? session.rootThreadId;
    return Boolean(transcript && threadId && checksRunning(transcript, threadId));
  });
  const compactEntry = useCompactionStatusStore((s) => s.bySession[session.id]);
  const compact = useMutation({
    mutationFn: async (focus?: string | null) => {
      if (useConnectionStore.getState().viewOnly || isClientDisconnected()) {
        throw createOfflineApiError(isKo ? "ko" : "en");
      }
      const targetSessionId = session.id;
      const initialTranscript = useTranscriptsStore.getState().byId[targetSessionId];
      const initialThreadId = initialTranscript?.rootThreadId ?? session.rootThreadId;
      const initialAnchorTurnId = latestTurnIdOf(initialTranscript, initialThreadId);
      const requestSeq = useCompactionStatusStore
        .getState()
        .begin(targetSessionId, focus ?? null, initialAnchorTurnId);
      try {
        if (focus) {
          await client.compactSession(targetSessionId, { focus });
        } else {
          await client.compactSession(targetSessionId);
        }
        const transcript = useTranscriptsStore.getState().byId[targetSessionId];
        const threadId = transcript?.rootThreadId ?? session.rootThreadId;
        const anchorTurnId = latestTurnIdOf(transcript, threadId);
        useCompactionStatusStore.getState().succeed(targetSessionId, requestSeq, anchorTurnId);
        return targetSessionId;
      } catch (error) {
        useCompactionStatusStore.getState().fail(targetSessionId, requestSeq, message(error));
        throw error;
      }
    },
    onSuccess: (targetSessionId) => {
      void queryClient.invalidateQueries({ queryKey: usageKeys.session(targetSessionId) });
    },
  });
  const pending = compact.isPending || compactEntry?.phase === "busy";
  const supported = compactSupported(session, provider);
  const blocked = supported
    ? viewOnly
      ? VIEW_ONLY_CHANGE_REASON
      : disconnected
        ? offlineActionErrorMessage(lang)
        : pending
          ? isKo
            ? "압축 요청 중…"
            : "Requesting compaction…"
          : compactBlocked(session, checking, isKo)
    : null;
  return {
    supported,
    blocked,
    pending,
    compact: (focus?: string | null) => {
      if (blocked === null && !isClientDisconnected() && !useConnectionStore.getState().viewOnly) {
        compact.mutate(focus ?? null);
      }
    },
  };
}
