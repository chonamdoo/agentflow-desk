import {
  type AutonomyMode,
  type FactoryLimits,
  isFactoryMode,
  type Project,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Check, ChevronDown, X } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { toast } from "sonner";
import { CheckRemoteButton } from "@/components/github/remote-check";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { factoryKeys, modeErrorText, useFactoryStatus, useVision } from "@/lib/factory";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { hasBudget, LimitsEditor, type TuningDraft, tuningDraft } from "./limits-editor";
import { MODES } from "./meta";
import { postMergeWatchEqual } from "./post-merge-watch";

export function ExperimentalBadge({ className }: { className?: string }) {
  const { t } = useI18n();
  return (
    <span className={cn("chip px-1.5 py-px text-3xs font-normal text-fg3", className)}>
      {t("project.modeExperimental")}
    </span>
  );
}

function Requirement({ ok, children }: { ok: boolean; children: ReactNode }) {
  return (
    <li className="flex items-start gap-2 text-xs" data-ok={ok}>
      <span className="mk shrink-0" data-r={ok ? "ok" : "no"}>
        {ok ? <Check className="size-4" aria-hidden /> : <X className="size-4" aria-hidden />}
      </span>
      <span className="min-w-0 pt-1">{children}</span>
    </li>
  );
}

/**
 * Pick a project's autonomy mode (§10.1). The software and dark factory are experimental and need
 * a GitHub project, a vision file and limits with a daily budget; the dialog shows what is
 * missing and edits the limits in place.
 */
