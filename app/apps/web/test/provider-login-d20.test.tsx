import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  canTransitionLoginAttemptState,
  DEFAULT_DISABLED_PROVIDER_ACCOUNT_CAPABILITIES,
  hasValidLoginVerificationPair,
  isTerminalLoginAttemptState,
  matchesLoginAuthGeneration,
  PROVIDER_ACCOUNT_ERROR_AUTO_SWITCH_FORBIDDEN,
  PROVIDER_ACCOUNT_ERROR_NEW_SESSION_REQUIRED,
  PROVIDER_ACCOUNT_ERROR_RETRY_TRANSFER_FORBIDDEN,
  PROVIDER_LOGIN_CONTRACT_SCHEMA,
  PROVIDER_LOGIN_DEFAULT_TTL_SECS,
  PROVIDER_LOGIN_POLL_INTERVAL_MAX_MS,
  PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS,
  type ProviderAccountCapabilities,
  ProviderAccountCapabilities as ProviderAccountCapabilitiesSchema,
  ProviderAccountIsolationStatus,
  type ProviderAccountWithStatus,
  ProviderLoginAttemptState,
  ProviderLoginCallbackRelayRequest,
  ProviderLoginCommandRequest,
  ProviderLoginCopyCommandResponse,
  ProviderLoginInteraction,
  ProviderLoginSessionResponse,
  ProviderLoginVerificationState,
  parseSafeLoginExternalUrl,
  type Snapshot,
  supportsProviderConcurrentMultiAccount,
  supportsProviderIndividualLogout,
  supportsProviderMultiAccount,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  formatProviderAccountMutationError,
  ProviderAccountsSettings,
} from "@/components/settings/provider-accounts";
import {
  formatIsolatedLoginCommand,
  ProviderLoginDialog,
} from "@/components/settings/provider-login-dialog";
import { ApiRequestError } from "@/lib/api";
import { createFetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import {
  createHttpProviderAccountsApi,
  isUnsupportedLoginSessionError,
} from "@/lib/api/provider-accounts-api";
import { platform } from "@/lib/platform";
import { acceptRemoteLoginTerms, needsRemoteLoginTerms } from "@/lib/remote-login";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

const FIXTURE_DIR = resolve(process.cwd(), "../../../design/fixtures/provider-login/v1");

function loadFixture(name: string): Record<string, unknown> {
  return JSON.parse(readFileSync(resolve(FIXTURE_DIR, name), "utf8")) as Record<string, unknown>;
}

let hostSeq = 0;

beforeEach(() => {
  hostSeq += 1;
  useConnectionStore.setState({ hostInstanceId: `host-${hostSeq}` });
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.localStorage.clear();
  Reflect.deleteProperty(navigator, "clipboard");
  useConnectionStore.setState({ disconnected: false, viewOnly: false, hostInstanceId: null });
});

describe("D20 S0/W1 shared provider-login v1 fixtures", () => {
  it("01-legacy-copy-command roundtrips and formats shellCommand/envRemove", () => {
    const doc = loadFixture("01-legacy-copy-command.json");
    expect(doc.schema).toBe(PROVIDER_LOGIN_CONTRACT_SCHEMA);
    const cases = doc.cases as Array<{
      name: string;
      request: unknown;
      response: unknown;
    }>;
    expect(cases.length).toBeGreaterThanOrEqual(2);
    for (const item of cases) {
      expect(ProviderLoginCommandRequest.parse(item.request)).toEqual(item.request);
      const parsed = ProviderLoginCopyCommandResponse.parse(item.response);
      expect(parsed).toEqual(item.response);
    }
    const rebindResp = ProviderLoginCopyCommandResponse.parse(cases[1]?.response);
    expect(formatIsolatedLoginCommand(rebindResp)).toBe(rebindResp.shellCommand);
  });

  it("02-login-session-requests accepts valid actions and rejects invalid payloads", () => {
    const doc = loadFixture("02-login-session-requests.json");
    expect(doc.schema).toBe(PROVIDER_LOGIN_CONTRACT_SCHEMA);
    for (const entry of doc.valid as Array<{ request: unknown }>) {
      expect(ProviderLoginCommandRequest.parse(entry.request)).toEqual(entry.request);
    }
    for (const entry of doc.invalid as Array<{ name: string; request: unknown }>) {
      expect(
        ProviderLoginCommandRequest.safeParse(entry.request).success,
        `expected rejection for ${entry.name}`,
      ).toBe(false);
    }
  });

  it("03-login-session-states enforces state machine, verification pair, and authGeneration fencing", () => {
    const doc = loadFixture("03-login-session-states.json");
    expect(doc.schema).toBe(PROVIDER_LOGIN_CONTRACT_SCHEMA);
    expect(doc.defaultTtlSecs).toBe(PROVIDER_LOGIN_DEFAULT_TTL_SECS);
    const poll = doc.pollIntervalMs as { min: number; max: number };
    expect(poll.min).toBe(PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS);
    expect(poll.max).toBe(PROVIDER_LOGIN_POLL_INTERVAL_MAX_MS);

    for (const entry of doc.states as Array<{ response: unknown }>) {
      const resp = ProviderLoginSessionResponse.parse(entry.response);
      expect(hasValidLoginVerificationPair(resp)).toBe(true);
    }
    const transitions = doc.transitions as {
      allowed: Array<{ from: string; to: string }>;
      rejected: Array<{ from: string; to: string }>;
    };
    for (const edge of transitions.allowed) {
      expect(
        canTransitionLoginAttemptState(
          ProviderLoginAttemptState.parse(edge.from),
          ProviderLoginAttemptState.parse(edge.to),
        ),
      ).toBe(true);
    }
    for (const edge of transitions.rejected) {
      expect(
        canTransitionLoginAttemptState(
          ProviderLoginAttemptState.parse(edge.from),
          ProviderLoginAttemptState.parse(edge.to),
        ),
      ).toBe(false);
    }

    expect(
      hasValidLoginVerificationPair({ state: "succeeded", verificationState: "unverified" }),
    ).toBe(false);

    const fencing = doc.authGenerationFencing as {
      currentGeneration: number;
      attemptResponse: unknown;
    };
    const staleResp = ProviderLoginSessionResponse.parse(fencing.attemptResponse);
    expect(matchesLoginAuthGeneration(staleResp, fencing.currentGeneration)).toBe(false);
    expect(matchesLoginAuthGeneration(staleResp, staleResp.authGeneration ?? -1)).toBe(true);
    expect(matchesLoginAuthGeneration({ authGeneration: undefined }, 1)).toBe(false);
  });

  it("04-access-control-errors confirms zero mirroring and formats mandatory 409/403 codes", () => {
    const doc = loadFixture("04-access-control-errors.json");
    expect(doc.schema).toBe(PROVIDER_LOGIN_CONTRACT_SCHEMA);
    const callers = doc.callerMatrix as Array<{ caller: string; mirrorAuthUrlOrCode: boolean }>;
    expect(callers.length).toBe(5);
    for (const row of callers) {
      expect(row.mirrorAuthUrlOrCode).toBe(false);
    }

    for (const code of [
      PROVIDER_ACCOUNT_ERROR_AUTO_SWITCH_FORBIDDEN,
      PROVIDER_ACCOUNT_ERROR_RETRY_TRANSFER_FORBIDDEN,
      PROVIDER_ACCOUNT_ERROR_NEW_SESSION_REQUIRED,
    ]) {
      const msg = formatProviderAccountMutationError(
        new ApiRequestError(409, code, "blocked"),
        "fallback",
      );
      expect(msg).not.toBe("fallback blocked");
      expect(msg.length).toBeGreaterThan(5);
    }
  });

  it("05-capabilities-n-account unlocks N accounts strictly from descriptor and maps unknowns", () => {
    const doc = loadFixture("05-capabilities-n-account.json");
    expect(doc.schema).toBe(PROVIDER_LOGIN_CONTRACT_SCHEMA);
    expect(supportsProviderMultiAccount(DEFAULT_DISABLED_PROVIDER_ACCOUNT_CAPABILITIES)).toBe(
      false,
    );

    for (const profile of doc.profiles as Array<{
      name: string;
      capabilities: ProviderAccountCapabilities;
      expectedMultiAccountUnlocked: boolean;
      sampleAccounts: Array<{ isolationStatus: string; verificationState: string }>;
    }>) {
      const caps = ProviderAccountCapabilitiesSchema.parse(profile.capabilities);
      expect(supportsProviderMultiAccount(caps), profile.name).toBe(
        profile.expectedMultiAccountUnlocked,
      );
      expect(supportsProviderConcurrentMultiAccount(caps)).toBe(
        profile.expectedMultiAccountUnlocked && caps.concurrentMultiAccount,
      );
      expect(supportsProviderIndividualLogout(caps)).toBe(
        caps.isolatedMultiProfile && caps.individualLogout,
      );
      if (profile.expectedMultiAccountUnlocked) {
        expect(profile.sampleAccounts.length).toBeGreaterThanOrEqual(3);
      }
      for (const acc of profile.sampleAccounts) {
        expect(ProviderAccountIsolationStatus.parse(acc.isolationStatus)).not.toBe("unknown");
        expect(ProviderLoginVerificationState.parse(acc.verificationState)).not.toBe("unknown");
      }
    }

    const unknownState = ProviderLoginAttemptState.parse("future_state");
    expect(unknownState).toBe("unknown");
    expect(isTerminalLoginAttemptState(unknownState)).toBe(false);
    expect(ProviderLoginInteraction.parse("future_interaction")).toBe("unknown");
    expect(ProviderLoginVerificationState.parse("future_verification")).toBe("unknown");
    expect(ProviderAccountIsolationStatus.parse("future_isolation")).toBe("unknown");
  });
});

describe("D20 W2 dynamic N-account & official CLI login dialog UI", () => {
  it("renders a future unknown provider with 3 isolated accounts and supports manual default switch", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const ts = "2026-12-26T10:00:00.000Z";
    const providerId = "future-provider-x";
    const makeAcc = (n: number): ProviderAccountWithStatus => ({
      account: {
        id: `${providerId}-${n}`,
        providerKind: providerId,
        label: `Future ${n}`,
        defaultDisplayNumber: n,
        displayAlias: null,
        authGeneration: 1,
        authMode: "subscription_cli",
        profileIsolation: "isolated_dir",
        profileDir: `/profiles/${providerId}-${n}`,
        vaultSecretRef: null,
        endpointUrl: null,
        enabled: true,
        priority: n - 1,
        defaultModel: null,
        defaultEffort: null,
        createdAt: ts,
        updatedAt: ts,
        archivedAt: null,
      },
      status: {
        accountId: `${providerId}-${n}`,
        authState: "ready",
        verificationState: "verified",
        isolationStatus: "isolated_verified",
        authGeneration: 1,
        accountEmail: null,
        loginExpiresAt: null,
        quotaSnapshot: { windows: [], worstRemainingPercent: 80, status: "ok", resetsAt: null },
        cooldownUntil: null,
        lastCheckedAt: ts,
        hostCompatibility: "local_only",
        errorMessage: null,
      },
    });
    const updateProject = vi.fn(
      async (id: string, patch: { defaultAccounts?: Record<string, string | null> }) => {
        const p = baseSnap.projects[0];
        if (!p) throw new Error("Missing project fixture");
        return { ...p, ...patch, id };
      },
    );
    const client = {
      ...baseClient,
      updateProject,
      getSnapshot: async (): Promise<Snapshot> => ({
        ...baseSnap,
        capabilities: {
          schema: 1,
          items: { "providers.multi_account_login": { state: "available" } },
        },
        runner: {
          ...baseSnap.runner,
          providers: [
            {
              id: providerId,
              displayName: "Future Provider X",
              models: [{ id: "future-model-1", label: "Future Model 1", efforts: [] }],
              capabilities: {
                resume: true,
                steer: false,
                interrupt: true,
                approvals: true,
                userQuestions: false,
                subagents: false,
                rollback: false,
                fork: false,
                images: false,
                planMode: false,
                reasoningEffort: false,
                mcp: false,
                skills: false,
                officialLogin: true,
                identityVerification: true,
                isolatedMultiProfile: true,
                individualLogout: false,
                concurrentMultiAccount: true,
                perAccountUsageSource: false,
                latestVersionCheck: false,
                optInAutoUpdate: false,
              },
            },
          ],
        },
      }),
      providerAccounts: {
        ...baseClient.providerAccounts,
        list: async () => ({
          accounts: [makeAcc(1), makeAcc(2), makeAcc(3)],
          hostKind: "local_mac" as const,
          isBOff: false,
        }),
      },
    };

    renderWithClient(<ProviderAccountsSettings />, client, { withRouter: true });

    const group = await screen.findByTestId(`provider-account-group-${providerId}`);
    expect(group.textContent).toContain("Future Provider X");
    expect(screen.getByTestId(`provider-account-row-${providerId}-1`)).toBeTruthy();
    expect(screen.getByTestId(`provider-account-row-${providerId}-2`)).toBeTruthy();
    expect(screen.getByTestId(`provider-account-row-${providerId}-3`)).toBeTruthy();
    expect(screen.getByTestId(`add-account-provider-${providerId}`).textContent).toContain("추가");

    fireEvent.click(screen.getByTestId(`provider-account-set-default-btn-${providerId}-3`));
    await waitFor(() =>
      expect(updateProject).toHaveBeenCalledWith(baseSnap.projects[0]?.id, {
        defaultAccounts: expect.objectContaining({ [providerId]: `${providerId}-3` }),
      }),
    );
  });

  it("shows device code and cancel/recheck on local owner session, keeps cancel on stale authGeneration, hides on remote/viewOnly, handles omitted authGeneration, stops polling on succeeded, and falls back to legacy copy command", async () => {
    const baseClient = createMockClient();
    const cancelLoginSession = vi.fn(async (id: string, attemptId: string) => ({
      attemptId,
      accountId: id,
      state: "cancelled" as const,
      interaction: "device_code" as const,
      expiresAt: "2026-12-26T10:05:00Z",
      verificationState: "unverified" as const,
      authGeneration: 2,
      recheckRequired: true,
    }));
    const deviceSession = {
      attemptId: "att-1",
      accountId: "acc-1",
      state: "awaiting_user" as const,
      interaction: "device_code" as const,
      expiresAt: "2026-12-26T10:05:00Z",
      verificationState: "needs_login" as const,
      authGeneration: 2,
      deviceUserCode: "ABCD-1234",
    };
    const client = {
      ...baseClient,
      providerAccounts: {
        ...baseClient.providerAccounts,
        cancelLoginSession,
      },
    };
    const firstEnded = vi.fn();
    const firstView = renderWithClient(
      <ProviderLoginDialog
        accountId="acc-1"
        expectedAuthGeneration={2}
        hostKind="local_mac"
        viewOnly={false}
        startOutcome={{ kind: "session", session: deviceSession }}
        onClose={vi.fn()}
        onEnded={firstEnded}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        formatError={(_e, fb) => fb}
      />,
      client,
    );

    expect((await screen.findByTestId("login-session-device-code")).textContent).toBe("ABCD-1234");
    fireEvent.click(screen.getByTestId("login-session-cancel-btn"));
    await waitFor(() => expect(cancelLoginSession).toHaveBeenCalledWith("acc-1", "att-1"));
    await waitFor(() =>
      expect(firstEnded).toHaveBeenCalledWith(
        expect.objectContaining({ state: "cancelled", recheckRequired: true }),
      ),
    );
    expect(screen.queryByTestId("login-command-dialog")).toBeNull();
    firstView.unmount();

    const staleCancel = vi.fn(async (id: string, attemptId: string) => ({
      attemptId,
      accountId: id,
      state: "cancelled" as const,
      interaction: "device_code" as const,
      expiresAt: "2026-12-26T10:05:00Z",
      verificationState: "unverified" as const,
      authGeneration: 2,
      recheckRequired: true,
    }));
    const staleView = renderWithClient(
      <ProviderLoginDialog
        accountId="acc-1"
        expectedAuthGeneration={4}
        hostKind="local_mac"
        viewOnly={false}
        startOutcome={{ kind: "session", session: deviceSession }}
        onClose={vi.fn()}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        formatError={(_e, fb) => fb}
      />,
      {
        ...baseClient,
        providerAccounts: { ...baseClient.providerAccounts, cancelLoginSession: staleCancel },
      },
    );
    await screen.findByTestId("login-session-stale-notice");
    expect(screen.queryByTestId("login-session-device-code")).toBeNull();
    fireEvent.click(screen.getByTestId("login-session-cancel-btn"));
    await waitFor(() => expect(staleCancel).toHaveBeenCalledWith("acc-1", "att-1"));
    staleView.unmount();

    const minimalFixture = loadFixture("03-login-session-states.json");
    const minimalEntry = (minimalFixture.states as Array<{ name: string; response: unknown }>).find(
      (s) => s.name === "awaiting_user_host_browser_minimal",
    );
    const minimalSession = ProviderLoginSessionResponse.parse(minimalEntry?.response);
    const minimalView = renderWithClient(
      <ProviderLoginDialog
        accountId={minimalSession.accountId}
        expectedAuthGeneration={4}
        hostKind="local_mac"
        viewOnly={false}
        startOutcome={{ kind: "session", session: minimalSession }}
        onClose={vi.fn()}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        formatError={(_e, fb) => fb}
      />,
      client,
    );
    await screen.findByTestId("login-session-status");
    expect(screen.queryByTestId("login-session-stale-notice")).toBeNull();
    minimalView.unmount();

    const startSpy = vi.fn();
    const remoteView = renderWithClient(
      <ProviderLoginDialog
        accountId="acc-1"
        expectedAuthGeneration={2}
        hostKind="cloud_vm"
        viewOnly={false}
        startOutcome={{ kind: "session", session: deviceSession }}
        onStartAttempt={startSpy}
        onClose={vi.fn()}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        formatError={(_e, fb) => fb}
      />,
      client,
    );
    await screen.findByTestId("login-host-only-notice");
    expect(screen.queryByTestId("login-session-device-code")).toBeNull();
    expect(startSpy).not.toHaveBeenCalled();
    remoteView.unmount();

    const viewOnlyView = renderWithClient(
      <ProviderLoginDialog
        accountId="acc-1"
        expectedAuthGeneration={2}
        hostKind="local_mac"
        viewOnly={true}
        startOutcome={{ kind: "session", session: deviceSession }}
        onStartAttempt={startSpy}
        onClose={vi.fn()}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        formatError={(_e, fb) => fb}
      />,
      client,
    );
    await screen.findByTestId("login-host-only-notice");
    expect(screen.queryByTestId("login-session-device-code")).toBeNull();
    expect(startSpy).not.toHaveBeenCalled();
    viewOnlyView.unmount();

    const onVerified = vi.fn();
    const getStatus = vi
      .fn()
      .mockResolvedValueOnce({
        attemptId: "att-poll",
        accountId: "acc-poll",
        state: "succeeded" as const,
        interaction: "host_browser" as const,
        expiresAt: "2026-12-26T10:05:00Z",
        verificationState: "verified" as const,
        authGeneration: 2,
      })
      .mockResolvedValue({
        attemptId: "att-poll",
        accountId: "acc-poll",
        state: "failed" as const,
        interaction: "host_browser" as const,
        expiresAt: "2026-12-26T10:05:00Z",
        verificationState: "needs_login" as const,
        authGeneration: 2,
      });
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const pollView = renderWithClient(
      <ProviderLoginDialog
        accountId="acc-poll"
        expectedAuthGeneration={2}
        hostKind="local_mac"
        viewOnly={false}
        startOutcome={{
          kind: "session",
          session: {
            attemptId: "att-poll",
            accountId: "acc-poll",
            state: "awaiting_user",
            interaction: "host_browser",
            expiresAt: "2026-12-26T10:05:00Z",
            verificationState: "needs_login",
            authGeneration: 2,
          },
        }}
        onClose={vi.fn()}
        onProbe={vi.fn()}
        onVerified={onVerified}
        formatError={(_e, fb) => fb}
      />,
      {
        ...baseClient,
        providerAccounts: { ...baseClient.providerAccounts, getLoginSessionStatus: getStatus },
      },
    );
    await waitFor(() =>
      expect(screen.getByTestId("login-session-status").getAttribute("data-state")).toBe(
        "succeeded",
      ),
    );
    expect(onVerified).toHaveBeenCalledTimes(1);
    const callsAfterSuccess = getStatus.mock.calls.length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1700);
    });
    expect(getStatus.mock.calls.length).toBe(callsAfterSuccess);
    expect(screen.getByTestId("login-session-status").getAttribute("data-state")).toBe("succeeded");
    pollView.unmount();
    vi.useRealTimers();

    const transientPollView = renderWithClient(
      <ProviderLoginDialog
        accountId="acc-transient"
        expectedAuthGeneration={1}
        hostKind="local_mac"
        viewOnly={false}
        startOutcome={{
          kind: "session",
          session: {
            attemptId: "att-tr",
            accountId: "acc-transient",
            state: "awaiting_user",
            interaction: "host_browser",
            expiresAt: "2026-12-26T10:05:00Z",
            verificationState: "needs_login",
            authGeneration: 1,
          },
        }}
        onClose={vi.fn()}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        formatError={(_e, fb) => fb}
      />,
      {
        ...baseClient,
        providerAccounts: {
          ...baseClient.providerAccounts,
          getLoginSessionStatus: vi.fn(async () => {
            throw new Error("temporary network blip");
          }),
        },
      },
    );
    await screen.findByTestId("login-session-poll-error");
    expect(screen.getByTestId("login-session-status").getAttribute("data-state")).toBe(
      "awaiting_user",
    );
    transientPollView.unmount();

    const legacy200View = renderWithClient(
      <ProviderLoginDialog
        accountId="acc-legacy-200"
        expectedAuthGeneration={1}
        hostKind="local_mac"
        viewOnly={false}
        startOutcome={{
          kind: "legacy",
          command: {
            accountId: "acc-legacy-200",
            command: "provider-cli auth login",
            shellCommand: "env -u PROVIDER_API_KEY provider-cli auth login",
            argv: ["provider-cli", "auth", "login"],
            envKeys: [],
            env: {},
            envRemove: ["PROVIDER_API_KEY"],
            cwd: "/profiles/acc-legacy-200",
            profileDir: "/profiles/acc-legacy-200",
          },
        }}
        onClose={vi.fn()}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        formatError={(_e, fb) => fb}
      />,
      baseClient,
    );
    expect((await screen.findByTestId("login-command-text")).textContent).toBe(
      "env -u PROVIDER_API_KEY provider-cli auth login",
    );
    expect(screen.getByText("PROVIDER_API_KEY")).toBeTruthy();
    legacy200View.unmount();
  });

  it("calls startLoginSession exactly once per user click even when queries invalidate", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const ts = "2026-12-26T10:00:00.000Z";
    const startLoginSession = vi.fn(async (id: string) => ({
      attemptId: "att-once",
      accountId: id,
      state: "awaiting_user" as const,
      interaction: "host_browser" as const,
      expiresAt: "2026-12-26T10:05:00Z",
      verificationState: "needs_login" as const,
      authGeneration: 1,
    }));
    const client = {
      ...baseClient,
      getSnapshot: async (): Promise<Snapshot> => ({
        ...baseSnap,
        capabilities: {
          schema: 1,
          items: { "providers.multi_account_login": { state: "available" } },
        },
      }),
      providerAccounts: {
        ...baseClient.providerAccounts,
        startLoginSession,
        getLoginSessionStatus: vi.fn(async (id: string) => ({
          attemptId: "att-once",
          accountId: id,
          state: "awaiting_user" as const,
          interaction: "host_browser" as const,
          expiresAt: "2026-12-26T10:05:00Z",
          verificationState: "needs_login" as const,
          authGeneration: 1,
        })),
        list: async () => ({
          accounts: [
            {
              account: {
                id: "acc-once",
                providerKind: "claude",
                label: "Once",
                authGeneration: 1,
                authMode: "subscription_cli" as const,
                profileIsolation: "isolated_dir" as const,
                profileDir: "/profiles/acc-once",
                vaultSecretRef: null,
                endpointUrl: null,
                enabled: true,
                priority: 0,
                defaultModel: null,
                defaultEffort: null,
                createdAt: ts,
                updatedAt: ts,
                archivedAt: null,
              },
              status: {
                accountId: "acc-once",
                authState: "needs_login" as const,
                verificationState: "needs_login" as const,
                isolationStatus: "isolated_verified" as const,
                authGeneration: 1,
                accountEmail: null,
                loginExpiresAt: null,
                quotaSnapshot: {
                  windows: [],
                  worstRemainingPercent: null,
                  status: "unknown" as const,
                  resetsAt: null,
                },
                cooldownUntil: null,
                lastCheckedAt: ts,
                hostCompatibility: "local_only" as const,
                errorMessage: null,
              },
            },
          ],
          hostKind: "local_mac" as const,
          isBOff: false,
        }),
      },
    };
    const { queryClient } = renderWithClient(<ProviderAccountsSettings />, client, {
      withRouter: true,
    });
    fireEvent.click(await screen.findByTestId("provider-account-login-btn-acc-once"));
    await screen.findByTestId("login-session-status");
    await queryClient.invalidateQueries();
    await new Promise((r) => setTimeout(r, 50));
    expect(startLoginSession).toHaveBeenCalledTimes(1);
  });

  it("resets dialog state after stale cancel + restart, reuses requestId on start error, blocks viewOnly start, and gates default button on capability", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const ts = "2026-12-26T10:00:00.000Z";
    const makeCliAccount = (id: string, authGeneration: number, priority = 0) => ({
      account: {
        id,
        providerKind: "claude",
        label: `CLI ${id}`,
        authGeneration,
        authMode: "subscription_cli" as const,
        profileIsolation: "isolated_dir" as const,
        profileDir: `/profiles/${id}`,
        vaultSecretRef: null,
        endpointUrl: null,
        enabled: true,
        priority,
        defaultModel: null,
        defaultEffort: null,
        createdAt: ts,
        updatedAt: ts,
        archivedAt: null,
      },
      status: {
        accountId: id,
        authState: "ready" as const,
        verificationState: "verified" as const,
        isolationStatus: "isolated_verified" as const,
        authGeneration,
        accountEmail: null,
        loginExpiresAt: null,
        quotaSnapshot: {
          windows: [],
          worstRemainingPercent: 80,
          status: "ok" as const,
          resetsAt: null,
        },
        cooldownUntil: null,
        lastCheckedAt: ts,
        hostCompatibility: "local_only" as const,
        errorMessage: null,
      },
    });

    const staleRequestIds: string[] = [];
    const startStaleThenFresh = vi.fn(async (id: string, requestId: string) => {
      staleRequestIds.push(requestId);
      if (staleRequestIds.length === 1) {
        return {
          attemptId: "att-stale",
          accountId: id,
          state: "awaiting_user" as const,
          interaction: "device_code" as const,
          expiresAt: "2026-12-26T10:05:00Z",
          verificationState: "needs_login" as const,
          authGeneration: 2,
          deviceUserCode: "STALE-01",
        };
      }
      return {
        attemptId: "att-fresh",
        accountId: id,
        state: "awaiting_user" as const,
        interaction: "device_code" as const,
        expiresAt: "2026-12-26T10:05:00Z",
        verificationState: "needs_login" as const,
        authGeneration: 4,
        deviceUserCode: "FRESH-99",
      };
    });
    const cancelStale = vi.fn(async (id: string, attemptId: string) => ({
      attemptId,
      accountId: id,
      state: "cancelled" as const,
      interaction: "device_code" as const,
      expiresAt: "2026-12-26T10:05:00Z",
      verificationState: "unverified" as const,
      authGeneration: 2,
      recheckRequired: true,
    }));

    const probeStale = vi.fn(async () => makeCliAccount("acc-stale-retry", 4));
    const staleView = renderWithClient(
      <ProviderAccountsSettings />,
      {
        ...baseClient,
        getSnapshot: async (): Promise<Snapshot> => ({
          ...baseSnap,
          capabilities: {
            schema: 1,
            items: { "providers.multi_account_login": { state: "available" } },
          },
        }),
        providerAccounts: {
          ...baseClient.providerAccounts,
          startLoginSession: startStaleThenFresh,
          cancelLoginSession: cancelStale,
          probe: probeStale,
          getLoginSessionStatus: vi.fn(async (id: string, attemptId: string) => ({
            attemptId,
            accountId: id,
            state: "awaiting_user" as const,
            interaction: "device_code" as const,
            expiresAt: "2026-12-26T10:05:00Z",
            verificationState: "needs_login" as const,
            authGeneration: attemptId === "att-stale" ? 2 : 4,
            deviceUserCode: attemptId === "att-stale" ? "STALE-01" : "FRESH-99",
          })),
          list: async () => ({
            accounts: [makeCliAccount("acc-stale-retry", 4)],
            hostKind: "local_mac" as const,
            isBOff: false,
          }),
        },
      },
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("provider-account-login-btn-acc-stale-retry"));
    await screen.findByTestId("login-session-stale-notice");
    expect(screen.queryByTestId("login-session-device-code")).toBeNull();

    fireEvent.click(screen.getByTestId("login-session-cancel-btn"));
    await waitFor(() => expect(cancelStale).toHaveBeenCalledWith("acc-stale-retry", "att-stale"));
    await waitFor(() => expect(screen.queryByTestId("login-command-dialog")).toBeNull());
    fireEvent.click(screen.getByTestId("provider-account-login-btn-acc-stale-retry"));
    await screen.findByTestId("login-session-recheck-notice");
    expect(staleRequestIds).toHaveLength(1);
    fireEvent.click(screen.getByTestId("login-session-recheck-btn"));
    await waitFor(() => expect(probeStale).toHaveBeenCalledTimes(1));
    await act(async () => undefined);
    fireEvent.click(screen.getByTestId("provider-account-login-btn-acc-stale-retry"));
    await waitFor(() =>
      expect(screen.getByTestId("login-session-device-code").textContent).toBe("FRESH-99"),
    );
    expect(screen.queryByTestId("login-session-stale-notice")).toBeNull();
    expect(screen.getByTestId("login-session-cancel-btn")).toBeTruthy();
    expect(staleRequestIds).toHaveLength(2);
    expect(staleRequestIds[1]).not.toBe(staleRequestIds[0]);
    staleView.unmount();

    const retryRequestIds: string[] = [];
    const startFailThenSucceed = vi.fn(async (id: string, requestId: string) => {
      retryRequestIds.push(requestId);
      if (retryRequestIds.length === 1) {
        throw new Error("temporary network failure");
      }
      return {
        attemptId: "att-retry-ok",
        accountId: id,
        state: "awaiting_user" as const,
        interaction: "host_browser" as const,
        expiresAt: "2026-12-26T10:05:00Z",
        verificationState: "needs_login" as const,
        authGeneration: 1,
      };
    });
    const retryView = renderWithClient(
      <ProviderAccountsSettings />,
      {
        ...baseClient,
        getSnapshot: async (): Promise<Snapshot> => ({
          ...baseSnap,
          capabilities: {
            schema: 1,
            items: { "providers.multi_account_login": { state: "available" } },
          },
        }),
        providerAccounts: {
          ...baseClient.providerAccounts,
          startLoginSession: startFailThenSucceed,
          list: async () => ({
            accounts: [makeCliAccount("acc-req-reuse", 1)],
            hostKind: "local_mac" as const,
            isBOff: false,
          }),
        },
      },
      { withRouter: true },
    );
    fireEvent.click(await screen.findByTestId("provider-account-login-btn-acc-req-reuse"));
    await screen.findByTestId("login-session-error");
    fireEvent.click(await screen.findByTestId("login-session-start-btn"));
    await screen.findByTestId("login-session-status");
    expect(retryRequestIds).toHaveLength(2);
    expect(retryRequestIds[1]).toBe(retryRequestIds[0]);
    retryView.unmount();

    useConnectionStore.setState({ viewOnly: true });
    const blockedStart = vi.fn();
    const disabledCapView = renderWithClient(
      <ProviderAccountsSettings />,
      {
        ...baseClient,
        getSnapshot: async (): Promise<Snapshot> => ({
          ...baseSnap,
          capabilities: {
            schema: 1,
            items: {
              "providers.multi_account_login": { state: "unavailable", reason: "disabled" },
            },
          },
        }),
        providerAccounts: {
          ...baseClient.providerAccounts,
          startLoginSession: blockedStart,
          list: async () => ({
            accounts: [makeCliAccount("acc-gate-1", 1, 0), makeCliAccount("acc-gate-2", 1, 1)],
            hostKind: "local_mac" as const,
            isBOff: false,
          }),
        },
      },
      { withRouter: true },
    );
    expect(await screen.findByTestId("provider-account-row-acc-gate-2")).toBeTruthy();
    expect(screen.queryByTestId("provider-account-set-default-btn-acc-gate-2")).toBeNull();
    fireEvent.click(screen.getByTestId("provider-account-login-btn-acc-gate-1"));
    await screen.findByTestId("login-host-only-notice");
    expect(blockedStart).not.toHaveBeenCalled();
    disabledCapView.unmount();
  });

  it("treats 409 login_unsupported as legacy login fallback without masking other 409 errors", () => {
    expect(
      isUnsupportedLoginSessionError(
        new ApiRequestError(409, "login_unsupported", "Interactive login unsupported"),
      ),
    ).toBe(true);
    expect(
      isUnsupportedLoginSessionError(
        new ApiRequestError(409, "login_already_running", "Login already running"),
      ),
    ).toBe(false);
    expect(
      isUnsupportedLoginSessionError(new ApiRequestError(501, "not_implemented", "Unsupported")),
    ).toBe(true);
  });
});

