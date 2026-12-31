import {
  defaultSettings,
  type EventEnvelope,
  type LimitResume,
  Project,
  type ProviderAccountImpactResponse,
  type ProviderAccountWithStatus,
  type ProviderInfo,
  type Session,
  type Snapshot,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { Toaster } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  AddAccountDialog,
  findProviderContract,
  resolveProviderAuthSupport,
} from "@/components/settings/add-account-dialog";
import {
  formatIsolatedLoginCommand,
  ProviderAccountsSettings,
} from "@/components/settings/provider-accounts";
import { ProviderSettings } from "@/components/settings/sections-core";
import { LiveEffects } from "@/components/shell/live-effects";
import { UnauthorizedScreen } from "@/components/shell/unauthorized";
import { ClientProvider } from "@/lib/api";
import type { ProviderContract } from "@/lib/api/diagnostics-api";
import type { Fetcher } from "@/lib/api/http";
import { ApiRequestError } from "@/lib/api/http";
import { httpSessionConflictApi } from "@/lib/api/http-orchestration";
import { createMockClient } from "@/lib/api/mock";
import {
  accountQuotaSummary,
  classifyAccountRecovery,
  createHttpProviderAccountsApi,
  decodeFailoverSettings,
  defaultProviderFailoverSettingsState,
  effectiveAccountDisplayName,
  validateAccountAlias,
} from "@/lib/api/provider-accounts-api";
import { emptyTranscript } from "@/lib/transcript/reducer";
import { SettingsPage } from "@/routes/settings";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { snapshot } from "./attention-fixtures";

const mocks = vi.hoisted(() => ({
  liveListeners: new Set<(env: EventEnvelope) => void>(),
  navigate: vi.fn(),
}));

vi.mock("@tanstack/react-router", () => ({
  Link: ({
    children,
    to,
    params,
    search,
    replace: _replace,
    ...props
  }: {
    children: React.ReactNode;
    to: string;
    params?: Record<string, string>;
    search?: Record<string, string>;
    replace?: boolean;
  }) => {
    let href = to;
    if (params) {
      for (const [k, v] of Object.entries(params)) {
        href = href.replace(`$${k}`, v);
      }
    }
    if (search && Object.keys(search).length > 0) {
      href = `${href}?${new URLSearchParams(search).toString()}`;
    }
    return (
      <a href={href} {...props}>
        {children}
      </a>
    );
  },
  useNavigate: () => mocks.navigate,
  useRouter: () => ({ history: { back: vi.fn() } }),
  useRouterState: () => "/settings/providers",
}));

vi.mock("@/lib/realtime", async (original) => ({
  ...(await original<typeof import("@/lib/realtime")>()),
  onBotEvent: () => () => {},
  onLiveEvent: (listener: (env: EventEnvelope) => void) => {
    mocks.liveListeners.add(listener);
    return () => {
      mocks.liveListeners.delete(listener);
    };
  },
}));

vi.mock("@/lib/voice/read-aloud", () => ({ startReadAloud: () => () => {} }));
vi.mock("@/components/shell/use-attention", () => ({ useAttention: () => {} }));

afterEach(() => {
  vi.useRealTimers();
  mocks.liveListeners.clear();
  mocks.navigate.mockReset();
  vi.restoreAllMocks();
  useConnectionStore.getState().setAuth("ok");
  useComposerDraftAuthEpoch.setState(1);
  useTranscriptsStore.setState({ byId: {} });
});

function makeProviderInfo(
  id: string,
  displayName: string,
  overrides: Partial<ProviderInfo["capabilities"]> = {},
): ProviderInfo {
  return {
    id,
    displayName,
    models: [],
    capabilities: {
      resume: true,
      steer: true,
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
      individualLogout: true,
      concurrentMultiAccount: true,
      perAccountUsageSource: true,
      latestVersionCheck: true,
      optInAutoUpdate: false,
      ...overrides,
    },
  };
}

function makeAccount(
  id: string,
  providerKind: string,
  num: number,
  overrides: {
    alias?: string | null;
    authMode?: "subscription_cli" | "api_key" | "local_none";
    verificationState?: "verified" | "unverified" | "needs_login" | "unsupported";
    failureClass?: ProviderAccountWithStatus["status"]["failureClass"];
    worstRemainingPercent?: number | null;
    quotaStatus?: "ok" | "warning" | "limited";
    resetsAt?: string | null;
    windows?: ProviderAccountWithStatus["status"]["quotaSnapshot"]["windows"];
    unavailableReason?:
      | "not_supported"
      | "identity_unverified"
      | "auth_failed"
      | "manual_only"
      | "rate_limited"
      | "fetch_failed"
      | null;
  } = {},
): ProviderAccountWithStatus {
  const now = "2026-12-20T05:00:00.000Z";
  const label = overrides.alias ?? `계정 ${num}`;
  return {
    account: {
      id,
      providerKind,
      label,
      defaultDisplayNumber: num,
      displayAlias: overrides.alias ?? null,
      authGeneration: 1,
      authMode: overrides.authMode ?? "subscription_cli",
      profileIsolation: "isolated_dir",
      profileDir: `/tmp/synthetic/${id}`,
      vaultSecretRef: overrides.authMode === "api_key" ? `vault:${id}` : null,
      endpointUrl: null,
      enabled: true,
      priority: num - 1,
      defaultModel: null,
      defaultEffort: null,
      createdAt: now,
      updatedAt: now,
      archivedAt: null,
    },
    status: {
      accountId: id,
      authState:
        overrides.verificationState === "needs_login"
          ? "needs_login"
          : overrides.verificationState === "unverified"
            ? "unknown"
            : "ready",
      verificationState: overrides.verificationState ?? "verified",
      isolationStatus:
        overrides.verificationState === "unsupported" ? "unsupported" : "isolated_verified",
      identitySource: "cli_status",
      authGeneration: 1,
      failureClass: overrides.failureClass ?? null,
      usage: {
        dataSource: overrides.unavailableReason ? "unavailable" : "official_cli",
        fetchedAt: now,
        nextFetchAllowedAt: "2026-12-20T05:01:00.000Z",
        resetsAt: overrides.resetsAt ?? null,
        validity: overrides.unavailableReason ? "unavailable" : "fresh",
        unavailableReason: overrides.unavailableReason ?? null,
      },
      accountEmail: null,
      loginExpiresAt: null,
      quotaSnapshot: {
        windows: overrides.windows ?? [],
        worstRemainingPercent: overrides.worstRemainingPercent ?? null,
        status: overrides.quotaStatus ?? "ok",
        resetsAt: overrides.resetsAt ?? null,
      },
      cooldownUntil: null,
      lastCheckedAt: now,
      hostCompatibility: "local_only",
      errorMessage: null,
    },
  };
}

