import {
  type AccountLoginCommandResponse,
  type HostDeploymentKind,
  hasValidLoginVerificationPair,
  isTerminalLoginAttemptState,
  matchesLoginAuthGeneration,
  PROVIDER_LOGIN_POLL_INTERVAL_MAX_MS,
  PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS,
  type ProviderLoginSessionResponse,
} from "@codeden/contracts";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useRef, useState } from "react";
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
import { useClient } from "@/lib/api";
import {
  isUnsupportedLoginSessionError,
  LegacyLoginCommandFallbackError,
} from "@/lib/api/provider-accounts-api";
import { useI18n } from "@/lib/i18n";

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

function makeLoginRequestId(): string {
  const bytes = globalThis.crypto?.randomUUID?.();
  if (bytes) return `req-login-${bytes}`;
  return `req-login-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

type StartOutcome =
  | { readonly kind: "session"; readonly session: ProviderLoginSessionResponse }
  | { readonly kind: "legacy"; readonly command: AccountLoginCommandResponse };

export function ProviderLoginDialog({
  accountId,
  expectedAuthGeneration,
  hostKind,
  viewOnly,
  onClose,
  onProbe,
  onVerified,
  formatError,
}: {
  readonly accountId: string | null;
  readonly expectedAuthGeneration?: number | null;
  readonly hostKind: HostDeploymentKind;
  readonly viewOnly: boolean;
  readonly onClose: () => void;
  readonly onProbe: (id: string) => void;
  readonly onVerified: () => void;
  readonly formatError: (error: unknown, fallback: string) => string;
}) {
  const client = useClient();
  const { t } = useI18n();
  const [instanceState, setInstanceState] = useState<{
    readonly accountId: string | null;
    readonly requestId: string;
    readonly overrideSession: ProviderLoginSessionResponse | null;
    readonly extraCopy: AccountLoginCommandResponse | null;
  }>({ accountId: null, requestId: "", overrideSession: null, extraCopy: null });
  const notifiedAttemptRef = useRef<string | null>(null);

  if (instanceState.accountId !== accountId) {
    setInstanceState({
      accountId,
      requestId: accountId ? makeLoginRequestId() : "",
      overrideSession: null,
      extraCopy: null,
    });
  }

  const isLocalOwnerView = hostKind !== "cloud_vm" && !viewOnly;
  const activeRequestId = instanceState.accountId === accountId ? instanceState.requestId : "";

  const startQuery = useQuery<StartOutcome>({
    queryKey: ["provider-login-start", accountId, activeRequestId],
    enabled: Boolean(accountId && isLocalOwnerView && activeRequestId),
    staleTime: Number.POSITIVE_INFINITY,
    gcTime: 0,
    retry: false,
    queryFn: async () => {
      const id = accountId ?? "";
      try {
        const started = await client.providerAccounts.startLoginSession(id, activeRequestId);
        return { kind: "session", session: started };
      } catch (error) {
        if (error instanceof LegacyLoginCommandFallbackError) {
          return { kind: "legacy", command: error.command };
        }
        if (isUnsupportedLoginSessionError(error)) {
          const info = await client.providerAccounts.loginCommand(id);
          return { kind: "legacy", command: info };
        }
        throw error;
      }
    },
  });

  const startedSession = startQuery.data?.kind === "session" ? startQuery.data.session : null;
  const baseSession =
    instanceState.accountId === accountId && instanceState.overrideSession
      ? instanceState.overrideSession
      : startedSession;

  const isAuthGenStale = (resp: ProviderLoginSessionResponse | null) =>
    resp !== null &&
    expectedAuthGeneration !== undefined &&
    expectedAuthGeneration !== null &&
    !matchesLoginAuthGeneration(resp, expectedAuthGeneration);

  const pollEnabled = Boolean(
    accountId &&
      isLocalOwnerView &&
      baseSession &&
      !isAuthGenStale(baseSession) &&
      !isTerminalLoginAttemptState(baseSession.state),
  );

  const statusQuery = useQuery<ProviderLoginSessionResponse>({
    queryKey: ["provider-login-status", accountId, baseSession?.attemptId],
    enabled: pollEnabled,
    refetchInterval: POLL_INTERVAL_MS,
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
        hasValidLoginVerificationPair(next) &&
        notifiedAttemptRef.current !== next.attemptId
      ) {
        notifiedAttemptRef.current = next.attemptId;
        onVerified();
      }
      return next;
    },
  });

  const rawSession =
    instanceState.accountId === accountId && instanceState.overrideSession
      ? instanceState.overrideSession
      : (statusQuery.data ?? startedSession);

  const staleDiscarded = isAuthGenStale(rawSession);
  const session = staleDiscarded ? null : rawSession;

  const copyCommand =
    (instanceState.accountId === accountId ? instanceState.extraCopy : null) ??
    (startQuery.data?.kind === "legacy" ? startQuery.data.command : null);

  const cancelMutation = useMutation({
    mutationFn: ({ id, attemptId }: { id: string; attemptId: string }) =>
      client.providerAccounts.cancelLoginSession(id, attemptId),
    onSuccess: (next) => {
      setInstanceState((prev) =>
        prev.accountId === accountId ? { ...prev, overrideSession: next } : prev,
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

  const errorMessage = startQuery.isError
    ? formatError(startQuery.error, t("providers.loginGuideFailed"))
    : statusQuery.isError
      ? t("providers.login.failed")
      : null;

  const formattedCommand = copyCommand ? formatIsolatedLoginCommand(copyCommand) : "";
  const validSuccess =
    session !== null && session.state === "succeeded" && hasValidLoginVerificationPair(session);
  const statusText = (() => {
    if (!session) return "";
    if (session.state === "starting") return t("providers.login.starting");
    if (session.state === "verifying") return t("providers.login.verifying");
    if (session.state === "succeeded") {
      return validSuccess ? t("providers.login.succeeded") : t("providers.login.unverifiedOutcome");
    }
    if (session.state === "failed") return session.message ?? t("providers.login.failed");
    if (session.state === "cancelled") return t("providers.login.cancelled");
    if (session.state === "expired") return t("providers.login.expired");
    if (session.interaction === "device_code") return t("providers.login.awaitingDevice");
    if (session.interaction === "host_terminal") return t("providers.login.awaitingTerminal");
    if (session.interaction === "copy_command") return t("providers.login.awaitingCopy");
    return t("providers.login.awaitingBrowser");
  })();

  const showDeviceCode =
    isLocalOwnerView &&
    session?.interaction === "device_code" &&
    typeof session.deviceUserCode === "string" &&
    session.deviceUserCode.length > 0 &&
    !isTerminalLoginAttemptState(session.state);

  return (
    <Dialog open={accountId !== null} onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-lg" data-testid="login-command-dialog">
        <DialogHeader>
          <DialogTitle>
            {session ? t("providers.login.title") : t("providers.login.legacyTitle")}
          </DialogTitle>
          <DialogDescription>
            {isLocalOwnerView
              ? "호스트의 공식 CLI로 로그인한 뒤 서버가 계정 신원을 확인하면 연결됨으로 표시합니다."
              : t("providers.login.hostOnlyNotice")}
          </DialogDescription>
        </DialogHeader>

        {!isLocalOwnerView ? (
          <p
            role="status"
            data-testid="login-host-only-notice"
            className="rounded-md border border-[var(--line)] bg-[var(--s1)] p-[var(--s3u)] text-xs text-[var(--fg2)]"
          >
            {t("providers.login.hostOnlyNotice")}
          </p>
        ) : (
          <div className="space-y-[var(--s2_5u)] text-xs">
            {startQuery.isPending && (
              <p role="status" className="text-[var(--fg3)]" data-testid="login-session-loading">
                {t("providers.login.starting")}
              </p>
            )}
            {staleDiscarded && (
              <p
                role="alert"
                data-testid="login-session-stale-notice"
                className="rounded-md border border-[var(--line)] bg-[var(--s1)] p-[var(--s2_5u)] text-[var(--fg2)]"
              >
                {t("providers.login.staleDiscarded")}
              </p>
            )}
            {errorMessage && (
              <p role="alert" data-testid="login-session-error" className="text-[var(--failed)]">
                {errorMessage}
              </p>
            )}
            {session && (
              <div
                data-testid="login-session-status"
                data-state={session.state}
                className="space-y-[var(--s2u)] rounded-md border border-[var(--line)] bg-[var(--s1)] p-[var(--s3u)]"
              >
                <p role="status" className="font-medium text-[var(--fg)]">
                  {statusText}
                </p>
                {session.deduplicated && (
                  <p className="text-[var(--fg3)]">{t("providers.login.deduplicated")}</p>
                )}
                {session.recheckRequired && (
                  <p data-testid="login-session-recheck-notice" className="text-[var(--fg2)]">
                    {t("providers.login.recheckNotice")}
                  </p>
                )}
                {showDeviceCode && (
                  <div className="space-y-[var(--s1u)]">
                    <span className="block text-[var(--fg3)]">
                      {t("providers.login.deviceCodeLabel")}
                    </span>
                    <code
                      data-testid="login-session-device-code"
                      className="inline-block rounded border border-[var(--line)] bg-[var(--s2)] px-[var(--s2_5u)] py-[var(--s1u)] font-mono text-sm font-semibold tracking-widest text-[var(--fg)]"
                    >
                      {session.deviceUserCode}
                    </code>
                  </div>
                )}
                {session.reasonCode && (
                  <p className="font-mono text-2xs text-[var(--fg3)]">{session.reasonCode}</p>
                )}
              </div>
            )}
            {copyCommand && (
              <div className="space-y-[var(--s2u)]">
                <pre
                  data-testid="login-command-text"
                  className="overflow-x-auto rounded-md border border-[var(--line)] bg-[var(--s1)] p-[var(--s3u)] font-mono text-xs text-[var(--fg)]"
                >
                  {formattedCommand}
                </pre>
                {Object.keys(copyCommand.env).length > 0 && (
                  <div className="flex flex-wrap items-center gap-[var(--s1_5u)]">
                    <span className="text-[var(--fg3)]">격리 환경 변수:</span>
                    {Object.entries(copyCommand.env).map(([k, v]) => (
                      <code
                        key={k}
                        className="rounded border border-[var(--line)] bg-[var(--s2)] px-[var(--s1_5u)] py-[var(--s0_5u)] font-mono text-xs text-[var(--fg2)]"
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
                        className="rounded border border-[var(--line)] bg-[var(--s2)] px-[var(--s1_5u)] py-[var(--s0_5u)] font-mono text-xs text-[var(--fg2)]"
                      >
                        {k}
                      </code>
                    ))}
                  </div>
                )}
                <p className="break-all text-[var(--fg3)]">프로필 경로: {copyCommand.profileDir}</p>
              </div>
            )}
          </div>
        )}

        <DialogFooter className="flex-wrap gap-[var(--s2u)]">
          {isLocalOwnerView && session && !isTerminalLoginAttemptState(session.state) && (
            <Button
              type="button"
              variant="outline"
              data-testid="login-session-cancel-btn"
              disabled={cancelMutation.isPending}
              onClick={() =>
                accountId && cancelMutation.mutate({ id: accountId, attemptId: session.attemptId })
              }
            >
              {t("providers.login.cancel")}
            </Button>
          )}
          {isLocalOwnerView && session && !copyCommand && (
            <Button
              type="button"
              variant="outline"
              data-testid="login-session-copy-fallback-btn"
              disabled={copyFallbackMutation.isPending}
              onClick={() => accountId && copyFallbackMutation.mutate(accountId)}
            >
              {t("providers.login.copyFallback")}
            </Button>
          )}
          {isLocalOwnerView && copyCommand && (
            <Button
              type="button"
              variant="outline"
              onClick={() => {
                void navigator.clipboard?.writeText(formattedCommand);
                toast.success("명령어가 복사되었습니다.");
              }}
            >
              {t("providers.login.copyCmd")}
            </Button>
          )}
          {accountId && (
            <Button
              type="button"
              variant="outline"
              data-testid="login-session-recheck-btn"
              onClick={() => {
                const id = accountId;
                onClose();
                onProbe(id);
              }}
            >
              {t("providers.login.recheck")}
            </Button>
          )}
          <Button type="button" onClick={onClose}>
            {t("providers.login.close")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
