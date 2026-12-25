import {
  type RuntimeResponse,
  type Session,
  type WorkTask,
  type WorkTaskDetail,
  WorkTaskQuestion,
  type WorkTaskRequest,
  WorkTaskResult,
  WorkTaskSend,
} from "@codeden/contracts";
import { skipToken, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { type ReactNode, useId, useState } from "react";
import { toast } from "sonner";
import { Button, Textarea } from "@/components/ui/design-system";
import { ApiRequestError, useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { createOfflineApiError, isClientDisconnected } from "@/lib/offline-guard";
import { workTaskDetailKey, workTasksKey } from "@/lib/work-task-events";
import { useWorkBoard } from "@/lib/work-tasks";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
import { WorkPreview } from "./work-preview";
import { WorkStatusBadge } from "./work-status";

interface AnswerProps {
  request: WorkTaskRequest;
  busy: boolean;
  onAnswer: (response: RuntimeResponse) => void;
}

const choice = (id: string): RuntimeResponse => ({ kind: "answer", answers: { choice: [id] } });
const approve: RuntimeResponse = { kind: "approval", decision: "allow_once" };

function ReplyBox({
  label,
  busy,
  onSend,
  onCancel,
}: {
  label: string;
  busy: boolean;
  onSend: (text: string) => void;
  onCancel?: () => void;
}) {
  const { t } = useI18n();
  const id = useId();
  const [text, setText] = useState("");
  const value = text.trim();
  return (
    <form
      className="flex flex-col gap-2"
      onSubmit={(event) => {
        event.preventDefault();
        if (value && !busy) onSend(value);
      }}
    >
      <label htmlFor={id} className="text-2xs font-semibold text-fg3">
        {label}
      </label>
      <Textarea id={id} value={text} rows={2} onChange={(event) => setText(event.target.value)} />
      <div className="flex gap-2">
        <Button type="submit" size="sm" disabled={!value || busy}>
          {t("work.answerSend")}
        </Button>
        {onCancel ? (
          <Button type="button" size="sm" variant="ghost" onClick={onCancel}>
            {t("work.cancel")}
          </Button>
        ) : null}
      </div>
    </form>
  );
}

function Actions({
  busy,
  onRevise,
  children,
}: {
  busy: boolean;
  onRevise: (text: string) => void;
  children?: ReactNode;
}) {
  const { t } = useI18n();
  const [revising, setRevising] = useState(false);
  if (revising) {
    return (
      <ReplyBox
        label={t("work.reviseLabel")}
        busy={busy}
        onSend={onRevise}
        onCancel={() => setRevising(false)}
      />
    );
  }
  return (
    <div className="flex flex-wrap gap-2">
      {children}
      <Button size="sm" variant="ghost" onClick={() => setRevising(true)}>
        {t("work.revise")}
      </Button>
    </div>
  );
}

function ApprovalActions({
  busy,
  onAnswer,
  approveKey,
  denyKey,
}: Omit<AnswerProps, "request"> & { approveKey: MessageKey; denyKey: MessageKey }) {
  const { t } = useI18n();
  return (
    <Actions
      busy={busy}
      onRevise={(message) => onAnswer({ kind: "approval", decision: "deny", message })}
    >
      <Button size="sm" disabled={busy} onClick={() => onAnswer(approve)}>
        {t(approveKey)}
      </Button>
      <Button
        size="sm"
        variant="outline"
        disabled={busy}
        onClick={() => onAnswer({ kind: "approval", decision: "deny" })}
      >
        {t(denyKey)}
      </Button>
    </Actions>
  );
}

function ResultAnswer({
  content,
  request,
  busy,
  onAnswer,
}: AnswerProps & { content: WorkTaskResult }) {
  const { t } = useI18n();
  if (request.options.length > 0) {
    return (
      <>
        <ul className="grid gap-3 sm:grid-cols-2">
          {request.options.map((option, index) => {
            const shown =
              content.options?.find((entry) => entry.id === option.id) ?? content.options?.[index];
            const title = option.title ?? shown?.title ?? option.id;
            return (
              <li key={option.id} className="flex min-w-0 flex-col gap-2">
                <span className="text-2xs font-semibold text-fg2">{title}</span>
                {shown?.content ? (
                  <WorkPreview title={title} format={shown.format} content={shown.content} />
                ) : null}
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  onClick={() => onAnswer(choice(option.id))}
                >
                  {t("work.choose", { title })}
                </Button>
              </li>
            );
          })}
        </ul>
        <Actions
          busy={busy}
          onRevise={(text) => onAnswer({ kind: "answer", answers: { feedback: [text] } })}
        />
      </>
    );
  }
  return (
    <>
      {content.content ? (
        <WorkPreview
          title={request.title ?? t("work.answerNeeded")}
          format={content.format}
          content={content.content}
        />
      ) : null}
      <ApprovalActions
        busy={busy}
        onAnswer={onAnswer}
        approveKey="work.approve"
        denyKey="work.deny"
      />
    </>
  );
}

function QuestionAnswer({ request, busy, onAnswer }: AnswerProps) {
  const { t } = useI18n();
  const answer = (text: string) => onAnswer({ kind: "answer", answers: { answer: [text] } });
  return (
    <>
      {request.options.length > 0 ? (
        <div className="flex flex-wrap gap-2">
          {request.options.map((option) => (
            <Button
              key={option.id}
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => answer(option.title ?? option.id)}
            >
              {option.title ?? option.id}
            </Button>
          ))}
        </div>
      ) : null}
      <ReplyBox label={t("work.answerLabel")} busy={busy} onSend={answer} />
    </>
  );
}

function SendFacts({ content }: { content: WorkTaskSend }) {
  const { t } = useI18n();
  const facts = [
    [t("work.sendAccount"), content.accountLabel],
    [t("work.sendTo"), content.recipients?.join(", ")],
    [t("work.sendSubject"), content.subject],
  ].filter((fact): fact is [string, string] => Boolean(fact[1]));
  return (
    <>
      <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-2xs">
        {facts.map(([name, value]) => (
          <div key={name} className="contents">
            <dt className="text-fg3">{name}</dt>
            <dd className="min-w-0 break-words text-fg">{value}</dd>
          </div>
        ))}
      </dl>
      {content.body ? (
        <pre className="max-h-72 overflow-auto rounded-[var(--r-md)] border border-line bg-s2/50 p-3 font-[inherit] text-2xs whitespace-pre-wrap text-fg scroll-thin">
          {content.body}
        </pre>
      ) : null}
    </>
  );
}

function contextOf(type: string, content: unknown): string | null | undefined {
  if (type === "result") return WorkTaskResult.safeParse(content).data?.summary;
  if (type === "question") return WorkTaskQuestion.safeParse(content).data?.context;
  return null;
}

function RequestBody({ detail, ...props }: AnswerProps & { detail: WorkTaskDetail }) {
  const { t } = useI18n();
  const { request, busy, onAnswer } = props;
  const content = detail.request?.content;
  const failed = (
    <p role="alert" className="text-2xs text-failed">
      {t("work.detailError")}
    </p>
  );
  switch (request.type) {
    case "result": {
      const result = WorkTaskResult.safeParse(content);
      return result.success ? <ResultAnswer content={result.data} {...props} /> : failed;
    }
    case "question":
      return <QuestionAnswer {...props} />;
    case "send":
    case "send_check": {
      const send = WorkTaskSend.safeParse(content);
      if (request.type === "send" && (!send.success || !send.data.body)) return failed;
      return (
        <>
          {send.success ? <SendFacts content={send.data} /> : null}
          {request.type === "send" ? (
            <>
              <p className="text-2xs text-fg3">{t("work.sendWarning")}</p>
              <ApprovalActions
                busy={busy}
                onAnswer={onAnswer}
                approveKey="work.sendApprove"
                denyKey="work.sendDeny"
              />
            </>
          ) : (
            <div className="flex flex-wrap gap-2">
              <Button
                size="sm"
                variant="outline"
                disabled={busy}
                onClick={() => onAnswer(choice("sent"))}
              >
                {t("work.sent")}
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={busy}
                onClick={() => onAnswer(choice("not_sent"))}
              >
                {t("work.notSent")}
              </Button>
            </div>
          )}
        </>
      );
    }
    default:
      return <p className="text-2xs text-fg3">{t("work.reason.review")}</p>;
  }
}

function WorkRequestCard({
  ownerId,
  task,
  request,
}: {
  ownerId: string;
  task: WorkTask;
  request: WorkTaskRequest;
}) {
  const { lang, t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const locked = useConnectionStore((s) => draftsLocked(s) || s.hostMode !== "normal");
  const capabilities = useCapabilities();
  const available = isCapabilityAvailable(capabilities, "sessions.pm_work_tasks");
  const detail = useQuery({
    queryKey: [...workTaskDetailKey(ownerId, task.id), request.id],
    queryFn: available
      ? async () => {
          if (!client.workTasks) throw new Error("Work tasks are unavailable");
          const loaded = await client.workTasks.detail(ownerId, task.id);
          if (loaded.request?.id !== request.id) {
            void queryClient.invalidateQueries({ queryKey: workTasksKey(ownerId), exact: true });
          }
          return loaded;
        }
      : skipToken,
  });
  const answer = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: (response: RuntimeResponse) =>
      isClientDisconnected()
        ? Promise.reject(createOfflineApiError(lang))
        : client.respond(request.sessionId, request.id, response),
    onError: (error) =>
      toast.error(
        t(
          error instanceof ApiRequestError && error.status === 409
            ? "work.answerTaken"
            : "work.answerError",
        ),
        { description: error.message },
      ),
    onSettled: () => queryClient.invalidateQueries({ queryKey: workTasksKey(ownerId) }),
  });
  const matches = detail.data?.request?.id === request.id;
  const context = matches ? contextOf(request.type, detail.data?.request?.content) : null;
  const title = request.title ?? task.title;
  if (detail.data && !matches) return null;
  return (
    <section
      aria-label={`${t("work.answerNeeded")} · ${title}`}
      data-testid={`work-request-${task.id}`}
      data-request-type={request.type}
      className="flex flex-col gap-3 rounded-[var(--r-xl)] border border-line-2 bg-s1 p-4 text-sm text-fg shadow-[var(--lift-1)]"
    >
      <header className="flex items-start gap-3">
        <div className="min-w-0 flex-1">
          <h3 className="font-semibold break-words">{title}</h3>
          <p className="text-2xs text-fg3">{task.title}</p>
        </div>
        <WorkStatusBadge status="needs_review" />
      </header>
      {context ? <p className="whitespace-pre-wrap text-fg2">{context}</p> : null}
      {detail.isError ? (
        <div role="alert" className="flex items-center justify-between gap-2 text-2xs text-failed">
          <span>{t("work.detailError")}</span>
          <Button size="xs" variant="ghost" onClick={() => void detail.refetch()}>
            {t("work.retry")}
          </Button>
        </div>
      ) : null}
      {matches && detail.data ? (
        <RequestBody
          detail={detail.data}
          request={request}
          busy={answer.isPending || answer.isSuccess || locked}
          onAnswer={(response) => answer.mutate(response)}
        />
      ) : null}
    </section>
  );
}

export function WorkRequests({
  session,
  fallback = null,
}: {
  session: Session;
  fallback?: ReactNode;
}) {
  const { ownerId, board } = useWorkBoard(session);
  if (!ownerId || !board) return fallback;
  const open = board.tasks.flatMap((task) =>
    task.request && (session.id === ownerId || task.sessionId === session.id)
      ? [{ task, request: task.request }]
      : [],
  );
  if (open.length === 0) return fallback;
  return (
    <div className="mt-[var(--s3u)] flex flex-col gap-[var(--s3u)]" data-testid="work-requests">
      {open.map(({ task, request }) => (
        <WorkRequestCard key={request.id} ownerId={ownerId} task={task} request={request} />
      ))}
    </div>
  );
}
