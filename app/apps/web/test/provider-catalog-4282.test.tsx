import {
  defaultSettings,
  type ProviderAccountWithStatus,
  type ProviderInfo,
  type Snapshot,
  type SnapshotProviderDescriptor,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { chooseModel, type ModelChoice } from "@/components/composer/model-picker/logic";
import { ModelPicker } from "@/components/composer/model-picker/model-picker";
import {
  AddAccountDialog,
  findProviderContract,
  resolveProviderAuthSupport,
} from "@/components/settings/add-account-dialog";
import { CompactionSettings } from "@/components/settings/compaction-settings";
import { CustomModelSettings } from "@/components/settings/custom-models";
import { ModelVisibilitySettings } from "@/components/settings/model-visibility";
import { ProviderAccountsSettings } from "@/components/settings/provider-accounts";
import { UtilitySettings } from "@/components/settings/sections-core";
import { ProviderCliUpdateRow } from "@/components/setup/provider-cli-update-row";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import type { ProviderContract } from "@/lib/api/diagnostics-api";
import { createMockClient } from "@/lib/api/mock";
import { providerAccountsKey } from "@/lib/api/provider-accounts-api";
import { snapshotKey } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@tanstack/react-router")>();
  return {
    ...actual,
    Link: ({
      children,
      to,
      params,
      replace: _replace,
      ...props
    }: {
      children: React.ReactNode;
      to: string;
      params?: Record<string, string>;
      replace?: boolean;
    }) => {
      let href = to;
      if (params) {
        for (const [k, v] of Object.entries(params)) {
          href = href.replace(`$${k}`, v);
        }
      }
      return (
        <a href={href} {...props}>
          {children}
        </a>
      );
    },
    useNavigate: () => vi.fn(),
    useRouter: () => ({ history: { back: vi.fn() } }),
    useRouterState: () => "/settings/providers",
  };
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useLocaleStore.getState().setLanguage("en");
});

function makeProvider(
  id: string,
  displayName: string,
  models: ProviderInfo["models"],
  capOverrides: Partial<ProviderInfo["capabilities"]> = {},
): ProviderInfo {
  return {
    id,
    displayName,
    models,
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
      reasoningEffort: true,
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
      ...capOverrides,
    },
  };
}

function makeContract(id: string, overrides: Partial<ProviderContract> = {}): ProviderContract {
  return {
    id,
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
      allowsApiKey: true,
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
    ...overrides,
  };
}

function makeAccount(
  id: string,
  providerKind: string,
  priority: number,
  dataSource:
    | "official_cli"
    | "rate_limit_header"
    | "local_ledger"
    | "unavailable" = "official_cli",
): ProviderAccountWithStatus {
  const now = "2026-12-29T00:00:00.000Z";
  return {
    account: {
      id,
      providerKind,
      label: `계정 ${priority}`,
      defaultDisplayNumber: priority,
      displayAlias: null,
      authGeneration: 1,
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      profileDir: null,
      vaultSecretRef: null,
      endpointUrl: null,
      enabled: true,
      priority,
      defaultModel: null,
      defaultEffort: null,
      createdAt: now,
      updatedAt: now,
      archivedAt: null,
    },
    status: {
      accountId: id,
      authState: "ready",
      verificationState: "verified",
      isolationStatus: "isolated_verified",
      identitySource: "official_cli",
      identitySubject: `sub-${id}`,
      identityOrg: null,
      authGeneration: 1,
      failureClass: null,
      recheckBackoff: null,
      usage: {
        dataSource,
        fetchedAt: now,
        validity: "fresh",
        unavailableReason: null,
      },
      accountEmail: `${id}@example.test`,
      loginExpiresAt: null,
      quotaSnapshot: {
        windows: [],
        worstRemainingPercent: 75,
        status: "ok",
        resetsAt: null,
      },
      cooldownUntil: null,
      lastCheckedAt: now,
      hostCompatibility: "local_and_cloud",
      errorMessage: null,
    },
  };
}

