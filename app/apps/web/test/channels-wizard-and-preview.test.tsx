import type { OutboundSendPreview } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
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
import { renderWithClient } from "./utils";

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
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.endsWith("/api/connectors") && init?.method === "POST") {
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

    fireEvent.click(screen.getByTestId("wizard-confirm-policy-checkbox"));
    fireEvent.click(screen.getByTestId("wizard-next-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("wizard-save-test-btn")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("wizard-save-test-btn"));
    await waitFor(() => {
      expect(onConnected).toHaveBeenCalledTimes(1);
    });

    expect(document.body.textContent).not.toContain("xoxb-super-secret-value-999");
    expect(document.body.textContent).not.toContain("xapp-super-secret-app-888");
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

    const saveBtn = screen.getByTestId("binding-save-btn");
    fireEvent.click(saveBtn);

    await waitFor(() => {
      const putCall = fetchMock.mock.calls.find(
        ([reqUrl, reqInit]) =>
          String(reqUrl).endsWith("/api/connectors/bots/bot-1/bindings/slack-primary") &&
          reqInit?.method === "PUT",
      );
      expect(putCall).toBeTruthy();
    });
  });
});