const REMOTE_TS = "2026-12-28T10:00:00.000Z";
const DEVICE_URL = "https://login.example.com/device";
const AUTHORIZE_URL =
  "https://login.example.com/oauth/authorize?state=s1&redirect_uri=http%3A%2F%2F127.0.0.1%3A5123%2Fcb";
const CALLBACK_URL = "http://127.0.0.1:5123/cb?code=one-time-secret&state=s1";

function remoteAccount(providerKind: string): ProviderAccountWithStatus {
  const id = `acc-${providerKind.replaceAll("_", "-")}`;
  return {
    account: {
      id,
      providerKind,
      label: "Remote",
      authGeneration: 1,
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      profileDir: `/profiles/${id}`,
      vaultSecretRef: null,
      endpointUrl: null,
      enabled: true,
      priority: 0,
      defaultModel: null,
      defaultEffort: null,
      createdAt: REMOTE_TS,
      updatedAt: REMOTE_TS,
      archivedAt: null,
    },
    status: {
      accountId: id,
      authState: "needs_login",
      verificationState: "needs_login",
      isolationStatus: "isolated_verified",
      authGeneration: 1,
      accountEmail: null,
      loginExpiresAt: null,
      quotaSnapshot: {
        windows: [],
        worstRemainingPercent: null,
        status: "unknown",
        resetsAt: null,
      },
      cooldownUntil: null,
      lastCheckedAt: REMOTE_TS,
      hostCompatibility: "local_only",
      errorMessage: null,
    },
  };
}