describe("#4282 provider catalog auth contract helpers", () => {
  it("matches contracts across hyphens, underscores, and aliases", () => {
    const contracts = [
      makeContract("openai-compat", {
        class: "external_http",
        aliases: ["custom-http"],
        auth: {
          allowsCliLogin: false,
          allowsApiKey: true,
          allowsUnauthenticatedLocal: false,
          allowsCredentialForwarding: false,
          requiresTlsForRemoteCredentials: true,
          forbidsTcpOnlyProbe: true,
        },
      }),
    ];
    expect(findProviderContract(contracts, "openai_compat")?.id).toBe("openai-compat");
    expect(findProviderContract(contracts, "custom_http")?.id).toBe("openai-compat");
    const support = resolveProviderAuthSupport(contracts[0], undefined);
    expect(support).toEqual({
      allowsCliLogin: false,
      allowsApiKey: true,
      allowsLocalNone: false,
      needsEndpoint: true,
    });
  });

  it("drives AddAccountDialog auth options and endpoint input from server contract", async () => {
    const createSpy = vi.fn(async () => makeAccount("local-1", "custom_local", 1));
    const client = createMockClient();
    client.providerAccounts.create = createSpy;
    const contracts = [
      makeContract("custom-local", {
        class: "local_http",
        auth: {
          allowsCliLogin: false,
          allowsApiKey: true,
          allowsUnauthenticatedLocal: true,
          allowsCredentialForwarding: false,
          requiresTlsForRemoteCredentials: true,
          forbidsTcpOnlyProbe: true,
        },
      }),
    ];
    const provider = makeProvider("custom_local", "Custom Local", [], {
      officialLogin: false,
      isolatedMultiProfile: false,
      individualLogout: false,
    });

    render(
      <QueryClientProvider client={new QueryClient()}>
        <ClientProvider client={client}>
          <AddAccountDialog
            open
            onOpenChange={vi.fn()}
            initialProvider="custom_local"
            providers={[provider]}
            contracts={contracts}
            existingAccounts={[]}
            onCreated={vi.fn()}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );

    const authSelect = screen.getByLabelText("인증 방식") as HTMLSelectElement;
    expect(authSelect.value).toBe("local_none");
    expect(screen.getByLabelText("엔드포인트 URL")).toBeTruthy();

    fireEvent.change(screen.getByLabelText("엔드포인트 URL"), {
      target: { value: "http://127.0.0.1:11434" },
    });
    fireEvent.click(screen.getByRole("button", { name: "추가" }));

    await waitFor(() =>
      expect(createSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          providerKind: "custom_local",
          authMode: "local_none",
          endpointUrl: "http://127.0.0.1:11434",
        }),
      ),
    );
  });

  it("disables submit when the server contract forbids all offered auth modes for the selection", () => {
    const client = createMockClient();
    const contracts = [
      makeContract("cli-only-x", {
        auth: {
          allowsCliLogin: true,
          allowsApiKey: false,
          allowsUnauthenticatedLocal: false,
          allowsCredentialForwarding: false,
          requiresTlsForRemoteCredentials: true,
          forbidsTcpOnlyProbe: true,
        },
      }),
    ];
    const provider = makeProvider("cli-only-x", "CLI Only X", [], {
      officialLogin: false,
      isolatedMultiProfile: false,
    });

    render(
      <QueryClientProvider client={new QueryClient()}>
        <ClientProvider client={client}>
          <AddAccountDialog
            open
            onOpenChange={vi.fn()}
            initialProvider="cli-only-x"
            providers={[provider]}
            contracts={contracts}
            existingAccounts={[]}
            onCreated={vi.fn()}
          />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect((screen.getByRole("button", { name: "추가" }) as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("#4282 provider catalog metadata and support gating", () => {
  it("shows server auth methods, usage source support, check interval, manual update notice, and usage dataSource", async () => {
    const base = createMockClient();
    const alphaAccount = makeAccount("alpha-1", "alpha", 1, "official_cli");
    const betaAccount = makeAccount("beta-1", "beta", 1, "local_ledger");
    const descriptors: SnapshotProviderDescriptor[] = [
      {
        id: "alpha",
        displayName: "Alpha CLI",
        enabled: true,
        minUsageIntervalSecs: 60,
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
    ];
    const client: CodeDenClient = {
      ...base,
      providerAccounts: {
        ...base.providerAccounts,
        list: async () => ({
          accounts: [alphaAccount, betaAccount],
          hostKind: "local_mac",
          isBOff: false,
          loginSessionSupported: true,
          accountCapabilitiesByProvider: {},
        }),
      },
      diagnostics: {
        ...base.diagnostics,
        getProviderContracts: async () => ({
          knownProviderIds: ["alpha", "beta", "openai-compat"],
          defaultSkillTransport: "host",
          contracts: [
            makeContract("alpha"),
            makeContract("beta", {
              auth: {
                allowsCliLogin: true,
                allowsApiKey: false,
                allowsUnauthenticatedLocal: false,
                allowsCredentialForwarding: false,
                requiresTlsForRemoteCredentials: true,
                forbidsTcpOnlyProbe: true,
              },
            }),
            makeContract("openai-compat", {
              class: "external_http",
              auth: {
                allowsCliLogin: false,
                allowsApiKey: true,
                allowsUnauthenticatedLocal: false,
                allowsCredentialForwarding: false,
                requiresTlsForRemoteCredentials: true,
                forbidsTcpOnlyProbe: true,
              },
            }),
          ],
        }),
      },
    };
    const snapshot = await base.getSnapshot();
    const { queryClient } = renderWithClient(<ProviderAccountsSettings />, client);
    act(() => {
      queryClient.setQueryData(snapshotKey, {
        ...snapshot,
        providers: descriptors,
        capabilities: {
          schema: 1,
          items: { "providers.multi_account_login": { state: "available" } },
        },
        runner: {
          ...snapshot.runner,
          providers: [
            makeProvider("alpha", "Alpha CLI", [], { perAccountUsageSource: true }),
            makeProvider("beta", "Beta CLI", [], { perAccountUsageSource: false }),
          ],
        },
      });
    });

    expect((await screen.findByTestId("provider-usage-source-support-alpha")).textContent).toBe(
      "계정별 사용량",
    );
    expect(screen.getByTestId("provider-check-interval-alpha").textContent).toContain("60초");
    expect(screen.getByTestId("provider-update-support-alpha").textContent).toBe("수동 업데이트");
    expect(screen.getByTestId("provider-usage-source-support-beta").textContent).toBe(
      "계정별 사용량 미지원",
    );
    expect(screen.getByTestId("provider-check-interval-beta").textContent).toContain("300초");
    expect(screen.getByTestId("provider-catalog-meta-beta").textContent).not.toContain("API 키");
    expect(screen.getByTestId("provider-account-group-openai_compat")).toBeTruthy();

    fireEvent.click(screen.getByTestId("provider-account-detail-btn-alpha-1"));
    expect((await screen.findByTestId("account-usage-source")).textContent).toContain("공식 CLI");
  });

  it("hides auto-update toggle when provider descriptor reports optInAutoUpdate false", async () => {
    const base = createMockClient();
    const client: CodeDenClient = {
      ...base,
      getProviderCliUpdate: async () => ({
        provider: "alpha",
        installed: true,
        currentVersion: "1.0.0",
        latestVersion: "1.1.0",
        newVersionAvailable: true,
        state: "idle",
        lastUpdate: null,
        afReinstallNeeded: false,
        afReinstallRoots: [],
      }),
    };
    const snapshot = await base.getSnapshot();
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
    });
    queryClient.setQueryData(snapshotKey, {
      ...snapshot,
      providers: [
        {
          id: "alpha",
          displayName: "Alpha CLI",
          capabilities: { optInAutoUpdate: false },
        },
      ],
      capabilities: {
        schema: 1,
        items: {
          "providers.cli_update": { state: "available" },
          "providers.cli_auto_update": { state: "available" },
        },
      },
    } satisfies Snapshot);

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <ProviderCliUpdateRow providerId="alpha" providerLabel="Alpha CLI" installed />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(await screen.findByTestId("provider-cli-auto-unsupported-alpha")).toBeTruthy();
    expect(screen.queryByTestId("provider-cli-auto-toggle-alpha")).toBeNull();
  });

  it("keeps utility model and idle compaction hidden when server support is absent", async () => {
    const base = createMockClient();
    const snapshot = await base.getSnapshot();
    const settings = defaultSettings();
    delete (settings.compaction as { idleCompactEnabled?: boolean }).idleCompactEnabled;
    const { queryClient } = renderWithClient(
      <>
        <UtilitySettings />
        <CompactionSettings />
      </>,
      base,
    );
    act(() => {
      queryClient.setQueryData(snapshotKey, {
        ...snapshot,
        settings,
        capabilities: {
          schema: 1,
          items: { "settings.utility_model": { state: "unavailable", reason: "disabled" } },
        },
      });
    });

    await waitFor(() => expect(screen.getByTestId("global-compaction-setting")).toBeTruthy());
    expect(screen.queryByTestId("settings-utility-model-section")).toBeNull();
    expect(screen.queryByTestId("idle-compaction-setting")).toBeNull();
  });
});

function CombinedHarness({ providers }: { providers: ProviderInfo[] }) {
  const [value, setValue] = useState<ModelChoice | null>({
    provider: providers[0]?.id ?? "",
    accountId: "acc-2",
    model: providers[0]?.models[0]?.id ?? null,
    effort: null,
  });
  return (
    <>
      <CustomModelSettings />
      <ModelVisibilitySettings />
      <ModelPicker providers={providers} value={value} onChange={setValue} />
    </>
  );
}

describe("#4282 model search/add/hide connected to ModelPicker and 1..N accounts", () => {
  it("preserves accountId on same-provider model switch and clears it across providers", () => {
    const alpha = makeProvider("alpha", "Alpha", [
      { id: "m1", label: "Model One", efforts: ["medium"], defaultEffort: "medium" },
      { id: "m2", label: "Model Two", efforts: ["high"], defaultEffort: "high" },
    ]);
    const beta = makeProvider("beta", "Beta", [
      { id: "b1", label: "Beta One", efforts: ["low"], defaultEffort: "low" },
    ]);

    const sameProvider = chooseModel(
      { provider: "alpha", accountId: "acc-2", model: "m1", effort: null },
      alpha,
      alpha.models[1] as ProviderInfo["models"][number],
    );
    expect(sameProvider.accountId).toBe("acc-2");

    const otherProvider = chooseModel(
      sameProvider,
      beta,
      beta.models[0] as ProviderInfo["models"][number],
    );
    expect(otherProvider.accountId).toBeUndefined();
  });

  it("connects custom model add, search, and hide controls to ModelPicker and normalizes alias accounts", async () => {
    const alpha = makeProvider("alpha", "Alpha", [
      { id: "m-one", label: "Alpha One", efforts: ["medium"], defaultEffort: "medium" },
      { id: "m-two", label: "Alpha Two", efforts: ["medium"], defaultEffort: "medium" },
    ]);
    const base = createMockClient();
    const acc1 = makeAccount("acc-1", "alpha-alias", 1);
    const acc2 = makeAccount("acc-2", "alpha", 2);
    const snapshot = await base.getSnapshot();
    const client: CodeDenClient = {
      ...base,
      getSnapshot: async () => ({
        ...snapshot,
        settings: { ...snapshot.settings, models: { favorites: [], hidden: {}, custom: {} } },
        runner: { ...snapshot.runner, providers: [alpha] },
      }),
      updateSettings: async (patch) => {
        const nextHidden: Record<string, string[]> = { ...snapshot.settings.models.hidden };
        for (const [key, value] of Object.entries(patch.models?.hidden ?? {})) {
          if (value !== undefined) nextHidden[key] = value;
        }
        const nextCustom = { ...snapshot.settings.models.custom };
        for (const [key, value] of Object.entries(patch.models?.custom ?? {})) {
          if (value !== undefined) nextCustom[key] = value;
        }
        return {
          ...snapshot.settings,
          models: {
            favorites: patch.models?.favorites ?? [],
            hidden: nextHidden,
            custom: nextCustom,
          },
        };
      },
    };
    const { queryClient } = renderWithClient(<CombinedHarness providers={[alpha]} />, client, {
      withRouter: true,
    });
    await waitFor(() => expect(screen.getByTestId("custom-models-alpha")).toBeTruthy());
    act(() => {
      queryClient.setQueryData(providerAccountsKey, {
        accounts: [acc1, acc2],
        hostKind: "local_mac",
        isBOff: false,
        loginSessionSupported: true,
      });
    });

    fireEvent.change(screen.getByLabelText("Alpha custom model id"), {
      target: { value: "m-custom" },
    });
    fireEvent.change(screen.getByLabelText("Alpha custom model label"), {
      target: { value: "Custom Alpha" },
    });
    fireEvent.click(
      within(screen.getByTestId("custom-models-alpha")).getByRole("button", { name: "Add" }),
    );

    await waitFor(() =>
      expect(screen.getByTestId("model-visibility-alpha").textContent).toContain("Custom Alpha"),
    );

    fireEvent.change(screen.getByTestId("model-visibility-search"), {
      target: { value: "custom" },
    });
    const vis = screen.getByTestId("model-visibility-alpha");
    expect(
      within(vis).getByRole("button", { name: "Show Custom Alpha in the picker" }),
    ).toBeTruthy();
    expect(within(vis).queryByRole("button", { name: "Show Alpha One in the picker" })).toBeNull();

    fireEvent.click(within(vis).getByRole("button", { name: "Show Custom Alpha in the picker" }));

    fireEvent.click(screen.getByRole("button", { name: /^Provider and model/ }));
    const picker = await screen.findByTestId("model-picker");
    expect(within(picker).queryByText("Custom Alpha")).toBeNull();
    expect(within(picker).getByText("Show 1 hidden model")).toBeTruthy();

    fireEvent.click(within(picker).getByRole("option", { name: /Show 1 hidden model/ }));
    expect(within(picker).getByText("Custom Alpha")).toBeTruthy();
  });
});
