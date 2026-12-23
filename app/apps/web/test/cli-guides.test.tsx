import type {
  AgentConfigCliDiffItem,
  AgentConfigFileLocator,
  ResponseStyleSettings,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ConfigFilesView } from "@/components/agents/config-files-view";
import { ApiRequestError } from "@/lib/api";
import type { AgentConfigSyncCliResponse } from "@/lib/api/feature-apis";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

const item = (root: string, over: Partial<AgentConfigCliDiffItem> = {}) => ({
  root,
  path: "CLAUDE.md",
  absolutePath: `/home/me/.${root}/CLAUDE.md`,
  exists: true,
  changed: true,
  additions: 3,
  deletions: 2,
  patch: `--- a\n+++ b\n-old ${root}\n+new ${root}\n`,
  ...over,
});

const same = { changed: false, additions: 0, deletions: 0, patch: "" };

const NAMES: Record<string, string> = { claude: "Claude Code", acme: "Acme CLI" };

async function setup({
  items,
  preset = "default",
  common = "",
  projectId = null,
  projectHas = false,
  tools = ["claude"],
}: {
  items: AgentConfigCliDiffItem[];
  preset?: ResponseStyleSettings["preset"];
  common?: string;
  projectId?: string | null;
  projectHas?: boolean;
  tools?: string[];
}) {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const listed = await base.agentConfig.list({});
  let current = items;
  const cliDiff = vi.fn(async () => ({
    changed: current.some((i) => i.changed),
    items: current,
  }));
  const syncCli = vi.fn(
    async (): Promise<AgentConfigSyncCliResponse> => ({ ok: true, outcomes: [] }),
  );
  const client = {
    ...base,
    getSnapshot: async () => ({
      ...snapshot,
      providers: [
        ...tools.map((id) => ({
          id,
          displayName: NAMES[id] ?? id,
          cliSyncSupported: true,
        })),
        { id: "local-llm", displayName: "Local LLM", cliSyncSupported: false },
      ],
      settings: { ...snapshot.settings, responseStyle: { preset, customText: "" } },
    }),
    agentConfig: {
      ...base.agentConfig,
      list: async (query: { projectId?: string }) => ({
        ...listed,
        files: listed.files
          .filter((f) => f.root !== "agentflow")
          .concat({
            ...(listed.files[0] as (typeof listed.files)[number]),
            root: "agentflow",
            path: "INSTRUCTIONS.md",
            name: "INSTRUCTIONS.md",
            provider: "all",
            projectId: query.projectId,
            exists: query.projectId ? projectHas : common !== "",
            sizeBytes: query.projectId ? 10 : common.length,
          }),
      }),
      read: async (locator: AgentConfigFileLocator) => ({
        ...(await base.agentConfig.read(locator)),
        content: locator.projectId ? "project text" : common,
      }),
      cliDiff,
      syncCli,
    },
  };
  renderWithClient(
    <ConfigFilesView projectId={projectId} kinds={["memory"]} emptyText="empty" />,
    client,
  );
  return {
    cliDiff,
    syncCli,
    become: (next: AgentConfigCliDiffItem[]) => {
      current = next;
    },
  };
}

async function confirm() {
  const apply = await screen.findByTestId("agent-config-sync-cli-confirm-btn");
  await waitFor(() => expect(apply).toHaveProperty("disabled", false));
  fireEvent.click(apply);
}