function makeProject(
  id: string,
  name: string,
  defaultAccounts: Record<string, string | null> = {},
): Project {
  const now = "2026-12-20T05:00:00.000Z";
  return Project.parse({
    id,
    kind: "local",
    name,
    slug: id,
    path: `/tmp/${id}`,
    isGitRepo: true,
    defaultBranch: "main",
    defaultProvider: "codex",
    defaultAccounts,
    defaultModel: null,
    defaultEffort: null,
    autonomy: null,
    timezone: null,
    createdAt: now,
    updatedAt: now,
    archivedAt: null,
  });
}

function makeSnapshot(multiAccountAvailable = true): Snapshot {
  const snap = snapshot(1, []);
  return {
    ...snap,
    capabilities: {
      schema: snap.capabilities?.schema ?? 1,
      items: {
        ...snap.capabilities?.items,
        "providers.multi_account_login": multiAccountAvailable
          ? { state: "available" }
          : { state: "unavailable", reason: "disabled" },
      },
    },
  };
}

function setupQueryClient(snap: Snapshot) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  queryClient.setQueryData(["snapshot"], snap);
  return queryClient;
}

describe("account order", () => {
  function renderAccounts(accounts: ProviderAccountWithStatus[]) {
    const client = createMockClient();
    let served = accounts;
    client.providerAccounts.list = vi.fn(async () => ({
      accounts: served,
      hostKind: "local_other" as const,
      isBOff: false,
    }));
    const reorder = vi.fn(async (ids: string[]) => {
      served = served.map((entry) => {
        const priority = ids.indexOf(entry.account.id);
        return priority < 0 ? entry : { ...entry, account: { ...entry.account, priority } };
      });
      return served;
    });
    client.providerAccounts.reorder = reorder;
    render(
      <QueryClientProvider client={setupQueryClient(snapshot(1, []))}>
        <ClientProvider client={client}>
          <ProviderAccountsSettings />
          <Toaster />
        </ClientProvider>
      </QueryClientProvider>,
    );
    return { reorder };
  }

  const rowIds = (providerId: string) =>
    within(screen.getByTestId(`provider-account-group-${providerId}`))
      .getAllByRole("listitem")
      .map((row) => row.getAttribute("data-testid")?.replace("provider-account-row-", ""));

  it.each(["claude", "codex", "agy", "future-cli"])(
    "moves an account of %s once, sends only that provider, and shows the saved order",
    async (providerKind) => {
      const { reorder } = renderAccounts([
        makeAccount("first", providerKind, 1),
        makeAccount("second", providerKind, 2),
        makeAccount("elsewhere", "another-cli", 1),
      ]);
      await screen.findByTestId(`provider-account-group-${providerKind}`);
      expect(rowIds(providerKind)).toEqual(["first", "second"]);
      const group = within(screen.getByTestId(`provider-account-group-${providerKind}`));
      const [upFirst, upSecond] = group.getAllByRole("button", { name: /위로|up$/ });
      expect((upFirst as HTMLButtonElement).disabled).toBe(true);
      const downs = group.getAllByRole("button", { name: /아래로|down$/ });
      expect((downs[1] as HTMLButtonElement).disabled).toBe(true);

      fireEvent.click(upSecond as HTMLButtonElement);

      await waitFor(() => expect(rowIds(providerKind)).toEqual(["second", "first"]));
      expect(reorder).toHaveBeenCalledTimes(1);
      expect(reorder).toHaveBeenCalledWith(["second", "first"]);
      expect(
        within(screen.getByTestId("provider-account-group-another-cli")).queryByRole("button", {
          name: /위로|up$/,
        }),
      ).toBeNull();
    },
  );

  it.each([
    [403, "owner_required", "Could not change the account order. Only the owner can do this."],
    [500, "unseen_code", "Could not change the account order. The request didn't go through."],
    [0, "network", "Could not change the account order. Couldn't reach the server."],
  ])("keeps the saved order and reports a refused move (%s %s)", async (status, code, text) => {
    const { reorder } = renderAccounts([
      makeAccount("first", "codex", 1),
      makeAccount("second", "codex", 2),
    ]);
    reorder.mockRejectedValueOnce(new ApiRequestError(status, code, "raw server text"));
    const group = within(await screen.findByTestId("provider-account-group-codex"));
    fireEvent.click(group.getAllByRole("button", { name: /아래로|down$/ })[0] as HTMLButtonElement);
    const shown = await screen.findByText((content) => content.startsWith(text));
    expect(shown.textContent?.includes(`(${code})`)).toBe(code === "unseen_code");
    expect(screen.queryByText(/raw server text/)).toBeNull();
    expect(reorder).toHaveBeenCalledTimes(1);
    expect(rowIds("codex")).toEqual(["first", "second"]);
  });
});

