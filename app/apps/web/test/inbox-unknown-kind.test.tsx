import type { InboxItem, Snapshot } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { waitsForConfirmation } from "@/components/shell/sidebar/sidebar-bots";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { isBlockingKind } from "@/lib/attention/blocking";
import { describeUpdates, notifiesFor } from "@/lib/attention/updates";
import { groupInbox, inboxCounts, recentInboxItems, splitForDismiss } from "@/lib/inbox";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { InboxPage } from "@/routes/inbox";
import { inboxItem } from "./attention-fixtures";
import { createMockWebSocketClass, stubSnapshotFetch } from "./support/realtime";
import { renderWithClient } from "./utils";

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

  it("lists it as an ordinary notice that can be dismissed", async () => {
    const { cached } = await connect([
      fromNewerServer(),
      fromNewerServer({ id: "af:p1:card:future", resolution: { af: { project: "p1" } } }),
    ]);
    const loaded = cached();
    vi.useRealTimers();
    if (!loaded) throw new Error("The snapshot was not read");
    const client = createMockClient();
    vi.spyOn(client, "getSnapshot").mockResolvedValue(loaded);
    const resolve = vi.spyOn(client, "resolveInbox");
    renderWithClient(<InboxPage focusItemId="future-1" />, client, { withRouter: true });
    const row = await waitFor(() => {
      const element = document.getElementById("inbox-item-future-1");
      if (!element) throw new Error("no entry");
      return element;
    });
    expect(within(row).getByText("Something this version has no name for")).toBeTruthy();
    expect(within(row).getByText("Details from a newer server")).toBeTruthy();
    expect(within(row).getByText("notice")).toBeTruthy();
    expect(screen.getByText(/^Other notices · 2$/)).toBeTruthy();
    const computed = screen.getByTestId("af-inbox-entry-af:p1:card:future");
    expect(within(computed).getAllByText("notice").length).toBeGreaterThan(0);
    expect(within(computed).queryByRole("button", { name: "Dismiss" })).toBeNull();
    expect(document.getElementById("inbox-item-ib-pr")).not.toBeNull();
    expect(screen.queryByText("future_kind")).toBeNull();
    await act(async () => {
      fireEvent.click(within(row).getByRole("button", { name: "Dismiss" }));
    });
    expect(resolve).toHaveBeenCalledWith(
      "future-1",
      expect.objectContaining({ status: "dismissed" }),
    );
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
