import type {
  ProviderAccountWithStatus,
  RateLimitsResponse,
  RateLimitWindow,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AmbientStatusFooter } from "@/components/shell/ambient-bar";
import { SubscriptionStrip } from "@/components/shell/sidebar/subscription-strip";
import { mockUsageApi } from "@/components/usage/mock-data";
import { serverOrigin } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { setupKey } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function setupOkPayload() {
  return {
    checkedAt: "2026-12-21T04:05:19.000Z",
    setupCompleted: true,
    ready: true,
    warnings: [],
    checks: [
      {
        id: "agy",
        label: "Antigravity (agy)",
        state: "ok",
        installed: true,
        version: "1.6.1",
        executablePath: "/usr/local/bin/agy",
        loggedIn: true,
        authMethod: "cli",
        account: null,
        loginExpiresAt: null,
        message: "Signed in",
        fix: null,
        durationMs: 12,
      },
    ],
  };
}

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

  it("refreshes host limits via GET /api/setup/status?refresh=1 then /api/usage/limits without creating accounts or duplicate probes", async () => {
    useLocaleStore.setState({ language: "ko" });
    const futureReset = new Date(Date.now() + 3_600_000).toISOString();
    const observedAt = new Date().toISOString();
    const initialLimits: RateLimitsResponse = {
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "agy",
            accountId: "default:agy",
            displayName: "Antigravity (agy)",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "manual_only",
          },
        ],
      },
      windows: [],
      warnPercent: 85,
      billing: { agy: "subscription" },
    };
    const refreshedLimits: RateLimitsResponse = {
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "agy",
            accountId: "default:agy",
            displayName: "Antigravity (agy)",
            accountLabel: null,
            source: "host",
            state: "available",
            remainingPercent: 64,
            observedAt,
            resetsAt: futureReset,
            windowId: "5h",
            validity: "fresh",
            unavailableReason: null,
          },
        ],
      },
      windows: [
        reading("5h", 36, {
          provider: "agy",
          accountId: "default:agy",
          label: "5h",
          observedAt,
          usedPercentAt: observedAt,
          resetsAt: futureReset,
        }),
        reading("weekly", 37, {
          provider: "agy",
          accountId: "default:agy",
          label: "Weekly",
          observedAt,
          usedPercentAt: observedAt,
          resetsAt: futureReset,
        }),
      ],
      warnPercent: 85,
      billing: { agy: "subscription" },
    };

    const calls: string[] = [];
    const pendingSetup = Promise.withResolvers<Response>();
    let limitsCount = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const rawUrl =
          typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const url = new URL(rawUrl, serverOrigin);
        const method = (init?.method ?? "GET").toUpperCase();
        calls.push(`${method} ${url.pathname}${url.search}`);
        if (url.pathname === "/api/usage/limits") {
          limitsCount += 1;
          return jsonResponse(limitsCount === 1 ? initialLimits : refreshedLimits);
        }
        if (url.pathname === "/api/setup/status" && url.search === "?refresh=1") {
          return pendingSetup.promise;
        }
        throw new Error(`Unexpected fetch: ${method} ${url.pathname}${url.search}`);
      }),
    );

    const client = createHttpClient(serverOrigin);
    const { queryClient } = renderWithClient(<SubscriptionStrip />, client, { withRouter: true });

    const trigger = await screen.findByRole("button", {
      name: /Antigravity \(agy\) · 기본 연결 · 수동 새로고침 필요/,
    });
    expect(calls).toEqual(["GET /api/usage/limits"]);

    fireEvent.click(trigger);
    const dialog = within(await screen.findByRole("dialog", { name: "Antigravity (agy)" }));
    expect(dialog.getByText("수동 새로고침 필요")).toBeTruthy();
    expect(calls).toEqual(["GET /api/usage/limits"]);

    const refreshBtn = dialog.getByRole("button", { name: "한도 새로고침" });
    fireEvent.click(refreshBtn);
    fireEvent.click(refreshBtn);

    await waitFor(() => {
      expect(dialog.getByRole("button", { name: "한도 확인 중…" })).toBeTruthy();
    });
    expect(
      (dialog.getByRole("button", { name: "한도 확인 중…" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(calls).toEqual(["GET /api/usage/limits", "GET /api/setup/status?refresh=1"]);

    pendingSetup.resolve(jsonResponse(setupOkPayload()));

    await waitFor(() => {
      expect(dialog.getByText("64% 남음")).toBeTruthy();
      expect(dialog.getByText("63% 남음")).toBeTruthy();
    });
    expect(
      dialog.getAllByRole("progressbar").map((el) => el.getAttribute("aria-valuenow")),
    ).toEqual(["64", "63"]);
    expect(calls).toEqual([
      "GET /api/usage/limits",
      "GET /api/setup/status?refresh=1",
      "GET /api/usage/limits",
    ]);
    expect(queryClient.getQueryData(setupKey)).toBeTruthy();
  });

  it("surfaces failures from both setup refresh and subsequent usage limits fetch without swallowing errors", async () => {
    const initialLimits: RateLimitsResponse = {
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "agy",
            accountId: "default:agy",
            displayName: "Antigravity (agy)",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "manual_only",
          },
        ],
      },
      windows: [],
      warnPercent: 85,
      billing: { agy: "subscription" },
    };

    const calls: string[] = [];
    let setupCalls = 0;
    let limitsCalls = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const rawUrl =
          typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const url = new URL(rawUrl, serverOrigin);
        const method = (init?.method ?? "GET").toUpperCase();
        calls.push(`${method} ${url.pathname}${url.search}`);
        if (url.pathname === "/api/usage/limits") {
          limitsCalls += 1;
          if (limitsCalls === 1) return jsonResponse(initialLimits);
          return jsonResponse({ error: { code: "internal", message: "limits failed" } }, 500);
        }
        if (url.pathname === "/api/setup/status" && url.search === "?refresh=1") {
          setupCalls += 1;
          if (setupCalls === 1) {
            return jsonResponse({ error: { code: "internal", message: "probe failed" } }, 500);
          }
          return jsonResponse(setupOkPayload());
        }
        throw new Error(`Unexpected fetch: ${method} ${url.pathname}${url.search}`);
      }),
    );

    renderWithClient(<SubscriptionStrip />, createHttpClient(serverOrigin), { withRouter: true });

    const trigger = await screen.findByRole("button", {
      name: /Antigravity \(agy\) · Host connection · Manual refresh required/,
    });
    fireEvent.click(trigger);
    const dialog = within(await screen.findByRole("dialog", { name: "Antigravity (agy)" }));

    fireEvent.click(dialog.getByRole("button", { name: "Refresh limits" }));
    expect(await dialog.findByRole("alert")).toBeTruthy();
    expect(dialog.getByRole("alert").textContent).toBe("Could not refresh limits.");
    expect(calls).toEqual(["GET /api/usage/limits", "GET /api/setup/status?refresh=1"]);

    fireEvent.click(dialog.getByRole("button", { name: "Refresh limits" }));
    await waitFor(() => {
      expect(calls).toEqual([
        "GET /api/usage/limits",
        "GET /api/setup/status?refresh=1",
        "GET /api/setup/status?refresh=1",
        "GET /api/usage/limits",
      ]);
    });
    expect(await dialog.findByRole("alert")).toBeTruthy();
    expect(dialog.getByRole("alert").textContent).toBe("Could not refresh limits.");
  });

  it("keeps isolated profiles separate from host windows and hides host refresh on isolated-only popovers", async () => {
    const futureReset = new Date(Date.now() + 3_600_000).toISOString();
    const observedAt = new Date().toISOString();
    const limitsPayload: RateLimitsResponse = {
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "agy",
            accountId: "default:agy",
            displayName: "Antigravity (agy)",
            accountLabel: null,
            source: "host",
            state: "available",
            remainingPercent: 64,
            observedAt,
            resetsAt: futureReset,
            windowId: "5h",
            validity: "fresh",
            unavailableReason: null,
            manualRefreshAllowed: true,
          },
          {
            provider: "agy",
            accountId: "agy-work",
            displayName: "Antigravity (agy)",
            accountLabel: "Work",
            source: "account",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "manual_only",
            manualRefreshAllowed: false,
          },
          {
            provider: "codex",
            accountId: "codex-work",
            displayName: "Codex",
            accountLabel: "Codex Work",
            source: "account",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "manual_only",
            manualRefreshAllowed: false,
          },
        ],
      },
      windows: [
        reading("5h", 36, {
          provider: "agy",
          accountId: "default:agy",
          label: "5h",
          observedAt,
          usedPercentAt: observedAt,
          resetsAt: futureReset,
        }),
        reading("weekly", 37, {
          provider: "agy",
          accountId: "default:agy",
          label: "Weekly",
          observedAt,
          usedPercentAt: observedAt,
          resetsAt: futureReset,
        }),
      ],
      warnPercent: 85,
      billing: { agy: "subscription", codex: "subscription" },
    };

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const rawUrl =
          typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const url = new URL(rawUrl, serverOrigin);
        if (url.pathname === "/api/usage/limits") return jsonResponse(limitsPayload);
        throw new Error(`Unexpected fetch: ${url.pathname}${url.search}`);
      }),
    );

    renderWithClient(<SubscriptionStrip />, createHttpClient(serverOrigin), { withRouter: true });

    fireEvent.click(
      await screen.findByRole("button", { name: /Antigravity \(agy\) · Host connection · 5h 64%/ }),
    );
    const agyDialog = within(await screen.findByRole("dialog", { name: "Antigravity (agy)" }));
    expect(agyDialog.getByText("Work")).toBeTruthy();
    expect(agyDialog.getByText("Manual refresh required")).toBeTruthy();
    expect(
      agyDialog.getAllByRole("progressbar").map((el) => el.getAttribute("aria-label")),
    ).toEqual(["Host connection · 5h", "Host connection · Weekly"]);
    expect(agyDialog.getByRole("button", { name: "Refresh limits" })).toBeTruthy();

    fireEvent.keyDown(document, { key: "Escape" });

    fireEvent.click(
      await screen.findByRole("button", { name: /Codex · Codex Work · Manual refresh required/ }),
    );
    const codexDialog = within(await screen.findByRole("dialog", { name: "Codex" }));
    expect(codexDialog.getByText("Manual refresh required")).toBeTruthy();
    expect(codexDialog.queryByRole("button", { name: "Refresh limits" })).toBeNull();
  });

  it("distinguishes expired, manual-only, auth-required, not-supported, unknown, and actual 0%", async () => {
    const futureReset = new Date(Date.now() + 3_600_000).toISOString();
    const observedAt = new Date().toISOString();
    const limitsPayload: RateLimitsResponse = {
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "zero",
            accountId: "default:zero",
            displayName: "Zero",
            accountLabel: null,
            source: "host",
            state: "available",
            remainingPercent: 0,
            observedAt,
            resetsAt: futureReset,
            windowId: "5h",
            validity: "fresh",
            unavailableReason: null,
          },
          {
            provider: "expired",
            accountId: "default:expired",
            displayName: "Expired",
            accountLabel: null,
            source: "host",
            state: "available",
            remainingPercent: 72,
            observedAt,
            resetsAt: futureReset,
            windowId: "5h",
            validity: "expired",
            unavailableReason: null,
          },
          {
            provider: "manual",
            accountId: "default:manual",
            displayName: "Manual",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "manual_only",
          },
          {
            provider: "auth",
            accountId: "default:auth",
            displayName: "Auth",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "auth_failed",
          },
          {
            provider: "unsupported",
            accountId: "default:unsupported",
            displayName: "Unsupported",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "not_supported",
          },
          {
            provider: "unknown",
            accountId: "default:unknown",
            displayName: "Unknown",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: null,
          },
        ],
      },
      windows: [
        reading("5h", 100, {
          provider: "zero",
          accountId: "default:zero",
          label: "5h",
          status: "limited",
          observedAt,
          usedPercentAt: observedAt,
          resetsAt: futureReset,
        }),
        reading("5h", 28, {
          provider: "expired",
          accountId: "default:expired",
          label: "5h",
          observedAt,
          usedPercentAt: observedAt,
          resetsAt: futureReset,
        }),
      ],
      warnPercent: 85,
      billing: {},
    };

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const rawUrl =
          typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const url = new URL(rawUrl, serverOrigin);
        if (url.pathname === "/api/usage/limits") return jsonResponse(limitsPayload);
        throw new Error(`Unexpected fetch: ${url.pathname}${url.search}`);
      }),
    );

    renderWithClient(<SubscriptionStrip />, createHttpClient(serverOrigin), { withRouter: true });

    const zeroBtn = await screen.findByRole("button", {
      name: /Zero · Host connection · 5h 0% left/,
    });
    expect(zeroBtn.querySelector('circle[stroke="var(--needs)"]')).toBeTruthy();

    const expiredBtn = screen.getByRole("button", {
      name: /Expired · Host connection · Awaiting new reading/,
    });
    expect(expiredBtn.getAttribute("aria-label")).not.toContain("72%");
    expect(expiredBtn.querySelector('circle[stroke="var(--line)"]')).toBeTruthy();

    expect(
      screen.getByRole("button", { name: /Manual · Host connection · Manual refresh required/ }),
    ).toBeTruthy();
    expect(
      screen.getByRole("button", { name: /Auth · Host connection · Sign in again\./ }),
    ).toBeTruthy();
    expect(
      screen.getByRole("button", {
        name: /Unsupported · Host connection · Limit check not supported/,
      }),
    ).toBeTruthy();

    const unknownBtn = screen.getByRole("button", {
      name: /Unknown · Host connection · Limit unavailable/,
    });
    expect(unknownBtn.querySelector('circle[stroke="var(--line)"]')).toBeTruthy();
    expect(unknownBtn.querySelector('circle[stroke="var(--needs)"]')).toBeNull();
  });

  it("gates manual refresh by manualRefreshAllowed with old-server manual_only host fallback and blocks wrong-service triggers", async () => {
    const futureReset = new Date(Date.now() + 3_600_000).toISOString();
    const observedAt = new Date().toISOString();
    const limitsPayload: RateLimitsResponse = {
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "claude",
            accountId: "default:claude",
            displayName: "Claude",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: null,
            manualRefreshAllowed: false,
          },
          {
            provider: "unsupported",
            accountId: "default:unsupported",
            displayName: "Unsupported",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "not_supported",
            manualRefreshAllowed: false,
          },
          {
            provider: "signedout",
            accountId: "default:signedout",
            displayName: "SignedOut",
            accountLabel: null,
            source: "host",
            state: "needs_login",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "auth_failed",
            manualRefreshAllowed: true,
          },
          {
            provider: "expired",
            accountId: "default:expired",
            displayName: "ExpiredHost",
            accountLabel: null,
            source: "host",
            state: "expired",
            remainingPercent: null,
            observedAt,
            resetsAt: futureReset,
            windowId: "5h",
            validity: "expired",
            unavailableReason: null,
            manualRefreshAllowed: true,
          },
          {
            provider: "fetchfailed",
            accountId: "default:fetchfailed",
            displayName: "FetchFailedHost",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "fetch_failed",
            manualRefreshAllowed: true,
          },
          {
            provider: "legacymanual",
            accountId: "default:legacymanual",
            displayName: "LegacyManual",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "manual_only",
          },
          {
            provider: "legacypassive",
            accountId: "default:legacypassive",
            displayName: "LegacyPassive",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: null,
          },
        ],
      },
      windows: [],
      warnPercent: 85,
      billing: {},
    };

    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const rawUrl =
          typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const url = new URL(rawUrl, serverOrigin);
        calls.push(`${url.pathname}${url.search}`);
        if (url.pathname === "/api/usage/limits") return jsonResponse(limitsPayload);
        throw new Error(`Unexpected fetch: ${url.pathname}${url.search}`);
      }),
    );

    renderWithClient(<SubscriptionStrip />, createHttpClient(serverOrigin), { withRouter: true });

    const checkPopover = async (
      buttonPattern: RegExp,
      dialogName: string,
      expectedText: string,
      expectsRefresh: boolean,
    ) => {
      fireEvent.click(await screen.findByRole("button", { name: buttonPattern }));
      const dialog = within(await screen.findByRole("dialog", { name: dialogName }));
      expect(dialog.getByText(expectedText)).toBeTruthy();
      if (expectsRefresh) {
        expect(dialog.getByRole("button", { name: "Refresh limits" })).toBeTruthy();
      } else {
        expect(dialog.queryByRole("button", { name: "Refresh limits" })).toBeNull();
      }
      fireEvent.keyDown(document, { key: "Escape" });
    };

    await checkPopover(
      /Claude · Host connection · Limit unavailable/,
      "Claude",
      "Limit unavailable",
      false,
    );
    await checkPopover(
      /Unsupported · Host connection · Limit check not supported/,
      "Unsupported",
      "Limit check not supported",
      false,
    );
    await checkPopover(
      /SignedOut · Host connection · Sign in again\./,
      "SignedOut",
      "Sign in again.",
      false,
    );
    await checkPopover(
      /ExpiredHost · Host connection · Awaiting new reading/,
      "ExpiredHost",
      "Awaiting new reading",
      true,
    );
    await checkPopover(
      /FetchFailedHost · Host connection · Limit unavailable/,
      "FetchFailedHost",
      "Limit unavailable",
      true,
    );
    await checkPopover(
      /LegacyManual · Host connection · Manual refresh required/,
      "LegacyManual",
      "Manual refresh required",
      true,
    );
    await checkPopover(
      /LegacyPassive · Host connection · Limit unavailable/,
      "LegacyPassive",
      "Limit unavailable",
      false,
    );
    expect(calls).toEqual(["/api/usage/limits"]);
  });

  it("retains last known limits in sidebar popover on failed update and recovers on retry", async () => {
    const futureReset = new Date(Date.now() + 3_600_000).toISOString();
    const observedAt = new Date().toISOString();
    const makePayload = (fiveHourUsed: number, weeklyUsed: number): RateLimitsResponse => ({
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "agy",
            accountId: "default:agy",
            displayName: "Antigravity (agy)",
            accountLabel: null,
            source: "host",
            state: "available",
            remainingPercent: 100 - fiveHourUsed,
            observedAt,
            resetsAt: futureReset,
            windowId: "5h",
            validity: "fresh",
            unavailableReason: null,
            manualRefreshAllowed: true,
          },
        ],
      },
      windows: [
        reading("5h", fiveHourUsed, {
          provider: "agy",
          accountId: "default:agy",
          label: "5h",
          observedAt,
          usedPercentAt: observedAt,
          resetsAt: futureReset,
        }),
        reading("weekly", weeklyUsed, {
          provider: "agy",
          accountId: "default:agy",
          label: "Weekly",
          observedAt,
          usedPercentAt: observedAt,
          resetsAt: futureReset,
        }),
      ],
      warnPercent: 85,
      billing: { agy: "subscription" },
    });

    let limitsCalls = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const rawUrl =
          typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const url = new URL(rawUrl, serverOrigin);
        if (url.pathname === "/api/usage/limits") {
          limitsCalls += 1;
          if (limitsCalls === 1) return jsonResponse(makePayload(36, 37));
          if (limitsCalls === 2) {
            return jsonResponse({ error: { code: "internal", message: "limits failed" } }, 500);
          }
          return jsonResponse(makePayload(42, 43));
        }
        if (url.pathname === "/api/setup/status" && url.search === "?refresh=1") {
          return jsonResponse(setupOkPayload());
        }
        throw new Error(`Unexpected fetch: ${url.pathname}${url.search}`);
      }),
    );

    renderWithClient(<SubscriptionStrip />, createHttpClient(serverOrigin), { withRouter: true });

    fireEvent.click(
      await screen.findByRole("button", { name: /Antigravity \(agy\) · Host connection · 5h 64%/ }),
    );
    const dialog = within(await screen.findByRole("dialog", { name: "Antigravity (agy)" }));
    expect(dialog.getByText("64% left")).toBeTruthy();
    expect(dialog.getByText("63% left")).toBeTruthy();

    fireEvent.click(dialog.getByRole("button", { name: "Refresh limits" }));
    expect(await dialog.findByRole("alert")).toBeTruthy();
    expect(dialog.getByRole("alert").textContent).toBe("Could not refresh limits.");
    expect(dialog.getByText("64% left")).toBeTruthy();
    expect(dialog.getByText("63% left")).toBeTruthy();
    expect(screen.queryByText("Usage unavailable")).toBeNull();

    const retryBtn = dialog.getByRole("button", { name: "Refresh limits" }) as HTMLButtonElement;
    expect(retryBtn.disabled).toBe(false);
    fireEvent.click(retryBtn);

    await waitFor(() => {
      expect(dialog.getByText("58% left")).toBeTruthy();
      expect(dialog.getByText("57% left")).toBeTruthy();
    });
    expect(dialog.queryByRole("alert")).toBeNull();
  });

  it("explicitly names the refreshable host in a multi-service bundle popover", async () => {
    const limitsPayload: RateLimitsResponse = {
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "claude",
            accountId: "default:claude",
            displayName: "Claude",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: null,
            manualRefreshAllowed: false,
          },
          {
            provider: "agy",
            accountId: "default:agy",
            displayName: "Antigravity (agy)",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "manual_only",
            manualRefreshAllowed: true,
          },
        ],
      },
      windows: [],
      warnPercent: 85,
      billing: { claude: "subscription", agy: "subscription" },
    };

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const rawUrl =
          typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const url = new URL(rawUrl, serverOrigin);
        if (url.pathname === "/api/usage/limits") return jsonResponse(limitsPayload);
        throw new Error(`Unexpected fetch: ${url.pathname}${url.search}`);
      }),
    );

    renderWithClient(<SubscriptionStrip bundle />, createHttpClient(serverOrigin), {
      withRouter: true,
    });

    fireEvent.click(await screen.findByRole("button", { name: /Remaining subscription limits/ }));
    const dialog = within(await screen.findByRole("dialog"));
    expect(
      dialog.getByRole("button", { name: "Refresh Antigravity (agy) host limits" }),
    ).toBeTruthy();
  });

  it("preserves in-flight host refresh across popover close and reopen, surfaces failure, and retries without parallel requests", async () => {
    const futureReset = new Date(Date.now() + 3_600_000).toISOString();
    const observedAt = new Date().toISOString();
    const initialLimits: RateLimitsResponse = {
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "agy",
            accountId: "default:agy",
            displayName: "Antigravity (agy)",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "manual_only",
            manualRefreshAllowed: true,
          },
        ],
      },
      windows: [],
      warnPercent: 85,
      billing: { agy: "subscription" },
    };
    const refreshedLimits: RateLimitsResponse = {
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "agy",
            accountId: "default:agy",
            displayName: "Antigravity (agy)",
            accountLabel: null,
            source: "host",
            state: "available",
            remainingPercent: 64,
            observedAt,
            resetsAt: futureReset,
            windowId: "5h",
            validity: "fresh",
            unavailableReason: null,
            manualRefreshAllowed: true,
          },
        ],
      },
      windows: [
        reading("5h", 36, {
          provider: "agy",
          accountId: "default:agy",
          label: "5h",
          observedAt,
          usedPercentAt: observedAt,
          resetsAt: futureReset,
        }),
        reading("weekly", 37, {
          provider: "agy",
          accountId: "default:agy",
          label: "Weekly",
          observedAt,
          usedPercentAt: observedAt,
          resetsAt: futureReset,
        }),
      ],
      warnPercent: 85,
      billing: { agy: "subscription" },
    };

    const calls: string[] = [];
    const firstSetup = Promise.withResolvers<Response>();
    const secondSetup = Promise.withResolvers<Response>();
    let setupCalls = 0;
    let limitsCalls = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const rawUrl =
          typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const url = new URL(rawUrl, serverOrigin);
        const method = (init?.method ?? "GET").toUpperCase();
        calls.push(`${method} ${url.pathname}${url.search}`);
        if (url.pathname === "/api/usage/limits") {
          limitsCalls += 1;
          return jsonResponse(limitsCalls === 1 ? initialLimits : refreshedLimits);
        }
        if (url.pathname === "/api/setup/status" && url.search === "?refresh=1") {
          setupCalls += 1;
          return setupCalls === 1 ? firstSetup.promise : secondSetup.promise;
        }
        throw new Error(`Unexpected fetch: ${method} ${url.pathname}${url.search}`);
      }),
    );

    renderWithClient(<SubscriptionStrip />, createHttpClient(serverOrigin), { withRouter: true });

    const trigger = await screen.findByRole("button", {
      name: /Antigravity \(agy\) · Host connection · Manual refresh required/,
    });
    fireEvent.click(trigger);
    const firstDialog = within(await screen.findByRole("dialog", { name: "Antigravity (agy)" }));

    fireEvent.click(firstDialog.getByRole("button", { name: "Refresh limits" }));
    await waitFor(() => {
      expect(firstDialog.getByRole("button", { name: "Refreshing limits…" })).toBeTruthy();
    });
    expect(calls).toEqual(["GET /api/usage/limits", "GET /api/setup/status?refresh=1"]);

    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(trigger);
    const reopenedDialog = within(await screen.findByRole("dialog", { name: "Antigravity (agy)" }));
    const pendingBtn = reopenedDialog.getByRole("button", {
      name: "Refreshing limits…",
    }) as HTMLButtonElement;
    expect(pendingBtn.disabled).toBe(true);
    expect(pendingBtn.querySelector("svg")?.getAttribute("class")).toContain("animate-spin");
    fireEvent.click(pendingBtn);
    expect(calls).toEqual(["GET /api/usage/limits", "GET /api/setup/status?refresh=1"]);

    firstSetup.resolve(jsonResponse({ error: { code: "internal", message: "probe failed" } }, 500));
    expect(await reopenedDialog.findByRole("alert")).toBeTruthy();
    expect(reopenedDialog.getByRole("alert").textContent).toBe("Could not refresh limits.");

    const retryBtn = reopenedDialog.getByRole("button", {
      name: "Refresh limits",
    }) as HTMLButtonElement;
    expect(retryBtn.disabled).toBe(false);
    expect(retryBtn.querySelector("svg")?.getAttribute("class") ?? "").not.toContain(
      "animate-spin",
    );
    expect(calls).toEqual(["GET /api/usage/limits", "GET /api/setup/status?refresh=1"]);

    fireEvent.click(retryBtn);
    fireEvent.click(retryBtn);
    await waitFor(() => {
      expect(reopenedDialog.getByRole("button", { name: "Refreshing limits…" })).toBeTruthy();
    });
    expect(calls).toEqual([
      "GET /api/usage/limits",
      "GET /api/setup/status?refresh=1",
      "GET /api/setup/status?refresh=1",
    ]);

    secondSetup.resolve(jsonResponse(setupOkPayload()));
    await waitFor(() => {
      expect(reopenedDialog.getByText("64% left")).toBeTruthy();
      expect(reopenedDialog.getByText("63% left")).toBeTruthy();
    });
    expect(
      reopenedDialog.getAllByRole("progressbar").map((el) => el.getAttribute("aria-valuenow")),
    ).toEqual(["64", "63"]);
    expect(reopenedDialog.queryByRole("alert")).toBeNull();
    expect(calls).toEqual([
      "GET /api/usage/limits",
      "GET /api/setup/status?refresh=1",
      "GET /api/setup/status?refresh=1",
      "GET /api/usage/limits",
    ]);
  });

  it("displays paired limiting window percent and reset time from server summary and keeps unmeasured limited distinct from 0%", async () => {
    const { client } = await fixture();
    const futureWeeklyReset = new Date(Date.now() + 5 * 3_600_000).toISOString();
    const measuredAt = new Date().toISOString();
    vi.spyOn(mockUsageApi, "limits").mockResolvedValue({
      summary: {
        refreshAfterSeconds: 60,
        entries: [
          {
            provider: "codex",
            accountId: "cx-a",
            displayName: "Codex",
            accountLabel: "Work",
            source: "account",
            state: "available",
            remainingPercent: 10,
            observedAt: measuredAt,
            resetsAt: futureWeeklyReset,
            windowId: "weekly",
            validity: "fresh",
            limitingWindowId: "weekly",
            limitingRemainingPercent: 10,
            limitingResetsAt: futureWeeklyReset,
            limitingUsedPercentAt: measuredAt,
            earliestResetsAt: new Date(Date.now() + 3_600_000).toISOString(),
            authGeneration: 2,
          },
          {
            provider: "claude",
            accountId: "cl-b",
            displayName: "Claude",
            accountLabel: "Restricted",
            source: "account",
            state: "restricted",
            remainingPercent: null,
            observedAt: measuredAt,
            resetsAt: null,
            windowId: null,
            validity: "fresh",
            limitingWindowId: null,
            limitingRemainingPercent: null,
            limitingResetsAt: null,
            limitingUsedPercentAt: null,
            earliestResetsAt: null,
            authGeneration: 1,
          },
        ],
      },
      windows: [],
      warnPercent: 85,
      billing: { codex: "subscription", claude: "subscription" },
    });

    renderWithClient(<SubscriptionStrip />, client, { withRouter: true });
    const codexBtn = await screen.findByRole("button", {
      name: /Codex · Work · Weekly 10% left/,
    });
    expect(codexBtn).toBeTruthy();
    fireEvent.click(codexBtn);
    const codexDialog = within(await screen.findByRole("dialog", { name: "Codex" }));
    expect(codexDialog.getByText(/Weekly · 10% left/)).toBeTruthy();
    expect(codexDialog.getByText(/^Resets /)).toBeTruthy();
    fireEvent.keyDown(document, { key: "Escape" });

    const claudeBtn = await screen.findByRole("button", {
      name: /Claude · Restricted · Limit reached/,
    });
    expect(claudeBtn.getAttribute("aria-label")).not.toContain("0%");
  });

  it("prioritizes unmeasured restricted window over healthy 80% window in AmbientStatusFooter fallback", async () => {
    const { client } = await fixture();
    const futureReset = new Date(Date.now() + 3_600_000).toISOString();
    vi.spyOn(mockUsageApi, "limits").mockResolvedValue({
      windows: [
        reading("5h", 20, {
          provider: "codex",
          accountId: "cx-1",
          accountLabel: "Work",
          status: "ok",
          resetsAt: futureReset,
        }),
        reading("weekly", null, {
          provider: "codex",
          accountId: "cx-1",
          accountLabel: "Work",
          status: "restricted",
          resetsAt: futureReset,
        }),
      ],
      warnPercent: 85,
      billing: { codex: "subscription" },
    });

    renderWithClient(<AmbientStatusFooter enableLiveQuota />, client, { withRouter: true });
    const footer = await screen.findByTestId("statusbar-quota-codex");
    expect(footer.textContent).toContain("weekly");
    expect(footer.textContent).not.toContain("80%");
  });
});
