import type {
  AutonomyLevel,
  ConflictDecision,
  ConflictRecord,
  GithubIssue,
  GithubPr,
  Project,
  ReviewDecision,
  StartSessionRequestInit,
  StartSessionResponse,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import {
  AlertTriangle,
  ArrowUpRight,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  CircleCheck,
  CircleDot,
  FolderGit2,
  GitPullRequest,
  LoaderCircle,
  MessageSquare,
  RefreshCw,
  RotateCcw,
  Search,
  User,
  X,
} from "lucide-react";
import {
  type CSSProperties,
  type KeyboardEvent,
  useCallback,
  useMemo,
  useRef,
  useState,
} from "react";
import { toast } from "sonner";
import { PrBadge } from "@/components/common/bits";
import { ConflictCard, type ConflictOutcome } from "@/components/project/conflict-card";
import { AUTONOMY_LEVELS, supportsReadOnly } from "@/components/thread/autonomy";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Skeleton } from "@/components/ui/skeleton";
import { useClient } from "@/lib/api";
import type { GithubState } from "@/lib/api/feature-apis";
import { useCapNote, useOwnerCap } from "@/lib/autonomy-cap";
import { ago } from "@/lib/format";
import { invalidateGithubQueries } from "@/lib/github-checks";
import { useI18n } from "@/lib/i18n";
import {
  buildStartRequest,
  emptyChoice,
  LOCAL_CONFLICT_PREFIX,
  localConflict,
  resolveDraftChoice,
} from "@/lib/new-session";
import { useProjectStatus } from "@/lib/orchestration";
import {
  buildPaginationPages,
  createStaleRequestGuard,
  describeSyncedScope,
  filterGithubIssues,
  filterGithubPrs,
  GITHUB_PAGE_SIZE,
  type GithubSubTab,
  type GithubTabNavigationState,
  getGithubActiveSubTab,
  getGithubTabState,
  isImeComposingEvent,
  type PrReviewFilter,
  paginateItems,
  setGithubActiveSubTab,
  setGithubTabState,
} from "@/lib/project-navigation-state";
import { useEnabledProviders, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useLocaleStore } from "@/stores/locale";
import { ChecksBadge, GithubUnavailable, LabelChip, ReviewDecisionBadge } from "./github-bits";
import { IssueDetailsView } from "./issue-details";
import { PrDetailsView } from "./pr-details";
import { CheckRemoteButton, RemoteWarningBanner } from "./remote-check";

const STATES: GithubState[] = ["open", "closed", "all"];

const REVIEW_FILTER_OPTIONS_EN: Array<{ value: PrReviewFilter; label: string }> = [
  { value: "all", label: "All reviews" },
  { value: "approved", label: "Approved" },
  { value: "changes_requested", label: "Changes requested" },
  { value: "review_required", label: "Review required" },
  { value: "none", label: "No review decision" },
];

const REVIEW_FILTER_OPTIONS_KO: Array<{ value: PrReviewFilter; label: string }> = [
  { value: "all", label: "모든 리뷰 상태" },
  { value: "approved", label: "승인됨" },
  { value: "changes_requested", label: "변경 요청" },
  { value: "review_required", label: "검토 필요" },
  { value: "none", label: "리뷰 대기" },
];

const STATE_LABELS_KO: Record<GithubState, string> = {
  open: "열림",
  closed: "닫힘",
  all: "전체",
};

function findScrollContainer(node: HTMLElement | null): HTMLElement | null {
  if (!node) return null;
  let current: HTMLElement | null = node.parentElement;
  while (current) {
    const overflowY = window.getComputedStyle(current).overflowY;
    if (
      overflowY === "auto" ||
      overflowY === "scroll" ||
      current.classList.contains("overflow-y-auto")
    ) {
      return current;
    }
    current = current.parentElement;
  }
  return node;
}

function getRowTriggers(container: HTMLElement | null): HTMLButtonElement[] {
  if (!container) return [];
  return Array.from(
    container.querySelectorAll<HTMLButtonElement>('[data-github-row-trigger="true"]'),
  );
}

function findRowTriggerByItemId(
  container: HTMLElement | null,
  itemId: string,
): HTMLButtonElement | null {
  const triggers = getRowTriggers(container);
  return triggers.find((el) => el.dataset.itemId === itemId) ?? null;
}

function PrRow({
  pr,
  selected,
  onOpen,
  onRowKeyDown,
}: {
  pr: GithubPr;
  selected: boolean;
  onOpen: () => void;
  onRowKeyDown: (event: KeyboardEvent<HTMLButtonElement>) => void;
}) {
  const { lang, t } = useI18n();
  return (
    <li
      data-item-id={pr.id}
      data-pr-number={pr.number}
      className={cn(
        "[box-shadow:inset_0_-1px_0_var(--line)] last:[box-shadow:none]",
        selected && "bg-[var(--s2)]/80",
      )}
    >
      <button
        type="button"
        onClick={onOpen}
        onKeyDown={onRowKeyDown}
        data-testid="github-pr-row"
        data-github-row-trigger="true"
        data-item-id={pr.id}
        data-pr-number={pr.number}
        className="flex min-h-11 w-full items-center gap-3 py-3 pl-4 pr-[var(--s3u)] text-left transition-colors hover:bg-[var(--s2)]/70 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-[var(--ring)]"
      >
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <PrBadge pr={pr} />
            <span className="shrink-0 font-mono text-2xs tabular-nums text-[var(--fg3)]">
              #{pr.number}
            </span>
            <span className="min-w-0 flex-1 break-words [overflow-wrap:anywhere] text-[length:var(--t-ui)] font-medium text-[var(--fg)]">
              {pr.title}
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1 font-mono text-3xs text-[var(--fg4)]">
            <span className="truncate">{pr.author ?? "unknown"}</span>
            <span className="max-w-full truncate">{pr.headBranch}</span>
            <span className="tabular-nums">
              {t("time.updated", { ago: ago(pr.updatedAt, lang) })}
            </span>
            <ReviewDecisionBadge decision={pr.reviewDecision} />
            <ChecksBadge checks={pr.checks} />
            {pr.sessionId && (
              <span
                className="chip t-3xs py-0.5 font-mono"
                data-tone=""
                style={{ "--tone": "var(--running)" } as CSSProperties}
              >
                session
              </span>
            )}
          </div>
        </div>
        <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden />
      </button>
    </li>
  );
}

