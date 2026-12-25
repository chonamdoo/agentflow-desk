import { type ParsedVision, parseVision, type VisionResponse } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { AlertTriangle, Check, ChevronLeft, FileWarning, ShieldAlert, Target } from "lucide-react";
import { type CSSProperties, useCallback, useEffect, useMemo, useReducer, useRef } from "react";
import { toast } from "sonner";
import { SectionLabel } from "@/components/common/bits";
import { SaveDiffDialog } from "@/components/editor/save-diff-dialog";
import { CodeEditor } from "@/components/on-demand";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useClient } from "@/lib/api";
import { parseVisionConflictError } from "@/lib/api/factory-api";
import { ApiRequestError } from "@/lib/api/http";
import { advanceProjectVisionGeneration, factoryKeys } from "@/lib/factory";
import { useI18n } from "@/lib/i18n";
import { useProject } from "@/lib/queries";
import { cn } from "@/lib/utils";
import {
  createVisionEditorState,
  reduceVisionEditorState,
  selectVisionEditorView,
  type VisionEditorAction,
} from "@/lib/vision-editor-state";
import { PageHeader } from "./page-header";

const SECTIONS: {
  key: keyof Omit<ParsedVision, "protectedAreas">;
  label: string;
  readers: string;
}[] = [
  { key: "goals", label: "Goals", readers: "PM · Reviewer" },
  { key: "users", label: "Target users", readers: "PM" },
  { key: "principles", label: "Principles", readers: "Reviewer" },
  { key: "outOfScope", label: "Out of scope", readers: "PM" },
  { key: "qualityBar", label: "Quality bar", readers: "Reviewer · Factory" },
];

const REFUSAL_TONE = { "--tone": "var(--refusal)" } as CSSProperties;
const NEEDS_TONE = { "--tone": "var(--needs)" } as CSSProperties;
const DONE_TONE = { "--tone": "var(--done)" } as CSSProperties;

function VisionPreview({ parsed, extraPaths }: { parsed: ParsedVision; extraPaths: string[] }) {
  const { globs, topics } = parsed.protectedAreas;
  const filledCount = SECTIONS.filter((s) => parsed[s.key].length > 0).length;

  return (
    <div className="space-y-5" data-testid="vision-preview">
      <div className="card p-3.5">
        <dl className="kv">
          <dt>Sections</dt>
          <dd>
            {filledCount} / {SECTIONS.length}
          </dd>
          <dt>Protected paths</dt>
          <dd>{globs.length}</dd>
          {topics.length > 0 && (
            <>
              <dt>Topics</dt>
              <dd>{topics.length}</dd>
            </>
          )}
          {extraPaths.length > 0 && (
            <>
              <dt>From limits</dt>
              <dd>{extraPaths.length}</dd>
            </>
          )}
        </dl>
      </div>
      <div>
        <SectionLabel className="mb-2">Sections</SectionLabel>
        <div className="lst">
          {SECTIONS.map((s) => {
            const n = parsed[s.key].length;
            return (
              <div
                key={s.key}
                className="check px-3.5"
                data-r={n > 0 ? "ok" : "warn"}
                data-section={s.key}
              >
                {n > 0 ? (
                  <Check className="m size-4" aria-hidden />
                ) : (
                  <AlertTriangle className="m size-4" aria-hidden />
                )}
                <div className="min-w-0">
                  <div className={cn("text-2xs", n ? "font-medium text-fg" : "text-fg3")}>
                    {s.label}
                  </div>
                  <div className="text-3xs text-fg4">{s.readers}</div>
                </div>
                <span
                  className={cn(
                    "font-mono text-3xs tabular-nums",
                    n > 0 ? "text-fg3" : "text-[var(--needs)]",
                  )}
                >
                  {n || "empty"}
                </span>
              </div>
            );
          })}
        </div>
      </div>
      <div>
        <SectionLabel className="mb-2 flex items-center gap-1.5">
          <ShieldAlert className="size-3.5 text-[var(--refusal)]" aria-hidden /> Protected areas
        </SectionLabel>
        <p className="mb-2.5 text-2xs leading-relaxed text-fg3">
          Changes that touch these are never merged by the factory; they come to your inbox.
        </p>
        <div className="flex flex-wrap gap-1.5" data-testid="protected-globs">
          {globs.map((g) => (
            <code key={g} className="chip font-mono text-3xs" data-tone="" style={REFUSAL_TONE}>
              {g}
            </code>
          ))}
          {globs.length === 0 && (
            <span className="badge" style={NEEDS_TONE}>
              <AlertTriangle className="size-3" aria-hidden /> No paths
            </span>
          )}
        </div>
        {topics.length > 0 && (
          <div className="mt-2 flex flex-wrap gap-1.5" data-testid="protected-topics">
            {topics.map((t) => (
              <span key={t} className="chip text-3xs" data-tone="" style={NEEDS_TONE}>
                {t}
              </span>
            ))}
          </div>
        )}
        {topics.length > 0 && (
          <p className="mt-1.5 text-3xs text-fg4">
            Topics are also searched for in PR titles and descriptions.
          </p>
        )}
        {extraPaths.length > 0 && (
          <p className="mt-2.5 text-3xs text-fg4">
            Plus from the limits:{" "}
            <span className="font-mono text-fg3">{extraPaths.join(", ")}</span>
          </p>
        )}
      </div>
      <p className="border-t border-[var(--line)] pt-3 text-3xs text-fg4">
        Changes are shown as a diff before saving.
      </p>
    </div>
  );
}

