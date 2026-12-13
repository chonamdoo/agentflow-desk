import { Loader2, Mic, MicOff } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useI18n } from "@/lib/i18n";
import { formatCombo } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import type { Dictation } from "./use-dictation";

/**
 * Dictation button (§11.3): toggles dictation (or hold the push-to-talk shortcut) and stays
 * honest when no engine is available. While the last segments are transcribed after stopping,
 * it shows a spinner until the text is in.
 */
export function VoiceButton({ dictation }: { dictation: Dictation }) {
  const { t } = useI18n();
  const { engine, phase, combo, pushToTalk, toggle } = dictation;
  const recording = phase === "listening";
  const finishing = phase === "finishing";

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
    <Tooltip>
      <TooltipTrigger asChild>
        <span>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            disabled={!engine.supported || finishing}
            onClick={toggle}
            aria-label={label}
            aria-pressed={recording}
            className={cn(
              "relative size-[44px] border-0 text-muted-foreground focus-visible:ring-0 focus-visible:outline-solid focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--sealed,var(--ring))]",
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
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}
