import {
  CONTEXT_HANDOFF_NOTICE_CODE,
  type ItemOf,
  type LoginToolId,
  type ProviderAccountsListResponse,
  type SetupStatus,
  splitSender,
  UNKNOWN_ITEM_NOTICE,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  CheckCircle2,
  Circle,
  CircleDot,
  ClipboardList,
  Info,
  ListTodo,
  Loader2,
  OctagonX,
  RotateCcw,
} from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { InvisibleCharsWarning } from "@/components/common/invisible-chars-warning";
import {
  AccountUnavailableNotice,
  isAccountBlockedCode,
  reportAccountUnavailable,
  useChatAccountUnavailableForTurn,
} from "@/components/composer/account-unavailable";
import {
  ContextHandoffLine,
  hopToHandoffStep,
  parseContextHandoffNoticeData,
} from "@/components/thread/context-handoff-line";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { effectiveAccountDisplayName, providerAccountsKey } from "@/lib/api/provider-accounts-api";
import {
  createClientMessageId,
  shouldPreserveClientMessageIdOnError,
} from "@/lib/client-message-id";
import { copyWithFeedback } from "@/lib/copy";
import { useI18n } from "@/lib/i18n";
import { countInvisibleControlChars } from "@/lib/invisible-chars";
import {
  createOfflineApiError,
  isClientDisconnected,
  isDuplicateHostReauthError,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import {
  useCachedProviders,
  useProjectArchived,
  useSession,
  useSetupStatus,
  useSnapshotData,
} from "@/lib/queries";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { useSetupFixStore } from "@/stores/setup-fix";
import { useUiStore } from "@/stores/ui";
import { Markdown } from "../markdown";
import { isEmptyPlanBody } from "./plan-approval-card";
import { UsageLimitCard } from "./usage-limit-card";

export function PlanCard({ item }: { item: ItemOf<"plan"> }) {
  const { t } = useI18n();
  const [expanded, setExpanded] = useState(false);
  const empty = isEmptyPlanBody(item.text);
  const long = !empty && item.text.length > 700;
  const invisibleCount = empty ? 0 : countInvisibleControlChars([item.text]);
  return (
    <div
      data-testid={`plan-card-${item.id}`}
      className="overflow-hidden rounded-xl border border-border bg-card"
    >
      <div className="flex items-center gap-2 border-b border-border px-3.5 py-2">
        <ClipboardList className="size-4 text-primary" />
        <span className="text-2xs font-semibold tracking-wider text-muted-foreground uppercase">
          Plan
        </span>
        {!empty ? (
          <Button
            variant="ghost"
            size="xs"
            className="ml-auto text-muted-foreground"
            onClick={() => void copyWithFeedback(item.text, "Plan copied")}
          >
            {t("setup.copy")}
          </Button>
        ) : null}
      </div>
      {invisibleCount > 0 ? (
        <div className="px-4 pt-3">
          <InvisibleCharsWarning
            count={invisibleCount}
            testId="plan-card-invisible-chars-warning"
          />
        </div>
      ) : null}
      <div className={cn("relative px-4 py-3", long && !expanded && "max-h-64 overflow-hidden")}>
        {empty ? (
          <p
            data-testid="plan-card-empty-notice"
            className="text-2xs text-[var(--fg3,var(--muted-foreground))]"
          >
            계획 본문이 비어 있어요. 내용을 보완한 뒤 다시 확인하세요.
          </p>
        ) : (
          <Markdown streaming={item.status === "in_progress"} visualizeInvisibleChars>
            {item.text}
          </Markdown>
        )}
        {long && !expanded && (
          <div className="pointer-events-none absolute inset-x-0 bottom-0 h-20 bg-gradient-to-t from-card to-transparent" />
        )}
      </div>
      {long && (
        <button
          type="button"
          onClick={() => setExpanded((v) => !v)}
          className="w-full border-t border-border py-1.5 text-2xs text-muted-foreground hover:text-foreground"
        >
          {expanded ? "Collapse plan" : "Expand plan"}
        </button>
      )}
    </div>
  );
}

export function isTodoListActive(
  item: ItemOf<"todo_list">,
  transcript: TranscriptState | undefined,
): boolean {
  if (item.status === "failed" || item.status === "cancelled") return false;
  if (!transcript) return false;
  const entry = transcript.items[item.id];
  if (!entry) return false;
  return transcript.turns[entry.turnId]?.status === "running";
}

export function TodoRow({
  todo,
  active,
}: {
  todo: ItemOf<"todo_list">["todos"][number];
  active: boolean;
}) {
  const running = todo.status === "in_progress" && active;
  return (
    <li className="flex min-w-0 items-start gap-[var(--s2u)] text-[length:var(--t-ui)]">
      {todo.status === "completed" ? (
        <CheckCircle2
          data-todo-icon="completed"
          className="mt-[var(--s0_5u)] size-[var(--sz-icon-sm)] shrink-0 text-[var(--done,var(--status-done))]"
        />
      ) : running ? (
        <Loader2
          data-todo-icon="running"
          className="mt-[var(--s0_5u)] size-[var(--sz-icon-sm)] shrink-0 animate-spin text-[var(--running,var(--status-running))]"
        />
      ) : todo.status === "in_progress" ? (
        <CircleDot
          data-todo-icon="stopped"
          className="mt-[var(--s0_5u)] size-[var(--sz-icon-sm)] shrink-0 text-[var(--fg3,var(--muted-foreground))]"
        />
      ) : (
        <Circle
          data-todo-icon="pending"
          className="mt-[var(--s0_5u)] size-[var(--sz-icon-sm)] shrink-0 text-[var(--fg3,var(--muted-foreground))]/50"
        />
      )}
      <span
        className={cn(
          "min-w-0 flex-1 wrap-anywhere",
          todo.status === "completed" &&
            "text-[var(--fg3,var(--muted-foreground))] line-through decoration-[var(--fg3,var(--muted-foreground))]/40",
        )}
      >
        {todo.text}
      </span>
    </li>
  );
}

/** The agent's todo list with progress. */
export function TodoCard({
  item,
  active = false,
}: {
  item: ItemOf<"todo_list">;
  active?: boolean;
}) {
  const done = item.todos.filter((t) => t.status === "completed").length;
  const pct = item.todos.length ? (done / item.todos.length) * 100 : 0;
  return (
    <div className="rounded-xl border border-border bg-card px-3.5 py-3">
      <div className="mb-2.5 flex items-center gap-2">
        <ListTodo className="size-4 text-muted-foreground" />
        <span className="text-[length:var(--t-ui)] font-medium">Todos</span>
        <span className="ml-auto text-2xs text-muted-foreground tabular-nums">
          {done}/{item.todos.length} done
        </span>
      </div>
      <div className="mb-2.5 h-1 overflow-hidden rounded-full bg-muted">
        <div
          className="h-full rounded-full bg-status-done transition-[width] duration-500"
          style={{ width: `${pct}%` }}
        />
      </div>
      <ul className="space-y-[var(--s1u)]">
        {item.todos.map((t, i) => (
          <TodoRow key={t.id ?? i} todo={t} active={active} />
        ))}
      </ul>
    </div>
  );
}

function unknownKindOf({ data }: ItemOf<"notice">) {
  return data && typeof data === "object" && "kind" in data && typeof data.kind === "string"
    ? data.kind
    : null;
}

const FULL_TEXT_NOTICES = new Set([
  "continued_after_restart",
  "inline_media_omitted",
  "not_continued_after_restart",
  "team_result_missing",
  "waiting_to_continue_after_restart",
]);

/** Typed notices render as slim, quiet rows. */
export function NoticeCard({ item }: { item: ItemOf<"notice"> }) {
  const { t } = useI18n();
  const providers = useCachedProviders();
  if (item.code === CONTEXT_HANDOFF_NOTICE_CODE) {
    const parsedHandoff = parseContextHandoffNoticeData(item);
    if (parsedHandoff) {
      return (
        <ContextHandoffLine
          sources={parsedHandoff.sources.map((hop) => hopToHandoffStep(hop, providers))}
          target={hopToHandoffStep(parsedHandoff.target, providers)}
        />
      );
    }
  }
  const unknown = item.code === UNKNOWN_ITEM_NOTICE ? unknownKindOf(item) : null;
  const code = unknown ?? item.code;
  const warn = item.level === "warning";
  const fullText = FULL_TEXT_NOTICES.has(item.code ?? "");
  const Icon = warn ? AlertTriangle : Info;
  return (
    <div
      data-notice-code={item.code ?? undefined}
      className={cn(
        "flex gap-2 rounded-lg border px-3 py-1.5 text-2xs",
        fullText ? "items-start" : "items-center",
        warn
          ? "border-status-waiting/25 bg-status-waiting/[0.06] text-status-waiting"
          : "border-border/70 bg-muted/30 text-muted-foreground",
      )}
    >
      <Icon className={cn("size-3.5 shrink-0", fullText && "mt-0.5")} />
      <span className={cn("min-w-0", fullText ? "break-keep whitespace-pre-wrap" : "truncate")}>
        {unknown ? t("thread.item.unknown") : item.message}
      </span>
      {code && !fullText && (
        <span className="ml-auto shrink-0 font-mono text-3xs opacity-60">{code}</span>
      )}
    </div>
  );
}

type ErrorCardProps = {
  item: ItemOf<"error">;
  sessionId: string;
  retryTurnId?: string | null;
};

function AuthenticationCard({ sessionId, item, retryTurnId }: ErrorCardProps) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t, lang } = useI18n();
  const session = useSession(sessionId);
  const tool = session?.provider;
  const accountId = session?.accountId;
  const archived = useProjectArchived(session?.projectId);
  const offline = useConnectionStore((state) => state.disconnected);
  const { data } = useSetupStatus();
  const openFix = useSetupFixStore((s) => s.open);
  const check = data?.checks.find((c) => c.id === tool);
  const descriptor = useSnapshotData((s) => s.providers?.find((p) => p.id === tool), undefined);
  const [verifiedSession, setVerifiedSession] = useState<typeof session>();
  const attempt = useRef(0);
  const active = Boolean(session && retryTurnId && !archived && !session.archivedAt);
  const verified =
    verifiedSession &&
    verifiedSession.provider === session?.provider &&
    verifiedSession.accountId === accountId &&
    verifiedSession.projectId === session.projectId &&
    verifiedSession.role === session.role &&
    (accountId != null || (check?.state === "ok" && check.loggedIn === true));
  const loginCommand = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: (id: LoginToolId) => client.loginCommand(id),
    onError: (e) => toast.error(t("setup.loginCommandError"), { description: e.message }),
  });
  const signIn = () => {
    if (!tool || accountId != null || isClientDisconnected()) return;
    const token = ++attempt.current;
    setVerifiedSession(undefined);
    const onRechecked = (status: SetupStatus) => {
      if (token !== attempt.current) return;
      const result = status.checks.find((entry) => entry.id === tool);
      if (result?.state === "ok" && result.loggedIn) setVerifiedSession(session);
    };
    if (check?.fix?.kind === "login") openFix(check, onRechecked);
    else
      loginCommand.mutate(tool, {
        onSuccess: (res) => {
          if (token === attempt.current && res.tool === tool)
            openFix(
              { label: check?.label ?? res.tool, fix: { kind: "login", command: res.command } },
              onRechecked,
            );
        },
      });
  };
  const accountCheck = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: async (id: string) => {
      if (isClientDisconnected()) throw createOfflineApiError(lang);
      const { account, status } = await client.providerAccounts.probe(id, { refresh: "manual" });
      if (
        account.id !== id ||
        status.accountId !== id ||
        account.providerKind !== session?.provider ||
        !account.enabled ||
        account.archivedAt ||
        status.authState !== "ready"
      )
        throw new Error(t("authRetry.account"));
    },
    onError: (e) => toast.error(t("setup.recheckError"), { description: e.message }),
  });
  const sending = useRef(false);
  const retryClientMessageIdRef = useRef<string | null>(null);
  const retry = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: async () => {
      if (isClientDisconnected()) throw createOfflineApiError(lang);
      if (!verifiedSession) throw new Error(t("authRetry.changed"));
      const [snapshot, workspace] = await Promise.all([
        client.getSessionSnapshot(sessionId, { turns: 1, countEarlier: false }),
        verifiedSession.projectId ? client.getSnapshot() : undefined,
      ]);
      const target = snapshot.session;
      const turn = snapshot.turns.findLast((entry) => entry.threadId === target.rootThreadId);
      if (
        turn?.status !== "failed" ||
        turn.id !== retryTurnId ||
        turn.error?.code !== "auth_required" ||
        target.archivedAt ||
        target.id !== sessionId ||
        target.provider !== verifiedSession.provider ||
        target.projectId !== verifiedSession.projectId ||
        target.role !== verifiedSession.role ||
        (target.accountId ?? null) !== (verifiedSession.accountId ?? null) ||
        (target.projectId &&
          !workspace?.projects.some((p) => p.id === target.projectId && !p.archivedAt))
      )
        throw new Error(t("authRetry.changed"));
      const inputs = snapshot.items.filter(
        (entry) => entry.turnId === turn.id && entry.item.kind === "user_message",
      );
      const message = inputs[0]?.item;
      if (inputs.length !== 1 || message?.kind !== "user_message")
        throw new Error(t("authRetry.changed"));
      const { text, attachments, from, relayedForUser, checksRound } = message.input;
      if (splitSender(text, from).from !== "user" || relayedForUser || checksRound !== undefined)
        throw new Error(t("authRetry.changed"));
      if (isClientDisconnected()) throw createOfflineApiError(lang);
      const clientMessageId = retryClientMessageIdRef.current ?? createClientMessageId();
      retryClientMessageIdRef.current = clientMessageId;
      await client.sendMessage(sessionId, { text, attachments }, "send", { clientMessageId });
    },
    onSuccess: () => {
      retryClientMessageIdRef.current = null;
      useUiStore.getState().setAccountBlocked(sessionId, undefined);
    },
    onError: (error) => {
      sending.current = false;
      if (!shouldPreserveClientMessageIdOnError(error)) {
        retryClientMessageIdRef.current = null;
      }
      if (
        reportAccountUnavailable(queryClient, sessionId, verifiedSession?.accountId ?? null, error)
      )
        return;
      if (isDuplicateHostReauthError(error)) return;
      toast.error(t("role.sendError"), { description: error.message });
    },
  });
  const resend = () => {
    if (!verified || !retryTurnId || sending.current) return;
    sending.current = true;
    retry.mutate();
  };
  const baseProvider =
    descriptor?.displayName || check?.label || session?.provider || t("authRetry.provider");
  const cachedAccounts =
    queryClient.getQueryData<ProviderAccountsListResponse>(providerAccountsKey)?.accounts;
  const matchedAccount =
    accountId != null ? cachedAccounts?.find((entry) => entry.account.id === accountId) : undefined;
  const accountDisplayName = matchedAccount
    ? effectiveAccountDisplayName(
        matchedAccount,
        (cachedAccounts ?? []).filter(
          (entry) => entry.account.providerKind === matchedAccount.account.providerKind,
        ),
      )
    : null;
  const provider = accountDisplayName ? `${baseProvider} · ${accountDisplayName}` : baseProvider;
  const scopedLogin = active && accountId != null && !verified;
  const noLogin =
    accountId == null &&
    !verified &&
    descriptor?.loginCommand !== undefined &&
    !descriptor.loginCommand;
  return (
    <div role="status" className="auth-recovery">
      <span>
        <svg
          aria-hidden="true"
          width={verified ? 18 : 17}
          height={verified ? 18 : 17}
          viewBox="0 0 24 24"
          stroke="currentColor"
          strokeWidth="1.8"
          strokeLinecap="round"
          strokeLinejoin="round"
          fill="none"
        >
          <path
            d={
              verified ? "M5 12l5 5 9-11" : "M12 2l8 3v6c0 5-4 9-8 11-4-2-8-6-8-11V5Z M8 12l3 3 5-6"
            }
          />
        </svg>
      </span>
      <div className="min-w-0">
        <strong>{verified ? t("authRetry.ready") : t("authRetry.expired", { provider })}</strong>
        {active && (
          <p>
            {retry.isSuccess
              ? t("authRetry.sent")
              : verified
                ? t("authRetry.unsent")
                : noLogin
                  ? t("authRetry.noLogin", { provider: baseProvider })
                  : t("authRetry.hint")}
          </p>
        )}
        {!verified && (
          <details>
            <summary>{t("authRetry.details")}</summary>
            <div className="break-words whitespace-pre-wrap">{item.error.message}</div>
            {item.error.detail && item.error.detail !== item.error.message && (
              <div className="break-words whitespace-pre-wrap">{item.error.detail}</div>
            )}
          </details>
        )}
        {scopedLogin && (
          <div className="flex flex-wrap gap-2">
            <Button asChild>
              <a href="/settings/providers" target="_blank" rel="noreferrer">
                {t("authRetry.login")}
              </a>
            </Button>
            <Button
              variant="outline"
              disabled={offline || accountCheck.isPending}
              onClick={() =>
                accountCheck.mutate(accountId, { onSuccess: () => setVerifiedSession(session) })
              }
            >
              {t("setup.recheck")}
            </Button>
          </div>
        )}
        {active && !scopedLogin && !noLogin && (tool || verified) && !retry.isSuccess && (
          <Button
            type="button"
            className="h-auto min-h-10 rounded-[var(--r-button)] px-4 py-2.5 text-sm leading-[1.6] font-[650] tracking-normal pointer-coarse:min-h-11"
            disabled={offline || loginCommand.isPending || retry.isPending}
            onClick={verified ? resend : signIn}
          >
            {verified ? t("authRetry.retry") : t("authRetry.login")}
          </Button>
        )}
      </div>
    </div>
  );
}

