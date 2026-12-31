import { useMutation, useQuery } from "@tanstack/react-query";
import { Volume2 } from "lucide-react";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { NaraNote } from "@/components/nara";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { READ_ALOUD_FULL_MAX_CHARS } from "@/generated/contracts";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { browserSttAvailability, resetBrowserSttAvailability, tts } from "@/lib/voice/engines";
import { stopManualReadAloud } from "@/lib/voice/manual-read-aloud";
import { speak, speechQueue } from "@/lib/voice/speak";
import {
  installedMultilingualModels,
  isKoreanLanguage,
  localSttCanRun,
  localSttModelIsEnglishOnly,
  localSttNeedsSetup,
  useLocalStt,
} from "./local-whisper";
import { SecretField, useSecrets, withSecretStorage } from "./secret-field";
import { LocalWhisperRows } from "./sections-voice-local";
import { Segmented, SettingRow, SettingsSection, useSettings } from "./settings-ui";
import { QuietHoursRow, ShortcutRecorder } from "./voice-controls";

const LANGUAGES = ["auto", "ko-KR", "en-US", "en-GB", "en-ZA", "de-DE", "fr-FR", "es-ES", "nl-NL"];

/** Browser voices, refreshed when the browser finishes loading them. */
function useBrowserVoices() {
  const [voices, setVoices] = useState(() => tts.voices());
  useEffect(() => {
    if (typeof window === "undefined" || !window.speechSynthesis) return;
    const load = () => setVoices(tts.voices());
    window.speechSynthesis.addEventListener("voiceschanged", load);
    load();
    return () => window.speechSynthesis.removeEventListener("voiceschanged", load);
  }, []);
  return voices;
}

