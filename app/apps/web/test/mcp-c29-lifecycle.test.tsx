import type {
  McpCatalogEntry,
  McpMarketplaceInstallView,
  McpServerEntry,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { McpMarketplaceView } from "@/components/mcp-marketplace/McpMarketplaceView";
import { httpAgentConfigApi } from "@/lib/api/http-features";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

const DOCS_ENTRY: McpCatalogEntry = {
  id: "docs-local",
  name: "docs-local",
  titleKo: "문서 검색 MCP",
  summaryKo: "로컬 문서를 조회하는 MCP 서버",
  publisher: "AgentFlow",
  trustTier: "verified_official",
  category: "docs_knowledge",
  transport: "stdio",
  hostCompat: "both",
  riskTier: "read_only",
  defaultActionClasses: ["read_local"],
  pinnedPackage: {
    registry: "npm",
    name: "@agentflow/docs-mcp",
    exactVersion: "1.2.3",
  },
  commandTemplate: {
    command: "node",
    args: ["docs-mcp.js"],
  },
  requiredSecrets: [],
  configFields: [],
  expectedToolsPreview: ["search_docs"],
  tags: ["docs"],
};

function makeInstall(
  overrides: Partial<McpMarketplaceInstallView> = {},
): McpMarketplaceInstallView {
  return {
    installId: "docs-local",
    catalogId: "docs-local",
    name: "docs-local",
    titleKo: "문서 검색 MCP",
    publisher: "AgentFlow",
    trustTier: "verified_official",
    category: "docs_knowledge",
    transport: "stdio",
    riskTier: "read_only",
    pinnedVersion: "@agentflow/docs-mcp@1.2.3",
    enabled: true,
    specWithoutSecrets: { type: "stdio", command: "node", args: ["docs-mcp.js"] },
    vaultRefs: {},
    targetProviders: ["claude", "codex", "agy"],
    targetBotIds: [],
    toolManifestSha256: null,
    lastTestOk: null,
    lastTestError: null,
    lastToolCount: null,
    discoveredTools: [],
    installedAt: 1_000,
    updatedAt: 1_000,
    ...overrides,
  };
}

describe("C29 MCP wire contract parity", () => {
  it("sends atomic scoped GET/PUT/DELETE requests to /agent-config/mcp without client-side flattening", async () => {
    const calls: { method: string; path: string; body?: unknown }[] = [];
    const serverEntries: McpServerEntry[] = [
      {
        provider: "claude",
        scope: "user",
        name: "shared-docs",
        spec: { type: "stdio", command: "node", args: ["claude.js"] },
        file: "agent-config-mcp.json",
        projectId: null,
      },
      {
        provider: "agy",
        scope: "user",
        name: "shared-docs",
        spec: { type: "http", url: "https://mcp.example.com/agy" },
        file: "agent-config-mcp.json",
        projectId: null,
      },
    ];
    const fakeFetcher = {
      get: vi.fn(async (path: string, parse?: (v: unknown) => unknown) => {
        calls.push({ method: "GET", path });
        const payload = { servers: serverEntries };
        return parse ? parse(payload) : payload;
      }),
      post: vi.fn(),
      call: vi.fn(
        async (method: string, path: string, body?: unknown, parse?: (v: unknown) => unknown) => {
          calls.push({ method, path, body });
          const payload = {
            file: "agent-config-mcp.json",
            backupPath: null,
            servers: serverEntries,
          };
          return parse ? parse(payload) : payload;
        },
      ),
      raw: vi.fn(),
    };

    const api = httpAgentConfigApi(fakeFetcher as never);
    const listed = await api.listMcp("proj-a");
    expect(listed.servers).toHaveLength(2);

    await api.upsertMcp({
      provider: "agy",
      scope: "user",
      name: "shared-docs",
      spec: { type: "http", url: "https://mcp.example.com/agy" },
    });
    await api.removeMcp({
      provider: "claude",
      scope: "project",
      projectId: "proj-a",
      name: "proj-a-only",
    });

    expect(calls).toEqual([
      { method: "GET", path: "/agent-config/mcp?projectId=proj-a" },
      {
        method: "PUT",
        path: "/agent-config/mcp",
        body: {
          provider: "agy",
          scope: "user",
          name: "shared-docs",
          spec: { type: "http", url: "https://mcp.example.com/agy" },
        },
      },
      {
        method: "DELETE",
        path: "/agent-config/mcp?provider=claude&scope=project&projectId=proj-a&name=proj-a-only",
        body: undefined,
      },
    ]);
  });
});

describe("C29 UI lifecycle counterexamples", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("blocks install on cancel, unapproved owner checkbox, and failed previewTest with 0 side effects", async () => {
    const base = createMockClient();
    const previewSpy = vi.fn(async () => ({
      intentId: "mcpi_docs_1",
      intentHash: "b".repeat(64),
      expiresAt: Date.now() + 600_000,
      catalogId: "docs-local",
      installId: "docs-local",
      pinnedVersion: "@agentflow/docs-mcp@1.2.3",
      transport: "stdio" as const,
      hostCompat: "both" as const,
      currentHostKind: "local_mac" as const,
      hostCompatible: true,
      riskTier: "read_only" as const,
      defaultActionClasses: ["read_local" as const],
      resolvedSpecWithoutSecrets: {
        type: "stdio" as const,
        command: "node",
        args: ["docs-mcp.js"],
      },
      requiredSecrets: [],
      targetProviders: ["claude" as const, "agy" as const],
      targetBotIds: [],
      policyEpoch: 1,
    }));
    const previewTestSpy = vi.fn(async () => ({
      ok: false as const,
      durationMs: 12,
      stage: "spawn" as const,
      error: "Failed to spawn MCP server",
      timedOut: false,
      stderrTail: null,
      note: null,
    }));
    const installSpy = vi.fn();

    const client = {
      ...base,
      mcpMarketplace: {
        ...base.mcpMarketplace,
        catalog: vi.fn(async () => ({
          entries: [DOCS_ENTRY],
          source: "builtin" as const,
          currentHostKind: "local_mac" as const,
          remoteUpdatedAt: null,
        })),
        installs: vi.fn(async () => ({ installs: [] })),
        preview: previewSpy,
        previewTest: previewTestSpy,
        install: installSpy,
      },
    };

    renderWithClient(<McpMarketplaceView projectId="proj-1" />, client);
    expect(await screen.findByTestId("mcp-card-docs-local")).toBeTruthy();
    expect(screen.getByTestId("mcp-marketplace-scope-badge").textContent).toContain("proj-1");

    fireEvent.click(screen.getByTestId("mcp-install-open-docs-local"));
    expect(screen.getByTestId("mcp-drawer-install-id").textContent).toBe("docs-local");

    fireEvent.click(screen.getByTestId("mcp-provider-toggle-claude"));
    fireEvent.click(screen.getByTestId("mcp-install-preview-btn"));
    expect(await screen.findByTestId("mcp-install-error")).toBeTruthy();
    expect(previewSpy).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("mcp-provider-toggle-claude"));
    fireEvent.click(screen.getByTestId("mcp-provider-toggle-agy"));
    fireEvent.click(screen.getByTestId("mcp-install-preview-btn"));
    expect(await screen.findByTestId("mcp-preview-install-id")).toBeTruthy();

    fireEvent.click(screen.getByTestId("mcp-owner-confirm-checkbox"));
    fireEvent.click(screen.getByTestId("mcp-preview-test-btn"));
    expect(await screen.findByTestId("mcp-preview-test-blocked")).toBeTruthy();
    expect((screen.getByTestId("mcp-install-confirm-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );

    fireEvent.click(screen.getByTestId("mcp-install-back-btn"));
    fireEvent.click(screen.getByTestId("mcp-install-cancel-btn"));
    expect(screen.queryByTestId("mcp-install-drawer")).toBeNull();
    expect(installSpy).not.toHaveBeenCalled();
  });

  it("tracks installId, tool search, permission revoke, delete, and fresh reconnect approval", async () => {
    let currentInstalls: McpMarketplaceInstallView[] = [];
    const base = createMockClient();
    const client = {
      ...base,
      mcpMarketplace: {
        ...base.mcpMarketplace,
        catalog: vi.fn(async () => ({
          entries: [DOCS_ENTRY],
          source: "builtin" as const,
          currentHostKind: "local_mac" as const,
          remoteUpdatedAt: null,
        })),
        installs: vi.fn(async () => ({ installs: [...currentInstalls] })),
        preview: vi.fn(async () => ({
          intentId: `mcpi_${currentInstalls.length + 1}`,
          intentHash: "c".repeat(64),
          expiresAt: Date.now() + 600_000,
          catalogId: "docs-local",
          installId: "docs-local",
          pinnedVersion: "@agentflow/docs-mcp@1.2.3",
          transport: "stdio" as const,
          hostCompat: "both" as const,
          currentHostKind: "local_mac" as const,
          hostCompatible: true,
          riskTier: "read_only" as const,
          defaultActionClasses: ["read_local" as const],
          resolvedSpecWithoutSecrets: {
            type: "stdio" as const,
            command: "node",
            args: ["docs-mcp.js"],
          },
          requiredSecrets: [],
          targetProviders: ["claude" as const, "codex" as const, "agy" as const],
          targetBotIds: [],
          policyEpoch: 1,
        })),
        install: vi.fn(async () => {
          const created = makeInstall({ lastTestOk: null, discoveredTools: [] });
          currentInstalls = [created];
          return { install: created };
        }),
        testInstall: vi.fn(async () => {
          const tested = makeInstall({
            lastTestOk: true,
            lastToolCount: 1,
            discoveredTools: [{ name: "search_docs", description: "Search docs" }],
          });
          currentInstalls = [tested];
          return {
            install: tested,
            result: {
              ok: true as const,
              durationMs: 18,
              server: { name: "docs-mcp", version: "1.0.0", title: null },
              protocolVersion: "2025-03-26",
              toolCount: 1,
              morePages: false,
              tools: [{ name: "search_docs", description: "Search docs" }],
            },
          };
        }),
        toggleInstall: vi.fn(async (_id, patch) => {
          const updated = makeInstall({
            ...currentInstalls[0],
            enabled: patch.enabled ?? false,
          });
          currentInstalls = [updated];
          return { install: updated };
        }),
        uninstall: vi.fn(async (installId) => {
          currentInstalls = currentInstalls.filter((i) => i.installId !== installId);
          return { uninstalled: true as const, installId };
        }),
      },
    };

    renderWithClient(<McpMarketplaceView />, client);
    fireEvent.click(await screen.findByTestId("mcp-install-open-docs-local"));
    fireEvent.click(screen.getByTestId("mcp-install-preview-btn"));
    fireEvent.click(await screen.findByTestId("mcp-owner-confirm-checkbox"));
    fireEvent.click(screen.getByTestId("mcp-install-confirm-btn"));

    expect(await screen.findByTestId("mcp-install-id-docs-local")).toBeTruthy();
    expect(screen.getByTestId("mcp-install-usability-docs-local").textContent).toBe("사용 불가");
    expect(screen.getByTestId("mcp-tool-search-empty")).toBeTruthy();

    fireEvent.click(screen.getByTestId("mcp-test-docs-local"));
    await waitFor(() => {
      expect(screen.getByTestId("mcp-install-usability-docs-local").textContent).toBe("사용 가능");
    });
    expect(screen.getByTestId("mcp-tool-item-docs-local-search_docs")).toBeTruthy();

    fireEvent.click(screen.getByTestId("mcp-toggle-docs-local"));
    await waitFor(() => {
      expect(screen.getByTestId("mcp-install-usability-docs-local").textContent).toBe("사용 불가");
      expect(screen.queryByTestId("mcp-tool-item-docs-local-search_docs")).toBeNull();
    });

    fireEvent.click(screen.getByTestId("mcp-uninstall-docs-local"));
    await waitFor(() => {
      expect(screen.queryByTestId("mcp-installed-row-docs-local")).toBeNull();
    });

    fireEvent.click(screen.getByTestId("mcp-install-open-docs-local"));
    fireEvent.click(screen.getByTestId("mcp-install-preview-btn"));
    const confirmCheckbox = (await screen.findByTestId(
      "mcp-owner-confirm-checkbox",
    )) as HTMLInputElement;
    expect(confirmCheckbox.checked).toBe(false);
  });

  it("blocks install on previewTest throw/in-flight, invalidates on 409/bot/sync changes, and enforces 403 readonly and multi-row locks", async () => {
    const base = createMockClient();
    const secondEntry: McpCatalogEntry = {
      ...DOCS_ENTRY,
      id: "docs-second",
      name: "docs-second",
      titleKo: "두 번째 문서 MCP",
    };
    const installA = makeInstall({ installId: "docs-local", catalogId: "docs-local" });
    const installB = makeInstall({
      installId: "docs-second",
      catalogId: "docs-second",
      titleKo: "두 번째 문서 MCP",
    });

    const testDeferredA = Promise.withResolvers<{
      install: McpMarketplaceInstallView;
      result: {
        ok: true;
        durationMs: number;
        server: { name: string; version: string; title: null };
        protocolVersion: string;
        toolCount: number;
        morePages: boolean;
        tools: { name: string }[];
      };
    }>();
    const uninstallDeferredB = Promise.withResolvers<{ uninstalled: true; installId: string }>();
    const previewTestDeferred = Promise.withResolvers<never>();

    const installDeferred = Promise.withResolvers<never>();
    const previewSpy = vi.fn(async () => ({
      intentId: "mcpi_conflict_1",
      intentHash: "d".repeat(64),
      expiresAt: Date.now() + 600_000,
      catalogId: "docs-local",
      installId: "docs-local",
      pinnedVersion: "@agentflow/docs-mcp@1.2.3",
      transport: "stdio" as const,
      hostCompat: "both" as const,
      currentHostKind: "local_mac" as const,
      hostCompatible: true,
      riskTier: "read_only" as const,
      defaultActionClasses: ["read_local" as const],
      resolvedSpecWithoutSecrets: {
        type: "stdio" as const,
        command: "node",
        args: ["docs-mcp.js"],
      },
      requiredSecrets: [],
      targetProviders: ["claude" as const],
      targetBotIds: [],
      policyEpoch: 1,
    }));
    const previewTestSpy = vi.fn(() => previewTestDeferred.promise);
    const installSpy = vi.fn(() => installDeferred.promise);
    const testInstallSpy = vi.fn((id: string) => {
      if (id === "docs-local") return testDeferredA.promise;
      return Promise.reject(new Error("HTTP 403: mobile:readonly forbidden"));
    });
    const toggleInstallSpy = vi.fn(async () => {
      throw new Error("HTTP 403: mobile:readonly forbidden");
    });
    const uninstallSpy = vi.fn((id: string) => {
      if (id === "docs-second") return uninstallDeferredB.promise;
      return Promise.reject(new Error("HTTP 403: mobile:readonly forbidden"));
    });

    const client = {
      ...base,
      mcpMarketplace: {
        ...base.mcpMarketplace,
        catalog: vi.fn(async () => ({
          entries: [DOCS_ENTRY, secondEntry],
          source: "builtin" as const,
          currentHostKind: "local_mac" as const,
          remoteUpdatedAt: null,
        })),
        installs: vi.fn(async () => ({ installs: [installA, installB] })),
        preview: previewSpy,
        previewTest: previewTestSpy,
        install: installSpy,
        testInstall: testInstallSpy,
        toggleInstall: toggleInstallSpy,
        uninstall: uninstallSpy,
      },
    };

    renderWithClient(<McpMarketplaceView bots={[{ botId: "bot-1", name: "코딩봇" }]} />, client);
    expect(await screen.findByTestId("mcp-installed-row-docs-local")).toBeTruthy();
    expect(screen.getByTestId("mcp-installed-row-docs-second")).toBeTruthy();

    fireEvent.click(screen.getByTestId("mcp-test-docs-local"));
    fireEvent.click(screen.getByTestId("mcp-test-docs-local"));
    await waitFor(() => {
      expect(testInstallSpy).toHaveBeenCalledTimes(1);
    });
    expect((screen.getByTestId("mcp-uninstall-docs-local") as HTMLButtonElement).disabled).toBe(
      true,
    );

    fireEvent.click(screen.getByTestId("mcp-uninstall-docs-second"));
    fireEvent.click(screen.getByTestId("mcp-uninstall-docs-second"));
    await waitFor(() => {
      expect(uninstallSpy).toHaveBeenCalledTimes(1);
    });
    expect((screen.getByTestId("mcp-configure-docs-second") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId("mcp-test-docs-second") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("mcp-toggle-docs-second") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("mcp-test-docs-local") as HTMLButtonElement).disabled).toBe(true);

    uninstallDeferredB.reject(new Error("HTTP 403: mobile:readonly forbidden"));
    await waitFor(() => {
      expect(screen.getByTestId("mcp-marketplace-error").textContent).toContain("403");
    });
    expect((screen.getByTestId("mcp-test-docs-local") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId("mcp-installed-row-docs-second")).toBeTruthy();

    testDeferredA.resolve({
      install: {
        ...installA,
        lastTestOk: true,
        lastToolCount: 1,
        discoveredTools: [{ name: "t" }],
      },
      result: {
        ok: true,
        durationMs: 10,
        server: { name: "docs", version: "1.0.0", title: null },
        protocolVersion: "2025-03-26",
        toolCount: 1,
        morePages: false,
        tools: [{ name: "t" }],
      },
    });
    await waitFor(() => {
      expect((screen.getByTestId("mcp-uninstall-docs-local") as HTMLButtonElement).disabled).toBe(
        false,
      );
    });

    fireEvent.click(screen.getByTestId("mcp-toggle-docs-local"));
    await waitFor(() => {
      expect(screen.getByTestId("mcp-marketplace-error").textContent).toContain("403");
    });
    expect(screen.getByTestId("mcp-installed-row-docs-local")).toBeTruthy();

    fireEvent.click(screen.getByTestId("mcp-configure-docs-local"));
    fireEvent.click(screen.getByTestId("mcp-install-preview-btn"));
    fireEvent.click(await screen.findByTestId("mcp-owner-confirm-checkbox"));
    fireEvent.click(screen.getByTestId("mcp-preview-test-btn"));
    expect((screen.getByTestId("mcp-install-confirm-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );

    previewTestDeferred.reject(new Error("Network error: offline"));
    await waitFor(() => {
      expect(screen.getByTestId("mcp-preview-test-blocked")).toBeTruthy();
    });
    expect((screen.getByTestId("mcp-install-confirm-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );

    fireEvent.click(screen.getByTestId("mcp-install-back-btn"));
    fireEvent.click(screen.getByRole("button", { name: /이 봇에 연결/ }));
    fireEvent.click(screen.getByTestId("mcp-sync-native-checkbox"));
    fireEvent.click(screen.getByTestId("mcp-install-preview-btn"));
    fireEvent.click(await screen.findByTestId("mcp-owner-confirm-checkbox"));
    fireEvent.click(screen.getByTestId("mcp-install-confirm-btn"));
    await waitFor(() => {
      expect((screen.getByTestId("mcp-preview-test-btn") as HTMLButtonElement).disabled).toBe(true);
    });
    const callsBeforeInstallClick = previewTestSpy.mock.calls.length;
    fireEvent.click(screen.getByTestId("mcp-preview-test-btn"));
    expect(previewTestSpy).toHaveBeenCalledTimes(callsBeforeInstallClick);
    installDeferred.reject(new Error("HTTP 409: intent_mismatch_or_expired"));

    await waitFor(() => {
      expect(screen.getByTestId("mcp-install-error").textContent).toContain("409");
      expect(screen.getByTestId("mcp-install-preview-btn")).toBeTruthy();
    });
    expect(screen.queryByTestId("mcp-install-confirm-btn")).toBeNull();
  });
});
