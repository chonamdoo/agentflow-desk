import type { LocalSttStatus, Settings } from "@codeden/contracts";
import { Loader2, Mic, MicOff } from "lucide-react";
import {
  installedMultilingualModels,
  isKoreanLanguage,
  localSttModelIsEnglishOnly,
  localSttModelStatusKey,
  localSttNeedsSetup,
  useLocalStt,
} from "@/components/settings/local-whisper";
import { useSettings } from "@/components/settings/settings-ui";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { useI18n } from "@/lib/i18n";
import { formatCombo } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import type { Dictation } from "./use-dictation";

export interface DictationTargetHint {
  readonly text: string;
  readonly warning: boolean;
}

export function getDictationTargetHint(
  t: ReturnType<typeof useI18n>["t"],
  dictationSettings: Settings["voice"]["dictation"],
  localStatus?: LocalSttStatus,
): DictationTargetHint {
  if (dictationSettings.engine === "browser") {
    return { text: t("composer.voice.targetBrowser"), warning: false };
  }
  if (dictationSettings.engine === "local") {
    const modelId = dictationSettings.local.model;
    const statusLabel = t(localSttModelStatusKey(localStatus, modelId));
    const warning =
      isKoreanLanguage(dictationSettings.language) &&
      localSttModelIsEnglishOnly(localStatus, modelId);
    const multilingual =
      warning && localStatus && !localSttNeedsSetup(localStatus)
        ? installedMultilingualModels(localStatus)
        : [];
    const warningText = !warning
      ? null
      : multilingual.length > 0
        ? t("composer.voice.koreanEnglishOnlyRecommend", {
            models: multilingual.map((m) => m.id).join(", "),
          })
        : t("composer.voice.koreanEnglishOnlyHint");
    return {
      text: [t("composer.voice.targetLocal", { model: modelId, status: statusLabel }), warningText]
        .filter(Boolean)
        .join(" · "),
      warning,
    };
  }
  return {
    text: t("composer.voice.targetExternal", {
      provider: dictationSettings.engine === "openai" ? "OpenAI" : "ElevenLabs",
    }),
    warning: false,
  };
}

export function useDictationTargetNotice(visible: boolean): DictationTargetHint | null {
  const { t } = useI18n();
  const { settings } = useSettings();
  const dictationSettings = settings.voice.dictation;
  const local = useLocalStt(visible && dictationSettings.engine === "local");
  if (!visible) return null;
  return getDictationTargetHint(t, dictationSettings, local.data);
}

export function DictationTargetNotice({ notice }: { notice: DictationTargetHint | null }) {
  if (!notice?.warning) return null;
  return (
    <div
      data-testid="dictation-target-notice"
      data-tone="warning"
      title={notice.text}
      className="mb-[var(--s1u)] rounded-[var(--r-sm)] bg-status-waiting/10 px-2 py-0.5 text-2xs leading-tight wrap-anywhere text-status-waiting"
    >
      {notice.text}
    </div>
  );
}

/**
 * Dictation button (§11.3): toggles dictation (or hold the push-to-talk shortcut) and stays
 * honest when no engine is available. While the last segments are transcribed after stopping,
 * it shows a spinner until the text is in.
 */
export function VoiceButton({ dictation, disabled }: { dictation: Dictation; disabled?: boolean }) {
  const { t } = useI18n();
  const { engine, phase, combo, pushToTalk, toggle } = dictation;
  const recording = phase === "listening";
  const confirmation = dictation.confirmation;
  const finishing = phase === "finishing";
  const targetHint = useDictationTargetNotice(
    !disabled && engine.supported && !recording && !finishing,
  )?.text;

  const label = !engine.supported
    ? t("composer.voice.unsupported")
    : finishing
      ? t("composer.voice.transcribing")
      : recording
        ? t("composer.voice.stop")
        : pushToTalk
          ? t("composer.voice.dictateWithHold", {
              combo: formatCombo(combo),
              hold: formatCombo(pushToTalk),
            })
          : t("composer.voice.dictate", { combo: formatCombo(combo) });

  return (
    <TooltipProvider>
      <Tooltip>
        <TooltipTrigger asChild>
          <span>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              disabled={disabled || !engine.supported || finishing}
              onClick={toggle}
              aria-label={label}
              aria-description={targetHint}
              aria-pressed={recording}
              className={cn(
                "relative text-muted-foreground",
                recording &&
                  "bg-status-failed/12 text-status-failed hover:bg-status-failed/20 hover:text-status-failed",
              )}
            >
              {finishing ? (
                <Loader2 className="animate-spin" />
              ) : engine.supported ? (
                <Mic />
              ) : (
                <MicOff />
              )}
              {recording && (
                <span className="absolute inset-0 animate-ping rounded-[inherit] border border-status-failed/40 [animation-duration:1.6s]" />
              )}
            </Button>
          </span>
        </TooltipTrigger>
        <TooltipContent>
          <div>{label}</div>
          {targetHint && <div className="text-2xs opacity-80">{targetHint}</div>}
        </TooltipContent>
      </Tooltip>
      {confirmation && targetHint && (
        <AlertDialog
          open
          onOpenChange={(open) => {
            if (!open) confirmation.dismiss();
          }}
        >
          <AlertDialogContent size="sm" data-testid="voice-before-recording">
            <AlertDialogHeader>
              <AlertDialogTitle>{t("settings.voice.targetNoteTitle")}</AlertDialogTitle>
              <AlertDialogDescription className="wrap-anywhere">
                {targetHint}
                {confirmation.hold && (
                  <span className="mt-[var(--s2u)] block">{t("composer.voice.holdAgain")}</span>
                )}
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel variant="ghost">{t("ambient.cancel")}</AlertDialogCancel>
              <AlertDialogAction data-testid="voice-accept-target" onClick={confirmation.accept}>
                {t(confirmation.hold ? "composer.voice.acknowledge" : "composer.voice.start")}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      )}
    </TooltipProvider>
  );
}