describe("each tool's global instructions", () => {
  it("tells apart same, different, no file and not checked", async () => {
    await setup({
      items: [item("claude"), item("codex", { exists: false, deletions: 0 })],
      tools: ["claude", "codex", "agy"],
    });
    expect((await screen.findByTestId("cli-guide-claude")).textContent).toContain("Different");
    expect(screen.getByTestId("cli-guide-claude").textContent).toContain("removed: 2");
    expect(screen.getByTestId("cli-guide-codex").textContent).toContain("No file");
    expect(screen.getByTestId("cli-guide-agy").textContent).toContain("Not checked");
  });

  it("shows and matches a tool it has never heard of", async () => {
    const { syncCli } = await setup({ items: [item("acme")], tools: ["acme"] });
    const row = await screen.findByTestId("cli-guide-acme");
    expect(row.textContent).toContain("Acme CLI");
    expect(screen.queryByTestId("cli-guide-claude")).toBeNull();
    expect(screen.queryByTestId("cli-guide-local-llm")).toBeNull();
    expect(row.textContent).toContain("Different");
    fireEvent.click(screen.getByTestId("agent-config-sync-cli-btn"));
    await confirm();
    await waitFor(() => expect(syncCli.mock.calls).toEqual([[{ targets: ["acme"] }]]));
  });

  it("can still match a tool whose file could not be compared", async () => {
    const { syncCli } = await setup({
      items: [item("claude", same)],
      tools: ["claude", "acme"],
    });
    expect((await screen.findByTestId("cli-guide-acme")).textContent).toContain("Not checked");
    fireEvent.click(screen.getByTestId("agent-config-sync-cli-btn"));
    expect((await screen.findByTestId("cli-guides-dialog")).textContent).toContain(
      "Tools that could not be checked (Acme CLI) are replaced too",
    );
    await confirm();
    await waitFor(() => expect(syncCli.mock.calls).toEqual([[{}]]));
  });

  it("does not say no tool was found when none could be compared", async () => {
    await setup({ items: [], common: "text", tools: ["acme"] });
    expect((await screen.findByTestId("cli-guide-acme")).textContent).toContain("Not checked");
    expect(screen.queryByTestId("cli-guides-idle")).toBeNull();
    expect(screen.getByTestId("agent-config-sync-cli-btn")).toBeTruthy();
  });

  it.each([
    { common: "text", projectHas: false, says: "Replaces the whole global instructions file" },
    { common: "", projectHas: true, says: "Takes out only what this app put" },
    { common: "\n", projectHas: true, says: "Takes out only what this app put" },
  ])("goes by the global instructions in a project: $says", async (given) => {
    await setup({ ...given, items: [item("claude")], preset: "none", projectId: "p-storefront" });
    fireEvent.click(await screen.findByTestId("agent-config-sync-cli-btn"));
    expect((await screen.findByTestId("cli-guides-dialog")).textContent).toContain(given.says);
  });

  it("checks again when asked, so what is confirmed is what is there now", async () => {
    const { syncCli, cliDiff } = await setup({ items: [item("claude")] });
    await screen.findByTestId("cli-guide-claude");
    let answer = () => {};
    cliDiff.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = () =>
            resolve({
              changed: true,
              items: [item("claude", { patch: "--- a\n+++ b\n-just added\n" })],
            });
        }),
    );
    fireEvent.click(screen.getByTestId("agent-config-sync-cli-btn"));
    const apply = await screen.findByTestId("agent-config-sync-cli-confirm-btn");
    expect(apply).toHaveProperty("disabled", true);
    fireEvent.click(apply);
    expect(syncCli).not.toHaveBeenCalled();
    answer();
    await waitFor(() =>
      expect(screen.getByTestId("cli-guides-dialog").textContent).toContain("-just added"),
    );
    expect(apply).toHaveProperty("disabled", false);
  });

  it("shows what changes before writing, writes only those tools, then checks again", async () => {
    const { syncCli, cliDiff, become } = await setup({
      items: [item("claude"), item("codex", same)],
    });
    syncCli.mockImplementation(async () => {
      become([item("claude", same), item("codex", same)]);
      return {
        ok: true,
        outcomes: [
          {
            root: "claude",
            path: "CLAUDE.md",
            status: "synced",
            backupPath: "/home/me/.claude/CLAUDE.md.bak-7",
          },
        ],
      };
    });
    fireEvent.click(await screen.findByTestId("agent-config-sync-cli-btn"));
    const dialog = await screen.findByTestId("cli-guides-dialog");
    expect(dialog.textContent).toContain("Replaces the whole global instructions file. Tools: 1.");
    expect(dialog.textContent).toContain("-old claude");
    expect(dialog.textContent).not.toContain("codex");
    expect(syncCli).not.toHaveBeenCalled();
    await waitFor(() =>
      expect(within(dialog).getByTestId("agent-config-sync-cli-confirm-btn")).toHaveProperty(
        "disabled",
        false,
      ),
    );
    const before = cliDiff.mock.calls.length;
    await confirm();
    expect((await screen.findByTestId("cli-guides-idle")).textContent).toContain("Every tool");
    expect(syncCli.mock.calls).toEqual([[{ targets: ["claude"] }]]);
    expect(cliDiff).toHaveBeenCalledTimes(before + 1);
    expect(screen.getByTestId("agent-config-sync-cli-outcomes").textContent).toContain(
      "Claude Code: MatchedOriginal: CLAUDE.md.bak-7",
    );
    expect(screen.queryByTestId("agent-config-sync-cli-btn")).toBeNull();
  });

  it("says why when a tool could not be written, and keeps the button", async () => {
    const { syncCli } = await setup({ items: [item("claude")] });
    syncCli.mockRejectedValueOnce(new ApiRequestError(500, "io", "disk full"));
    fireEvent.click(await screen.findByTestId("agent-config-sync-cli-btn"));
    await confirm();
    expect((await screen.findByTestId("agent-config-sync-cli-error")).textContent).toContain(
      "disk full",
    );
    expect(screen.getByTestId("agent-config-sync-cli-btn")).toBeTruthy();
  });

  it("still matches every tool when what changes cannot be read", async () => {
    const { syncCli, cliDiff } = await setup({ items: [item("claude")] });
    cliDiff.mockRejectedValue(new ApiRequestError(500, "io", "cannot read"));
    fireEvent.click(await screen.findByTestId("agent-config-sync-cli-btn"));
    await confirm();
    await waitFor(() =>
      expect(screen.getByTestId("cli-guides").textContent).toContain("cannot read"),
    );
    syncCli.mockClear();
    const button = screen.getByTestId("agent-config-sync-cli-btn");
    expect(button.textContent).toBe("Match instructions");
    fireEvent.click(button);
    const dialog = await screen.findByTestId("cli-guides-dialog");
    expect(dialog.textContent).toContain("What changes could not be checked.");
    expect(dialog.textContent).not.toContain("-old claude");
    expect(syncCli).not.toHaveBeenCalled();
    syncCli.mockResolvedValueOnce({
      ok: true,
      outcomes: [{ root: "acme", path: "ACME.md", status: "synced" }],
    });
    await confirm();
    await waitFor(() =>
      expect(screen.getByTestId("agent-config-sync-cli-outcomes").textContent).toBe(
        "acme: Matched",
      ),
    );
    expect(syncCli.mock.calls).toEqual([[{}]]);
  });

  it("says there is nothing to give when the server refuses for that reason", async () => {
    const { syncCli } = await setup({ items: [item("claude")] });
    syncCli.mockRejectedValueOnce(new ApiRequestError(400, "instructions_not_found", "Empty"));
    fireEvent.click(await screen.findByTestId("agent-config-sync-cli-btn"));
    await confirm();
    expect((await screen.findByTestId("agent-config-sync-cli-error")).textContent).toBe(
      "There are no instructions to give. Write the common instructions first.",
    );
  });

  it("does not call the tools the same when there is nothing to give them", async () => {
    await setup({ items: [item("claude", same)], preset: "none" });
    expect((await screen.findByTestId("cli-guides-idle")).textContent).toContain(
      "Write the common instructions first",
    );
    expect(screen.queryByTestId("cli-guide-claude")).toBeNull();
    expect(screen.queryByTestId("agent-config-sync-cli-btn")).toBeNull();
  });

  it("offers to take out what it put in once there is nothing left to give", async () => {
    await setup({ items: [item("claude", { additions: 0 })], preset: "none" });
    const button = await screen.findByTestId("agent-config-sync-cli-btn");
    await waitFor(() => expect(button.textContent).toBe("Take instructions out"));
    expect(screen.getByTestId("cli-guide-claude").textContent).toContain("Still there");
    fireEvent.click(button);
    expect((await screen.findByTestId("cli-guides-dialog")).textContent).toContain(
      "Takes out only what this app put",
    );
  });

  it("offers nothing when no tool was found", async () => {
    await setup({ items: [], common: "text", tools: [] });
    expect((await screen.findByTestId("cli-guides-idle")).textContent).toContain("No tool");
    expect(screen.queryByTestId("agent-config-sync-cli-btn")).toBeNull();
  });
});
