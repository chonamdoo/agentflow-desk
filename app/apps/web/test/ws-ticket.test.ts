import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiRequestError } from "@/lib/api/http";
import {
  buildTicketedWsUrl,
  fetchRawAuthStatus,
  issueWsTicket,
  isWsTicketExpired,
  openTicketedRealtimeSocket,
  probeTicketedRealtimeConnection,
  resolveRealtimeAuthentication,
} from "@/lib/api/ws-ticket";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("ws-ticket", () => {
  it("preserves cookie auth for local owner and ssh-attach, and selects ticket for remote mobile sessions", () => {
    expect(resolveRealtimeAuthentication({ mode: "loopback", remote: false })).toEqual({
      strategy: "cookie",
      reason: "local_owner_cookie",
    });
    expect(
      resolveRealtimeAuthentication({
        mode: "ssh-attach",
        remote: true,
        scope: "desktop:attach",
      }),
    ).toEqual({
      strategy: "cookie",
      reason: "ssh_attach_cookie",
    });
    expect(resolveRealtimeAuthentication({ mode: "tailscale", remote: true })).toEqual({
      strategy: "ticket",
      reason: "mobile_remote_ticket",
    });
  });

  it("parses raw /api/auth/status shapes for loopback, ssh-attach, and tailscale without stripping mode or scope", async () => {
    vi.stubGlobal(
      "fetch",
      vi
        .fn()
        .mockResolvedValueOnce(jsonResponse({ authenticated: true, mode: "loopback" }))
        .mockResolvedValueOnce(
          jsonResponse({
            authenticated: true,
            signedIn: true,
            remote: true,
            mode: "ssh-attach",
            scope: "desktop:attach",
          }),
        )
        .mockResolvedValueOnce(
          jsonResponse({
            authenticated: true,
            signedIn: true,
            remote: true,
            mode: "tailscale",
            networkEnabled: true,
          }),
        ),
    );

    const loopback = await fetchRawAuthStatus("http://127.0.0.1:4318");
    expect(resolveRealtimeAuthentication(loopback).reason).toBe("local_owner_cookie");

    const sshAttach = await fetchRawAuthStatus("http://127.0.0.1:4318");
    expect(resolveRealtimeAuthentication(sshAttach).reason).toBe("ssh_attach_cookie");

    const tailscale = await fetchRawAuthStatus("http://127.0.0.1:4318");
    expect(resolveRealtimeAuthentication(tailscale).reason).toBe("mobile_remote_ticket");
  });

  it("issues a 60s one-time ticket via POST /api/auth/ws-ticket and builds /ws?ticket= URL", async () => {
    const expiresAt = new Date(Date.now() + 60_000).toISOString();
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        expect(String(input)).toBe("http://127.0.0.1:4318/api/auth/ws-ticket");
        expect(init?.method).toBe("POST");
        expect(init?.credentials).toBe("include");
        return jsonResponse({ ticket: "tk_once_123", expiresInSec: 60, expiresAt });
      }),
    );

    const issued = await issueWsTicket("http://127.0.0.1:4318");
    expect(issued.ticket).toBe("tk_once_123");
    expect(issued.expiresInSec).toBe(60);
    expect(isWsTicketExpired(issued)).toBe(false);
    expect(buildTicketedWsUrl("http://127.0.0.1:4318", issued.ticket)).toBe(
      "ws://127.0.0.1:4318/ws?ticket=tk_once_123",
    );
  });

  it("rejects already-expired tickets, malformed responses, and 401/403 denials", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse({
          ticket: "tk_old",
          expiresInSec: 60,
          expiresAt: new Date(Date.now() - 10_000).toISOString(),
        }),
      ),
    );
    await expect(issueWsTicket("http://127.0.0.1:4318")).rejects.toMatchObject({
      code: "ticket_expired",
    });

    vi.stubGlobal(
      "fetch",
      vi.fn(async () => jsonResponse({ ticket: "", expiresInSec: 0, expiresAt: "bad" })),
    );
    await expect(issueWsTicket("http://127.0.0.1:4318")).rejects.toThrow();

    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse({ error: { code: "forbidden", message: "ssh attach uses cookie" } }, 403),
      ),
    );
    await expect(issueWsTicket("http://127.0.0.1:4318")).rejects.toBeInstanceOf(ApiRequestError);
  });

  it("opens and probes a ticketed realtime socket cleanly without exposing the ticket", async () => {
    const expiresAt = new Date(Date.now() + 60_000).toISOString();
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => jsonResponse({ ticket: "tk_secret_probe", expiresInSec: 60, expiresAt })),
    );

    let openedUrl = "";
    let closed = false;
    const fakeFactory = (url: string) => {
      openedUrl = url;
      const fake = {
        onopen: null as (() => void) | null,
        onerror: null as (() => void) | null,
        onclose: null as ((event: { code: number; reason: string }) => void) | null,
        close: () => {
          closed = true;
        },
      };
      setTimeout(() => fake.onopen?.(), 0);
      return fake as unknown as WebSocket;
    };

    const result = await probeTicketedRealtimeConnection(
      "http://127.0.0.1:4318",
      undefined,
      fakeFactory,
    );
    expect(openedUrl).toBe("ws://127.0.0.1:4318/ws?ticket=tk_secret_probe");
    expect(closed).toBe(true);
    expect(result.ok).toBe(true);
    expect(result.expiresInSec).toBe(60);
    expect(JSON.stringify(result)).not.toContain("tk_secret_probe");
  });

  it("aborts openTicketedRealtimeSocket if aborted during issuance", async () => {
    const controller = new AbortController();
    const expiresAt = new Date(Date.now() + 60_000).toISOString();
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        controller.abort();
        return jsonResponse({ ticket: "tk_aborted", expiresInSec: 60, expiresAt });
      }),
    );

    const createSocket = vi.fn();
    await expect(
      openTicketedRealtimeSocket("http://127.0.0.1:4318", controller.signal, createSocket),
    ).rejects.toThrow();
    expect(createSocket).not.toHaveBeenCalled();
  });
});
