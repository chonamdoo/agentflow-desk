import type { AgentConfigCliDiffItem, ResponseStyleSettings } from "@codeden/contracts";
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

async function setup({
  items,
  preset = "default",
  commonBytes = 0,
}: {
  items: AgentConfigCliDiffItem[];
  preset?: ResponseStyleSettings["preset"];
  commonBytes?: number;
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
      settings: { ...snapshot.settings, responseStyle: { preset, customText: "" } },
    }),
    agentConfig: {
      ...base.agentConfig,
      list: async () => ({
        ...listed,
        files: listed.files
          .filter((f) => f.root !== "agentflow")
          .concat({
            ...(listed.files[0] as (typeof listed.files)[number]),
            root: "agentflow",
            path: "INSTRUCTIONS.md",
            name: "INSTRUCTIONS.md",
            provider: "all",
            exists: commonBytes > 0,
            sizeBytes: commonBytes,
          }),
      }),
      cliDiff,
      syncCli,
    },
  };
  renderWithClient(
    <ConfigFilesView projectId={null} kinds={["memory"]} emptyText="empty" />,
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

describe("each tool's global instructions", () => {
  it("tells apart same, different, no file and not checked", async () => {
    await setup({ items: [item("claude"), item("codex", { exists: false, deletions: 0 })] });
    expect((await screen.findByTestId("cli-guide-claude")).textContent).toContain("Different");
    expect(screen.getByTestId("cli-guide-claude").textContent).toContain("removed: 2");
    expect(screen.getByTestId("cli-guide-codex").textContent).toContain("No file");
    expect(screen.getByTestId("cli-guide-agy").textContent).toContain("Not checked");
  });

  it("shows and matches a tool it has never heard of", async () => {
    const { syncCli } = await setup({ items: [item("acme")] });
    const row = await screen.findByTestId("cli-guide-acme");
    expect(row.textContent).toContain("acme");
    expect(row.textContent).toContain("Different");
    fireEvent.click(screen.getByTestId("agent-config-sync-cli-btn"));
    fireEvent.click(await screen.findByTestId("agent-config-sync-cli-confirm-btn"));
    await waitFor(() => expect(syncCli.mock.calls).toEqual([[{ targets: ["acme"] }]]));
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
    fireEvent.click(within(dialog).getByTestId("agent-config-sync-cli-confirm-btn"));
    expect((await screen.findByTestId("cli-guides-idle")).textContent).toContain("Every tool");
    expect(syncCli.mock.calls).toEqual([[{ targets: ["claude"] }]]);
    expect(cliDiff).toHaveBeenCalledTimes(2);
    expect(screen.getByTestId("agent-config-sync-cli-outcomes").textContent).toContain(
      "Claude Code: MatchedOriginal: CLAUDE.md.bak-7",
    );
    expect(screen.queryByTestId("agent-config-sync-cli-btn")).toBeNull();
  });

  it("says why when a tool could not be written, and keeps the button", async () => {
    const { syncCli } = await setup({ items: [item("claude")] });
    syncCli.mockRejectedValueOnce(new ApiRequestError(500, "io", "disk full"));
    fireEvent.click(await screen.findByTestId("agent-config-sync-cli-btn"));
    fireEvent.click(await screen.findByTestId("agent-config-sync-cli-confirm-btn"));
    expect((await screen.findByTestId("agent-config-sync-cli-error")).textContent).toContain(
      "disk full",
    );
    expect(screen.getByTestId("agent-config-sync-cli-btn")).toBeTruthy();
  });

  it("still matches every tool when what changes cannot be read", async () => {
    const { syncCli, cliDiff } = await setup({ items: [item("claude")] });
    cliDiff.mockRejectedValue(new ApiRequestError(500, "io", "cannot read"));
    fireEvent.click(await screen.findByTestId("agent-config-sync-cli-btn"));
    fireEvent.click(await screen.findByTestId("agent-config-sync-cli-confirm-btn"));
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
    fireEvent.click(within(dialog).getByTestId("agent-config-sync-cli-confirm-btn"));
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
    fireEvent.click(await screen.findByTestId("agent-config-sync-cli-confirm-btn"));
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
    await setup({ items: [], commonBytes: 10 });
    expect((await screen.findByTestId("cli-guides-idle")).textContent).toContain("No tool");
    expect(screen.queryByTestId("agent-config-sync-cli-btn")).toBeNull();
  });
});