function IssueRow({
  issue,
  selected,
  menuOpen,
  assigneeFilter,
  onOpenDetail,
  onToggleAssigneeMenu,
  onSelectAssigneeFilter,
  onStart,
  onRowKeyDown,
}: {
  issue: GithubIssue;
  selected: boolean;
  menuOpen: boolean;
  assigneeFilter: string | null;
  onOpenDetail: () => void;
  onToggleAssigneeMenu: () => void;
  onSelectAssigneeFilter: (next: string | null) => void;
  onStart: () => void;
  onRowKeyDown: (event: KeyboardEvent<HTMLButtonElement>) => void;
}) {
  const { lang, t } = useI18n();
  const inProgress = issue.sessionIds.length > 0;
  const stateTone = inProgress
    ? "var(--running)"
    : issue.state === "open"
      ? "var(--needs)"
      : "var(--refusal)";
  const stateLabel = t(
    inProgress
      ? "status.issue.working"
      : issue.state === "open"
        ? "status.issue.open"
        : "status.issue.closed",
  );
  const StateIcon = inProgress ? LoaderCircle : issue.state === "open" ? CircleDot : CircleCheck;
  const authorInitial = issue.author ? issue.author.slice(0, 1).toUpperCase() : "";
  const itemId = String(issue.number);

  return (
    <li
      data-testid="github-issue-row"
      data-item-id={itemId}
      className={cn(
        "flex items-start gap-2.5 py-3 pl-4 pr-0 transition-colors [box-shadow:inset_0_-1px_0_var(--line)] last:[box-shadow:none] hover:bg-[var(--s2)]/60 max-sm:flex-col max-sm:gap-2 max-sm:pr-3",
        selected && "bg-[var(--s2)]/80",
      )}
    >
      <div className="min-w-0 flex-1 space-y-1.5">
        <div className="flex items-start gap-2">
          <span className="shrink-0 pt-0.5 font-mono text-2xs font-medium text-[var(--fg3)] tabular-nums">
            #{issue.number}
          </span>
          <button
            type="button"
            data-github-row-trigger="true"
            data-item-id={itemId}
            onClick={onOpenDetail}
            onKeyDown={onRowKeyDown}
            className="min-w-0 flex-1 break-words [overflow-wrap:anywhere] rounded-[var(--r-xs)] text-left t-ui font-medium text-[var(--fg)] hover:underline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)] max-sm:min-h-11 max-sm:py-1"
          >
            {issue.title}
          </button>
        </div>

        <div className="flex flex-wrap items-center gap-1.5 font-mono text-3xs text-[var(--fg4)]">
          <span className="badge" style={{ "--tone": stateTone } as CSSProperties}>
            <StateIcon className="size-3 shrink-0" />
            <span>{stateLabel}</span>
          </span>

          <button
            type="button"
            aria-expanded={menuOpen}
            data-testid={`issue-assignee-btn-${issue.number}`}
            onClick={onToggleAssigneeMenu}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-full bg-[var(--s2)] px-2.5 py-1 text-3xs text-[var(--fg2)] [box-shadow:inset_0_0_0_1px_var(--line)] hover:bg-[var(--s3)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)] max-sm:min-h-9"
          >
            {issue.author ? (
              <>
                <span className="grid size-4 place-items-center rounded-full bg-[var(--agent-3)] text-[length:var(--t-3xs)] font-bold text-[var(--tile-bg)]">
                  {authorInitial}
                </span>
                <span className="max-w-24 truncate">{issue.author}</span>
              </>
            ) : (
              <span className="text-[var(--fg4)]">Unassigned</span>
            )}
            <ChevronDown
              className={cn(
                "size-3 text-[var(--fg4)] transition-transform",
                menuOpen && "rotate-180",
              )}
            />
          </button>

          {issue.labels.slice(0, 4).map((label) => (
            <LabelChip key={label} name={label} />
          ))}

          {issue.comments > 0 && (
            <span className="inline-flex items-center gap-0.5 tabular-nums">
              <MessageSquare className="size-2.5" /> {issue.comments}
            </span>
          )}

          <span className="tabular-nums">{ago(issue.updatedAt, lang)}</span>

          {issue.sessionIds[0] && (
            <Link
              to="/sessions/$sessionId"
              params={{ sessionId: issue.sessionIds[0] }}
              className="inline-flex items-center gap-0.5 text-[var(--ember)] hover:underline"
            >
              Session <ArrowUpRight className="size-3" />
            </Link>
          )}
        </div>

        {menuOpen && (
          <div
            data-testid={`issue-assignee-menu-${issue.number}`}
            className="mt-2 max-w-[240px] overflow-hidden rounded-[var(--r-lg)] bg-[var(--s2)] shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line-2),var(--lift-2)]"
          >
            {issue.author && (
              <button
                type="button"
                onClick={() =>
                  onSelectAssigneeFilter(assigneeFilter === issue.author ? null : issue.author)
                }
                className="flex min-h-9 w-full items-center gap-2 px-3 py-2 text-left text-2xs text-[var(--fg)] [box-shadow:inset_0_-1px_0_var(--line)] hover:bg-[var(--s3)] max-sm:min-h-11"
              >
                <Check className="size-3.5 text-[var(--done)]" />
                <span className="flex-1 truncate">{issue.author}</span>
              </button>
            )}
            <button
              type="button"
              onClick={() =>
                onSelectAssigneeFilter(
                  assigneeFilter === "__unassigned__" ? null : "__unassigned__",
                )
              }
              className="flex min-h-9 w-full items-center gap-2 px-3 py-2 text-left text-2xs text-[var(--fg2)] [box-shadow:inset_0_-1px_0_var(--line)] hover:bg-[var(--s3)] max-sm:min-h-11"
            >
              <User className="size-3.5 text-[var(--fg4)]" />
              <span className="flex-1">Unassigned</span>
            </button>
            <button
              type="button"
              onClick={() => onSelectAssigneeFilter(null)}
              className="flex min-h-9 w-full items-center gap-2 px-3 py-2 text-left text-2xs text-[var(--fg3)] hover:bg-[var(--s3)] max-sm:min-h-11"
            >
              <X className="size-3.5 text-[var(--fg4)]" />
              <span className="flex-1">Show everyone</span>
            </button>
          </div>
        )}
      </div>

      <div className="flex shrink-0 items-center gap-1 self-center max-sm:w-full max-sm:justify-end">
        <Button
          size="xs"
          variant="outline"
          data-testid={`issue-start-${issue.number}`}
          className="max-sm:min-h-11"
          onClick={onStart}
        >
          <ChevronRight className="size-3" /> Start
        </Button>
        <button
          type="button"
          aria-label={`Open issue #${issue.number} details`}
          data-testid={`issue-detail-open-${issue.number}`}
          onClick={onOpenDetail}
          className="inline-flex min-h-9 min-w-9 items-center justify-end rounded-[var(--r-sm)] pl-2 pr-[var(--s3u)] text-[var(--fg4)] transition-colors hover:bg-[var(--s2)] hover:text-[var(--fg)] focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-[var(--ring)] max-sm:min-h-11 max-sm:min-w-11"
        >
          <ChevronRight className="size-4 shrink-0" aria-hidden />
        </button>
      </div>
    </li>
  );
}

