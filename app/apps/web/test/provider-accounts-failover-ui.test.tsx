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
import { FailoverChainEditor } from "@/components/settings/failover-chain-editor";
import { ProviderAccountsSettings } from "@/components/settings/provider-accounts";
import { AmbientStatusFooter } from "@/components/shell/ambient-bar";
import { LiveEffects } from "@/components/shell/live-effects";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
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

describe("Provider accounts & quota failover Web UI", () => {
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
          resetsAt: "2026-11-27T02:00:00.000Z",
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
          resetsAt: "2026-11-27T03:00:00.000Z",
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
});