describe("Multi-account & session settings UI (#1989)", () => {
  it("validates display aliases: NFC, spaces, duplicates, reserved numbers, cross-service allowed", () => {
    const cx1 = makeAccount("cx1", "codex", 1);
    const cx2 = makeAccount("cx2", "codex", 2);
    const group = [cx1, cx2];

    expect(validateAccountAlias("계정 1", cx2, group).ok).toBe(false);
    expect(validateAccountAlias("계정  1", cx2, group).ok).toBe(false);
    expect(validateAccountAlias("계정 99", cx2, group).ok).toBe(false);
    expect(validateAccountAlias("", cx2, group)).toEqual({
      ok: true,
      alias: null,
      resolvedDisplay: "계정 2",
    });
    expect(validateAccountAlias("노을", cx2, group)).toEqual({
      ok: true,
      alias: "노을",
      resolvedDisplay: "노을",
    });

    const cl1 = makeAccount("cl1", "claude", 1, { alias: "노을" });
    expect(validateAccountAlias("노을", cx2, group).ok).toBe(true);
    expect(effectiveAccountDisplayName(cl1, [cl1])).toBe("노을");
  });

  it("renders service-grouped accounts (3+ supported), renames/resets alias, and sets project default", async () => {
    const accounts = [
      makeAccount("cx1", "codex", 1, {
        worstRemainingPercent: 68,
        windows: [
          {
            provider: "codex",
            accountId: "cx1",
            windowId: "5h",
            label: "5h",
            status: "ok",
            usedPercent: 32,
            usedPercentAt: "2026-12-20T05:00:00.000Z",
            resetsAt: "2026-12-20T07:20:00.000Z",
            observedAt: "2026-12-20T05:00:00.000Z",
            stale: false,
          },
          {
            provider: "codex",
            accountId: "cx1",
            windowId: "weekly",
            label: "weekly",
            status: "ok",
            usedPercent: 45,
            usedPercentAt: "2026-12-20T05:00:00.000Z",
            resetsAt: "2026-12-25T00:00:00.000Z",
            observedAt: "2026-12-20T05:00:00.000Z",
            stale: false,
          },
        ],
      }),
      makeAccount("cx2", "codex", 2, { worstRemainingPercent: 0, quotaStatus: "limited" }),
      makeAccount("cx3", "codex", 3, { unavailableReason: "not_supported" }),
      makeAccount("ag1", "agy", 1, { verificationState: "unverified" }),
    ];
    const client = createMockClient();
    const updateSpy = vi
      .fn()
      .mockImplementation(
        async (id: string, req: { label?: string; displayAlias?: string | null }) => {
          const hit = accounts.find((a) => a.account.id === id);
          if (!hit) throw new Error("not found");
          hit.account.label = req.label ?? hit.account.label;
          hit.account.displayAlias = req.displayAlias ?? null;
          return hit;
        },
      );
    const updateProjectSpy = vi
      .fn()
      .mockImplementation(
        async (id: string, patch: { defaultAccounts?: Record<string, string | null> }) => {
          return makeProject(id, "샘플 프로젝트", patch.defaultAccounts ?? {});
        },
      );
    client.providerAccounts.list = vi.fn().mockResolvedValue({
      accounts,
      hostKind: "local_mac",
      isBOff: false,
    });
    client.providerAccounts.update = updateSpy;
    client.updateProject = updateProjectSpy;

    const baseSnap = makeSnapshot();
    const snap: Snapshot = {
      ...baseSnap,
      projects: [makeProject("proj-1", "샘플 프로젝트", { codex: "cx1" })],
      runner: {
        ...baseSnap.runner,
        providers: [
          makeProviderInfo("codex", "Codex"),
          makeProviderInfo("agy", "AGY", {
            isolatedMultiProfile: false,
            individualLogout: false,
          }),
        ],
      },
      settings: defaultSettings(),
    };
    const queryClient = setupQueryClient(snap);
    const limitKey = ["session", "s-limit", 20, null] as const;
    const plainKey = ["session", "s-plain", 20, null] as const;
    const scheduled: LimitResume = {
      state: "scheduled",
      failedTurnId: "t1",
      resumeAt: "2026-12-25T12:00:00.000Z",
      reason: null,
    };
    const limitTranscript = emptyTranscript("s-limit");
    limitTranscript.limitResume = scheduled;
    const plainTranscript = emptyTranscript("s-plain");
    plainTranscript.limitResume = null;
    useTranscriptsStore.setState({
      byId: { "s-limit": limitTranscript, "s-plain": plainTranscript },
    });
    queryClient.setQueryData(limitKey, {
      session: { id: "s-limit", limitResume: scheduled },
    });
    queryClient.setQueryData(plainKey, {
      session: { id: "s-plain", limitResume: null },
    });

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <ProviderSettings />
          <Toaster />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(await screen.findByTestId("provider-account-group-codex")).toBeTruthy();
    expect(screen.getByTestId("provider-account-row-cx1")).toBeTruthy();
    expect(screen.getByTestId("provider-account-row-cx2")).toBeTruthy();
    expect(screen.getByTestId("provider-account-row-cx3")).toBeTruthy();
    expect(screen.getByTestId("project-default-account-value").textContent).toContain(
      "Codex · 계정 1",
    );
    expect(screen.queryByText(/프로바이더 계정 자동 전환/)).toBeNull();
    expect(screen.queryByText(/다음에 묻지 않기/)).toBeNull();

    fireEvent.click(screen.getByTestId("provider-account-detail-btn-cx1"));
    expect(await screen.findByTestId("account-quota-windows")).toBeTruthy();
    expect(screen.getByText(/68% 남음/)).toBeTruthy();
    expect(screen.getByText(/55% 남음/)).toBeTruthy();

    fireEvent.click(screen.getByTestId("detail-rename-alias-btn"));
    const renameDialog = await screen.findByTestId("rename-alias-dialog");
    const aliasInput = within(renameDialog).getByLabelText(/별칭/);
    fireEvent.change(aliasInput, { target: { value: "계정 2" } });
    fireEvent.click(within(renameDialog).getByTestId("rename-alias-save-btn"));
    expect(await within(renameDialog).findByTestId("rename-alias-error")).toBeTruthy();
    expect(updateSpy).not.toHaveBeenCalled();

    fireEvent.change(aliasInput, { target: { value: "노을" } });
    fireEvent.click(within(renameDialog).getByTestId("rename-alias-save-btn"));
    await waitFor(() =>
      expect(updateSpy).toHaveBeenCalledWith("cx1", { label: "노을", displayAlias: "노을" }),
    );
    await waitFor(() => expect(queryClient.getQueryState(limitKey)?.isInvalidated).toBe(true));
    expect(queryClient.getQueryState(plainKey)?.isInvalidated).toBe(false);
  });

  it("displays all 7 impact preview items before logout and blocks when work is running", async () => {
    const accounts = [makeAccount("cx1", "codex", 1)];
    const busyImpact: ProviderAccountImpactResponse = {
      accountId: "cx1",
      provider: "codex",
      affectedProjects: [{ projectId: "p1", name: "프로젝트 A" }],
      affectedScheduledJobs: [{ id: "j1", name: "아침 점검", botId: "b1", schedule: "0 9 * * *" }],
      affectedAutomations: [{ id: "a1", kind: "automation", name: "PR 요약" }],
      blockingWork: { runningTurns: 1, pendingApprovals: 2 },
      preservedRecords: { sessionCount: 4, usageRecordCount: 19, usageRecordsPreserved: true },
      capabilities: { individualLogoutSupported: true, disconnectSupported: true },
    };
    const client = createMockClient();
    client.providerAccounts.list = vi.fn().mockResolvedValue({
      accounts,
      hostKind: "local_mac",
      isBOff: false,
    });
    client.providerAccounts.getImpact = vi.fn().mockResolvedValue(busyImpact);
    const logoutSpy = vi.fn();
    client.providerAccounts.logout = logoutSpy;

    const baseSnap = makeSnapshot();
    const snap: Snapshot = {
      ...baseSnap,
      runner: {
        ...baseSnap.runner,
        providers: [makeProviderInfo("codex", "Codex")],
      },
      settings: defaultSettings(),
    };
    const queryClient = setupQueryClient(snap);

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <ProviderAccountsSettings />
        </ClientProvider>
      </QueryClientProvider>,
    );

    fireEvent.click(await screen.findByTestId("provider-account-detail-btn-cx1"));
    fireEvent.click(await screen.findByTestId("detail-individual-logout-btn"));

    expect(await screen.findByTestId("account-impact-preview")).toBeTruthy();
    expect(screen.getByTestId("impact-projects").textContent).toContain("프로젝트 A");
    expect(screen.getByTestId("impact-scheduled-jobs").textContent).toContain("아침 점검");
    expect(screen.getByTestId("impact-automations").textContent).toContain("PR 요약");
    expect(screen.getByTestId("impact-running-turns").textContent).toContain("1건");
    expect(screen.getByTestId("impact-pending-approvals").textContent).toContain("2건");
    expect(screen.getByTestId("impact-preserved-sessions").textContent).toContain("4건 유지");
    expect(screen.getByTestId("impact-preserved-usage").textContent).toContain("19건 보존");
    expect(screen.queryByTestId("confirm-impact-action-btn")).toBeNull();
    expect(logoutSpy).not.toHaveBeenCalled();
  });

  it("toggles mobile conversation account switch (default false) and routes updates -> cli-updates tab", async () => {
    const client = createMockClient();
    const updateSettingsSpy = vi
      .fn()
      .mockImplementation(async (patch: Record<string, unknown>) => ({
        ...defaultSettings(),
        ...patch,
      }));
    client.updateSettings = updateSettingsSpy;
    client.providerAccounts.list = vi.fn().mockResolvedValue({
      accounts: [],
      hostKind: "local_mac",
      isBOff: false,
    });
    const snap: Snapshot = {
      ...makeSnapshot(),
      settings: defaultSettings(),
    };
    const queryClient = setupQueryClient(snap);

    const { rerender } = render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <SettingsPage section="providers" />
        </ClientProvider>
      </QueryClientProvider>,
    );

    const toggle = await screen.findByTestId("mobile-account-switch-toggle");
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(toggle);
    await waitFor(() =>
      expect(updateSettingsSpy).toHaveBeenCalledWith({
        mobile: { allowConversationAccountSwitch: true },
      }),
    );

    const management = screen.getByTestId("mobile-account-management-toggle") as HTMLButtonElement;
    await waitFor(() => expect(management.disabled).toBe(false));
    expect(management.getAttribute("aria-checked")).toBe("false");
    act(() => useConnectionStore.setState({ viewOnly: true }));
    expect(management.disabled).toBe(true);
    act(() => useConnectionStore.setState({ viewOnly: false }));

    rerender(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <SettingsPage section="updates" />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(await screen.findByTestId("web-update-section")).toBeTruthy();
    expect(screen.getByTestId("provider-cli-updates-panel")).toBeTruthy();
  });

  it("gates multi-profile registration on provider capabilities and never asks for personal/work", async () => {
    const client = createMockClient();
    const createSpy = vi.fn();
    client.providerAccounts.create = createSpy;

    render(
      <QueryClientProvider client={new QueryClient()}>
        <ClientProvider client={client}>
          <AddAccountDialog
            open
            onOpenChange={vi.fn()}
            initialProvider="agy"
            providers={[
              makeProviderInfo("agy", "AGY", {
                isolatedMultiProfile: false,
                individualLogout: false,
              }),
            ]}
            existingAccounts={[makeAccount("ag1", "agy", 1)]}
            onCreated={vi.fn()}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(screen.queryByPlaceholderText(/회사/)).toBeNull();
    expect(screen.getByLabelText("계정 이름 (필수)")).toBeTruthy();
    const authSelect = screen.getByLabelText("인증 방식") as HTMLSelectElement;
    expect(authSelect.value).toBe("api_key");
    expect(
      (screen.getByRole("option", { name: /공식 CLI 구독 로그인/ }) as HTMLOptionElement).disabled,
    ).toBe(true);
    expect(createSpy).not.toHaveBeenCalled();
  });

  it("submits local_none when a local-only contract arrives after chosenAuthMode became api_key", async () => {
    const createSpy = vi.fn(async () => makeAccount("loc-1", "custom_local", 1));
    const client = createMockClient();
    client.providerAccounts.create = createSpy;
    const localProvider = makeProviderInfo("custom_local", "Custom Local", {
      officialLogin: false,
      isolatedMultiProfile: false,
      individualLogout: false,
    });
    const cliProvider = makeProviderInfo("alpha", "Alpha CLI");
    const localOnlyContract: ProviderContract = {
      id: "custom-local",
      aliases: ["local-alias"],
      class: "local_http",
      enabled: true,
      disabled: false,
      invariantsValid: true,
      chatTurnAllowed: true,
      supportsChatTurns: false,
      readOnlySupported: false,
      auth: {
        allowsCliLogin: false,
        allowsApiKey: false,
        allowsUnauthenticatedLocal: true,
        allowsCredentialForwarding: false,
        requiresTlsForRemoteCredentials: true,
        forbidsTcpOnlyProbe: true,
      },
      modelEffort: {
        supportsReasoningEffort: false,
        forbidsImplicitSubstitution: true,
      },
      context: {
        supportsCompactionReporting: false,
        supportsResponseStylePresets: false,
        unknownUsageDistinctFromZero: true,
      },
      events: {
        supportsTurnStream: true,
        forbidsCompletionSpoofing: true,
      },
      checklist: {
        liveTodoStream: false,
        checklistIsCompletionTruth: false,
      },
      delegation: {
        afCodingDelegation: false,
        liveSubagentStream: false,
        parentOwnershipEnforced: true,
        childCannotEscalateParent: true,
      },
      cancelRecovery: {
        supportsTurnCancel: true,
        supportsIsolatedResume: false,
        disabledProviderForbidsResume: true,
      },
      usage: {
        unknownDistinctFromZero: true,
        deduplicatesReplayedEvents: true,
      },
      skillDelivery: {
        transport: "host",
        hostBodyAndEventVerified: false,
        supported: false,
      },
    };
    expect(findProviderContract([localOnlyContract], "custom_local")?.id).toBe("custom-local");
    expect(findProviderContract([localOnlyContract], "local_alias")?.id).toBe("custom-local");
    expect(resolveProviderAuthSupport(localOnlyContract, localProvider)).toEqual({
      allowsCliLogin: false,
      allowsApiKey: false,
      allowsLocalNone: true,
      needsEndpoint: true,
    });

    const queryClient = new QueryClient();
    const { rerender } = render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <AddAccountDialog
            open
            onOpenChange={vi.fn()}
            providers={[cliProvider, localProvider]}
            contracts={[]}
            existingAccounts={[]}
            onCreated={vi.fn()}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );

    fireEvent.change(screen.getByLabelText("서비스"), { target: { value: "custom_local" } });
    expect((screen.getByLabelText("인증 방식") as HTMLSelectElement).value).toBe("api_key");

    rerender(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <AddAccountDialog
            open
            onOpenChange={vi.fn()}
            providers={[cliProvider, localProvider]}
            contracts={[localOnlyContract]}
            existingAccounts={[]}
            onCreated={vi.fn()}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(screen.queryByLabelText("인증 방식")).toBeNull();
    fireEvent.change(screen.getByLabelText("계정 이름 (필수)"), { target: { value: "업무용" } });
    const submit = screen.getByRole("button", { name: "추가" }) as HTMLButtonElement;
    expect(submit.disabled).toBe(false);
    fireEvent.click(submit);

    await waitFor(() =>
      expect(createSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          providerKind: "custom_local",
          authMode: "local_none",
        }),
      ),
    );
  });

  it("blocks AddAccountDialog submit and offers retry when contracts fail to load", () => {
    const client = createMockClient();
    const onRetry = vi.fn();

    render(
      <QueryClientProvider client={new QueryClient()}>
        <ClientProvider client={client}>
          <AddAccountDialog
            open
            onOpenChange={vi.fn()}
            initialProvider="alpha"
            providers={[makeProviderInfo("alpha", "Alpha")]}
            contractsStatus="error"
            onRetryContracts={onRetry}
            existingAccounts={[]}
            onCreated={vi.fn()}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(screen.getByTestId("add-account-contracts-error")).toBeTruthy();
    expect((screen.getByRole("button", { name: "추가" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByTestId("add-account-contracts-retry"));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it("disables submit when single-profile CLI contract forbids api_key", () => {
    const client = createMockClient();
    const cliOnlyContract: ProviderContract = {
      id: "cli-only",
      aliases: [],
      class: "official_cli",
      enabled: true,
      disabled: false,
      invariantsValid: true,
      chatTurnAllowed: true,
      supportsChatTurns: true,
      readOnlySupported: true,
      auth: {
        allowsCliLogin: true,
        allowsApiKey: false,
        allowsUnauthenticatedLocal: false,
        allowsCredentialForwarding: false,
        requiresTlsForRemoteCredentials: true,
        forbidsTcpOnlyProbe: true,
      },
      modelEffort: {
        supportsReasoningEffort: true,
        forbidsImplicitSubstitution: true,
      },
      context: {
        supportsCompactionReporting: true,
        supportsResponseStylePresets: true,
        unknownUsageDistinctFromZero: true,
      },
      events: {
        supportsTurnStream: true,
        forbidsCompletionSpoofing: true,
      },
      checklist: {
        liveTodoStream: false,
        checklistIsCompletionTruth: false,
      },
      delegation: {
        afCodingDelegation: false,
        liveSubagentStream: false,
        parentOwnershipEnforced: true,
        childCannotEscalateParent: true,
      },
      cancelRecovery: {
        supportsTurnCancel: true,
        supportsIsolatedResume: false,
        disabledProviderForbidsResume: true,
      },
      usage: {
        unknownDistinctFromZero: true,
        deduplicatesReplayedEvents: true,
      },
      skillDelivery: {
        transport: "host",
        hostBodyAndEventVerified: true,
        supported: true,
      },
    };
    render(
      <QueryClientProvider client={new QueryClient()}>
        <ClientProvider client={client}>
          <AddAccountDialog
            open
            onOpenChange={vi.fn()}
            initialProvider="cli-only"
            providers={[
              makeProviderInfo("cli-only", "CLI Only", {
                isolatedMultiProfile: false,
                individualLogout: false,
              }),
            ]}
            contracts={[cliOnlyContract]}
            existingAccounts={[makeAccount("co-1", "cli-only", 1)]}
            onCreated={vi.fn()}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect((screen.getByRole("button", { name: "추가" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows server catalog metadata, usage dataSource, and refetches contracts on authEpoch change", async () => {
    const base = createMockClient();
    const getProviderContracts = vi.fn(async () => ({
      knownProviderIds: ["alpha", "beta"],
      defaultSkillTransport: "host" as const,
      contracts: [],
    }));
    const alphaAccount = makeAccount("alpha-1", "alpha", 1);
    alphaAccount.status.usage = {
      dataSource: "official_cli",
      fetchedAt: "2026-12-29T00:00:00.000Z",
      validity: "fresh",
      unavailableReason: null,
    };
    const client = {
      ...base,
      diagnostics: {
        ...base.diagnostics,
        getProviderContracts,
      },
      providerAccounts: {
        ...base.providerAccounts,
        list: async () => ({
          accounts: [alphaAccount],
          hostKind: "local_mac" as const,
          isBOff: false,
          loginSessionSupported: true,
          accountCapabilitiesByProvider: {},
        }),
      },
    };
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const baseSnapshot = await base.getSnapshot();
    queryClient.setQueryData(["snapshot"], {
      ...baseSnapshot,
      providers: [
        {
          id: "alpha",
          displayName: "Alpha CLI",
          enabled: true,
          minUsageIntervalSecs: 120,
          capabilities: {
            officialLogin: true,
            identityVerification: true,
            isolatedMultiProfile: true,
            individualLogout: true,
            concurrentMultiAccount: true,
            perAccountUsageSource: true,
            latestVersionCheck: true,
            optInAutoUpdate: false,
          },
        },
        {
          id: "beta",
          displayName: "Beta CLI",
          enabled: true,
          minUsageIntervalSecs: 300,
          capabilities: {
            officialLogin: true,
            identityVerification: true,
            isolatedMultiProfile: true,
            individualLogout: true,
            concurrentMultiAccount: true,
            perAccountUsageSource: false,
            latestVersionCheck: false,
            optInAutoUpdate: false,
          },
        },
      ],
      capabilities: {
        schema: 1,
        items: { "providers.multi_account_login": { state: "available" } },
      },
    });
    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <ProviderAccountsSettings />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect((await screen.findByTestId("provider-usage-source-support-alpha")).textContent).toBe(
      "계정별 사용량",
    );
    expect(screen.getByTestId("provider-check-interval-alpha").textContent).toContain("120초");
    expect(screen.getByTestId("provider-update-support-alpha").textContent).toBe("수동 업데이트");
    expect(screen.getByTestId("provider-usage-source-support-beta").textContent).toBe(
      "계정별 사용량 미지원",
    );
    expect(screen.getByTestId("provider-check-interval-beta").textContent).toContain("300초");
    expect(getProviderContracts).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("provider-account-detail-btn-alpha-1"));
    expect((await screen.findByTestId("account-usage-source")).textContent).toContain("공식 CLI");

    act(() => {
      useComposerDraftAuthEpoch.setState(2);
    });
    await waitFor(() => expect(getProviderContracts).toHaveBeenCalledTimes(2));
  });

  it("keeps AddAccountDialog submittable with cached contracts when a refetch fails", async () => {
    const base = createMockClient();
    const getProviderContracts = vi
      .fn()
      .mockResolvedValueOnce({
        knownProviderIds: ["alpha"],
        defaultSkillTransport: "host" as const,
        contracts: [],
      })
      .mockRejectedValueOnce(new Error("temporary network error"));
    const client = {
      ...base,
      diagnostics: {
        ...base.diagnostics,
        getProviderContracts,
      },
      providerAccounts: {
        ...base.providerAccounts,
        list: async () => ({
          accounts: [makeAccount("alpha-1", "alpha", 1)],
          hostKind: "local_mac" as const,
          isBOff: false,
          loginSessionSupported: true,
          accountCapabilitiesByProvider: {},
        }),
      },
    };
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const baseSnapshot = await base.getSnapshot();
    queryClient.setQueryData(["snapshot"], {
      ...baseSnapshot,
      providers: [
        {
          id: "alpha",
          displayName: "Alpha CLI",
          enabled: true,
          capabilities: {
            officialLogin: true,
            identityVerification: true,
            isolatedMultiProfile: true,
            individualLogout: true,
            concurrentMultiAccount: true,
          },
        },
      ],
      capabilities: {
        schema: 1,
        items: { "providers.multi_account_login": { state: "available" } },
      },
    });
    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <ProviderAccountsSettings />
        </ClientProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => expect(getProviderContracts).toHaveBeenCalledTimes(1));
    await act(async () => {
      await queryClient.refetchQueries({
        queryKey: ["diagnostics", "provider-contracts", "catalog", 1],
      });
    });
    expect(await screen.findByTestId("provider-contracts-error")).toBeTruthy();

    fireEvent.click(screen.getByTestId("add-account-provider-alpha"));
    const dialog = await screen.findByTestId("add-account-dialog");
    expect(within(dialog).queryByTestId("add-account-contracts-error")).toBeNull();
    fireEvent.change(within(dialog).getByLabelText("계정 이름 (필수)"), {
      target: { value: "업무용" },
    });
    expect(
      (within(dialog).getByRole("button", { name: "추가" }) as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it.each(["ko", "en"] as const)(
    "%s recovers host auth cleanly on UnauthorizedScreen without showing CLI login or auto-resending",
    async (language) => {
      const previous = useLocaleStore.getState().language;
      useLocaleStore.getState().setLanguage(language);
      try {
        useConnectionStore.getState().setAuth("unauthorized");
        const fetchSpy = vi
          .spyOn(globalThis, "fetch")
          .mockResolvedValueOnce(
            new Response(JSON.stringify({ error: "unauthorized" }), { status: 401 }),
          )
          .mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), { status: 200 }));

        render(<UnauthorizedScreen />);
        expect(screen.queryByText(/claude auth login|codex login/i)).toBeNull();

        fireEvent.click(screen.getByTestId("host-reconnect-recheck-btn"));
        expect((await screen.findByTestId("host-reconnect-status")).textContent).toContain(
          language === "ko" ? "만료" : "expired",
        );
        expect(useConnectionStore.getState().auth).toBe("unauthorized");

        fireEvent.click(screen.getByTestId("host-reconnect-recheck-btn"));
        await waitFor(() => expect(useConnectionStore.getState().auth).toBe("ok"));
        expect(fetchSpy).toHaveBeenCalledTimes(2);
      } finally {
        useLocaleStore.getState().setLanguage(previous);
      }
    },
  );

  it("accepts new-session switch-account response with preservedSourceSessionId and ignores legacy failover toast", async () => {
    const now = "2026-12-20T05:05:00.000Z";
    const newSession = {
      id: "sess-new",
      role: "agent",
      projectId: "proj-1",
      parentSessionId: null,
      title: "새 대화",
      startedBy: { kind: "user" },
      purpose: "chat",
      workKey: "chat:sess-new",
      scope: { projectId: "proj-1", files: [], summary: "project" },
      progress: {
        text: "idle",
        at: now,
      },
      provider: "codex",
      accountId: "cx2",
      model: null,
      effort: null,
      autonomy: "supervised",
      planMode: false,
      rootThreadId: "thread-1",
      status: "idle",
      cwd: "/tmp/proj-1",
      worktreePath: null,
      branch: null,
      baseBranch: null,
      issue: null,
      pr: null,
      resumeToken: null,
      runnerId: null,
      automationRunId: null,
      createdAt: now,
      updatedAt: now,
      endedAt: null,
      archivedAt: null,
    } as unknown as Session;
    const fakeHttp = {
      call: vi.fn(),
      get: vi.fn(),
      post: vi.fn().mockImplementation(async (_path, _body, parse) =>
        parse({
          session: newSession,
          switchedFromAccountId: "cx1",
          accountId: "cx2",
          autoSwitchOnLimit: false,
          turn: null,
          preservedSourceSessionId: "sess-old",
        }),
      ),
      raw: vi.fn(),
    } as unknown as Fetcher;

    const api = httpSessionConflictApi(fakeHttp);
    const switched = await api.setSessionAccount("sess-old", "cx2", { startNewSession: true });
    expect(switched.id).toBe("sess-new");
    expect(switched.accountId).toBe("cx2");

    const accountsApi = createHttpProviderAccountsApi(fakeHttp);
    expect(typeof accountsApi.getImpact).toBe("function");
    expect(typeof accountsApi.logout).toBe("function");

    const client = createMockClient();
    const queryClient = setupQueryClient(makeSnapshot());
    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <LiveEffects />
          <Toaster />
        </ClientProvider>
      </QueryClientProvider>,
    );
    act(() => {
      for (const listener of mocks.liveListeners) {
        listener({
          seq: 1,
          ts: "2026-12-20T05:00:00.000Z",
          type: "provider.failover",
          payload: {
            fromProvider: "codex",
            toProvider: "codex",
            fromAccountId: "cx1",
            toAccountId: "cx2",
            reason: "rate_limit",
            sessionId: "sess-old",
          },
        } as unknown as EventEnvelope);
      }
    });
    expect(screen.queryByText(/자동 전환/)).toBeNull();
  });

  it("classifies server failureClass verdicts and formats isolated login commands safely", () => {
    const expired = makeAccount("cl2", "claude", 2, {
      verificationState: "needs_login",
      failureClass: "cli_auth_expired",
    });
    const transient = makeAccount("cl1", "claude", 1, {
      failureClass: "auth_check_delayed",
    });
    const mismatch = makeAccount("cx1", "codex", 1, {
      failureClass: "account_org_mismatch",
    });

    const expGuide = classifyAccountRecovery(expired, "Claude", [transient, expired]);
    expect(expGuide?.kind).toBe("login_expired");
    expect(expGuide?.allowCliRelogin).toBe(true);
    expect(expGuide?.title).toContain("Claude · 계정 2");

    const trGuide = classifyAccountRecovery(transient, "Claude", [transient, expired]);
    expect(trGuide?.kind).toBe("transient");
    expect(trGuide?.allowCliRelogin).toBe(false);

    const mmGuide = classifyAccountRecovery(mismatch, "Codex", [mismatch]);
    expect(mmGuide?.kind).toBe("account_mismatch");
    expect(mmGuide?.allowCliRelogin).toBe(false);

    expect(
      formatIsolatedLoginCommand({
        accountId: "cl2",
        command: "claude auth login",
        argv: ["claude", "auth", "login"],
        envKeys: ["CLAUDE_CONFIG_DIR"],
        env: { CLAUDE_CONFIG_DIR: "/tmp/my profile" },
        cwd: "/tmp/my profile",
        profileDir: "/tmp/my profile",
      }),
    ).toBe("CLAUDE_CONFIG_DIR='/tmp/my profile' claude auth login");
  });

  it("displays paired limiting remaining percent, reset time, and measured time without client recalculation or legacy reset pairing", async () => {
    const nowMs = Date.parse("2026-12-22T10:00:00.000Z");
    vi.useFakeTimers({ toFake: ["Date"], now: nowMs });
    const pairedAccount = makeAccount("cx-paired", "codex", 1, {
      alias: "계정 A",
      worstRemainingPercent: 10,
      resetsAt: "2026-12-22T23:00:00.000Z",
    });
    pairedAccount.status.quotaSnapshot = {
      ...pairedAccount.status.quotaSnapshot,
      limitingWindowId: "weekly",
      limitingRemainingPercent: 10,
      limitingResetsAt: "2026-12-22T23:00:00.000Z",
      limitingUsedPercentAt: "2026-12-22T09:42:00.000Z",
      earliestResetsAt: "2026-12-22T16:00:00.000Z",
      authGeneration: 2,
      windows: [
        {
          provider: "codex",
          accountId: "cx-paired",
          windowId: "5h",
          label: "5h",
          status: "ok",
          usedPercent: 20,
          usedPercentAt: "2026-12-22T09:42:00.000Z",
          resetsAt: "2026-12-22T18:00:00.000Z",
          observedAt: "2026-12-22T09:42:00.000Z",
          stale: false,
        },
        {
          provider: "codex",
          accountId: "cx-paired",
          windowId: "weekly",
          label: "weekly",
          status: "warning",
          usedPercent: 90,
          usedPercentAt: "2026-12-22T09:42:00.000Z",
          resetsAt: "2026-12-22T23:00:00.000Z",
          observedAt: "2026-12-22T09:42:00.000Z",
          stale: false,
        },
      ],
    };

    const pairedSummary = accountQuotaSummary(pairedAccount, nowMs);
    expect(pairedSummary.remainingPercent).toBe(10);
    expect(pairedSummary.limitingWindowId).toBe("weekly");
    expect(pairedSummary.limitingResetsAt).toBe("2026-12-22T23:00:00.000Z");
    expect(pairedSummary.earliestResetsAt).toBe("2026-12-22T16:00:00.000Z");
    expect(pairedSummary.hasPairedLimitingSummary).toBe(true);

    const restrictedUnmeasured = makeAccount("cx-restricted", "codex", 2, {
      alias: "계정 B",
      worstRemainingPercent: null,
      resetsAt: null,
    });
    restrictedUnmeasured.status.quotaSnapshot = {
      ...restrictedUnmeasured.status.quotaSnapshot,
      status: "restricted",
      limitingWindowId: null,
      limitingRemainingPercent: null,
      limitingResetsAt: null,
      limitingUsedPercentAt: null,
      earliestResetsAt: null,
      authGeneration: 1,
    };
    const restrictedSummary = accountQuotaSummary(restrictedUnmeasured, nowMs);
    expect(restrictedSummary.remainingPercent).toBeNull();
    expect(restrictedSummary.isLimited).toBe(true);
    expect(restrictedSummary.isRestricted).toBe(true);

    const staleAccount = makeAccount("cx-stale", "codex", 3, {
      alias: "계정 C",
      worstRemainingPercent: 45,
      resetsAt: "2026-12-22T23:00:00.000Z",
    });
    staleAccount.status.quotaSnapshot = {
      ...staleAccount.status.quotaSnapshot,
      status: "stale",
      limitingWindowId: null,
      limitingRemainingPercent: null,
      limitingResetsAt: null,
      limitingUsedPercentAt: "2026-12-22T06:10:00.000Z",
      earliestResetsAt: null,
      authGeneration: 1,
    };
    const staleSummary = accountQuotaSummary(staleAccount, nowMs);
    expect(staleSummary.isStaleOrExpired).toBe(true);
    expect(staleSummary.remainingPercent).toBeNull();
    expect(staleSummary.limitingUsedPercentAt).toBe("2026-12-22T06:10:00.000Z");

    const legacyAccount = makeAccount("cx-legacy", "codex", 4, {
      alias: "계정 D",
      worstRemainingPercent: 42,
      resetsAt: "2026-12-22T18:00:00.000Z",
    });
    const legacySummary = accountQuotaSummary(legacyAccount, nowMs);
    expect(legacySummary.remainingPercent).toBe(42);
    expect(legacySummary.hasPairedLimitingSummary).toBe(false);
    expect(legacySummary.limitingResetsAt).toBeNull();
    expect(legacySummary.limitingWindowId).toBeNull();

    const atomicAccount = makeAccount("cx-atomic", "codex", 5, {
      alias: "계정 E",
      worstRemainingPercent: 10,
      resetsAt: null,
    });
    atomicAccount.status.quotaSnapshot = {
      ...atomicAccount.status.quotaSnapshot,
      limitingWindowId: "weekly",
      limitingRemainingPercent: 10,
      limitingResetsAt: null,
      limitingUsedPercentAt: null,
      earliestResetsAt: null,
      authGeneration: 2,
    };
    atomicAccount.status.usage = {
      dataSource: "official_cli",
      fetchedAt: "2026-12-22T09:00:00.000Z",
      nextFetchAllowedAt: "2026-12-22T09:01:00.000Z",
      resetsAt: "2026-12-22T18:00:00.000Z",
      validity: "fresh",
      unavailableReason: null,
      limitingWindowId: "5h",
      limitingRemainingPercent: 80,
      limitingResetsAt: "2026-12-22T18:00:00.000Z",
      limitingUsedPercentAt: "2026-12-22T09:00:00.000Z",
      earliestResetsAt: "2026-12-22T18:00:00.000Z",
      authGeneration: 1,
    };
    const atomicSummary = accountQuotaSummary(atomicAccount, nowMs);
    expect(atomicSummary.limitingWindowId).toBe("weekly");
    expect(atomicSummary.remainingPercent).toBe(10);
    expect(atomicSummary.limitingResetsAt).toBeNull();
    expect(atomicSummary.limitingUsedPercentAt).toBeNull();

    const limitedWithStalePct = makeAccount("cx-limited-stale", "codex", 6, {
      alias: "계정 F",
      worstRemainingPercent: 80,
      quotaStatus: "limited",
    });
    const limitedStaleSummary = accountQuotaSummary(limitedWithStalePct, nowMs);
    expect(limitedStaleSummary.isLimited).toBe(true);
    expect(limitedStaleSummary.remainingPercent).toBeNull();

    const accounts = [pairedAccount, restrictedUnmeasured, staleAccount, legacyAccount];
    const client = createMockClient();
    client.providerAccounts.list = vi.fn().mockResolvedValue({
      accounts,
      hostKind: "local_mac",
      isBOff: false,
    });
    const baseSnap = makeSnapshot();
    const snap: Snapshot = {
      ...baseSnap,
      projects: [makeProject("proj-1", "샘플 프로젝트", { codex: "cx-paired" })],
      runner: {
        ...baseSnap.runner,
        providers: [makeProviderInfo("codex", "Codex")],
      },
      settings: defaultSettings(),
    };
    const queryClient = setupQueryClient(snap);

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <ProviderSettings />
          <Toaster />
        </ClientProvider>
      </QueryClientProvider>,
    );

    const pairedRow = await screen.findByTestId("provider-account-row-cx-paired");
    expect(pairedRow.textContent).toContain("남은 사용량 10%");
    expect(pairedRow.textContent).toContain("주간 한도");
    expect(pairedRow.textContent).toContain("초기화");
    expect(pairedRow.textContent).toContain("측정");

    const staleRow = screen.getByTestId("provider-account-row-cx-stale");
    expect(staleRow.textContent).toContain("사용량 정보가 오래되었습니다");
    expect(staleRow.textContent).toContain("마지막 측정");

    const legacyRow = screen.getByTestId("provider-account-row-cx-legacy");
    expect(legacyRow.textContent).toContain("남은 사용량 42%");
    expect(legacyRow.textContent).not.toContain("초기화");

    expect(screen.queryByTestId("account-failover-section")).toBeNull();
    expect(screen.queryByTestId("provider-headroom")).toBeNull();
    expect(screen.queryByTestId("compare-headroom-btn")).toBeNull();
  });

  it("decodes legacy failover settings payloads without obsolete fields", () => {
    const defaults = defaultProviderFailoverSettingsState();
    expect(defaults.autoFailoverScopes).toEqual({ bots: false, sessions: false });
    expect("failoverChain" in defaults).toBe(false);
    expect("returnOnReset" in defaults).toBe(false);

    const decoded = decodeFailoverSettings({
      providers: {
        autoSwitchOnLimit: false,
        returnOnReset: false,
        failoverChain: [{ provider: "claude", model: "claude-sonnet-4-6" }],
        autoFailoverScopes: {
          roles: false,
          bots: false,
          sessions: true,
          afPreStart: false,
        },
        accountFailover: {
          claude: { autoSwitchOnLimit: false, backupAccountIds: ["acct-b"] },
        },
      },
    });
    expect(decoded.autoSwitchOnLimit).toBe(false);
    expect(decoded.autoFailoverScopes).toEqual({ bots: false, sessions: true });
    expect(decoded.accountFailover.claude).toEqual({
      autoSwitchOnLimit: false,
      backupAccountIds: ["acct-b"],
      ownerAutoRotate: false,
      proactiveSwitchRemainingPct: null,
    });
    expect("failoverChain" in decoded).toBe(false);
    expect("returnOnReset" in decoded).toBe(false);
    expect("roles" in decoded.autoFailoverScopes).toBe(false);
    expect("afPreStart" in decoded.autoFailoverScopes).toBe(false);
  });
});
