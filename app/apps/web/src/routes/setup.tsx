import type { SetupStatus, Snapshot } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate, useRouter } from "@tanstack/react-router";
import { Loader2, MessageSquare, Mic } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { NaraItem, NaraList, NaraMark, NaraNote, NaraPage, NaraSteps } from "@/components/nara";
import { localSttCanRun, useLocalStt } from "@/components/settings/local-whisper";
import { useSettings } from "@/components/settings/settings-ui";
import { ProjectSourcePicker } from "@/components/setup/add-project-dialog";
import { SetupChecklist, useSetupStatus } from "@/components/setup/checklist";
import { useClaudeSdkStatus, useInstallClaudeSdk } from "@/components/setup/claude-support";
import { LocalWhisperCard } from "@/components/setup/local-whisper-card";
import { NotificationsRow } from "@/components/setup/notifications-row";
import { Button, EmptyView } from "@/components/ui/design-system";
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
    <NaraList data-testid="setup-voice-list">
      <NaraItem
        icon={Mic}
        title={t("setup.dictation")}
        sub={
          browserStt
            ? t("setup.dictationSupported", { shortcut: formatCombo(shortcut("dictate").combo) })
            : t(
                localSttCanRun(local.data)
                  ? "setup.dictationUnsupported"
                  : "setup.dictationUnsupportedSetup",
              )
        }
        action={
          <span
            className={
              browserStt
                ? "shrink-0 text-[length:var(--t-ui)] text-[var(--diff-add)]"
                : "shrink-0 text-[length:var(--t-ui)] text-fg3"
            }
          >
            {browserStt ? t("setup.available") : t("setup.unavailable")}
          </span>
        }
      />
      <LocalWhisperCard recommended={!browserStt} />
      <NaraItem
        icon={MessageSquare}
        title={t("setup.readAloudTitle")}
        titleId={`${readAloudId}-label`}
        sub={t("setup.readAloudHint")}
        subId={`${readAloudId}-hint`}
        action={
          <>
            <Button
              size="line"
              variant="text"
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
          </>
        }
      />
      <NotificationsRow />
    </NaraList>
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
      <NaraList data-testid="setup-project">
        <NaraItem
          lead={<NaraMark state="checked" />}
          title={created ? created.name : t("setup.project.existing", { count })}
          sub={created ? created.path : t("setup.project.existingHint")}
          action={
            created ? null : (
              <Button
                size="line"
                variant="tonal"
                data-testid="setup-add-project"
                disabled={disabled}
                onClick={onAdd}
              >
                {t("setup.addProject")}
              </Button>
            )
          }
        />
      </NaraList>
    );
  }
  return (
    <EmptyView
      surface="card"
      data-testid="setup-project"
      iconName="folder"
      title={t("setup.project.empty")}
      description={t("setup.project.emptyHint")}
    />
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
    <>
      <NaraPage
        ref={bindEscape}
        testId="setup-wizard"
        footerTestId="setup-footer"
        title={t(current.title)}
        hint={t(current.hint)}
        bar={
          reopened ? (
            <Button variant="text" data-testid="setup-close" disabled={busy} onClick={close}>
              {t("common.close")}
            </Button>
          ) : null
        }
        progress={
          <NaraSteps
            testId="setup-stepper"
            label={t("setup.steps")}
            steps={STEPS.map(({ label }) => ({ id: label, label: t(label) }))}
            current={step}
            disabled={busy || waitingForSdk}
            onPick={setStep}
          />
        }
        notice={
          saveFailed ? (
            <NaraNote
              tone="failed"
              iconAlign="start"
              testId="setup-save-error"
              title={t("setup.saveError")}
              reason={t("setup.saveErrorHint")}
              action={
                <Button
                  size="line"
                  variant="tonal"
                  data-testid="setup-save-retry"
                  disabled={busy}
                  onClick={() => void finish()}
                >
                  {t("setup.saveRetry")}
                </Button>
              }
            />
          ) : null
        }
        start={
          step > 0 ? (
            <Button variant="text" data-testid="setup-back" disabled={busy} onClick={back}>
              {t("setup.back")}
            </Button>
          ) : null
        }
        end={
          <>
            {reopened ? null : (
              <Button
                variant="text"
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
          </>
        }
      >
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
      </NaraPage>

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
    </>
  );
}
