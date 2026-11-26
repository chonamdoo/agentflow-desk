import type { McpCatalogEntry, McpMarketplaceInstallView } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { McpMarketplaceView } from "@/components/mcp-marketplace/McpMarketplaceView";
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
      catalog: vi.fn(async () => ({
        entries: [GITHUB_ENTRY, POSTGRES_ENTRY],
        source: "builtin" as const,
        currentHostKind: "local_mac" as const,
        remoteUpdatedAt: null,
      })),
      installs: vi.fn(async () => ({ installs: initialInstalls })),
      preview: previewSpy,
      install: installSpy,
    },
  };

  return { client: customClient, previewSpy, installSpy };
}

describe("McpMarketplaceView & McpInstallDrawer", () => {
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
    renderWithClient(
      <McpMarketplaceView bots={[{ botId: "bot-1", name: "코딩 조정 봇" }]} />,
      client,
    );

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
});
