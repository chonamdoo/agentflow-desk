import type { McpServerEntry, McpServerUpsertRequest } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockClient } from "@/lib/api/mock";
import { ChannelsPage } from "@/routes/channels";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function createCatalogFetchMock() {
  return vi.fn(async (rawUrl: string | URL | Request, init?: RequestInit) => {
    const url =
      typeof rawUrl === "string" ? rawUrl : rawUrl instanceof URL ? rawUrl.href : rawUrl.url;
    const method = (init?.method ?? "GET").toUpperCase();
    const parsedBody =
      typeof init?.body === "string" ? (JSON.parse(init.body) as Record<string, unknown>) : {};

    if (url.endsWith("/api/channels/connectors") && method === "GET") {
      return jsonResponse({ connectors: [], recentEvents: [] });
    }
    if (url.endsWith("/api/channels/pairings") && method === "GET") {
      return jsonResponse({ pairings: [], pending: [] });
    }
    if (url.endsWith("/api/channels/tickets") && method === "GET") {
      return jsonResponse({ tickets: [] });
    }
    if (url.endsWith("/api/channels/ingress") && method === "GET") {
      return jsonResponse({
        webhookIngress: {
          configured: true,
          endpointBasePath: "/api/webhooks",
          supportedProviders: ["github", "linear", "sentry", "custom"],
          configuredProviders: ["github"],
          signatureHeader: "x-webhook-signature",
          signatureAlgorithm: "HMAC-SHA256 (v1 canonical envelope)",
          maxBodyBytes: 262_144,
          maxReplaySkewSeconds: 300,
          allowedActions: ["inbox_proposal", "board_read", "record_signal"],
        },
        inboundEmail: {
          mode: "read_only_trigger",
          previewPath: "/api/channels/inbound/email/preview",
          taint: 1,
          authorityCeiling: 1,
          maxAutonomyMode: "read_and_draft",
          approvalAllowed: false,
          outboundSendAllowed: false,
          maxBodyBytes: 131_072,
          allowedActions: ["read_local", "draft_local", "inbox_proposal", "record_signal"],
          rejectedCommandClasses: ["approve", "ticket", "resume", "signoff"],
        },
      });
    }
    if (url.endsWith("/api/channels/inbound/email/preview") && method === "POST") {
      const bodyText = String(parsedBody.bodyText ?? "");
      if (bodyText.includes("/approve")) {
        return jsonResponse(
          {
            error: {
              code: "email_approval_channel_forbidden",
              message: "Inbound email cannot carry approval commands",
            },
          },
          403,
        );
      }
      return jsonResponse({
        trigger: {
          source: "inbound_email",
          messageId: String(parsedBody.messageId ?? "email-1"),
          from: String(parsedBody.from ?? "alerts@example.com"),
          to: String(parsedBody.to ?? "inbox@agentflow.local"),
          subject: String(parsedBody.subject ?? "Digest"),
          receivedAt: "2026-11-26T10:00:00.000Z",
          payloadSha256: "a".repeat(64),
          untrusted: true,
          taint: 1,
          authorityCeiling: 1,
          maxAutonomyMode: "read_and_draft",
          canApprove: false,
          canConsumeTickets: false,
          canResumeRuns: false,
          canSignOff: false,
          canSendOutbound: false,
          canMutateAfLedger: false,
        },
      });
    }
    return jsonResponse({ error: { message: `Unhandled ${method} ${url}` } }, 404);
  });
}

afterEach(() => {
  vi.restoreAllMocks();
  useLocaleStore.getState().setLanguage("en");
});

