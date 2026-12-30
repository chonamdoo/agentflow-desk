import type { SetupStatus, Snapshot } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate, useRouter } from "@tanstack/react-router";
import { Check, FolderOpen, Loader2, Mic, Volume2, X } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { localSttCanRun, useLocalStt } from "@/components/settings/local-whisper";
import { useSettings } from "@/components/settings/settings-ui";
import { ProjectSourcePicker } from "@/components/setup/add-project-dialog";
import { SetupChecklist, useSetupStatus } from "@/components/setup/checklist";
import { useClaudeSdkStatus, useInstallClaudeSdk } from "@/components/setup/claude-support";
import { LocalWhisperCard } from "@/components/setup/local-whisper-card";
import { NotificationsRow } from "@/components/setup/notifications-row";
import { Logo } from "@/components/shell/logo";
import { Button } from "@/components/ui/design-system";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Switch } from "@/components/ui/switch";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { isImeComposingEvent } from "@/lib/project-navigation-state";
import { setupKey, snapshotKey, useSnapshotData } from "@/lib/queries";
import { isSetupCompleted } from "@/lib/setup-compat";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { stt, tts } from "@/lib/voice/engines";

const STEPS = [
  { label: "setup.step.tools", title: "setup.title.tools", hint: "setup.hint.tools" },
  { label: "setup.step.extras", title: "setup.title.extras", hint: "setup.hint.extras" },
  { label: "setup.step.project", title: "setup.title.project", hint: "setup.hint.project" },
] as const;

function Extras() {
  const { settings, update } = useSettings();
  const { t } = useI18n();
  const readAloudId = useId();
  const browserStt = stt.supported;
  const local = useLocalStt();
  return (
    <div className="space-y-3">
      <div className="wlist [&_.wrow]:px-4 [&_.wrow]:py-2.5" data-testid="setup-voice-list">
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
      <p className="t-2xs ink3 pl-1">{t("setup.extrasFootnote")}</p>
    </div>
  );
}

function FirstProject({
  created,
  count,
  disabled,
  onAdd,
}: {
  created: { name: string; path: string } | undefined;
  count: number;
  disabled: boolean;
  onAdd: () => void;
}) {
  const { t } = useI18n();
  if (created || count > 0) {
    return (
      <div className="wlist" data-testid="setup-project">
        <div className="wrow px-4 py-2.5">
          <span className="mk shrink-0" data-r="ok">
            <Check className="size-3.5" strokeWidth={2.5} aria-hidden="true" />
          </span>
          <div className="min-w-0">
            <div className="t-ui font-medium break-words text-foreground">
              {created ? created.name : t("setup.project.existing", { count })}
            </div>
            <div className="t-2xs ink3 mt-0.5 break-all">
              {created ? created.path : t("setup.project.existingHint")}
            </div>
          </div>
          {created ? (
            <span />
          ) : (
            <Button
              size="sm"
              variant="outline"
              data-testid="setup-add-project"
              disabled={disabled}
              onClick={onAdd}
            >
              {t("setup.addProject")}
            </Button>
          )}
        </div>
      </div>
    );
  }
  return (
    <div
      className="wlist flex flex-col items-center px-6 py-[var(--s7u)] text-center"
      data-testid="setup-project"
    >
      <FolderOpen className="size-7 text-[var(--fg3)]" strokeWidth={1.5} aria-hidden="true" />
      <p className="t-body mt-2 font-semibold text-foreground">{t("setup.project.empty")}</p>
      <p className="t-ui ink3 mt-1">{t("setup.project.emptyHint")}</p>
    </div>
  );
}

