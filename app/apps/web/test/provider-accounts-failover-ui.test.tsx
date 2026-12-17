import {
  defaultSettings,
  type EventEnvelope,
  type ProviderAccountWithStatus,
  type Snapshot,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { Toaster } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AddAccountDialog } from "@/components/settings/add-account-dialog";
import { FailoverChainEditor } from "@/components/settings/failover-chain-editor";
import {
  formatIsolatedLoginCommand,
  ProviderAccountsSettings,
} from "@/components/settings/provider-accounts";
import { AmbientStatusFooter } from "@/components/shell/ambient-bar";
import { LiveEffects } from "@/components/shell/live-effects";
import { ClientProvider } from "@/lib/api";
import type { Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import {
  accountQuotaSummary,
  beginAccountFailoverPatch,
  commitAccountFailoverPatch,
  createAccountFailoverSyncState,
  createHttpProviderAccountsApi,
  decodeFailoverSettings,
  defaultAccountFailoverSettings,
  defaultProviderFailoverSettingsState,
  failoverSettingsKey,
  type ProviderFailoverSettingsState,
  rollbackAccountFailoverPatch,
  sortBackupCandidates,
  syncAccountFailoverFromServer,
} from "@/lib/api/provider-accounts-api";
import { snapshot } from "./attention-fixtures";

const mocks = vi.hoisted(() => ({
  liveListeners: new Set<(env: EventEnvelope) => void>(),
  snap: null as Snapshot | null,
}));

vi.mock("@tanstack/react-router", () => ({
  Link: ({ children, to, ...props }: { children: React.ReactNode; to: string }) => (
    <a href={to} {...props}>
      {children}
    </a>
  ),
  useNavigate: () => vi.fn(),
  useRouterState: () => "/settings",
}));

vi.mock("@/lib/realtime", () => ({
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
  mocks.liveListeners.clear();
  mocks.snap = null;
});

function makeAccountsFixture(): ProviderAccountWithStatus[] {
  const now = "2026-11-27T00:00:00.000Z";
  return [
    {
      account: {
        id: "acct_personal",
        providerKind: "claude",
        label: "Claude 개인",
        authMode: "subscription_cli",
        profileIsolation: "isolated_dir",
        profileDir: "/tmp/synthetic/acct_personal",
        vaultSecretRef: null,
        endpointUrl: null,
        enabled: true,
        priority: 0,
        defaultModel: "claude-sonnet-4-6",
        defaultEffort: null,
        createdAt: now,
        updatedAt: now,
        archivedAt: null,
      },
      status: {
        accountId: "acct_personal",
        authState: "ready",
        accountEmail: "personal@example.com",
        loginExpiresAt: null,
        quotaSnapshot: {
          windows: [],
          worstRemainingPercent: 12,
          status: "warning",
          resetsAt: null,
        },
        cooldownUntil: null,
        lastCheckedAt: now,
        hostCompatibility: "local_only",
        errorMessage: null,
      },
    },
    {
      account: {
        id: "acct_work",
        providerKind: "claude",
        label: "Claude 회사",
        authMode: "api_key",
        profileIsolation: "host_default",
        profileDir: null,
        vaultSecretRef: "vault:provider-account.acct_work.apiKey",
        endpointUrl: null,
        enabled: true,
        priority: 1,
        defaultModel: "claude-opus-4-6",
        defaultEffort: null,
        createdAt: now,
        updatedAt: now,
        archivedAt: null,
      },
      status: {
        accountId: "acct_work",
        authState: "ready",
        accountEmail: null,
        loginExpiresAt: null,
        quotaSnapshot: { windows: [], worstRemainingPercent: 88, status: "ok", resetsAt: null },
        cooldownUntil: null,
        lastCheckedAt: now,
        hostCompatibility: "local_and_cloud",
        errorMessage: null,
      },
    },
  ];
}

function makeRawServerAccount(
  id: string,
  providerKind: string,
  label: string,
  authMode: "subscription_cli" | "api_key" | "local_none",
  profileIsolation: "isolated_dir" | "host_default",
) {
  const now = "2026-12-07T00:00:00.000Z";
  return {
    id,
    account: {
      id,
      providerKind,
      label,
      authMode,
      profileIsolation,
      profileDir: profileIsolation === "isolated_dir" ? `profiles/${id}` : null,
      vaultSecretRef: authMode === "api_key" ? `vault:provider_account_${id}` : null,
      endpointUrl: null,
      enabled: true,
      priority: 0,
      defaultModel: null,
      defaultEffort: null,
      createdAt: now,
      updatedAt: now,
      archivedAt: null,
    },
    status: {
      accountId: id,
      authState: authMode === "api_key" ? "ready" : "ready",
      accountEmail: null,
      loginExpiresAt: null,
      quotaSnapshot: {
        windows: [],
        worstRemainingPercent: null,
        status: "unknown",
        resetsAt: null,
      },
      cooldownUntil: null,
      lastCheckedAt: now,
      hostCompatibility: "local_and_cloud",
      errorMessage: null,
    },
  };
}

describe("Provider accounts & quota failover Web UI", () => {
  it("shows the highest priority enabled, unarchived account with matching status without reordering the list", async () => {
    const factory = (id: string, priority: number) => {
      const [row] = makeAccountsFixture();
      if (!row) throw new Error("Missing provider account fixture");
      row.account.id = id;
      row.account.label = id;
      row.status.accountId = id;
      row.account.priority = priority;
      return row;
    };
    const disabled = factory("비활성", 0);
    disabled.account.enabled = false;
    const archived = factory("보관", 1);
    const mixed = factory("다른 상태", 2);
    mixed.status.accountId = "A";
    archived.account.archivedAt = archived.account.createdAt;
    const blocked = factory("제외한 프로바이더", 0);
    blocked.account.providerKind = "codex";
    const accounts = [
      disabled,
      archived,
      mixed,
      blocked,
      factory("후순위", 4),
      factory("우선순위", 3),
    ];
    const client = createMockClient();
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={qc}>
        <ClientProvider
          client={{
            ...client,
            providerAccounts: {
              ...client.providerAccounts,
              list: async () => ({ accounts, hostKind: "local_mac" as const, isBOff: false }),
            },
          }}
        >
          <ProviderAccountsSettings disabledProviders={new Set(["codex"])} />
        </ClientProvider>
      </QueryClientProvider>,
    );
    expect(await screen.findByText("Claude · 우선순위")).toBeTruthy();
    expect(screen.queryByText("Claude · 다른 상태")).toBeNull();
    expect(screen.queryByText("Codex · 제외한 프로바이더")).toBeNull();
    expect(
      screen.getByTestId("provider-accounts-list").firstElementChild?.getAttribute("data-testid"),
    ).toBe("provider-account-row-비활성");
  });

  it("lists accounts with isolated quota percentages and edits failover chain", async () => {
    const baseClient = createMockClient();
    const accounts = makeAccountsFixture();
    const updatedSettings = vi.fn(async (patch) => {
      const merged = {
        ...defaultSettings(),
        providers: { ...defaultSettings().providers, ...(patch.providers ?? {}) },
      };
      return merged;
    });
    const client = {
      ...baseClient,
      updateSettings: updatedSettings,
      providerAccounts: {
        ...baseClient.providerAccounts,
        list: async () => ({ accounts, hostKind: "local_mac" as const, isBOff: false }),
      },
    };
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const snap = snapshot(1, []);
    qc.setQueryData(["snapshot"], snap);

    render(
      <QueryClientProvider client={qc}>
        <ClientProvider client={client}>
          <ProviderAccountsSettings />
          <FailoverChainEditor />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(await screen.findByText("Claude 개인")).toBeTruthy();
    expect(screen.getByText("Claude 회사")).toBeTruthy();
    expect(screen.getByText("잔여 한도 12%")).toBeTruthy();
    expect(screen.getByText("잔여 한도 88%")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /체인에 추가/ }));
    await waitFor(() => {
      expect(updatedSettings).toHaveBeenCalled();
    });
  });

  it("shows separate per-account quota meters in statusbar and lift-3 toast on provider.failover", async () => {
    const baseClient = createMockClient();
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const snap = snapshot(1, []);
    qc.setQueryData(["snapshot"], snap);
    qc.setQueryData(["usage", "limits"], {
      windows: [
        {
          provider: "claude",
          accountId: "acct_personal",
          accountLabel: "Claude 개인",
          windowId: "5h",
          label: "5h",
          status: "limited",
          usedPercent: 100,
          usedPercentAt: "2026-11-27T00:00:00.000Z",
          resetsAt: new Date(Date.now() + 7_200_000).toISOString(),
          observedAt: "2026-11-27T00:00:00.000Z",
          stale: false,
        },
        {
          provider: "claude",
          accountId: "acct_work",
          accountLabel: "Claude 회사",
          windowId: "5h",
          label: "5h",
          status: "ok",
          usedPercent: 10,
          usedPercentAt: "2026-11-27T00:00:00.000Z",
          resetsAt: new Date(Date.now() + 10_800_000).toISOString(),
          observedAt: "2026-11-27T00:00:00.000Z",
          stale: false,
        },
      ],
      warnPercent: 80,
      billing: {},
    });

    render(
      <QueryClientProvider client={qc}>
        <ClientProvider client={baseClient}>
          <Toaster />
          <LiveEffects />
          <AmbientStatusFooter enableLiveQuota={false} />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(screen.getByTestId("statusbar-quota-claude").textContent).toContain(
      "Claude · Claude 개인",
    );
    expect(screen.getByTestId("statusbar-quota-account-acct_work").textContent).toContain(
      "Claude · Claude 회사",
    );

    act(() => {
      const env: EventEnvelope = {
        seq: 99,
        ts: "2026-11-27T00:10:00.000Z",
        type: "provider.failover",
        sessionId: null,
        payload: {
          scope: "bot",
          reason: "usage_limit",
          from: { provider: "claude", accountId: "acct_personal", accountLabel: "Claude 개인" },
          to: { provider: "claude", accountId: "acct_work", accountLabel: "Claude 회사" },
          resetsAt: "2026-11-27T02:00:00.000Z",
          targetId: "bot:main",
          projectId: null,
        },
      };
      for (const listener of mocks.liveListeners) listener(env);
    });

    expect(await screen.findByText("사용량 한도로 자동 전환됨")).toBeTruthy();
    expect(screen.getByTestId("statusbar-failover-pill").textContent).toContain(
      "전환됨: Claude 개인 → Claude 회사",
    );
  });

  it("renders not_connected accounts with neutral badge, disconnected copy, and excludes from failover chain", async () => {
    const baseClient = createMockClient();
    const baseAccounts = makeAccountsFixture();
    const now = "2026-11-28T00:00:00.000Z";
    const accounts: ProviderAccountWithStatus[] = [
      baseAccounts[0] as ProviderAccountWithStatus,
      {
        account: {
          id: "default:opencode",
          providerKind: "opencode",
          label: "OpenCode (기본)",
          authMode: "subscription_cli",
          profileIsolation: "host_default",
          profileDir: null,
          vaultSecretRef: null,
          endpointUrl: null,
          enabled: true,
          priority: 1,
          defaultModel: null,
          defaultEffort: null,
          createdAt: now,
          updatedAt: now,
          archivedAt: null,
        },
        status: {
          accountId: "default:opencode",
          authState: "not_connected",
          accountEmail: null,
          loginExpiresAt: null,
          quotaSnapshot: { windows: [], worstRemainingPercent: null, status: "ok", resetsAt: null },
          cooldownUntil: null,
          lastCheckedAt: now,
          hostCompatibility: "local_only",
          errorMessage: null,
        },
      },
    ];
    const client = {
      ...baseClient,
      providerAccounts: {
        ...baseClient.providerAccounts,
        list: async () => ({ accounts, hostKind: "local_mac" as const, isBOff: false }),
      },
    };
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    qc.setQueryData(["snapshot"], snapshot(1, []));

    render(
      <QueryClientProvider client={qc}>
        <ClientProvider client={client}>
          <ProviderAccountsSettings />
          <FailoverChainEditor />
        </ClientProvider>
      </QueryClientProvider>,
    );

    const openCodeRow = await screen.findByTestId("provider-account-row-default:opencode");
    expect(openCodeRow.textContent).toContain("연결 안 함");
    expect(openCodeRow.textContent).toContain("연결되지 않음");
    expect(openCodeRow.textContent).not.toContain("오류");

    const badge = screen.getByText("연결 안 함");
    expect((badge as HTMLElement).style.color).toBe("var(--idle)");

    const select = screen.getByLabelText("추가할 계정 선택") as HTMLSelectElement;
    const optionValues = Array.from(select.options).map((o) => o.value);
    expect(optionValues).toEqual(["acct_personal"]);
  });

  it("G-17: AddAccountDialog sends profileIsolation=isolated_dir only for subscription_cli", async () => {
    const baseClient = createMockClient();
    const createSpy = vi.fn(baseClient.providerAccounts.create);
    const client = {
      ...baseClient,
      providerAccounts: { ...baseClient.providerAccounts, create: createSpy },
    };
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });

    render(
      <QueryClientProvider client={qc}>
        <ClientProvider client={client}>
          <AddAccountDialog
            open={true}
            onOpenChange={() => {}}
            hostKind="local_mac"
            onCreated={() => {}}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );

    fireEvent.change(screen.getByLabelText("계정 이름"), { target: { value: "Claude Isolated" } });
    fireEvent.click(screen.getByRole("button", { name: "추가" }));
    await waitFor(() => {
      expect(createSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          providerKind: "claude",
          label: "Claude Isolated",
          authMode: "subscription_cli",
          profileIsolation: "isolated_dir",
        }),
      );
    });

    fireEvent.change(screen.getByLabelText("인증 방식"), { target: { value: "api_key" } });
    fireEvent.change(screen.getByLabelText("계정 이름"), { target: { value: "Claude API" } });
    fireEvent.change(screen.getByLabelText("API 키"), {
      target: { value: "sk-ant-synthetic-g17" },
    });
    fireEvent.click(screen.getByRole("button", { name: "추가" }));
    await waitFor(() => {
      expect(createSpy).toHaveBeenLastCalledWith(
        expect.objectContaining({
          providerKind: "claude",
          label: "Claude API",
          authMode: "api_key",
          apiKey: "sk-ant-synthetic-g17",
        }),
      );
    });
    const apiCallArg = createSpy.mock.calls.at(-1)?.[0];
    expect(apiCallArg).not.toHaveProperty("profileIsolation");
  });

  it("decodes live server responses, { ok, data } envelopes, probe ok=false, and failover settings", async () => {
    const calls: Array<{ method: string; path: string; body: unknown }> = [];
    const rawCli = makeRawServerAccount(
      "acct_live_1",
      "claude",
      "Claude Live",
      "subscription_cli",
      "isolated_dir",
    );
    const fetcher: Fetcher = {
      async call(method, path, body, parse) {
        calls.push({ method, path, body });
        let raw: unknown;
        if (method === "GET" && path === "/provider-accounts") {
          raw = {
            ok: true,
            data: { accounts: [rawCli], hostKind: "local_mac", isBOff: false },
          };
        } else if (method === "POST" && path === "/provider-accounts") {
          raw = rawCli;
        } else if (method === "PATCH" && path === "/provider-accounts/acct_live_1") {
          raw = { ok: true, data: rawCli };
        } else if (method === "POST" && path === "/provider-accounts/reorder") {
          raw = { accounts: [rawCli], hostKind: "local_mac", isBOff: false };
        } else if (
          method === "POST" &&
          path === "/provider-accounts/acct_live_1/probe?refresh=manual"
        ) {
          raw = { ...rawCli, ok: false };
        } else if (method === "POST" && path === "/provider-accounts/acct_live_1/login-command") {
          raw = {
            ok: true,
            data: {
              accountId: "acct_live_1",
              command: "claude auth login",
              argv: ["claude", "auth", "login"],
              envKeys: ["CLAUDE_CONFIG_DIR"],
              env: { CLAUDE_CONFIG_DIR: "/tmp/synthetic/profiles/acct_live_1" },
              cwd: "/tmp/synthetic/profiles/acct_live_1",
              profileDir: "/tmp/synthetic/profiles/acct_live_1",
            },
          };
        } else if (method === "GET" && path === "/settings") {
          raw = {
            ok: true,
            data: {
              providers: {
                autoSwitchOnLimit: true,
                returnOnReset: false,
                autoFailoverScopes: { roles: true, bots: false, sessions: true, afPreStart: false },
                failoverChain: [],
                accountFailover: {
                  claude: {
                    autoSwitchOnLimit: true,
                    backupAccountIds: ["acct_live_1", "acct_live_1"],
                  },
                  codex: { autoSwitchOnLimit: false, backupAccountIds: [] },
                  agy: { autoSwitchOnLimit: false, backupAccountIds: [] },
                },
              },
            },
          };
        } else if (method === "PATCH" && path === "/settings") {
          raw = {
            providers: {
              autoSwitchOnLimit: true,
              returnOnReset: true,
              autoFailoverScopes: { roles: true, bots: true, sessions: true, afPreStart: true },
              failoverChain: [],
              accountFailover: {
                claude: { autoSwitchOnLimit: true, backupAccountIds: ["acct_live_1"] },
                codex: { autoSwitchOnLimit: true, backupAccountIds: [] },
                agy: { autoSwitchOnLimit: false, backupAccountIds: [] },
              },
            },
          };
        } else if (method === "GET" && path === "/usage/limits") {
          raw = {
            ok: true,
            data: {
              windows: [
                {
                  provider: "codex",
                  accountId: "acct_c1",
                  accountLabel: "Codex 1",
                  windowId: "5h",
                  label: "5h",
                  status: "stale",
                  usedPercent: 95,
                  resetsAt: "2026-12-07T02:00:00.000Z",
                  observedAt: "2026-12-07T00:00:00.000Z",
                },
              ],
              warnPercent: 80,
              billing: {},
            },
          };
        } else {
          raw = { ok: false, error: { message: "boom" } };
        }
        return parse ? parse(raw) : (raw as never);
      },
      get: (path, parse) => fetcher.call("GET", path, undefined, parse),
      post: (path, body, parse) => fetcher.call("POST", path, body ?? {}, parse),
      raw: async () => new Response(),
    };

    const api = createHttpProviderAccountsApi(fetcher);
    const listed = await api.list();
    expect(listed.accounts[0]?.status.quotaSnapshot.status).toBe("ok");

    const created = await api.create({
      providerKind: "claude",
      label: "Claude Live",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
    });
    expect(created.account.id).toBe("acct_live_1");

    const updated = await api.update("acct_live_1", { enabled: false });
    expect(updated.account.id).toBe("acct_live_1");

    const reordered = await api.reorder(["acct_live_1"]);
    expect(reordered).toHaveLength(1);
    expect(calls.find((c) => c.path === "/provider-accounts/reorder")?.body).toEqual({
      orderedIds: ["acct_live_1"],
    });

    const probed = await api.probe("acct_live_1", { refresh: "manual" });
    expect(probed.account.id).toBe("acct_live_1");

    const loginCmd = await api.loginCommand("acct_live_1");
    expect(formatIsolatedLoginCommand(loginCmd)).toBe(
      "CLAUDE_CONFIG_DIR=/tmp/synthetic/profiles/acct_live_1 claude auth login",
    );

    const fsState = await api.getFailoverSettings();
    expect(fsState.returnOnReset).toBe(false);
    expect(fsState.autoFailoverScopes.bots).toBe(false);
    expect(fsState.accountFailover.claude).toEqual({
      autoSwitchOnLimit: true,
      backupAccountIds: ["acct_live_1"],
    });
    expect(fsState.accountFailover.codex.autoSwitchOnLimit).toBe(false);

    const patched = await api.updateAccountFailover("codex", { autoSwitchOnLimit: true });
    expect(patched.accountFailover.codex.autoSwitchOnLimit).toBe(true);
    expect(calls.at(-1)?.body).toEqual({
      providers: { accountFailover: { codex: { autoSwitchOnLimit: true } } },
    });

    const limits = await api.getUsageLimits();
    expect(limits.windows[0]?.status).toBe("ok");
    expect(limits.windows[0]?.stale).toBe(true);

    const legacyOnly = decodeFailoverSettings({
      providers: { autoSwitchOnLimit: true, returnOnReset: true },
    });
    expect(legacyOnly.accountFailover).toEqual(defaultAccountFailoverSettings());
    await expect(api.remove("unknown")).rejects.toThrow("boom");
  });

  it("toggles per-provider accountFailover, rolls back on error, sorts candidates by quota, and hides toggles when isBOff", async () => {
    const baseClient = createMockClient();
    const base = makeAccountsFixture();
    const first = base[0];
    if (!first) throw new Error("missing fixture");
    const claudeBackup: ProviderAccountWithStatus = {
      account: {
        ...first.account,
        id: "acct_backup",
        label: "Claude 백업",
        priority: 1,
      },
      status: {
        ...first.status,
        accountId: "acct_backup",
        quotaSnapshot: { windows: [], worstRemainingPercent: 76, status: "ok", resetsAt: null },
      },
    };
    const claudeLimited: ProviderAccountWithStatus = {
      account: {
        ...first.account,
        id: "acct_limited",
        label: "Claude 소진",
        priority: 0,
      },
      status: {
        ...first.status,
        accountId: "acct_limited",
        quotaSnapshot: { windows: [], worstRemainingPercent: 0, status: "limited", resetsAt: null },
      },
    };

    const sorted = sortBackupCandidates([claudeLimited, claudeBackup], [], false);
    expect(sorted.map((c) => c.account.id)).toEqual(["acct_backup", "acct_limited"]);

    let shouldFail = false;
    const updateFailoverSpy = vi.fn(async (provider, patch) => {
      if (shouldFail) throw new Error("server rejected");
      const current = defaultProviderFailoverSettingsState();
      return {
        ...current,
        accountFailover: {
          ...current.accountFailover,
          [provider]: {
            autoSwitchOnLimit: patch.autoSwitchOnLimit ?? false,
            backupAccountIds: patch.backupAccountIds ?? [],
          },
        },
      };
    });

    const client = {
      ...baseClient,
      providerAccounts: {
        ...baseClient.providerAccounts,
        list: async () => ({
          accounts: [first, claudeLimited, claudeBackup],
          hostKind: "local_mac" as const,
          isBOff: false,
        }),
        updateAccountFailover: updateFailoverSpy,
      },
    };

    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    qc.setQueryData(["snapshot"], snapshot(1, []));

    const { rerender } = render(
      <QueryClientProvider client={qc}>
        <ClientProvider client={client}>
          <Toaster />
          <FailoverChainEditor />
        </ClientProvider>
      </QueryClientProvider>,
    );

    const claudeToggle = (await screen.findByTestId(
      "account-failover-toggle-claude",
    )) as HTMLButtonElement;
    expect(claudeToggle.getAttribute("aria-checked")).toBe("false");

    shouldFail = true;
    fireEvent.click(claudeToggle);
    expect(await screen.findByText("server rejected")).toBeTruthy();
    expect(claudeToggle.getAttribute("aria-checked")).toBe("false");

    shouldFail = false;
    fireEvent.click(claudeToggle);
    await waitFor(() => {
      expect(updateFailoverSpy).toHaveBeenLastCalledWith("claude", { autoSwitchOnLimit: true });
    });
    expect(claudeToggle.getAttribute("aria-checked")).toBe("true");

    const bOffClient = {
      ...client,
      providerAccounts: {
        ...client.providerAccounts,
        list: async () => ({
          accounts: [first],
          hostKind: "local_mac" as const,
          isBOff: true,
        }),
      },
    };
    const qcBOff = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    qcBOff.setQueryData(["snapshot"], snapshot(1, []));
    rerender(
      <QueryClientProvider client={qcBOff}>
        <ClientProvider client={bOffClient}>
          <FailoverChainEditor />
        </ClientProvider>
      </QueryClientProvider>,
    );
    expect(
      await screen.findByText(
        /안전 차단 모드에서 자동 백업 전환과 잔여량 정렬·배지가 비활성화되었습니다/,
      ),
    ).toBeTruthy();
    expect(screen.queryByTestId("account-failover-toggle-claude")).toBeNull();

    let sync = createAccountFailoverSyncState();
    const p1 = beginAccountFailoverPatch(sync, "claude", { autoSwitchOnLimit: true });
    sync = p1.state;
    const p2 = beginAccountFailoverPatch(sync, "agy", { backupAccountIds: ["a1"] });
    sync = p2.state;
    sync = syncAccountFailoverFromServer(sync, defaultAccountFailoverSettings());
    expect(sync.effective.claude.autoSwitchOnLimit).toBe(true);
    expect(sync.effective.agy.backupAccountIds).toEqual(["a1"]);
    sync = rollbackAccountFailoverPatch(sync, p1.seq);
    expect(sync.effective.claude.autoSwitchOnLimit).toBe(false);
    expect(sync.effective.agy.backupAccountIds).toEqual(["a1"]);
    sync = commitAccountFailoverPatch(sync, p2.seq, {
      ...defaultAccountFailoverSettings(),
      agy: { autoSwitchOnLimit: false, backupAccountIds: ["a1"] },
    });
    expect(sync.pending).toHaveLength(0);
    expect(sync.effective.agy.backupAccountIds).toEqual(["a1"]);
  });

  it("serializes rapid back-to-back accountFailover patches without stale cache overwrite", async () => {
    const baseClient = createMockClient();
    const base = makeAccountsFixture();
    let serverState = defaultProviderFailoverSettingsState();
    const deferredActions: Array<(rejectWith?: Error) => void> = [];
    const callOrder: string[] = [];

    const updateFailoverSpy = vi.fn(
      (
        provider: "claude" | "codex" | "agy",
        patch: { autoSwitchOnLimit?: boolean; backupAccountIds?: string[] },
      ) => {
        callOrder.push(provider);
        return new Promise<ProviderFailoverSettingsState>((resolve, reject) => {
          deferredActions.push((rejectWith) => {
            if (rejectWith) {
              reject(rejectWith);
              return;
            }
            serverState = {
              ...serverState,
              accountFailover: {
                ...serverState.accountFailover,
                [provider]: {
                  autoSwitchOnLimit:
                    patch.autoSwitchOnLimit ??
                    serverState.accountFailover[provider].autoSwitchOnLimit,
                  backupAccountIds:
                    patch.backupAccountIds ??
                    serverState.accountFailover[provider].backupAccountIds,
                },
              },
            };
            resolve({
              ...serverState,
              accountFailover: {
                claude: { ...serverState.accountFailover.claude },
                codex: { ...serverState.accountFailover.codex },
                agy: { ...serverState.accountFailover.agy },
              },
            });
          });
        });
      },
    );

    const client = {
      ...baseClient,
      providerAccounts: {
        ...baseClient.providerAccounts,
        list: async () => ({
          accounts: base,
          hostKind: "local_mac" as const,
          isBOff: false,
        }),
        getFailoverSettings: async () => defaultProviderFailoverSettingsState(),
        updateAccountFailover: updateFailoverSpy,
      },
    };

    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    qc.setQueryData(["snapshot"], snapshot(1, []));

    render(
      <QueryClientProvider client={qc}>
        <ClientProvider client={client}>
          <Toaster />
          <FailoverChainEditor />
        </ClientProvider>
      </QueryClientProvider>,
    );

    const claudeToggle = (await screen.findByTestId(
      "account-failover-toggle-claude",
    )) as HTMLButtonElement;
    const codexToggle = (await screen.findByTestId(
      "account-failover-toggle-codex",
    )) as HTMLButtonElement;

    fireEvent.click(claudeToggle);
    fireEvent.click(codexToggle);

    expect(claudeToggle.getAttribute("aria-checked")).toBe("true");
    expect(codexToggle.getAttribute("aria-checked")).toBe("true");

    await waitFor(() => {
      expect(callOrder).toEqual(["claude"]);
    });
    expect(deferredActions).toHaveLength(1);

    await act(async () => {
      deferredActions[0]?.();
    });

    await waitFor(() => {
      expect(callOrder).toEqual(["claude", "codex"]);
    });
    expect(claudeToggle.getAttribute("aria-checked")).toBe("true");
    expect(codexToggle.getAttribute("aria-checked")).toBe("true");
    expect(
      qc.getQueryData<ProviderFailoverSettingsState>(failoverSettingsKey)?.accountFailover.claude
        .autoSwitchOnLimit,
    ).toBe(true);

    await act(async () => {
      deferredActions[1]?.(new Error("codex patch failed"));
    });

    expect(await screen.findByText("codex patch failed")).toBeTruthy();
    await waitFor(() => {
      expect(codexToggle.getAttribute("aria-checked")).toBe("false");
    });
    expect(claudeToggle.getAttribute("aria-checked")).toBe("true");
    expect(
      qc.getQueryData<ProviderFailoverSettingsState>(failoverSettingsKey)?.accountFailover.claude
        .autoSwitchOnLimit,
    ).toBe(true);
    expect(
      qc.getQueryData<ProviderFailoverSettingsState>(failoverSettingsKey)?.accountFailover.codex
        .autoSwitchOnLimit,
    ).toBe(false);

    fireEvent.click(codexToggle);
    await waitFor(() => {
      expect(callOrder).toEqual(["claude", "codex", "codex"]);
    });
    await act(async () => {
      deferredActions[2]?.();
    });

    await waitFor(() => {
      const cached = qc.getQueryData<ProviderFailoverSettingsState>(failoverSettingsKey);
      expect(cached?.accountFailover.claude.autoSwitchOnLimit).toBe(true);
      expect(cached?.accountFailover.codex.autoSwitchOnLimit).toBe(true);
    });
    expect(claudeToggle.getAttribute("aria-checked")).toBe("true");
    expect(codexToggle.getAttribute("aria-checked")).toBe("true");
  });

  it("clears worstRemainingPercent for stale/expired quotaSnapshot and quotes POSIX shell metacharacters", async () => {
    const rawStaleBase = makeRawServerAccount(
      "acct_stale_1",
      "claude",
      "Claude Stale",
      "subscription_cli",
      "isolated_dir",
    );
    const rawStale = {
      ...rawStaleBase,
      status: {
        ...rawStaleBase.status,
        quotaSnapshot: {
          windows: [],
          worstRemainingPercent: 42,
          status: "stale",
          resetsAt: null,
        },
      },
    };
    const rawExpiredBase = makeRawServerAccount(
      "acct_expired_1",
      "codex",
      "Codex Expired",
      "subscription_cli",
      "isolated_dir",
    );
    const rawExpired = {
      ...rawExpiredBase,
      status: {
        ...rawExpiredBase.status,
        quotaSnapshot: {
          windows: [],
          worstRemainingPercent: 18,
          status: "expired",
          resetsAt: null,
        },
      },
    };

    const fetcher: Fetcher = {
      async call(_method, _path, _body, parse) {
        const raw = {
          ok: true,
          data: { accounts: [rawStale, rawExpired], hostKind: "local_mac", isBOff: false },
        };
        return parse ? parse(raw) : (raw as never);
      },
      get: (path, parse) => fetcher.call("GET", path, undefined, parse),
      post: (path, body, parse) => fetcher.call("POST", path, body ?? {}, parse),
      raw: async () => new Response(),
    };

    const api = createHttpProviderAccountsApi(fetcher);
    const listed = await api.list();
    const staleAcct = listed.accounts[0];
    const expiredAcct = listed.accounts[1];
    if (!staleAcct || !expiredAcct) throw new Error("expected decoded accounts");

    expect(staleAcct.status.quotaSnapshot.status).toBe("ok");
    expect(staleAcct.status.quotaSnapshot.worstRemainingPercent).toBeNull();
    expect(accountQuotaSummary(staleAcct, [])).toEqual({
      remainingPercent: null,
      isLimited: false,
    });

    expect(expiredAcct.status.quotaSnapshot.status).toBe("ok");
    expect(expiredAcct.status.quotaSnapshot.worstRemainingPercent).toBeNull();
    expect(accountQuotaSummary(expiredAcct, [])).toEqual({
      remainingPercent: null,
      isLimited: false,
    });

    expect(
      formatIsolatedLoginCommand({
        accountId: "acct_meta",
        command: "claude login",
        argv: ["claude", "login"],
        envKeys: ["CLAUDE_CONFIG_DIR", "EMPTY_VAR"],
        env: {
          CLAUDE_CONFIG_DIR: "/tmp/a$b&c;d(e)'f/dir",
          EMPTY_VAR: "",
        },
        cwd: "/tmp",
        profileDir: "/tmp",
      }),
    ).toBe("CLAUDE_CONFIG_DIR='/tmp/a$b&c;d(e)'\\''f/dir' EMPTY_VAR='' claude login");
  });

  it("uses honest 0600 secret storage copy and forwards apiKey on api_key account add (G-16)", async () => {
    const accounts = makeAccountsFixture();
    const apiKeyAccount = accounts[1];
    if (!apiKeyAccount) throw new Error("expected api_key fixture account");
    const createSpy = vi.fn(async () => apiKeyAccount);
    const baseClient = createMockClient();
    const client = {
      ...baseClient,
      providerAccounts: {
        ...baseClient.providerAccounts,
        list: async () => ({
          accounts: [apiKeyAccount],
          hostKind: "local_mac" as const,
          isBOff: false,
        }),
        create: createSpy,
      },
    };

    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={qc}>
        <ClientProvider client={client}>
          <Toaster />
          <AddAccountDialog open onOpenChange={() => {}} hostKind="cloud_vm" onCreated={() => {}} />
          <ProviderAccountsSettings />
        </ClientProvider>
      </QueryClientProvider>,
    );

    const apiKeyOption = screen.getByRole("option", { name: /API 키/ });
    expect(apiKeyOption.textContent).toContain("0600");
    expect(apiKeyOption.textContent).not.toContain("암호화");

    const badge = await screen.findByTitle("소유자 전용(0600) 시크릿 저장소에 보관");
    expect(badge).toBeTruthy();
    expect(screen.queryByTitle("암호화 금고 저장")).toBeNull();

    fireEvent.change(screen.getByLabelText("계정 이름"), { target: { value: "Claude API" } });
    fireEvent.click(screen.getByRole("button", { name: "추가" }));
    expect(createSpy).not.toHaveBeenCalled();

    fireEvent.change(screen.getByLabelText("API 키"), { target: { value: "  sk-ant-test-123  " } });
    fireEvent.click(screen.getByRole("button", { name: "추가" }));
    await waitFor(() => {
      expect(createSpy).toHaveBeenCalledWith({
        providerKind: "claude",
        label: "Claude API",
        authMode: "api_key",
        apiKey: "sk-ant-test-123",
      });
    });
  });
});
