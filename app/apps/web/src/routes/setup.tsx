import type { SetupStatus, Snapshot } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { AlertCircle, ArrowRight, Check, Loader2, Mic, Volume2 } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import { localSttCanRun, useLocalStt } from "@/components/settings/local-whisper";
import { useSettings } from "@/components/settings/settings-ui";
import { ProjectSourcePicker } from "@/components/setup/add-project-dialog";
import { SetupChecklist, useSetupStatus } from "@/components/setup/checklist";
import { useClaudeSdkStatus, useInstallClaudeSdk } from "@/components/setup/claude-support";
import { LocalWhisperCard } from "@/components/setup/local-whisper-card";
import { NotificationsRow } from "@/components/setup/notifications-row";
import { FirstRunAfBanner } from "@/components/shell/first-run-af-banner";
import { Logo } from "@/components/shell/logo";
import { Button } from "@/components/ui/design-system";
import { Switch } from "@/components/ui/switch";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { setupKey, snapshotKey } from "@/lib/queries";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { stt, tts } from "@/lib/voice/engines";

const STEP_KEYS = ["setup.step.tools", "setup.step.extras", "setup.step.project"] as const;

function Extras() {
  const { settings, update } = useSettings();
  const { t } = useI18n();
  const readAloudId = useId();
  const browserStt = stt.supported;
  const local = useLocalStt();
  return (
    <div className="space-y-4">
      <div className="wlist" data-testid="setup-voice-list">
        <div className="wrow">
          <Mic className="ic size-5" aria-hidden="true" />
          <div className="min-w-0">
            <div className="t-ui font-medium text-foreground">{t("setup.dictation")}</div>
            <div className="t-2xs ink3 mt-0.5">
              {browserStt
                ? t("setup.dictationSupported", {
                    shortcut: formatCombo(shortcut("dictate").combo),
                  })
                : t(
                    localSttCanRun(local.data)
                      ? "setup.dictationUnsupported"
                      : "setup.dictationUnsupportedSetup",
                  )}
            </div>
          </div>
          <span
            className={cn("t-2xs shrink-0 font-medium", browserStt ? "text-[var(--done)]" : "ink4")}
          >
            {browserStt ? t("setup.available") : t("setup.unavailable")}
          </span>
        </div>
        <LocalWhisperCard recommended={!browserStt} />
        <div className="wrow">
          <Volume2 className="ic size-5" aria-hidden="true" />
          <div className="min-w-0">
            <div id={`${readAloudId}-label`} className="t-ui font-medium text-foreground">
              {t("setup.readAloudTitle")}
            </div>
            <div id={`${readAloudId}-hint`} className="t-2xs ink3 mt-0.5">
              {t("setup.readAloudHint")}
            </div>
          </div>
          <div className="flex shrink-0 items-center gap-3">
            <Button
              size="xs"
              variant="outline"
              disabled={!tts.supported}
              onClick={() => tts.speak(t("setup.testSpeech"))}
            >
              {t("setup.test")}
            </Button>
            <Switch
              aria-labelledby={`${readAloudId}-label`}
              aria-describedby={`${readAloudId}-hint`}
              checked={settings.voice.readAloud.enabled}
              onCheckedChange={(enabled) => update({ voice: { readAloud: { enabled } } })}
            />
          </div>
        </div>
        <NotificationsRow />
      </div>
      <p className="t-2xs ink3 max-w-[62ch]">{t("setup.extrasFootnote")}</p>
    </div>
  );
}

