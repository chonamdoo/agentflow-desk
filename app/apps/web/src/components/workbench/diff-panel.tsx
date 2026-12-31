import type { DiffFile, DiffScope, RestoreFilesRequest, Session } from "@codeden/contracts";
import type { SelectedLineRange } from "@pierre/diffs";
import { PatchDiff } from "@pierre/diffs/react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ChevronDown,
  Columns2,
  FileDiff,
  RefreshCw,
  RotateCcw,
  Rows2,
  WrapText,
} from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { EmptyState } from "@/components/common/bits";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { CommentPolicyCard } from "@/components/ui/decision-card";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Skeleton } from "@/components/ui/skeleton";
import {
  hasRiskBriefingContent,
  RiskBriefingCard,
} from "@/components/workbench/risk-briefing-card";
import { ApiRequestError, useClient } from "@/lib/api";
import {
  decisionKeys,
  parseCommentPolicyBoundary,
  SESSION_DIFF_CACHE,
} from "@/lib/decision-queries";
import { cardKeys, DIFF_LIMITS, isLargePatch, visibleFiles } from "@/lib/diff-limits";
import { drawablePatch } from "@/lib/diff-patch";
import {
  type CommentAnchor,
  captureRange,
  diffScopeKey,
  fileEntry,
  type ReviewRange,
  scopeFromKey,
} from "@/lib/diff-review";
import { relatedSessions } from "@/lib/fork-origin";
import { ageShort } from "@/lib/format";
import { t as translateCurrent, useI18n } from "@/lib/i18n";
import { useSession, useSnapshotData } from "@/lib/queries";
import { isNotGitRepo } from "@/lib/session-workspace";
import { cn } from "@/lib/utils";
import { VIEW_ONLY_SEND_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";
import {
  isUnsavedEdit,
  type ReviewComment,
  sessionComments,
  useDiffReviewStore,
} from "@/stores/diff-review";
import { useResolvedTheme } from "@/stores/theme";
import { CollapsedFile, MoreFiles } from "./diff-collapsed";
import { CompareLegend, CompareMenuItems, sessionName } from "./diff-compare";
import { DiffLinePicker } from "./diff-line-picker";
import { PlainPatch } from "./diff-plain";
import {
  LineComments,
  OutdatedComments,
  ReviewBar,
  useCommentButtonLabels,
  useReviewAnchors,
} from "./diff-review";
import {
  captureDiffScrollAnchor,
  type DiffScrollAnchor,
  isDiffWrapReady,
  restoreDiffScrollAnchor,
} from "./diff-scroll-anchor";
import { GitBar, useGitStatus } from "./git-bar";

const noFiles: DiffFile[] = [];
const noComments: CommentAnchor[] = [];
const noSessions: Session[] = [];
const allChanges: DiffScope = { kind: "session" };
/** A file card's buttons show on hover or focus, and always on touch screens. */
const hoverReveal = "opacity-0 group-hover:opacity-100 focus-visible:opacity-100 touch:opacity-100";
/**
 * Their labels show on cards wide enough to keep ~200px for the file name beside them and the
 * counts (32rem); narrower ones, phones and the default-width side panel, get icon buttons that
 * keep their accessible names and tooltips.
 */
const cardLabel = "hidden @lg/file:inline";

function scopeLabel(
  scope: DiffScope,
  turns: { id: string; label: string }[],
  compareWith: Session | undefined,
): string {
  if (scope.kind === "session") return translateCurrent("diff.allChanges");
  if (scope.kind === "uncommitted") return translateCurrent("diff.uncommitted");
  if (scope.kind === "compare") {
    return translateCurrent("diff.vsSession", { name: sessionName(compareWith) });
  }
  return turns.find((t) => t.id === scope.turnId)?.label ?? translateCurrent("diff.turnFallback");
}

/**
 * Where "restore" puts files back to: the session baseline, or the state before a turn. None
 * for uncommitted work, nor for a comparison, whose `−` side is another session's code.
 */
function restoreTarget(scope: DiffScope): Omit<RestoreFilesRequest, "paths"> | null {
  if (scope.kind === "session") return { index: 0 };
  if (scope.kind === "turn") return { turnId: scope.turnId };
  return null;
}

/**
 * Session and per-turn diffs from checkpoints, with file restore, and comparisons with related
 * sessions (§9, §12.3).
 */
export function DiffPanel({ sessionId }: { sessionId: string }) {
  const { lang, t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const theme = useResolvedTheme();
  const session = useSession(sessionId);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const archived = Boolean(session?.archivedAt);
  const commentsReadOnly = archived || viewOnly;
  const commentsReadOnlyReason = archived
    ? lang === "ko"
      ? "보관한 대화라 의견을 남길 수 없어요."
      : "This conversation is archived, so comments cannot be added or sent."
    : viewOnly
      ? VIEW_ONLY_SEND_REASON
      : null;
  const sessions = useSnapshotData((s) => s.sessions, noSessions);
  // The session it was forked, handed off or reviewed from, by id: it may be archived and out
  // of the snapshot (§6).
  const source = useSession(session?.forkedFrom?.sessionId);
  const related = useMemo(() => {
    if (!session) return [];
    const all = source && !sessions.includes(source) ? [...sessions, source] : sessions;
    return relatedSessions(session, all);
  }, [session, sessions, source]);
  // The view picked for this session; another session's panel starts at all changes.
  const [picked, setPicked] = useState<{ sessionId: string; scope: DiffScope } | null>(null);
  const scope = picked?.sessionId === sessionId ? picked.scope : allChanges;
  const setScope = useCallback(
    (next: DiffScope) => setPicked({ sessionId, scope: next }),
    [sessionId],
  );
  const comparing = scope.kind === "compare";
  const compareWith = useSession(scope.kind === "compare" ? scope.sessionId : undefined);
  const [split, setSplit] = useState(false);
  const [wrap, setWrap] = useState(true);
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const { data, isLoading, isFetching, error, refetch } = useQuery({
    queryKey: decisionKeys.diff(sessionId, scope),
    queryFn: () => client.getDiff(sessionId, scope),
    enabled: !hostOriginExpired,
    staleTime: SESSION_DIFF_CACHE.staleTime,
    gcTime: SESSION_DIFF_CACHE.gcTime,
    retry: false,
  });
  // A session running in place in a folder without git has no diff, changes or comparison.
  // Its git status and its diff both answer `not_a_repo`, whichever comes first.
  const notGitRepo = isNotGitRepo(useGitStatus(sessionId).error) || isNotGitRepo(error);
  const restore = useMutation({
    mutationFn: async (paths?: string[]) => {
      const target = restoreTarget(scope);
      if (!target) throw new Error(t("diff.restorePickTarget"));
      const restored = await client.restoreFiles(sessionId, {
        ...target,
        ...(paths ? { paths } : {}),
      });
      return { ...restored, restoredId: sessionId };
    },
    onSuccess: (r) => {
      const n = r.restored.length + r.deleted.length;
      if (n > 0 && r.restoredId === sessionId) setScope({ kind: "uncommitted" });
      toast.success(
        n === 0
          ? t("diff.nothingToRestore")
          : n === 1
            ? t("diff.restoredOne")
            : t("diff.restoredMany", { count: n }),
      );
      void queryClient.invalidateQueries({ queryKey: decisionKeys.sessionDiffs(r.restoredId) });
      for (const key of ["files", "file", "git-status"]) {
        void queryClient.invalidateQueries({ queryKey: [key, r.restoredId] });
      }
    },
    onError: (e) => toast.error(t("diff.restoreFailed"), { description: e.message }),
  });
  const files = data?.files ?? noFiles;
  const riskBriefing =
    data?.riskBriefing && hasRiskBriefingContent(data.riskBriefing) ? data.riskBriefing : undefined;
  const commentPolicyBoundary = useMemo(
    () => parseCommentPolicyBoundary(data?.commentPolicy),
    [data?.commentPolicy],
  );
  const commentPolicy =
    commentPolicyBoundary.status === "ok" ? commentPolicyBoundary.report : undefined;
  const commentPolicyError =
    data?.commentPolicyError ??
    (commentPolicyBoundary.status === "error" ? commentPolicyBoundary.error : undefined);
  const removedByRestore = useMemo(() => {
    const first = new Map<string, string>();
    for (const r of data?.fileEvidence?.files ?? []) {
      if (r.state === "applied" && !first.has(r.path)) first.set(r.path, r.action);
    }
    for (const f of files) if (!first.has(f.path)) first.set(f.path, f.change);
    return new Set(
      [...first].flatMap(([path, change]) =>
        change === "add" || change === "rename" ? [path] : [],
      ),
    );
  }, [data?.fileEvidence, files]);
  const add = files.reduce((n, f) => n + f.additions, 0);
  const del = files.reduce((n, f) => n + f.deletions, 0);
  // A comparison says why it couldn't run (e.g. the other session has no checkpoints yet).
  const noCheckpoints =
    !comparing &&
    error instanceof ApiRequestError &&
    (error.code === "no_checkpoints" ||
      error.code === "session_file_evidence_unavailable" ||
      error.code === "turn_file_evidence_unavailable");
  const failed = error !== null && !noCheckpoints;
  const canRestore = restoreTarget(scope) !== null && files.length > 0;
  const scopeKey = diffScopeKey(scope);
  // Comments go where their lines are in the diff as loaded now, or into the outdated list.
  // Until it's loaded, none are on screen, so the review bar offers a way to every open one.
  const ready = !isLoading && !failed;
  const anchors = useReviewAnchors(sessionId, scopeKey, ready ? files : null);
  const reviewBarVisible = useDiffReviewStore(
    (s) =>
      Boolean(session) &&
      sessionComments(s, sessionId).some(
        (c) => c.body.trim() !== "" || (isUnsavedEdit(c) && !(ready && c.scopeKey === scopeKey)),
      ),
  );
  const [page, setPage] = useState<{ key: string; shown: number }>({
    key: "",
    shown: DIFF_LIMITS.filesPerPage,
  });
  const listKey = `${sessionId}\0${scopeKey}`;
  const shown = page.key === listKey ? page.shown : DIFF_LIMITS.filesPerPage;
  const drawn = useMemo(
    () => visibleFiles(files, shown, (f) => anchors.byFile.has(f)),
    [files, shown, anchors],
  );
  const keys = useMemo(() => cardKeys(files), [files]);
  const body = useRef<HTMLDivElement>(null);
  const wrapContextKey = `${listKey}\0${split ? "1" : "0"}`;
  const wrapScrollRef = useRef<{
    contextKey: string;
    files: DiffFile[];
    pending: DiffScrollAnchor | null;
    retained: DiffScrollAnchor | null;
    restored: { top: number; height: number; viewport: number } | null;
  }>({ contextKey: "", files: noFiles, pending: null, retained: null, restored: null });
  const clearWrapAnchor = useCallback(() => {
    const state = wrapScrollRef.current;
    state.pending = null;
    state.retained = null;
    state.restored = null;
  }, []);
  const toggleWrap = useCallback(() => {
    const state = wrapScrollRef.current;
    if (state.contextKey !== wrapContextKey || state.files !== files) {
      clearWrapAnchor();
      state.contextKey = wrapContextKey;
      state.files = files;
    }
    const scroller = body.current;
    if (scroller) {
      if (
        state.restored &&
        (state.restored.height !== scroller.scrollHeight ||
          state.restored.viewport !== scroller.clientHeight ||
          Math.abs(scroller.scrollTop - state.restored.top) > 1.5)
      ) {
        clearWrapAnchor();
      }
      const anchor = state.retained ?? captureDiffScrollAnchor(scroller);
      state.restored = null;
      state.pending = anchor;
      state.retained = anchor;
    }
    setWrap((v) => !v);
  }, [clearWrapAnchor, files, wrapContextKey]);
  useLayoutEffect(() => {
    const state = wrapScrollRef.current;
    if (state.contextKey !== wrapContextKey || state.files !== files) {
      clearWrapAnchor();
      return;
    }
    const anchor = state.pending;
    const scroller = body.current;
    if (!anchor || !scroller) return;

    let cancelled = false;
    let frame = 0;
    let tries = 0;

    const apply = () => {
      if (cancelled || wrapScrollRef.current.pending !== anchor) return;
      const top = isDiffWrapReady(scroller, wrap)
        ? restoreDiffScrollAnchor(scroller, anchor)
        : null;
      if (top !== null) {
        state.restored = { top, height: scroller.scrollHeight, viewport: scroller.clientHeight };
        state.pending = null;
      } else if (++tries < 12) {
        frame = requestAnimationFrame(apply);
      } else {
        clearWrapAnchor();
      }
    };

    apply();
    return () => {
      cancelled = true;
      cancelAnimationFrame(frame);
    };
  }, [wrap, wrapContextKey, files, clearWrapAnchor]);
  const [reveal, setReveal] = useState<string | null>(null);
  const show = useCallback(
    (c: ReviewComment) => {
      setScope(scopeFromKey(c.scopeKey));
      setReveal(c.id);
    },
    [setScope],
  );
  // After Show: scroll to the comment once its view has drawn it, and put the caret in it.
  useEffect(() => {
    if (!reveal) return;
    let frame = 0;
    let tries = 0;
    const find = () => {
      const card = body.current?.querySelector<HTMLElement>(`[data-comment-id="${reveal}"]`);
      if (!card && ++tries < 300) {
        frame = requestAnimationFrame(find);
        return;
      }
      card?.scrollIntoView({ block: "center" });
      card?.querySelector("textarea")?.focus({ preventScroll: true });
      setReveal(null);
    };
    frame = requestAnimationFrame(find);
    return () => cancelAnimationFrame(frame);
  }, [reveal]);

  if (notGitRepo) {
    return (
      <div className="flex h-full flex-col" data-testid="diff-panel">
        <EmptyState icon={<FileDiff />} title={t("diff.notGitRepo")} className="h-full">
          {t("diff.notGitRepoBefore")}
          <code className="font-mono text-[length:var(--t-ui)] break-all">
            {session?.cwd ?? t("diff.itsFolder")}
          </code>
          {t("diff.notGitRepoAfter")}
        </EmptyState>
      </div>
    );
  }

  return (
    <div
      className="flex h-full flex-col"
      data-part="view"
      data-view-kind="diff"
      data-testid="diff-panel"
    >
      <GitBar sessionId={sessionId} title={session?.title ?? session?.purpose ?? "Update"} />
      <div className="flex h-10 shrink-0 items-center gap-1.5 overflow-x-auto border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))]/70 px-2 whitespace-nowrap scroll-thin pointer-coarse:h-auto pointer-coarse:min-h-12">
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="ghost" size="sm" className="max-w-64 gap-1 text-xs">
              <span className="truncate">{scopeLabel(scope, data?.turns ?? [], compareWith)}</span>
              <ChevronDown className="size-3 opacity-60" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start" className="w-64">
            <DropdownMenuItem onSelect={() => setScope({ kind: "session" })}>
              {t("diff.allChangesSession")}
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={() => setScope({ kind: "uncommitted" })}>
              {t("diff.uncommitted")}
            </DropdownMenuItem>
            <CompareMenuItems
              related={related}
              onPick={(id) => setScope({ kind: "compare", sessionId: id })}
            />
            {(data?.turns.length ?? 0) > 0 && <DropdownMenuSeparator />}
            {(data?.turns.length ?? 0) > 0 && (
              <DropdownMenuLabel className="text-2xs">{t("diff.byTurn")}</DropdownMenuLabel>
            )}
            {[...(data?.turns ?? [])].reverse().map((turn) => (
              <DropdownMenuItem
                key={turn.id}
                onSelect={() => setScope({ kind: "turn", turnId: turn.id })}
              >
                <span className="flex-1">{turn.label}</span>
                <span className="text-2xs text-muted-foreground">{ageShort(turn.at, lang)}</span>
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
        {files.length > 0 && (
          <span className="inline-flex items-center gap-1.5 text-2xs text-[var(--fg3,var(--muted-foreground))] tabular-nums">
            <span>{t("diff.filesCount", { count: files.length })}</span>
            <span className="rounded-full bg-[color-mix(in_oklch,var(--done,var(--status-done))_12%,transparent)] px-1.5 py-px font-mono text-diff-add">
              +{add}
            </span>
            <span className="rounded-full bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_12%,transparent)] px-1.5 py-px font-mono text-diff-del">
              −{del}
            </span>
          </span>
        )}
        <div className="ml-auto flex items-center">
          <Button
            variant="ghost"
            size="icon-sm"
            className="text-muted-foreground"
            onClick={() => {
              void refetch();
              void queryClient.invalidateQueries({ queryKey: ["git-status", sessionId] });
            }}
            aria-label={t("diff.refreshDiff")}
            title={t("diff.refresh")}
          >
            <RefreshCw className={cn(isFetching && "animate-spin")} />
          </Button>
          {canRestore && (
            <Button
              variant="ghost"
              size="sm"
              className="text-xs text-muted-foreground"
              disabled={restore.isPending}
              onClick={() => {
                if (window.confirm(t("diff.restoreAllConfirm"))) restore.mutate(undefined);
              }}
              title={t(
                scope.kind === "turn" ? "diff.restoreTurnTitle" : "diff.restoreSessionTitle",
              )}
            >
              <RotateCcw /> {t("diff.restore")}
            </Button>
          )}
          <Button
            variant="ghost"
            size="icon-sm"
            className={cn("text-muted-foreground", wrap && "text-foreground")}
            onClick={toggleWrap}
            aria-label={t("diff.toggleWrap")}
            title={t("diff.wrapLines")}
          >
            <WrapText />
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            className="text-muted-foreground"
            onClick={() => setSplit((v) => !v)}
            aria-label={t("diff.toggleSplit")}
            title={t(split ? "diff.unified" : "diff.split")}
          >
            {split ? <Rows2 /> : <Columns2 />}
          </Button>
        </div>
      </div>
      {scope.kind === "compare" && (
        <CompareLegend sessionId={scope.sessionId} other={compareWith} against={data?.against} />
      )}
      {session && (
        <ReviewBar session={session} scopeKey={scopeKey} diffShown={ready} onShow={show} />
      )}
      {commentsReadOnlyReason && !comparing && !reviewBarVisible && (
        <p
          role="status"
          data-testid="diff-comment-readonly-reason"
          className="shrink-0 border-b border-[var(--line,var(--border))] bg-[var(--s2,var(--card))] px-3 py-1.5 text-2xs text-muted-foreground"
        >
          {commentsReadOnlyReason}
        </p>
      )}
      <div
        key={scopeKey}
        ref={body}
        data-panel-scroll={`diff:${scopeKey}`}
        className="min-h-0 flex-1 overflow-y-auto pb-[calc(var(--s5u)*2)] scroll-pb-[calc(var(--s5u)*2)] scroll-thin"
        onWheel={(e) => {
          if (wrapScrollRef.current.pending && e.deltaY !== 0) clearWrapAnchor();
        }}
        onScroll={(e) => {
          const state = wrapScrollRef.current;
          if (!state.pending && !state.retained) return;
          if (state.pending !== null) return;
          if (state.restored && Math.abs(e.currentTarget.scrollTop - state.restored.top) <= 1.5) {
            return;
          }
          clearWrapAnchor();
        }}
      >
        {riskBriefing && (
          <div className="p-2 pb-0">
            <RiskBriefingCard briefing={riskBriefing} />
          </div>
        )}
        {commentPolicy && (
          <div className="p-2 pb-0">
            <CommentPolicyCard report={commentPolicy} />
          </div>
        )}
        {!commentPolicy && commentPolicyError && (
          <div className="p-2 pb-0">
            <div
              role="alert"
              data-testid="comment-policy-error"
              className="rounded-[var(--r-md)] border border-line bg-s1 p-2.5 t-2xs text-fg2"
            >
              {commentPolicyError}
            </div>
          </div>
        )}
        {anchors.outdated.length > 0 && (
          <div className="p-2 pb-0">
            <OutdatedComments
              sessionId={sessionId}
              ids={anchors.outdated}
              readOnly={commentsReadOnly}
            />
          </div>
        )}
        {isLoading ? (
          <div className="space-y-2 p-3">
            <Skeleton className="h-8 w-full" />
            <Skeleton className="h-40 w-full" />
          </div>
        ) : failed ? (
          <EmptyState
            icon={<FileDiff />}
            title={t(comparing ? "diff.compareFailed" : "diff.loadFailed")}
            className="h-full"
          >
            {error?.message}
          </EmptyState>
        ) : files.length === 0 ? (
          <EmptyState
            icon={<FileDiff />}
            title={
              comparing
                ? t("diff.sameCodeAs", { name: sessionName(compareWith) })
                : t("diff.noChangesYet")
            }
            className={
              anchors.outdated.length > 0 || riskBriefing || commentPolicy || commentPolicyError
                ? undefined
                : "h-full"
            }
          >
            {t(
              comparing
                ? "diff.sameCodeBody"
                : noCheckpoints
                  ? "diff.noCheckpointsBody"
                  : "diff.emptyBody",
            )}
          </EmptyState>
        ) : (
          <div className="space-y-3 p-2">
            {drawn.map((f) => (
              <FilePatch
                key={keys.get(f)}
                sessionId={sessionId}
                scopeKey={scopeKey}
                file={f}
                files={files}
                annotations={anchors.byFile.get(f) ?? noComments}
                ranges={anchors.ranges}
                options={{ theme, split, wrap }}
                commentable={!comparing && !commentsReadOnly}
                readOnlyComments={commentsReadOnly}
                removedByRestore={removedByRestore.has(f.path)}
                onRestore={canRestore && f.path ? () => restore.mutate([f.path]) : undefined}
              />
            ))}
            {drawn.length < files.length && (
              <MoreFiles
                drawn={drawn.length}
                total={files.length}
                onMore={() => setPage({ key: listKey, shown: shown + DIFF_LIMITS.filesPerPage })}
              />
            )}
          </div>
        )}
      </div>
    </div>
  );
}

function FilePatch({
  sessionId,
  scopeKey,
  file,
  files,
  annotations,
  ranges,
  options,
  commentable,
  readOnlyComments,
  removedByRestore,
  onRestore,
}: {
  sessionId: string;
  scopeKey: string;
  file: DiffFile;
  files: DiffFile[];
  /** This file's lines with comments under them (`useReviewAnchors`). */
  annotations: CommentAnchor[];
  /** Where each placed comment's lines are now, by comment id. */
  ranges: ReadonlyMap<string, ReviewRange>;
  options: { theme: "dark" | "light"; split: boolean; wrap: boolean };
  /** Whether lines can be picked and commented on (not in a comparison). */
  commentable: boolean;
  readOnlyComments: boolean;
  removedByRestore: boolean;
  onRestore?: () => void;
}) {
  const card = useCommentButtonLabels();
  const { t } = useI18n();
  const [opened, setOpened] = useState(() => !isLargePatch(file));
  const open = opened || annotations.length > 0;
  const [picked, setPicked] = useState<SelectedLineRange | null>(null);
  const editingId = useDiffReviewStore(
    (s) =>
      sessionComments(s, sessionId).findLast(
        (c) => c.draft !== undefined && annotations.some((a) => a.metadata.includes(c.id)),
      )?.id,
  );
  const editingRange = editingId ? ranges.get(editingId) : undefined;
  const onComment = useCallback(
    (selected: SelectedLineRange) => {
      const { range, quote } = captureRange(file.patch, selected);
      const entry = fileEntry(files, file);
      useDiffReviewStore
        .getState()
        .start(sessionId, { path: file.path, scopeKey, range, quote, entry });
      queueMicrotask(() => setPicked(null));
    },
    [sessionId, scopeKey, file, files],
  );
  const patch = useMemo(() => (open ? drawablePatch(file) : null), [file, open]);
  const pickLines = commentable && !file.binary && patch !== null;
  const actions =
    pickLines || onRestore ? (
      <div className="flex items-center gap-1">
        {pickLines && (
          <DiffLinePicker
            path={file.path}
            patch={file.patch}
            onComment={onComment}
            onPreview={setPicked}
            className={hoverReveal}
            labelClassName={cardLabel}
          />
        )}
        {onRestore && (
          <AlertDialog key={`${sessionId}\0${scopeKey}`}>
            <AlertDialogTrigger asChild>
              <Button
                variant="secondary"
                size="xs"
                className={hoverReveal}
                aria-label={t("diff.restoreFileAria", { path: file.path })}
                title={t("diff.restoreFileAria", { path: file.path })}
              >
                <RotateCcw />
                <span className={cardLabel}>{t("diff.restoreFile")}</span>
              </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
              <AlertDialogHeader>
                <AlertDialogTitle>{t("diff.restoreFileTitle")}</AlertDialogTitle>
                <AlertDialogDescription className="break-all">
                  {file.path}
                  {removedByRestore && (
                    <span className="block">{t("diff.restoreFileRemoves")}</span>
                  )}
                </AlertDialogDescription>
              </AlertDialogHeader>
              <AlertDialogFooter>
                <AlertDialogCancel>{t("ambient.cancel")}</AlertDialogCancel>
                <AlertDialogAction onClick={onRestore}>
                  {t("diff.restoreFileConfirm")}
                </AlertDialogAction>
              </AlertDialogFooter>
            </AlertDialogContent>
          </AlertDialog>
        )}
      </div>
    ) : null;
  return (
    <div
      className="group @container/file overflow-hidden rounded-xl border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))] [&_[slot=header-metadata]]:order-first"
      data-file={file.path}
      ref={card}
    >
      {file.binary ? (
        <div className="flex items-center gap-2 py-1.5 pr-1.5 pl-3">
          <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground">
            {t("diff.binaryChanged", { path: file.path })}
          </span>
          {actions}
        </div>
      ) : !open ? (
        <CollapsedFile file={file} actions={actions} onOpen={() => setOpened(true)} />
      ) : patch === null ? (
        <PlainPatch file={file} wrap={options.wrap} actions={actions} />
      ) : (
        <PatchDiff
          patch={patch}
          options={{
            theme: { dark: "pierre-dark", light: "pierre-light" },
            themeType: options.theme,
            diffStyle: options.split ? "split" : "unified",
            overflow: options.wrap ? "wrap" : "scroll",
            stickyHeader: true,
            // A "+" by the hovered line (or the picked lines) starts a comment; drag it for a range.
            // It needs a pointer: `DiffLinePicker` above is the keyboard way in.
            enableGutterUtility: commentable,
            enableLineSelection: commentable,
            ...(commentable ? { onGutterUtilityClick: onComment, onLineSelected: setPicked } : {}),
          }}
          selectedLines={picked ?? editingRange ?? null}
          lineAnnotations={annotations}
          renderAnnotation={(a) => (
            <LineComments sessionId={sessionId} ids={a.metadata} readOnly={readOnlyComments} />
          )}
          renderHeaderMetadata={() => actions}
        />
      )}
    </div>
  );
}
