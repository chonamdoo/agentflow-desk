import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProviderAccountsSettings } from "@/components/settings/provider-accounts";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("CL-27l provider probe-all", () => {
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