export function VoiceSettings() {
  const client = useClient();
  const { settings, update } = useSettings();
  const { t } = useI18n();
  const v = settings.voice;
  const browserVoices = useBrowserVoices();
  const secrets = useSecrets();
  const has = (key: string) => secrets.data?.keys.some((k) => k.key === key && k.set) ?? false;
  const cloudTts = v.readAloud.engine === "elevenlabs";
  const voices = useQuery({
    queryKey: ["eleven-voices", has("elevenlabs.apiKey")],
    queryFn: () => client.voice.voices(),
    enabled: cloudTts && has("elevenlabs.apiKey"),
    retry: false,
  });
  const voiceOptions = cloudTts
    ? (voices.data?.voices ?? []).map((vo) => ({ id: vo.id, label: vo.name }))
    : browserVoices.map((vo) => ({ id: vo.id, label: `${vo.label} (${vo.lang})` }));
  const testVoice = useMutation({
    mutationFn: async () =>
      speechQueue.playNow({
        key: `test-${Date.now()}`,
        play: (signal) =>
          speak(
            client,
            settings,
            "The checkout flake is fixed and verified with fifty green runs.",
            { signal },
          ).catch((e: Error) => {
            toast.error(t("settings.voice.playError"), { description: e.message });
          }),
      }),
  });
  const scopeReasonKey =
    v.readAloud.content === "summary"
      ? cloudTts
        ? "settings.voice.scopeSummaryExternal"
        : "settings.voice.scopeSummaryBrowser"
      : cloudTts
        ? "settings.voice.scopeFullExternal"
        : "settings.voice.scopeFullBrowser";
  const dictationKey = v.dictation.engine === "openai" ? "openai.apiKey" : "elevenlabs.apiKey";
  const browserAvailable = browserSttAvailability() === "available";
  const local = useLocalStt(v.dictation.engine === "local" || !browserAvailable);
  const selectedLocalModel = local.data?.models.find((m) => m.id === v.dictation.local.model);
  const localStatusLabel = !local.data
    ? t("settings.voice.localStatusUnknown")
    : localSttNeedsSetup(local.data)
      ? t("settings.voice.localStatusMissing")
      : selectedLocalModel?.state === "installed"
        ? t("settings.voice.localStatusInstalled")
        : selectedLocalModel?.state === "downloading"
          ? t("settings.voice.localStatusDownloading")
          : selectedLocalModel?.state === "failed"
            ? t("settings.voice.localStatusFailed")
            : selectedLocalModel?.state === "missing"
              ? t("settings.voice.localStatusMissing")
              : t("settings.voice.localStatusUnknown");
  const dictationTargetText =
    v.dictation.engine === "browser"
      ? t("settings.voice.targetBrowser")
      : v.dictation.engine === "local"
        ? t("settings.voice.targetLocal", {
            model: v.dictation.local.model,
            status: localStatusLabel,
          })
        : t("settings.voice.targetExternal", {
            provider: v.dictation.engine === "openai" ? "OpenAI" : "ElevenLabs",
          });
  const koreanEnglishOnlyMismatch =
    v.dictation.engine === "local" &&
    isKoreanLanguage(v.dictation.language) &&
    localSttModelIsEnglishOnly(local.data, v.dictation.local.model);
  const multilingualInstalled = installedMultilingualModels(local.data);
  const koreanEnglishOnlyReason = !local.data
    ? t("settings.voice.koreanEnglishOnlyUnknown")
    : multilingualInstalled.length > 0
      ? t("settings.voice.koreanEnglishOnlyInstalled", {
          models: multilingualInstalled.map((m) => `${m.label} (${m.id})`).join(", "),
        })
      : t("settings.voice.koreanEnglishOnlyNone");

  return (
    <>
      <SettingsSection
        title={t("settings.voice.dictationTitle")}
        description={t("settings.voice.dictationDesc", {
          shortcut: formatCombo(shortcut("dictate").combo),
        })}
      >
        <div className="px-[var(--s4u)] py-[var(--s3u)]">
          <NaraNote
            testId="dictation-scope-note"
            title={t("settings.voice.targetNoteTitle")}
            reason={dictationTargetText}
            tone="info"
            iconAlign="start"
          />
        </div>
        {koreanEnglishOnlyMismatch && (
          <div className="px-[var(--s4u)] pb-[var(--s3u)]">
            <NaraNote
              testId="dictation-korean-english-only-note"
              title={t("settings.voice.koreanEnglishOnlyTitle", {
                model: v.dictation.local.model,
              })}
              reason={koreanEnglishOnlyReason}
              tone="failed"
              iconAlign="start"
            />
          </div>
        )}
        <SettingRow
          label={t("settings.voice.engine")}
          help={
            v.dictation.engine === "browser" ? (
              browserAvailable ? (
                t("settings.voice.browserHelp")
              ) : (
                <span data-testid="browser-stt-unavailable">
                  {t("settings.voice.browserUnavailableBefore")}{" "}
                  {!localSttCanRun(local.data) ? (
                    t("settings.voice.browserUnavailableSetup")
                  ) : (
                    <>
                      <button
                        type="button"
                        className="text-foreground underline underline-offset-2"
                        onClick={() => update({ voice: { dictation: { engine: "local" } } })}
                      >
                        {t("settings.voice.browserUnavailableAction")}
                      </button>
                      {t("settings.voice.browserUnavailableAfter")}
                    </>
                  )}
                </span>
              )
            ) : v.dictation.engine === "local" ? (
              t(
                localSttNeedsSetup(local.data)
                  ? "settings.voice.localSetup"
                  : "settings.voice.localHelp",
              )
            ) : has(dictationKey) ? (
              t("settings.voice.cloudHelp")
            ) : (
              t("settings.voice.addKeyHelp", {
                provider: v.dictation.engine === "openai" ? "OpenAI" : "ElevenLabs",
              })
            )
          }
        >
          <Segmented
            wrap
            value={v.dictation.engine}
            onChange={(engine) => {
              // Picking the browser engine again gives a remembered failure another try.
              if (engine === "browser") resetBrowserSttAvailability();
              update({ voice: { dictation: { engine } } });
            }}
            options={[
              {
                value: "browser",
                label:
                  browserAvailable || v.dictation.engine === "browser"
                    ? t("settings.voice.browser")
                    : t("settings.voice.browserUnavailable"),
              },
              { value: "local", label: t("settings.voice.localWhisper") },
              { value: "elevenlabs", label: "ElevenLabs" },
              { value: "openai", label: "OpenAI" },
            ]}
          />
        </SettingRow>
        {v.dictation.engine === "local" && <LocalWhisperRows />}
        <SettingRow
          label={t("settings.voice.language")}
          help={
            v.dictation.engine === "browser"
              ? t("settings.voice.languageBrowserHelp")
              : t("settings.voice.languageAutoHelp")
          }
        >
          <Select
            value={v.dictation.language ?? "auto"}
            onValueChange={(language) =>
              update({ voice: { dictation: { language: language === "auto" ? null : language } } })
            }
          >
            <SelectTrigger
              size="sm"
              className="w-40"
              aria-label={t("settings.voice.dictationLanguageAria")}
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {LANGUAGES.map((l) => (
                <SelectItem key={l} value={l}>
                  {l === "auto" ? t("settings.voice.auto") : l}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </SettingRow>
        <SettingRow
          label={t("settings.voice.pushToTalk")}
          help={t("settings.voice.pushToTalkHelp", {
            mod: formatCombo("mod"),
            alt: formatCombo("alt"),
          })}
        >
          <ShortcutRecorder
            value={v.dictation.pushToTalkShortcut}
            onChange={(pushToTalkShortcut) =>
              update({ voice: { dictation: { pushToTalkShortcut } } })
            }
          />
        </SettingRow>
        {v.dictation.engine === "openai" && (
          <SettingRow
            label={t("settings.voice.openaiKey")}
            help={withSecretStorage(t("settings.voice.openaiKeyHelp"), secrets.data?.backend, t)}
          >
            <SecretField secret="openai.apiKey" label="OpenAI key" />
          </SettingRow>
        )}
      </SettingsSection>

      <SettingsSection
        title={t("settings.voice.readAloudTitle")}
        description={t("settings.voice.readAloudDesc")}
      >
        <div className="px-[var(--s4u)] py-[var(--s3u)]">
          <NaraNote
            testId="read-aloud-scope-note"
            title={t("settings.voice.scopeNoteTitle")}
            reason={t(scopeReasonKey)}
            tone="info"
            iconAlign="start"
          />
        </div>
        <SettingRow
          label={t("settings.voice.readAloudEnable")}
          help={t("settings.voice.readAloudEnableHelp")}
        >
          <Switch
            aria-label={t("settings.voice.readAloudEnable")}
            checked={v.readAloud.enabled}
            onCheckedChange={(enabled) => {
              if (!enabled) stopManualReadAloud("user");
              update({ voice: { readAloud: { enabled } } });
            }}
          />
        </SettingRow>
        <SettingRow
          label={t("settings.voice.whatToRead")}
          help={
            v.readAloud.content === "summary"
              ? t("settings.voice.summaryHelp")
              : t("settings.voice.fullHelp", {
                  max: READ_ALOUD_FULL_MAX_CHARS.toLocaleString("en-US"),
                })
          }
        >
          <Segmented
            value={v.readAloud.content}
            onChange={(content) => {
              stopManualReadAloud("user");
              update({ voice: { readAloud: { content } } });
            }}
            options={[
              { value: "summary", label: t("settings.voice.tldr") },
              { value: "full", label: t("settings.voice.fullMessage") },
            ]}
          />
        </SettingRow>
        <SettingRow
          label={t("settings.voice.announceSpeaker")}
          help={t("settings.voice.announceSpeakerHelp")}
        >
          <Switch
            aria-label={t("settings.voice.announceSpeaker")}
            checked={v.readAloud.announceSpeaker}
            onCheckedChange={(announceSpeaker) => {
              stopManualReadAloud("user");
              update({ voice: { readAloud: { announceSpeaker } } });
            }}
          />
        </SettingRow>
        <SettingRow label={t("settings.voice.engine")}>
          <Segmented
            value={v.readAloud.engine}
            // Voice ids differ per engine, so switching resets the voice.
            onChange={(engine) => {
              stopManualReadAloud("user");
              update({ voice: { readAloud: { engine, voice: null } } });
            }}
            options={[
              { value: "browser", label: t("settings.voice.browserFree") },
              { value: "elevenlabs", label: "ElevenLabs" },
            ]}
          />
        </SettingRow>
        <SettingRow
          label={t("settings.voice.voice")}
          help={
            cloudTts && !has("elevenlabs.apiKey")
              ? t("settings.voice.addElevenKey")
              : voices.error
                ? voices.error.message
                : undefined
          }
        >
          <div className="flex items-center gap-2">
            <Select
              value={v.readAloud.voice ?? "default"}
              onValueChange={(voice) => {
                stopManualReadAloud("user");
                update({ voice: { readAloud: { voice: voice === "default" ? null : voice } } });
              }}
            >
              <SelectTrigger size="sm" className="w-56" aria-label={t("settings.voice.voiceAria")}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="default">
                  {cloudTts ? t("settings.voice.defaultVoice") : t("settings.voice.systemDefault")}
                </SelectItem>
                {voiceOptions.slice(0, 60).map((vo) => (
                  <SelectItem key={vo.id} value={vo.id}>
                    {vo.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Button
              size="sm"
              variant="outline"
              disabled={
                (cloudTts ? !has("elevenlabs.apiKey") : !tts.supported) || testVoice.isPending
              }
              onClick={() => testVoice.mutate()}
            >
              <Volume2 /> {t("settings.voice.test")}
            </Button>
          </div>
        </SettingRow>
        <SettingRow
          label={t("settings.voice.onlyUnfocused")}
          help={t("settings.voice.onlyUnfocusedHelp")}
        >
          <Switch
            aria-label={t("settings.voice.onlyUnfocused")}
            checked={v.readAloud.onlyWhenUnfocused}
            onCheckedChange={(onlyWhenUnfocused) =>
              update({ voice: { readAloud: { onlyWhenUnfocused } } })
            }
          />
        </SettingRow>
        <QuietHoursRow />
        <SettingRow
          label={t("settings.voice.elevenKey")}
          help={withSecretStorage(t("settings.voice.elevenKeyHelp"), secrets.data?.backend, t)}
        >
          <SecretField secret="elevenlabs.apiKey" label="ElevenLabs key" />
        </SettingRow>
      </SettingsSection>
    </>
  );
}