function remoteSession(
  id: string,
  over: Partial<ProviderLoginSessionResponse> = {},
): ProviderLoginSessionResponse {
  return {
    attemptId: "att-remote",
    accountId: id,
    state: "awaiting_user",
    interaction: "host_browser",
    expiresAt: "2026-12-28T10:05:00Z",
    verificationState: "needs_login",
    authGeneration: 1,
    ...over,
  };
}

function remoteClient(
  providerKind: string,
  session: Partial<ProviderLoginSessionResponse>,
  list: { loginSessionSupported?: boolean } = { loginSessionSupported: true },
) {
  const base = createMockClient();
  const calls = {
    startLoginSession: vi.fn(async (id: string) => remoteSession(id, session)),
    getLoginSessionStatus: vi.fn(async (id: string) => remoteSession(id, session)),
    cancelLoginSession: vi.fn(async (id: string) => remoteSession(id, { state: "cancelled" })),
    relayLoginCallback: vi.fn(async (attemptId: string, _payload: { callbackUrl: string }) => ({
      ok: true,
      attemptId,
      outcome: "relayed" as const,
      forwardedStatus: 200,
    })),
  };
  const client = {
    ...base,
    providerAccounts: {
      ...base.providerAccounts,
      ...calls,
      list: async () => ({
        accounts: [remoteAccount(providerKind)],
        hostKind: "cloud_vm" as const,
        isBOff: false,
        ...list,
      }),
    },
  };
  return { client, calls };
}