function InlineMediaBudgetErrorCard({ item }: { item: ItemOf<"error"> }) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  return (
    <div
      role="alert"
      data-testid="inline-media-budget-error"
      data-error-code="inline_media_budget_exceeded"
      data-retryable="false"
      className="rounded-xl border border-status-failed/30 bg-status-failed/[0.06] px-3.5 py-3"
    >
      <div className="flex items-start gap-2.5">
        <OctagonX className="mt-0.5 size-4 shrink-0 text-status-failed" />
        <div className="min-w-0 flex-1 space-y-1.5">
          <div className="flex flex-wrap items-center gap-2">
            <p className="text-[length:var(--t-ui)] font-medium text-foreground">
              {isKo
                ? "대화 그림 용량이 한도를 넘어 이어갈 수 없어요"
                : "Included media size exceeded the conversation limit"}
            </p>
            <span className="rounded-[var(--r-sm)] bg-[var(--s2)] px-1.5 py-0.5 text-3xs text-muted-foreground">
              {isKo ? "다시 시도 불가" : "Cannot retry"}
            </span>
          </div>
          <p className="break-keep text-2xs whitespace-pre-wrap text-foreground/90">
            {isKo
              ? item.error.message
              : "This turn cannot be retried automatically. Original images and conversation history remain intact. Send your next message to continue in a new conversation with text history only."}
          </p>
          {item.error.detail && item.error.detail !== item.error.message && (
            <pre className="mt-1.5 font-mono text-2xs whitespace-pre-wrap text-muted-foreground">
              {item.error.detail}
            </pre>
          )}
        </div>
      </div>
    </div>
  );
}

