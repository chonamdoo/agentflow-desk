import {
  type AccountLoginCommandResponse,
  type HostDeploymentKind,
  hasValidLoginVerificationPair,
  isTerminalLoginAttemptState,
  matchesLoginAuthGeneration,
  PROVIDER_LOGIN_POLL_INTERVAL_MAX_MS,
  PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS,
  ProviderLoginCallbackRelayRequest,
  type ProviderLoginSessionResponse,
  parseSafeLoginExternalUrl,
} from "@codeden/contracts";
import { useMutation, useQuery } from "@tanstack/react-query";
import { AlertCircle, Check, ChevronRight, Info } from "lucide-react";
import { type ReactNode, useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { ApiRequestError, useClient } from "@/lib/api";
import { copyText } from "@/lib/clipboard";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import {
  acceptRemoteLoginTerms,
  isLoginSessionSupported,
  needsRemoteLoginTerms,
} from "@/lib/remote-login";
import { useSecondClock } from "@/lib/second-clock";
import { useConnectionStore } from "@/stores/connection";

const POLL_INTERVAL_MS = Math.min(
  PROVIDER_LOGIN_POLL_INTERVAL_MAX_MS,
  Math.max(PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS, 1_500),
);

function shellQuoteEnvValue(val: string): string {
  if (val.length === 0) return "''";
  if (/[^A-Za-z0-9_./:@%+=,-]/.test(val)) {
    return `'${val.replaceAll("'", "'\\''")}'`;
  }
  return val;
}

export function formatIsolatedLoginCommand(cmd: AccountLoginCommandResponse): string {
  if (cmd.shellCommand?.trim()) return cmd.shellCommand.trim();
  const trimmed = cmd.command.trim();
  const prefixes: string[] = [];
  for (const key of cmd.envRemove ?? []) {
    const cleanKey = key.trim();
    if (cleanKey) prefixes.push(`-u ${cleanKey}`);
  }
  const envPrefix = prefixes.length > 0 ? `env ${prefixes.join(" ")}` : "";
  const assignments: string[] = [];
  for (const [key, value] of Object.entries(cmd.env)) {
    const cleanKey = key.trim();
    if (!cleanKey || trimmed.includes(`${cleanKey}=`)) continue;
    assignments.push(`${cleanKey}=${shellQuoteEnvValue(value)}`);
  }
  return [envPrefix, ...assignments, trimmed].filter(Boolean).join(" ");
}

export type LoginStartOutcome =
  | { readonly kind: "session"; readonly session: ProviderLoginSessionResponse }
  | { readonly kind: "legacy"; readonly command: AccountLoginCommandResponse };

type LoginView =
  | "blocked"
  | "stale"
  | "recheck"
  | "terms"
  | "ready"
  | "starting"
  | "start_error"
  | "device_link"
  | "device_code"
  | "authorize"
  | "host_wait"
  | "command"
  | "verifying"
  | "connected"
  | "unconfirmed"
  | "failed"
  | "expired"
  | "cancelled";

type RelayStatus = "sending" | "sent" | "forwarded" | "invalid" | "failed";

interface AuthorizeStep {
  readonly key: string;
  readonly callbackUrl: string;
  readonly opened: boolean;
  readonly pasteOpen: boolean;
  readonly relay: RelayStatus | null;
}

const EMPTY_AUTHORIZE_STEP = {
  callbackUrl: "",
  opened: false,
  pasteOpen: false,
  relay: null,
} as const;

const RELAY_MESSAGES: Record<RelayStatus, MessageKey | null> = {
  sending: null,
  sent: "providers.login.relaySent",
  forwarded: "providers.login.relayForwarded",
  invalid: "providers.login.relayInvalid",
  failed: "providers.login.relayFailed",
};

const RELAY_ALREADY_RECEIVED_CODES: ReadonlySet<string> = new Set([
  "callback_already_relayed",
  "callback_relay_in_progress",
]);

function isLoginAttemptGone(error: unknown): boolean {
  if (!(error instanceof ApiRequestError)) return false;
  return (
    error.status === 404 ||
    error.status === 403 ||
    (error.status === 409 && error.code === "login_attempt_stale")
  );
}

function withSafeLinks(session: ProviderLoginSessionResponse): ProviderLoginSessionResponse {
  return {
    ...session,
    deviceVerificationUrl: parseSafeLoginExternalUrl(session.deviceVerificationUrl),
    authorizationUrl: parseSafeLoginExternalUrl(session.authorizationUrl),
  };
}

function openLoginPage(url: string | undefined) {
  const safeUrl = parseSafeLoginExternalUrl(url);
  if (safeUrl) platform.openExternal(safeUrl);
}

type NoticeTone = "neutral" | "done" | "failed";

function sessionView(session: ProviderLoginSessionResponse, hasCommand: boolean): LoginView {
  switch (session.state) {
    case "succeeded":
      return hasValidLoginVerificationPair(session) ? "connected" : "unconfirmed";
    case "verifying":
      return "verifying";
    case "cancelled":
      return "cancelled";
    case "expired":
      return "expired";
    case "awaiting_user":
      if (session.deviceUserCode && session.deviceVerificationUrl) return "device_link";
      if (session.authorizationUrl) return "authorize";
      if (session.deviceUserCode) return "device_code";
      return hasCommand ? "command" : "host_wait";
    case "failed":
      return hasCommand ? "command" : "failed";
    case "starting":
      return "starting";
    default:
      return hasCommand ? "command" : "host_wait";
  }
}

function hostWaitMessage(
  session: ProviderLoginSessionResponse,
  hostKind: HostDeploymentKind,
): MessageKey {
  if (session.interaction === "host_terminal") return "providers.login.awaitingTerminal";
  if (session.interaction === "copy_command") return "providers.login.awaitingCopy";
  if (session.interaction === "device_code" || hostKind === "cloud_vm") {
    return "providers.login.starting";
  }
  return "providers.login.awaitingBrowser";
}

function LoginNotice({
  tone = "neutral",
  title,
  children,
  ...props
}: {
  readonly tone?: NoticeTone;
  readonly title: string;
  readonly children?: ReactNode;
  readonly "data-testid"?: string;
  readonly "data-state"?: string;
}) {
  const Icon = tone === "failed" ? AlertCircle : tone === "done" ? Check : Info;
  return (
    <div
      role={tone === "failed" ? "alert" : "status"}
      className="flex items-start gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] p-[var(--s3u)]"
      {...props}
    >
      <Icon
        className={`mt-0.5 size-4 shrink-0 ${tone === "failed" ? "text-[var(--failed)]" : "text-[var(--fg2)]"}`}
        aria-hidden="true"
      />
      <div className="min-w-0 flex-1 space-y-[var(--s1u)] break-words">
        <p className="font-medium text-[var(--fg)]">{title}</p>
        {children}
      </div>
    </div>
  );
}

function RemainingTime({ expiresAt }: { readonly expiresAt: string }) {
  const { t } = useI18n();
  const now = useSecondClock(true);
  const left = Math.floor((Date.parse(expiresAt) - now) / 1000);
  if (!(left > 0)) return null;
  const minutes = Math.floor(left / 60);
  const seconds = left % 60;
  return (
    <span data-testid="login-session-remaining" className="block tabular-nums text-[var(--fg3)]">
      {minutes > 0
        ? t("providers.login.remaining", { minutes, seconds })
        : t("providers.login.remainingSeconds", { seconds })}
    </span>
  );
}

export function ProviderLoginDialog({
  accountId,
  accountLabel,
  expectedAuthGeneration,
  hostKind,
  loginSessionSupported,
  viewOnly,
  startOutcome = null,
  startPending = false,
  startError = null,
  recheckFirst = false,
  onStartAttempt,
  onEnded,
  onCancelPending,
  onClose,
  onProbe,
  onVerified,
  onRename,
  formatError,
}: {
  readonly accountId: string | null;
  readonly accountLabel?: string | null;
  readonly expectedAuthGeneration?: number | null;
  readonly hostKind: HostDeploymentKind;
  readonly loginSessionSupported?: boolean;
  readonly viewOnly: boolean;
  readonly startOutcome?: LoginStartOutcome | null;
  readonly startPending?: boolean;
  readonly startError?: unknown;
  readonly recheckFirst?: boolean;
  readonly onStartAttempt?: (accountId: string) => void;
  readonly onEnded?: (session: ProviderLoginSessionResponse) => void;
  readonly onCancelPending?: () => void;
  readonly onClose: () => void;
  readonly onProbe: (id: string) => void;
  readonly onVerified: () => void;
  readonly onRename?: (accountId: string) => void;
  readonly formatError: (error: unknown, fallback: string) => string;
}) {
  const client = useClient();
  const { t } = useI18n();
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const hostScopeKey = `${hostInstanceId ?? ""}:${connectionPeriod}`;
  const [instanceState, setInstanceState] = useState<{
    readonly hostScopeKey: string;
    readonly accountId: string | null;
    readonly pinnedAuthGeneration: number | null;
    readonly overrideSession: ProviderLoginSessionResponse | null;
    readonly confirmedSuccess: ProviderLoginSessionResponse | null;
    readonly extraCopy: AccountLoginCommandResponse | null;
    readonly goneAttemptId: string | null;
  }>({
    hostScopeKey,
    accountId: null,
    pinnedAuthGeneration: null,
    overrideSession: null,
    confirmedSuccess: null,
    extraCopy: null,
    goneAttemptId: null,
  });
  const notifiedAttemptRef = useRef<string | null>(null);
  const [authorizeStep, setAuthorizeStep] = useState<AuthorizeStep>({
    key: "",
    ...EMPTY_AUTHORIZE_STEP,
  });

  if (instanceState.accountId !== accountId || instanceState.hostScopeKey !== hostScopeKey) {
    setInstanceState({
      hostScopeKey,
      accountId,
      pinnedAuthGeneration: expectedAuthGeneration ?? null,
      overrideSession: null,
      confirmedSuccess: null,
      extraCopy: null,
      goneAttemptId: null,
    });
  }

  const canStartLoginSession =
    isLoginSessionSupported(loginSessionSupported, hostKind) && !viewOnly;
  const pinnedAuthGeneration =
    instanceState.accountId === accountId
      ? instanceState.pinnedAuthGeneration
      : (expectedAuthGeneration ?? null);

  const startedSession = startOutcome?.kind === "session" ? startOutcome.session : null;
  const confirmedSuccess =
    instanceState.accountId === accountId ? instanceState.confirmedSuccess : null;
  const overrideSession =
    instanceState.accountId === accountId ? instanceState.overrideSession : null;
  const baseSession = confirmedSuccess ?? overrideSession ?? startedSession;
  const attemptGone =
    baseSession !== null &&
    confirmedSuccess === null &&
    instanceState.accountId === accountId &&
    instanceState.goneAttemptId === baseSession.attemptId;

  const markGone = (attemptId: string) => {
    setInstanceState((prev) =>
      prev.accountId === accountId ? { ...prev, goneAttemptId: attemptId } : prev,
    );
  };

  const isAuthGenStale = (resp: ProviderLoginSessionResponse | null) =>
    resp !== null &&
    pinnedAuthGeneration !== null &&
    resp.authGeneration !== undefined &&
    !matchesLoginAuthGeneration(resp, pinnedAuthGeneration);

  const notifyEnded = (next: ProviderLoginSessionResponse) => {
    if (next.state === "cancelled" || next.state === "expired") onEnded?.(next);
  };

  const pollEnabled = Boolean(
    accountId &&
      canStartLoginSession &&
      baseSession &&
      !confirmedSuccess &&
      !attemptGone &&
      !isAuthGenStale(baseSession) &&
      !isTerminalLoginAttemptState(baseSession.state),
  );

  const statusQuery = useQuery<ProviderLoginSessionResponse>({
    queryKey: ["provider-login-status", hostScopeKey, accountId, baseSession?.attemptId],
    enabled: pollEnabled,
    refetchInterval: (query) => {
      if (isLoginAttemptGone(query.state.error)) return false;
      const latest = query.state.data;
      if (latest && isTerminalLoginAttemptState(latest.state)) return false;
      return POLL_INTERVAL_MS;
    },
    gcTime: 0,
    retry: false,
    queryFn: async ({ signal }) => {
      const attemptId = baseSession?.attemptId ?? "";
      const startHost = useConnectionStore.getState().hostInstanceId;
      const startPeriod = useConnectionStore.getState().connectionPeriod;
      const next = await client.providerAccounts
        .getLoginSessionStatus(accountId ?? "", attemptId, { signal })
        .catch((error: unknown) => {
          const cur = useConnectionStore.getState();
          if (
            !signal.aborted &&
            cur.hostInstanceId === startHost &&
            cur.connectionPeriod === startPeriod &&
            isLoginAttemptGone(error)
          ) {
            markGone(attemptId);
          }
          throw error;
        });
      const cur = useConnectionStore.getState();
      if (
        signal.aborted ||
        cur.hostInstanceId !== startHost ||
        cur.connectionPeriod !== startPeriod
      ) {
        return next;
      }
      if (
        !isAuthGenStale(next) &&
        next.state === "succeeded" &&
        hasValidLoginVerificationPair(next)
      ) {
        setInstanceState((prev) =>
          prev.accountId === accountId &&
          prev.hostScopeKey === hostScopeKey &&
          !prev.confirmedSuccess
            ? { ...prev, confirmedSuccess: next }
            : prev,
        );
        if (notifiedAttemptRef.current !== next.attemptId) {
          notifiedAttemptRef.current = next.attemptId;
          onVerified();
        }
      }
      if (!isAuthGenStale(next)) notifyEnded(next);
      return next;
    },
  });

  const rawSession = confirmedSuccess ?? overrideSession ?? statusQuery.data ?? startedSession;
  const staleDiscarded = confirmedSuccess === null && isAuthGenStale(rawSession);
  const session =
    rawSession === null || staleDiscarded || attemptGone ? null : withSafeLinks(rawSession);
  const cancellableAttempt =
    rawSession && !attemptGone && !isTerminalLoginAttemptState(rawSession.state)
      ? rawSession
      : null;
  const cancelled =
    canStartLoginSession &&
    rawSession?.state === "cancelled" &&
    (overrideSession !== null || !staleDiscarded);

  const needsHostCommand =
    canStartLoginSession &&
    session?.state === "awaiting_user" &&
    !session.deviceUserCode &&
    !session.authorizationUrl &&
    (session.interaction === "host_terminal" || session.interaction === "copy_command");
  const requestedCommand =
    (instanceState.accountId === accountId ? instanceState.extraCopy : null) ??
    (startOutcome?.kind === "legacy" ? startOutcome.command : null);
  const hostCommandQuery = useQuery({
    queryKey: ["provider-login-command", accountId, session?.attemptId],
    enabled: needsHostCommand && requestedCommand === null,
    staleTime: Number.POSITIVE_INFINITY,
    gcTime: 0,
    retry: false,
    queryFn: () => client.providerAccounts.loginCommand(accountId ?? ""),
  });
  const copyCommand =
    requestedCommand ?? (needsHostCommand ? (hostCommandQuery.data ?? null) : null);

  const cancelMutation = useMutation({
    mutationFn: ({ id, attemptId }: { id: string; attemptId: string }) =>
      client.providerAccounts.cancelLoginSession(id, attemptId),
    onSuccess: (next) => {
      notifyEnded(next);
      setInstanceState((prev) =>
        prev.accountId === accountId && !prev.confirmedSuccess
          ? { ...prev, overrideSession: next }
          : prev,
      );
    },
    onError: (error, { attemptId }) => {
      if (isLoginAttemptGone(error)) {
        markGone(attemptId);
        return;
      }
      toast.error(formatError(error, t("providers.login.cancelFailed")));
    },
  });

  const copyFallbackMutation = useMutation({
    mutationFn: (id: string) => client.providerAccounts.loginCommand(id),
    onSuccess: (info) => {
      setInstanceState((prev) =>
        prev.accountId === accountId ? { ...prev, extraCopy: info } : prev,
      );
    },
    onError: (error) => {
      toast.error(formatError(error, t("providers.loginGuideFailed")));
    },
  });

  const view: LoginView = (() => {
    if (!canStartLoginSession) return "blocked";
    if (cancelled) return "cancelled";
    if (staleDiscarded || attemptGone) return "stale";
    if (session) return sessionView(session, copyCommand !== null);
    if (copyCommand) return "command";
    if (startPending) return "starting";
    if (startError) return "start_error";
    if (recheckFirst) return "recheck";
    return needsRemoteLoginTerms(hostKind) ? "terms" : "ready";
  })();

  const authorizeKey = view === "authorize" ? `${accountId}:${session?.attemptId}` : "";
  if (authorizeStep.key !== authorizeKey) {
    setAuthorizeStep({ key: authorizeKey, ...EMPTY_AUTHORIZE_STEP });
  }
  const { callbackUrl, opened, pasteOpen, relay } =
    authorizeStep.key === authorizeKey ? authorizeStep : EMPTY_AUTHORIZE_STEP;
  const updateAuthorizeStep = (patch: Partial<Omit<AuthorizeStep, "key">>) => {
    setAuthorizeStep((prev) => (prev.key === authorizeKey ? { ...prev, ...patch } : prev));
  };

  const formattedCommand = copyCommand ? formatIsolatedLoginCommand(copyCommand) : "";
  const showPollError =
    statusQuery.isError && session !== null && !isTerminalLoginAttemptState(session.state);

  const close = () => {
    updateAuthorizeStep({ callbackUrl: "" });
    onClose();
  };

  const start = () => {
    if (accountId) onStartAttempt?.(accountId);
  };

  const recheck = () => {
    if (!accountId) return;
    const id = accountId;
    close();
    onProbe(id);
  };

  const cancel = () => {
    updateAuthorizeStep({ callbackUrl: "" });
    if (accountId && cancellableAttempt) {
      cancelMutation.mutate({ id: accountId, attemptId: cancellableAttempt.attemptId });
      return;
    }
    if (onCancelPending) onCancelPending();
    else onClose();
  };

  const copyDeviceCode = async (code: string, openUrl?: string) => {
    const copying = copyText(code);
    openLoginPage(openUrl);
    if (await copying) toast.success(t("providers.login.codeCopied"));
    else toast.error(t("providers.login.codeCopyFailed"));
  };

  const sendCallbackUrl = async (attemptId: string) => {
    const payload = ProviderLoginCallbackRelayRequest.safeParse({ callbackUrl });
    if (!payload.success || !("callbackUrl" in payload.data)) {
      updateAuthorizeStep({ callbackUrl: "", relay: "invalid" });
      return;
    }
    updateAuthorizeStep({ callbackUrl: "", relay: "sending" });
    try {
      const result = await client.providerAccounts.relayLoginCallback(attemptId, payload.data);
      const accepted = result.outcome === "relayed" ? "sent" : "forwarded";
      updateAuthorizeStep({ relay: result.ok ? accepted : "failed" });
    } catch (error) {
      if (isLoginAttemptGone(error)) {
        markGone(attemptId);
        return;
      }
      const code = error instanceof ApiRequestError ? error.code : "";
      const rejected = error instanceof ApiRequestError && error.status === 400;
      updateAuthorizeStep({
        relay: RELAY_ALREADY_RECEIVED_CODES.has(code) ? "sent" : rejected ? "invalid" : "failed",
      });
    }
  };

  const cancelButton = (
    <Button
      key="cancel"
      type="button"
      variant="outline"
      data-testid="login-session-cancel-btn"
      disabled={cancelMutation.isPending}
      onClick={cancel}
    >
      {t("providers.login.cancel")}
    </Button>
  );
  const closeButton = (
    <Button key="close" type="button" variant="outline" onClick={close}>
      {t("providers.login.close")}
    </Button>
  );
  const recheckButton = (primary: boolean) => (
    <Button
      key="recheck"
      type="button"
      variant={primary ? "default" : "outline"}
      data-testid="login-session-recheck-btn"
      onClick={recheck}
    >
      {t("providers.login.recheck")}
    </Button>
  );
  const startButton = (label: MessageKey, primary = true) =>
    onStartAttempt ? (
      <Button
        key="start"
        type="button"
        variant={primary ? "default" : "outline"}
        data-testid="login-session-start-btn"
        onClick={start}
      >
        {t(label)}
      </Button>
    ) : null;
  const copyFallbackButton = (primary: boolean) => (
    <Button
      key="copy-fallback"
      type="button"
      variant={primary ? "default" : "outline"}
      data-testid="login-session-copy-fallback-btn"
      disabled={copyFallbackMutation.isPending || hostCommandQuery.isFetching}
      onClick={() => accountId && copyFallbackMutation.mutate(accountId)}
    >
      {t("providers.login.copyFallback")}
    </Button>
  );
  const copyCodeButton = (code: string, primary: boolean) => (
    <Button
      key="copy-code"
      type="button"
      variant={primary ? "default" : "outline"}
      data-testid="login-session-copy-code-btn"
      onClick={() => void copyDeviceCode(code)}
    >
      {t("providers.login.copyCode")}
    </Button>
  );

  const actions = (() => {
    const code = session?.deviceUserCode ?? "";
    switch (view) {
      case "terms":
        return [
          <Button
            key="terms-cancel"
            type="button"
            variant="outline"
            data-testid="login-terms-cancel-btn"
            onClick={close}
          >
            {t("providers.login.cancel")}
          </Button>,
          <Button
            key="terms-confirm"
            type="button"
            data-testid="login-terms-confirm-btn"
            onClick={() => {
              acceptRemoteLoginTerms();
              start();
            }}
          >
            {t("providers.login.termsConfirm")}
          </Button>,
        ];
      case "ready":
        return [closeButton, startButton("providers.login.start")];
      case "starting":
      case "verifying":
        return [cancelButton];
      case "start_error":
        return [closeButton, startButton("providers.login.retry")];
      case "device_link": {
        const url = session?.deviceVerificationUrl;
        return [
          cancelButton,
          copyCodeButton(code, false),
          <Button
            key="copy-open"
            type="button"
            data-testid="login-session-copy-open-btn"
            onClick={() => void copyDeviceCode(code, url)}
          >
            {t("providers.login.copyCodeAndOpen")}
          </Button>,
        ];
      }
      case "device_code":
        return [cancelButton, copyCodeButton(code, true)];
      case "authorize": {
        const url = session?.authorizationUrl;
        return [
          cancelButton,
          <Button
            key="open-browser"
            type="button"
            variant={pasteOpen ? "outline" : "default"}
            data-testid="login-session-open-browser-btn"
            onClick={() => {
              openLoginPage(url);
              updateAuthorizeStep({ opened: true, pasteOpen: true });
            }}
          >
            {t(opened ? "providers.login.reopenBrowser" : "providers.login.openBrowser")}
          </Button>,
          pasteOpen ? (
            <Button
              key="send-url"
              type="submit"
              form="login-callback-form"
              data-testid="login-session-send-url-btn"
              disabled={relay === "sending" || callbackUrl.trim() === ""}
            >
              {t("providers.login.sendUrl")}
            </Button>
          ) : null,
        ];
      }
      case "host_wait":
        return [
          cancelButton,
          copyFallbackButton(
            session !== null && hostWaitMessage(session, hostKind) !== "providers.login.starting",
          ),
        ];
      case "command":
        return [
          cancellableAttempt ? cancelButton : closeButton,
          recheckButton(false),
          <Button
            key="copy-command"
            type="button"
            onClick={() => {
              void copyText(formattedCommand).then((copied) => {
                if (copied) toast.success(t("providers.login.copied"));
              });
            }}
          >
            {t("providers.login.copyCmd")}
          </Button>,
        ];
      case "recheck":
      case "unconfirmed":
        return [closeButton, recheckButton(true)];
      case "failed":
        return [closeButton, copyFallbackButton(false), startButton("providers.login.retry")];
      case "stale":
        return cancellableAttempt
          ? [cancelButton, recheckButton(true)]
          : [closeButton, startButton("providers.login.retry", false), recheckButton(true)];
      case "connected":
        return !viewOnly && onRename && accountId
          ? [
              closeButton,
              <Button
                key="rename"
                type="button"
                data-testid="login-session-rename-btn"
                onClick={() => {
                  const id = accountId;
                  close();
                  onRename(id);
                }}
              >
                {t("providers.login.rename")}
              </Button>,
            ]
          : [closeButton];
      case "expired":
        return [closeButton, startButton("providers.login.retry")];
      default:
        return [closeButton];
    }
  })();

  const notice = ((): { readonly tone: NoticeTone; readonly title: string } | null => {
    if (!session) return null;
    switch (view) {
      case "starting":
        return { tone: "neutral", title: t("providers.login.starting") };
      case "verifying":
        return { tone: "neutral", title: t("providers.login.verifying") };
      case "device_link":
      case "device_code":
        return { tone: "neutral", title: t("providers.login.awaitingDevice") };
      case "authorize":
        return { tone: "neutral", title: t("providers.login.awaitingAuthorize") };
      case "connected":
        return { tone: "done", title: t("providers.login.succeeded") };
      case "unconfirmed":
        return { tone: "neutral", title: t("providers.login.unverifiedOutcome") };
      case "expired":
        return { tone: "neutral", title: t("providers.login.expired") };
      case "cancelled":
      case "stale":
      case "blocked":
        return null;
      default:
        return session.state === "failed"
          ? { tone: "failed", title: t("providers.login.failed") }
          : { tone: "neutral", title: t(hostWaitMessage(session, hostKind)) };
    }
  })();

  const relayMessage = relay ? RELAY_MESSAGES[relay] : null;

  return (
    <Dialog
      open={accountId !== null && view !== "cancelled"}
      onOpenChange={(open) => !open && close()}
    >
      <DialogContent className="sm:max-w-lg" data-testid="login-command-dialog" data-view={view}>
        <DialogHeader>
          <DialogTitle>
            {view === "command" ? t("providers.login.legacyTitle") : t("providers.login.title")}
          </DialogTitle>
          <DialogDescription className="min-w-0 break-words">
            {accountLabel || t("providers.login.hostDescription")}
          </DialogDescription>
        </DialogHeader>

        <div className="min-w-0 space-y-[var(--s2_5u)] text-xs">
          {view === "blocked" && (
            <LoginNotice
              data-testid="login-host-only-notice"
              title={t("providers.login.hostOnlyNotice")}
            />
          )}
          {view === "terms" && (
            <LoginNotice data-testid="login-terms-notice" title={t("providers.login.termsNotice")}>
              <p className="text-[var(--fg2)]">{t("providers.login.termsOnce")}</p>
            </LoginNotice>
          )}
          {view === "recheck" && (
            <LoginNotice
              data-testid="login-session-recheck-notice"
              title={t("providers.login.recheckTitle")}
            >
              <p className="text-[var(--fg2)]">{t("providers.login.recheckNotice")}</p>
            </LoginNotice>
          )}
          {view === "starting" && !session && (
            <LoginNotice
              data-testid="login-session-loading"
              title={t("providers.login.starting")}
            />
          )}
          {view === "stale" && (
            <LoginNotice
              data-testid="login-session-stale-notice"
              title={t(attemptGone ? "providers.login.gone" : "providers.login.staleDiscarded")}
            />
          )}
          {view === "start_error" && (
            <LoginNotice
              tone="failed"
              data-testid="login-session-error"
              title={t("providers.login.failed")}
            >
              <p className="text-[var(--fg2)]">
                {formatError(startError, t("providers.loginGuideFailed"))}
              </p>
            </LoginNotice>
          )}
          {session && notice && (
            <LoginNotice
              tone={notice.tone}
              title={notice.title}
              data-testid="login-session-status"
              data-state={session.state}
            >
              {session.state === "failed" && session.message && (
                <p className="text-[var(--fg2)]">{session.message}</p>
              )}
              {session.deduplicated && !isTerminalLoginAttemptState(session.state) && (
                <p className="text-[var(--fg3)]">{t("providers.login.deduplicated")}</p>
              )}
              {view === "expired" && (
                <p className="text-[var(--fg2)]">{t("providers.login.expiredHelp")}</p>
              )}
              {session.state === "failed" && session.reasonCode && (
                <p className="font-mono text-2xs text-[var(--fg3)]">{session.reasonCode}</p>
              )}
            </LoginNotice>
          )}
          {session?.deviceUserCode &&
            (view === "device_link" || view === "device_code" || view === "authorize") && (
              <div className="space-y-[var(--s1_5u)] text-center">
                <span className="block text-[var(--fg3)]">
                  {t("providers.login.deviceCodeLabel")}
                </span>
                <code
                  data-testid="login-session-device-code"
                  className="block select-all break-all rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s3u)] py-[var(--s4u)] font-mono text-[length:var(--t-display)] font-semibold tracking-widest text-[var(--fg)]"
                >
                  {session.deviceUserCode}
                </code>
                <RemainingTime expiresAt={session.expiresAt} />
                {view === "device_link" && (
                  <a
                    data-testid="login-session-device-link"
                    href={session.deviceVerificationUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="inline-block break-all py-[var(--s1u)] text-[var(--fg2)] underline underline-offset-2"
                  >
                    {session.deviceVerificationUrl}
                  </a>
                )}
              </div>
            )}
          {session && view === "authorize" && (
            <div>
              <button
                type="button"
                data-testid="login-session-paste-toggle"
                aria-expanded={pasteOpen}
                aria-controls="login-callback-form"
                className="flex min-h-[var(--sz-control-sm)] items-center gap-[var(--s1u)] font-medium text-[var(--fg2)] hover:text-[var(--fg)] pointer-coarse:min-h-[var(--sz-control-lg)]"
                onClick={() =>
                  updateAuthorizeStep({ pasteOpen: !pasteOpen, callbackUrl: "", relay: null })
                }
              >
                <ChevronRight
                  className={`size-4 shrink-0 ${pasteOpen ? "rotate-90" : ""}`}
                  aria-hidden="true"
                />
                {t("providers.login.pasteLabel")}
              </button>
              <form
                id="login-callback-form"
                hidden={!pasteOpen}
                autoComplete="off"
                className="space-y-[var(--s1_5u)] pt-[var(--s1_5u)]"
                onSubmit={(event) => {
                  event.preventDefault();
                  if (relay !== "sending") void sendCallbackUrl(session.attemptId);
                }}
              >
                <Input
                  data-testid="login-session-callback-input"
                  inputMode="url"
                  autoComplete="off"
                  autoCapitalize="none"
                  autoCorrect="off"
                  spellCheck={false}
                  placeholder="http://localhost"
                  aria-label={t("providers.login.pasteField")}
                  aria-describedby="login-callback-help"
                  value={callbackUrl}
                  onChange={(event) =>
                    updateAuthorizeStep({
                      callbackUrl: event.target.value,
                      relay: relay === "sending" ? relay : null,
                    })
                  }
                />
                <p id="login-callback-help" className="text-[var(--fg3)]">
                  {t("providers.login.pasteHelp")}
                </p>
                {relayMessage && (
                  <p
                    role="status"
                    data-testid="login-session-relay-message"
                    className="text-[var(--fg2)]"
                  >
                    {t(relayMessage)}
                  </p>
                )}
              </form>
            </div>
          )}
          {showPollError && (
            <p role="status" data-testid="login-session-poll-error" className="text-[var(--fg2)]">
              {t("providers.login.pollError")}
            </p>
          )}
          {view === "command" && copyCommand && (
            <div className="space-y-[var(--s2u)]">
              <pre
                data-testid="login-command-text"
                className="overflow-x-auto rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s3u)] font-mono text-xs text-[var(--fg)]"
              >
                {formattedCommand}
              </pre>
              {Object.keys(copyCommand.env).length > 0 && (
                <div className="flex flex-wrap items-center gap-[var(--s1_5u)]">
                  <span className="text-[var(--fg3)]">{t("providers.login.envVars")}</span>
                  {Object.entries(copyCommand.env).map(([k, v]) => (
                    <code
                      key={k}
                      className="max-w-full break-all rounded border border-[var(--line)] bg-[var(--s2)] px-[var(--s1_5u)] py-[var(--s0_5u)] font-mono text-xs text-[var(--fg2)]"
                    >
                      {k}={v}
                    </code>
                  ))}
                </div>
              )}
              {copyCommand.envRemove && copyCommand.envRemove.length > 0 && (
                <div className="flex flex-wrap items-center gap-[var(--s1_5u)]">
                  <span className="text-[var(--fg3)]">{t("providers.login.envRemove")}</span>
                  {copyCommand.envRemove.map((k) => (
                    <code
                      key={k}
                      className="max-w-full break-all rounded border border-[var(--line)] bg-[var(--s2)] px-[var(--s1_5u)] py-[var(--s0_5u)] font-mono text-xs text-[var(--fg2)]"
                    >
                      {k}
                    </code>
                  ))}
                </div>
              )}
              <p className="break-all text-[var(--fg3)]">
                {t("providers.login.profileDir", { path: copyCommand.profileDir })}
              </p>
            </div>
          )}
        </div>

        <DialogFooter
          data-testid="login-session-actions"
          className="sm:flex-wrap [&_button]:pointer-coarse:min-h-[var(--sz-control-lg)]"
        >
          {actions}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
