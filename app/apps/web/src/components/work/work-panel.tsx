import {
  type GitHubIssueRef,
  type GitHubPrRef,
  isSideChatSession,
  type Session,
  type WorkTask,
  type WorkTaskBoard,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { Check, ChevronDown, ChevronRight, CircleDot, FileDiff, ListTodo } from "lucide-react";
import { type ReactNode, useState } from "react";
import { EmptyState, PrBadge, ProviderMark } from "@/components/common/bits";
import { useNow } from "@/components/factory-view/hooks";
import { ChecksBadge } from "@/components/github/github-bits";
import { BrandLogo } from "@/components/ui/brand-logo";
import { Button } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { useProject, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import {
  completionLabel,
  elapsedLabel,
  liveSummary,
  taskForSession,
  taskLine,
  tasksInGroup,
  useUnreadAnswers,
  type WorkBoardView,
} from "@/lib/work-tasks";
import { useLayoutStore } from "@/stores/layout";
import { startDraft } from "./start-draft";
import { PmChatLink, WorkSessionLink } from "./work-link";
import { WorkStatusDot } from "./work-status";

const ROW =
  "flex w-full min-w-0 items-center gap-2.5 rounded-[var(--r-md)] px-2.5 py-2 text-left text-[length:var(--t-ui)] text-fg";
const ROW_LINK = `${ROW} transition-colors hover:bg-s2 pointer-coarse:min-h-[var(--sz-control-lg)]`;

function RowText({ title, children }: { title: string; children: ReactNode }) {
  return (
    <span className="flex min-w-0 flex-1 flex-col">
      <span className="truncate font-medium">{title}</span>
      <span className="truncate text-2xs text-fg3">{children}</span>
    </span>
  );
}

function TaskRow({ task, active, now }: { task: WorkTask; active: boolean; now: number }) {
  const { t } = useI18n();
  const status = t(`work.status.${task.status}`);
  const line = taskLine(task, t);
  const flagged =
    task.status === "needs_review" || task.status === "paused" || task.status === "failed";
  const elapsed = elapsedLabel(task, now, t);
  const todo = task.status === "running" && task.todo ? task.todo : null;
  const body = (
    <>
      <span className="relative flex size-6 shrink-0 items-center justify-center">
        {task.provider ? (
          <ProviderMark provider={task.provider} />
        ) : (
          <ListTodo className="size-4" />
        )}
        <WorkStatusDot status={task.status} className="absolute right-0 bottom-0" />
      </span>
      <RowText title={task.title}>
        {flagged ? <strong className="font-semibold text-fg2">{status} · </strong> : null}
        {line}
      </RowText>
      <span className="flex shrink-0 flex-col items-end text-2xs text-fg3 tabular-nums">
        {todo ? (
          <span className="font-semibold text-fg2">
            {todo.done}/{todo.total}
          </span>
        ) : null}
        {elapsed ? <span>{elapsed}</span> : null}
      </span>
    </>
  );
  const label = [task.title, status, line].join(" · ");
  if (!task.sessionId) {
    return (
      <div className={ROW} data-testid={`work-task-${task.id}`} data-status={task.status}>
        {body}
      </div>
    );
  }
  return (
    <WorkSessionLink
      sessionId={task.sessionId}
      aria-label={label}
      data-testid={`work-task-${task.id}`}
      className={cn(ROW_LINK, active && "bg-s2 shadow-[inset_0_0_0_1px_var(--line)]")}
    >
      {body}
    </WorkSessionLink>
  );
}

function TaskList({
  tasks,
  sessionId,
  now,
}: {
  tasks: readonly WorkTask[];
  sessionId: string;
  now: number;
}) {
  return (
    <ul className="flex flex-col gap-0.5">
      {tasks.map((task) => (
        <li key={task.id}>
          <TaskRow task={task} active={task.sessionId === sessionId} now={now} />
        </li>
      ))}
    </ul>
  );
}

function GroupTitle({ children }: { children: ReactNode }) {
  return <h4 className="px-2.5 pt-3 pb-1 text-2xs font-semibold text-fg3">{children}</h4>;
}

interface LinkedRef {
  key: string;
  from: Session;
  issue?: GitHubIssueRef;
  pr?: GitHubPrRef;
}

function linkedRefs(sessions: readonly Session[]): LinkedRef[] {
  const refs = new Map<string, LinkedRef>();
  for (const session of sessions) {
    const { issue, pr } = session;
    if (issue && !refs.has(issue.url)) {
      refs.set(issue.url, { key: issue.url, from: session, issue });
    }
    if (pr && !refs.has(pr.url)) refs.set(pr.url, { key: pr.url, from: session, pr });
  }
  return [...refs.values()].sort((a, b) => Number(Boolean(b.pr)) - Number(Boolean(a.pr)));
}

function PrChecks({ session }: { session: Session }) {
  const client = useClient();
  const project = useProject(session.projectId);
  const { data } = useQuery({
    queryKey: ["github", "session", session.id],
    queryFn: () => client.github.session(session.id),
    enabled: project?.kind === "github" && session.role === "agent",
    refetchInterval: 30_000,
  });
  return data?.pr ? <ChecksBadge checks={data.pr.checks} withCount={false} /> : null;
}

function LinkedWork({ sessions }: { sessions: readonly Session[] }) {
  const { t } = useI18n();
  const refs = linkedRefs(sessions);
  if (refs.length === 0) return null;
  return (
    <section data-testid="work-links">
      <GroupTitle>{t("work.links")}</GroupTitle>
      <ul className="flex flex-col gap-0.5">
        {refs.map(({ key, from, issue, pr }) => {
          const target = pr ?? issue;
          if (!target) return null;
          const name = pr
            ? t("work.pr", { number: pr.number })
            : t("work.issue", { number: target.number });
          return (
            <li key={key}>
              <button
                type="button"
                className={ROW_LINK}
                onClick={() => platform.openExternal(target.url)}
              >
                {pr ? (
                  <PrBadge pr={pr} />
                ) : (
                  <span className="flex size-6 shrink-0 items-center justify-center">
                    <CircleDot className="size-4 text-done" aria-hidden="true" />
                  </span>
                )}
                <RowText title={target.title ?? name}>
                  {name} · {t("work.linkFrom", { title: from.title ?? from.purpose })}
                </RowText>
                {pr ? <PrChecks session={from} /> : null}
              </button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

function ViewedTask({ task }: { task: WorkTask }) {
  const { t } = useI18n();
  const todo = task.todo && task.todo.total > 0 ? task.todo : null;
  const files = task.changedFiles ?? 0;
  return (
    <section
      className="flex flex-col gap-2 border-t border-line px-2.5 pt-3"
      data-testid="work-viewed"
    >
      {todo ? (
        <div>
          <h4 className="text-2xs font-semibold text-fg3">
            {t("work.todo", { done: todo.done, total: todo.total })}
          </h4>
          <progress
            className="mt-1 h-1.5 w-full accent-[var(--running)]"
            max={todo.total}
            value={Math.min(todo.done, todo.total)}
            aria-label={t("work.todo", { done: todo.done, total: todo.total })}
          />
        </div>
      ) : null}
      {files > 0 ? (
        <p className="flex items-center gap-1.5 text-2xs text-fg2">
          <FileDiff className="size-3.5 text-fg3" aria-hidden="true" />
          {t("work.changedFiles", { count: files })}
        </p>
      ) : null}
      <p className="text-2xs text-fg3">{completionLabel(task.completion, t)}</p>
    </section>
  );
}

function NoTasks({ ownerId }: { ownerId: string }) {
  const { t } = useI18n();
  const leave = useLayoutStore((s) => s.leaveForWorkSession);
  return (
    <EmptyState
      icon={<ListTodo />}
      title={t("work.emptyTitle")}
      action={
        <Button
          size="sm"
          variant="outline"
          onClick={() => {
            leave();
            startDraft(ownerId, t("work.splitStart"));
          }}
        >
          {t("work.askToSplit")}
        </Button>
      }
    >
      {t("work.emptyBody")}
    </EmptyState>
  );
}

function BoardTasks({ board, sessionId }: { board: WorkTaskBoard; sessionId: string }) {
  const { t } = useI18n();
  const now = useNow();
  const [finishedOpen, setFinishedOpen] = useState<boolean | null>(null);
  const viewingPm = sessionId === board.sessionId;
  const unread = useUnreadAnswers(board, viewingPm);
  const live = tasksInGroup(board.tasks, "live");
  const waiting = tasksInGroup(board.tasks, "waiting");
  const finished = tasksInGroup(board.tasks, "finished");
  const viewed = viewingPm ? undefined : taskForSession(board, sessionId);
  const showFinished = finishedOpen ?? viewed?.status === "done";
  return (
    <>
      <header className="px-2.5 pb-2">
        <h3 className="text-[length:var(--t-body)] font-semibold text-fg">{t("work.title")}</h3>
        <p className="text-2xs text-fg3" data-testid="work-summary">
          {liveSummary(board.tasks, t)}
        </p>
      </header>
      <PmChatLink
        projectId={board.projectId}
        ownerId={board.sessionId}
        data-testid="work-pm-chat"
        className={cn(ROW_LINK, viewingPm && "bg-s2 shadow-[inset_0_0_0_1px_var(--line)]")}
      >
        <span className="flex size-6 shrink-0 items-center justify-center">
          <BrandLogo size={20} />
        </span>
        <RowText title={t("work.pmChat")}>{t(unread > 0 ? "work.pmNew" : "work.pmIdle")}</RowText>
        {unread > 0 ? (
          <span
            role="status"
            aria-label={t("work.newAnswers", { count: unread })}
            data-testid="work-unread"
            className="flex h-5 min-w-5 shrink-0 items-center justify-center rounded-full bg-action px-1.5 text-2xs font-semibold text-action-ink tabular-nums"
          >
            {unread > 99 ? "99+" : unread}
          </span>
        ) : null}
      </PmChatLink>
      <TaskList tasks={live} sessionId={sessionId} now={now} />
      {waiting.length > 0 ? (
        <section>
          <GroupTitle>{t("work.waitingGroup", { count: waiting.length })}</GroupTitle>
          <TaskList tasks={waiting} sessionId={sessionId} now={now} />
        </section>
      ) : null}
      {finished.length > 0 ? (
        <section className="pt-2">
          <button
            type="button"
            className={cn(ROW_LINK, "text-fg2")}
            aria-expanded={showFinished}
            onClick={() => setFinishedOpen(!showFinished)}
          >
            <Check className="size-4 shrink-0 text-done" aria-hidden="true" />
            <span className="flex-1">{t("work.finishedGroup", { count: finished.length })}</span>
            {showFinished ? (
              <ChevronDown className="size-4 text-fg3" aria-hidden="true" />
            ) : (
              <ChevronRight className="size-4 text-fg3" aria-hidden="true" />
            )}
          </button>
          {showFinished ? <TaskList tasks={finished} sessionId={sessionId} now={now} /> : null}
        </section>
      ) : null}
      {viewed ? <ViewedTask task={viewed} /> : null}
    </>
  );
}

const NO_SESSIONS: Session[] = [];

export function WorkPanel({ work, sessionId }: { work: WorkBoardView; sessionId: string }) {
  const { t } = useI18n();
  const { ownerId, board } = work;
  const sessions = useSnapshotData((s) => s.sessions, NO_SESSIONS);
  const related = sessions.filter((s) =>
    sessionId === ownerId
      ? s.id === ownerId || (s.parentSessionId === ownerId && !isSideChatSession(s))
      : s.id === sessionId,
  );
  if (!ownerId) return null;
  return (
    <section
      aria-label={t("work.panelLabel")}
      data-testid="work-panel"
      className="flex h-full min-h-0 flex-col gap-1 overflow-y-auto px-2 py-3 scroll-thin"
    >
      {work.failed ? (
        <div
          role="alert"
          className="flex items-center justify-between gap-2 px-2.5 py-1 text-2xs text-failed"
        >
          <span>{t("work.loadError")}</span>
          <Button size="xs" variant="ghost" onClick={work.reload}>
            {t("work.retry")}
          </Button>
        </div>
      ) : null}
      {board && board.tasks.length > 0 ? (
        <BoardTasks board={board} sessionId={sessionId} />
      ) : board ? (
        <NoTasks ownerId={ownerId} />
      ) : null}
      <LinkedWork sessions={related} />
    </section>
  );
}