function expectButtonBudget() {
  const buttons = [...screen.getByTestId("login-session-actions").querySelectorAll("button")];
  expect(buttons.length).toBeGreaterThan(0);
  expect(buttons.length).toBeLessThanOrEqual(3);
  expect(buttons.filter((b) => b.dataset.variant === "default").length).toBeLessThanOrEqual(1);
}

async function openRemoteLogin(providerKind: string) {
  const id = remoteAccount(providerKind).account.id;
  fireEvent.click(await screen.findByTestId(`provider-account-login-btn-${id}`));
}

describe("remote owner login contracts", () => {
  it("keeps only https login links and drops unsafe ones without failing the session", () => {
    const parse = (url: string) =>
      ProviderLoginSessionResponse.parse(remoteSession("a", { authorizationUrl: url }))
        .authorizationUrl;
    expect(parse(AUTHORIZE_URL)).toBe(AUTHORIZE_URL);
    for (const bad of [
      "http://login.example.com/oauth",
      "javascript:alert(1)",
      "https://login.example.com@evil.example/oauth",
      "https://@login.example.com/oauth",
      "https:login.example.com@evil.example",
      "https:/login.example.com/oauth",
      "https:\\\\login.example.com",
      "https://login.example.com\\@evil.example",
      "https:///login.example.com",
      "https://",
      "https://login.example.com/a b",
      "https://login.example.com/a\nb",
      "\thttps://login.example.com",
      `https://login.example.com/${"a".repeat(4_096)}`,
      "not a url",
    ]) {
      expect(parse(bad), bad).toBeUndefined();
      expect(parseSafeLoginExternalUrl(bad), bad).toBeUndefined();
    }
    expect(parseSafeLoginExternalUrl(undefined)).toBeUndefined();
  });

  it("accepts exactly one callback input", () => {
    const ok = (value: unknown) => ProviderLoginCallbackRelayRequest.safeParse(value).success;
    expect(ok({ callbackUrl: CALLBACK_URL })).toBe(true);
    expect(ok({ code: "c", state: "s" })).toBe(true);
    expect(ok({ query: "code=c" })).toBe(true);
    for (const bad of [
      {},
      { callbackUrl: " " },
      { state: "s" },
      { callbackUrl: CALLBACK_URL, code: "c" },
      { query: "code=c", state: "s" },
    ]) {
      expect(ok(bad), JSON.stringify(bad)).toBe(false);
    }
  });

  it("posts the callback to the encoded attempt path", async () => {
    const fetchSpy = vi.fn(async (_url: string, _init: RequestInit) =>
      Response.json({ ok: true, attemptId: "a:1", outcome: "relayed", forwardedStatus: 200 }),
    );
    vi.stubGlobal("fetch", fetchSpy);
    const api = createHttpProviderAccountsApi(createFetcher("http://nara.test"));
    const result = await api.relayLoginCallback("a:1", { callbackUrl: CALLBACK_URL });
    expect(result.outcome).toBe("relayed");
    const [url, init] = fetchSpy.mock.calls[0] ?? [];
    expect(url).toBe("http://nara.test/api/provider-accounts/login-sessions/a%3A1/callback");
    expect(JSON.parse(String(init?.body))).toEqual({ callbackUrl: CALLBACK_URL });
  });
});

