import type { UiServerMessage } from "@codeden/contracts";
import { type QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { type ComponentType, createElement, type ReactNode } from "react";
import { vi } from "vitest";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";

export function stubSnapshotFetch(snapshot: typeof fetch) {
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    switch (url) {
      case "http://localhost/api/snapshot":
        return snapshot(url, init);
      case "http://localhost/.well-known/afdesk/environment":
        return Response.json({ ok: true, schema: 1, environmentId: "local", instanceId: "boot" });
      case "http://localhost/api/auth/status":
        return Response.json({ authenticated: true, mode: "loopback" });
      case "http://localhost/api/network":
        return Response.json({
          enabled: false,
          passwordSet: false,
          passwordSetAt: null,
          listening: "loopback",
          port: 4317,
          addresses: [],
          candidates: [],
          devices: [],
          remote: false,
        });
      default:
        throw new Error(`Unexpected URL: ${url}`);
    }
  });
}

export async function liveClient() {
  const snapshot = await createMockClient().getSnapshot();
  let push: (msg: UiServerMessage) => void = () => {};
  const client = {
    getSnapshot: async () => snapshot,
    subscribe: (_fromSeq: number, onMessage: (msg: UiServerMessage) => void) => {
      push = onMessage;
      return () => {};
    },
    onConnectionChange: () => () => {},
  } as unknown as CodeDenClient;
  return { snapshot, client, push: (msg: UiServerMessage) => push(msg) };
}

export function outageItem(generatedAt: string) {
  return {
    id: "af:p-storefront:c1:run-1:pr_unreachable",
    kind: "run_failed" as const,
    status: "open" as const,
    priority: "high" as const,
    notify: "failure" as const,
    title: "PR unreachable: Feature",
    body: "GitHub PR polling failed: HTTP 503",
    projectId: "p-storefront",
    sessionId: null,
    threadId: null,
    itemId: null,
    requestId: null,
    issue: null,
    pr: null,
    automationRunId: null,
    attempts: 4,
    createdAt: generatedAt,
    updatedAt: generatedAt,
    resolvedAt: null,
    resolution: { af: { project: "p-storefront", cardKey: "c1", run: "run-1" } },
  };
}

export function approvalItem(generatedAt: string) {
  return {
    ...outageItem(generatedAt),
    id: "af:p-storefront:c2:approval:0",
    kind: "approval" as const,
    notify: "needs_you" as const,
    title: "Review changes",
    body: null,
    attempts: 1,
    resolution: { af: { project: "p-storefront", cardKey: "c2", run: "run-2" } },
  };
}

export function createMockWebSocketClass() {
  const sockets: MockWebSocket[] = [];
  class MockWebSocket {
    static readonly OPEN = 1;
    readyState = 0;
    onopen?: () => void;
    onmessage?: (event: { data: string }) => void;
    readonly send = vi.fn<(message: string) => void>();

    constructor() {
      sockets.push(this);
    }

    open() {
      this.readyState = MockWebSocket.OPEN;
      this.onopen?.();
    }

    receive(message: UiServerMessage) {
      this.onmessage?.({ data: JSON.stringify(message) });
    }

    close() {
      this.readyState = 3;
    }
  }
  return { MockWebSocket, sockets };
}

export function snapshotHookWrapper(client: CodeDenClient, queryClient: QueryClient) {
  const Provider = ClientProvider as ComponentType<{
    client: CodeDenClient;
    children?: ReactNode;
  }>;
  return ({ children }: { children: ReactNode }) =>
    createElement(
      Provider,
      { client },
      createElement(QueryClientProvider, { client: queryClient }, children),
    );
}
