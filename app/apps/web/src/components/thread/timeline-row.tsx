import type { Artifact } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import {
  Check,
  ChevronRight,
  CircleSlash,
  FileText,
  Folder,
  OctagonX,
  ShieldAlert,
} from "lucide-react";
import { useMemo, useState } from "react";
import { ExecutableFileAlert } from "@/components/common/executable-file-alert";
import {
  isAccountBlockedCode,
  useChatAccountUnavailableForTurn,
} from "@/components/composer/account-unavailable";
import { useTurnCostText } from "@/components/usage/session-cost";
import { TurnTimingLimits, useTurnTiming } from "@/components/work-assist/turn-timing";
import { useClient } from "@/lib/api";
import { isExecutableFile } from "@/lib/executable-file";
import { duration } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/queries";
import { checkRunOf } from "@/lib/transcript/checks";
import type { TranscriptState, TurnState } from "@/lib/transcript/reducer";
import type { TimelineRow as Row } from "@/lib/transcript/timeline";
import {
  useTurnHeardAt,
  useTurnProgressLabel,
  useTurnWaitingWorkspaceLabel,
} from "@/lib/turn-progress";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";
import { ApprovalCard } from "./cards/approval-card";
import { CheckRunCard } from "./cards/check-run-card";
import { CompletionCheckCard, completionCheckOf } from "./cards/completion-check-card";
import { NoticeBatchCard, noticeBatchOf } from "./cards/notice-cards";
import { findPlanBeforeApproval } from "./cards/plan-approval-card";
import { QuestionCard } from "./cards/question-card";
import { SharedArtifactCard, sharedArtifactOf } from "./cards/shared-artifact-card";
import { ErrorCard, isTodoListActive, NoticeCard, PlanCard, TodoCard } from "./cards/simple-cards";
import { SubagentCard } from "./cards/subagent-card";
import { ForkFromHere } from "./fork-from-here";
import { AssistantMessage, UserMessage } from "./messages";
import { SubtasksSheet } from "./subtasks-sheet";
import { WorkGroup } from "./work/work-group";
import { deriveWorkingTurn, WorkingCard } from "./working-card";

function Working({
  sessionId,
  turn,
  transcript,
  threadId,
}: {
  sessionId: string;
  turn: TurnState;
  transcript?: TranscriptState;
  threadId?: string;
}) {
  const derived = useMemo(
    () => deriveWorkingTurn(transcript, threadId, turn),
    [transcript, threadId, turn],
  );
  const heardAt = useTurnHeardAt(sessionId, turn.id);
  const waitingWorkspaceLabel = useTurnWaitingWorkspaceLabel(sessionId, turn.id);
  const progressLabel = useTurnProgressLabel(sessionId, turn.id);
  const hasOnlyPlaceholderStep =
    derived.steps.length === 0 ||
    (derived.steps.length === 1 && derived.steps[0]?.id === `${turn.id}:think`);
  const waitLabel = hasOnlyPlaceholderStep ? waitingWorkspaceLabel : null;
  const timing = useTurnTiming(sessionId, turn.id);
  const openChildThread = useLayoutStore((s) => s.openChildThread);
  const [subtasksOpen, setSubtasksOpen] = useState(false);
  const openSubtask = (childThreadId: string) => {
    setSubtasksOpen(false);
    openChildThread(sessionId, childThreadId);
  };
  return (
    <>
      <WorkingCard
        stage={derived.stage}
        status={waitLabel ? "waiting" : undefined}
        statusText={waitLabel ?? undefined}
        progressLabel={waitLabel ? null : progressLabel}
        startedAt={timing?.startedAtMs ?? turn.startedAt}
        lastActivityAt={Math.max(Date.parse(derived.lastActivityAt), heardAt ?? 0)}
        steps={waitLabel ? [] : derived.steps}
        details={derived.details}
        subtaskCount={derived.subtasks.length}
        onOpenSubtasks={() => setSubtasksOpen(true)}
        testId={`working-turn-${turn.id}`}
      />
      <TurnTimingLimits timing={timing} />
      <SubtasksSheet
        open={subtasksOpen}
        subtasks={derived.subtasks}
        startedAtById={derived.subtaskStartedAt}
        onSelect={openSubtask}
        onClose={() => setSubtasksOpen(false)}
      />
    </>
  );
}

function pathBasename(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, "");
  const sep = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  return sep === -1 ? trimmed : trimmed.slice(sep + 1);
}

function normalizeRootPath(path: string): string {
  const slashes = path.replaceAll("\\", "/").replace(/\/+$/, "");
  return slashes.startsWith("/private/") ? slashes.slice("/private".length) : slashes;
}

