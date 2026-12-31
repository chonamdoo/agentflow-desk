import type { Session, Snapshot } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Play, Square } from "lucide-react";
import { useMemo } from "react";
import { useSettings } from "@/components/settings/settings-ui";
import {
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
} from "@/components/ui/dropdown-menu";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { snapshotKey, useProject } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { browserVoiceLocality } from "@/lib/voice/engines";
import {
  type ManualReadAloudFailureCode,
  playMessageOnce,
  stopManualReadAloud,
  useManualReadAloudStore,
} from "@/lib/voice/manual-read-aloud";
import { describeReadAloudPlan } from "@/lib/voice/read-aloud";
import { speechQueue } from "@/lib/voice/speak";
import { speakerName } from "@/lib/voice/speaker";
import { useConnectionStore } from "@/stores/connection";

const ERROR_MESSAGE_KEYS: Record<ManualReadAloudFailureCode, MessageKey> = {
  unsupported: "answer.readAloud.errorUnsupported",
  server_read_only: "answer.readAloud.serverReadOnly",
  server_unavailable: "answer.readAloud.serverUnavailable",
  summary_failed: "answer.readAloud.errorSummary",
  synthesis_failed: "answer.readAloud.errorSynthesis",
  playback_failed: "answer.readAloud.errorPlayback",
};

export function AnswerReadAloudMenuSection({
  session,
  messageId,
  text,
}: {
  session: Session;
  messageId: string;
  text: string;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { settings } = useSettings();
  const { t } = useI18n();
  const project = useProject(session.projectId ?? undefined);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const capabilities = useCapabilities();
  const canUseServerSpeech = !viewOnly && isCapabilityAvailable(capabilities, "voice.speech");
  const status = useManualReadAloudStore((s) => s.status);
  const plan = useMemo(
    () => describeReadAloudPlan(settings, text, { allowServerSpeech: canUseServerSpeech }),
    [settings, text, canUseServerSpeech],
  );
  const voiceLocality = useMemo(
    () => browserVoiceLocality(settings.voice.readAloud.voice),
    [settings.voice.readAloud.voice],
  );
  const blockedByAccess = plan.usesExternalSynthesis && !canUseServerSpeech;
  const isActive = status === "preparing" || status === "playing" || speechQueue.playing !== null;
  const destKey: MessageKey = plan.usesExternalSynthesis
    ? blockedByAccess
      ? "answer.readAloud.destExternalBlocked"
      : "answer.readAloud.destExternal"
    : voiceLocality === "local"
      ? plan.usesServerExcerpt
        ? "answer.readAloud.destDeviceSummary"
        : "answer.readAloud.destDevice"
      : voiceLocality === "remote"
        ? plan.usesServerExcerpt
          ? "answer.readAloud.destBrowserRemoteSummary"
          : "answer.readAloud.destBrowserRemote"
        : plan.usesServerExcerpt
          ? "answer.readAloud.destBrowserUnknownSummary"
          : "answer.readAloud.destBrowserUnknown";

  const playOnce = () => {
    const speaker =
      settings.voice.readAloud.engine !== "elevenlabs" && settings.voice.readAloud.announceSpeaker
        ? speakerName(session, project?.name ?? null)
        : null;
    void playMessageOnce({
      client,
      settings,
      getCurrentSettings: () => queryClient.getQueryData<Snapshot>(snapshotKey)?.settings,
      getServerSpeechAccess: () =>
        isCapabilityAvailable(
          queryClient.getQueryData<Snapshot>(snapshotKey)?.capabilities,
          "voice.speech",
        ),
      subscribeSettings: (onChange) =>
        queryClient.getQueryCache().subscribe((event) => {
          if (event.query.queryKey[0] === snapshotKey[0]) onChange();
        }),
      allowServerExcerpt: canUseServerSpeech,
      sessionId: session.id,
      messageId,
      markdown: text,
      speaker,
    });
  };

  return (
    <>
      <DropdownMenuLabel>{t("answer.readAloud.group")}</DropdownMenuLabel>
      <DropdownMenuItem disabled={!plan.plain || blockedByAccess} onSelect={playOnce}>
        <span className="flex w-full min-w-0 flex-col gap-0.5">
          <span className="flex w-full items-center justify-between gap-3">
            <span className="inline-flex items-center gap-1.5">
              <Play className="size-3.5 shrink-0" aria-hidden="true" />
              <span>{t("answer.readAloud.playOnce")}</span>
            </span>
            <span className="text-2xs text-muted-foreground">{t(destKey)}</span>
          </span>
          {blockedByAccess && (
            <span className="text-[length:var(--t-2xs)] leading-tight text-[var(--fg4)]">
              {t(
                viewOnly ? "answer.readAloud.serverReadOnly" : "answer.readAloud.serverUnavailable",
              )}
            </span>
          )}
        </span>
      </DropdownMenuItem>
      <DropdownMenuItem disabled={!isActive} onSelect={() => stopManualReadAloud("user")}>
        <span className="inline-flex items-center gap-1.5">
          <Square className="size-3.5 shrink-0" aria-hidden="true" />
          <span>{t("answer.readAloud.stop")}</span>
        </span>
      </DropdownMenuItem>
      <DropdownMenuSeparator />
    </>
  );
}

export function AnswerReadAloudInlineControl({
  sessionId,
  messageId,
  className,
}: {
  sessionId: string;
  messageId: string;
  className?: string;
}) {
  const { t } = useI18n();
  const state = useManualReadAloudStore();
  if (state.activeSessionId !== sessionId || state.activeMessageId !== messageId) {
    return null;
  }
  if (state.status === "preparing" || state.status === "playing") {
    return (
      <div className={cn("flex min-w-0 flex-wrap items-center gap-1.5", className)}>
        <span role="status" className="text-3xs text-foreground">
          {t(
            state.status === "preparing"
              ? "answer.readAloud.preparing"
              : "answer.readAloud.playing",
          )}
        </span>
        <button
          type="button"
          data-testid="answer-read-aloud-stop"
          aria-label={t("answer.readAloud.stop")}
          className="inline-flex items-center gap-1 rounded-[var(--r-sm)] px-1.5 py-0.5 text-3xs font-medium text-foreground outline-none hover:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] pointer-coarse:min-h-[var(--sz-control-lg)]"
          onClick={() => stopManualReadAloud("user")}
        >
          <Square className="size-2.5" aria-hidden="true" />
          <span>{t("answer.readAloud.stop")}</span>
        </button>
      </div>
    );
  }
  if (state.status === "failed" && state.errorCode) {
    return (
      <div className={cn("flex min-w-0 flex-wrap items-center gap-1.5", className)}>
        <span
          role="alert"
          data-testid="answer-read-aloud-error"
          className="text-3xs leading-snug text-status-failed"
        >
          {t(ERROR_MESSAGE_KEYS[state.errorCode])}
        </span>
      </div>
    );
  }
  return null;
}
