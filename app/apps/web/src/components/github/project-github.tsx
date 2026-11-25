import type {
  AutonomyLevel,
  ConflictDecision,
  ConflictRecord,
  GithubIssue,
  GithubPr,
  Project,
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
  ChevronRight,
  CircleCheck,
  CircleDot,
  FolderGit2,
  LoaderCircle,
  MessageSquare,
  RefreshCw,
  Search,
  User,
  X,
} from "lucide-react";
import { type CSSProperties, type ReactNode, useMemo, useState } from "react";
import { toast } from "sonner";
import { PrBadge, SectionLabel } from "@/components/common/bits";
import { ConflictCard, type ConflictOutcome } from "@/components/project/conflict-card";
import { AUTONOMY, AUTONOMY_LEVELS, supportsReadOnly } from "@/components/thread/autonomy";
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
import { ago } from "@/lib/format";
import {
  buildStartRequest,
  emptyChoice,
  LOCAL_CONFLICT_PREFIX,
  localConflict,
  resolveDraftChoice,
} from "@/lib/new-session";
import { useProjectStatus } from "@/lib/orchestration";
import { platform } from "@/lib/platform";
import { useEnabledProviders, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { ChecksBadge, GithubUnavailable, LabelChip, ReviewDecisionBadge } from "./github-bits";
import { PrDetailsView } from "./pr-details";
import { CheckRemoteButton, RemoteWarningBanner } from "./remote-check";

const STATES: GithubState[] = ["open", "closed", "all"];

function PrRow({ pr, onOpen }: { pr: GithubPr; onOpen: () => void }) {
  return (
    <button
      type="button"
      onClick={onOpen}
      className="flex w-full items-center gap-3 px-4 py-3 text-left transition-colors [box-shadow:inset_0_-1px_0_var(--line)] last:[box-shadow:none] hover:bg-[var(--s2)]/70"
      data-testid="github-pr-row"
    >
      <PrBadge pr={pr} />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-[13px] font-medium text-[var(--fg)]">{pr.title}</span>
        <span className="block truncate font-mono text-3xs text-[var(--fg4)]">
          {pr.author ?? "unknown"} · {pr.headBranch} · updated {ago(pr.updatedAt)}
        </span>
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
    </button>
  );
}

function ListBox({ children, empty }: { children: ReactNode[]; empty: string }) {
  return (
    <div className="lst">
      {children.length > 0 ? (
        children
      ) : (
        <p className="px-4 py-6 text-center text-xs text-[var(--fg3)]">{empty}</p>
      )}
    </div>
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
    const record = localConflict(issueRequest, { status: "conflict", existing: matchingWork });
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
    return client.startSession({ ...issueRequest, conflict: decision });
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
                  {AUTONOMY[lvl].short}
                  {AUTONOMY[lvl].label !== AUTONOMY[lvl].short ? ` · ${AUTONOMY[lvl].label}` : ""}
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
            Cancel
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

export function ProjectGithub({ project }: { project: Project }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const [state, setState] = useState<GithubState>("open");
  const [query, setQuery] = useState("");
  const [assigneeFilter, setAssigneeFilter] = useState<string | null>(null);
  const [openAssigneeIssue, setOpenAssigneeIssue] = useState<number | null>(null);
  const [openPr, setOpenPr] = useState<GithubPr | null>(null);
  const [startIssue, setStartIssue] = useState<GithubIssue | null>(null);
  const github = project.kind === "github";
  const prs = useQuery({
    queryKey: ["github", "prs", project.id, state],
    queryFn: () => client.github.prs(project.id, state),
    enabled: github,
  });
  const issues = useQuery({
    queryKey: ["github", "issues", project.id, state],
    queryFn: () => client.github.issues(project.id, state),
    enabled: github,
  });
  const sync = useMutation({
    mutationFn: () => client.github.sync(project.id),
    onSuccess: () => void queryClient.invalidateQueries({ queryKey: ["github"] }),
    onError: (e) => toast.error("Sync failed", { description: e.message }),
  });

  if (!github) {
    return <GithubUnavailable localOnly action={<CheckRemoteButton projectId={project.id} />} />;
  }
  const connection = prs.data?.connection ?? issues.data?.connection;
  if (connection && !connection.connected) return <GithubUnavailable connection={connection} />;
  const syncStatus = prs.data?.sync ?? issues.data?.sync;

  const allIssues = issues.data?.issues ?? [];
  const trimmedQuery = query.trim().toLowerCase();
  const filteredIssues = allIssues.filter((issue) => {
    if (assigneeFilter === "__unassigned__" && issue.author !== null) return false;
    if (assigneeFilter && assigneeFilter !== "__unassigned__" && issue.author !== assigneeFilter) {
      return false;
    }
    if (!trimmedQuery) return true;
    const haystack = [`#${issue.number}`, issue.title, issue.author ?? "", ...issue.labels]
      .join(" ")
      .toLowerCase();
    return haystack.includes(trimmedQuery);
  });

  return (
    <div className="space-y-6" data-testid="project-github">
      <RemoteWarningBanner project={project} />
      <div className="flex flex-wrap items-center gap-2.5">
        <fieldset className="seg border-0" aria-label="GitHub item state">
          {STATES.map((s) => (
            <button
              key={s}
              type="button"
              aria-pressed={state === s}
              onClick={() => setState(s)}
              className="capitalize"
            >
              {s}
            </button>
          ))}
        </fieldset>
        <div className="relative flex min-w-[200px] max-w-xs flex-1 items-center">
          <Search className="pointer-events-none absolute left-2.5 size-3.5 text-[var(--fg4)]" />
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Filter issues by title, #number, label…"
            aria-label="Filter issues"
            className="in min-h-8 pl-8 pr-7 font-mono text-2xs"
          />
          {query && (
            <button
              type="button"
              onClick={() => setQuery("")}
              aria-label="Clear issue filter"
              className="absolute right-2 text-[var(--fg4)] hover:text-[var(--fg)]"
            >
              <X className="size-3.5" />
            </button>
          )}
        </div>
        {assigneeFilter && (
          <button type="button" className="chip t-3xs py-1" onClick={() => setAssigneeFilter(null)}>
            <span>
              Assignee: {assigneeFilter === "__unassigned__" ? "Unassigned" : assigneeFilter}
            </span>
            <X className="size-3" />
          </button>
        )}
        <span className="ml-auto font-mono text-3xs text-[var(--fg4)]">
          {syncStatus?.lastError
            ? "Sync failed"
            : syncStatus?.lastSyncAt
              ? `Synced ${ago(syncStatus.lastSyncAt)}`
              : "Not synced yet"}
        </span>
        <Button size="xs" variant="outline" onClick={() => sync.mutate()} disabled={sync.isPending}>
          <RefreshCw className={cn(sync.isPending && "animate-spin")} /> Sync
        </Button>
      </div>

      <section>
        <SectionLabel className="mb-2">Pull requests · {prs.data?.prs.length ?? 0}</SectionLabel>
        {prs.isLoading ? (
          <Skeleton className="h-24 rounded-[var(--r-lg)]" />
        ) : (
          <ListBox empty="No pull requests.">
            {(prs.data?.prs ?? []).map((pr) => (
              <PrRow key={pr.id} pr={pr} onOpen={() => setOpenPr(pr)} />
            ))}
          </ListBox>
        )}
      </section>

      <section>
        <div className="mb-2 flex items-center justify-between gap-2">
          <SectionLabel>Issues · {filteredIssues.length}</SectionLabel>
          <span className="font-mono text-3xs text-[var(--fg4)]">
            Read-only list · Start opens pre-flight confirmation
          </span>
        </div>
        {issues.isLoading ? (
          <Skeleton className="h-28 rounded-[var(--r-lg)]" />
        ) : (
          <div className="card overflow-x-auto">
            <table className="dt">
              <thead>
                <tr>
                  <th className="w-12 text-center" aria-label="Issue number or alert" />
                  <th>Title · Context</th>
                  <th>Assignee</th>
                  <th>State</th>
                  <th>Updated</th>
                  <th className="text-right" aria-label="Actions" />
                </tr>
              </thead>
              <tbody>
                {syncStatus?.lastError && (
                  <tr
                    data-err=""
                    data-testid="github-sync-error-row"
                    className="bg-[color-mix(in_oklch,var(--failed)_7%,transparent)]"
                  >
                    <td className="text-center text-[var(--failed)]">
                      <AlertTriangle className="mx-auto size-4" />
                    </td>
                    <td colSpan={4} className="whitespace-normal">
                      <span className="block t-ui text-[var(--fg2)]">
                        Couldn't refresh issues for {project.name}
                      </span>
                      <span className="mt-0.5 block font-mono text-3xs text-[var(--fg4)]">
                        {syncStatus.lastError}
                      </span>
                    </td>
                    <td className="text-right">
                      <Button
                        size="xs"
                        variant="outline"
                        onClick={() => sync.mutate()}
                        disabled={sync.isPending}
                      >
                        <RefreshCw className={cn(sync.isPending && "animate-spin")} /> Retry
                      </Button>
                    </td>
                  </tr>
                )}
                {filteredIssues.length === 0 ? (
                  <tr>
                    <td colSpan={6} className="py-6 text-center text-xs text-[var(--fg3)]">
                      No issues.
                    </td>
                  </tr>
                ) : (
                  filteredIssues.map((issue) => {
                    const menuOpen = openAssigneeIssue === issue.number;
                    const inProgress = issue.sessionIds.length > 0;
                    const stateTone = inProgress
                      ? "var(--running)"
                      : issue.state === "open"
                        ? "var(--needs)"
                        : "var(--refusal)";
                    const stateLabel = inProgress
                      ? "In progress"
                      : issue.state === "open"
                        ? "Open"
                        : "Closed";
                    const StateIcon = inProgress
                      ? LoaderCircle
                      : issue.state === "open"
                        ? CircleDot
                        : CircleCheck;
                    const authorInitial = issue.author
                      ? issue.author.slice(0, 1).toUpperCase()
                      : "";

                    return (
                      <tr key={issue.number} data-testid="github-issue-row">
                        <td className="num text-center align-top pt-3.5 text-[var(--fg)]">
                          #{issue.number}
                        </td>
                        <td className="min-w-[260px] whitespace-normal align-top">
                          <button
                            type="button"
                            onClick={() => platform.openExternal(issue.url)}
                            className="block text-left t-ui text-[var(--fg)] hover:underline"
                          >
                            {issue.title}
                          </button>
                          <div className="mt-1 flex flex-wrap items-center gap-1.5 font-mono text-3xs text-[var(--fg4)]">
                            <span>{issue.author ?? "unassigned"}</span>
                            {issue.labels.slice(0, 4).map((l) => (
                              <LabelChip key={l} name={l} />
                            ))}
                            {issue.comments > 0 && (
                              <span className="inline-flex items-center gap-0.5">
                                · <MessageSquare className="size-2.5" /> {issue.comments}
                              </span>
                            )}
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
                              className="mt-2.5 max-w-[240px] overflow-hidden rounded-[var(--r-lg)] bg-[var(--s2)] shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line-2),var(--lift-2)]"
                            >
                              {issue.author && (
                                <button
                                  type="button"
                                  onClick={() => {
                                    setAssigneeFilter(
                                      assigneeFilter === issue.author ? null : issue.author,
                                    );
                                    setOpenAssigneeIssue(null);
                                  }}
                                  className="flex w-full items-center gap-2 px-3 py-2 text-left text-2xs text-[var(--fg)] [box-shadow:inset_0_-1px_0_var(--line)] hover:bg-[var(--s3)]"
                                >
                                  <Check className="size-3.5 text-[var(--done)]" />
                                  <span className="flex-1 truncate">{issue.author}</span>
                                </button>
                              )}
                              <button
                                type="button"
                                onClick={() => {
                                  setAssigneeFilter(
                                    assigneeFilter === "__unassigned__" ? null : "__unassigned__",
                                  );
                                  setOpenAssigneeIssue(null);
                                }}
                                className="flex w-full items-center gap-2 px-3 py-2 text-left text-2xs text-[var(--fg2)] [box-shadow:inset_0_-1px_0_var(--line)] hover:bg-[var(--s3)]"
                              >
                                <User className="size-3.5 text-[var(--fg4)]" />
                                <span className="flex-1">Unassigned</span>
                              </button>
                              <button
                                type="button"
                                onClick={() => {
                                  setAssigneeFilter(null);
                                  setOpenAssigneeIssue(null);
                                }}
                                className="flex w-full items-center gap-2 px-3 py-2 text-left text-2xs text-[var(--fg3)] hover:bg-[var(--s3)]"
                              >
                                <X className="size-3.5 text-[var(--fg4)]" />
                                <span className="flex-1">Show everyone</span>
                              </button>
                            </div>
                          )}
                        </td>
                        <td className="align-top pt-2.5">
                          <button
                            type="button"
                            aria-expanded={menuOpen}
                            data-testid={`issue-assignee-btn-${issue.number}`}
                            onClick={() => setOpenAssigneeIssue(menuOpen ? null : issue.number)}
                            className="inline-flex cursor-pointer items-center gap-1.5 rounded-full bg-[var(--s2)] px-2.5 py-1 text-3xs text-[var(--fg2)] [box-shadow:inset_0_0_0_1px_var(--line)] hover:bg-[var(--s3)]"
                          >
                            {issue.author ? (
                              <>
                                <span className="grid size-4 place-items-center rounded-full bg-[var(--agent-3)] text-[9px] font-bold text-[#0b0d12]">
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
                        </td>
                        <td className="align-top pt-2.5">
                          <span className="badge" style={{ "--tone": stateTone } as CSSProperties}>
                            <StateIcon className="size-3 shrink-0" />
                            <span>{stateLabel}</span>
                          </span>
                        </td>
                        <td className="align-top pt-3.5 font-mono text-3xs text-[var(--fg4)] tabular-nums">
                          {ago(issue.updatedAt)}
                        </td>
                        <td className="align-top pt-2 text-right">
                          <Button
                            size="xs"
                            variant="outline"
                            data-testid={`issue-start-${issue.number}`}
                            onClick={() => setStartIssue(issue)}
                          >
                            <ChevronRight className="size-3" /> Start
                          </Button>
                        </td>
                      </tr>
                    );
                  })
                )}
              </tbody>
            </table>
          </div>
        )}
      </section>

      <Dialog open={Boolean(openPr)} onOpenChange={(o) => !o && setOpenPr(null)}>
        <DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-4xl">
          <DialogHeader>
            <DialogTitle>Pull request #{openPr?.number}</DialogTitle>
          </DialogHeader>
          {openPr && <PrDetailsView prId={openPr.id} />}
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
