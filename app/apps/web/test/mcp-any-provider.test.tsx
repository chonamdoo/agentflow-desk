import {
  type McpServerEntry,
  McpServerListResponse,
  type SnapshotProviderDescriptor,
} from "@codeden/contracts";
import { fireEvent, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { McpServers } from "@/components/agents/mcp-servers";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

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
});
