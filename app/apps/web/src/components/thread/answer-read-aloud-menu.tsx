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
import { type MessageKey, useI18n } from "@/lib/i18n";
import { snapshotKey, useProject } from "@/lib/queries";
import {
  type ManualReadAloudFailureCode,
  playMessageOnce,
  stopManualReadAloud,
  useManualReadAloudStore,
} from "@/lib/voice/manual-read-aloud";
import { describeReadAloudPlan } from "@/lib/voice/read-aloud";
import { speechQueue } from "@/lib/voice/speak";
import { speakerName } from "@/lib/voice/speaker";

const ERROR_MESSAGE_KEYS: Record<ManualReadAloudFailureCode, MessageKey> = {
  unsupported: "answer.readAloud.errorUnsupported",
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
  const status = useManualReadAloudStore((s) => s.status);
  const plan = useMemo(() => describeReadAloudPlan(settings, text), [settings, text]);
  const isActive = status === "preparing" || status === "playing" || speechQueue.playing !== null;
  const destKey: MessageKey = plan.usesExternalSynthesis
    ? "answer.readAloud.destExternal"
    : plan.usesServerExcerpt
      ? "answer.readAloud.destDeviceSummary"
      : "answer.readAloud.destDevice";

  const playOnce = () => {
    const speaker =
      settings.voice.readAloud.engine !== "elevenlabs" && settings.voice.readAloud.announceSpeaker
        ? speakerName(session, project?.name ?? null)
        : null;
    void playMessageOnce({
      client,
      settings,
      getCurrentSettings: () => queryClient.getQueryData<Snapshot>(snapshotKey)?.settings,
      sessionId: session.id,
      messageId,
      markdown: text,
      speaker,
    });
  };

  return (
    <>
      <DropdownMenuLabel>{t("answer.readAloud.group")}</DropdownMenuLabel>
      <DropdownMenuItem disabled={!plan.plain} onSelect={playOnce}>
        <span className="flex w-full items-center justify-between gap-3">
          <span className="inline-flex items-center gap-1.5">
            <Play className="size-3.5 shrink-0" aria-hidden="true" />
            <span>{t("answer.readAloud.playOnce")}</span>
          </span>
          <span className="text-2xs text-muted-foreground">{t(destKey)}</span>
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
}: {
  sessionId: string;
  messageId: string;
}) {
  const { t } = useI18n();
  const state = useManualReadAloudStore();
  if (state.activeSessionId !== sessionId || state.activeMessageId !== messageId) {
    return null;
  }
  if (state.status === "preparing" || state.status === "playing") {
    return (
      <span className="inline-flex items-center gap-1.5">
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
          className="inline-flex items-center gap-1 rounded-[var(--r-sm)] px-1.5 py-0.5 text-3xs font-medium text-foreground hover:bg-[var(--hov)]"
          onClick={() => stopManualReadAloud("user")}
        >
          <Square className="size-2.5" aria-hidden="true" />
          <span>{t("answer.readAloud.stop")}</span>
        </button>
      </span>
    );
  }
  if (state.status === "failed" && state.errorCode) {
    return (
      <span
        role="alert"
        data-testid="answer-read-aloud-error"
        className="text-3xs text-status-failed"
      >
        {t(ERROR_MESSAGE_KEYS[state.errorCode])}
      </span>
    );
  }
  return null;
}
