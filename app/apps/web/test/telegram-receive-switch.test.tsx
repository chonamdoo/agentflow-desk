import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ExternalConnectorStatus } from "@/components/channels/channels-api";
import { ChannelsPage } from "@/routes/channels";
import { renderWithClient } from "./utils";

function connector(
  id: string,
  extra: Partial<ExternalConnectorStatus> = {},
): ExternalConnectorStatus {
  return {
    id,
    kind: "telegram",
    label: id,
    transportMode: "polling",
    state: "connected",
    hasCredentials: true,
    credentialFingerprint: "sha256:99887766",
    accountLabel: null,
    scopes: [],
    allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
    boundBotCount: 1,
    lastInboundAt: null,
    lastOutboundAt: null,
    lastError: null,
    updatedAt: "2026-12-23T00:00:00.000Z",
    autoReceive: true,
    ...extra,
  };
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

interface PutCall {
  readonly url: string;
  readonly body: { readonly connectorId: string; readonly config: { autoReceive: boolean } };
}

function serve(
  initial: ExternalConnectorStatus[],
  refusal?: { readonly status: number; readonly code: string; readonly message: string },
  gateBlocked = false,
) {
  let connectors = initial;
  const puts: PutCall[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (rawUrl: string | URL | Request, init?: RequestInit) => {
      const url =
        typeof rawUrl === "string" ? rawUrl : rawUrl instanceof URL ? rawUrl.href : rawUrl.url;
      const method = (init?.method ?? "GET").toUpperCase();
      if (url.endsWith("/api/channels/connectors/telegram") && method === "PUT") {
        const body = JSON.parse(String(init?.body)) as PutCall["body"];
        puts.push({ url, body });
        if (refusal) {
          return jsonResponse(
            { error: { code: refusal.code, message: refusal.message } },
            refusal.status,
          );
        }
        const { autoReceive } = body.config;
        connectors = connectors.map((item) =>
          item.id !== body.connectorId
            ? item
            : {
                ...item,
                autoReceive,
                ...(typeof item.pollingActive === "boolean" ? { pollingActive: autoReceive } : {}),
              },
        );
        return jsonResponse({ connector: {} });
      }
      if (url.endsWith("/api/channels/connectors")) {
        return jsonResponse({ connectors: [], recentEvents: [] });
      }
      if (url.endsWith("/api/channels/pairings")) {
        return jsonResponse({ pairings: [], pending: [] });
      }
      if (url.endsWith("/api/channels/tickets")) return jsonResponse({ tickets: [] });
      if (url.endsWith("/api/connectors")) {
        return jsonResponse({
          connectors,
          gate: {
            blocked: gateBlocked,
            code: gateBlocked ? "estop_active" : null,
            hostMode: "owner",
            estop: gateBlocked,
          },
          mcpConnectors: [],
        });
      }
      return jsonResponse({ error: { message: `Unhandled ${method} ${url}` } }, 404);
    }),
  );
  return { puts };
}

function renderPage() {
  renderWithClient(<ChannelsPage />, undefined, { withRouter: true });
}

