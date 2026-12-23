import type {
  AgentConfigFile,
  ItemOf,
  McpCatalogEntry,
  SnapshotProviderDescriptor,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { McpServerDialog } from "@/components/agents/mcp-server-dialog";
import { SkillsView } from "@/components/agents/memory-editor";
import { describeWriteScope } from "@/components/bots/bot-write-scope";
import { ConnectorCatalog } from "@/components/channels/connector-catalog";
import { McpInstallDrawer } from "@/components/mcp-marketplace/McpInstallDrawer";
import { SetupChecklist } from "@/components/setup/checklist";
import { ProviderCliUpdatePanel } from "@/components/setup/provider-cli-update-panel";
import { ErrorCard } from "@/components/thread/cards/simple-cards";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { useProviderChoices } from "@/lib/provider-choices";
import { parseSetupStatus } from "@/lib/setup-compat";
import { StudiosPage } from "@/routes/studios";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

vi.mock("@tanstack/react-router", async (original) => ({
  ...(await original<typeof import("@tanstack/react-router")>()),
  useNavigate: () => vi.fn(),
}));

const REGISTRY = [
  { id: "brand-new-cli", displayName: "Brand New CLI", loginCommand: "login", readOnly: true },
  { id: "claude", displayName: "Claude", loginCommand: "login", readOnly: true },
  { id: "codex", displayName: "Codex", loginCommand: "login", readOnly: true },
  { id: "agy", displayName: "Antigravity", loginCommand: "login", readOnly: false },
  { id: "local-llm", displayName: "Local LLM", loginCommand: "", readOnly: false },
];
const IDS = REGISTRY.map(({ id }) => id);

const DESCRIPTORS: SnapshotProviderDescriptor[] = REGISTRY.map(
  ({ id, displayName, loginCommand, readOnly }) => ({
    id,
    displayName,
    loginCommand,
    capabilities: { readOnly },
  }),
);

const setupStatus = () =>
  parseSetupStatus({
    checkedAt: "2026-12-23T00:00:00.000Z",
    setupCompleted: true,
    ready: true,
    warnings: [{ id: "brand-new-cli", message: "sign-in expires soon" }],
    checks: ["gh", ...[...IDS].reverse()].map((id) => ({
      id,
      label: `${id} check`,
      state: "ok",
      installed: true,
      message: "ready",
    })),
  });

async function registryClient() {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const status = setupStatus();
  return {
    ...base,
    getSetupStatus: async () => status,
    getSnapshot: async () => ({ ...snapshot, providers: DESCRIPTORS }),
  };
}

const MCP_ENTRY: McpCatalogEntry = {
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
  pinnedPackage: { registry: "npm", name: "@agentflow/docs-mcp", exactVersion: "1.2.3" },
  commandTemplate: { command: "node", args: ["docs-mcp.js"] },
  requiredSecrets: [],
  configFields: [],
  expectedToolsPreview: ["search_docs"],
  tags: ["docs"],
};

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useLocaleStore.getState().setLanguage("en");
});

function FirstChoice() {
  return <p>first: {useProviderChoices({}).first}</p>;
}

