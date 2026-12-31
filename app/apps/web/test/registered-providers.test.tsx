import type {
  AgentConfigFile,
  AgentSkill,
  McpCatalogEntry,
  SetupStatus,
  SnapshotProviderDescriptor,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, renderHook, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { HooksList } from "@/components/agents/hooks-list";
import { McpServerDialog } from "@/components/agents/mcp-server-dialog";
import { McpServers } from "@/components/agents/mcp-servers";
import { NewConfigFileDialog } from "@/components/agents/new-config-file-dialog";
import { useSkillSwitches } from "@/components/agents/skill-switches";
import { bindingHarnessChoices } from "@/components/bots/bot-binding-harness";
import { ConnectorCatalog } from "@/components/channels/connector-catalog";
import { McpInstallDrawer } from "@/components/mcp-marketplace/McpInstallDrawer";
import { ProviderAccountsSettings } from "@/components/settings/provider-accounts";
import { SetupChecklist } from "@/components/setup/checklist";
import { ClientProvider } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { useProviderChoices } from "@/lib/provider-choices";
import { setupKey, snapshotKey } from "@/lib/queries";
import { parseSetupStatus } from "@/lib/setup-compat";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

vi.mock("@tanstack/react-router", async (original) => ({
  ...(await original<typeof import("@tanstack/react-router")>()),
  useNavigate: () => vi.fn(),
}));
vi.mock("@/components/on-demand", () => ({
  TerminalView: () => null,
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
    skillsDir: id === "local-llm" ? null : `.${id}/skills`,
    projectSkillsDir: id === "local-llm" ? null : `.${id}/skills`,
    subagentDir: id === "claude" || id === "codex" ? `.${id}/agents` : null,
    subagentFormat: id === "claude" ? "markdown_frontmatter" : id === "codex" ? "toml" : "none",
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

  it("matches the server's setup tool list while loading and keeps unseen providers visible", async () => {
    const client = await registryClient();
    const resolved = parseSetupStatus({
      checkedAt: "2026-12-23T00:00:00.000Z",
      setupCompleted: false,
      ready: true,
      warnings: [],
      checks: [
        ...IDS.map((id) => ({
          id,
          label: `${id} check`,
          state: "missing",
          installed: false,
          message: "missing",
        })),
        {
          id: "opencode",
          label: "OpenCode",
          state: "missing",
          installed: false,
          message: "missing",
        },
        { id: "gh", label: "GitHub CLI", state: "ok", installed: true, message: "ready" },
        { id: "git", label: "git", state: "ok", installed: true, message: "ready" },
        { id: "node", label: "Node.js", state: "ok", installed: true, message: "ready" },
      ],
    });
    let finish = () => {};
    const pending = new Promise<typeof resolved>((resolve) => {
      finish = () => resolve(resolved);
    });
    renderWithClient(<SetupChecklist />, { ...client, getSetupStatus: () => pending });

    const list = await screen.findByTestId("setup-checklist");
    await waitFor(() => expect(list.querySelector('[data-check="brand-new-cli"]')).not.toBeNull());
    const pendingIds = Array.from(list.querySelectorAll("[data-check]")).map((el) =>
      el.getAttribute("data-check"),
    );
    expect(pendingIds).toEqual([...IDS, "gh", "git", "node"]);
    expect(list.querySelector('[data-check="git"]')?.textContent).toContain("git");
    expect(list.querySelector('[data-check="node"]')?.textContent).toContain("Node.js");
    expect(list.querySelector('[data-check="browser"]')).toBeNull();
    expect(screen.queryByTestId("setup-optional-providers")).toBeNull();

    finish();
    await waitFor(() => expect(list.querySelector('[data-check="opencode"]')).not.toBeNull());
    expect(list.querySelector('[data-check="brand-new-cli"]')).not.toBeNull();
    expect(screen.queryByTestId("setup-optional-providers")).toBeNull();
  });

  it("ignores an earlier recheck response when closing the fix dialog starts a newer recheck", async () => {
    const base = await registryClient();
    const makeStatus = (state: "missing" | "ok" | "error") =>
      parseSetupStatus({
        checkedAt: "2026-12-23T00:00:00.000Z",
        setupCompleted: false,
        ready: state === "ok",
        warnings: [],
        checks: [
          {
            id: "brand-new-cli",
            label: "Brand New CLI",
            state,
            installed: state === "ok",
            message: state,
            fix: { kind: "login", command: "brand-new-cli login" },
          },
          { id: "gh", label: "GitHub CLI", state: "ok", installed: true, message: "ready" },
          { id: "git", label: "git", state: "ok", installed: true, message: "ready" },
          { id: "node", label: "Node.js", state: "ok", installed: true, message: "ready" },
        ],
      });
    let resolveFirst!: (value: SetupStatus) => void;
    let resolveSecond!: (value: SetupStatus) => void;
    const first = new Promise<SetupStatus>((resolve) => {
      resolveFirst = resolve;
    });
    const second = new Promise<SetupStatus>((resolve) => {
      resolveSecond = resolve;
    });
    const getSetupStatus = vi
      .fn()
      .mockResolvedValueOnce(makeStatus("missing"))
      .mockReturnValueOnce(first)
      .mockReturnValueOnce(second);

    const { queryClient } = renderWithClient(<SetupChecklist />, { ...base, getSetupStatus });
    fireEvent.click(await screen.findByRole("button", { name: "Brand New CLI Install" }));
    fireEvent.click(screen.getByRole("button", { name: "Re-check" }));
    await waitFor(() => expect(getSetupStatus).toHaveBeenCalledTimes(2));

    fireEvent.click(screen.getByRole("button", { name: "Open in terminal" }));
    fireEvent.click(await screen.findByRole("button", { name: "Done, re-check" }));
    await waitFor(() => expect(getSetupStatus).toHaveBeenCalledTimes(3));

    resolveSecond(makeStatus("ok"));
    await waitFor(() =>
      expect(
        queryClient
          .getQueryData<SetupStatus>(setupKey)
          ?.checks.find((c) => c.id === "brand-new-cli")?.state,
      ).toBe("ok"),
    );

    resolveFirst(makeStatus("error"));
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(
      queryClient.getQueryData<SetupStatus>(setupKey)?.checks.find((c) => c.id === "brand-new-cli")
        ?.state,
    ).toBe("ok");
    expect(getSetupStatus).toHaveBeenCalledTimes(3);
  });

  it("drives botBindingHarness, mcpSse, and sdkRequired from server descriptors for aurora", async () => {
    const auroraDescriptor: SnapshotProviderDescriptor = {
      id: "aurora",
      botBindingHarness: "aurora-agent",
      displayName: "Aurora",
      loginCommand: "aurora login",
      capabilities: { readOnly: true, mcpSse: true },
    };
    const choices = bindingHarnessChoices(["ollama", "http-media"], [auroraDescriptor]);
    expect(choices.find((entry) => entry.harness === "aurora-agent")).toMatchObject({
      harness: "aurora-agent",
      label: "Aurora",
      authMode: "host_cli_login",
    });

    const base = await registryClient();
    const snapshot = await base.getSnapshot();
    const auroraStatus = parseSetupStatus({
      checkedAt: "2026-12-23T00:00:00.000Z",
      setupCompleted: false,
      ready: true,
      warnings: [],
      checks: [
        {
          id: "aurora",
          label: "Aurora",
          state: "ok",
          installed: true,
          sdkRequired: true,
          message: "ready",
        },
        {
          id: "claude",
          label: "Claude",
          state: "ok",
          installed: true,
          sdkRequired: false,
          message: "ready",
        },
      ],
    });
    const auroraClient = {
      ...base,
      getSetupStatus: async () => auroraStatus,
      getSnapshot: async () => ({ ...snapshot, providers: [auroraDescriptor] }),
    };

    renderWithClient(
      <>
        <McpServerDialog
          open
          onOpenChange={() => {}}
          projectId={null}
          editing={null}
          onSaved={() => {}}
        />
        <ConnectorCatalog />
        <SetupChecklist />
      </>,
      auroraClient,
    );
    expect(await screen.findByRole("button", { name: "SSE" })).toBeTruthy();
    const checklist = await screen.findByTestId("setup-checklist");
    const auroraRow = checklist.querySelector('[data-check="aurora"]');
    const claudeRow = checklist.querySelector('[data-check="claude"]');
    expect(auroraRow).not.toBeNull();
    expect(claudeRow).not.toBeNull();
    await waitFor(() => {
      expect(checklist.querySelectorAll('[data-check="claude-sdk"]')).toHaveLength(1);
    });
    expect(auroraRow?.nextElementSibling?.getAttribute("data-check")).toBe("claude-sdk");
    expect(claudeRow?.nextElementSibling?.getAttribute("data-check")).not.toBe("claude-sdk");
    fireEvent.click(await screen.findByTestId("catalog-mcp-preset-btn-remote-sse"));
    const sseSelect = (await screen.findByTestId(
      "catalog-mcp-provider-select",
    )) as HTMLSelectElement;
    expect(Array.from(sseSelect.options).map((opt) => opt.value)).toEqual(["aurora"]);
  });

  it("disables SSE save and explains why when no provider supports mcpSse", async () => {
    const base = await registryClient();
    const snapshot = await base.getSnapshot();
    const upsertMcp = vi.spyOn(base.agentConfig, "upsertMcp");
    const client = {
      ...base,
      getSnapshot: async () => ({
        ...snapshot,
        providers: [
          {
            id: "aurora",
            displayName: "Aurora",
            loginCommand: "aurora login",
            capabilities: { readOnly: true, mcpSse: false },
          },
        ],
      }),
    };

    renderWithClient(<ConnectorCatalog />, client);
    fireEvent.click(await screen.findByTestId("catalog-mcp-preset-btn-remote-sse"));
    const notice = await screen.findByTestId("catalog-mcp-sse-unsupported");
    expect(notice.textContent).toMatch(/SSE/);
    const sseSelect = (await screen.findByTestId(
      "catalog-mcp-provider-select",
    )) as HTMLSelectElement;
    expect(sseSelect.disabled).toBe(true);
    expect(Array.from(sseSelect.options)).toHaveLength(0);
    const saveBtn = (await screen.findByTestId("catalog-mcp-save-btn")) as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);
    fireEvent.click(saveBtn);
    expect(upsertMcp).not.toHaveBeenCalled();
  });

  it("renders server provider display names dynamically in agent config screens", async () => {
    const base = await registryClient();
    const listMcp = vi.fn(async () => ({
      servers: [
        {
          provider: "brand-new-cli",
          scope: "user" as const,
          projectId: null,
          name: "custom-mcp",
          file: "custom-mcp.json",
          spec: { type: "stdio" as const, command: "node" },
        },
        {
          provider: "claude",
          scope: "user" as const,
          projectId: null,
          name: "claude-mcp",
          file: "claude-mcp.json",
          spec: { type: "stdio" as const, command: "node" },
        },
      ],
    }));
    renderWithClient(<McpServers projectId={null} />, {
      ...base,
      agentConfig: { ...base.agentConfig, listMcp },
    });
    expect(await screen.findByText("Brand New CLI")).toBeTruthy();
    expect(await screen.findByText("Claude")).toBeTruthy();
    expect(screen.queryByText("Claude Code")).toBeNull();

    renderWithClient(
      <NewConfigFileDialog
        kind="skill"
        projectId={null}
        open
        onOpenChange={() => {}}
        onCreated={() => {}}
      />,
      base,
    );
    expect(await screen.findByRole("button", { name: "Brand New CLI" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Local LLM" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Claude Code" })).toBeNull();
  });

  it("renders server provider display names dynamically in HooksList", async () => {
    const base = await registryClient();
    const listHooks = vi.fn(async () => ({
      sources: [
        {
          provider: "claude" as const,
          scope: "user" as const,
          projectId: null,
          file: "settings.json",
          exists: true,
          disableAllHooks: false,
        },
        {
          provider: "agy" as const,
          scope: "user" as const,
          projectId: null,
          file: "agy-settings.json",
          exists: true,
          disableAllHooks: false,
        },
      ],
      hooks: [
        {
          provider: "claude" as const,
          scope: "user" as const,
          projectId: null,
          file: "settings.json",
          event: "PreToolUse",
          matcher: null,
          handler: { type: "command", command: "echo ok" },
          enabled: true,
          groupIndex: 0,
          handlerIndex: 0,
        },
        {
          provider: "agy" as const,
          scope: "user" as const,
          projectId: null,
          file: "agy-settings.json",
          event: "PostToolUse",
          matcher: null,
          handler: { type: "command", command: "echo agy" },
          enabled: true,
          groupIndex: 0,
          handlerIndex: 0,
        },
      ],
    }));
    renderWithClient(<HooksList projectId={null} />, {
      ...base,
      agentConfig: { ...base.agentConfig, listHooks },
    });
    expect(await screen.findByText("Claude")).toBeTruthy();
    expect(await screen.findByText("Antigravity")).toBeTruthy();
    expect(screen.queryByText("Claude Code")).toBeNull();
  });

  it("renders server provider display names dynamically in McpInstallDrawer", async () => {
    const client = await registryClient();
    renderWithClient(
      <McpInstallDrawer entry={MCP_ENTRY} onClose={() => {}} onInstalled={() => {}} />,
      client,
    );
    const brandNew = await screen.findByTestId("mcp-provider-toggle-brand-new-cli");
    expect(brandNew.textContent).toContain("Brand New CLI");
    const claude = await screen.findByTestId("mcp-provider-toggle-claude");
    expect(claude.textContent).toBe("Claude");
    expect(claude.textContent).not.toContain("Claude Code");
  });

  it("populates AddAccountDialog from snapshot.providers when runner.providers is empty", async () => {
    const base = await registryClient();
    const snapshot = await base.getSnapshot();
    const createSpy = vi.fn(base.providerAccounts.create);
    const client = {
      ...base,
      getSnapshot: async () => ({
        ...snapshot,
        runner: { ...snapshot.runner, providers: [] },
        providers: [
          { id: "kimi", displayName: "Kimi CLI", capabilities: { officialLogin: false } },
          { id: "custom-cli", displayName: "Custom CLI", capabilities: { officialLogin: false } },
        ],
      }),
      providerAccounts: {
        ...base.providerAccounts,
        list: async () => ({ accounts: [], hostKind: "local_mac" as const, isBOff: false }),
        create: createSpy,
      },
    };
    renderWithClient(<ProviderAccountsSettings />, client, { withRouter: true });
    fireEvent.click(await screen.findByTestId("add-provider-account-btn"));
    const select = (await screen.findByLabelText("서비스")) as HTMLSelectElement;
    expect(select.value).toBe("kimi");
    expect([...select.options].map((opt) => opt.value)).toEqual(["kimi", "custom-cli"]);
    fireEvent.change(select, { target: { value: "custom-cli" } });
    fireEvent.change(screen.getByLabelText("계정 이름 (필수)"), { target: { value: "업무용" } });
    fireEvent.change(screen.getByLabelText("인증 방식"), { target: { value: "api_key" } });
    fireEvent.change(screen.getByLabelText("API 키"), { target: { value: "secret-key" } });
    fireEvent.click(screen.getByRole("button", { name: "추가" }));
    await waitFor(() =>
      expect(createSpy).toHaveBeenCalledWith(
        expect.objectContaining({ providerKind: "custom-cli", authMode: "api_key" }),
      ),
    );
  });

  it("reads skillSwitches capability from server descriptors for unseen providers", async () => {
    const makeFile = (provider: string, name: string): AgentConfigFile => ({
      root: "home",
      provider,
      kind: "skill",
      scope: "user",
      name,
      path: `.${provider}/skills/${name}/SKILL.md`,
      absolutePath: `/home/user/.${provider}/skills/${name}/SKILL.md`,
      exists: true,
      sizeBytes: 10,
      modifiedAt: null,
    });
    const skills: AgentSkill[] = [
      {
        provider: "kimi",
        scope: "user",
        name: "kimi-skill",
        file: makeFile("kimi", "kimi-skill"),
        enabled: false,
        setIn: "/home/user/.kimi/config.toml",
      },
      {
        provider: "custom-cli",
        scope: "user",
        name: "custom-skill",
        file: makeFile("custom-cli", "custom-skill"),
        enabled: false,
        setIn: "/home/user/.custom-cli/config.toml",
      },
    ];
    const base = createMockClient();
    const client = {
      ...base,
      agentConfig: {
        ...base.agentConfig,
        listSkills: vi.fn(async () => ({ skills })),
      },
    };
    const descriptors: SnapshotProviderDescriptor[] = [
      { id: "kimi", displayName: "Kimi CLI", capabilities: { skillSwitches: true } },
      { id: "custom-cli", displayName: "Custom CLI", capabilities: { skillSwitches: false } },
    ];
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(snapshotKey, { providers: descriptors });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>{children}</ClientProvider>
      </QueryClientProvider>
    );

    const { result } = renderHook(() => useSkillSwitches(null), { wrapper });
    await waitFor(() => expect(result.current.isPending).toBe(false));

    const [firstSkill, secondSkill] = skills;
    if (!firstSkill || !secondSkill) throw new Error("expected two skills");
    expect(result.current.addon(firstSkill.file)?.muted).toBe(true);
    expect(result.current.addon(secondSkill.file)).toBeUndefined();
  });
});