function toRelativeFilePath(filePath: string, root: string | undefined): string {
  const normalized = filePath.replaceAll("\\", "/");
  if (!root) return normalized;
  const normFile = normalized.startsWith("/private/")
    ? normalized.slice("/private".length)
    : normalized;
  const normRoot = normalizeRootPath(root);
  if (normFile === normRoot) return "";
  if (normRoot && normFile.startsWith(`${normRoot}/`)) {
    return normFile.slice(normRoot.length + 1);
  }
  return normalized.replace(/^\.\//, "");
}

function TurnFooter({
  row,
  sessionId,
}: {
  row: Extract<Row, { type: "turn-end" }>;
  sessionId: string;
}) {
  const { turn } = row;
  const { lang, t } = useI18n();
  const client = useClient();
  const session = useSession(sessionId);
  const cost = useTurnCostText(sessionId, turn.id);
  const [expanded, setExpanded] = useState(false);
  const [guardTarget, setGuardTarget] = useState<{ name: string; relPath: string } | null>(null);
  const changedPaths = row.changedFilePaths ?? [];
  const fileList = useQuery({
    queryKey: ["files", sessionId],
    queryFn: () => client.listFiles(sessionId),
    enabled: changedPaths.length > 0,
    staleTime: 30_000,
  });
  const fileRoot = fileList.data?.root;
  const serverExecByPath = useMemo(() => {
    const map = new Map<string, boolean>();
    for (const entry of fileList.data?.entries ?? []) {
      if (typeof entry.isExecutable === "boolean") {
        map.set(entry.path.replaceAll("\\", "/").replace(/^\.\//, ""), entry.isExecutable);
      }
    }
    return map;
  }, [fileList.data]);

  const parts: string[] = [];
  if (row.durationMs !== null && row.durationMs > 0)
    parts.push(t("thread.turn.worked", { duration: duration(row.durationMs, lang) }));
  if (row.filesChanged > 0)
    parts.push(
      t(row.filesChanged === 1 ? "thread.turn.fileChanged" : "thread.turn.filesChanged", {
        count: row.filesChanged,
      }),
    );
  if (session?.provider) parts.push(session.provider);
  if (cost) parts.push(cost);
  const unknownKind = turn.kind === "unknown" ? t("thread.turn.unknownKind") : null;
  if (unknownKind) parts.push(unknownKind);
  const unknownSuffix = unknownKind ? ` · ${unknownKind}` : "";
  const steps = row.steps ?? [];
  const toolCount = row.toolCount ?? 0;
  const stepCount = row.stepCount ?? steps.length;
  const isCompleted =
    !(row.cardErrorCode && row.cardErrorCode === turn.error?.code) &&
    turn.status !== "failed" &&
    turn.status !== "interrupted";
  const resolvedFiles = changedPaths.map((rawPath) => {
    const relPath = toRelativeFilePath(rawPath, fileRoot);
    const serverExec = serverExecByPath.get(relPath) ?? serverExecByPath.get(rawPath);
    return {
      rawPath,
      relPath,
      name: pathBasename(relPath || rawPath),
      exec: isExecutableFile(relPath || rawPath, serverExec),
    };
  });
  const hasExecutableFile = resolvedFiles.some((f) => f.exec);
  const openFile = (relPath: string) => {
    useLayoutStore.getState().openFileInPanel(sessionId, relPath);
  };

  if (isCompleted && (toolCount > 0 || changedPaths.length > 0)) {
    const rightParts: string[] = [];
    if (row.durationMs !== null && row.durationMs > 0) {
      rightParts.push(duration(row.durationMs, lang));
    }
    if (stepCount > 0) {
      rightParts.push(t("thread.turn.stepCount", { count: stepCount }));
    }
    if (row.filesChanged > 0) {
      rightParts.push(
        t(row.filesChanged === 1 ? "thread.turn.fileChanged" : "thread.turn.filesChanged", {
          count: row.filesChanged,
        }),
      );
    }
    if (session?.provider) rightParts.push(session.provider);
    if (cost) rightParts.push(cost);
    if (unknownKind) rightParts.push(unknownKind);
    const summaryLabel =
      toolCount > 0
        ? t("thread.turn.doneSummary", { count: toolCount })
        : t("details.status.completed");

    return (
      <div className="group space-y-2 py-1">
        <div className="flex items-center gap-2">
          <button
            type="button"
            data-part="run"
            data-state="done"
            data-testid="turn-summary-row"
            aria-expanded={steps.length > 0 ? expanded : undefined}
            disabled={steps.length === 0}
            onClick={() => setExpanded((prev) => !prev)}
            className="nara-focus-inset flex min-h-8 min-w-0 flex-1 items-center gap-2 rounded-[var(--r-md)] px-1.5 text-left text-[length:var(--t-2xs)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:cursor-default max-md:min-h-[var(--sz-control-lg)]"
          >
            <Check className="size-3.5 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
            <span className="min-w-0 truncate font-medium text-[var(--fg2)]">{summaryLabel}</span>
            {steps.length > 0 && (
              <ChevronRight
                aria-hidden="true"
                className={cn(
                  "size-3 shrink-0 text-[var(--fg4)] transition-transform duration-[var(--dur-1)]",
                  expanded && "rotate-90",
                )}
              />
            )}
            {rightParts.length > 0 && (
              <span className="ml-auto shrink-0 truncate tabular-nums text-[var(--fg4)]">
                {rightParts.join(" · ")}
              </span>
            )}
          </button>
          <ForkFromHere sessionId={sessionId} row={row} />
        </div>
        {expanded && steps.length > 0 && (
          <div
            data-testid="turn-summary-steps"
            className="ml-6 space-y-1 border-l border-[var(--line)] pl-3 text-[length:var(--t-2xs)] text-[var(--fg3)]"
          >
            {steps.map((step) => (
              <div key={step.id} className="flex items-center justify-between gap-2">
                <span className="min-w-0 truncate">{step.label}</span>
                {step.durationMs !== null && step.durationMs > 0 && (
                  <b className="shrink-0 font-medium text-[var(--fg2)] tabular-nums">
                    {duration(step.durationMs, lang)}
                  </b>
                )}
              </div>
            ))}
          </div>
        )}
        {resolvedFiles.length > 0 && (
          <div
            data-part="out"
            data-testid="turn-file-bundle"
            className="rounded-[var(--r-lg)] bg-[var(--card)] p-2 shadow-[var(--lift-1)]"
          >
            <div className="mb-1 flex items-center gap-1.5 px-2 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
              <Folder className="size-3.5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
              <span className="tabular-nums">
                {t(
                  resolvedFiles.length === 1
                    ? "thread.turn.fileChanged"
                    : "thread.turn.filesChanged",
                  { count: resolvedFiles.length },
                )}
              </span>
            </div>
            <div className="flex flex-col gap-0.5">
              {resolvedFiles.map(({ rawPath, relPath, name, exec }) => (
                <button
                  key={rawPath}
                  type="button"
                  data-testid="turn-bundle-file"
                  data-executable={exec ? "true" : "false"}
                  onClick={() => {
                    if (exec) setGuardTarget({ name, relPath });
                    else openFile(relPath);
                  }}
                  className="nara-row flex min-h-9 w-full items-center gap-2 rounded-[var(--r-md)] px-2 text-left text-[length:var(--t-ui)] text-[var(--fg)] max-md:min-h-[var(--sz-control-lg)]"
                >
                  {exec ? (
                    <ShieldAlert className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                  ) : (
                    <FileText className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                  )}
                  <span className="min-w-0 flex-1">
                    <b className="block truncate font-medium">{name}</b>
                    <small className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      {relPath}
                    </small>
                  </span>
                  {exec && (
                    <span className="shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-1.5 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      {t("thread.files.execBadge")}
                    </span>
                  )}
                </button>
              ))}
            </div>
            {hasExecutableFile && (
              <p
                data-testid="turn-bundle-exec-note"
                className="mt-1 px-2 text-[length:var(--t-2xs)] text-[var(--fg3)]"
              >
                {t("thread.files.execGuardNote")}
              </p>
            )}
          </div>
        )}
        <ExecutableFileAlert
          open={guardTarget !== null}
          fileName={guardTarget?.name ?? null}
          onClose={() => setGuardTarget(null)}
          onViewContent={guardTarget ? () => openFile(guardTarget.relPath) : undefined}
        />
      </div>
    );
  }

  return (
    <div className="group relative flex items-center gap-3 py-1 text-3xs text-muted-foreground/70">
      <div className="h-px flex-1 bg-border/70" />
      {row.cardErrorCode && row.cardErrorCode === turn.error?.code ? (
        <span>{parts.join(" · ")}</span>
      ) : turn.status === "failed" ? (
        <span className="flex items-center gap-1 text-status-failed">
          <OctagonX className="size-3" />
          {t(turn.kind === "compact" ? "thread.turn.compactFailed" : "thread.turn.failed")}
          {turn.error ? ` · ${turn.error.message}` : ""}
          {unknownSuffix}
        </span>
      ) : turn.status === "interrupted" ? (
        <span className="flex items-center gap-1">
          <CircleSlash className="size-3" /> {t("details.status.interrupted")}
          {unknownSuffix}
        </span>
      ) : (
        <span>{parts.join(" · ") || t("details.status.completed")}</span>
      )}
      <div className="h-px flex-1 bg-border/70" />
      <ForkFromHere sessionId={sessionId} row={row} />
    </div>
  );
}

function AccountUnavailableTurnFooter({
  row,
  sessionId,
}: {
  row: Extract<Row, { type: "turn-end" }>;
  sessionId: string;
}) {
  const code = isAccountBlockedCode(row.cardErrorCode) ? row.cardErrorCode : "account_unavailable";
  const showOwnCard = useChatAccountUnavailableForTurn(
    sessionId,
    row.latest ? row.turn.id : null,
    code,
  );
  return (
    <TurnFooter
      row={showOwnCard ? row : { ...row, cardErrorCode: undefined }}
      sessionId={sessionId}
    />
  );
}

/** Render one timeline row; `focusItemId` is the search hit it was opened for, if any. */
export function TimelineRowView({
  row,
  sessionId,
  focusItemId,
  showTimestamps = false,
  transcript,
  threadId,
  currentAssistant = false,
  dockedQuestionRequestId,
  closedQuestionRequestIds,
  hiddenDecisionBlockIds,
  hiddenDecisionBlocksByMessage,
  htmlArtifacts,
}: {
  row: Row;
  sessionId: string;
  focusItemId?: string;
  showTimestamps?: boolean;
  transcript?: TranscriptState;
  threadId?: string;
  currentAssistant?: boolean;
  dockedQuestionRequestId?: string | null;
  closedQuestionRequestIds?: ReadonlySet<string>;
  hiddenDecisionBlockIds?: ReadonlySet<string>;
  hiddenDecisionBlocksByMessage?: ReadonlyMap<string, ReadonlySet<string>>;
  htmlArtifacts?: readonly Artifact[];
}) {
  switch (row.type) {
    case "user":
      return <UserMessage item={row.item} timestamp={showTimestamps ? row.timestamp : undefined} />;
    case "assistant":
      return (
        <AssistantMessage
          item={row.item}
          streaming={row.streaming}
          timestamp={showTimestamps ? row.timestamp : undefined}
          sessionId={sessionId}
          threadId={threadId}
          current={currentAssistant}
          htmlArtifacts={htmlArtifacts}
          hiddenDecisionBlockIds={
            hiddenDecisionBlocksByMessage?.get(row.item.id) ?? hiddenDecisionBlockIds
          }
          menuTurnId={
            !transcript?.rootThreadId || transcript.rootThreadId === threadId
              ? row.turnId
              : undefined
          }
        />
      );
    case "work":
      return (
        <WorkGroup
          sessionId={sessionId}
          entries={row.entries}
          live={row.live}
          focusItemId={focusItemId}
        />
      );
    case "hook":
      return null;
    case "working":
      return (
        <Working
          sessionId={sessionId}
          turn={row.turn}
          transcript={transcript}
          threadId={threadId}
        />
      );
    case "turn-end":
      return isAccountBlockedCode(row.cardErrorCode) ? (
        <AccountUnavailableTurnFooter row={row} sessionId={sessionId} />
      ) : (
        <TurnFooter row={row} sessionId={sessionId} />
      );
    case "card": {
      const item = row.item;
      switch (item.kind) {
        case "approval_request": {
          const planText =
            item.action === "plan" ? findPlanBeforeApproval(transcript, item.id) : undefined;
          return <ApprovalCard item={item} sessionId={sessionId} plan={planText} />;
        }
        case "user_question":
          return (
            <QuestionCard
              item={item}
              sessionId={sessionId}
              docked={item.status === "in_progress" && dockedQuestionRequestId === item.requestId}
              closed={closedQuestionRequestIds?.has(item.requestId) ?? false}
            />
          );
        case "subagent": {
          const entry = transcript?.items[item.id];
          const parentTurn = entry ? transcript?.turns[entry.turnId] : undefined;
          const staleUnconfirmed =
            item.status === "in_progress" &&
            !item.unconfirmed &&
            Boolean(parentTurn && parentTurn.status !== "running");
          const displayItem = staleUnconfirmed ? { ...item, unconfirmed: true } : item;
          return <SubagentCard item={displayItem} sessionId={sessionId} />;
        }
        case "plan":
          return <PlanCard item={item} />;
        case "todo_list":
          return <TodoCard item={item} active={isTodoListActive(item, transcript)} />;
        case "notice": {
          const artifact = sharedArtifactOf(item);
          if (artifact) return <SharedArtifactCard item={item} artifact={artifact} />;
          const notices = noticeBatchOf(item);
          if (notices) return <NoticeBatchCard notices={notices} />;
          const checks = checkRunOf(item);
          if (checks) return <CheckRunCard item={item} data={checks} sessionId={sessionId} />;
          const completionCheck = completionCheckOf(item);
          if (completionCheck) {
            return <CompletionCheckCard item={item} data={completionCheck} sessionId={sessionId} />;
          }
          return <NoticeCard item={item} />;
        }
        case "error":
          return (
            <ErrorCard
              key={item.id}
              item={item}
              sessionId={sessionId}
              retryTurnId={row.retryTurnId}
            />
          );
        default:
          return null;
      }
    }
  }
}
