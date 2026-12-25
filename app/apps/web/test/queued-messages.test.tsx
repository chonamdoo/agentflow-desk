import type { QueuedMessage, Session } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { QueuedMessages } from "@/components/thread/queued-messages";
import type { CodeDenClient } from "@/lib/api/client";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { startRealtime } from "@/lib/realtime";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

const ts = "2026-11-08T10:00:00.000Z";
const queued = (id: string, text: string, from: QueuedMessage["from"] = "user"): QueuedMessage => ({
  id,
  sessionId: "s-q",
  input: { text, attachments: [] },
  from,
  createdAt: ts,
});

/** A mock client whose queue API is replaced by `queue`. */
function withQueue(queue: Partial<CodeDenClient["queue"]>): CodeDenClient {
  const client = createMockClient();
  return { ...client, queue: { ...client.queue, ...queue } };
}

const session = (over: Partial<Session> = {}) =>
  ({ id: "s-q", provider: "claude", role: "agent", ...over }) as Session;

afterEach(() => {
  useConnectionStore.setState({ viewOnly: false, disconnected: false });
  vi.restoreAllMocks();
});

describe("QueuedMessages", () => {
  it.each(["claude", "never-seen"])(
    "sends one message left in a resting session and keeps the others (%s)",
    async (provider) => {
      let items = [queued("a", "left first"), queued("b", "left second")];
      const sendNow = vi.fn(async (_s: string, id: string) => {
        items = items.filter((m) => m.id !== id);
        return { status: "steered" as const };
      });
      renderWithClient(
        <QueuedMessages session={session({ provider })} running={false} />,
        withQueue({ list: async () => items, sendNow }),
      );
      const second = (await screen.findAllByTestId("queued-message"))[1] as HTMLElement;
      const send = within(second).getByRole("button", { name: /^(Send now|지금 보내기)$/ });
      expect(send.getAttribute("title")).toMatch(/^(Send now|지금 보내기)$/);
      fireEvent.click(send);
      await waitFor(() => expect(screen.getAllByTestId("queued-message")).toHaveLength(1));
      expect(sendNow).toHaveBeenCalledExactlyOnceWith("s-q", "b");
      expect(screen.getByText("left first")).toBeTruthy();
    },
  );

  it("edits inline and deletes", async () => {
    let items = [queued("a", "first"), queued("b", "second")];
    const edit = vi.fn(async (_s: string, id: string, text: string) => {
      items = items.map((m) => (m.id === id ? { ...m, input: { ...m.input, text } } : m));
      return items.find((m) => m.id === id) as QueuedMessage;
    });
    const remove = vi.fn(async (_s: string, id: string) => {
      items = items.filter((m) => m.id !== id);
    });
    renderWithClient(
      <QueuedMessages session={session()} running />,
      withQueue({ list: async () => items, edit, remove }),
    );
    const [first] = await screen.findAllByTestId("queued-message");
    fireEvent.click(within(first as HTMLElement).getByRole("button", { name: /^(Edit|수정)$/ }));
    const box = screen.getByRole("textbox", { name: /Edit queued message|대기 메시지 수정/ });
    fireEvent.change(box, { target: { value: "first, but better" } });
    fireEvent.click(screen.getByRole("button", { name: /^(Save|저장)$/ }));
    await screen.findByText("first, but better");
    expect(edit).toHaveBeenCalledWith("s-q", "a", "first, but better");

    const second = screen.getAllByTestId("queued-message")[1] as HTMLElement;
    fireEvent.click(within(second).getByRole("button", { name: /^(Delete|삭제)$/ }));
    await waitFor(() => expect(screen.getAllByTestId("queued-message")).toHaveLength(1));
    expect(remove).toHaveBeenCalledWith("s-q", "b");
  });

  it("says so when delivery took the message first (409)", async () => {
    const error = vi.spyOn(toast, "error");
    let items = [queued("a", "racing")];
    const remove = vi.fn(async () => {
      items = [];
      throw new ApiRequestError(409, "already_sent", "This message was already sent");
    });
    renderWithClient(
      <QueuedMessages session={session()} running />,
      withQueue({ list: async () => items, remove }),
    );
    fireEvent.click(await screen.findByRole("button", { name: /^(Delete|삭제)$/ }));
    await waitFor(() => expect(error).toHaveBeenCalledWith("This message was already sent"));
    await waitFor(() => expect(screen.queryByTestId("queued-message")).toBeNull());
  });

  it("blocks send now, edit, delete, and open save in archived, view-only, and offline states while keeping drafts", async () => {
    const items = [queued("a", "waiting message")];
    const edit = vi.fn(
      async (_s: string, id: string, text: string) =>
        ({
          ...items[0],
          id,
          input: { text, attachments: [] },
        }) as QueuedMessage,
    );
    const remove = vi.fn(async () => {});
    const sendNow = vi.fn(async () => ({ status: "steered" as const }));
    const archivedView = renderWithClient(
      <QueuedMessages session={session({ provider: "never-seen", archivedAt: ts })} running />,
      withQueue({ list: async () => items, edit, remove, sendNow }),
    );
    const archivedNotice = await screen.findByRole("status");
    expect(archivedNotice.textContent).toMatch(/archived and read-only|보관된 대화라 읽기 전용/);
    const archivedSend = screen.getByRole("button", {
      name: /^(Send now|지금 보내기)$/,
    }) as HTMLButtonElement;
    const archivedEdit = screen.getByRole("button", {
      name: /^(Edit|수정)$/,
    }) as HTMLButtonElement;
    const archivedDelete = screen.getByRole("button", {
      name: /^(Delete|삭제)$/,
    }) as HTMLButtonElement;
    expect(archivedSend.disabled).toBe(true);
    expect(archivedEdit.disabled).toBe(true);
    expect(archivedDelete.disabled).toBe(true);
    fireEvent.click(archivedSend);
    fireEvent.click(archivedEdit);
    fireEvent.click(archivedDelete);
    expect(sendNow).toHaveBeenCalledTimes(0);
    expect(remove).toHaveBeenCalledTimes(0);
    archivedView.unmount();

    renderWithClient(
      <QueuedMessages session={session({ provider: "never-seen" })} running />,
      withQueue({ list: async () => items, edit, remove, sendNow }),
    );
    fireEvent.click(await screen.findByRole("button", { name: /^(Edit|수정)$/ }));
    const box = screen.getByRole("textbox", {
      name: /Edit queued message|대기 메시지 수정/,
    }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "unsaved edit" } });
    const saveBtn = screen.getByRole("button", { name: /^(Save|저장)$/ }) as HTMLButtonElement;

    act(() => useConnectionStore.setState({ viewOnly: true }));
    expect(saveBtn.disabled).toBe(true);
    expect(screen.getByRole("status").textContent).toMatch(/view only|보기 전용/);
    expect(box.value).toBe("unsaved edit");
    fireEvent.click(saveBtn);
    expect(edit).toHaveBeenCalledTimes(0);

    act(() => useConnectionStore.setState({ viewOnly: false, disconnected: true }));
    expect(saveBtn.disabled).toBe(true);
    expect(screen.getByRole("status").textContent).toMatch(/offline|오프라인/);
    expect(box.value).toBe("unsaved edit");
    fireEvent.click(saveBtn);
    expect(edit).toHaveBeenCalledTimes(0);

    act(() => useConnectionStore.setState({ disconnected: false }));
    expect(saveBtn.disabled).toBe(false);
    fireEvent.click(saveBtn);
    await waitFor(() => expect(edit).toHaveBeenCalledExactlyOnceWith("s-q", "a", "unsaved edit"));
  });
});

describe("queue with the mock client", () => {
  it("queues behind a running turn and moves dropped text back into the composer", async () => {
    const client = createMockClient();
    const started = await client.startSession({
      projectId: "p-shop",
      input: { text: "Work on it" },
    });
    if (started.status !== "started") throw new Error("not started");
    const id = started.sessionId;
    await client.sendMessage(id, { text: "Then write the changelog" }, "queue");
    expect((await client.queue.list(id)).map((m) => m.input.text)).toEqual([
      "Then write the changelog",
    ]);

    const { queryClient } = renderWithClient(
      <QueuedMessages session={session({ id })} running />,
      client,
    );
    const stop = startRealtime(client, queryClient);
    try {
      await screen.findByText("Then write the changelog");
      await client.interrupt(id);
      await waitFor(() => expect(screen.queryByTestId("queued-messages")).toBeNull());
      await waitFor(() =>
        expect(getDraft(useComposerStore.getState(), id).text).toBe("Then write the changelog"),
      );
    } finally {
      stop();
    }
  });
});