function PlainErrorCard({
  item,
  pending,
  onRetry,
}: {
  item: ItemOf<"error">;
  pending: boolean;
  onRetry: () => void;
}) {
  const { t } = useI18n();
  return (
    <div className="rounded-xl border border-status-failed/30 bg-status-failed/[0.06] px-3.5 py-3">
      <div className="flex items-start gap-2.5">
        <OctagonX className="mt-0.5 size-4 shrink-0 text-status-failed" />
        <div className="min-w-0 flex-1">
          <p className="text-[length:var(--t-ui)] font-medium text-foreground">
            {item.error.message}
          </p>
          {item.error.detail && (
            <pre className="mt-1.5 font-mono text-2xs whitespace-pre-wrap text-muted-foreground">
              {item.error.detail}
            </pre>
          )}
        </div>
        {item.error.retryable && (
          <Button size="xs" variant="outline" onClick={onRetry} disabled={pending}>
            <RotateCcw /> {t("update.retry")}
          </Button>
        )}
      </div>
    </div>
  );
}

function AccountUnavailableCard({
  item,
  sessionId,
  retryTurnId,
  pending,
  onRetry,
}: {
  item: ItemOf<"error">;
  sessionId: string;
  retryTurnId: string;
  pending: boolean;
  onRetry: () => void;
}) {
  const code = isAccountBlockedCode(item.error.code) ? item.error.code : "account_unavailable";
  const unavailable = useChatAccountUnavailableForTurn(sessionId, retryTurnId, code);
  if (!unavailable) {
    return <PlainErrorCard item={item} pending={pending} onRetry={onRetry} />;
  }
  return (
    <div className="rounded-xl border border-status-failed/30 bg-status-failed/[0.06]">
      <AccountUnavailableNotice sessionId={sessionId} code={code} />
    </div>
  );
}