export function SetupPage() {
  const client = useClient();
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [step, setStep] = useState(0);
  const status = useSetupStatus({ staleTime: 60_000 });
  const ready = status.data?.ready ?? false;
  const claudeInstalled = status.data?.checks.some((c) => c.id === "claude" && c.installed);
  const sdk = useClaudeSdkStatus(claudeInstalled === true).data;
  const installSdk = useInstallClaudeSdk();
  const [waitingForSdk, setWaitingForSdk] = useState(false);
  const savingRef = useRef(false);
  const createdProjectIdRef = useRef<string | undefined>(undefined);
  const [saving, setSaving] = useState(false);
  const [creatingProject, setCreatingProject] = useState(false);
  const busy = saving || creatingProject;
  const [saveFailure, setSaveFailure] = useState<{ projectId: string | undefined } | null>(null);
  const statusUnavailable = status.isError && !status.data;
  useEffect(() => {
    if (!waitingForSdk || sdk?.state === "installing") return;
    setWaitingForSdk(false);
    if (sdk?.state === "ready") setStep(1);
  }, [waitingForSdk, sdk?.state]);
  const next = async () => {
    if (
      step === 0 &&
      claudeInstalled &&
      (sdk?.state === "missing" || sdk?.state === "installing")
    ) {
      const started = sdk.state === "missing" ? await installSdk() : sdk;
      if (started?.state === "ready") setStep(1);
      else if (started?.state === "installing") setWaitingForSdk(true);
      return;
    }
    setStep(step + 1);
  };
  const finish = async (createdProjectId?: string) => {
    if (createdProjectId) createdProjectIdRef.current = createdProjectId;
    if (savingRef.current) return;
    savingRef.current = true;
    setSaving(true);
    setSaveFailure(null);
    try {
      await client.completeSetup();
    } catch {
      setSaveFailure({ projectId: createdProjectIdRef.current });
      return;
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
    queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
      s
        ? {
            ...s,
            settings: { ...s.settings, setup: { ...s.settings.setup, completed: true } },
          }
        : s,
    );
    queryClient.setQueryData<SetupStatus>(setupKey, (prev) =>
      prev ? { ...prev, setupCompleted: true } : prev,
    );
    const projectId = createdProjectIdRef.current;
    void navigate(
      projectId ? { to: "/projects/$projectId/new", params: { projectId } } : { to: "/" },
    );
  };

  return (
    <div
      className="wiz relative min-h-dvh overflow-y-auto bg-background"
      data-testid="setup-wizard"
    >
      <div
        aria-hidden
        className="pointer-events-none absolute inset-x-0 top-0 h-96 bg-[radial-gradient(50%_100%_at_50%_0%,var(--glow),transparent)]"
      />
      <div className="wiz-body relative flex-1">
        <div className="wiz-col">
          <div className="mb-8 flex flex-col items-center text-center">
            <div className="wiz-mark">
              <Logo className="size-10" />
            </div>
            <h1 className="t-display mt-6">{t("setup.welcomeTitle")}</h1>
            <p className="t-body ink3 mx-auto mt-3 max-w-[44ch]">{t("setup.welcomeSubtitle")}</p>
          </div>

          <ol className="step mb-7 flex-wrap gap-y-2" data-testid="setup-stepper">
            {STEP_KEYS.map((key, i) => {
              const stepState = i < step ? "done" : i === step ? "now" : "next";
              return (
                <li key={key} className="flex items-center">
                  <button
                    type="button"
                    data-s={stepState}
                    aria-current={i === step ? "step" : undefined}
                    disabled={busy}
                    onClick={() => i <= step && setStep(i)}
                    className={cn(
                      "step-i border-0 bg-transparent transition-colors",
                      i <= step ? "cursor-pointer" : "cursor-default",
                    )}
                  >
                    <span className="step-n">
                      {i < step ? <Check className="size-4" strokeWidth={2.5} /> : i + 1}
                    </span>
                    <span>{t(key)}</span>
                  </button>
                  {i < STEP_KEYS.length - 1 && <span className="step-l" aria-hidden="true" />}
                </li>
              );
            })}
          </ol>

          {step === 0 && <FirstRunAfBanner className="mb-4 px-0 pt-0" />}
          {step === 0 && <SetupChecklist />}
          {step === 1 && <Extras />}
          {step === 2 && (
            <ProjectSourcePicker
              submitLabel={t("setup.addProjectFinish")}
              disabled={saving}
              onCreatingChange={setCreatingProject}
              onCreated={(id) => void finish(id)}
            />
          )}

          {saveFailure ? (
            <div
              role="alert"
              data-testid="setup-save-error"
              className="mt-[var(--s4u)] flex flex-wrap items-center justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border border-destructive/40 bg-destructive/5 px-[var(--s4u)] py-[var(--s3_5u)] text-[length:var(--t-body)]"
            >
              <div className="flex min-w-0 flex-1 items-start gap-[var(--s2_5u)]">
                <AlertCircle
                  className="mt-[var(--s0_5u)] size-4 shrink-0 text-destructive"
                  aria-hidden="true"
                />
                <div className="min-w-0">
                  <p className="font-medium text-foreground">{t("setup.saveError")}</p>
                  <p className="mt-[var(--s0_5u)] text-[length:var(--t-2xs)] break-words text-muted-foreground">
                    {t("setup.saveErrorHint")}
                  </p>
                </div>
              </div>
              <Button
                size="sm"
                variant="outline"
                data-testid="setup-save-retry"
                disabled={busy}
                onClick={() => void finish(saveFailure.projectId)}
              >
                {t("setup.saveRetry")}
              </Button>
            </div>
          ) : null}

          <div className="mt-6 flex items-center justify-between gap-3.5">
            <Button
              variant="ghost"
              className="text-muted-foreground"
              disabled={busy}
              onClick={() => void finish()}
            >
              {t("setup.skip")}
            </Button>
            {step < 2 ? (
              <Button
                disabled={busy || (step === 0 && !ready) || waitingForSdk}
                onClick={() => void next()}
              >
                {waitingForSdk
                  ? t("setup.installingClaude")
                  : step === 0 && claudeInstalled && sdk?.state === "failed"
                    ? t("setup.continueAnyway")
                    : step === 1 || ready || statusUnavailable
                      ? t("setup.continue")
                      : t("setup.waitingProvider")}{" "}
                {waitingForSdk ? <Loader2 className="animate-spin" /> : <ArrowRight />}
              </Button>
            ) : (
              <Button variant="outline" disabled={busy} onClick={() => void finish()}>
                {t("setup.addLater")}
              </Button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