export function VisionPage({ projectId }: { projectId: string }) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const project = useProject(projectId);
  const [state, dispatch] = useReducer(reduceVisionEditorState, projectId, createVisionEditorState);
  const nextGenRef = useRef(0);
  const mountedRef = useRef(true);
  const activeProjectIdRef = useRef(projectId);
  const stateRef = useRef(state);
  stateRef.current = state;

  const applyAction = useCallback(
    (action: VisionEditorAction) => {
      const prev = stateRef.current;
      const next = reduceVisionEditorState(prev, action);
      stateRef.current = next;
      dispatch(action);
      if (
        next.serverDoc &&
        next.serverDoc !== prev.serverDoc &&
        next.serverDoc.projectId === next.projectId
      ) {
        queryClient.setQueryData<VisionResponse>(
          factoryKeys.vision(next.projectId),
          next.serverDoc,
        );
      }
    },
    [queryClient],
  );

  const { refetch } = useQuery({
    queryKey: [...factoryKeys.vision(projectId), "editor"],
    enabled: state.projectId === projectId,
    retry: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    refetchOnMount: "always",
    gcTime: 0,
    networkMode: "always",
    queryFn: async ({ signal }) => {
      const readGen = ++nextGenRef.current;
      advanceProjectVisionGeneration(projectId);
      applyAction({ type: "read_started", readGen });
      try {
        const doc = await client.factory.vision(projectId, { signal });
        if (!signal.aborted && mountedRef.current && activeProjectIdRef.current === projectId) {
          applyAction({ type: "read_succeeded", readGen, doc });
        }
        return readGen;
      } catch (err: unknown) {
        if (!signal.aborted && mountedRef.current && activeProjectIdRef.current === projectId) {
          const message = err instanceof Error ? err.message : "Could not load the project vision.";
          applyAction({ type: "read_failed", readGen, message });
        }
        throw err;
      }
    },
  });
  const loadVision = useCallback(() => {
    void refetch();
  }, [refetch]);

  useEffect(() => {
    mountedRef.current = true;
    if (activeProjectIdRef.current !== projectId) {
      activeProjectIdRef.current = projectId;
      const switchGen = ++nextGenRef.current;
      applyAction({ type: "project_switched", projectId, switchGen });
    }
    window.addEventListener("online", loadVision);
    return () => {
      mountedRef.current = false;
      window.removeEventListener("online", loadVision);
    };
  }, [applyAction, loadVision, projectId]);

  const view = selectVisionEditorView(state);
  const parsed = useMemo(
    () => (view.draftText === null ? null : parseVision(view.draftText)),
    [view.draftText],
  );

  const handleConfirmSave = useCallback(() => {
    const current = stateRef.current;
    const currentView = selectVisionEditorView(current);
    if (!current.serverDoc || !currentView.canReview || currentView.draftText === null) return;
    const targetProjectId = projectId;
    const submittedText = currentView.draftText;
    const expectedRev = current.serverDoc.rev;
    const saveGen = ++nextGenRef.current;
    applyAction({ type: "save_started", saveGen });
    void client.factory
      .saveVision(targetProjectId, submittedText, { expectedRev })
      .then((res) => {
        if (!mountedRef.current || activeProjectIdRef.current !== targetProjectId) return;
        const commitGen = ++nextGenRef.current;
        advanceProjectVisionGeneration(targetProjectId);
        applyAction({
          type: "save_succeeded",
          saveGen,
          commitGen,
          submittedText,
          doc: res,
        });
        void queryClient.invalidateQueries({ queryKey: ["factory", "status", targetProjectId] });
        toast.success("Vision saved", { description: res.path });
      })
      .catch((err: unknown) => {
        if (!mountedRef.current || activeProjectIdRef.current !== targetProjectId) return;
        const isConflict =
          err instanceof ApiRequestError && err.status === 409 && err.code === "vision_conflict";
        if (isConflict) {
          const latestDoc = parseVisionConflictError(err, targetProjectId);
          const commitGen = ++nextGenRef.current;
          advanceProjectVisionGeneration(targetProjectId);
          const message =
            "Save conflict: another change was saved first. Your draft is preserved. Review the latest saved version before saving again.";
          applyAction({
            type: "save_conflict",
            saveGen,
            commitGen,
            submittedText,
            expectedRev,
            latestDoc,
            message,
          });
          if (!latestDoc) {
            loadVision();
          }
          toast.error("Vision changed before save", { description: err.message });
          return;
        }
        const message = err instanceof Error ? err.message : "Couldn't save the vision";
        applyAction({ type: "save_failed", saveGen, message });
        toast.error("Couldn't save the vision", { description: message });
      });
  }, [applyAction, client, loadVision, projectId, queryClient]);

  const data = state.serverDoc;
  const filePath = data?.path ?? project?.visionPath ?? "VISION.md";

  return (
    <>
      <PageHeader
        icon={<Target />}
        title={`${project?.name ?? "Project"} vision`}
        meta={<code className="font-mono">{filePath}</code>}
        actions={
          <>
            <Button size="sm" variant="outline" asChild>
              <Link to="/projects/$projectId" params={{ projectId }}>
                <ChevronLeft /> Project
              </Link>
            </Button>
            <Button
              size="sm"
              variant="action"
              disabled={!view.canReview}
              onClick={() => applyAction({ type: "review_toggled", open: true })}
            >
              <Check /> {view.exists ? "Review & save" : "Create vision file"}
            </Button>
          </>
        }
      />
      {data && !view.exists && (
        <div className="banner bg-[color-mix(in_oklch,var(--needs)_8%,var(--s1))]">
          <div className="banner-row text-2xs text-fg2">
            <FileWarning className="size-4 shrink-0 text-[var(--needs)]" aria-hidden />
            <span>
              No vision file yet. Write your vision and save to create{" "}
              <code className="font-mono text-fg">{data.path}</code>.
            </span>
          </div>
        </div>
      )}
      {view.hasConflict && view.dirty && (
        <div
          role="alert"
          data-testid="vision-conflict-banner"
          className="banner bg-[color-mix(in_oklch,var(--needs)_8%,var(--s1))]"
        >
          <div className="banner-row flex-wrap gap-[var(--s3u)] text-2xs text-fg2">
            <AlertTriangle className="size-4 shrink-0 text-[var(--needs)]" aria-hidden />
            <span>
              {state.conflict?.message ??
                "The saved vision changed. Your draft is still here. Review both versions before saving."}
            </span>
            <Button
              size="sm"
              variant="outline"
              onClick={() => applyAction({ type: "discard_draft" })}
            >
              Discard draft and load saved version
            </Button>
          </div>
        </div>
      )}
      {state.readError !== null && (
        <div role="alert" className="banner bg-[color-mix(in_oklch,var(--failed)_8%,var(--s1))]">
          <div className="banner-row flex-wrap gap-[var(--s3u)] text-2xs text-fg2">
            <AlertTriangle className="size-4 shrink-0 text-[var(--failed)]" aria-hidden />
            <span>Could not load the project vision.</span>
            <Button size="sm" variant="outline" onClick={loadVision}>
              {t("update.retry")}
            </Button>
          </div>
        </div>
      )}
      <div className="grid min-h-0 flex-1 grid-cols-1 overflow-y-auto max-lg:grid-rows-[minmax(18rem,55dvh)_auto] lg:grid-cols-[minmax(0,1fr)_360px]">
        <div className="flex min-h-0 min-w-0 flex-col p-4 sm:p-5">
          <div
            className="card flex min-h-0 flex-1 flex-col overflow-hidden"
            data-testid="vision-editor"
          >
            <div className="flex items-center gap-2 border-b border-[var(--line)] bg-[var(--s2)]/60 px-3.5 py-2">
              <code className="truncate font-mono text-3xs text-fg3">{filePath}</code>
              <span className="ml-auto">
                {view.dirty ? (
                  <span className="badge" style={NEEDS_TONE}>
                    <AlertTriangle className="size-3" aria-hidden />
                    Unsaved changes
                  </span>
                ) : view.exists && state.readError === null ? (
                  <span className="badge" style={DONE_TONE}>
                    <Check className="size-3" aria-hidden /> Saved
                  </span>
                ) : null}
              </span>
            </div>
            <div className="in min-h-0 flex-1 rounded-none p-0 shadow-none">
              {view.draftText === null && state.readError !== null ? null : view.draftText ===
                null ? (
                <div className="space-y-2 p-6">
                  <Skeleton className="h-5 w-1/3" />
                  <Skeleton className="h-40" />
                </div>
              ) : (
                <CodeEditor
                  docKey={`vision-${projectId}`}
                  value={view.draftText}
                  onChange={(text) => applyAction({ type: "draft_changed", text })}
                  onSave={() => {
                    if (view.canReview) applyAction({ type: "review_toggled", open: true });
                  }}
                />
              )}
            </div>
          </div>
        </div>
        <aside className="min-h-0 overflow-y-auto border-t border-[var(--line)] bg-[var(--s1)]/60 p-5 pb-14 scroll-pb-14 scroll-thin lg:border-t-0 lg:border-l">
          <p className="mb-4 text-2xs leading-relaxed text-fg3">
            The PM scores every candidate against this file and the reviewer checks changes against
            it. Keep it short and concrete.
          </p>
          {parsed && (
            <VisionPreview
              parsed={parsed}
              extraPaths={project?.factoryLimits.protectedPaths ?? []}
            />
          )}
        </aside>
      </div>
      <SaveDiffDialog
        open={state.reviewOpen}
        onOpenChange={(open) => applyAction({ type: "review_toggled", open })}
        path={data?.path ?? "VISION.md"}
        before={view.savedText ?? ""}
        after={view.draftText ?? ""}
        onConfirm={handleConfirmSave}
        saving={view.isSaving || view.isFetching}
      />
    </>
  );
}
