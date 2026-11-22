import { IncomingMessage, ServerResponse } from "node:http";
import { Socket } from "node:net";
import type { UiClientMessage, UiServerMessage } from "@codeden/contracts";
import { createAdaptorServer, upgradeWebSocket } from "@hono/node-server";
import type { WSContext, WSEvents } from "hono/ws";
import { vi } from "vitest";
import { HttpListener } from "../../src/network/listener";
import { type StartServerOptions, startServer } from "../../src/server";

vi.mock("@hono/node-server", { spy: true });

export async function startInProcessServer(options: StartServerOptions) {
  const wsCallIndex = vi.mocked(upgradeWebSocket).mock.calls.length;
  const listen = vi.spyOn(HttpListener.prototype, "listen").mockResolvedValue(options.port || 4318);
  try {
    const server = await startServer(options);
    const adapter = vi.mocked(createAdaptorServer).mock.lastCall?.[0];
    if (!adapter) {
      await server.close();
      throw new Error("Missing Hono application");
    }
    const wsFactory = vi.mocked(upgradeWebSocket).mock.calls[wsCallIndex]?.[0] as unknown as
      | ((c: unknown) => WSEvents | Promise<WSEvents>)
      | undefined;
    return {
      ...server,
      connectWs: async () => {
        if (!wsFactory) throw new Error("Missing WebSocket handler");
        const handlers = await wsFactory({} as never);
        const messages: UiServerMessage[] = [];
        let readyState = 1;
        const ws = {
          get readyState() {
            return readyState;
          },
          send(data: string | ArrayBuffer | Uint8Array) {
            if (typeof data === "string") {
              messages.push(JSON.parse(data) as UiServerMessage);
            }
          },
          close() {
            if (readyState === 3) return;
            readyState = 3;
            handlers.onClose?.({} as CloseEvent, ws);
          },
        } as unknown as WSContext;
        handlers.onOpen?.(new Event("open"), ws);
        return {
          messages,
          send: (message: UiClientMessage) =>
            handlers.onMessage?.(
              new MessageEvent("message", { data: JSON.stringify(message) }),
              ws,
            ),
          close: () => ws.close(),
        };
      },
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
