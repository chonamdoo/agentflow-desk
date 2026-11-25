import { createServer, type IncomingMessage, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { MCP_REQUEST_HEADERS } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { HttpMcpUpstream, handleMcpRequest, type McpUpstream } from "../src/mcp/proxy";

interface CapturedRequest {
  method: string;
  headers: Record<string, string | string[] | undefined>;
  body: string;
}

function readBody(req: IncomingMessage): Promise<string> {
  return new Promise((resolve) => {
    let data = "";
    req.on("data", (chunk) => {
      data += chunk;
    });
    req.on("end", () => resolve(data));
  });
}

describe("Runner MCP proxy header forwarding and L9 error redaction", () => {
  let server: Server | null = null;

  afterEach(async () => {
    if (server) {
      server.closeAllConnections();
      await new Promise((r) => server?.close(r));
      server = null;
    }
  });

  it("forwards Mcp-Protocol-Version, Mcp-Session-Id, Mcp-Method, and Mcp-Name per MCP_REQUEST_HEADERS", async () => {
    expect(MCP_REQUEST_HEADERS).toContain("mcp-protocol-version");
    expect(MCP_REQUEST_HEADERS).toContain("mcp-session-id");
    expect(MCP_REQUEST_HEADERS).toContain("mcp-method");
    expect(MCP_REQUEST_HEADERS).toContain("mcp-name");

    const seen: CapturedRequest[] = [];
    server = createServer(async (req, res) => {
      seen.push({
        method: req.method ?? "",
        headers: req.headers,
        body: await readBody(req),
      });
      res
        .writeHead(200, {
          "content-type": "application/json",
          "mcp-protocol-version": "2026-07-28",
          "mcp-session-id": "sess-from-upstream",
        })
        .end(JSON.stringify({ jsonrpc: "2.0", id: 1, result: { ok: true } }));
    });

    await new Promise<void>((resolve) => server?.listen(0, "127.0.0.1", resolve));
    const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/mcp`;
    const upstream = new HttpMcpUpstream(url);

    const response = await handleMcpRequest(
      new Request("http://127.0.0.1:9999/mcp", {
        method: "POST",
        headers: {
          authorization: "Bearer cdm_session_ok",
          "content-type": "application/json",
          accept: "application/json, text/event-stream",
          "mcp-protocol-version": "2026-07-28",
          "mcp-session-id": "sess-client-1",
          "mcp-method": "tools/call",
          "mcp-name": "task-42",
          cookie: "should-not-forward=1",
        },
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: {} }),
      }),
      upstream,
    );

    expect(response.status).toBe(200);
    expect(response.headers.get("mcp-protocol-version")).toBe("2026-07-28");
    expect(response.headers.get("mcp-session-id")).toBe("sess-from-upstream");
    expect(seen).toHaveLength(1);
    expect(seen[0]?.headers["mcp-protocol-version"]).toBe("2026-07-28");
    expect(seen[0]?.headers["mcp-session-id"]).toBe("sess-client-1");
    expect(seen[0]?.headers["mcp-method"]).toBe("tools/call");
    expect(seen[0]?.headers["mcp-name"]).toBe("task-42");
    expect(seen[0]?.headers.cookie).toBeUndefined();
  });

  it("does not leak upstream Error.message secrets on 502 error", async () => {
    const canaryUrl = "https://uploads.example.com/presigned?token=CANARY_PROXY_SECRET";
    const failingUpstream: McpUpstream = {
      async forward() {
        throw new Error(`connect failed for ${canaryUrl} requestState=CANARY_STATE`);
      },
    };

    const response = await handleMcpRequest(
      new Request("http://127.0.0.1:9999/mcp", {
        method: "POST",
        headers: { authorization: "Bearer cdm_session_ok" },
        body: "{}",
      }),
      failingUpstream,
    );

    expect(response.status).toBe(502);
    const text = await response.text();
    expect(text).toContain("AgentFlow server unreachable");
    expect(text).not.toContain("CANARY_PROXY_SECRET");
    expect(text).not.toContain("CANARY_STATE");
    expect(text).not.toContain(canaryUrl);
  });
});
