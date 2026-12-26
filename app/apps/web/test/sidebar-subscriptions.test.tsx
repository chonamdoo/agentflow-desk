import type {
  ProviderAccountWithStatus,
  RateLimitsResponse,
  RateLimitWindow,
} from "@codeden/contracts";
import { fireEvent, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AmbientStatusFooter } from "@/components/shell/ambient-bar";
import { SubscriptionStrip } from "@/components/shell/sidebar/subscription-strip";
import { mockUsageApi } from "@/components/usage/mock-data";
import { serverOrigin } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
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
    const baseSnap = await client.getSnapshot();
    const seededSnap = { ...baseSnap, providers: [{ id: "claude", displayName: "Claude" }] };
    client.getSnapshot = async () => seededSnap;
    const rendered = renderWithClient(
      <>
        <SubscriptionStrip />
        <AmbientStatusFooter enableLiveQuota />
      </>,
      client,
      { withRouter: true },
    );
    rendered.queryClient.setQueryData(snapshotKey, seededSnap);
    const footer = await screen.findByTestId("statusbar-quota-claude");
    expect(footer.textContent).toContain("주간");
    expect(footer.textContent).toContain("31%");
    fireEvent.click(await screen.findByRole("button", { name: /editor · 5시간 71% 남음/ }));
    const dialog = within(await screen.findByRole("dialog", { name: "Claude" }));
    expect(dialog.getByText("주간")).toBeTruthy();
    expect(dialog.getByText(/^초기화 /)).toBeTruthy();
    expect(dialog.queryByText("일간")).toBeNull();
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
    const baseSnap = await client.getSnapshot();
    const seededSnap = { ...baseSnap, providers: [{ id: "claude", displayName: "Claude" }] };
    client.getSnapshot = async () => seededSnap;
    const rendered = renderWithClient(<SubscriptionStrip />, client, { withRouter: true });
    rendered.queryClient.setQueryData(snapshotKey, seededSnap);
    fireEvent.click(
      await screen.findByRole("button", { name: /Claude · primary · Limit unavailable/ }),
    );
    const dialog = within(await screen.findByRole("dialog"));
    expect(dialog.queryByRole("progressbar")).toBeNull();
    expect(dialog.getByText("Sign in again.")).toBeTruthy();
    expect(dialog.getByText("Limit unavailable")).toBeTruthy();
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
});
