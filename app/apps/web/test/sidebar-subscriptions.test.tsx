import type { ProviderAccountWithStatus, RateLimitWindow } from "@codeden/contracts";
import { fireEvent, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AmbientStatusFooter } from "@/components/shell/ambient-bar";
import { SubscriptionStrip } from "@/components/shell/sidebar/subscription-strip";
import { mockUsageApi } from "@/components/usage/mock-data";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function reading(
  id: string,
  pct: number | null,
  overrides: Partial<RateLimitWindow> = {},
): RateLimitWindow {
  return {
    provider: "claude",
    windowId: id,
    label: id,
    status: "ok",
    usedPercent: pct,
    usedPercentAt: null,
    resetsAt: null,
    observedAt: "2024-01-01T12:00:00Z",
    stale: false,
    ...overrides,
  };
}

async function fixture() {
  const client = createMockClient();
  const list = await client.providerAccounts.list();
  const first = list.accounts[0];
  if (!first) throw new Error("missing provider");
  const account = (id: string, windows: RateLimitWindow[] = []): ProviderAccountWithStatus => ({
    account: { ...first.account, id, label: id },
    status: {
      ...first.status,
      accountId: id,
      quotaSnapshot: { ...first.status.quotaSnapshot, windows },
    },
  });
  const rows: ProviderAccountWithStatus[] = [];
  client.providerAccounts.list = async () => ({ ...list, accounts: rows });
  return { client, account, rows };
}

describe("Sidebar subscription limits", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    useLocaleStore.setState({ language: "en" });
  });
  it("labels the 5-hour summary and the tighter weekly footer in Korean and drops expired readings", async () => {
    const { client, account, rows } = await fixture();
    useLocaleStore.setState({ language: "ko" });
    const details = { accountId: "editor", accountLabel: "editor" };
    const windows = [
      reading("5h", 29, {
        ...details,
        label: "5-hour window",
        resetsAt: new Date(Date.now() + 3_600_000).toISOString(),
      }),
      reading("weekly", 69, { ...details, label: "Weekly" }),
      reading("daily", 100, { ...details, label: "Daily", resetsAt: "2024-01-02T00:00:00Z" }),
    ];
    rows.push(account("editor", windows));
    vi.spyOn(mockUsageApi, "limits").mockResolvedValue({
      windows,
      warnPercent: 80,
      billing: { claude: "subscription" },
    });
    renderWithClient(
      <>
        <SubscriptionStrip />
        <AmbientStatusFooter enableLiveQuota />
      </>,
      client,
      { withRouter: true },
    );
    const footer = await screen.findByTestId("statusbar-quota-claude");
    expect(footer.textContent).toContain("주간");
    expect(footer.textContent).toContain("31%");
    fireEvent.click(await screen.findByRole("button", { name: /editor · 5시간 71% 남음/ }));
    const dialog = within(await screen.findByRole("dialog", { name: "Claude" }));
    expect(dialog.getByText("주간")).toBeTruthy();
    expect(dialog.getByText(/^초기화 /)).toBeTruthy();
    expect(dialog.queryByText("일간")).toBeNull();
  });
  it("keeps accounts and periods separate and opens the existing report and settings destinations", async () => {
    const { client, account, rows } = await fixture();
    rows.push(
      account("backup", [reading("5h", 91)]),
      account("primary", [reading("week", 94), reading("5h", 21)]),
    );
    const api = account("api-account", [reading("5h", 99)]);
    api.account.authMode = "api_key";
    rows.push(api);
    renderWithClient(<SubscriptionStrip activeId="primary" />, client, { withRouter: true });
    const trigger = await screen.findByRole("button", { name: /Claude · primary · 5h 79%/ });
    expect(screen.getAllByRole("button")).toHaveLength(1);
    fireEvent.click(trigger);
    const dialog = within(await screen.findByRole("dialog", { name: "Claude" }));
    expect(
      dialog.getByRole("progressbar", { name: "backup · 5h" }).getAttribute("aria-valuenow"),
    ).toBe("9");
    expect(
      dialog.getByRole("progressbar", { name: "primary · week" }).getAttribute("aria-valuenow"),
    ).toBe("6");
    expect(dialog.queryByText("api-account")).toBeNull();
    expect(dialog.getByRole("link", { name: "Full usage report" }).getAttribute("href")).toBe(
      "/reports",
    );
    expect(dialog.getByRole("link", { name: "Manage accounts" }).getAttribute("href")).toBe(
      "/settings/providers",
    );
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });
  it("hides invalid readings and never attributes another account's quota to the selected service", async () => {
    const { client, account, rows } = await fixture();
    rows.push(
      account("primary", [
        reading("5h", 96, { stale: true }),
        reading("week", 3, { resetsAt: "2024-01-02T00:00:00Z" }),
        reading("other", 86, { accountId: "external" }),
        reading("wrong", 11, { provider: "codex" }),
        reading("unknown", null),
      ]),
    );
    const expired = account("expired", [reading("5h", 15)]);
    expired.status.authState = "needs_login";
    rows.push(expired);
    renderWithClient(<SubscriptionStrip />, client, { withRouter: true });
    fireEvent.click(
      await screen.findByRole("button", { name: /Claude · primary · Limit unavailable/ }),
    );
    const dialog = within(await screen.findByRole("dialog"));
    expect(dialog.queryByRole("progressbar")).toBeNull();
    expect(dialog.getByText("Sign in again.")).toBeTruthy();
    expect(dialog.getByText("Limit unavailable")).toBeTruthy();
  });
});
