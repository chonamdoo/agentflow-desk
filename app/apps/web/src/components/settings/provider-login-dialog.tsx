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
} from "@codeden/contracts";
import { useMutation, useQuery } from "@tanstack/react-query";
import { AlertCircle, Check, Info } from "lucide-react";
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
  | "ended";

type NoticeTone = "neutral" | "done" | "failed";

function sessionView(session: ProviderLoginSessionResponse, hasCommand: boolean): LoginView {
  switch (session.state) {
    case "succeeded":
      return hasValidLoginVerificationPair(session) ? "connected" : "unconfirmed";
    case "verifying":
      return "verifying";
    case "cancelled":
    case "expired":
      return "ended";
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
  onStartAttempt,
  onCancelled,
  onCancelPending,
  onClose,
  onProbe,
  onVerified,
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
  readonly onStartAttempt?: (accountId: string) => void;
  readonly onCancelled?: () => void;
  readonly onCancelPending?: () => void;
  readonly onClose: () => void;
  readonly onProbe: (id: string) => void;
  readonly onVerified: () => void;
  readonly formatError: (error: unknown, fallback: string) => string;
}) {
  const client = useClient();
  const { t } = useI18n();
  const [instanceState, setInstanceState] = useState<{
    readonly accountId: string | null;
    readonly pinnedAuthGeneration: number | null;
    readonly overrideSession: ProviderLoginSessionResponse | null;
    readonly confirmedSuccess: ProviderLoginSessionResponse | null;
    readonly extraCopy: AccountLoginCommandResponse | null;
  }>({
    accountId: null,
    pinnedAuthGeneration: null,
    overrideSession: null,
    confirmedSuccess: null,
    extraCopy: null,
  });
  const notifiedAttemptRef = useRef<string | null>(null);
  const [openedAttemptId, setOpenedAttemptId] = useState<string | null>(null);
  const [callbackUrl, setCallbackUrl] = useState("");
  const [relay, setRelay] = useState<{
    readonly attemptId: string;
    readonly status: "sending" | "sent" | "invalid" | "failed";
  } | null>(null);

  if (instanceState.accountId !== accountId) {
    setInstanceState({
      accountId,
      pinnedAuthGeneration: expectedAuthGeneration ?? null,
      overrideSession: null,
      confirmedSuccess: null,
      extraCopy: null,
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

  const isAuthGenStale = (resp: ProviderLoginSessionResponse | null) =>
    resp !== null &&
    pinnedAuthGeneration !== null &&
    resp.authGeneration !== undefined &&
    !matchesLoginAuthGeneration(resp, pinnedAuthGeneration);

  const pollEnabled = Boolean(
    accountId &&
      canStartLoginSession &&
      baseSession &&
      !confirmedSuccess &&
      !isAuthGenStale(baseSession) &&
      !isTerminalLoginAttemptState(baseSession.state),
  );

  const statusQuery = useQuery<ProviderLoginSessionResponse>({
    queryKey: ["provider-login-status", accountId, baseSession?.attemptId],
    enabled: pollEnabled,
    refetchInterval: (query) => {
      const latest = query.state.data;
      if (latest && isTerminalLoginAttemptState(latest.state)) return false;
      return POLL_INTERVAL_MS;
    },
    gcTime: 0,
    retry: false,
    queryFn: async () => {
      const next = await client.providerAccounts.getLoginSessionStatus(
        accountId ?? "",
        baseSession?.attemptId ?? "",
      );
      if (
        !isAuthGenStale(next) &&
        next.state === "succeeded" &&
        hasValidLoginVerificationPair(next)
      ) {
        setInstanceState((prev) =>
          prev.accountId === accountId && !prev.confirmedSuccess
            ? { ...prev, confirmedSuccess: next }
            : prev,
        );
        if (notifiedAttemptRef.current !== next.attemptId) {
          notifiedAttemptRef.current = next.attemptId;
          onVerified();
        }
      }
      return next;
    },
  });

  const rawSession = confirmedSuccess ?? overrideSession ?? statusQuery.data ?? startedSession;
  const staleDiscarded = confirmedSuccess === null && isAuthGenStale(rawSession);
  const session = staleDiscarded ? null : rawSession;
  const cancellableAttempt =
    rawSession && !isTerminalLoginAttemptState(rawSession.state) ? rawSession : null;

  const copyCommand =
    (instanceState.accountId === accountId ? instanceState.extraCopy : null) ??
    (startOutcome?.kind === "legacy" ? startOutcome.command : null);

  const cancelMutation = useMutation({
    mutationFn: ({ id, attemptId }: { id: string; attemptId: string }) =>
      client.providerAccounts.cancelLoginSession(id, attemptId),
    onSuccess: (next) => {
      onCancelled?.();
      setInstanceState((prev) =>
        prev.accountId === accountId && !prev.confirmedSuccess
          ? { ...prev, overrideSession: next }
          : prev,
      );
    },
    onError: (error) => {
      toast.error(formatError(error, t("providers.login.failed")));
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
    if (staleDiscarded) return "stale";
    if (session) return sessionView(session, copyCommand !== null);
    if (copyCommand) return "command";
    if (startPending) return "starting";
    if (startError) return "start_error";
    return needsRemoteLoginTerms(hostKind) ? "terms" : "ready";
  })();

  if (view !== "authorize" && callbackUrl !== "") setCallbackUrl("");

  const formattedCommand = copyCommand ? formatIsolatedLoginCommand(copyCommand) : "";
  const showPollError =
    statusQuery.isError && session !== null && !isTerminalLoginAttemptState(session.state);
  const browserOpened = session !== null && openedAttemptId === session.attemptId;
  const relayStatus =
    session !== null && relay?.attemptId === session.attemptId ? relay.status : null;

  const close = () => {
    setCallbackUrl("");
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
    setCallbackUrl("");
    if (accountId && cancellableAttempt) {
      cancelMutation.mutate({ id: accountId, attemptId: cancellableAttempt.attemptId });
      return;
    }
    if (onCancelPending) onCancelPending();
    else onClose();
  };

  const copyDeviceCode = async (code: string) => {
    if (await copyText(code)) toast.success(t("providers.login.codeCopied"));
    else toast.error(t("providers.login.codeCopyFailed"));
  };

  const copyDeviceCodeAndOpen = async (code: string, url: string) => {
    await copyDeviceCode(code);
    platform.openExternal(url);
  };

  const sendCallbackUrl = async (attemptId: string) => {
    const payload = ProviderLoginCallbackRelayRequest.safeParse({ callbackUrl });
    setCallbackUrl("");
    if (!payload.success || !("callbackUrl" in payload.data)) {
      setRelay({ attemptId, status: "invalid" });
      return;
    }
    setRelay({ attemptId, status: "sending" });
    try {
      const result = await client.providerAccounts.relayLoginCallback(attemptId, payload.data);
      setRelay({ attemptId, status: result.ok ? "sent" : "failed" });
    } catch (error) {
      const rejected = error instanceof ApiRequestError && error.status === 400;
      setRelay({ attemptId, status: rejected ? "invalid" : "failed" });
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
  const copyFallbackButton = (
    <Button
      key="copy-fallback"
      type="button"
      variant="outline"
      data-testid="login-session-copy-fallback-btn"
      disabled={copyFallbackMutation.isPending}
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
        const url = session?.deviceVerificationUrl ?? "";
        return [
          cancelButton,
          copyCodeButton(code, false),
          <Button
            key="copy-open"
            type="button"
            data-testid="login-session-copy-open-btn"
            onClick={() => void copyDeviceCodeAndOpen(code, url)}
          >
            {t("providers.login.copyCodeAndOpen")}
          </Button>,
        ];
      }
      case "device_code":
        return [cancelButton, copyCodeButton(code, true)];
      case "authorize": {
        const attemptId = session?.attemptId ?? "";
        const url = session?.authorizationUrl ?? "";
        return [
          cancelButton,
          <Button
            key="open-browser"
            type="button"
            variant={browserOpened ? "outline" : "default"}
            data-testid="login-session-open-browser-btn"
            onClick={() => {
              platform.openExternal(url);
              setOpenedAttemptId(attemptId);
            }}
          >
            {t(browserOpened ? "providers.login.reopenBrowser" : "providers.login.openBrowser")}
          </Button>,
          <Button
            key="send-url"
            type="submit"
            form="login-callback-form"
            variant={browserOpened ? "default" : "outline"}
            data-testid="login-session-send-url-btn"
            disabled={relayStatus === "sending" || callbackUrl.trim() === ""}
          >
            {t("providers.login.sendUrl")}
          </Button>,
        ];
      }
      case "host_wait":
        return [cancelButton, copyFallbackButton];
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
      case "unconfirmed":
        return [closeButton, recheckButton(true)];
      case "failed":
        return [closeButton, copyFallbackButton, startButton("providers.login.retry")];
      case "stale":
        return cancellableAttempt
          ? [cancelButton, recheckButton(true)]
          : [closeButton, startButton("providers.login.retry", false), recheckButton(true)];
      case "ended": {
        const recheckFirst = session?.recheckRequired === true;
        return [
          closeButton,
          startButton("providers.login.retry", !recheckFirst),
          recheckFirst ? recheckButton(true) : null,
        ];
      }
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
      case "ended":
        return {
          tone: "neutral",
          title: t(
            session.state === "expired" ? "providers.login.expired" : "providers.login.cancelled",
          ),
        };
      case "stale":
      case "blocked":
        return null;
      default:
        return session.state === "failed"
          ? { tone: "failed", title: t("providers.login.failed") }
          : { tone: "neutral", title: t(hostWaitMessage(session, hostKind)) };
    }
  })();

  const relayMessage =
    relayStatus === "sent"
      ? t("providers.login.relaySent")
      : relayStatus === "invalid"
        ? t("providers.login.relayInvalid")
        : relayStatus === "failed"
          ? t("providers.login.relayFailed")
          : null;

  return (
    <Dialog open={accountId !== null} onOpenChange={(open) => !open && close()}>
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
            <LoginNotice
              data-testid="login-terms-notice"
              title={t("providers.login.termsNotice")}
            />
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
              title={t("providers.login.staleDiscarded")}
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
              {view === "ended" && session.recheckRequired && (
                <p data-testid="login-session-recheck-notice" className="text-[var(--fg2)]">
                  {t("providers.login.recheckNotice")}
                </p>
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
              </div>
            )}
          {session && view === "authorize" && (
            <form
              id="login-callback-form"
              autoComplete="off"
              className="space-y-[var(--s1_5u)]"
              onSubmit={(event) => {
                event.preventDefault();
                if (relayStatus !== "sending") void sendCallbackUrl(session.attemptId);
              }}
            >
              <label htmlFor="login-callback-url" className="block font-medium text-[var(--fg)]">
                {t("providers.login.pasteLabel")}
              </label>
              <Input
                id="login-callback-url"
                data-testid="login-session-callback-input"
                inputMode="url"
                autoComplete="off"
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                placeholder="http://localhost"
                aria-describedby="login-callback-help"
                value={callbackUrl}
                onChange={(event) => {
                  setCallbackUrl(event.target.value);
                  if (relayStatus !== "sending") setRelay(null);
                }}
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
                  {relayMessage}
                </p>
              )}
            </form>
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
