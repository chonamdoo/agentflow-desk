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
    vi.unstubAllGlobals();
    useLocaleStore.setState({ language: "en" });
  });
  it("shows an account bundle with remaining quota and opens the full list", async () => {
    const { client, account, rows } = await fixture();
    rows.push(account("editor", [reading("5h", 82)]), account("reader", [reading("5h", 3)]));
    renderWithClient(<SubscriptionStrip bundle />, client, { withRouter: true });
    const trigger = await screen.findByRole("button", { name: /Remaining subscription limits/ });
    expect(trigger.textContent).toContain("18%");
    expect(trigger.textContent).not.toContain("97%");
    fireEvent.click(trigger);
    const popup = await screen.findByRole("dialog");
    expect(within(popup).getByText("reader")).toBeTruthy();
    expect(within(popup).getByText("editor")).toBeTruthy();
  });
  it("bounds unexpected percentages in both the strip and footer and hides non-finite values", async () => {
    const { client, account, rows } = await fixture();
    const windows = [
      reading("5h", 104, { accountId: "editor" }),
      reading("weekly", -5, { accountId: "editor" }),
      reading("daily", Number.NaN, { accountId: "editor" }),
      reading("other", Number.POSITIVE_INFINITY, { accountId: "editor" }),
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
    expect(footer.textContent).toMatch(/5h0%$/);
    fireEvent.click(screen.getByTestId("statusbar-quota-mode"));
    expect(footer.textContent).toMatch(/5h100%$/);
    const empty = await screen.findByRole("button", { name: /editor · 5h 0%/ });
    const warning = empty.querySelector('circle[stroke="var(--needs)"]');
    expect(warning).toBeTruthy();
    expect(warning?.getAttribute("stroke-dasharray")).not.toMatch(/^0 /);
    fireEvent.click(empty);
    const dialog = within(await screen.findByRole("dialog", { name: "Claude" }));
    expect(
      dialog.getAllByRole("progressbar").map((el) => el.getAttribute("aria-valuenow")),
    ).toEqual(["0", "100"]);
    expect(dialog.getAllByText("Limit unavailable")).toHaveLength(2);
  });

  it("keeps the active service visible and puts other services in overflow at two slots", async () => {
    const { client, account, rows } = await fixture();
    const selected = account("active", [reading("5h", 31, { provider: "codex" })]);
    selected.account.providerKind = "codex";
    selected.account.priority = 3;
    const second = account("second");
    second.account.providerKind = "agy";
    rows.push(account("first"), second, selected);
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(
          private readonly notify: (entries: { contentRect: { width: number } }[]) => void,
        ) {}
        observe(element: Element) {
          if (!(element instanceof HTMLFieldSetElement)) return;
          element.style.columnGap = "4px";
          const button = element.querySelector("button");
          if (button) Object.defineProperty(button, "offsetWidth", { value: 36 });
          this.notify([{ contentRect: { width: 76 } }]);
        }
        disconnect() {}
      },
    );
    renderWithClient(<SubscriptionStrip activeId="active" />, client, { withRouter: true });
    const overflow = await screen.findByRole("button", { name: "Other subscriptions +2" });
    expect(screen.getByRole("button", { name: /Codex · active · 5h 69%/ })).toBeTruthy();
    fireEvent.click(overflow);
    const dialog = within(await screen.findByRole("dialog", { name: "Other subscriptions" }));
    expect(dialog.getByText("first")).toBeTruthy();
    expect(dialog.getByText("second")).toBeTruthy();
    expect(dialog.queryByText("active")).toBeNull();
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
  it.each(["2020-01-01T00:00:00Z", "invalid"])(
    "discards reset %s and distinguishes zero without probes",
    async (resetsAt) => {
      const { client } = await fixture();
      const accounts = vi.spyOn(client.providerAccounts, "list");
      const entry = {
        provider: "future",
        accountId: "default:future",
        displayName: "Future",
        accountLabel: null,
        source: "host" as const,
        state: "available",
        remainingPercent: 0,
        windowId: "weekly",
        observedAt: null,
        resetsAt: null,
      };
      const limits = vi.spyOn(mockUsageApi, "limits").mockResolvedValue({
        summary: {
          refreshAfterSeconds: 60,
          entries: [
            entry,
            {
              ...entry,
              provider: "local",
              accountId: "local1",
              displayName: "Local",
              state: "unmetered",
              remainingPercent: null,
            },
            {
              ...entry,
              provider: "older",
              accountId: "older1",
              displayName: "Older",
              resetsAt,
              remainingPercent: 42,
            },
          ],
        },
        windows: [],
        warnPercent: 85,
        billing: {},
      });
      renderWithClient(<SubscriptionStrip />, client, { withRouter: true });
      expect(
        await screen.findByRole("button", { name: /Future · Host connection · 0%/ }),
      ).toBeTruthy();
      expect(
        screen.getByRole("button", { name: /Local · Host connection · No subscription limit/ }),
      ).toBeTruthy();
      expect(
        screen.getByRole("button", { name: /Older · Host connection · Awaiting new reading/ }),
      ).toBeTruthy();
      expect(accounts).not.toHaveBeenCalled();
      expect(limits).toHaveBeenCalledTimes(1);
    },
  );
});
