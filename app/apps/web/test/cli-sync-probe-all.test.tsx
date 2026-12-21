import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ConfigFilesView } from "@/components/agents/config-files-view";
import { ProviderAccountsSettings } from "@/components/settings/provider-accounts";
import { ApiRequestError } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("CL-27l CLI sync and provider probe-all", () => {
  it("syncs CLI instructions from ConfigFilesView and distinguishes instructions_not_found", async () => {
    const base = createMockClient();
    const syncCli = vi
      .fn()
      .mockResolvedValueOnce({
        ok: true,
        outcomes: [{ root: "home", path: "~/.claude/CLAUDE.md", status: "synced" }],
      })
      .mockRejectedValueOnce(new ApiRequestError(400, "instructions_not_found", "Empty"));
    const client = {
      ...base,
      agentConfig: { ...base.agentConfig, syncCli },
    };

    renderWithClient(
      <ConfigFilesView projectId={null} kinds={["memory"]} emptyText="empty" />,
      client,
    );

    fireEvent.click(await screen.findByTestId("agent-config-sync-cli-btn"));
    fireEvent.click(screen.getByTestId("agent-config-sync-cli-confirm-btn"));
    await waitFor(() =>
      expect(screen.getByTestId("agent-config-sync-cli-outcomes").textContent).toContain("synced"),
    );

    fireEvent.click(screen.getByTestId("agent-config-sync-cli-btn"));
    fireEvent.click(screen.getByTestId("agent-config-sync-cli-confirm-btn"));
    await screen.findByTestId("agent-config-sync-cli-error");
    expect(syncCli).toHaveBeenCalledTimes(2);
  });

  it("calls POST /api/provider-accounts/probe-all and displays summary", async () => {
    const base = createMockClient();
    const probeAll = vi.fn(async () => ({
      accounts: (await base.providerAccounts.list()).accounts,
      hostKind: "local_mac" as const,
      isBOff: false,
      results: [
        { id: "default:claude", ok: true },
        { id: "default:codex", ok: false, error: "auth_required" },
      ],
    }));
    const client = {
      ...base,
      providerAccounts: { ...base.providerAccounts, probeAll },
    };

    renderWithClient(<ProviderAccountsSettings />, client, { withRouter: true });
    const btn = await screen.findByTestId("probe-all-provider-accounts-btn");
    fireEvent.click(btn);
    await waitFor(() => expect(probeAll).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(screen.getByTestId("probe-all-provider-accounts-summary").textContent).toContain("1"),
    );
  });
});
