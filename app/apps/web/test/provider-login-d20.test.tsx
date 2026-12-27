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
  ProviderLoginCommandRequest,
  ProviderLoginCopyCommandResponse,
  ProviderLoginInteraction,
  ProviderLoginSessionResponse,
  ProviderLoginVerificationState,
  type Snapshot,
  supportsProviderConcurrentMultiAccount,
  supportsProviderIndividualLogout,
  supportsProviderMultiAccount,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  formatProviderAccountMutationError,
  ProviderAccountsSettings,
} from "@/components/settings/provider-accounts";
import {
  formatIsolatedLoginCommand,
  ProviderLoginDialog,
} from "@/components/settings/provider-login-dialog";
import { ApiRequestError } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { isUnsupportedLoginSessionError } from "@/lib/api/provider-accounts-api";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

const FIXTURE_DIR = resolve(process.cwd(), "../../../design/fixtures/provider-login/v1");

function loadFixture(name: string): Record<string, unknown> {
  return JSON.parse(readFileSync(resolve(FIXTURE_DIR, name), "utf8")) as Record<string, unknown>;
}

afterEach(() => {
  vi.useRealTimers();
  useConnectionStore.setState({ disconnected: false, viewOnly: false });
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
    const firstView = renderWithClient(
      <ProviderLoginDialog
        accountId="acc-1"
        expectedAuthGeneration={2}
        hostKind="local_mac"
        viewOnly={false}
        startOutcome={{ kind: "session", session: deviceSession }}
        onClose={vi.fn()}
        onProbe={vi.fn()}
        onVerified={vi.fn()}
        formatError={(_e, fb) => fb}
      />,
      client,
    );

    expect((await screen.findByTestId("login-session-device-code")).textContent).toBe("ABCD-1234");
    fireEvent.click(screen.getByTestId("login-session-cancel-btn"));
    await waitFor(() => expect(cancelLoginSession).toHaveBeenCalledWith("acc-1", "att-1"));
    await screen.findByTestId("login-session-recheck-notice");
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
    fireEvent.click(await screen.findByTestId("login-session-start-btn"));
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
