import type { InboxItem, Snapshot } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { waitsForConfirmation } from "@/components/shell/sidebar/sidebar-bots";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { isBlockingKind } from "@/lib/attention/blocking";
import { describeUpdates, notifiesFor } from "@/lib/attention/updates";
import { groupInbox, inboxCounts, recentInboxItems, splitForDismiss } from "@/lib/inbox";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { inboxItem } from "./attention-fixtures";
import { createMockWebSocketClass, stubSnapshotFetch } from "./support/realtime";

const fromNewerServer = (over: Record<string, unknown> = {}) =>
  JSON.parse(
    JSON.stringify({
      ...inboxItem("future-1", "message", { projectId: null, sessionId: null }),
      kind: "future_kind",
      notify: "future_notify",
      title: "Something this version has no name for",
      body: "Details from a newer server",
      ...over,
    }),
  );

let stop: (() => void) | undefined;
afterEach(() => {
  stop?.();
  stop = undefined;
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

async function connect(extra: unknown[]) {
  const { MockWebSocket, sockets } = createMockWebSocketClass();
  const base = await createMockClient().getSnapshot();
  vi.useFakeTimers();
  vi.stubGlobal("WebSocket", MockWebSocket);
  stubSnapshotFetch(async () => Response.json({ ...base, inbox: [...base.inbox, ...extra] }));
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  stop = startRealtime(createHttpClient("http://localhost"), queryClient);
  await vi.advanceTimersByTimeAsync(0);
  sockets[0]?.open();
  const receive = (message: unknown) => sockets[0]?.receive(message as never);
  return { base, receive, cached: () => queryClient.getQueryData<Snapshot>(snapshotKey) };
}

const ids = (rows: readonly { id: string }[] | undefined) => rows?.map((row) => row.id);

describe("an inbox kind and notify this version does not know", () => {
  it("keeps projects, chats and the rest of the inbox in the first snapshot", async () => {
    const { base, cached } = await connect([fromNewerServer()]);
    expect(base.projects.length).toBeGreaterThan(0);
    expect(base.sessions.length).toBeGreaterThan(0);
    expect(ids(cached()?.projects)).toEqual(ids(base.projects));
    expect(ids(cached()?.sessions)).toEqual(ids(base.sessions));
    expect(ids(cached()?.inbox)).toEqual([...(ids(base.inbox) ?? []), "future-1"]);
  });

  it("applies a live inbox list and a live event that carry it", async () => {
    const { base, cached, receive } = await connect([]);
    const computed = {
      ...inboxItem("af:p1:card:approval:0", "approval"),
      resolution: { af: { op: "act" } },
    };
    receive({
      type: "inbox",
      items: [...base.inbox, computed, fromNewerServer({ id: "af:p1:card:future" })],
    });
    expect(ids(cached()?.inbox)).toEqual([
      ...(ids(base.inbox) ?? []),
      "af:p1:card:approval:0",
      "af:p1:card:future",
    ]);
    const envelope = { sessionId: null, ts: base.generatedAt, type: "inbox.created" };
    receive({
      type: "events",
      events: [
        { ...envelope, seq: base.seq + 1, payload: { item: fromNewerServer() } },
        {
          ...envelope,
          seq: base.seq + 2,
          payload: { item: inboxItem("known-after", "message") },
        },
      ],
    });
    expect(ids(cached()?.inbox)).toEqual(expect.arrayContaining(["future-1", "known-after"]));
    expect(ids(cached()?.projects)).toEqual(ids(base.projects));
    expect(ids(cached()?.sessions)).toEqual(ids(base.sessions));
  });

  it("counts it once, never as a blocked agent, and toasts it with the needs-you setting", async () => {
    const { base, cached } = await connect([fromNewerServer()]);
    const items = cached()?.inbox ?? [];
    const item = items.find((entry) => entry.id === "future-1") as InboxItem;
    const before = inboxCounts(base.inbox, 0);
    expect(inboxCounts(items, 0)).toEqual({
      ...before,
      all: before.all + 1,
      reviews: before.reviews + 1,
    });
    expect(ids(groupInbox(items, "reviews").find((g) => g.id === "other")?.items)).toEqual([
      "future-1",
    ]);
    expect(ids(recentInboxItems([{ ...item, status: "resolved" }], "reviews"))).toEqual([
      "future-1",
    ]);
    expect(isBlockingKind(item)).toBe(false);
    expect(waitsForConfirmation(item)).toBe(true);
    expect(ids(splitForDismiss([item]).dismiss)).toEqual(["future-1"]);
    const { notifications } = base.settings;
    const withNeedsYou = (needs_you: boolean) => ({
      ...notifications,
      categories: { ...notifications.categories, needs_you },
    });
    expect(notifiesFor(item, withNeedsYou(true))).toBe(true);
    expect(notifiesFor(item, withNeedsYou(false))).toBe(false);
    expect(describeUpdates([item])).toMatchObject({
      title: item.title,
      target: { to: "/inbox", search: { item: "future-1" } },
    });
  });
});