function GithubPagination({
  page,
  pageCount,
  startIndex,
  endIndex,
  total,
  onPageChange,
}: {
  page: number;
  pageCount: number;
  startIndex: number;
  endIndex: number;
  total: number;
  onPageChange: (nextPage: number) => void;
}) {
  if (pageCount <= 1) return null;
  const pages = buildPaginationPages(page, pageCount);

  return (
    <nav
      aria-label="GitHub list pagination"
      data-testid="github-pagination"
      className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] px-3 py-2 text-2xs text-[var(--fg3)] tabular-nums"
    >
      <span data-testid="github-page-range">
        {startIndex.toLocaleString("en-US")}–{endIndex.toLocaleString("en-US")} /{" "}
        {total.toLocaleString("en-US")}
      </span>
      <div className="flex flex-wrap items-center gap-1">
        <Button
          size="xs"
          variant="outline"
          data-testid="github-page-prev"
          aria-label="Previous page"
          disabled={page <= 1}
          className="min-h-8 min-w-8 max-sm:min-h-11 max-sm:min-w-11"
          onClick={() => onPageChange(page - 1)}
        >
          <ChevronLeft className="size-3.5" />
        </Button>

        {pages.map((entry) =>
          entry === "ellipsis-start" || entry === "ellipsis-end" ? (
            <span key={entry} className="px-1.5 text-[var(--fg4)]" aria-hidden>
              …
            </span>
          ) : (
            <button
              key={entry}
              type="button"
              aria-current={entry === page ? "page" : undefined}
              data-testid={`github-page-${entry}`}
              onClick={() => onPageChange(entry)}
              className={cn(
                "inline-flex min-h-8 min-w-8 items-center justify-center rounded-[var(--r-sm)] px-2 font-mono text-2xs transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)] max-sm:min-h-11 max-sm:min-w-11",
                entry === page
                  ? "bg-[var(--action)] font-semibold text-[var(--action-ink)]"
                  : "border border-[var(--line)] bg-[var(--sunk)] text-[var(--fg2)] hover:bg-[var(--s2)]",
              )}
            >
              {entry}
            </button>
          ),
        )}

        <Button
          size="xs"
          variant="outline"
          data-testid="github-page-next"
          aria-label="Next page"
          disabled={page >= pageCount}
          className="min-h-8 min-w-8 max-sm:min-h-11 max-sm:min-w-11"
          onClick={() => onPageChange(page + 1)}
        >
          <ChevronRight className="size-3.5" />
        </Button>
      </div>
    </nav>
  );
}

