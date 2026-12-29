import type { OutboundSendPreview } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApprovalSendPreviewCard } from "@/components/bots/approval-send-preview-card";
import { BotConnectorBindings } from "@/components/channels/bot-connector-bindings";
import type {
  BotChannelBinding,
  ConnectorGateState,
  ExternalConnectorStatus,
} from "@/components/channels/channels-api";
import { ConnectWizardModal } from "@/components/channels/connect-wizard-modal";
import { EmailSocialCards } from "@/components/channels/email-social-cards";
import { ClientProvider } from "@/lib/api";
import { startRealtime } from "@/lib/realtime";
import { liveClient } from "./support/realtime";
import { ClientWrapper, renderWithClient } from "./utils";

function makeConnector(overrides: Partial<ExternalConnectorStatus> = {}): ExternalConnectorStatus {
  return {
    id: "slack-primary",
    kind: "slack",
    label: "회사 Slack",
    transportMode: "socket",
    state: "connected",
    hasCredentials: true,
    credentialFingerprint: "sha256:abcd1234",
    accountLabel: "workspace-team",
    scopes: [],
    allowlist: { allowlistedSenders: ["U123"], allowlistedChannels: [], ownerOnlyChat: true },
    boundBotCount: 1,
    lastInboundAt: null,
    lastOutboundAt: null,
    lastError: null,
    updatedAt: "2026-11-26T10:00:00.000Z",
    ...overrides,
  };
}

