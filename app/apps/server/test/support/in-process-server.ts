import { IncomingMessage, ServerResponse } from "node:http";
import { Socket } from "node:net";
import { createAdaptorServer } from "@hono/node-server";
import { vi } from "vitest";
import { HttpListener } from "../../src/network/listener";
import { type StartServerOptions, startServer } from "../../src/server";

vi.mock("@hono/node-server", { spy: true });

export async function startInProcessServer(options: StartServerOptions) {
  const listen = vi.spyOn(HttpListener.prototype, "listen").mockResolvedValue(options.port || 4318);
  try {
    const server = await startServer(options);
    const adapter = vi.mocked(createAdaptorServer).mock.lastCall?.[0];
    if (!adapter) {
      await server.close();
      throw new Error("Missing Hono application");
    }
    return {
      ...server,
      request: async (path: string, init?: RequestInit): Promise<Response> => {
        const url = new URL(path, server.url);
        const headers = new Headers(init?.headers);
        headers.set("host", url.host);
        const socket = new Socket();
        Object.defineProperty(socket, "remoteAddress", { value: "127.0.0.1" });
        const incoming = new IncomingMessage(socket);
        const response = await adapter.fetch(new Request(url, { ...init, headers }), {
          incoming,
          outgoing: new ServerResponse(incoming),
        });
        if (!(response instanceof Response)) throw new Error("Expected a Hono Response");
        return response;
      },
    };
  } finally {
    listen.mockRestore();
  }
}