describe("remote login terms", () => {
  it("remembers the terms per host id, and only for this page without one", () => {
    const setItem = vi.spyOn(Storage.prototype, "setItem");
    expect(needsRemoteLoginTerms("cloud_vm")).toBe(true);
    setItem.mockImplementationOnce(() => {
      throw new Error("storage blocked");
    });
    acceptRemoteLoginTerms();
    expect(needsRemoteLoginTerms("cloud_vm")).toBe(false);

    useConnectionStore.setState({ hostInstanceId: "another-host" });
    expect(needsRemoteLoginTerms("cloud_vm")).toBe(true);
    acceptRemoteLoginTerms();
    expect(Object.keys(window.localStorage)).toEqual(["nara.remote-login-terms.another-host"]);

    useConnectionStore.setState({ hostInstanceId: null });
    setItem.mockClear();
    expect(needsRemoteLoginTerms("cloud_vm")).toBe(true);
    acceptRemoteLoginTerms();
    expect(needsRemoteLoginTerms("cloud_vm")).toBe(false);
    expect(setItem).not.toHaveBeenCalled();
  });
});

function renderLoginDialog(
  session: Partial<ProviderLoginSessionResponse>,
  calls: Partial<ReturnType<typeof remoteClient>["calls"]> = {},
) {
  const { client } = remoteClient("fourth_cli", session);
  const onClose = vi.fn();
  const view = renderWithClient(
    <ProviderLoginDialog
      accountId="acc-fourth-cli"
      hostKind="cloud_vm"
      loginSessionSupported
      viewOnly={false}
      startOutcome={{ kind: "session", session: remoteSession("acc-fourth-cli", session) }}
      onStartAttempt={vi.fn()}
      onClose={onClose}
      onProbe={vi.fn()}
      onVerified={vi.fn()}
      formatError={(_e, fb) => fb}
    />,
    { ...client, providerAccounts: { ...client.providerAccounts, ...calls } },
  );
  return { view, onClose };
}

