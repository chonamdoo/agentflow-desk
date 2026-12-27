import type {
  McpCatalogEntry,
  McpMarketplaceCatalogResponse,
  McpMarketplaceInstallView,
  Settings,
  Snapshot,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as channelsApi from "@/components/channels/channels-api";
import { McpMarketplaceView } from "@/components/mcp-marketplace/McpMarketplaceView";
import { McpRemoteRegistryHostsSettings } from "@/components/settings/mcp-remote-registry-hosts-settings";
import { ApiRequestError } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

const GITHUB_ENTRY: McpCatalogEntry = {
  id: "github",
  name: "github",
  titleKo: "GitHub",
  summaryKo: "GitHub 저장소, 이슈, PR 조회 및 관리",
  publisher: "GitHub",
  trustTier: "verified_official",
  category: "dev_code",
  transport: "streamable-http",
  hostCompat: "both",
  riskTier: "mutating_requires_approval",
  defaultActionClasses: ["read_remote_verified", "write_external"],
  urlTemplate: "https://api.githubcopilot.com/mcp/",
  requiredSecrets: [
    {
      envOrHeader: "GITHUB_PERSONAL_ACCESS_TOKEN",
      labelKo: "GitHub 개인 액세스 토큰",
      kind: "bearer",
      headerName: "Authorization",
      required: true,
    },
  ],
  configFields: [],
  expectedToolsPreview: ["get_issue", "list_pull_requests"],
  tags: ["git", "pr"],
};

const POSTGRES_ENTRY: McpCatalogEntry = {
  id: "postgres",
  name: "postgres",
  titleKo: "PostgreSQL",
  summaryKo: "PostgreSQL 스키마 조회 및 읽기 전용 SQL",
  publisher: "Model Context Protocol",
  trustTier: "verified_official",
  category: "data_db",
  transport: "stdio",
  hostCompat: "both",
  riskTier: "read_only",
  defaultActionClasses: ["read_local", "read_remote_verified"],
  pinnedPackage: {
    registry: "npm",
    name: "@modelcontextprotocol/server-postgres",
    exactVersion: "0.6.2",
  },
  commandTemplate: {
    command: "npx",
    args: ["-y", "@modelcontextprotocol/server-postgres@0.6.2", "{{POSTGRES_CONNECTION_URI}}"],
  },
  requiredSecrets: [
    {
      envOrHeader: "POSTGRES_CONNECTION_URI",
      labelKo: "PostgreSQL 연결 문자열",
      kind: "env",
      required: true,
    },
  ],
  configFields: [],
  expectedToolsPreview: ["query"],
  tags: ["sql", "db"],
};

function setupMockClient(initialInstalls: McpMarketplaceInstallView[] = []) {
  const client = createMockClient();
  const previewSpy = vi.fn(async () => ({
    intentId: "mcpi_github_1",
    intentHash: "a".repeat(64),
    expiresAt: Date.now() + 600_000,
    catalogId: "github",
    installId: "github",
    pinnedVersion: "https://api.githubcopilot.com/mcp/",
    transport: "streamable-http" as const,
    hostCompat: "both" as const,
    currentHostKind: "local_mac" as const,
    hostCompatible: true,
    riskTier: "mutating_requires_approval" as const,
    defaultActionClasses: ["read_remote_verified" as const, "write_external" as const],
    resolvedSpecWithoutSecrets: {
      type: "http" as const,
      url: "https://api.githubcopilot.com/mcp/",
    },
    requiredSecrets: GITHUB_ENTRY.requiredSecrets,
    targetProviders: ["claude" as const],
    targetBotIds: ["bot-1"],
    policyEpoch: 1,
  }));
  const installedView: McpMarketplaceInstallView = {
    installId: "github",
    catalogId: "github",
    name: "github",
    titleKo: "GitHub",
    publisher: "GitHub",
    trustTier: "verified_official",
    category: "dev_code",
    transport: "streamable-http",
    riskTier: "mutating_requires_approval",
    pinnedVersion: "https://api.githubcopilot.com/mcp/",
    enabled: true,
    specWithoutSecrets: {
      type: "http",
      url: "https://api.githubcopilot.com/mcp/",
    },
    vaultRefs: {
      GITHUB_PERSONAL_ACCESS_TOKEN: "vault:mcp.github.GITHUB_PERSONAL_ACCESS_TOKEN",
    },
    targetProviders: ["claude"],
    targetBotIds: ["bot-1"],
    toolManifestSha256: null,
    lastTestOk: null,
    lastTestError: null,
    lastToolCount: null,
    discoveredTools: [],
    installedAt: 1000,
    updatedAt: 1000,
  };
  const installSpy = vi.fn(async () => ({ install: installedView }));

  const customClient = {
    ...client,
    mcpMarketplace: {
      ...client.mcpMarketplace,
      catalog: vi.fn(
        async (): Promise<McpMarketplaceCatalogResponse> => ({
          entries: [GITHUB_ENTRY, POSTGRES_ENTRY],
          source: "builtin",
          currentHostKind: "local_mac",
          remoteUpdatedAt: null,
        }),
      ),
      installs: vi.fn(async () => ({ installs: initialInstalls })),
      preview: previewSpy,
      install: installSpy,
    },
  };

  return { client: customClient, previewSpy, installSpy };
}

describe("McpMarketplaceView & McpInstallDrawer", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("finds channel management only for matching messenger searches", async () => {
    const { client } = setupMockClient();
    const response = await client.mcpMarketplace.catalog();
    vi.mocked(client.mcpMarketplace.catalog).mockResolvedValue({
      ...response,
      entries: [
        ...response.entries,
        {
          ...GITHUB_ENTRY,
          id: "slack",
          name: "slack",
          titleKo: "Slack",
          category: "collab_messenger",
        },
      ],
    });
    const open = vi.fn();
    renderWithClient(<McpMarketplaceView onManageChannels={open} />, client);
    const input = await screen.findByTestId("mcp-marketplace-search");
    const action = () => screen.queryByRole("button", { name: /Manage channels|연결 관리 열기/ });
    await screen.findByTestId("mcp-card-github");
    for (const query of ["", "   ", "Other"]) {
      fireEvent.change(input, { target: { value: query } });
      expect(action()).toBeNull();
    }
    for (const query of ["  sLaCk ", "슬랙", "슬랙".normalize("NFD")]) {
      fireEvent.change(input, { target: { value: query } });
      expect(action()).toBeTruthy();
      expect(screen.getByTestId("mcp-card-slack")).toBeTruthy();
      expect(screen.queryByTestId("mcp-marketplace-empty")).toBeNull();
    }
    fireEvent.click(screen.getByTestId("mcp-cat-data_db"));
    expect(action()).toBeNull();
    fireEvent.click(screen.getByTestId("mcp-cat-collab_messenger"));
    fireEvent.click(screen.getByRole("button", { name: /Manage channels|연결 관리 열기/ }));
    expect(open).toHaveBeenCalledOnce();
  });

  it("loads a remote list and shows which list is on screen", async () => {
    const { client } = setupMockClient();
    const refreshRemote = vi.fn(async () => ({
      ok: true,
      count: 1,
      source: "remote_cached" as const,
      updatedAt: 1_800_000_000_000,
    }));
    client.mcpMarketplace.refreshRemote = refreshRemote;
    renderWithClient(<McpMarketplaceView />, client);
    await screen.findByTestId("mcp-card-github");
    expect(screen.queryByTestId("mcp-remote-catalog-active")).toBeNull();
    vi.mocked(client.mcpMarketplace.catalog).mockResolvedValue({
      entries: [POSTGRES_ENTRY],
      source: "remote_cached",
      currentHostKind: "local_mac",
      remoteUpdatedAt: 1_800_000_000_000,
      hiddenEntries: 2,
    });

    fireEvent.click(screen.getByRole("button", { name: "Load a remote list" }));
    const submit = screen.getByRole("button", { name: "Load" });
    expect(submit).toHaveProperty("disabled", true);
    fireEvent.change(screen.getByLabelText("List address"), {
      target: { value: " https://registry.example.com/list.json " },
    });
    fireEvent.change(screen.getByLabelText("SHA-256 (optional)"), { target: { value: "abc" } });
    expect(submit).toHaveProperty("disabled", true);
    fireEvent.change(screen.getByLabelText("SHA-256 (optional)"), {
      target: { value: "A".repeat(64) },
    });
    fireEvent.click(submit);

    expect(await screen.findByTestId("mcp-remote-catalog-active")).toBeTruthy();
    expect(refreshRemote.mock.calls).toEqual([
      [{ url: "https://registry.example.com/list.json", expectedSha256: "a".repeat(64) }],
    ]);
    expect(screen.queryByTestId("mcp-card-github")).toBeNull();
    expect(screen.getByTestId("mcp-marketplace-status").textContent).toContain("1");
    expect(screen.getByTestId("mcp-catalog-hidden").textContent).toContain("2");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it.each([
    [403, "remote_registry_host_not_allowed", "this address is not one of them"],
    [409, "remote_registry_hosts_unreadable", "couldn't read its list of allowed hosts"],
    [400, "invalid_url", "This address can't be used"],
    [502, "remote_catalog_fetch_failed", "couldn't get the list"],
    [502, "invalid_remote_catalog", "isn't a list this server can read"],
    [403, "owner_required", "Only the owner can do this"],
    [500, "unseen_code", "The request didn't go through. Try again. (unseen_code)"],
    [0, "network", "Couldn't reach the server"],
  ])("keeps the address when the remote list is refused (%s %s)", async (status, code, shown) => {
    const { client } = setupMockClient();
    client.mcpMarketplace.refreshRemote = vi.fn(async () => {
      throw new ApiRequestError(status, code, "raw server text");
    });
    renderWithClient(<McpMarketplaceView />, client);
    fireEvent.click(await screen.findByRole("button", { name: "Load a remote list" }));
    fireEvent.change(screen.getByLabelText("List address"), {
      target: { value: "https://other.example.com/list.json" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(shown);
    expect(alert.textContent).not.toContain("raw server text");
    expect(screen.getByLabelText("List address")).toHaveProperty(
      "value",
      "https://other.example.com/list.json",
    );
    expect(client.mcpMarketplace.catalog).toHaveBeenCalledOnce();
  });

  it("filters catalog entries by category and search query", async () => {
    const { client } = setupMockClient();
    renderWithClient(<McpMarketplaceView />, client);

    await waitFor(() => {
      expect(screen.getByTestId("mcp-card-github")).toBeTruthy();
      expect(screen.getByTestId("mcp-card-postgres")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("mcp-cat-data_db"));
    expect(screen.queryByTestId("mcp-card-github")).toBeNull();
    expect(screen.getByTestId("mcp-card-postgres")).toBeTruthy();

    fireEvent.click(screen.getByTestId("mcp-cat-all"));
    fireEvent.change(screen.getByTestId("mcp-marketplace-search"), { target: { value: "이슈" } });
    expect(screen.getByTestId("mcp-card-github")).toBeTruthy();
    expect(screen.queryByTestId("mcp-card-postgres")).toBeNull();
  });

  it("enforces masked write-only secrets and 2-step CAS owner confirmation before install", async () => {
    const { client, previewSpy, installSpy } = setupMockClient();
    renderWithClient(<McpMarketplaceView bots={[{ botId: "bot-1", name: "코딩" }]} />, client);

    await waitFor(() => {
      expect(screen.getByTestId("mcp-install-open-github")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("mcp-install-open-github"));
    const secretInput = screen.getByTestId(
      "mcp-secret-GITHUB_PERSONAL_ACCESS_TOKEN",
    ) as HTMLInputElement;
    expect(secretInput.type).toBe("password");

    fireEvent.click(screen.getByTestId("mcp-install-preview-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("mcp-install-error").textContent).toContain("필수 자격 증명");
    });
    expect(previewSpy).not.toHaveBeenCalled();

    fireEvent.change(secretInput, { target: { value: "ghp_secret_value_123" } });
    fireEvent.click(screen.getByTestId("mcp-install-preview-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("mcp-authority-preview")).toBeTruthy();
    });
    expect(previewSpy).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("mcp-untrusted-tools-box")).toBeTruthy();

    const confirmBtn = screen.getByTestId("mcp-install-confirm-btn") as HTMLButtonElement;
    expect(confirmBtn.disabled).toBe(true);
    expect(installSpy).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("mcp-owner-confirm-checkbox"));
    expect(confirmBtn.disabled).toBe(false);

    fireEvent.click(confirmBtn);
    await waitFor(() => {
      expect(installSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          intentId: "mcpi_github_1",
          expectedIntentHash: "a".repeat(64),
          confirmedByOwner: true,
          secrets: { GITHUB_PERSONAL_ACCESS_TOKEN: "ghp_secret_value_123" },
        }),
      );
    });
  });

  it("shows social built-in connectors under social tab and hides MCP and messenger cards", async () => {
    const { client } = setupMockClient();
    renderWithClient(<McpMarketplaceView />, client);

    await waitFor(() => {
      expect(screen.getByTestId("mcp-card-github")).toBeTruthy();
      expect(screen.getByTestId("mcp-connector-card-x")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("mcp-cat-social"));

    expect(screen.getByTestId("mcp-connector-card-x")).toBeTruthy();
    expect(screen.getByTestId("mcp-connector-card-threads")).toBeTruthy();
    expect(screen.getByTestId("mcp-connector-card-linkedin")).toBeTruthy();
    expect(screen.queryByTestId("mcp-card-github")).toBeNull();
    expect(screen.queryByTestId("mcp-card-postgres")).toBeNull();
    expect(screen.queryByTestId("mcp-connector-card-gmail")).toBeNull();
    expect(screen.queryByTestId("mcp-connector-card-telegram")).toBeNull();
    expect(screen.queryByTestId("mcp-connector-card-discord")).toBeNull();
  });

  it("shows Gmail, Telegram, and Discord built-in connectors under collab_messenger tab", async () => {
    const { client } = setupMockClient();
    renderWithClient(<McpMarketplaceView />, client);

    await waitFor(() => {
      expect(screen.getByTestId("mcp-connector-card-gmail")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("mcp-cat-collab_messenger"));

    expect(screen.getByTestId("mcp-connector-card-gmail")).toBeTruthy();
    expect(screen.getByTestId("mcp-connector-card-telegram")).toBeTruthy();
    expect(screen.getByTestId("mcp-connector-card-discord")).toBeTruthy();
    expect(screen.queryByTestId("mcp-card-github")).toBeNull();
    expect(screen.queryByTestId("mcp-connector-card-x")).toBeNull();
    expect(screen.queryByTestId("mcp-connector-card-threads")).toBeNull();
    expect(screen.queryByTestId("mcp-connector-card-linkedin")).toBeNull();
  });

  it("filters built-in connectors accurately with Korean search queries", async () => {
    const { client } = setupMockClient();
    renderWithClient(<McpMarketplaceView />, client);

    await waitFor(() => {
      expect(screen.getByTestId("mcp-marketplace-search")).toBeTruthy();
    });

    const searchInput = screen.getByTestId("mcp-marketplace-search");

    fireEvent.change(searchInput, { target: { value: "지메일" } });
    expect(screen.getByTestId("mcp-connector-card-gmail")).toBeTruthy();
    expect(screen.queryByTestId("mcp-connector-card-telegram")).toBeNull();
    expect(screen.queryByTestId("mcp-connector-card-discord")).toBeNull();
    expect(screen.queryByTestId("mcp-connector-card-threads")).toBeNull();
    expect(screen.queryByTestId("mcp-card-github")).toBeNull();

    fireEvent.change(searchInput, { target: { value: "텔레그램" } });
    expect(screen.getByTestId("mcp-connector-card-telegram")).toBeTruthy();
    expect(screen.queryByTestId("mcp-connector-card-gmail")).toBeNull();
    expect(screen.queryByTestId("mcp-connector-card-discord")).toBeNull();

    fireEvent.change(searchInput, { target: { value: "디스코드" } });
    expect(screen.getByTestId("mcp-connector-card-discord")).toBeTruthy();
    expect(screen.queryByTestId("mcp-connector-card-gmail")).toBeNull();
    expect(screen.queryByTestId("mcp-connector-card-telegram")).toBeNull();

    fireEvent.change(searchInput, { target: { value: "스레드" } });
    expect(screen.getByTestId("mcp-connector-card-threads")).toBeTruthy();
    expect(screen.queryByTestId("mcp-connector-card-x")).toBeNull();
    expect(screen.queryByTestId("mcp-connector-card-linkedin")).toBeNull();
    expect(screen.queryByTestId("mcp-connector-card-gmail")).toBeNull();
  });

  it("opens ConnectWizardModal pre-selected to Gmail and Threads and reflects connected status", async () => {
    vi.spyOn(channelsApi, "fetchUnifiedConnectors").mockResolvedValue({
      connectors: [
        {
          id: "gmail-primary",
          kind: "gmail",
          label: "Gmail",
          transportMode: "oauth_polling",
          state: "connected",
          hasCredentials: true,
          credentialFingerprint: "fp_1",
          accountLabel: "owner@gmail.com",
          scopes: [],
          allowlist: {
            allowlistedSenders: [],
            allowlistedChannels: [],
            ownerOnlyChat: true,
          },
          boundBotCount: 1,
          lastInboundAt: null,
          lastOutboundAt: null,
          lastError: null,
          updatedAt: "2026-11-27T00:00:00Z",
        },
      ],
      gate: {
        blocked: false,
        code: null,
        hostMode: "local_mac",
        estop: false,
      },
      mcpConnectors: [],
      oauthConfiguredProviders: ["gmail"],
    });

    const { client } = setupMockClient();
    renderWithClient(<McpMarketplaceView />, client);

    await waitFor(() => {
      expect(screen.getByTestId("mcp-connector-open-gmail").textContent).toBe("연결됨 · 관리");
      expect(screen.getByTestId("mcp-connector-open-threads").textContent).toBe("연결하기");
    });

    fireEvent.click(screen.getByTestId("mcp-connector-open-gmail"));
    const gmailModal = screen.getByTestId("connect-wizard-modal");
    expect(gmailModal.textContent).toContain("Gmail 연결");
    expect(within(gmailModal).getByTestId("wizard-oauth-connect-btn").textContent).toBe(
      "Google로 연결",
    );
    expect(within(gmailModal).queryByTestId("wizard-advanced-panel")).toBeNull();
    fireEvent.click(within(gmailModal).getByTestId("wizard-advanced-toggle"));
    expect(within(gmailModal).getByTestId("wizard-oauth-mode-auto")).toBeTruthy();
    expect(within(gmailModal).getByTestId("wizard-oauth-client-id")).toBeTruthy();
    expect(
      (within(gmailModal).getByTestId("wizard-label-input") as HTMLInputElement).placeholder,
    ).toBe("Gmail 연결");

    const closeBtn = gmailModal.querySelector("button[type='button']");
    expect(closeBtn).toBeTruthy();
    fireEvent.click(closeBtn as HTMLButtonElement);
    expect(screen.queryByTestId("connect-wizard-modal")).toBeNull();

    fireEvent.click(screen.getByTestId("mcp-connector-open-threads"));
    const threadsModal = screen.getByTestId("connect-wizard-modal");
    expect(threadsModal.textContent).toContain("Threads 연결");
    expect(within(threadsModal).getByTestId("wizard-load-credentials-btn")).toBeTruthy();
    expect(within(threadsModal).getByTestId("wizard-oauth-connect-btn").textContent).toBe(
      "브라우저로 인증하기",
    );
    fireEvent.click(within(threadsModal).getByTestId("wizard-advanced-toggle"));
    expect(within(threadsModal).getByTestId("wizard-social-token")).toBeTruthy();
    expect(
      (within(threadsModal).getByTestId("wizard-label-input") as HTMLInputElement).placeholder,
    ).toBe("Threads 연결");
  });

  it("renders catalog and installs query errors separately without hiding installs 503 and recovers on refresh (#840)", async () => {
    vi.spyOn(channelsApi, "fetchUnifiedConnectors").mockResolvedValue({
      connectors: [],
      gate: { blocked: false, code: null, hostMode: "local_mac", estop: false },
      mcpConnectors: [],
      oauthConfiguredProviders: [],
    });
    const { client } = setupMockClient();
    client.mcpMarketplace.catalog = vi.fn(async () => {
      throw new Error("catalog 500 failure");
    });
    client.mcpMarketplace.installs = vi.fn(async () => {
      throw new Error("installs 503 unavailable");
    });

    renderWithClient(<McpMarketplaceView />, client);

    await waitFor(() => {
      expect(screen.getByTestId("mcp-marketplace-catalog-error").textContent).toContain(
        "catalog 500 failure",
      );
      expect(screen.getByTestId("mcp-marketplace-installs-error").textContent).toContain(
        "installs 503 unavailable",
      );
    });

    client.mcpMarketplace.catalog = vi.fn(async () => ({
      entries: [GITHUB_ENTRY, POSTGRES_ENTRY],
      source: "builtin" as const,
      currentHostKind: "local_mac" as const,
      remoteUpdatedAt: null,
    }));
    client.mcpMarketplace.installs = vi.fn(async () => ({ installs: [] }));

    const refreshBtn = screen.getByRole("button", { name: "새로고침" }) as HTMLButtonElement;
    await waitFor(() => expect(refreshBtn.disabled).toBe(false));
    fireEvent.click(refreshBtn);

    await waitFor(() => {
      expect(screen.queryByTestId("mcp-marketplace-error")).toBeNull();
      expect(screen.getByTestId("mcp-card-github")).toBeTruthy();
      expect(screen.getByTestId("mcp-card-postgres")).toBeTruthy();
    });
  });

  it("handles null config field defaultValue cleanly when opening install drawer (#840)", async () => {
    const { client } = setupMockClient();
    const entryWithNullDefault: McpCatalogEntry = {
      ...POSTGRES_ENTRY,
      configFields: [
        {
          key: "rootDir",
          labelKo: "허용 폴더 경로",
          placeholder: "/Users/me/workspace",
          defaultValue: null,
          required: true,
          kind: "path",
        },
      ],
    };
    client.mcpMarketplace.catalog = vi.fn(async () => ({
      entries: [entryWithNullDefault],
      source: "builtin" as const,
      currentHostKind: "local_mac" as const,
      remoteUpdatedAt: null,
    }));

    renderWithClient(<McpMarketplaceView />, client);
    await waitFor(() => {
      expect(screen.getByTestId("mcp-install-open-postgres")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("mcp-install-open-postgres"));
    const input = screen.getByTestId("mcp-cfg-rootDir") as HTMLInputElement;
    expect(input.value).toBe("");
    expect(input.placeholder).toBe("/Users/me/workspace");
  });
});

async function makeRegistrySettingsClient(
  initialHosts: string[] = [],
  opts: { remote?: boolean; updateError?: Error } = {},
) {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  let current: Snapshot = {
    ...snapshot,
    settings: {
      ...snapshot.settings,
      mcp: { remoteRegistryHosts: initialHosts },
    },
  };
  const updateSettings = vi.fn(async (patch: { mcp?: Partial<Settings["mcp"]> }) => {
    if (opts.updateError) throw opts.updateError;
    const settings = {
      ...current.settings,
      mcp: { ...current.settings.mcp, ...patch.mcp },
    };
    current = { ...current, settings };
    return settings;
  });
  return {
    ...base,
    getSnapshot: async () => current,
    updateSettings,
    diagnostics: {
      ...base.diagnostics,
      getRealtimeAuthContext: vi.fn(async () => ({
        authenticated: true,
        signedIn: true,
        remote: Boolean(opts.remote),
        mode: opts.remote ? ("lan-token" as const) : ("loopback" as const),
      })),
    },
  };
}

describe("MCP remote registry hosts settings", () => {
  it("shows empty allowlist as unrestricted and saves valid host additions and removals", async () => {
    const client = await makeRegistrySettingsClient([]);
    renderWithClient(<McpRemoteRegistryHostsSettings />, client);
    const section = await screen.findByTestId("mcp-remote-registry-hosts-section");
    expect(section.textContent).toContain("No host restriction set.");
    const input = screen.getByTestId("mcp-remote-registry-host-input");
    const addBtn = screen.getByTestId("mcp-remote-registry-host-add");
    await waitFor(() => expect(addBtn.hasAttribute("disabled")).toBe(false));

    fireEvent.change(input, { target: { value: "*.bad.example.com" } });
    fireEvent.click(addBtn);
    expect(screen.getByTestId("mcp-remote-registry-host-error").textContent).toBeTruthy();
    expect(client.updateSettings).not.toHaveBeenCalled();

    fireEvent.change(input, { target: { value: "registry.example.com" } });
    fireEvent.click(addBtn);
    await waitFor(() =>
      expect(client.updateSettings).toHaveBeenCalledWith({
        mcp: { remoteRegistryHosts: ["registry.example.com"] },
      }),
    );

    const row = await screen.findByTestId("mcp-remote-registry-host-registry.example.com");
    fireEvent.click(within(row).getByRole("button"));
    await waitFor(() =>
      expect(client.updateSettings).toHaveBeenLastCalledWith({
        mcp: { remoteRegistryHosts: [] },
      }),
    );
  });

  it("locks editing for non-owner contexts and displays owner_required refusals", async () => {
    const remoteClient = await makeRegistrySettingsClient(["registry.example.com"], {
      remote: true,
    });
    const first = renderWithClient(<McpRemoteRegistryHostsSettings />, remoteClient);
    await screen.findByTestId("mcp-remote-registry-hosts-lock");
    expect(screen.getByTestId("mcp-remote-registry-host-input").hasAttribute("disabled")).toBe(
      true,
    );
    expect(screen.getByTestId("mcp-remote-registry-host-add").hasAttribute("disabled")).toBe(true);
    first.unmount();

    const refusalClient = await makeRegistrySettingsClient([], {
      updateError: new ApiRequestError(403, "owner_required", "Owner required"),
    });
    renderWithClient(<McpRemoteRegistryHostsSettings />, refusalClient);
    const addBtn = await screen.findByTestId("mcp-remote-registry-host-add");
    await waitFor(() => expect(addBtn.hasAttribute("disabled")).toBe(false));
    fireEvent.change(screen.getByTestId("mcp-remote-registry-host-input"), {
      target: { value: "registry.example.com" },
    });
    fireEvent.click(addBtn);
    const alert = await screen.findByTestId("mcp-remote-registry-host-error");
    expect(alert.textContent).toContain("Only the owner");
  });
});
