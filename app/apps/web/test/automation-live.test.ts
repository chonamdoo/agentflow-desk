import type { UiServerMessage } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { afterEach, expect, it, vi } from "vitest";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { useConnectionStore } from "@/stores/connection";
import { liveClient } from "./support/realtime";

let stop: (() => void) | undefined;
afterEach(() => stop?.());

it.each([
  ["automation.created", { automationId: "a-1" }],
  ["automation.updated", { automationId: "a-1" }],
  ["automation.imported", { automationId: "a-1" }],
  ["automation.run.started", { runId: "r-1", automationId: "a-1", status: "queued" }],
  ["automation.run.waiting", { runId: "r-1", automationId: "a-1", admissionState: "waiting" }],
  ["automation.run.updated", { runId: "r-1", status: "running", sessionId: null }],
  ["automation.run.completed", { runId: "r-1", status: "completed", sessionId: null }],
  ["automation.run.failed", { runId: "r-1", status: "failed", sessionId: null }],
  ["automation.run.cancelled", { runId: "r-1", status: "cancelled", sessionId: null }],
])("refetches the automation views on the server's %s", async (type, payload) => {
  const { client, push } = await liveClient();
  const queryClient = new QueryClient();
  stop = startRealtime(client, queryClient);
  await vi.waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeDefined());
  queryClient.setQueryData(["automations", "list", "p-1"], {});
  queryClient.setQueryData(["project-status", "p-1"], {});
  const seq = useConnectionStore.getState().seq + 1;
  push({
    type: "events",
    events: [{ seq, sessionId: null, type, payload, ts: new Date().toISOString() }],
  } as UiServerMessage);
  const stale = (key: string[]) => queryClient.getQueryState(key)?.isInvalidated;
  expect(stale(["automations", "list", "p-1"])).toBe(true);
  expect(stale(["project-status", "p-1"])).toBe(true);
  expect(useConnectionStore.getState().seq).toBe(seq);
});