export function SetupPage() {
  const client = useClient();
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const router = useRouter();
  const [step, setStep] = useState(0);
  const [finished, setFinished] = useState(false);
  const reopened = useSnapshotData((s) => isSetupCompleted(s.settings), false) && !finished;
  const projects = useSnapshotData((s) => s.projects, undefined) ?? [];
  const primaryRef = useRef<HTMLButtonElement>(null);
  const status = useSetupStatus({ staleTime: 60_000 });
  const ready = status.data?.ready ?? false;
  const statusUnavailable = status.isError && !status.data;
  const claudeInstalled = status.data?.checks.some((c) => c.sdkRequired === true && c.installed);
  const sdk = useClaudeSdkStatus(claudeInstalled === true).data;
  const installSdk = useInstallClaudeSdk();
  const [waitingForSdk, setWaitingForSdk] = useState(false);
  const savingRef = useRef(false);
  const createdProjectIdRef = useRef<string | undefined>(undefined);
  const [createdProjectId, setCreatedProjectId] = useState<string>();
  const [addingProject, setAddingProject] = useState(false);
  const [saving, setSaving] = useState(false);
  const [creatingProject, setCreatingProject] = useState(false);
  const busy = saving || creatingProject;
  const [saveFailed, setSaveFailed] = useState(false);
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
    if (projectId) {
      createdProjectIdRef.current = projectId;
      setCreatedProjectId(projectId);
    }
    if (savingRef.current) return;
    savingRef.current = true;
    setSaving(true);
    setSaveFailed(false);
    try {
      await client.completeSetup();
    } catch {
      setSaveFailed(true);
      return;
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
    setFinished(true);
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
    const target = createdProjectIdRef.current;
    void navigate(
      target ? { to: "/projects/$projectId/new", params: { projectId: target } } : { to: "/new" },
    );
  };
  const back = () => {
    setStep(step - 1);
    primaryRef.current?.focus();
  };
  const close = useCallback(() => {
    if (router.history.canGoBack()) router.history.back();
    else void navigate({ to: "/" });
  }, [router, navigate]);
  const escapeCloses = reopened && !busy && !addingProject;
  const bindEscape = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node || !escapeCloses) return;
      const onKeyDown = (event: KeyboardEvent) => {
        if (event.key !== "Escape" || event.defaultPrevented || isImeComposingEvent(event)) return;
        event.preventDefault();
        close();
      };
      window.addEventListener("keydown", onKeyDown);
      return () => window.removeEventListener("keydown", onKeyDown);
    },
    [escapeCloses, close],
  );
  const current = STEPS[step] ?? STEPS[0];
  const lastStep = step === STEPS.length - 1;
  const visibleProjects = projects.filter((project) => !project.archivedAt);
  const createdProject = projects.find((project) => project.id === createdProjectId);
  const canStart = createdProjectId !== undefined || visibleProjects.length > 0;
  const primary = waitingForSdk
    ? { label: t("setup.installingClaude"), disabled: true, run: () => undefined }
    : !lastStep
      ? {
          label:
            step === 0 && claudeInstalled && sdk?.state === "failed"
              ? t("setup.continueAnyway")
              : t("setup.continue"),
          disabled: busy || (step === 0 && !ready && !statusUnavailable && !reopened),
          run: () => void next(),
        }
      : canStart
        ? { label: t("setup.start"), disabled: busy, run: () => void finish() }
        : {
            label: t("setup.addProject"),
            disabled: busy,
            run: () => setAddingProject(true),
          };

  return (
    <div
      ref={bindEscape}
      className="flex h-dvh flex-col overflow-hidden bg-background"
      data-testid="setup-wizard"
    >
      <main className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-thin">
        {reopened ? (
          <div className="flex shrink-0 justify-end px-4 pt-3">
            <Button
              size="sm"
              variant="ghost"
              data-testid="setup-close"
              disabled={busy}
              onClick={close}
            >
              <X /> {t("common.close")}
            </Button>
          </div>
        ) : null}
        <div className="m-auto w-full max-w-[580px] px-4 py-8 [@media(max-height:560px)]:py-2">
          <div
            className="flex flex-col items-center text-center [@media(max-height:560px)]:flex-row [@media(max-height:560px)]:justify-center [@media(max-height:560px)]:gap-2.5"
            aria-live="polite"
          >
            <Logo className="size-12 [@media(max-height:560px)]:size-6" />
            <h1 className="t-display mt-4 [@media(max-height:560px)]:mt-0 [@media(max-height:560px)]:text-[length:var(--t-title)]">
              {t(current.title)}
            </h1>
            <p className="t-body ink3 mt-2 [@media(max-height:560px)]:hidden">{t(current.hint)}</p>
          </div>

          <ol
            className="step my-6 max-[359px]:-mx-2 [@media(max-height:560px)]:my-3"
            data-testid="setup-stepper"
          >
            {STEPS.map(({ label }, i) => (
              <li key={label} className="flex min-w-0 items-center">
                <button
                  type="button"
                  data-s={i < step ? "done" : i === step ? "now" : "next"}
                  aria-current={i === step ? "step" : undefined}
                  disabled={busy || waitingForSdk || i > step}
                  onClick={() => setStep(i)}
                  className="step-i gap-1.5 border-0 bg-transparent px-1 py-1 shadow-none max-[359px]:gap-1 max-[359px]:px-0.5 max-[359px]:text-[length:var(--t-2xs)]"
                >
                  <span className="step-n max-[359px]:size-5">
                    {i < step ? <Check className="size-3.5" strokeWidth={2.5} /> : i + 1}
                  </span>
                  <span>{t(label)}</span>
                </button>
                {i < STEPS.length - 1 && (
                  <span
                    className="step-l mx-2 w-5 max-sm:mx-0.5 max-sm:w-2 max-[359px]:mx-0 max-[359px]:w-1"
                    aria-hidden="true"
                  />
                )}
              </li>
            ))}
          </ol>

          {step === 0 && <SetupChecklist />}
          {step === 1 && <Extras />}
          {step === 2 && (
            <FirstProject
              created={createdProject}
              count={visibleProjects.length}
              disabled={busy}
              onAdd={() => setAddingProject(true)}
            />
          )}
        </div>
      </main>

      <footer className="shrink-0 border-t border-border" data-testid="setup-footer">
        <div className="mx-auto w-full max-w-[580px] px-4 py-2.5">
          {saveFailed ? (
            <div
              role="alert"
              data-testid="setup-save-error"
              className="mb-2.5 flex items-center justify-between gap-3 rounded-[var(--r-lg)] border border-destructive/40 bg-destructive/5 px-4 py-2.5"
            >
              <div className="min-w-0">
                <p className="t-ui font-medium text-foreground">{t("setup.saveError")}</p>
                <p className="t-2xs mt-0.5 break-words text-muted-foreground [@media(max-height:560px)]:hidden">
                  {t("setup.saveErrorHint")}
                </p>
              </div>
              <Button
                size="sm"
                variant="outline"
                data-testid="setup-save-retry"
                disabled={busy}
                onClick={() => void finish()}
              >
                {t("setup.saveRetry")}
              </Button>
            </div>
          ) : null}
          <div className="flex items-center gap-2">
            {step > 0 ? (
              <Button
                variant="ghost"
                className="-ml-2 text-muted-foreground"
                data-testid="setup-back"
                disabled={busy}
                onClick={back}
              >
                {t("setup.back")}
              </Button>
            ) : null}
            <span className="flex-1" />
            {reopened ? null : (
              <Button
                variant="ghost"
                className="text-muted-foreground"
                data-testid="setup-skip"
                disabled={busy}
                onClick={() => void finish()}
              >
                {t("setup.skip")}
              </Button>
            )}
            <Button
              ref={primaryRef}
              data-testid="setup-primary"
              disabled={primary.disabled}
              onClick={primary.run}
            >
              {waitingForSdk ? <Loader2 className="animate-spin" /> : null}
              {primary.label}
            </Button>
          </div>
        </div>
      </footer>

      <Dialog
        open={addingProject}
        onOpenChange={(open) => {
          if (!creatingProject) setAddingProject(open);
        }}
      >
        <DialogContent className="sm:max-w-xl" showCloseButton={!creatingProject}>
          <DialogHeader>
            <DialogTitle>{t("addProject.title")}</DialogTitle>
            <DialogDescription>{t("addProject.description")}</DialogDescription>
          </DialogHeader>
          {addingProject ? (
            <ProjectSourcePicker
              submitLabel={t("setup.addProjectFinish")}
              disabled={saving}
              onCreatingChange={setCreatingProject}
              onCreated={(id) => {
                setAddingProject(false);
                void finish(id);
              }}
            />
          ) : null}
        </DialogContent>
      </Dialog>
    </div>
  );
}
