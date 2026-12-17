import { EventEnvelope, RoomReplyProgress } from "@codeden/contracts";
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { fetchBotRoomDetail, fetchRoomReplyProgress } from "@/components/bots/bots-api";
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
});
it("keeps readable messages without progress from other chains or missing evidence", async () => {
  const request = vi.spyOn(globalThis, "fetch");
  for (const replyProgress of [
    undefined,
    { ...progress(), chainId: "other" },
    { ...progress(), pairs: [] },
  ]) {
    request.mockResolvedValueOnce(Response.json({ ...room, messages, replyProgress }));
    const detail = await fetchBotRoomDetail("r");
    expect(detail?.messages).toHaveLength(4);
    expect(detail?.replyProgress).toBeUndefined();
  }
  request.mockResolvedValueOnce(
    Response.json({ ...room, roomId: "elsewhere", replyProgress: progress() }),
  );
  expect(await fetchBotRoomDetail("r")).toBeNull();
});
it("checks both chain identifiers and clears unavailable or unauthorized reports", async () => {
  const request = vi.spyOn(globalThis, "fetch");
  for (const response of [
    Response.json({ chainId: "c" }),
    Response.json({ chainId: "d", replyProgress: progress() }),
    Response.json({ chainId: "c", replyProgress: { ...progress(), chainId: "d" } }),
    new Response(null, { status: 401 }),
    new Response(null, { status: 404 }),
  ]) {
    request.mockResolvedValueOnce(response);
    expect(await fetchRoomReplyProgress("r", "c", new AbortController().signal)).toBeUndefined();
  }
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
it("maps reversed, identical responses by origin and recipient and rechecks duplicate terminal events", async () => {
  const { push, state, paths, request } = await openRoom();
  for (const id of ["q1", "q2"]) {
    const message = within(screen.getByTestId(`room-message-${id}`));
    const answered = within(message.getByText("a").closest("li") ?? document.body);
    expect(answered.getByText("Execution confirmed")).toBeTruthy();
    expect(answered.getByText("Reply received")).toBeTruthy();
    const unanswered = within(message.getByText("b").closest("li") ?? document.body);
    expect(unanswered.getByText("Handoff confirmed")).toBeTruthy();
    expect(unanswered.getByText("Reply unconfirmed")).toBeTruthy();
  }
  push("room.chain_completed");
  await waitFor(() => expect(paths).toContain("/api/bots/rooms/r/chains/c/reply-progress"));
  expect(screen.queryByText(/Replies complete/)).toBeNull();
  state.chain = () => Response.json({ chainId: "c", replyProgress: progress(true) });
  push();
  await screen.findByText("Replies complete 4/4");
  state.chain = () => Response.json({ chainId: "c" });
  push("room.chain_completed");
  await waitFor(() => expect(screen.queryByTestId("room-reply-progress")).toBeNull());
  expect(screen.queryByText("Reply received")).toBeNull();
  expect(screen.getAllByText("question")).toHaveLength(2);
  expect(request.mock.calls.every(([, opts]) => (opts?.method ?? "GET") === "GET")).toBe(true);
});
it("discards late confirmation on a chain switch, then removes the count when the detail goes missing", async () => {
  const { state, push, paths } = await openRoom();
  const late = Promise.withResolvers<Response>();
  state.chain = () => late.promise;
  push();
  await waitFor(() => expect(paths).toContain("/api/bots/rooms/r/chains/c/reply-progress"));
  const next = { ...progress(), chainId: "next", pairs: progress().pairs.slice(0, 2) };
  state.detail = () =>
    Response.json({ ...room, messages, activeChainId: "next", replyProgress: next });
  state.chain = () => Response.json({ chainId: "next", replyProgress: next });
  push("room.updated");
  await screen.findByText("Replies 1/2");
  await act(async () =>
    late.resolve(Response.json({ chainId: "c", replyProgress: progress(true) })),
  );
  expect(screen.getByText("Replies 1/2")).toBeTruthy();
  state.detail = () => Response.json({ ...room, messages });
  push("room.updated");
  await waitFor(() => expect(screen.queryByTestId("room-reply-progress")).toBeNull());
});
it("does a scoped read on reconnect and removes prior evidence when access ends", async () => {
  const { paths } = await openRoom();
  act(() => useConnectionStore.setState({ socket: "open" }));
  await waitFor(() => expect(paths).toContain("/api/bots/rooms/r/chains/c/reply-progress"));
  await screen.findByText("Replies 2/4");
  act(() => useConnectionStore.setState({ auth: "unauthorized" }));
  expect(screen.queryByTestId("room-reply-progress")).toBeNull();
});

it("does not let an old chain event replace current replies or mark an ended chain as answered", async () => {
  const { state, push, paths } = await openRoom();
  state.detail = () =>
    Response.json({ ...room, messages, activeChainStatus: "completed", replyProgress: progress() });
  push("room.completed", "older");
  await screen.findAllByText("Chain ended");
  expect(screen.getByText("Replies 2/4")).toBeTruthy();
  expect(paths.some((path) => path.endsWith("/reply-progress"))).toBe(false);
  state.detail = () => new Response(null, { status: 404 });
  push("room.updated");
  await waitFor(() => expect(screen.queryByTestId("room-reply-progress")).toBeNull());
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

it("ignores a late confirmation after switching to another room", async () => {
  const { state, push, paths } = await openRoom();
  const late = Promise.withResolvers<Response>();
  state.chain = () => late.promise;
  push();
  await waitFor(() => expect(paths).toContain("/api/bots/rooms/r/chains/c/reply-progress"));
  fireEvent.click(screen.getByText("Switch rooms"));
  await waitFor(() => expect(paths).toContain("/api/bots/rooms/other"));
  await act(async () =>
    late.resolve(Response.json({ chainId: "c", replyProgress: progress(true) })),
  );
  expect(screen.queryByTestId("room-reply-progress")).toBeNull();
  expect(screen.getByTestId("room-thread-view").textContent).toContain("Second room");
});