export function AutonomyDialog({
  project,
  open,
  onOpenChange,
  initialMode,
}: {
  project: Project;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  initialMode?: AutonomyMode;
}) {
  const client = useClient();
  const { t } = useI18n();
  const modeName = (value: AutonomyMode) => t(`project.mode.${value}`);
  const queryClient = useQueryClient();
  const vision = useVision(project.id);
  const [mode, setMode] = useState<AutonomyMode>(initialMode ?? project.autonomyMode);
  const [limits, setLimits] = useState<FactoryLimits>(project.factoryLimits);
  // The loop's merge-check tuning (saved with the limits).
  const status = useFactoryStatus(project.id, open);
  const savedTuning = status.data?.tuning;
  const [tuning, setTuning] = useState<TuningDraft | null>(null);
  useEffect(() => {
    if (!open) return;
    setMode(initialMode ?? project.autonomyMode);
    setLimits(project.factoryLimits);
  }, [open, initialMode, project.autonomyMode, project.factoryLimits]);
  useEffect(() => {
    if (open && savedTuning) setTuning(tuningDraft(savedTuning));
    if (!open) setTuning(null);
  }, [open, savedTuning]);

  const factory = isFactoryMode(mode);
  const github = project.kind === "github";
  const visionOk = vision.data?.exists ?? false;
  const budgetOk = hasBudget(limits);
  const ready = !factory || (github && visionOk && budgetOk);
  const same = mode === project.autonomyMode;
  const watchAvailable = isCapabilityAvailable(useCapabilities(), "factory.regression_watch");

  const save = useMutation({
    mutationFn: () => {
      const baseLimits = mode === "dark_factory" ? { ...limits, specApproval: false } : limits;
      const includeWatch =
        watchAvailable &&
        !postMergeWatchEqual(limits.postMergeWatch, project.factoryLimits.postMergeWatch);
      const { postMergeWatch: _ignoredWatch, ...limitsWithoutWatch } = baseLimits;
      const outgoingLimits = includeWatch ? baseLimits : limitsWithoutWatch;
      return client.factory.setMode(project.id, {
        mode,
        ...(factory
          ? {
              limits: outgoingLimits,
              ...(tuning ? { tuning } : {}),
            }
          : {}),
      });
    },
    onMutate: () => project.autonomyMode,
    onSuccess: (res, _, previousMode) => {
      toast.success(
        res.mode === previousMode
          ? t("project.modeSaved")
          : t("project.modeChanged", { project: project.name, mode: modeName(res.mode) }),
      );
      void queryClient.invalidateQueries({ queryKey: factoryKeys.all });
      onOpenChange(false);
    },
    onError: (e) => toast.error(t("project.modeFailed"), { description: modeErrorText(e) }),
  });

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-h-[90vh] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{t("project.modeTitle")}</DialogTitle>
          <DialogDescription>
            {t("project.modeDescription", { project: project.name })}
          </DialogDescription>
        </DialogHeader>
        <div className="grid gap-2 sm:grid-cols-2" data-testid="autonomy-modes">
          {MODES.map((id) => (
            <button
              type="button"
              key={id}
              aria-pressed={mode === id}
              onClick={() => setMode(id)}
              className="pick flex flex-col gap-1 p-3 transition-colors"
            >
              <span className="flex items-center gap-2 text-[length:var(--t-ui)] font-medium">
                {modeName(id)}
                {isFactoryMode(id) && <ExperimentalBadge />}
                {project.autonomyMode === id && (
                  <span className="ml-auto text-3xs font-normal text-fg4">
                    {t("project.modeCurrent")}
                  </span>
                )}
              </span>
              <span className="text-2xs leading-relaxed text-fg3">
                {t(`project.modeSummary.${id}`)}
              </span>
              <span className="mt-1 text-3xs text-fg4">{t(`project.modeRoles.${id}`)}</span>
            </button>
          ))}
        </div>
        {factory && (
          <div className="space-y-4 rounded-xl border border-border bg-surface p-4">
            <div>
              <p className="text-[length:var(--t-ui)] font-medium">
                {t("project.modeBefore", { mode: modeName(mode) })}
              </p>
              <ul className="mt-2 space-y-1.5" data-testid="mode-requirements">
                <Requirement ok={github}>
                  {t("project.modeGitHub")}{" "}
                  <span className="text-muted-foreground">
                    {project.kind === "github"
                      ? `(${project.github.owner}/${project.github.repo})`
                      : t("project.modeNoRemote")}
                  </span>
                  {project.kind !== "github" && (
                    <CheckRemoteButton projectId={project.id} layout="inline" className="mt-1.5" />
                  )}
                </Requirement>
                <Requirement ok={visionOk}>
                  {t("project.modeVision")}{" "}
                  <code className="font-mono text-3xs text-muted-foreground">
                    {project.visionPath}
                  </code>{" "}
                  {!visionOk && (
                    <Link
                      to="/projects/$projectId/vision"
                      params={{ projectId: project.id }}
                      className="text-primary hover:underline"
                    >
                      {t("project.modeWriteVision")}
                    </Link>
                  )}
                </Requirement>
                <Requirement ok={budgetOk}>{t("project.modeBudget")}</Requirement>
              </ul>
              <p className="mt-3 text-3xs leading-relaxed text-muted-foreground">
                {t("project.modePipeline")}
              </p>
            </div>
            <LimitsEditor
              limits={limits}
              onChange={setLimits}
              tuning={tuning ?? undefined}
              onTuningChange={setTuning}
              githubLogin={status.data?.githubLogin ?? null}
              dark={mode === "dark_factory"}
            />
          </div>
        )}
        {!factory && isFactoryMode(project.autonomyMode) && (
          <p className="text-2xs text-muted-foreground">
            {t("project.modeLeaving", { mode: modeName(project.autonomyMode) })}
          </p>
        )}
        <DialogFooter>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            {t("project.modeCancel")}
          </Button>
          <Button
            variant="action"
            disabled={!ready || save.isPending || (same && !factory)}
            onClick={() => save.mutate()}
          >
            {same ? t("project.modeSave") : t("project.modeSwitch", { mode: modeName(mode) })}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/** The project's mode as a button that opens the autonomy dialog. */
export function AutonomyModeButton({ project }: { project: Project }) {
  const { t } = useI18n();
  const mode = t(`project.mode.${project.autonomyMode}`);
  const [open, setOpen] = useState(false);
  return (
    <>
      <button
        type="button"
        onClick={() => setOpen(true)}
        className="flex min-h-[var(--sz-control-sm)] shrink-0 items-center gap-[var(--s1u)] rounded-[var(--r-pill)] border border-[var(--line)] px-[var(--s2_5u)] py-[var(--s1u)] text-[length:var(--t-2xs)] text-[var(--fg2)] hover:border-[var(--line-2)] hover:text-[var(--fg)] pointer-coarse:min-h-[var(--sz-control-lg)] pointer-coarse:px-[var(--s3u)]"
        aria-label={t("project.autonomyMode", { mode })}
        data-testid="autonomy-mode-button"
      >
        {mode}
        {isFactoryMode(project.autonomyMode) && <span className="text-primary">· exp</span>}
        <ChevronDown className="size-3 opacity-60" />
      </button>
      <AutonomyDialog project={project} open={open} onOpenChange={setOpen} />
    </>
  );
}
