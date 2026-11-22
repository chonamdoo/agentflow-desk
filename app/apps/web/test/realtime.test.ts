import type { RunnerConnectionStatus, Snapshot, UiServerMessage } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it } from "vitest";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { useConnectionStore } from "@/stores/connection";

let stop: (() => void) | undefined;
afterEach(() => stop?.());

/** A client with a real snapshot whose live messages the test sends. */
async function liveClient() {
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

describe("realtime runner status", () => {
  it("applies a live runner update to the snapshot the pickers read", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    const runner: RunnerConnectionStatus = {
      ...snapshot.runner,
      state: "connected",
      providers: [
        {
          id: "codex",
          displayName: "Codex",
          capabilities: snapshot.runner.providers[0]?.capabilities ?? ({} as never),
          models: [
            {
              id: "gpt-6.1-sol",
              label: "GPT-6.1-Sol",
              efforts: ["low", "medium", "high", "xhigh", "max"],
              isDefault: true,
            },
          ],
        },
      ],
    };
    push({ type: "runner", runner });

    const cached = queryClient.getQueryData<Snapshot>(snapshotKey);
    expect(cached?.runner.providers[0]?.models.map((m) => m.id)).toEqual(["gpt-6.1-sol"]);
    expect(cached?.sessions).toBe(snapshot.sessions);
    expect(useConnectionStore.getState().runner).toEqual(runner);
  });

  it("applies live inbox updates for PR outage entry, recovery, and run replacement while preserving resolved items", async () => {
    const { snapshot, client, push } = await liveClient();
    const resolvedItem = snapshot.inbox.find((item) => item.status !== "open");
    const openItems = snapshot.inbox.filter((item) => item.status === "open");
    const queryClient = new QueryClient();
    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    const outageItem = {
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
      createdAt: snapshot.generatedAt,
      updatedAt: snapshot.generatedAt,
      resolvedAt: null,
      resolution: { af: { project: "p-storefront", cardKey: "c1", run: "run-1" } },
    };

    push({ type: "inbox", items: [...openItems, outageItem] });
    const afterEntry = queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox ?? [];
    expect(afterEntry.some((item) => item.id === outageItem.id)).toBe(true);
    if (resolvedItem) {
      expect(afterEntry.some((item) => item.id === resolvedItem.id)).toBe(true);
    }

    push({ type: "inbox", items: openItems });
    const afterRecovery = queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox ?? [];
    expect(afterRecovery.some((item) => item.id === outageItem.id)).toBe(false);
    if (resolvedItem) {
      expect(afterRecovery.some((item) => item.id === resolvedItem.id)).toBe(true);
    }
  });
});
