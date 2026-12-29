import { EventEnvelope, RoomReplyProgress } from "@codeden/contracts";
import { act, cleanup, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { createMockClient } from "@/lib/api/mock";
import * as realtime from "@/lib/realtime";
import { BotsPage } from "@/routes/bots";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const room = {
  roomId: "r",
  name: "Room",
  members: ["a", "b"],
  activeChainId: "c",
  activeChainStatus: "idle",
};
const messages = ["q1", "q2", "a2", "a1"].map((messageId, index) => ({
  messageId,
  roomId: room.roomId,
  senderRole: index < 2 ? "user" : "assistant",
  content: index < 2 ? "question" : "same text",
}));
function progress(complete = false) {
  return {
    chainId: "c",
    complete,
    pairs: ["q2", "q1"].flatMap((originMessageId) =>
      ["a", "b"].map((recipientId) => {
        const answered = complete || recipientId === "a";
        return {
          originMessageId,
          recipientId,
          executed: answered,
          handedOff: recipientId === "b",
          replyMessageId: answered ? recipientId + originMessageId.slice(1) : null,
        };
      }),
    ),
  };
}
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useConnectionStore.setState(useConnectionStore.getInitialState());
  useLocaleStore.setState(useLocaleStore.getInitialState());
});

it("rejects duplicate, ambiguous and unexecuted reply evidence without guessing completion", () => {
  const row = progress().pairs[0];
  if (!row) throw new Error();
  for (const pairs of [
    [],
    [row, row],
    [row, { ...row, originMessageId: "q3" }],
    [{ ...row, executed: false }],
  ]) {
    expect(RoomReplyProgress.safeParse({ ...progress(), pairs }).success).toBe(false);
  }
  expect(RoomReplyProgress.safeParse({ ...progress(), complete: true }).success).toBe(false);
  const degraded = {
    chainId: "c",
    complete: false,
    settled: true,
    result: "partial",
    answeredCount: 1,
    skippedCount: 1,
    pairs: [
      {
        originMessageId: "q1",
        recipientId: "a",
        outcome: "answered",
        executed: true,
        handedOff: false,
        replyMessageId: "a1",
        resolvedAt: 1700000000000,
      },
      {
        originMessageId: "q1",
        recipientId: "b",
        outcome: "skipped_quota",
        executed: false,
        handedOff: false,
        replyMessageId: null,
        retryAfter: "2026-12-30T00:00:00Z",
        resolvedAt: 1700000000100,
      },
    ],
  };
  expect(RoomReplyProgress.safeParse(degraded).success).toBe(true);
  expect(RoomReplyProgress.safeParse({ ...degraded, unexpected: true }).success).toBe(false);
});

function TestPage() {
  const [selected, select] = useState("r");
  return (
    <>
      <button type="button" onClick={() => select("other")}>
        Switch rooms
      </button>
      <BotsPage routeRoomId={selected} />
    </>
  );
}

async function openRoom() {
  useLocaleStore.setState({ language: "en" });
  let listener: Parameters<typeof realtime.onLiveEvent>[0] | undefined;
  vi.spyOn(realtime, "onLiveEvent").mockImplementation((cb) => {
    listener = cb;
    return () => {
      listener = undefined;
    };
  });
  const state = {
    detail: () => Response.json({ ...room, messages, replyProgress: progress() }),
    chain: (): Response | Promise<Response> =>
      Response.json({ chainId: "c", replyProgress: progress() }),
  };
  const next = { ...room, roomId: "other", name: "Second room" };
  const paths: string[] = [];
  const request = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    const path = new URL(url, "http://localhost").pathname;
    if (path.startsWith("/api/bots/rooms/")) paths.push(path);
    if (path === "/api/bots/rooms") return Response.json({ rooms: [room, next] });
    if (path === "/api/bots/rooms/other") return Response.json(next);
    if (path === "/api/bots/rooms/r") return state.detail();
    if (path.endsWith("/reply-progress")) return state.chain();
    return Response.json({});
  });
  renderWithClient(<TestPage />, createMockClient(), { withRouter: true });
  await screen.findByText("Replies 2/4");
  function push(type = "room.completed", chainId = "c") {
    const event = EventEnvelope.parse({
      type,
      payload: { roomId: "r", chainId, turnSeq: 2 },
      seq: 2,
      sessionId: null,
      ts: "2026-12-17T00:00:00Z",
    });
    act(() => {
      if (!listener) throw new Error();
      listener(event);
    });
  }
  return { state, push, paths, request };
}
it("does a scoped read on reconnect and removes prior evidence when access ends", async () => {
  const { paths } = await openRoom();
  act(() => useConnectionStore.setState({ socket: "open" }));
  await waitFor(() => expect(paths).toContain("/api/bots/rooms/r/chains/c/reply-progress"));
  await screen.findByText("Replies 2/4");
  act(() => useConnectionStore.setState({ auth: "unauthorized" }));
  expect(screen.queryByTestId("room-reply-progress")).toBeNull();
});

it("drops an in-flight answer when the connection owner changes", async () => {
  const { state, push, paths } = await openRoom();
  const late = Promise.withResolvers<Response>();
  state.chain = () => late.promise;
  push();
  await waitFor(() => expect(paths).toContain("/api/bots/rooms/r/chains/c/reply-progress"));
  act(() => useConnectionStore.setState({ accountScope: "different" }));
  await act(async () =>
    late.resolve(Response.json({ chainId: "c", replyProgress: progress(true) })),
  );
  expect(screen.queryByTestId("room-reply-progress")).toBeNull();
});