/** Inline error with a retry when the provider says it may succeed. */
export function ErrorCard({ item, sessionId, retryTurnId }: ErrorCardProps) {
  const client = useClient();
  const queryClient = useQueryClient();
  const session = useSession(sessionId);
  const { lang, t } = useI18n();
  const retryInFlightRef = useRef(false);
  const retryClientMessageIdRef = useRef<{ sessionId: string; id: string } | null>(null);
  const retry = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: (clientMessageId: string) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.sendMessage(sessionId, { text: "Please retry the last step." }, "send", {
        clientMessageId,
      });
    },
    onSuccess: () => {
      retryClientMessageIdRef.current = null;
      useUiStore.getState().setAccountBlocked(sessionId, undefined);
    },
    onError: (e, clientMessageId) => {
      if (shouldPreserveClientMessageIdOnError(e)) {
        retryClientMessageIdRef.current = { sessionId, id: clientMessageId };
      } else {
        retryClientMessageIdRef.current = null;
      }
      if (reportAccountUnavailable(queryClient, sessionId, session?.accountId ?? null, e)) return;
      if (isDuplicateHostReauthError(e)) return;
      toast.error(t("role.sendError"), { description: e.message });
    },
    onSettled: () => {
      retryInFlightRef.current = false;
    },
  });
  const handleRetry = () => {
    if (retryInFlightRef.current || retry.isPending) return;
    if (isClientDisconnected()) {
      if (!isDuplicateHostReauthError()) {
        toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
      }
      return;
    }
    const existing = retryClientMessageIdRef.current;
    const clientMessageId =
      existing?.sessionId === sessionId ? existing.id : createClientMessageId();
    retryClientMessageIdRef.current = null;
    retryInFlightRef.current = true;
    retry.mutate(clientMessageId);
  };
  if (item.error.code === "auth_required") {
    return (
      <AuthenticationCard
        key={`${sessionId}:${retryTurnId}`}
        item={item}
        sessionId={sessionId}
        retryTurnId={retryTurnId}
      />
    );
  }
  if (isAccountBlockedCode(item.error.code) && retryTurnId) {
    return (
      <AccountUnavailableCard
        item={item}
        sessionId={sessionId}
        retryTurnId={retryTurnId}
        pending={retry.isPending}
        onRetry={handleRetry}
      />
    );
  }
  if (item.error.code === "usage_limit_reached") {
    return (
      <UsageLimitCard
        item={item}
        sessionId={sessionId}
        latestTurnId={retryTurnId}
        retry={{ pending: retry.isPending, run: handleRetry }}
      />
    );
  }
  if (item.error.code === "inline_media_budget_exceeded") {
    return <InlineMediaBudgetErrorCard item={item} />;
  }
  return <PlainErrorCard item={item} pending={retry.isPending} onRetry={handleRetry} />;
}