describe("Channels Wizard, Email/Social Gate, Bindings & Outbound Send Preview", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("walks through 3-step Slack Socket Mode wizard, calls upsert + test, and never leaks secrets in DOM", async () => {
    let capturedUpsertBody: Record<string, unknown> | null = null;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.endsWith("/api/connectors") && init?.method === "POST") {
        capturedUpsertBody = JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>;
        return new Response(JSON.stringify({ connector: makeConnector() }), {
          status: 201,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url.endsWith("/api/connectors/slack-primary/test") && init?.method === "POST") {
        return new Response(JSON.stringify({ ok: true, accountLabel: "ops-slack" }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response("Not Found", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    const onClose = vi.fn();
    const onConnected = vi.fn(async () => {});

    renderWithClient(
      <ConnectWizardModal
        open={true}
        initialKind="slack"
        gateBlocked={false}
        onClose={onClose}
        onConnected={onConnected}
      />,
    );

    const appInput = screen.getByTestId("wizard-slack-app-token");
    const botInput = screen.getByTestId("wizard-slack-bot-token");
    fireEvent.change(appInput, { target: { value: "xapp-super-secret-app-888" } });
    fireEvent.change(botInput, { target: { value: "xoxb-super-secret-value-999" } });

    fireEvent.click(screen.getByTestId("wizard-next-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("wizard-confirm-policy-checkbox")).toBeTruthy();
    });

    fireEvent.change(screen.getByTestId("wizard-allowlist-input"), {
      target: { value: "U_OWNER_1" },
    });
    fireEvent.click(screen.getByTestId("wizard-confirm-policy-checkbox"));
    fireEvent.click(screen.getByTestId("wizard-next-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("wizard-save-test-btn")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("wizard-save-test-btn"));
    await waitFor(() => {
      expect(onConnected).toHaveBeenCalledTimes(1);
    });

    expect(capturedUpsertBody).toMatchObject({
      allowlist: {
        allowlistedSenders: ["U_OWNER_1"],
        allowlistedChannels: [],
        ownerOnlyChat: true,
      },
    });
    expect(document.body.textContent).not.toContain("xoxb-super-secret-value-999");
    expect(document.body.textContent).not.toContain("xapp-super-secret-app-888");
  });

  it("drops a pending disconnect on account replacement or loss of access", () => {
    const open = vi.fn();
    const requests = vi
      .spyOn(globalThis, "fetch")
      .mockRejectedValue(new Error("unexpected request"));
    const card = (connector: ExternalConnectorStatus, blocked = false) => (
      <EmailSocialCards
        connectors={[connector]}
        mcpConnectors={[]}
        gate={{
          blocked,
          code: blocked ? "estop_active" : null,
          estop: blocked,
          hostMode: "normal",
        }}
        onOpenWizard={open}
        onReload={vi.fn(async () => {})}
      />
    );
    const first = makeConnector({ id: "mail-first", kind: "gmail" });
    const second = makeConnector({ id: "mail-second", kind: "gmail" });
    const { rerender } = render(card(first));
    const request = () => fireEvent.click(screen.getByTestId("unified-disconnect-btn-gmail"));
    request();
    expect(screen.getByTestId("connector-disconnect-target").textContent).toContain(first.id);
    rerender(card(second));
    expect(screen.queryByTestId("connector-disconnect-confirm")).toBeNull();
    request();
    expect(screen.getByTestId("connector-disconnect-target").textContent).toContain(second.id);
    rerender(card(second, true));
    rerender(card(second));
    expect(screen.queryByTestId("connector-disconnect-confirm")).toBeNull();
    request();
    fireEvent.click(screen.getByTestId("connector-disconnect-manage"));
    expect(open).toHaveBeenCalledWith("gmail");
    expect(requests).not.toHaveBeenCalled();
  });

  it("disables EmailSocialCards write actions when boot-hold or estop gate is active", () => {
    const gate: ConnectorGateState = {
      blocked: true,
      hostMode: "boot-hold",
      estop: true,
      code: "host_boot_hold",
    };

    renderWithClient(
      <EmailSocialCards
        connectors={[
          makeConnector({
            id: "gmail-primary",
            kind: "gmail",
            label: "업무 Gmail",
            transportMode: "oauth_polling",
          }),
        ]}
        mcpConnectors={[]}
        gate={gate}
        onOpenWizard={vi.fn()}
        onReload={vi.fn(async () => {})}
      />,
    );

    expect(screen.getByText(/boot-hold/i)).toBeTruthy();
    const disabledButtons = Array.from(document.querySelectorAll("button")).filter((b) =>
      b.hasAttribute("disabled"),
    );
    expect(disabledButtons.length).toBeGreaterThan(0);
  });

  it("renders OutboundSendPreviewCard target, subject, attachment sha256, and body preview", () => {
    const preview: OutboundSendPreview = {
      connectorId: "gmail-primary",
      kind: "gmail",
      accountLabel: "owner@example.com",
      recipientsOrTarget: ["client@example.com"],
      subject: "분기 보고서 초안",
      bodyPreview: "첨부된 분기 요약 문서를 확인해 주세요.",
      attachmentCount: 1,
      attachmentSha256s: ["a".repeat(64)],
      payloadSha256: "b".repeat(64),
    };

    renderWithClient(<ApprovalSendPreviewCard cardId="appr-1" preview={preview} />);

    expect(screen.getByTestId("send-preview-appr-1")).toBeTruthy();
    expect(screen.getByTestId("send-preview-target-appr-1").textContent).toContain(
      "[Gmail] client@example.com",
    );
    expect(screen.getByTestId("send-preview-subject-appr-1").textContent).toContain(
      "분기 보고서 초안",
    );
    expect(document.body.textContent).toContain("aaaaaaaa");
    expect(document.body.textContent).toContain("첨부된 분기 요약 문서를 확인해 주세요.");
  });

  it("manages per-bot channel bindings cleanly without leaking secrets", async () => {
    let bindings: BotChannelBinding[] = [];
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input.toString();
      if (
        url.endsWith("/api/connectors/bots/bot-1/bindings") &&
        (!init?.method || init.method === "GET")
      ) {
        return new Response(JSON.stringify({ bindings }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (
        url.endsWith("/api/connectors/bots/bot-1/bindings/slack-primary") &&
        init?.method === "PUT"
      ) {
        const parsed = JSON.parse(String(init.body ?? "{}")) as { ownerOnlyChat?: boolean };
        if (parsed.ownerOnlyChat === false) {
          return new Response(
            JSON.stringify({
              error: {
                code: "subscription_owner_only_required",
                message: "Subscription-login bot bot-1 requires ownerOnlyChat=true",
              },
            }),
            { status: 403, headers: { "Content-Type": "application/json" } },
          );
        }
        bindings = [
          {
            botId: "bot-1",
            connectorId: "slack-primary",
            kind: "slack",
            label: "회사 Slack",
            mode: "send_with_approval",
            ownerOnlyChat: true,
            allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
            createdAt: "2026-11-26T10:00:00.000Z",
            updatedAt: "2026-11-26T10:00:00.000Z",
          },
        ];
        return new Response(JSON.stringify({ binding: bindings[0] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (
        url.endsWith("/api/connectors/bots/bot-1/bindings/slack-primary") &&
        init?.method === "DELETE"
      ) {
        bindings = [];
        return new Response(JSON.stringify({ ok: true }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response("Not Found", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(<BotConnectorBindings botId="bot-1" connectors={[makeConnector()]} />);

    const ownerOnlyToggle = screen.getByTestId("binding-owner-only-toggle") as HTMLInputElement;
    expect(ownerOnlyToggle.checked).toBe(true);

    const saveBtn = screen.getByTestId("binding-save-btn");
    fireEvent.click(saveBtn);

    await waitFor(() => {
      const putCall = fetchMock.mock.calls.find(
        ([reqUrl, reqInit]) =>
          String(reqUrl).endsWith("/api/connectors/bots/bot-1/bindings/slack-primary") &&
          reqInit?.method === "PUT",
      );
      expect(putCall).toBeTruthy();
      expect(JSON.parse(String(putCall?.[1]?.body ?? "{}"))).toMatchObject({
        mode: "read_only",
        ownerOnlyChat: true,
      });
    });

    fireEvent.click(ownerOnlyToggle);
    expect(ownerOnlyToggle.checked).toBe(false);
    fireEvent.click(saveBtn);

    await waitFor(() => {
      expect(screen.getByTestId("binding-error-banner").textContent).toContain(
        "A bot that uses a subscription login cannot turn off “Only I can message the bot”.",
      );
    });
  });

  it("never moves the connector choice by itself when the live list changes", async () => {
    const puts: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        if (init?.method === "PUT") puts.push(String(input));
        return new Response(JSON.stringify({ bindings: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }),
    );
    const shown = { ...makeConnector(), id: "shown", label: "Shown" };
    const added = { ...makeConnector(), id: "added", label: "Added" };
    const view = render(<BotConnectorBindings botId="bot-1" connectors={[shown]} />, {
      wrapper: ClientWrapper,
    });
    const select = screen.getByTestId("binding-connector-select") as HTMLSelectElement;
    const save = screen.getByTestId("binding-save-btn") as HTMLButtonElement;

    view.rerender(<BotConnectorBindings botId="bot-1" connectors={[added, shown]} />);
    expect(select.value).toBe("shown");
    fireEvent.click(save);
    await waitFor(() => expect(puts).toHaveLength(1));
    expect(puts[0]).toContain("/bindings/shown");
    await waitFor(() => expect(save.disabled).toBe(false));

    view.rerender(<BotConnectorBindings botId="bot-1" connectors={[added]} />);
    expect(select.value).toBe("");
    expect(save.disabled).toBe(true);
    fireEvent.change(select, { target: { value: "added" } });
    expect(save.disabled).toBe(false);
  });

  it("keeps a late list of the previous bot off the screen of the next bot", async () => {
    let releaseFirst = () => {};
    const firstHeld = new Promise<void>((resolve) => {
      releaseFirst = resolve;
    });
    let firstAnswered = false;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const first = String(input).includes("/bots/bot-1/");
        if (first) await firstHeld;
        const botId = first ? "bot-1" : "bot-2";
        const response = new Response(
          JSON.stringify({
            bindings: [{ botId, connectorId: `of-${botId}`, mode: "read_only" }],
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
        if (first) firstAnswered = true;
        return response;
      }),
    );

    const view = render(<BotConnectorBindings botId="bot-1" connectors={[makeConnector()]} />, {
      wrapper: ClientWrapper,
    });
    view.rerender(<BotConnectorBindings botId="bot-2" connectors={[makeConnector()]} />);
    await screen.findByText("of-bot-2");

    releaseFirst();
    await waitFor(() => expect(firstAnswered).toBe(true));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByText("of-bot-1")).toBeNull();
    expect(screen.getByText("of-bot-2")).toBeTruthy();
  });

  it("keeps a late list of the same bot off the screen after a newer list", async () => {
    let releaseFirst = () => {};
    const firstHeld = new Promise<void>((resolve) => {
      releaseFirst = resolve;
    });
    let listCalls = 0;
    let firstAnswered = false;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => {
        if (init?.method === "PUT") {
          return new Response(
            JSON.stringify({
              binding: { botId: "bot-1", connectorId: "saved-link", mode: "read_only" },
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        listCalls += 1;
        const first = listCalls === 1;
        if (first) await firstHeld;
        const connectorId = first ? "stale-link" : "saved-link";
        const response = new Response(
          JSON.stringify({
            bindings: [{ botId: "bot-1", connectorId, mode: "read_only" }],
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
        if (first) firstAnswered = true;
        return response;
      }),
    );

    render(<BotConnectorBindings botId="bot-1" connectors={[makeConnector()]} />, {
      wrapper: ClientWrapper,
    });
    await waitFor(() => expect(listCalls).toBe(1));
    fireEvent.click(screen.getByTestId("binding-save-btn"));
    await screen.findByText("saved-link");

    releaseFirst();
    await waitFor(() => expect(firstAnswered).toBe(true));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByText("stale-link")).toBeNull();
    expect(screen.getByText("saved-link")).toBeTruthy();
  });

  it("imports credentials.json in self-hosted Gmail OAuth flow without exposing secret in DOM", async () => {
    const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);
    let capturedBody: Record<string, unknown> | null = null;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.endsWith("/api/connectors/gmail-primary/oauth/start") && init?.method === "POST") {
        capturedBody = JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>;
        return new Response(
          JSON.stringify({
            state: "st-selfhost-0002",
            authorizeUrl: "https://accounts.google.com/o/oauth2/v2/auth?state=st-selfhost-0002",
            redirectUri: "http://127.0.0.1:43211/oauth/callback",
            expiresAt: "2026-11-27T12:00:00.000Z",
            mode: "loopback",
            scopes: ["https://www.googleapis.com/auth/gmail.readonly"],
          }),
          { status: 201, headers: { "Content-Type": "application/json" } },
        );
      }
      if (url.endsWith("/api/connectors")) {
        return new Response(
          JSON.stringify({
            connectors: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
            mcpConnectors: [],
            oauthConfiguredProviders: [],
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      return new Response("Not Found", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(
      <ConnectWizardModal
        open={true}
        initialKind="gmail"
        gateBlocked={false}
        oauthConfiguredProviders={[]}
        onClose={vi.fn()}
        onConnected={vi.fn(async () => {})}
      />,
    );

    const fileInput = screen.getByTestId("wizard-credentials-file-input") as HTMLInputElement;
    const jsonFile = new File(
      [
        JSON.stringify({
          installed: {
            client_id: "selfhost-cid-1234.apps.googleusercontent.com",
            client_secret: "GOCSPX-never-leak-me",
          },
        }),
      ],
      "credentials.json",
      { type: "application/json" },
    );
    fireEvent.change(fileInput, { target: { files: [jsonFile] } });

    await waitFor(() => {
      expect(screen.getByTestId("wizard-credentials-loaded-badge")).toBeTruthy();
    });
    expect(document.body.textContent).not.toContain("GOCSPX-never-leak-me");

    fireEvent.click(screen.getByTestId("wizard-oauth-connect-btn"));
    await waitFor(() => {
      expect(capturedBody).toMatchObject({
        kind: "gmail",
        clientId: "selfhost-cid-1234.apps.googleusercontent.com",
        clientSecret: "GOCSPX-never-leak-me",
        mode: "loopback",
      });
    });
    expect(openSpy).toHaveBeenCalledTimes(1);
  });

  it("keeps OAuth loopback polling single-in-flight and aborts cleanly on modal close", async () => {
    vi.useFakeTimers();
    try {
      vi.spyOn(window, "open").mockImplementation(() => null);
      let listCalls = 0;
      let inFlight = 0;
      let maxInFlight = 0;
      const pollSignals: Array<AbortSignal | null | undefined> = [];
      const pendingResolvers: Array<(res: Response) => void> = [];

      const fetchMock = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.endsWith("/api/connectors/gmail-primary/oauth/start") && init?.method === "POST") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                state: "st-single-flight",
                authorizeUrl: "https://accounts.google.com/o/oauth2/v2/auth?state=st-single-flight",
                redirectUri: "http://127.0.0.1:43211/oauth/callback",
                expiresAt: "2026-11-27T12:00:00.000Z",
                mode: "loopback",
                scopes: ["https://www.googleapis.com/auth/gmail.readonly"],
              }),
              { status: 201, headers: { "Content-Type": "application/json" } },
            ),
          );
        }
        if (url.endsWith("/api/connectors")) {
          listCalls += 1;
          if (listCalls === 1) {
            return Promise.resolve(
              new Response(
                JSON.stringify({
                  connectors: [],
                  gate: { blocked: false, code: null, hostMode: "normal", estop: false },
                  mcpConnectors: [],
                  oauthConfiguredProviders: ["gmail"],
                }),
                { status: 200, headers: { "Content-Type": "application/json" } },
              ),
            );
          }
          pollSignals.push(init?.signal);
          inFlight += 1;
          if (inFlight > maxInFlight) maxInFlight = inFlight;
          return new Promise<Response>((resolve) => {
            pendingResolvers.push((res) => {
              inFlight -= 1;
              resolve(res);
            });
          });
        }
        return Promise.resolve(new Response("Not Found", { status: 404 }));
      });
      vi.stubGlobal("fetch", fetchMock);

      const onConnected = vi.fn(async () => {});
      const props = {
        initialKind: "gmail" as const,
        gateBlocked: false,
        oauthConfiguredProviders: ["gmail"],
        onClose: vi.fn(),
        onConnected,
      };
      const view = renderWithClient(<ConnectWizardModal open={true} {...props} />);

      await act(async () => {
        fireEvent.click(screen.getByTestId("wizard-oauth-connect-btn"));
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();
      });
      expect(listCalls).toBe(1);
      expect(pollSignals).toHaveLength(0);

      await act(async () => {
        await vi.advanceTimersByTimeAsync(2000);
      });
      expect(pollSignals).toHaveLength(1);
      expect(inFlight).toBe(1);
      expect(pollSignals[0]?.aborted).toBe(false);

      await act(async () => {
        await vi.advanceTimersByTimeAsync(6000);
      });
      expect(pollSignals).toHaveLength(1);
      expect(maxInFlight).toBe(1);

      await act(async () => {
        pendingResolvers[0]?.(
          new Response(
            JSON.stringify({
              connectors: [],
              gate: { blocked: false, code: null, hostMode: "normal", estop: false },
              mcpConnectors: [],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
        await Promise.resolve();
        await Promise.resolve();
      });
      expect(inFlight).toBe(0);
      expect(pollSignals).toHaveLength(1);

      await act(async () => {
        await vi.advanceTimersByTimeAsync(2000);
      });
      expect(pollSignals).toHaveLength(2);
      expect(inFlight).toBe(1);
      expect(pollSignals[1]?.aborted).toBe(false);

      view.rerender(<ConnectWizardModal open={false} {...props} />);
      expect(pollSignals[1]?.aborted).toBe(true);

      await act(async () => {
        pendingResolvers[1]?.(
          new Response(
            JSON.stringify({
              connectors: [
                makeConnector({
                  id: "gmail-primary",
                  kind: "gmail",
                  state: "connected",
                  hasCredentials: true,
                  updatedAt: "2026-11-27T12:05:00.000Z",
                }),
              ],
              gate: { blocked: false, code: null, hostMode: "normal", estop: false },
              mcpConnectors: [],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
        await vi.advanceTimersByTimeAsync(6000);
      });
      expect(pollSignals).toHaveLength(2);
      expect(onConnected).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("refetches bindings on bot.channel_binding.* and connector.* events while keeping draft inputs", async () => {
    let bindings: BotChannelBinding[] = [
      {
        botId: "bot-1",
        connectorId: "slack-primary",
        mode: "read_only",
        ownerOnlyChat: true,
        allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
        createdAt: "2026-11-26T10:00:00.000Z",
        updatedAt: "2026-11-26T10:00:00.000Z",
      },
    ];
    let listCalls = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        listCalls += 1;
        return new Response(JSON.stringify({ bindings }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }),
    );

    const { snapshot, client, push } = await liveClient();
    let subscribed = false;
    const origSubscribe = client.subscribe;
    client.subscribe = (fromSeq, onMessage) => {
      subscribed = true;
      return origSubscribe(fromSeq, onMessage);
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stop = startRealtime(client, queryClient);
    try {
      await waitFor(() => expect(subscribed).toBe(true));
      render(
        <ClientProvider client={client}>
          <QueryClientProvider client={queryClient}>
            <BotConnectorBindings botId="bot-1" connectors={[makeConnector()]} />
          </QueryClientProvider>
        </ClientProvider>,
      );

      expect(await screen.findByText("slack-primary")).toBeTruthy();
      const modeSelect = screen.getByTestId("binding-mode-select") as HTMLSelectElement;
      const ownerToggle = screen.getByTestId("binding-owner-only-toggle") as HTMLInputElement;
      fireEvent.change(modeSelect, { target: { value: "draft_only" } });
      fireEvent.click(ownerToggle);
      expect(modeSelect.value).toBe("draft_only");
      expect(ownerToggle.checked).toBe(false);

      const callsBeforeDelete = listCalls;
      bindings = [];
      push({
        type: "events",
        events: [
          {
            seq: snapshot.seq + 1,
            sessionId: null,
            ts: snapshot.generatedAt,
            type: "bot.channel_binding.deleted",
            payload: { botId: "bot-1", connectorId: "slack-primary" },
          },
        ],
      });
      await waitFor(() => {
        expect(listCalls).toBeGreaterThan(callsBeforeDelete);
        expect(screen.queryByText("slack-primary")).toBeNull();
      });
      expect(modeSelect.value).toBe("draft_only");
      expect(ownerToggle.checked).toBe(false);

      const callsBeforeUpsert = listCalls;
      bindings = [
        {
          botId: "bot-1",
          connectorId: "slack-secondary",
          mode: "owner_chat",
          ownerOnlyChat: true,
          allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
          createdAt: "2026-11-26T10:01:00.000Z",
          updatedAt: "2026-11-26T10:01:00.000Z",
        },
      ];
      push({
        type: "events",
        events: [
          {
            seq: snapshot.seq + 2,
            sessionId: null,
            ts: snapshot.generatedAt,
            type: "connector.upserted",
            payload: { id: "slack-secondary", kind: "slack", state: "connected" },
          },
        ],
      });
      expect(await screen.findByText("slack-secondary")).toBeTruthy();
      expect(listCalls).toBeGreaterThan(callsBeforeUpsert);
      expect(modeSelect.value).toBe("draft_only");
      expect(ownerToggle.checked).toBe(false);
    } finally {
      stop();
      vi.unstubAllGlobals();
    }
  });
});