function IssueStartDialog({
  project,
  issue,
  onOpenChange,
}: {
  project: Project;
  issue: GithubIssue;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const providers = useEnabledProviders();
  const defaultAutonomy = useSnapshotData<AutonomyLevel>(
    (s) => s.settings.autonomy.default,
    "auto",
  );
  const agent = useSnapshotData((s) => s.settings.providers.agent, null);
  const { work } = useProjectStatus(project.id);
  const workKey = `issue:${issue.number}`;

  const defaultResolved = useMemo(
    () => resolveDraftChoice(emptyChoice, { providers, project, agent, defaultAutonomy }),
    [providers, project, agent, defaultAutonomy],
  );
  const [providerId, setProviderId] = useState<string>(defaultResolved.provider?.id ?? "");
  const [autonomy, setAutonomy] = useState<AutonomyLevel>(defaultResolved.autonomy);
  const capNote = useCapNote(useOwnerCap());
  const [serverConflict, setServerConflict] = useState<{
    record: ConflictRecord;
    request: StartSessionRequestInit;
  } | null>(null);

  const selectedProvider =
    providers.find((p) => p.id === providerId) ?? defaultResolved.provider ?? providers[0];
  const resolved = useMemo(
    () =>
      resolveDraftChoice(
        {
          ...emptyChoice,
          provider: selectedProvider?.id ?? null,
          autonomy,
        },
        { providers, project, agent, defaultAutonomy },
      ),
    [selectedProvider, autonomy, providers, project, agent, defaultAutonomy],
  );

  const issueRequest = useMemo<StartSessionRequestInit>(
    () => ({
      ...buildStartRequest(
        project.id,
        { text: `Resolve #${issue.number}: ${issue.title}`, attachments: [] },
        resolved,
        workKey,
      ),
      issue: { number: issue.number, url: issue.url, title: issue.title },
    }),
    [project.id, issue.number, issue.title, issue.url, resolved, workKey],
  );

  const matchingWork = useMemo(
    () =>
      work.filter(
        (w) =>
          w.workKey === workKey || (w.sessionId !== null && issue.sessionIds.includes(w.sessionId)),
      ),
    [work, workKey, issue.sessionIds],
  );

  const activeConflict = useMemo(() => {
    if (serverConflict) return serverConflict;
    if (matchingWork.length === 0) return null;
    const record = localConflict(issueRequest, {
      status: "conflict",
      existing: matchingWork,
      supportedResolutions: ["skip", "force"],
    });
    return { record, request: issueRequest };
  }, [serverConflict, matchingWork, issueRequest]);

  const startMutation = useMutation({
    mutationFn: async () => {
      const result = await client.startSession(issueRequest);
      if (result.status === "conflict") {
        const persisted = result.conflictId
          ? (await client.listConflicts({ projectId: project.id })).find(
              (c) => c.id === result.conflictId,
            )
          : undefined;
        return {
          request: issueRequest,
          result,
          record: persisted ?? localConflict(issueRequest, result),
        };
      }
      return { request: issueRequest, result, record: null };
    },
    onSuccess: ({ request, result, record }) => {
      void queryClient.invalidateQueries({ queryKey: ["conflicts"] });
      if (result.status === "conflict") {
        setServerConflict(record ? { record, request } : null);
        return;
      }
      if (result.status === "skipped") {
        onOpenChange(false);
        return;
      }
      if ("sessionId" in result && result.sessionId) {
        onOpenChange(false);
        void navigate({ to: "/sessions/$sessionId", params: { sessionId: result.sessionId } });
      }
    },
    onError: (e) => toast.error("Couldn't start the session", { description: e.message }),
  });

  const decideConflict = async (decision: ConflictDecision): Promise<StartSessionResponse> => {
    if (!activeConflict) throw new Error("No conflict to resolve");
    if (!activeConflict.record.id.startsWith(LOCAL_CONFLICT_PREFIX)) {
      const replacement = decision.resolution === "skip" ? {} : { start: issueRequest };
      return (
        await client.resolveConflict(activeConflict.record.id, { ...decision, ...replacement })
      ).result;
    }
    if (decision.resolution === "skip") {
      return { status: "skipped" };
    }
    const probe = await client.startSession(issueRequest);
    if (probe.status !== "conflict") {
      return probe;
    }
    if (!probe.conflictId) {
      throw new Error("Server did not return a conflict id to resolve");
    }
    const seenIds = new Set(activeConflict.record.existing.map((entry) => entry.id));
    if (probe.existing.some((entry) => !seenIds.has(entry.id))) {
      const persisted = (await client.listConflicts({ projectId: project.id })).find(
        (c) => c.id === probe.conflictId,
      );
      const updated = persisted ?? localConflict(issueRequest, probe);
      if (!persisted) updated.id = probe.conflictId;
      setServerConflict({ record: updated, request: issueRequest });
      void queryClient.invalidateQueries({ queryKey: ["conflicts"] });
      throw new Error(
        "New running work matched this key; review the updated conflict and confirm again",
      );
    }
    return (await client.resolveConflict(probe.conflictId, { ...decision, start: issueRequest }))
      .result;
  };

  const onConflictResolved = (_outcome: ConflictOutcome) => {
    setServerConflict(null);
    onOpenChange(false);
  };

  const allowReadOnly = selectedProvider ? supportsReadOnly(selectedProvider) : true;
  const availableLevels = AUTONOMY_LEVELS.filter((lvl) => lvl !== "read_only" || allowReadOnly);

  return (
    <Dialog open onOpenChange={onOpenChange}>
      <DialogContent
        data-testid="issue-start-dialog"
        className="border-[var(--line-2)] bg-[var(--s1)] shadow-[var(--lift-3)] sm:max-w-[520px]"
      >
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <span className="chip t-3xs py-0.5 font-mono">#{issue.number}</span>
            <span className="min-w-0 flex-1 truncate">{issue.title}</span>
          </DialogTitle>
          <DialogDescription className="text-[var(--fg3)]">
            Review execution location, model, and permissions before starting.
          </DialogDescription>
        </DialogHeader>

        {activeConflict && (
          <ConflictCard
            conflict={activeConflict.record}
            decideWith={decideConflict}
            onResolved={onConflictResolved}
          />
        )}

        <dl className="kv rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] px-3.5 py-3">
          <dt>Work key</dt>
          <dd className="text-[var(--fg)]">
            {workKey} <span className="font-sans text-[var(--fg4)]">derived from issue</span>
          </dd>
          <dt>Location</dt>
          <dd className="inline-flex items-center gap-1.5 text-[var(--fg2)]">
            <FolderGit2 className="size-3.5 text-[var(--fg4)]" />
            {resolved.workspace === "repo_root" ? "Project folder" : "New worktree"}
          </dd>
          <dt>
            <label htmlFor="issue-start-model">Model</label>
          </dt>
          <dd>
            {providers.length > 0 ? (
              <select
                id="issue-start-model"
                data-testid="issue-start-model"
                value={selectedProvider?.id ?? ""}
                onChange={(e) => setProviderId(e.target.value)}
                className="in min-h-8 py-1 text-2xs"
              >
                {providers.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.displayName}
                    {p.models.find((m) => m.isDefault)?.id
                      ? ` · ${p.models.find((m) => m.isDefault)?.id}`
                      : ""}
                  </option>
                ))}
              </select>
            ) : (
              <span className="text-[var(--fg4)]">No provider ready</span>
            )}
          </dd>
          <dt>
            <label htmlFor="issue-start-permission">Permissions</label>
          </dt>
          <dd>
            <select
              id="issue-start-permission"
              data-testid="issue-start-permission"
              value={autonomy}
              onChange={(e) => setAutonomy(e.target.value as AutonomyLevel)}
              className="in min-h-8 py-1 text-2xs"
            >
              {availableLevels.map((lvl) => (
                <option key={lvl} value={lvl}>
                  {t(`composer.level.${lvl}`)}
                  {capNote(lvl) ? ` · ${capNote(lvl)}` : ""}
                </option>
              ))}
            </select>
          </dd>
        </dl>

        <p className="text-2xs leading-relaxed text-[var(--fg3)]">
          These four values lock when the session starts. Provider and execution location cannot
          change afterward.
        </p>

        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>
            {t("ambient.cancel")}
          </Button>
          <Button
            data-testid="issue-start-confirm"
            disabled={Boolean(activeConflict) || !selectedProvider || startMutation.isPending}
            aria-disabled={Boolean(activeConflict) || !selectedProvider || startMutation.isPending}
            className="bg-[var(--action)] text-[var(--action-ink)] shadow-[var(--lift-1)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))]"
            onClick={() => startMutation.mutate()}
          >
            <ChevronRight className="size-3.5" />
            {startMutation.isPending ? "Starting…" : "Start session"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function ProjectGithubWorkspace({
  project,
  controlledSubTab,
  onSubTabChange,
  hideSubTabs = false,
}: {
  project: Project;
  controlledSubTab?: GithubSubTab;
  onSubTabChange?: (next: GithubSubTab) => void;
  hideSubTabs?: boolean;
}) {
  const { lang, t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const isKo = useLocaleStore((s) => s.language) === "ko";
  const reviewFilterOptions = isKo ? REVIEW_FILTER_OPTIONS_KO : REVIEW_FILTER_OPTIONS_EN;
  const initialSubTab = controlledSubTab ?? getGithubActiveSubTab(project.id);
  const [subTab, setSubTab] = useState<GithubSubTab>(initialSubTab);
  const [tabState, setTabState] = useState<GithubTabNavigationState>(() =>
    getGithubTabState(project.id, initialSubTab),
  );
  const [openAssigneeIssue, setOpenAssigneeIssue] = useState<number | null>(null);
  const [openPrId, setOpenPrId] = useState<string | null>(null);
  const [openIssueNumber, setOpenIssueNumber] = useState<number | null>(null);
  const [startIssue, setStartIssue] = useState<GithubIssue | null>(null);
  const [keyboardHint, setKeyboardHint] = useState<string>("");

  const listViewportRef = useRef<HTMLDivElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const composingRef = useRef(false);
  const activeSubTabRef = useRef<GithubSubTab>(subTab);
  const pendingRestoreRef = useRef<{
    tab: GithubSubTab;
    page: number | null;
    scrollTop: number | null;
    focusId: string | null;
  } | null>({
    tab: subTab,
    page: tabState.page,
    scrollTop: tabState.scrollTop,
    focusId: null,
  });
  const requestGuardRef = useRef(createStaleRequestGuard());

  const github = project.kind === "github";
  const issuesState: GithubState =
    subTab === "issues"
      ? tabState.stateFilter
      : getGithubTabState(project.id, "issues").stateFilter;
  const prsState: GithubState =
    subTab === "prs" ? tabState.stateFilter : getGithubTabState(project.id, "prs").stateFilter;

  const prsQuery = useQuery({
    queryKey: ["github", "prs", project.id, prsState],
    queryFn: () => client.github.prs(project.id, prsState),
    enabled: github,
  });
  const issuesQuery = useQuery({
    queryKey: ["github", "issues", project.id, issuesState],
    queryFn: () => client.github.issues(project.id, issuesState),
    enabled: github,
  });
  const sync = useMutation({
    mutationFn: () => client.github.sync(project.id),
    onSuccess: () => void invalidateGithubQueries(queryClient),
    onError: (e) => toast.error("Sync failed", { description: e.message }),
  });

  const readScrollTop = useCallback((): number => {
    const scroller = findScrollContainer(listViewportRef.current);
    return scroller ? scroller.scrollTop : 0;
  }, []);

  const writeScrollTop = useCallback((top: number): void => {
    const scroller = findScrollContainer(listViewportRef.current);
    if (scroller) {
      scroller.scrollTop = Math.max(0, top);
    }
  }, []);

  const updateTabState = useCallback(
    (patch: Partial<GithubTabNavigationState>) => {
      const targetTab = activeSubTabRef.current;
      const next = setGithubTabState(project.id, targetTab, patch);
      setTabState(next);
    },
    [project.id],
  );

  const persistCurrentScroll = useCallback(() => {
    const top = readScrollTop();
    setGithubTabState(project.id, activeSubTabRef.current, { scrollTop: top });
    return top;
  }, [project.id, readScrollTop]);

  const handleWorkspaceRef = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return;
      const scrollerOnMount = findScrollContainer(node);
      return () => {
        if (scrollerOnMount?.isConnected) {
          setGithubTabState(project.id, activeSubTabRef.current, {
            scrollTop: scrollerOnMount.scrollTop,
          });
        }
        requestGuardRef.current.invalidate();
      };
    },
    [project.id],
  );

  const activeLoading = subTab === "issues" ? issuesQuery.isLoading : prsQuery.isLoading;

  const allIssues = useMemo(
    () => (issuesQuery.data?.issues ?? []).filter((item) => item.projectId === project.id),
    [issuesQuery.data?.issues, project.id],
  );
  const allPrs = useMemo(
    () => (prsQuery.data?.prs ?? []).filter((item) => item.projectId === project.id),
    [prsQuery.data?.prs, project.id],
  );

  const filteredIssues = useMemo(
    () =>
      filterGithubIssues(allIssues, {
        query: tabState.query,
        assigneeFilter: tabState.assigneeFilter,
        labelFilter: tabState.labelFilter,
      }),
    [allIssues, tabState.query, tabState.assigneeFilter, tabState.labelFilter],
  );
  const filteredPrs = useMemo(
    () =>
      filterGithubPrs(allPrs, {
        query: tabState.query,
        reviewFilter: tabState.reviewFilter,
      }),
    [allPrs, tabState.query, tabState.reviewFilter],
  );

  const restoreFocusAndScrollAfterDetailClose = useCallback(() => {
    const pending = pendingRestoreRef.current;
    if (!pending || pending.tab !== subTab) return;
    if (pending.page !== null && pending.page !== tabState.page) return;

    const savedScroll = pending.scrollTop;
    const savedId = pending.focusId;

    if (savedId) {
      const matched = findRowTriggerByItemId(listViewportRef.current, savedId);
      if (matched) {
        pendingRestoreRef.current = null;
        if (savedScroll !== null) {
          writeScrollTop(savedScroll);
        }
        matched.focus({ preventScroll: true });
        if (savedScroll !== null) {
          requestAnimationFrame(() => {
            writeScrollTop(savedScroll);
          });
        }
        return;
      }

      const activeIds =
        subTab === "issues"
          ? filteredIssues.map((item) => String(item.number))
          : filteredPrs.map((item) => item.id);
      const relocatedIndex = activeIds.indexOf(savedId);
      if (relocatedIndex >= 0) {
        const targetPage = Math.floor(relocatedIndex / GITHUB_PAGE_SIZE) + 1;
        if (targetPage !== tabState.page) {
          pendingRestoreRef.current = {
            tab: subTab,
            page: targetPage,
            scrollTop: null,
            focusId: savedId,
          };
          updateTabState({ page: targetPage, scrollTop: 0 });
          return;
        }
      }
    }

    pendingRestoreRef.current = null;
    if (savedScroll !== null) {
      writeScrollTop(savedScroll);
      requestAnimationFrame(() => {
        writeScrollTop(savedScroll);
      });
    }
    if (savedId !== null) {
      const firstTrigger = getRowTriggers(listViewportRef.current)[0];
      if (firstTrigger) {
        firstTrigger.focus({ preventScroll: true });
        return;
      }
      searchInputRef.current?.focus({ preventScroll: true });
    }
  }, [filteredIssues, filteredPrs, subTab, tabState.page, updateTabState, writeScrollTop]);

  const handleListMountRef = useCallback(
    (node: HTMLUListElement | null) => {
      if (!node || activeLoading || openIssueNumber !== null || openPrId !== null) return;
      if (!pendingRestoreRef.current) return;
      restoreFocusAndScrollAfterDetailClose();
    },
    [activeLoading, openIssueNumber, openPrId, restoreFocusAndScrollAfterDetailClose],
  );

  const handleSubTabChange = useCallback(
    (nextSubTab: GithubSubTab) => {
      if (nextSubTab === activeSubTabRef.current) return;
      persistCurrentScroll();
      requestGuardRef.current.invalidate();
      setOpenPrId(null);
      setOpenIssueNumber(null);
      setOpenAssigneeIssue(null);
      setKeyboardHint("");
      activeSubTabRef.current = nextSubTab;
      setGithubActiveSubTab(project.id, nextSubTab);
      const restored = getGithubTabState(project.id, nextSubTab);
      pendingRestoreRef.current = {
        tab: nextSubTab,
        page: restored.page,
        scrollTop: restored.scrollTop,
        focusId: null,
      };
      setSubTab(nextSubTab);
      setTabState(restored);
      onSubTabChange?.(nextSubTab);
    },
    [onSubTabChange, persistCurrentScroll, project.id],
  );

  if (controlledSubTab && controlledSubTab !== subTab) {
    activeSubTabRef.current = controlledSubTab;
    setGithubActiveSubTab(project.id, controlledSubTab);
    const restored = getGithubTabState(project.id, controlledSubTab);
    pendingRestoreRef.current = {
      tab: controlledSubTab,
      page: restored.page,
      scrollTop: restored.scrollTop,
      focusId: null,
    };
    setOpenAssigneeIssue(null);
    setKeyboardHint("");
    setSubTab(controlledSubTab);
    setTabState(restored);
  }

  const openIssueDetail = useCallback(
    (issue: GithubIssue) => {
      const savedTop = persistCurrentScroll();
      const itemId = String(issue.number);
      requestGuardRef.current.begin(`issue:${project.id}:${itemId}`);
      updateTabState({ scrollTop: savedTop, selectedItemId: itemId });
      pendingRestoreRef.current = {
        tab: "issues",
        page: null,
        scrollTop: savedTop,
        focusId: itemId,
      };
      setOpenAssigneeIssue(null);
      setOpenIssueNumber(issue.number);
    },
    [persistCurrentScroll, project.id, updateTabState],
  );

  const openPrDetail = useCallback(
    (pr: GithubPr) => {
      const savedTop = persistCurrentScroll();
      requestGuardRef.current.begin(`pr:${project.id}:${pr.id}`);
      updateTabState({ scrollTop: savedTop, selectedItemId: pr.id });
      pendingRestoreRef.current = {
        tab: "prs",
        page: null,
        scrollTop: savedTop,
        focusId: pr.id,
      };
      setOpenPrId(pr.id);
    },
    [persistCurrentScroll, project.id, updateTabState],
  );

  const closeDetailDialog = useCallback(() => {
    requestGuardRef.current.invalidate();
    setOpenIssueNumber(null);
    setOpenPrId(null);
  }, []);

  if (!github) {
    return <GithubUnavailable localOnly action={<CheckRemoteButton projectId={project.id} />} />;
  }

  const connection =
    subTab === "prs"
      ? (prsQuery.data?.connection ?? issuesQuery.data?.connection)
      : (issuesQuery.data?.connection ?? prsQuery.data?.connection);
  if (connection && !connection.connected) {
    return <GithubUnavailable connection={connection} />;
  }

  const syncStatus = prsQuery.data?.sync ?? issuesQuery.data?.sync;

  const availableLabels = Array.from(new Set(allIssues.flatMap((issue) => issue.labels))).sort(
    (a, b) => a.localeCompare(b),
  );

  const issuesPage = paginateItems(filteredIssues, tabState.page, GITHUB_PAGE_SIZE);
  const prsPage = paginateItems(filteredPrs, tabState.page, GITHUB_PAGE_SIZE);

  const activeTotalSynced = subTab === "issues" ? allIssues.length : allPrs.length;
  const activeFilteredCount = subTab === "issues" ? filteredIssues.length : filteredPrs.length;
  const activePageData = subTab === "issues" ? issuesPage : prsPage;
  const activeQueryError = subTab === "issues" ? issuesQuery.error : prsQuery.error;
  const activeFetching = subTab === "issues" ? issuesQuery.isFetching : prsQuery.isFetching;

  const hasActiveFilter =
    Boolean(tabState.query.trim()) ||
    (subTab === "issues"
      ? Boolean(tabState.assigneeFilter || tabState.labelFilter)
      : tabState.reviewFilter !== "all");

  const scopeInfo = describeSyncedScope({
    kind: subTab,
    totalSynced: activeTotalSynced,
    filteredCount: activeFilteredCount,
    hasActiveFilter,
    locale: isKo ? "ko" : "en",
  });

  const handleResetFilters = () => {
    setKeyboardHint("");
    setOpenAssigneeIssue(null);
    updateTabState({
      query: "",
      stateFilter: "open",
      assigneeFilter: null,
      labelFilter: null,
      reviewFilter: "all",
      page: 1,
      scrollTop: 0,
    });
    writeScrollTop(0);
    searchInputRef.current?.focus();
  };

  const handlePageChange = (nextPage: number) => {
    setOpenAssigneeIssue(null);
    setKeyboardHint("");
    updateTabState({ page: nextPage, scrollTop: 0 });
    writeScrollTop(0);
  };

  const handleSearchKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (composingRef.current || isImeComposingEvent(event)) return;

    if (event.key === "Escape" && tabState.query) {
      event.preventDefault();
      setKeyboardHint("");
      updateTabState({ query: "", page: 1, scrollTop: 0 });
      return;
    }

    if (event.key === "ArrowDown" && activePageData.items.length > 0) {
      event.preventDefault();
      getRowTriggers(listViewportRef.current)[0]?.focus();
      return;
    }

    if (event.key === "Enter" && !event.repeat && activeFilteredCount > 0) {
      event.preventDefault();
      if (activeFilteredCount === 1) {
        setKeyboardHint("");
        if (subTab === "issues") {
          const onlyIssue = filteredIssues[0];
          if (onlyIssue) openIssueDetail(onlyIssue);
        } else {
          const onlyPr = filteredPrs[0];
          if (onlyPr) openPrDetail(onlyPr);
        }
        return;
      }
      const firstTrigger = getRowTriggers(listViewportRef.current)[0];
      firstTrigger?.focus();
      setKeyboardHint(
        isKo
          ? "여러 결과가 있습니다. 방향키(↓/↑)로 선택한 뒤 Enter로 여세요."
          : "Multiple matches — use ArrowDown or ArrowUp to choose, then Enter to open.",
      );
    }
  };

  const handleRowKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (composingRef.current || isImeComposingEvent(event)) return;
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const triggers = getRowTriggers(listViewportRef.current);
    const currentIndex = triggers.indexOf(event.currentTarget);
    if (currentIndex < 0) return;
    const nextIndex = event.key === "ArrowDown" ? currentIndex + 1 : currentIndex - 1;
    const target = triggers[nextIndex];
    if (target) {
      event.preventDefault();
      target.focus();
    }
  };

  const openPrRecord = openPrId ? (allPrs.find((pr) => pr.id === openPrId) ?? null) : null;

  return (
    <div
      ref={handleWorkspaceRef}
      className="space-y-4 overflow-x-clip"
      data-testid="project-github"
    >
      <RemoteWarningBanner project={project} />

      <div className="flex flex-wrap items-center justify-between gap-2.5">
        {!hideSubTabs && (
          <div
            className="seg"
            role="tablist"
            aria-label={isKo ? "이슈 · PR 목록" : "GitHub lists"}
            data-testid="github-subtabs"
          >
            <button
              type="button"
              role="tab"
              data-testid="github-tab-issues"
              aria-selected={subTab === "issues"}
              onClick={() => handleSubTabChange("issues")}
              className={cn(
                "inline-flex items-center gap-1.5 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)] max-sm:min-h-11",
                subTab === "issues" &&
                  "bg-[var(--s2)] font-semibold text-[var(--fg)] [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line),var(--lift-1)]",
              )}
            >
              <CircleDot className="size-3.5 shrink-0" />
              <span>{isKo ? "이슈" : "Issues"}</span>
              <span
                data-testid="github-tab-issues-count"
                className="rounded-[var(--r-xs)] bg-[var(--s1)] px-1.5 py-0.5 font-mono text-3xs tabular-nums"
              >
                {allIssues.length.toLocaleString("en-US")}
              </span>
            </button>

            <button
              type="button"
              role="tab"
              data-testid="github-tab-prs"
              aria-selected={subTab === "prs"}
              onClick={() => handleSubTabChange("prs")}
              className={cn(
                "inline-flex items-center gap-1.5 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)] max-sm:min-h-11",
                subTab === "prs" &&
                  "bg-[var(--s2)] font-semibold text-[var(--fg)] [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line),var(--lift-1)]",
              )}
            >
              <GitPullRequest className="size-3.5 shrink-0" />
              <span>{isKo ? "PR" : "Pull requests"}</span>
              <span
                data-testid="github-tab-prs-count"
                className="rounded-[var(--r-xs)] bg-[var(--s1)] px-1.5 py-0.5 font-mono text-3xs tabular-nums"
              >
                {allPrs.length.toLocaleString("en-US")}
              </span>
            </button>
          </div>
        )}

        <div className={cn("flex flex-wrap items-center gap-2", hideSubTabs && "ml-auto")}>
          <span className="font-mono text-3xs text-[var(--fg4)]">
            {syncStatus?.lastError
              ? isKo
                ? "동기화 실패"
                : "Sync failed"
              : syncStatus?.lastSyncAt
                ? isKo
                  ? `동기화 ${ago(syncStatus.lastSyncAt, lang)}`
                  : `Synced ${ago(syncStatus.lastSyncAt, lang)}`
                : isKo
                  ? "아직 동기화되지 않음"
                  : "Not synced yet"}
          </span>
          <Button
            size="xs"
            variant="outline"
            data-testid="github-sync-btn"
            className="max-sm:min-h-11"
            onClick={() => sync.mutate()}
            disabled={sync.isPending}
          >
            <RefreshCw className={cn(sync.isPending && "animate-spin")} />{" "}
            {isKo ? "동기화" : "Sync"}
          </Button>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <fieldset
          className="seg border-0"
          aria-label={isKo ? "GitHub 항목 상태" : "GitHub item state"}
        >
          {STATES.map((stateOption) => (
            <button
              key={stateOption}
              type="button"
              data-testid={`github-state-${stateOption}`}
              aria-pressed={tabState.stateFilter === stateOption}
              onClick={() => {
                setKeyboardHint("");
                updateTabState({ stateFilter: stateOption, page: 1, scrollTop: 0 });
              }}
              className={cn(
                "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)] max-sm:min-h-11",
                !isKo && "capitalize",
              )}
            >
              {isKo ? STATE_LABELS_KO[stateOption] : stateOption}
            </button>
          ))}
        </fieldset>

        <div className="flex min-w-[200px] flex-1 items-center gap-2 rounded-[var(--r-md)] bg-[var(--sunk)] px-3 [box-shadow:inset_0_0_0_1px_var(--line-2)] focus-within:ring-2 focus-within:ring-inset focus-within:ring-[var(--ring)] max-sm:min-w-full">
          <Search className="size-3.5 shrink-0 text-[var(--fg4)]" aria-hidden />
          <input
            ref={searchInputRef}
            type="search"
            data-testid="github-search-input"
            value={tabState.query}
            onCompositionStart={() => {
              composingRef.current = true;
            }}
            onCompositionEnd={() => {
              composingRef.current = false;
            }}
            onChange={(e) => {
              setKeyboardHint("");
              updateTabState({ query: e.target.value, page: 1, scrollTop: 0 });
            }}
            onKeyDown={handleSearchKeyDown}
            placeholder={
              isKo
                ? subTab === "issues"
                  ? "제목, #번호, 작성자, 라벨로 이슈 검색"
                  : "제목, #번호, 브랜치, 작성자, 리뷰로 PR 검색"
                : subTab === "issues"
                  ? "Search issues by title, #number, author, label…"
                  : "Search PRs by title, #number, branch, author, review…"
            }
            aria-label={
              isKo
                ? subTab === "issues"
                  ? "이슈 검색"
                  : "PR 검색"
                : subTab === "issues"
                  ? "Search issues"
                  : "Search pull requests"
            }
            className="min-h-9 w-full min-w-0 appearance-none bg-transparent py-1.5 font-mono text-2xs text-[var(--fg)] outline-none placeholder:text-[var(--fg4)] max-sm:min-h-11 [&::-webkit-search-cancel-button]:hidden [&::-webkit-search-cancel-button]:appearance-none [&::-webkit-search-decoration]:appearance-none"
          />
          {tabState.query && (
            <button
              type="button"
              data-testid="github-search-clear"
              onClick={() => {
                setKeyboardHint("");
                updateTabState({ query: "", page: 1, scrollTop: 0 });
                searchInputRef.current?.focus();
              }}
              aria-label={
                isKo
                  ? subTab === "issues"
                    ? "이슈 검색어 지우기"
                    : "PR 검색어 지우기"
                  : subTab === "issues"
                    ? "Clear issue filter"
                    : "Clear pull request filter"
              }
              className="inline-flex min-h-7 min-w-7 shrink-0 items-center justify-center rounded-[var(--r-xs)] text-[var(--fg4)] hover:text-[var(--fg)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)] max-sm:min-h-11 max-sm:min-w-11"
            >
              <X className="size-3.5" />
            </button>
          )}
        </div>

        {subTab === "issues" && availableLabels.length > 0 && (
          <select
            aria-label={isKo ? "라벨로 이슈 필터" : "Filter issues by label"}
            data-testid="github-issue-label-filter"
            value={tabState.labelFilter ?? ""}
            onChange={(e) => {
              setKeyboardHint("");
              updateTabState({
                labelFilter: e.target.value || null,
                page: 1,
                scrollTop: 0,
              });
            }}
            className="in min-h-9 w-auto max-w-[180px] py-1 text-2xs max-sm:min-h-11"
          >
            <option value="">{isKo ? "모든 라벨" : "All labels"}</option>
            {availableLabels.map((label) => (
              <option key={label} value={label}>
                {label}
              </option>
            ))}
          </select>
        )}

        {subTab === "prs" && (
          <select
            aria-label={isKo ? "리뷰 상태로 PR 필터" : "Filter pull requests by review decision"}
            data-testid="github-pr-review-filter"
            value={tabState.reviewFilter}
            onChange={(e) => {
              setKeyboardHint("");
              updateTabState({
                reviewFilter: e.target.value as ReviewDecision | "all",
                page: 1,
                scrollTop: 0,
              });
            }}
            className="in min-h-9 w-auto max-w-[190px] py-1 text-2xs max-sm:min-h-11"
          >
            {reviewFilterOptions.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
        )}

        {subTab === "issues" && tabState.assigneeFilter && (
          <button
            type="button"
            data-testid="github-assignee-chip"
            className="chip t-3xs py-1 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)] max-sm:min-h-11"
            onClick={() => updateTabState({ assigneeFilter: null, page: 1, scrollTop: 0 })}
          >
            <span>
              Assignee:{" "}
              {tabState.assigneeFilter === "__unassigned__"
                ? "Unassigned"
                : tabState.assigneeFilter}
            </span>
            <X className="size-3" />
          </button>
        )}
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2 text-3xs font-mono text-[var(--fg4)]">
        <span
          data-testid="github-scope-notice"
          data-truncated={scopeInfo.mayBeTruncated ? "possible" : "false"}
        >
          {scopeInfo.summary}
        </span>
        {keyboardHint ? (
          <span role="status" data-testid="github-keyboard-hint" className="text-[var(--fg2)]">
            {keyboardHint}
          </span>
        ) : (
          subTab === "issues" && (
            <span>
              {isKo
                ? "읽기 전용 목록 · 시작 버튼은 사전 확인 창만 엽니다"
                : "Read-only list · Start opens pre-flight confirmation"}
            </span>
          )
        )}
      </div>

      {syncStatus?.lastError && (
        <div
          role="alert"
          data-testid="github-sync-error-row"
          className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--r-lg)] border border-[var(--line-2)] bg-[color-mix(in_oklch,var(--failed)_7%,transparent)] px-4 py-3"
        >
          <div className="flex min-w-0 flex-1 items-start gap-2.5">
            <AlertTriangle className="mt-0.5 size-4 shrink-0 text-[var(--failed)]" />
            <div className="min-w-0 flex-1">
              <p className="t-ui text-[var(--fg2)]">
                Couldn't refresh {subTab === "issues" ? "issues" : "pull requests"} for{" "}
                {project.name}
              </p>
              <p className="mt-0.5 break-words font-mono text-3xs text-[var(--fg4)]">
                {syncStatus.lastError}
              </p>
            </div>
          </div>
          <Button
            size="xs"
            variant="outline"
            className="max-sm:min-h-11"
            onClick={() => sync.mutate()}
            disabled={sync.isPending}
          >
            <RefreshCw className={cn(sync.isPending && "animate-spin")} /> Retry sync
          </Button>
        </div>
      )}

      <div ref={listViewportRef} data-testid="github-list-viewport" className="space-y-3">
        {activeLoading ? (
          <Skeleton className="h-28 rounded-[var(--r-lg)]" />
        ) : activeQueryError ? (
          <div
            role="alert"
            data-testid="github-list-error"
            className="space-y-3 rounded-[var(--r-lg)] border border-[var(--line-2)] bg-[var(--sunk)] p-4"
          >
            <div className="flex items-start gap-2.5">
              <AlertTriangle className="mt-0.5 size-4 shrink-0 text-[var(--failed)]" />
              <div className="min-w-0 flex-1 space-y-1">
                <p className="text-xs font-medium text-[var(--fg)]">
                  {t("github.listLoadFailed", {
                    kind: t(subTab === "issues" ? "github.kindIssues" : "github.kindPrs"),
                  })}
                </p>
                <p className="break-words text-2xs text-[var(--fg3)]">{activeQueryError.message}</p>
                <p className="text-3xs text-[var(--fg4)]">{t("github.listRetryHint")}</p>
              </div>
            </div>
            <Button
              size="xs"
              variant="outline"
              data-testid="github-list-retry"
              disabled={activeFetching}
              className="max-sm:min-h-11"
              onClick={() => {
                void (subTab === "issues" ? issuesQuery.refetch() : prsQuery.refetch());
              }}
            >
              <RefreshCw className={cn("size-3.5", activeFetching && "animate-spin")} />
              {t(activeFetching ? "github.retrying" : "update.retry")}
            </Button>
          </div>
        ) : activePageData.items.length === 0 ? (
          <div
            data-testid="github-empty-state"
            className="flex flex-col items-center gap-2.5 rounded-[var(--r-lg)] border border-dashed border-[var(--line-2)] bg-[var(--sunk)] px-4 py-8 text-center"
          >
            <Search className="size-4 text-[var(--fg4)]" aria-hidden />
            <p className="text-xs font-medium text-[var(--fg)]">
              {hasActiveFilter
                ? subTab === "issues"
                  ? isKo
                    ? "조건에 맞는 이슈가 없습니다."
                    : "No matching issues."
                  : isKo
                    ? "조건에 맞는 PR이 없습니다."
                    : "No matching pull requests."
                : subTab === "issues"
                  ? isKo
                    ? "이슈가 없습니다."
                    : "No issues."
                  : isKo
                    ? "PR이 없습니다."
                    : "No pull requests."}
            </p>
            {(hasActiveFilter || tabState.stateFilter !== "open") && (
              <Button
                size="xs"
                variant="outline"
                data-testid="github-reset-filters"
                className="max-sm:min-h-11"
                onClick={handleResetFilters}
              >
                <RotateCcw className="size-3.5" /> {isKo ? "필터 초기화" : "Reset filters"}
              </Button>
            )}
          </div>
        ) : subTab === "issues" ? (
          <ul ref={handleListMountRef} className="lst m-0 list-none p-0" aria-label="GitHub issues">
            {issuesPage.items.map((issue) => (
              <IssueRow
                key={issue.number}
                issue={issue}
                selected={
                  openIssueNumber === issue.number ||
                  tabState.selectedItemId === String(issue.number)
                }
                menuOpen={openAssigneeIssue === issue.number}
                assigneeFilter={tabState.assigneeFilter}
                onOpenDetail={() => openIssueDetail(issue)}
                onToggleAssigneeMenu={() =>
                  setOpenAssigneeIssue(openAssigneeIssue === issue.number ? null : issue.number)
                }
                onSelectAssigneeFilter={(next) => {
                  updateTabState({ assigneeFilter: next, page: 1, scrollTop: 0 });
                  setOpenAssigneeIssue(null);
                }}
                onStart={() => setStartIssue(issue)}
                onRowKeyDown={handleRowKeyDown}
              />
            ))}
          </ul>
        ) : (
          <ul
            ref={handleListMountRef}
            className="lst m-0 list-none p-0"
            aria-label="GitHub pull requests"
          >
            {prsPage.items.map((pr) => (
              <PrRow
                key={pr.id}
                pr={pr}
                selected={openPrId === pr.id || tabState.selectedItemId === pr.id}
                onOpen={() => openPrDetail(pr)}
                onRowKeyDown={handleRowKeyDown}
              />
            ))}
          </ul>
        )}

        {!activeLoading && !activeQueryError && (
          <GithubPagination
            page={activePageData.page}
            pageCount={activePageData.pageCount}
            startIndex={activePageData.startIndex}
            endIndex={activePageData.endIndex}
            total={activePageData.total}
            onPageChange={handlePageChange}
          />
        )}
      </div>

      <Dialog
        open={openPrId !== null}
        onOpenChange={(open) => {
          if (!open) closeDetailDialog();
        }}
      >
        <DialogContent
          data-testid="pr-detail-dialog"
          className="max-h-[85vh] overflow-y-auto sm:max-w-4xl"
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            restoreFocusAndScrollAfterDetailClose();
          }}
        >
          <DialogHeader>
            <DialogTitle>
              Pull request {openPrRecord ? `#${openPrRecord.number}` : (openPrId ?? "")}
            </DialogTitle>
          </DialogHeader>
          {openPrId && <PrDetailsView prId={openPrId} />}
        </DialogContent>
      </Dialog>

      <Dialog
        open={openIssueNumber !== null}
        onOpenChange={(open) => {
          if (!open) closeDetailDialog();
        }}
      >
        <DialogContent
          data-testid="issue-detail-dialog"
          className="max-h-[85vh] overflow-y-auto sm:max-w-2xl"
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            restoreFocusAndScrollAfterDetailClose();
          }}
        >
          <DialogHeader>
            <DialogTitle>Issue {openIssueNumber !== null ? `#${openIssueNumber}` : ""}</DialogTitle>
          </DialogHeader>
          {openIssueNumber !== null && (
            <IssueDetailsView
              projectId={project.id}
              issueNumber={openIssueNumber}
              onStartSession={(issue) => {
                setOpenIssueNumber(null);
                setStartIssue(issue);
              }}
            />
          )}
        </DialogContent>
      </Dialog>

      {startIssue && (
        <IssueStartDialog
          project={project}
          issue={startIssue}
          onOpenChange={(open) => {
            if (!open) setStartIssue(null);
          }}
        />
      )}
    </div>
  );
}

export function ProjectGithub({
  project,
  controlledSubTab,
  onSubTabChange,
  hideSubTabs = false,
}: {
  project: Project;
  controlledSubTab?: GithubSubTab;
  onSubTabChange?: (next: GithubSubTab) => void;
  hideSubTabs?: boolean;
}) {
  return (
    <ProjectGithubWorkspace
      key={project.id}
      project={project}
      controlledSubTab={controlledSubTab}
      onSubTabChange={onSubTabChange}
      hideSubTabs={hideSubTabs}
    />
  );
}