describe("ChannelsPage Connectors & MCP Catalog Tab", () => {
  it("renders Connectors & MCP tab in English without breaking existing channel tabs, shows webhook/email guards, and registers an owner MCP slot", async () => {
    useLocaleStore.getState().setLanguage("en");
    vi.stubGlobal("fetch", createCatalogFetchMock());

    const servers: McpServerEntry[] = [
      {
        provider: "claude",
        scope: "user",
        name: "existing-docs",
        spec: { type: "http", url: "https://docs.example.com/mcp" },
        file: "~/.claude.json",
        projectId: null,
      },
    ];
    const upserted: McpServerUpsertRequest[] = [];
    const client = createMockClient();
    client.agentConfig.listMcp = vi.fn(async () => ({ servers: [...servers] }));
    client.agentConfig.upsertMcp = vi.fn(async (req) => {
      upserted.push(req);
      servers.push({
        provider: req.provider,
        scope: req.scope,
        name: req.name,
        spec: req.spec,
        file: "~/.claude.json",
        projectId: null,
      });
      return { file: "~/.claude.json", backupPath: null, servers: [...servers] };
    });

    renderWithClient(<ChannelsPage />, client);

    expect(screen.getByTestId("channels-tab-connectors")).toBeTruthy();
    expect(screen.getByTestId("channels-tab-pairings")).toBeTruthy();
    expect(screen.getByTestId("channels-tab-tickets")).toBeTruthy();
    expect(screen.getByTestId("channels-tab-inbound")).toBeTruthy();
    const catalogTab = screen.getByTestId("channels-tab-catalog");
    expect(catalogTab.textContent).toBe("Connectors & MCP");

    fireEvent.click(catalogTab);

    expect(await screen.findByTestId("catalog-webhook-ingress-card")).toBeTruthy();
    await waitFor(() =>
      expect(screen.getByTestId("catalog-webhook-status").textContent).toBe("Active"),
    );
    expect(screen.getByTestId("catalog-webhook-endpoint").textContent).toContain(
      "/api/webhooks/:provider",
    );

    expect(screen.getByTestId("catalog-inbound-email-card")).toBeTruthy();
    expect(screen.getByTestId("catalog-email-taint").textContent).toBe("taint=1");
    expect(screen.getByTestId("catalog-email-ceiling").textContent).toContain(
      "authorityCeiling=1 (read_and_draft)",
    );

    fireEvent.click(screen.getByTestId("catalog-email-sim-toggle"));
    fireEvent.click(screen.getByTestId("catalog-email-preview-btn"));
    expect((await screen.findByTestId("catalog-email-preview-ok")).textContent).toContain(
      "canApprove=false",
    );

    fireEvent.change(screen.getByTestId("catalog-email-body-input"), {
      target: { value: "/approve act_abcdefgh1234" },
    });
    fireEvent.click(screen.getByTestId("catalog-email-preview-btn"));
    expect((await screen.findByTestId("catalog-email-preview-error")).textContent).toContain(
      "Inbound email cannot carry approval commands",
    );

    expect(await screen.findByTestId("catalog-mcp-row-existing-docs")).toBeTruthy();
    fireEvent.click(screen.getByTestId("catalog-mcp-preset-btn-remote-https"));
    fireEvent.change(screen.getByTestId("catalog-mcp-name-input"), {
      target: { value: "owner-api-slot" },
    });
    fireEvent.change(screen.getByTestId("catalog-mcp-url-input"), {
      target: { value: "https://api-mcp.example.com/mcp" },
    });
    fireEvent.click(screen.getByTestId("catalog-mcp-save-btn"));

    await waitFor(() => expect(upserted).toHaveLength(1));
    expect(upserted[0]).toMatchObject({
      provider: "claude",
      scope: "user",
      name: "owner-api-slot",
      spec: { type: "http", url: "https://api-mcp.example.com/mcp" },
    });
    expect(await screen.findByTestId("catalog-mcp-row-owner-api-slot")).toBeTruthy();
  });

  it("renders Korean localized labels in Connectors & MCP tab adhering to ADR-0003", async () => {
    useLocaleStore.getState().setLanguage("ko");
    vi.stubGlobal("fetch", createCatalogFetchMock());

    const client = createMockClient();
    client.agentConfig.listMcp = vi.fn(async () => ({ servers: [] }));

    renderWithClient(<ChannelsPage initialTab="catalog" />, client);

    expect(screen.getByTestId("channels-tab-catalog").textContent).toBe("커넥터·MCP");
    expect(await screen.findByTestId("catalog-webhook-ingress-card")).toBeTruthy();
    expect(screen.getByTestId("catalog-webhook-ingress-card").textContent).toContain(
      "서명된 Webhook 수신",
    );
    expect(screen.getByTestId("catalog-inbound-email-card").textContent).toContain(
      "수신 이메일 트리거 (읽기 전용)",
    );
    expect(screen.getByTestId("catalog-inbound-email-card").textContent).toContain("읽기 전용");
    expect(screen.getByTestId("catalog-mcp-section").textContent).toContain(
      "직접 구성한 앱·MCP 커넥터 카탈로그",
    );
    expect(screen.getByTestId("catalog-mcp-empty").textContent).toContain(
      "등록된 MCP 서버가 없습니다",
    );
  });
});