async function row(id: string) {
  return within(await screen.findByTestId(`telegram-receive-${id}`));
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("Telegram receive switch", () => {
  it("shows a connection that receives as on and turns it off through the server", async () => {
    const { puts } = serve([connector("tg-main", { pollingActive: true })]);
    renderPage();
    const view = await row("tg-main");
    const toggle = view.getByRole("switch", { name: "Telegram: Receive messages" });
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect(view.getByText("Receiving")).toBeTruthy();

    fireEvent.click(toggle);

    await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("false"));
    expect(puts.map((call) => call.body)).toEqual([
      { connectorId: "tg-main", config: { autoReceive: false } },
    ]);
    expect(view.getByText("Send only")).toBeTruthy();
    expect(view.getByText("It's off. Only what the bot sends goes out.")).toBeTruthy();
  });

  it("shows a connection that is off and turns it on", async () => {
    const { puts } = serve([connector("tg-main", { autoReceive: false, pollingActive: false })]);
    renderPage();
    const view = await row("tg-main");
    const toggle = view.getByRole("switch");
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    expect(view.getByText("Send only")).toBeTruthy();

    fireEvent.click(toggle);

    await waitFor(() => expect(view.getByText("Receiving")).toBeTruthy());
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect(puts[0]?.body).toEqual({ connectorId: "tg-main", config: { autoReceive: true } });
    expect(view.queryByText("It's off. Only what the bot sends goes out.")).toBeNull();
  });

  it("says it is not receiving right now, without an error colour, when polling is false", async () => {
    serve([connector("tg-main", { pollingActive: false, lastError: "getUpdates 401" })]);
    renderPage();
    const view = await row("tg-main");
    expect(view.getByRole("switch").getAttribute("aria-checked")).toBe("true");
    const badge = view.getByText("Not receiving right now").closest("[data-slot=badge]");
    expect(badge?.getAttribute("data-tone")).toBe("idle");
    expect(badge?.parentElement?.textContent).toContain("Last error: getUpdates 401");
    expect(view.queryByText("Receiving")).toBeNull();
  });

  it.each([
    ["absent", {}],
    ["null", { pollingActive: null }],
  ])("shows only the switch and the last error when polling is %s", async (_, value) => {
    const { puts } = serve([connector("tg-main", { lastError: "getUpdates 401", ...value })]);
    renderPage();
    const view = await row("tg-main");
    const toggle = view.getByRole("switch");
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect(view.getByText("Last error: getUpdates 401")).toBeTruthy();
    expect(view.queryByText("Receiving")).toBeNull();
    expect(view.queryByText("Not receiving right now")).toBeNull();

    fireEvent.click(toggle);
    await waitFor(() => expect(view.getByText("Send only")).toBeTruthy());
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("true"));
    await waitFor(() => expect(view.queryByText("Send only")).toBeNull());
    expect(view.queryByText("Receiving")).toBeNull();
    expect(puts).toHaveLength(2);
  });

  it("reads each connection's own polling value", async () => {
    serve([
      connector("tg-team", { pollingActive: true }),
      connector("tg-home", { pollingActive: false }),
    ]);
    renderPage();
    expect((await row("tg-team")).getByText("Receiving")).toBeTruthy();
    const home = await row("tg-home");
    expect(home.getByText("Not receiving right now")).toBeTruthy();
    expect(home.queryByText(/^Last error/)).toBeNull();
  });

  it("gives each connection its own row and changes only the one that was pressed", async () => {
    const { puts } = serve([
      connector("tg-team", { label: "Team alerts" }),
      connector("tg-home", { label: "Home" }),
    ]);
    renderPage();
    const team = await row("tg-team");
    const home = await row("tg-home");
    expect(team.getByRole("heading", { name: "Team alerts" })).toBeTruthy();

    fireEvent.click(home.getByRole("switch", { name: "Home: Receive messages" }));

    await waitFor(() =>
      expect(home.getByRole("switch").getAttribute("aria-checked")).toBe("false"),
    );
    expect(team.getByRole("switch").getAttribute("aria-checked")).toBe("true");
    expect(puts.map((call) => call.body.connectorId)).toEqual(["tg-home"]);
  });

  it("tells apart two connections with the same name by their id", async () => {
    serve([connector("tg-a", { label: "telegram" }), connector("tg-b", { label: "telegram" })]);
    renderPage();
    const first = await row("tg-a");
    const second = await row("tg-b");
    expect(first.getByText("tg-a")).toBeTruthy();
    expect(second.getByText("tg-b")).toBeTruthy();
    expect(first.getByRole("switch", { name: "telegram (tg-a): Receive messages" })).toBeTruthy();
    expect(second.getByRole("switch", { name: "telegram (tg-b): Receive messages" })).toBeTruthy();
  });

  it("tells apart two connections with the same name and account by their id", async () => {
    serve([
      connector("tg-a", { label: "telegram", accountLabel: "@team_bot" }),
      connector("tg-b", { label: "telegram", accountLabel: "@team_bot" }),
    ]);
    renderPage();
    const first = await row("tg-a");
    const second = await row("tg-b");
    expect(first.getByText("@team_bot · tg-a")).toBeTruthy();
    expect(second.getByText("@team_bot · tg-b")).toBeTruthy();
    expect(
      first.getByRole("switch", { name: "telegram (@team_bot · tg-a): Receive messages" }),
    ).toBeTruthy();
    expect(
      second.getByRole("switch", { name: "telegram (@team_bot · tg-b): Receive messages" }),
    ).toBeTruthy();
  });

  it("shows no switch when the server sends null or nothing", async () => {
    const absent = connector("tg-old");
    delete (absent as { autoReceive?: boolean | null }).autoReceive;
    serve([absent, connector("gm", { kind: "gmail", autoReceive: null })]);
    renderPage();
    await screen.findByTestId("connections-channel-row-gm");
    expect(screen.queryByTestId("telegram-receive-section")).toBeNull();
    expect(screen.queryByRole("switch")).toBeNull();
  });

  it("shows no switch for a webhook connection, which the server receives either way", async () => {
    serve([connector("tg-hook", { transportMode: "webhook" })]);
    renderPage();
    await screen.findByTestId("connections-refresh-btn");
    await waitFor(() =>
      expect(screen.getByTestId("connections-refresh-btn").hasAttribute("disabled")).toBe(false),
    );
    expect(screen.queryByRole("switch")).toBeNull();
  });

  it.each([
    { status: 409, code: "estop_active", message: "Global E-Stop is active" },
    { status: 400, code: "invalid_auto_receive", message: "config.autoReceive must be a boolean" },
  ])("says why a $status refusal failed and keeps the switch as it was", async (refusal) => {
    const { puts } = serve([connector("tg-main", { pollingActive: true })], refusal);
    renderPage();
    const view = await row("tg-main");

    fireEvent.click(view.getByRole("switch"));

    expect((await view.findByRole("alert")).textContent).toBe(`Not changed: ${refusal.message}`);
    expect(view.getByRole("switch").getAttribute("aria-checked")).toBe("true");
    expect(view.getByRole("switch").hasAttribute("disabled")).toBe(false);
    expect(view.getByText("Receiving")).toBeTruthy();
    expect(puts).toHaveLength(1);
  });

  it("shows not receiving and disables the switch when the channel gate is blocked", async () => {
    const { puts } = serve([connector("tg-main", { pollingActive: true })], undefined, true);
    renderPage();
    const view = await row("tg-main");
    const toggle = view.getByRole("switch");
    expect(view.getByText("Not receiving right now")).toBeTruthy();
    expect(view.queryByText("Receiving")).toBeNull();
    expect(toggle.hasAttribute("disabled")).toBe(true);
    fireEvent.click(toggle);
    expect(puts).toHaveLength(0);
  });

  it("shows not receiving when connector state is error even if pollingActive is true", async () => {
    serve([connector("tg-err", { state: "error", pollingActive: true })]);
    renderPage();
    const view = await row("tg-err");
    expect(view.getByText("Not receiving right now")).toBeTruthy();
    expect(view.queryByText("Receiving")).toBeNull();
  });

  it("shows a help hint when receive is on and no bot is bound yet", async () => {
    serve([connector("tg-unlinked", { pollingActive: true, boundBotCount: 0 })]);
    renderPage();
    const view = await row("tg-unlinked");
    expect(
      view.getByText("No bot is linked yet, so incoming messages have nowhere to go."),
    ).toBeTruthy();
  });
});
