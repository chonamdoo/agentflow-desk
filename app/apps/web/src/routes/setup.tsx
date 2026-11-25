import type { Snapshot } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { ArrowRight, Check, Loader2, Mic, Volume2 } from "lucide-react";
import { useEffect, useId, useState } from "react";
import { toast } from "sonner";
import { useSettings } from "@/components/settings/settings-ui";
import { ProjectSourcePicker } from "@/components/setup/add-project-dialog";
import { SetupChecklist, useSetupStatus } from "@/components/setup/checklist";
import { useClaudeSdkStatus, useInstallClaudeSdk } from "@/components/setup/claude-support";
import { LocalWhisperCard } from "@/components/setup/local-whisper-card";
import { NotificationsRow } from "@/components/setup/notifications-row";
import { FirstRunAfBanner } from "@/components/shell/first-run-af-banner";
import { Logo } from "@/components/shell/logo";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { useClient } from "@/lib/api";
import { snapshotKey } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { stt, tts } from "@/lib/voice/engines";

const STEPS = ["Check your tools", "Voice & notifications", "First project"];

function Extras() {
  const { settings, update } = useSettings();
  const readAloudId = useId();
  const browserStt = stt.supported;
  return (
    <div className="space-y-4">
      <div className="wlist" data-testid="setup-voice-list">
        <div className="wrow">
          <Mic className="ic size-5" aria-hidden="true" />
          <div className="min-w-0">
            <div className="t-ui font-medium text-foreground">Dictation</div>
            <div className="t-2xs ink3 mt-0.5">
              {browserStt
                ? "Your browser supports speech to text. Press Ctrl Shift M in the composer."
                : "This browser has no speech recognition. Use local Whisper below, or a cloud engine in Settings."}
            </div>
          </div>
          <span
            className={cn("t-2xs shrink-0 font-medium", browserStt ? "text-[var(--done)]" : "ink4")}
          >
            {browserStt ? "Available" : "Unavailable"}
          </span>
        </div>
        <LocalWhisperCard recommended={!browserStt} />
        <div className="wrow">
          <Volume2 className="ic size-5" aria-hidden="true" />
          <div className="min-w-0">
            <div id={`${readAloudId}-label`} className="t-ui font-medium text-foreground">
              Read final messages aloud
            </div>
            <div id={`${readAloudId}-hint`} className="t-2xs ink3 mt-0.5">
              When a turn completes and you're in another tab.
            </div>
          </div>
          <div className="flex shrink-0 items-center gap-3">
            <Button
              size="xs"
              variant="outline"
              disabled={!tts.supported}
              onClick={() => tts.speak("Hi! I'll read agent summaries like this.")}
            >
              Test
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
      <p className="t-2xs ink3 max-w-[62ch]">
        All four can be changed later in Settings. Turning them on here keeps you notified the
        moment an agent needs you.
      </p>
    </div>
  );
}

/** First-run setup (§14): from `npx codeden` to a first session in under a minute. */
export function SetupPage() {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [step, setStep] = useState(0);
  const status = useSetupStatus();
  const ready = status.data?.ready ?? false;
  // Claude Code support installs when the user continues with Claude Code detected (§14).
  const claudeInstalled = status.data?.checks.some((c) => c.id === "claude" && c.installed);
  const sdk = useClaudeSdkStatus(claudeInstalled === true).data;
  const installSdk = useInstallClaudeSdk();
  const [waitingForSdk, setWaitingForSdk] = useState(false);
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
  const finish = async (projectId?: string) => {
    const completedAt = new Date().toISOString();
    // Mirror it right away so "/" doesn't bounce back here while the server catches up.
    queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
      s ? { ...s, settings: { ...s.settings, setup: { completed: true, completedAt } } } : s,
    );
    try {
      await client.completeSetup();
      // `/setup/complete` saves without a live event; the settings PATCH broadcasts
      // `settings.updated`, so every open tab (and a later snapshot) agrees.
      const settings = await client.updateSettings({ setup: { completed: true, completedAt } });
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) => (s ? { ...s, settings } : s));
    } catch (error) {
      toast.error("Setup wasn't saved", {
        description: error instanceof Error ? error.message : String(error),
      });
    }
    // A first project leads straight into its first session: the New session view (§14).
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
            <h1 className="t-display mt-6">Welcome to AgentFlow</h1>
            <p className="t-body ink3 mx-auto mt-3 max-w-[44ch]">
              We'll reuse what's already set up on this machine. Nothing to type if you're already
              signed in.
            </p>
          </div>

          <ol className="step mb-7 flex-wrap gap-y-2" data-testid="setup-stepper">
            {STEPS.map((label, i) => {
              const stepState = i < step ? "done" : i === step ? "now" : "next";
              return (
                <li key={label} className="flex items-center">
                  <button
                    type="button"
                    data-s={stepState}
                    aria-current={i === step ? "step" : undefined}
                    onClick={() => i <= step && setStep(i)}
                    className={cn(
                      "step-i border-0 bg-transparent transition-colors",
                      i <= step ? "cursor-pointer" : "cursor-default",
                    )}
                  >
                    <span className="step-n">
                      {i < step ? <Check className="size-3.5" strokeWidth={2.5} /> : i + 1}
                    </span>
                    <span>{label}</span>
                  </button>
                  {i < STEPS.length - 1 && <span className="step-l" aria-hidden="true" />}
                </li>
              );
            })}
          </ol>

          {step === 0 && <FirstRunAfBanner className="mb-4 px-0 pt-0" />}
          {step === 0 && <SetupChecklist />}
          {step === 1 && <Extras />}
          {step === 2 && (
            <ProjectSourcePicker
              submitLabel="Add project & finish"
              onCreated={(id) => void finish(id)}
            />
          )}

          <div className="mt-6 flex items-center justify-between gap-3.5">
            <Button variant="ghost" className="text-muted-foreground" onClick={() => void finish()}>
              Skip setup
            </Button>
            {step < 2 ? (
              <Button
                disabled={(step === 0 && !ready) || waitingForSdk}
                onClick={() => void next()}
              >
                {waitingForSdk
                  ? "Installing Claude Code support…"
                  : step === 0 && claudeInstalled && sdk?.state === "failed"
                    ? "Continue anyway"
                    : step === 1 || ready
                      ? "Continue"
                      : "Waiting for a provider…"}{" "}
                {waitingForSdk ? <Loader2 className="animate-spin" /> : <ArrowRight />}
              </Button>
            ) : (
              <Button variant="outline" onClick={() => void finish()}>
                I'll add a project later
              </Button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