function AttemptSwitcher({
  attempts,
}: {
  readonly attempts: readonly Partial<ProviderLoginSessionResponse>[];
}) {
  const [index, setIndex] = useState(0);
  return (
    <>
      <button type="button" data-testid="next-attempt" onClick={() => setIndex(index + 1)} />
      <ProviderLoginDialog
        accountId="acc-fourth-cli"
        hostKind="cloud_vm"
        loginSessionSupported
        viewOnly={false}
        startOutcome={{
          kind: "session",
          session: remoteSession("acc-fourth-cli", attempts[index]),
        }}
        onClose={vi.fn()}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        formatError={(_e, fb) => fb}
      />
    </>
  );
}

describe("remote owner login dialog", () => {
  it.each([
    [404, "login_attempt_not_found"],
    [409, "login_attempt_stale"],
    [403, "forbidden"],
  ])("stops polling and leaves the attempt when the server answers %s %s", async (status, code) => {
    const gone = async () => {
      throw new ApiRequestError(status, code, "gone");
    };
    const expectGone = async () => {
      await screen.findByTestId("login-session-stale-notice");
      expect(screen.queryByTestId("login-session-poll-error")).toBeNull();
      expect(screen.queryByTestId("login-session-cancel-btn")).toBeNull();
      expect(screen.getByTestId("login-session-start-btn")).toBeTruthy();
      expect(screen.getByTestId("login-session-recheck-btn")).toBeTruthy();
      expectButtonBudget();
    };
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const poll = vi.fn(gone);
    const polled = renderLoginDialog(
      { deviceUserCode: "QWER-67890" },
      {
        getLoginSessionStatus: poll,
      },
    );
    await expectGone();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_000);
    });
    expect(poll).toHaveBeenCalledTimes(1);
    polled.view.unmount();
    vi.useRealTimers();

    const error = vi.spyOn(toast, "error");
    renderLoginDialog({ deviceUserCode: "QWER-67890" }, { cancelLoginSession: vi.fn(gone) });
    fireEvent.click(screen.getByTestId("login-session-cancel-btn"));
    await expectGone();
    expect(error).not.toHaveBeenCalled();
  });

  it("tells a forwarded address from an accepted one", async () => {
    const relay = vi.fn(async (attemptId: string, _payload: { callbackUrl: string }) => ({
      ok: true,
      attemptId,
      outcome: "forwarded" as "forwarded" | "relayed",
      forwardedStatus: 200,
    }));
    renderLoginDialog({ authorizationUrl: AUTHORIZE_URL }, { relayLoginCallback: relay as never });
    fireEvent.click(screen.getByTestId("login-session-paste-toggle"));
    const input = screen.getByTestId<HTMLInputElement>("login-session-callback-input");
    const send = async () => {
      const count = relay.mock.calls.length;
      fireEvent.change(input, { target: { value: CALLBACK_URL } });
      fireEvent.submit(input.closest("form") as HTMLFormElement);
      expect(input.value).toBe("");
      await waitFor(() => expect(relay).toHaveBeenCalledTimes(count + 1));
      return (await screen.findByTestId("login-session-relay-message")).textContent;
    };
    const forwarded = await send();
    relay.mockRejectedValueOnce(new ApiRequestError(409, "callback_already_relayed", "done"));
    const already = await send();
    relay.mockImplementationOnce(async (attemptId) => ({
      ok: true,
      attemptId,
      outcome: "relayed",
      forwardedStatus: 200,
    }));
    const relayed = await send();
    expect(already).toBe(relayed);
    expect(forwarded).not.toBe(relayed);
  });

  it("forgets the pasted address when the attempt changes and never opens an unsafe link", () => {
    const openExternal = vi.spyOn(platform, "openExternal").mockImplementation(() => undefined);
    const { client } = remoteClient("fourth_cli", { authorizationUrl: AUTHORIZE_URL });
    renderWithClient(
      <AttemptSwitcher
        attempts={[
          { authorizationUrl: AUTHORIZE_URL },
          { attemptId: "att-next", authorizationUrl: AUTHORIZE_URL },
          { attemptId: "att-bad", authorizationUrl: "https:login.example.com@evil.example" },
        ]}
      />,
      client,
    );
    fireEvent.click(screen.getByTestId("login-session-open-browser-btn"));
    expect(openExternal).toHaveBeenCalledTimes(1);
    fireEvent.change(screen.getByTestId("login-session-callback-input"), {
      target: { value: CALLBACK_URL },
    });
    fireEvent.click(screen.getByTestId("next-attempt"));
    expect(screen.getByTestId<HTMLInputElement>("login-session-callback-input").value).toBe("");
    expect(screen.getByTestId("login-session-paste-toggle").getAttribute("aria-expanded")).toBe(
      "false",
    );
    fireEvent.click(screen.getByTestId("next-attempt"));
    expect(screen.queryByTestId("login-session-open-browser-btn")).toBeNull();
    expect(openExternal).toHaveBeenCalledTimes(1);
  });

  it("shows the time left only while the code is valid", () => {
    const at = (ms: number) => new Date(Date.now() + ms).toISOString();
    for (const [expiresAt, shown] of [
      [at(252_500), true],
      [at(-1_000), false],
      ["not a date", false],
    ] as const) {
      const { view } = renderLoginDialog({ deviceUserCode: "QWER-67890", expiresAt });
      expect(screen.queryByTestId("login-session-remaining") !== null, expiresAt).toBe(shown);
      view.unmount();
    }
  });

  it("opens the command with one main button when the sign-in happens in a terminal", async () => {
    for (const interaction of ["host_terminal", "copy_command"] as const) {
      const { view } = renderLoginDialog({ interaction });
      await screen.findByTestId("login-command-text");
      const main = screen
        .getByTestId("login-session-actions")
        .querySelectorAll('button[data-variant="default"]');
      expect(main).toHaveLength(1);
      expectButtonBudget();
      view.unmount();
    }
  });

  it.each(["claude", "codex", "agy", "fourth_cli"])(
    "asks for the terms once, then shows the device code for %s",
    async (providerKind) => {
      const writeText = vi.fn(async () => undefined);
      vi.stubGlobal("isSecureContext", true);
      Object.defineProperty(navigator, "clipboard", {
        configurable: true,
        value: { writeText },
      });
      const openExternal = vi.spyOn(platform, "openExternal").mockImplementation(() => undefined);
      const { client, calls } = remoteClient(providerKind, {
        interaction: "device_code",
        deviceUserCode: "QWER-67890",
        deviceVerificationUrl: DEVICE_URL,
      });
      const view = renderWithClient(<ProviderAccountsSettings />, client, { withRouter: true });

      await openRemoteLogin(providerKind);
      await screen.findByTestId("login-terms-notice");
      expectButtonBudget();
      fireEvent.click(screen.getByTestId("login-terms-cancel-btn"));
      expect(calls.startLoginSession).not.toHaveBeenCalled();
      expect(window.localStorage.length).toBe(0);
      await waitFor(() => expect(screen.queryByTestId("login-command-dialog")).toBeNull());

      await openRemoteLogin(providerKind);
      fireEvent.click(await screen.findByTestId("login-terms-confirm-btn"));
      expect((await screen.findByTestId("login-session-device-code")).textContent).toBe(
        "QWER-67890",
      );
      expect(calls.startLoginSession).toHaveBeenCalledTimes(1);
      expectButtonBudget();
      const link = screen.getByTestId("login-session-device-link");
      expect(link.getAttribute("href")).toBe(DEVICE_URL);
      expect(link.getAttribute("rel")).toBe("noopener noreferrer");
      fireEvent.click(screen.getByTestId("login-session-copy-open-btn"));
      expect(openExternal).toHaveBeenCalledWith(DEVICE_URL);
      expect(writeText).toHaveBeenCalledWith("QWER-67890");
      expect(JSON.stringify({ ...window.localStorage })).not.toContain("QWER");
      view.unmount();

      renderWithClient(<ProviderAccountsSettings />, client, { withRouter: true });
      await openRemoteLogin(providerKind);
      await screen.findByTestId("login-session-device-code");
      expect(screen.queryByTestId("login-terms-notice")).toBeNull();
    },
  );

  it.each(["claude", "codex", "agy", "fourth_cli"])(
    "opens the sign-in page and relays the pasted address once for %s",
    async (providerKind) => {
      const openExternal = vi.spyOn(platform, "openExternal").mockImplementation(() => undefined);
      const { client, calls } = remoteClient(providerKind, { authorizationUrl: AUTHORIZE_URL });
      let settle: (error: Error) => void = () => undefined;
      calls.relayLoginCallback.mockImplementationOnce(
        () =>
          new Promise((_resolve, reject) => {
            settle = reject;
          }),
      );
      renderWithClient(<ProviderAccountsSettings />, client, { withRouter: true });
      await openRemoteLogin(providerKind);
      fireEvent.click(await screen.findByTestId("login-terms-confirm-btn"));

      const openButton = await screen.findByTestId("login-session-open-browser-btn");
      expectButtonBudget();
      const before = openButton.textContent;
      const toggle = screen.getByTestId("login-session-paste-toggle");
      expect(toggle.getAttribute("aria-expanded")).toBe("false");
      expect(screen.queryByTestId("login-session-send-url-btn")).toBeNull();
      fireEvent.click(openButton);
      expect(openExternal).toHaveBeenCalledWith(AUTHORIZE_URL);
      expect(openButton.textContent).not.toBe(before);
      expect(toggle.getAttribute("aria-expanded")).toBe("true");
      expect(screen.getByTestId("login-session-send-url-btn").dataset.variant).toBe("default");
      expectButtonBudget();

      const input = screen.getByTestId<HTMLInputElement>("login-session-callback-input");
      const form = input.closest("form") as HTMLFormElement;
      fireEvent.change(input, { target: { value: CALLBACK_URL } });
      fireEvent.submit(form);
      expect(input.value).toBe("");
      expect(calls.relayLoginCallback).toHaveBeenCalledWith("att-remote", {
        callbackUrl: CALLBACK_URL,
      });
      settle(new ApiRequestError(400, "callback_port_mismatch", "mismatch"));
      await screen.findByTestId("login-session-relay-message");
      expect(input.value).toBe("");

      fireEvent.change(input, { target: { value: CALLBACK_URL } });
      fireEvent.submit(form);
      await waitFor(() => expect(calls.relayLoginCallback).toHaveBeenCalledTimes(2));
      expect(document.body.innerHTML).not.toContain("one-time-secret");
      expect(JSON.stringify({ ...window.localStorage })).not.toContain("one-time-secret");

      fireEvent.change(input, { target: { value: CALLBACK_URL } });
      fireEvent.click(screen.getByTestId("login-session-cancel-btn"));
      expect(input.value).toBe("");
      await waitFor(() => expect(calls.cancelLoginSession).toHaveBeenCalledTimes(1));
    },
  );

  it.each([
    ["viewOnly", true, true],
    ["unsupported", false, false],
    ["old server on a cloud host", undefined, false],
  ])("blocks every login control when %s", async (_name, loginSessionSupported, viewOnly) => {
    useConnectionStore.setState({ viewOnly });
    const { client, calls } = remoteClient(
      "fourth_cli",
      { authorizationUrl: AUTHORIZE_URL, deviceUserCode: "QWER-67890" },
      loginSessionSupported === undefined ? {} : { loginSessionSupported },
    );
    const settings = renderWithClient(<ProviderAccountsSettings />, client, { withRouter: true });
    await openRemoteLogin("fourth_cli");
    await screen.findByTestId("login-host-only-notice");
    settings.unmount();

    renderWithClient(
      <ProviderLoginDialog
        accountId="acc-fourth-cli"
        hostKind="cloud_vm"
        loginSessionSupported={loginSessionSupported}
        viewOnly={viewOnly}
        startOutcome={{
          kind: "session",
          session: remoteSession("acc-fourth-cli", {
            authorizationUrl: AUTHORIZE_URL,
            deviceUserCode: "QWER-67890",
          }),
        }}
        onStartAttempt={vi.fn()}
        onClose={vi.fn()}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        formatError={(_e, fb) => fb}
      />,
      client,
    );
    await screen.findByTestId("login-host-only-notice");
    const actions = screen.getByTestId("login-session-actions");
    expect(actions.querySelectorAll("[data-testid]")).toHaveLength(0);
    expect(screen.queryByTestId("login-session-device-code")).toBeNull();
    expect(screen.queryByTestId("login-session-callback-input")).toBeNull();
    for (const call of Object.values(calls)) expect(call).not.toHaveBeenCalled();
  });

  it("cancels an attempt that starts after the owner cancelled while it was preparing", async () => {
    const { client, calls } = remoteClient("fourth_cli", {});
    let started: (session: ProviderLoginSessionResponse) => void = () => undefined;
    calls.startLoginSession.mockImplementationOnce(
      () =>
        new Promise((resolveStart) => {
          started = resolveStart;
        }),
    );
    renderWithClient(<ProviderAccountsSettings />, client, { withRouter: true });
    await openRemoteLogin("fourth_cli");
    fireEvent.click(await screen.findByTestId("login-terms-confirm-btn"));
    await screen.findByTestId("login-session-loading");
    fireEvent.click(screen.getByTestId("login-session-cancel-btn"));
    expect(screen.queryByTestId("login-command-dialog")).toBeNull();
    started(remoteSession("acc-fourth-cli"));
    await waitFor(() =>
      expect(calls.cancelLoginSession).toHaveBeenCalledWith("acc-fourth-cli", "att-remote"),
    );
  });

  it("keeps the shared attempt when the owner signs in again before the cancelled start lands", async () => {
    const { client, calls } = remoteClient("fourth_cli", { deviceUserCode: "QWER-67890" });
    let started: (session: ProviderLoginSessionResponse) => void = () => undefined;
    calls.startLoginSession.mockImplementationOnce(
      () =>
        new Promise((resolveStart) => {
          started = resolveStart;
        }),
    );
    acceptRemoteLoginTerms();
    renderWithClient(<ProviderAccountsSettings />, client, { withRouter: true });
    await openRemoteLogin("fourth_cli");
    await screen.findByTestId("login-session-loading");
    fireEvent.click(screen.getByTestId("login-session-cancel-btn"));
    await openRemoteLogin("fourth_cli");
    await screen.findByTestId("login-session-device-code");
    await act(async () => started(remoteSession("acc-fourth-cli")));
    expect(calls.startLoginSession).toHaveBeenCalledTimes(2);
    expect(calls.cancelLoginSession).not.toHaveBeenCalled();
    expect(screen.getByTestId("login-session-device-code")).toBeTruthy();
  });

  it("keeps each result state within three buttons and uses the failure mark only on failure", () => {
    const states: Array<[Partial<ProviderLoginSessionResponse>, string]> = [
      [{ state: "starting" }, "starting"],
      [{ deviceUserCode: "QWER-67890" }, "device_code"],
      [{}, "host_wait"],
      [{ state: "verifying" }, "verifying"],
      [{ state: "succeeded", verificationState: "verified" }, "connected"],
      [{ state: "succeeded", verificationState: "unverified" }, "unconfirmed"],
      [{ state: "failed", recheckRequired: true }, "failed"],
      [{ state: "expired", recheckRequired: true }, "expired"],
    ];
    for (const [over, expected] of states) {
      const { client } = remoteClient("fourth_cli", over);
      const view = renderWithClient(
        <ProviderLoginDialog
          accountId="acc-fourth-cli"
          hostKind="cloud_vm"
          loginSessionSupported
          viewOnly={false}
          startOutcome={{ kind: "session", session: remoteSession("acc-fourth-cli", over) }}
          onStartAttempt={vi.fn()}
          onClose={vi.fn()}
          onProbe={vi.fn()}
          onVerified={vi.fn()}
          formatError={(_e, fb) => fb}
        />,
        client,
      );
      const dialog = screen.getByTestId("login-command-dialog");
      expect(dialog.dataset.view).toBe(expected);
      expectButtonBudget();
      expect(dialog.innerHTML.includes("--failed"), expected).toBe(expected === "failed");
      view.unmount();
    }
  });

  it("offers subscription sign-in on a cloud host only when the server supports it", async () => {
    for (const supported of [true, false]) {
      const { client } = remoteClient("fourth_cli", {}, { loginSessionSupported: supported });
      const view = renderWithClient(<ProviderAccountsSettings />, client, { withRouter: true });
      await screen.findByTestId("provider-account-row-acc-fourth-cli");
      fireEvent.click(screen.getByTestId("add-provider-account-btn"));
      const select = await screen.findByLabelText<HTMLSelectElement>("인증 방식");
      expect(select.value).toBe(supported ? "subscription_cli" : "api_key");
      view.unmount();
    }
  });

  it("offers post-verification rename action only after verified connection", () => {
    const onClose = vi.fn();
    const onRename = vi.fn();
    const { client: unverifiedClient } = remoteClient("codex", {
      state: "succeeded",
      verificationState: "unverified",
    });
    const unverifiedView = renderWithClient(
      <ProviderLoginDialog
        accountId="acc-codex-1"
        hostKind="local_mac"
        loginSessionSupported
        viewOnly={false}
        startOutcome={{
          kind: "session",
          session: remoteSession("acc-codex-1", {
            state: "succeeded",
            verificationState: "unverified",
          }),
        }}
        onStartAttempt={vi.fn()}
        onClose={onClose}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        onRename={onRename}
        formatError={(_e, fb) => fb}
      />,
      unverifiedClient,
    );
    expect(screen.queryByTestId("login-session-rename-btn")).toBeNull();
    unverifiedView.unmount();

    const { client: verifiedClient } = remoteClient("codex", {
      state: "succeeded",
      verificationState: "verified",
    });
    renderWithClient(
      <ProviderLoginDialog
        accountId="acc-codex-1"
        hostKind="local_mac"
        loginSessionSupported
        viewOnly={false}
        startOutcome={{
          kind: "session",
          session: remoteSession("acc-codex-1", {
            state: "succeeded",
            verificationState: "verified",
          }),
        }}
        onStartAttempt={vi.fn()}
        onClose={onClose}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        onRename={onRename}
        formatError={(_e, fb) => fb}
      />,
      verifiedClient,
    );
    expectButtonBudget();
    fireEvent.click(screen.getByTestId("login-session-rename-btn"));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onRename).toHaveBeenCalledExactlyOnceWith("acc-codex-1");
  });

  it("hides post-verification rename action in viewOnly mode", () => {
    const { client } = remoteClient("codex", {
      state: "succeeded",
      verificationState: "verified",
    });
    renderWithClient(
      <ProviderLoginDialog
        accountId="acc-codex-1"
        hostKind="local_mac"
        loginSessionSupported
        viewOnly
        startOutcome={{
          kind: "session",
          session: remoteSession("acc-codex-1", {
            state: "succeeded",
            verificationState: "verified",
          }),
        }}
        onStartAttempt={vi.fn()}
        onClose={vi.fn()}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        onRename={vi.fn()}
        formatError={(_e, fb) => fb}
      />,
      client,
    );
    expect(screen.queryByTestId("login-session-rename-btn")).toBeNull();
  });
});
