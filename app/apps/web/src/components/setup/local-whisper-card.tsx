import { Cpu } from "lucide-react";
import {
  localSttCanRun,
  localSttProblem,
  useLocalStt,
  useLocalSttActions,
  WhisperModelSelect,
  WhisperModelStatus,
} from "@/components/settings/local-whisper";
import { WhisperTest } from "@/components/settings/local-whisper-test";
import { useSettings } from "@/components/settings/settings-ui";
import { Switch } from "@/components/ui/switch";
import { useI18n } from "@/lib/i18n";

/**
 * First-run setup (§14): optional local Whisper for dictation. Turning it on picks the
 * engine and starts the download, which carries on in the background if the user moves on;
 * nothing here blocks finishing setup.
 */
export function LocalWhisperCard({ recommended }: { recommended: boolean }) {
  const { settings, update } = useSettings();
  const { t } = useI18n();
  const local = useLocalStt();
  const actions = useLocalSttActions();
  const dictation = settings.voice.dictation;
  const using = dictation.engine === "local";
  const model = local.data?.models.find((m) => m.id === dictation.local.model);
  const problem = localSttProblem(local.data);
  return (
    <div
      className="shadow-[inset_0_-1px_0_var(--line)] last:shadow-none"
      data-testid="local-whisper-card"
    >
      <div className="wrow !shadow-none">
        <Cpu className="ic size-5" aria-hidden="true" />
        <div className="min-w-0">
          <div className="t-ui font-medium text-foreground">Use local Whisper for dictation</div>
          <div className="t-2xs ink3 mt-0.5">
            {problem
              ? `${t("settings.voice.localSetup")} (${problem})`
              : recommended && localSttCanRun(local.data)
                ? "Recommended here: this browser has no speech recognition. Runs offline on this machine."
                : "Optional. Private and offline: transcribes on this machine and works in any browser."}
          </div>
        </div>
        <Switch
          aria-label="Use local Whisper for dictation"
          checked={using}
          disabled={problem !== null && !using}
          onCheckedChange={(on) => {
            update({ voice: { dictation: { engine: on ? "local" : "browser" } } });
            if (on && (model?.state === "missing" || model?.state === "failed")) {
              void actions.download(model.id);
            }
          }}
        />
      </div>
      {using && (
        <div className="flex flex-col gap-3 pr-5 pb-4 pl-[calc(var(--s8u)+var(--s3u))]">
          <WhisperModelSelect
            status={local.data}
            value={dictation.local.model}
            onChange={(id) => update({ voice: { dictation: { local: { model: id } } } })}
          />
          <WhisperModelStatus status={local.data} modelId={dictation.local.model} />
          <WhisperTest
            disabled={model?.state !== "installed" || problem !== null}
            language={dictation.language}
          />
        </div>
      )}
    </div>
  );
}
