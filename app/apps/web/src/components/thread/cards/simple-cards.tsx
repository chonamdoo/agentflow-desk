import { type ItemOf, LoginToolId, type SetupStatus } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import {
  AlertTriangle,
  CheckCircle2,
  Circle,
  ClipboardList,
  Info,
  ListTodo,
  Loader2,
  OctagonX,
  RotateCcw,
  ShieldAlert,
} from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { copyWithFeedback } from "@/lib/copy";
import { useI18n } from "@/lib/i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import { useSession, useSetupStatus } from "@/lib/queries";
import { byStart } from "@/lib/transcript/reducer";
import { cn } from "@/lib/utils";
import { useSetupFixStore } from "@/stores/setup-fix";
import { Markdown } from "../markdown";

/** A proposed plan, clipped when long, with copy and expand. */
export function PlanCard({ item }: { item: ItemOf<"plan"> }) {
  const [expanded, setExpanded] = useState(false);
  const long = item.text.length > 700;
  return (
    <div className="overflow-hidden rounded-xl border border-border bg-card">
      <div className="flex items-center gap-2 border-b border-border px-3.5 py-2">
        <ClipboardList className="size-4 text-primary" />
        <span className="text-2xs font-semibold tracking-wider text-muted-foreground uppercase">
          Plan
        </span>
        <Button
          variant="ghost"
          size="xs"
          className="ml-auto text-muted-foreground"
          onClick={() => void copyWithFeedback(item.text, "Plan copied")}
        >
          Copy
        </Button>
      </div>
      <div className={cn("relative px-4 py-3", long && !expanded && "max-h-64 overflow-hidden")}>
        <Markdown streaming={item.status === "in_progress"}>{item.text}</Markdown>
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

/** The agent's todo list with progress. */
export function TodoCard({ item }: { item: ItemOf<"todo_list"> }) {
  const done = item.todos.filter((t) => t.status === "completed").length;
  const pct = item.todos.length ? (done / item.todos.length) * 100 : 0;
  return (
    <div className="rounded-xl border border-border bg-card px-3.5 py-3">
      <div className="mb-2.5 flex items-center gap-2">
        <ListTodo className="size-4 text-muted-foreground" />
        <span className="text-[13px] font-medium">Todos</span>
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
      <ul className="space-y-1">
        {item.todos.map((t, i) => (
          <li key={t.id ?? i} className="flex items-start gap-2 text-[13px]">
            {t.status === "completed" ? (
              <CheckCircle2 className="mt-0.5 size-3.5 shrink-0 text-status-done" />
            ) : t.status === "in_progress" ? (
              <Loader2 className="mt-0.5 size-3.5 shrink-0 animate-spin text-status-running" />
            ) : (
              <Circle className="mt-0.5 size-3.5 shrink-0 text-muted-foreground/50" />
            )}
            <span
              className={cn(
                "min-w-0 wrap-break-word",
                t.status === "completed" &&
                  "text-muted-foreground line-through decoration-muted-foreground/40",
              )}
            >
              {t.text}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** Typed notices render as slim, quiet rows. */
export function NoticeCard({ item }: { item: ItemOf<"notice"> }) {
  const warn = item.level === "warning";
  const Icon = warn ? AlertTriangle : Info;
  return (
    <div
      className={cn(
        "flex items-center gap-2 rounded-lg border px-3 py-1.5 text-2xs",
        warn
          ? "border-status-waiting/25 bg-status-waiting/[0.06] text-status-waiting"
          : "border-border/70 bg-muted/30 text-muted-foreground",
      )}
    >
      <Icon className="size-3.5 shrink-0" />
      <span className="min-w-0 truncate">{item.message}</span>
      {item.code && (
        <span className="ml-auto shrink-0 font-mono text-3xs opacity-60">{item.code}</span>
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
  const { t, lang } = useI18n();
  const session = useSession(sessionId);
  const tool = LoginToolId.safeParse(session?.provider);
  const [verifiedTool, setVerifiedTool] = useState<LoginToolId>();
  const { data } = useSetupStatus();
  const openFix = useSetupFixStore((s) => s.open);
  const check = tool.success ? data?.checks.find((c) => c.id === tool.data) : undefined;
  const onRechecked = (status: SetupStatus) => {
    if (!tool.success) return;
    const result = status.checks.find((entry) => entry.id === tool.data);
    setVerifiedTool(result?.state === "ok" && result.loggedIn ? tool.data : undefined);
  };
  const loginCommand = useMutation({
    mutationFn: (id: LoginToolId) => client.loginCommand(id),
    onSuccess: (res) =>
      openFix(
        { label: check?.label ?? res.tool, fix: { kind: "login", command: res.command } },
        onRechecked,
      ),
    onError: (e) =>
      toast.error(t("setup.loginCommandError"), { description: (e as Error).message }),
  });
  const verified =
    tool.success && verifiedTool === tool.data && check?.state === "ok" && check.loggedIn === true;
  const signIn = () => {
    if (!tool.success) return;
    setVerifiedTool(undefined);
    if (check?.fix?.kind === "login") openFix(check, onRechecked);
    else loginCommand.mutate(tool.data);
  };
  const sending = useRef(false);
  const retry = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: async () => {
      if (isClientDisconnected()) throw createOfflineApiError(lang);
      const snapshot = await client.getSessionSnapshot(sessionId);
      const target = snapshot.session;
      const turn = snapshot.turns.find((entry) => entry.id === retryTurnId);
      if (
        turn?.status !== "failed" ||
        turn.error?.code !== "auth_required" ||
        target.archivedAt ||
        target.id !== sessionId ||
        target.provider !== session?.provider ||
        turn.threadId !== target.rootThreadId ||
        snapshot.turns.some(
          (other) =>
            other.threadId === turn.threadId && other.id !== turn.id && byStart(other, turn) >= 0,
        )
      )
        throw new Error(t("authRetry.changed"));
      const inputs = snapshot.items.filter(
        (entry) => entry.turnId === turn.id && entry.item.kind === "user_message",
      );
      const message = inputs[0]?.item;
      if (inputs.length !== 1 || message?.kind !== "user_message")
        throw new Error(t("authRetry.changed"));
      const { text, attachments, from, relayedForUser, checksRound } = message.input;
      if ((from && from !== "user") || relayedForUser || checksRound !== undefined)
        throw new Error(t("authRetry.changed"));
      if (isClientDisconnected()) throw createOfflineApiError(lang);
      await client.sendMessage(sessionId, { text, attachments }, "send");
    },
    onError: (error) => {
      sending.current = false;
      toast.error(t("role.sendError"), { description: error.message });
    },
  });
  const resend = () => {
    if (!verified || !retryTurnId || sending.current) return;
    sending.current = true;
    retry.mutate();
  };
  const provider = check?.label ?? session?.provider ?? t("authRetry.provider");
  const Icon = verified ? CheckCircle2 : ShieldAlert;
  return (
    <div role="status" className="auth-recovery">
      <Icon aria-hidden className="size-5 shrink-0" />
      <div className="min-w-0">
        <strong>{verified ? t("authRetry.ready") : t("authRetry.expired", { provider })}</strong>
        {retryTurnId !== null && (
          <p>
            {retry.isSuccess
              ? t("authRetry.sent")
              : verified
                ? t("authRetry.unsent")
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
        {retryTurnId !== null && tool.success && !retry.isSuccess && (
          <Button
            type="button"
            className="h-auto min-h-10 rounded-[11px] px-4 py-2.5 text-sm font-[650] pointer-coarse:min-h-11"
            disabled={loginCommand.isPending || retry.isPending || (verified && !retryTurnId)}
            onClick={verified ? resend : signIn}
          >
            {verified ? t("authRetry.retry") : t("authRetry.login")}
          </Button>
        )}
      </div>
    </div>
  );
}

/** Inline error with a retry when the provider says it may succeed. */
export function ErrorCard({ item, sessionId, retryTurnId }: ErrorCardProps) {
  const client = useClient();
  const { lang, t } = useI18n();
  const retryInFlightRef = useRef(false);
  const retry = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: () => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.sendMessage(sessionId, { text: "Please retry the last step." }, "send");
    },
    onError: (e) => toast.error(t("role.sendError"), { description: e.message }),
    onSettled: () => {
      retryInFlightRef.current = false;
    },
  });
  const handleRetry = () => {
    if (retryInFlightRef.current || retry.isPending) return;
    if (isClientDisconnected()) {
      toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
      return;
    }
    retryInFlightRef.current = true;
    retry.mutate();
  };
  if (item.error.code === "auth_required") {
    return <AuthenticationCard item={item} sessionId={sessionId} retryTurnId={retryTurnId} />;
  }
  return (
    <div className="rounded-xl border border-status-failed/30 bg-status-failed/[0.06] px-3.5 py-3">
      <div className="flex items-start gap-2.5">
        <OctagonX className="mt-0.5 size-4 shrink-0 text-status-failed" />
        <div className="min-w-0 flex-1">
          <p className="text-[13px] font-medium text-foreground">{item.error.message}</p>
          {item.error.detail && (
            <pre className="mt-1.5 font-mono text-2xs whitespace-pre-wrap text-muted-foreground">
              {item.error.detail}
            </pre>
          )}
        </div>
        {item.error.retryable && (
          <Button size="xs" variant="outline" onClick={handleRetry} disabled={retry.isPending}>
            <RotateCcw /> Retry
          </Button>
        )}
      </div>
    </div>
  );
}
