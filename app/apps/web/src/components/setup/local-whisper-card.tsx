import { Cpu } from "lucide-react";
import { NaraItem } from "@/components/nara";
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
    <NaraItem
      data-testid="local-whisper-card"
      icon={Cpu}
      title="Use local Whisper for dictation"
      sub={
        problem
          ? `${t("settings.voice.localSetup")} (${problem})`
          : recommended && localSttCanRun(local.data)
            ? "Recommended here: this browser has no speech recognition. Runs offline on this machine."
            : "Optional. Private and offline: transcribes on this machine and works in any browser."
      }
      action={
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
      }
      more={
        using ? (
          <>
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
          </>
        ) : null
      }
    />
  );
}