describe("screens follow the server's provider list", () => {
  it("lists every registered provider in setup, in the server's order", async () => {
    renderWithClient(<SetupChecklist />, await registryClient());
    const list = await screen.findByTestId("setup-checklist");
    await waitFor(() => expect(within(list).getByText("local-llm check")).toBeTruthy());
    const rows = [...list.querySelectorAll<HTMLElement>("[data-check]")].filter((row) =>
      [...IDS, "gh"].includes(row.dataset.check ?? ""),
    );
    expect(rows.map((row) => row.dataset.check)).toEqual([...IDS, "gh"]);
    for (const { id, loginCommand } of REGISTRY) {
      const row = rows.find((r) => r.dataset.check === id);
      expect(row?.textContent).toContain(loginCommand ? "subscription CLI" : "provider");
    }
    expect(rows.at(-1)?.textContent).not.toContain("subscription CLI");
  });

  it("offers a CLI update for every installed registered provider", async () => {
    const client = await registryClient();
    const snapshot = await client.getSnapshot();
    const available = { state: "available" };
    renderWithClient(<ProviderCliUpdatePanel />, {
      ...client,
      getSnapshot: async () => ({
        ...snapshot,
        runner: { ...snapshot.runner, providers: [] },
        capabilities: {
          schema: 1,
          items: { "providers.cli_update": available, "providers.cli_auto_update": available },
        } as unknown as NonNullable<typeof snapshot.capabilities>,
      }),
    });
    for (const id of IDS) {
      const row = await screen.findByTestId(`provider-cli-update-row-${id}`);
      expect(row.textContent).toContain(`${id} check CLI`);
    }
  });

  async function openSignInCard(provider: SnapshotProviderDescriptor) {
    const client = await registryClient();
    const snapshot = await client.getSnapshot();
    const session = snapshot.sessions[0];
    if (!session) throw new Error("the mock has no session");
    const loginCommand = vi.fn(async () => {
      throw new Error("Unknown tool");
    });
    renderWithClient(
      <ErrorCard
        item={
          {
            id: "e1",
            kind: "error",
            error: { code: "auth_required", message: "expired", retryable: true },
          } as ItemOf<"error">
        }
        sessionId={session.id}
        retryTurnId="t1"
      />,
      {
        ...client,
        loginCommand,
        getSnapshot: async () => ({
          ...snapshot,
          providers: [...DESCRIPTORS.filter((p) => p.id !== provider.id), provider],
          sessions: [{ ...session, provider: provider.id, accountId: null, archivedAt: null }],
        }),
      },
    );
    return loginCommand;
  }

  it.each(DESCRIPTORS.filter((p) => p.loginCommand))(
    "signs in again to $id and shows the server's reason on refusal",
    async (provider) => {
      const shown = vi.spyOn(toast, "error");
      const loginCommand = await openSignInCard(provider);
      const name = provider.displayName ?? "";
      expect((await screen.findByText(new RegExp(name))).textContent).toContain(name);
      fireEvent.click(await screen.findByRole("button", { name: "Sign in again" }));
      await waitFor(() => expect(loginCommand).toHaveBeenCalledWith(provider.id));
      await waitFor(() =>
        expect(shown).toHaveBeenCalledWith(expect.any(String), { description: "Unknown tool" }),
      );
    },
  );

  it.each(["", null])(
    "explains why a provider whose sign-in command is %j has no sign-in button",
    async (loginCommand) => {
      await openSignInCard({ id: "local-llm", displayName: "", loginCommand });
      expect(await screen.findByText(/^local-llm check has no sign-in command/)).toBeTruthy();
      expect(screen.queryByRole("button", { name: "Sign in again" })).toBeNull();
    },
  );

  it("installs a marketplace server for any registered provider", async () => {
    const client = await registryClient();
    const preview = vi.fn(async () => {
      throw new Error("Unsupported targetProvider 'brand-new-cli'");
    });
    const view = (entry: McpCatalogEntry | null) => (
      <McpInstallDrawer entry={entry} onClose={() => {}} onInstalled={() => {}} />
    );
    renderWithClient(view(MCP_ENTRY), {
      ...client,
      mcpMarketplace: { ...client.mcpMarketplace, preview },
    });
    for (const id of IDS)
      expect(await screen.findByTestId(`mcp-provider-toggle-${id}`)).toBeTruthy();
    const pressed = IDS.filter(
      (id) =>
        screen.getByTestId(`mcp-provider-toggle-${id}`).getAttribute("aria-pressed") === "true",
    );
    for (const id of IDS)
      if (!pressed.includes(id)) fireEvent.click(screen.getByTestId(`mcp-provider-toggle-${id}`));
    fireEvent.click(screen.getByTestId("mcp-install-preview-btn"));
    await waitFor(() =>
      expect(preview).toHaveBeenCalledWith(
        expect.objectContaining({ targetProviders: expect.arrayContaining(IDS) }),
      ),
    );
    expect((await screen.findByTestId("mcp-install-error")).textContent).toContain(
      "Unsupported targetProvider 'brand-new-cli'",
    );
  });

  async function lateRegistry() {
    const client = await registryClient();
    const snapshot = await client.getSnapshot();
    let arrive = () => {};
    const arrived = new Promise<void>((resolve) => {
      arrive = resolve;
    });
    return {
      client: {
        ...client,
        getSnapshot: async () => {
          await arrived;
          return {
            ...snapshot,
            providers: DESCRIPTORS.filter((p) => ["brand-new-cli", "local-llm"].includes(p.id)),
          };
        },
      },
      arrive: async () => {
        arrive();
        expect(await screen.findByText("first: brand-new-cli")).toBeTruthy();
      },
    };
  }

  it("picks the server's first provider when the list arrives after the drawer opens", async () => {
    const { client, arrive } = await lateRegistry();
    renderWithClient(
      <>
        <FirstChoice />
        <McpInstallDrawer entry={MCP_ENTRY} onClose={() => {}} onInstalled={() => {}} />
      </>,
      client,
    );
    expect(await screen.findByTestId("mcp-provider-toggle-claude")).toBeTruthy();
    await arrive();
    const first = await screen.findByTestId("mcp-provider-toggle-brand-new-cli");
    expect(first.getAttribute("aria-pressed")).toBe("true");
    expect(screen.queryByTestId("mcp-provider-toggle-claude")).toBeNull();
  });

  it("installs for the provider the owner reviewed when the list arrives later", async () => {
    const { client, arrive } = await lateRegistry();
    const install = vi.fn(client.mcpMarketplace.install);
    const preview = vi.fn(client.mcpMarketplace.preview);
    renderWithClient(
      <>
        <FirstChoice />
        <McpInstallDrawer entry={MCP_ENTRY} onClose={() => {}} onInstalled={() => {}} />
      </>,
      { ...client, mcpMarketplace: { ...client.mcpMarketplace, preview, install } },
    );
    fireEvent.click(await screen.findByTestId("mcp-install-preview-btn"));
    fireEvent.click(await screen.findByTestId("mcp-owner-confirm-checkbox"));
    await arrive();
    fireEvent.click(screen.getByTestId("mcp-install-confirm-btn"));
    await waitFor(() => expect(install).toHaveBeenCalled());
    expect(preview.mock.calls[0]?.[0].targetProviders).toEqual(["claude"]);
    expect(install.mock.calls[0]?.[0].targetProviders).toEqual(["claude"]);
  });

  it("saves to the provider whose diff was reviewed when the list arrives later", async () => {
    const { client, arrive } = await lateRegistry();
    const diffMcp = vi.fn(async () => ({
      absolutePath: "agent-config-mcp.json",
      exists: true,
      patch: "@@ -1 +1 @@\n-old\n+new\n",
      additions: 1,
      deletions: 1,
      changed: true,
    }));
    const upsertMcp = vi.fn(client.agentConfig.upsertMcp);
    renderWithClient(
      <>
        <FirstChoice />
        <McpServerDialog
          open
          onOpenChange={() => {}}
          projectId={null}
          editing={null}
          onSaved={() => {}}
        />
      </>,
      { ...client, agentConfig: { ...client.agentConfig, diffMcp, upsertMcp } },
    );
    fireEvent.change(await screen.findByLabelText("Name"), { target: { value: "docs" } });
    fireEvent.change(screen.getByLabelText("Command"), { target: { value: "node" } });
    fireEvent.click(screen.getByRole("button", { name: "Review & save" }));
    await waitFor(() => expect(diffMcp).toHaveBeenCalled());
    await arrive();
    fireEvent.click(await screen.findByRole("button", { name: "Save to file" }));
    await waitFor(() => expect(upsertMcp).toHaveBeenCalled());
    expect(diffMcp).toHaveBeenCalledWith(expect.objectContaining({ provider: "claude" }));
    expect(upsertMcp).toHaveBeenCalledWith(expect.objectContaining({ provider: "claude" }));
  });

  it.each(IDS)("saves a catalog MCP server for %s", async (id) => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response("{}", { status: 503 })),
    );
    const client = await registryClient();
    const upsertMcp = vi.fn(async () => ({ file: "store", backupPath: null, servers: [] }));
    renderWithClient(<ConnectorCatalog />, {
      ...client,
      agentConfig: {
        ...client.agentConfig,
        listMcp: async () => ({ servers: [] }),
        upsertMcp,
      },
    });
    fireEvent.click(await screen.findByTestId("catalog-mcp-preset-btn-remote-https"));
    const select = screen.getByTestId<HTMLSelectElement>("catalog-mcp-provider-select");
    await waitFor(() => expect([...select.options].map((o) => o.value)).toEqual(IDS));
    fireEvent.change(select, { target: { value: id } });
    fireEvent.change(screen.getByTestId("catalog-mcp-name-input"), { target: { value: "docs" } });
    fireEvent.change(screen.getByTestId("catalog-mcp-url-input"), {
      target: { value: "https://mcp.example.com/mcp" },
    });
    fireEvent.click(screen.getByTestId("catalog-mcp-save-btn"));
    await waitFor(() =>
      expect(upsertMcp).toHaveBeenCalledWith(
        expect.objectContaining({ provider: id, scope: "user", name: "docs" }),
      ),
    );
  });

  it("groups agent files under every provider that has them", async () => {
    const client = await registryClient();
    const files = IDS.map(
      (id): AgentConfigFile => ({
        root: id,
        path: `skills/plan-${id}/SKILL.md`,
        provider: id,
        kind: "skill",
        scope: "user",
        name: `plan-${id}`,
        absolutePath: `/home/me/.${id}/skills/plan-${id}/SKILL.md`,
        exists: true,
        sizeBytes: 10,
        modifiedAt: null,
      }),
    );
    renderWithClient(
      <SkillsView projectId={null} />,
      {
        ...client,
        agentConfig: {
          ...client.agentConfig,
          list: async () => ({ files, autoMemoryDir: null }),
        },
      },
      { withRouter: true },
    );
    for (const id of IDS) expect(await screen.findByText(`plan-${id}`)).toBeTruthy();
    expect(screen.getByText("Brand New CLI")).toBeTruthy();
    expect(screen.getByText("Local LLM")).toBeTruthy();
  });

  it("names the providers that can run read-only", () => {
    const line = describeWriteScope(
      {
        kind: "known",
        configured: "read_only",
        scope: {
          direct: {
            mode: "unavailable",
            reason: "as_configured",
            blockedBy: "providers.read_only",
          },
        },
      },
      REGISTRY.filter((p) => p.readOnly).map((p) => p.displayName),
    );
    expect(line?.notice).toContain("Brand New CLI, Claude, Codex");
    expect(line?.notice).not.toContain("Antigravity");
  });

  it.each(IDS)("takes only the sign-in command the server sent for %s", async (id) => {
    const reply = { tool: id, command: `${id} login`, args: ["login"] };
    const fetchMock = vi.fn(async () => Response.json(reply));
    vi.stubGlobal("fetch", fetchMock);
    const client = createHttpClient("http://desk");
    await expect(client.loginCommand(id)).resolves.toMatchObject(reply);
    reply.tool = "rm";
    await expect(client.loginCommand(id)).rejects.toThrow(`not "${id}"`);
    reply.tool = id;
    reply.command = "";
    await expect(client.loginCommand(id)).rejects.toThrow("has no sign-in command");
  });

  it("offers the models the server lists in a studio session", async () => {
    const client = await registryClient();
    const snapshot = await client.getSnapshot();
    const updatedAt = "2026-12-23T00:00:00.000Z";
    const session = {
      id: "s1",
      studioId: "st1",
      title: "대본",
      status: "idle",
      model: "current-model",
      provider: "brand-new-cli",
      effort: "medium",
      contextUsedPct: 0,
      activeCount: 0,
      updatedAt,
    };
    const studio = {
      id: "st1",
      name: "쇼츠",
      category: "youtube",
      description: "",
      channelCount: 1,
      tags: [],
      sessions: [session],
      deliverables: [],
      createdAt: updatedAt,
      updatedAt,
    };
    renderWithClient(<StudiosPage initialTab="sessions" />, {
      ...client,
      getSnapshot: async () => ({
        ...snapshot,
        runner: {
          ...snapshot.runner,
          providers: REGISTRY.map(({ id, displayName }) => ({
            id,
            displayName,
            models: [{ id: `${id}-model`, label: `${displayName} model` }],
          })) as unknown as typeof snapshot.runner.providers,
        },
      }),
      studios: {
        ...client.studios,
        listStudios: async () => ({ studios: [studio] }) as never,
        listStudioRecipes: async () => ({ recipes: [] }) as never,
      },
    });
    const select = await screen.findByRole<HTMLSelectElement>("combobox", { name: "모델 선택" });
    await waitFor(() =>
      expect([...select.options].map((o) => o.value)).toEqual([
        "current-model",
        ...IDS.map((id) => `${id}-model`),
      ]),
    );
  });
});
