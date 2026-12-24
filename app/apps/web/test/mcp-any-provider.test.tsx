import {
  type McpServerEntry,
  McpServerListResponse,
  type SnapshotProviderDescriptor,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { PROVIDER_LABELS } from "@/components/agents/agent-config-labels";
import { McpServers } from "@/components/agents/mcp-servers";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

const SHOWN: Readonly<Record<string, string>> = {
  ...PROVIDER_LABELS,
  "local-llm": "Local LLM",
  "brand-new-cli": "Brand New CLI",
};

const REGISTRY: SnapshotProviderDescriptor[] = [
  { id: "claude", displayName: "Claude" },
  { id: "codex", displayName: "Codex" },
  { id: "agy", displayName: "Antigravity" },
  { id: "local-llm", displayName: "Local LLM" },
  { id: "brand-new-cli", displayName: "Brand New CLI" },
];

const CHANGED = {
  absolutePath: "agent-config-mcp.json",
  exists: true,
  patch: "@@ -1 +1 @@\n-old\n+new\n",
  additions: 1,
  deletions: 1,
  changed: true,
};

const entryFor = (provider: string): McpServerEntry => ({
  provider,
  scope: "user",
  name: `docs-${provider}`,
  spec: { type: "stdio", command: "node", args: [`${provider}.js`] },
  file: "agent-config-mcp.json",
  projectId: null,
});

async function setup(providers: SnapshotProviderDescriptor[] | undefined, ids: readonly string[]) {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const answer = McpServerListResponse.parse({ servers: ids.map(entryFor) });
  const client = {
    ...base,
    getSnapshot: async () => ({ ...snapshot, providers }),
    agentConfig: {
      ...base.agentConfig,
      listMcp: vi.fn(async () => answer),
      diffMcp: vi.fn(async () => CHANGED),
      upsertMcp: vi.fn(async () => ({ file: "store", backupPath: null, servers: [] })),
      removeMcp: vi.fn(async () => ({ file: "store", backupPath: null, servers: [] })),
      testMcp: vi.fn(base.agentConfig.testMcp),
    },
  };
  renderWithClient(<McpServers projectId={null} />, client);
  return client.agentConfig;
}

const row = async (provider: string) => {
  const name = await screen.findByText(`docs-${provider}`);
  const found = name.closest<HTMLElement>("[data-mcp]");
  if (!found) throw new Error(`no row for ${provider}`);
  return found;
};

describe("MCP servers of any provider", () => {
  it.each(REGISTRY)("sends $id as it came when its server is tested or removed", async (p) => {
    const api = await setup(
      REGISTRY,
      REGISTRY.map(({ id }) => id),
    );
    const target = { provider: p.id, scope: "user", name: `docs-${p.id}` };
    const server = await row(p.id);
    await waitFor(() => expect(within(server).getByText(SHOWN[p.id] ?? "")).toBeTruthy());

    fireEvent.click(within(server).getByRole("button", { name: `Test docs-${p.id}` }));
    await waitFor(() => expect(api.testMcp).toHaveBeenCalledWith(target));

    fireEvent.click(within(server).getByRole("button", { name: `Remove docs-${p.id}` }));
    await waitFor(() => expect(api.diffMcp).toHaveBeenCalledWith(target));
    const confirm = await screen.findByRole<HTMLButtonElement>("button", { name: "Remove server" });
    await waitFor(() => expect(confirm.disabled).toBe(false));
    fireEvent.click(confirm);
    await waitFor(() => expect(api.removeMcp).toHaveBeenCalledWith(target));
  });

  it.each(REGISTRY)("adds a server for $id from the server's own provider list", async (p) => {
    const api = await setup(REGISTRY, []);
    await screen.findByText("No MCP servers configured");
    fireEvent.click(screen.getByRole("button", { name: /Add server/ }));
    const dialog = await screen.findByTestId("mcp-server-dialog");
    const choices = within(within(dialog).getByTestId("mcp-provider-choice"));
    expect(choices.getAllByRole("button").map((b) => b.textContent)).toEqual(
      REGISTRY.map(({ id }) => SHOWN[id]),
    );
    fireEvent.click(choices.getByRole("button", { name: SHOWN[p.id] }));
    expect(within(dialog).getByRole("button", { name: /^User/ })).toBeTruthy();
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "docs" } });
    fireEvent.change(within(dialog).getByLabelText("Command"), { target: { value: "node" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Review & save" }));
    const request = {
      provider: p.id,
      scope: "user",
      name: "docs",
      spec: { type: "stdio", command: "node" },
    };
    await waitFor(() => expect(api.diffMcp).toHaveBeenCalledWith(request));
    const save = await screen.findByRole<HTMLButtonElement>("button", { name: "Save to file" });
    await waitFor(() => expect(save.disabled).toBe(false));
    fireEvent.click(save);
    await waitFor(() => expect(api.upsertMcp).toHaveBeenCalledWith(request));
  });

  it("edits a server under the provider it came with", async () => {
    const api = await setup(REGISTRY, ["claude", "brand-new-cli"]);
    fireEvent.click(
      within(await row("brand-new-cli")).getByRole("button", { name: "Edit docs-brand-new-cli" }),
    );
    const dialog = await screen.findByTestId("mcp-server-dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Review & save" }));
    await waitFor(() =>
      expect(api.diffMcp).toHaveBeenCalledWith({
        provider: "brand-new-cli",
        scope: "user",
        name: "docs-brand-new-cli",
        spec: entryFor("brand-new-cli").spec,
      }),
    );
  });

  it("shows why the server refused and changes nothing", async () => {
    const api = await setup(REGISTRY.slice(0, 3), ["claude", "brand-new-cli"]);
    const reason = "Unsupported MCP provider `brand-new-cli`";
    api.diffMcp.mockRejectedValue(new Error(reason));
    const testReason = "No MCP server named `docs-brand-new-cli`";
    api.testMcp.mockRejectedValue(new Error(testReason));
    const server = await row("brand-new-cli");
    expect(within(server).getByText("brand-new-cli")).toBeTruthy();

    fireEvent.click(within(server).getByRole("button", { name: "Test docs-brand-new-cli" }));
    expect(await within(server).findByText(testReason)).toBeTruthy();

    fireEvent.click(within(server).getByRole("button", { name: "Remove docs-brand-new-cli" }));
    const review = within(await screen.findByRole("dialog"));
    expect(await review.findByText(reason)).toBeTruthy();
    expect(review.queryByText(/Preparing the diff/)).toBeNull();
    expect(review.getByRole<HTMLButtonElement>("button", { name: "Remove server" }).disabled).toBe(
      true,
    );
    expect(api.removeMcp).not.toHaveBeenCalled();
  });

  it("shows the id and user scope for a provider named like a built-in property", async () => {
    await setup([{ id: "constructor", displayName: "" }], ["constructor"]);
    expect(within(await row("constructor")).getByText("constructor")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Add server/ }));
    const dialog = within(await screen.findByTestId("mcp-server-dialog"));
    const choices = within(dialog.getByTestId("mcp-provider-choice"));
    expect(choices.getByRole("button", { name: "constructor" })).toBeTruthy();
    expect(dialog.getByRole("button", { name: "User" })).toBeTruthy();
  });

  it("still offers providers when the server sends no provider list", async () => {
    const api = await setup(undefined, ["claude"]);
    await row("claude");
    fireEvent.click(screen.getByRole("button", { name: /Add server/ }));
    const dialog = await screen.findByTestId("mcp-server-dialog");
    const choices = within(within(dialog).getByTestId("mcp-provider-choice"));
    expect(choices.getAllByRole("button").length).toBeGreaterThan(0);
    expect(api.upsertMcp).not.toHaveBeenCalled();
  });
});
