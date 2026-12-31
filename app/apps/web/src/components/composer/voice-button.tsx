import type { Settings } from "@codeden/contracts";
import { Loader2, Mic, MicOff } from "lucide-react";
import { isKoreanLanguage, localSttModelIsEnglishOnly } from "@/components/settings/local-whisper";
import { useSettings } from "@/components/settings/settings-ui";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { useI18n } from "@/lib/i18n";
import { formatCombo } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import type { Dictation } from "./use-dictation";

export function getDictationTargetHint(
  t: ReturnType<typeof useI18n>["t"],
  dictationSettings: Settings["voice"]["dictation"],
): { text: string; warning: boolean } {
  if (dictationSettings.engine === "browser") {
    return { text: t("composer.voice.targetBrowser"), warning: false };
  }
  if (dictationSettings.engine === "local") {
    const warning =
      isKoreanLanguage(dictationSettings.language) &&
      localSttModelIsEnglishOnly(undefined, dictationSettings.local.model);
    return {
      text: [
        t("composer.voice.targetLocal", { model: dictationSettings.local.model }),
        warning ? t("composer.voice.koreanEnglishOnlyHint") : null,
      ]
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

/**
 * Dictation button (§11.3): toggles dictation (or hold the push-to-talk shortcut) and stays
 * honest when no engine is available. While the last segments are transcribed after stopping,
 * it shows a spinner until the text is in.
 */
export function VoiceButton({ dictation, disabled }: { dictation: Dictation; disabled?: boolean }) {
  const { t } = useI18n();
  const { settings } = useSettings();
  const { engine, phase, combo, pushToTalk, toggle } = dictation;
  const recording = phase === "listening";
  const finishing = phase === "finishing";
  const targetHint =
    !engine.supported || recording || finishing
      ? null
      : getDictationTargetHint(t, settings.voice.dictation).text;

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
    </TooltipProvider>
  );
}
