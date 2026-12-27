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
      const toggle = await screen.findByTestId("queued-waiting-toggle");
      fireEvent.click(toggle);
      const firstRow = screen.getAllByTestId("queued-message")[0] as HTMLElement;
      const send = within(firstRow).getByRole("button", { name: /^(Send now|지금 보내기)$/ });
      expect(send.getAttribute("title")).toMatch(/^(Send now|지금 보내기)$/);
      fireEvent.click(send);
      await waitFor(() => expect(screen.getAllByTestId("queued-message")).toHaveLength(1));
      expect(sendNow).toHaveBeenCalledExactlyOnceWith("s-q", "a");
      expect(screen.getByText("left second")).toBeTruthy();
    },
  );

  it("collapses earlier messages, edits inline, cancels and restores draft", async () => {
    let items = [queued("a", "first"), queued("b", "second")];
    const edit = vi.fn(async (_s: string, id: string, text: string) => {
      items = items.map((m) => (m.id === id ? { ...m, input: { ...m.input, text } } : m));
      return items.find((m) => m.id === id) as QueuedMessage;
    });
    const remove = vi.fn(async (_s: string, id: string) => {
      items = items.filter((m) => m.id !== id);
    });
    useComposerStore.getState().setText("s-q", "");
    renderWithClient(
      <QueuedMessages session={session()} running />,
      withQueue({ list: async () => items, edit, remove }),
    );
    expect(await screen.findAllByTestId("queued-message")).toHaveLength(1);
    fireEvent.click(screen.getByTestId("queued-waiting-toggle"));
    const warning = screen.getByTestId("queued-send-now-warning");
    expect(
      screen
        .getAllByTestId("queued-send-now-btn")
        .map((button) => button.getAttribute("aria-describedby")),
    ).toEqual([warning.id, warning.id]);
    const [first] = await screen.findAllByTestId("queued-message");
    fireEvent.click(within(first as HTMLElement).getByRole("button", { name: /^(Edit|수정)$/ }));
    const box = screen.getByRole("textbox", { name: /Edit queued message|대기 메시지 수정/ });
    fireEvent.change(box, { target: { value: "first, but better" } });
    fireEvent.click(screen.getByRole("button", { name: /^(Save|저장)$/ }));
    await screen.findByText("first, but better");
    expect(edit).toHaveBeenCalledWith("s-q", "a", "first, but better");

    const latest = screen.getAllByTestId("queued-message")[1] as HTMLElement;
    expect(within(latest).getByText("second").className).toContain("line-clamp-2");
    expect(within(latest).getByText("second").className).not.toContain("line-clamp-3");
    fireEvent.click(within(latest).getByTestId("queued-cancel-btn"));
    await waitFor(() => expect(screen.getAllByTestId("queued-message")).toHaveLength(1));
    expect(remove).toHaveBeenCalledWith("s-q", "b");
    expect(getDraft(useComposerStore.getState(), "s-q").text).toBe("second");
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
    fireEvent.click(await screen.findByTestId("queued-cancel-btn"));
    await waitFor(() => expect(error).toHaveBeenCalledWith("This message was already sent"));
    await waitFor(() => expect(screen.queryByTestId("queued-message")).toBeNull());
  });

  it("warns on lost attachments, notifies on attachment-only cancel, and locks on viewOnly", async () => {
    const infoSpy = vi.spyOn(toast, "info").mockImplementation(() => 0);
    const items: QueuedMessage[] = [
      {
        id: "att-text",
        sessionId: "s-q",
        input: {
          text: "with file",
          attachments: [{ type: "file", path: "a.txt", name: "a.txt" }],
        },
        from: "user",
        createdAt: ts,
      },
      {
        id: "att-only",
        sessionId: "s-q",
        input: {
          text: "",
          attachments: [{ type: "file", path: "b.txt", name: "b.txt" }],
        },
        from: "user",
        createdAt: ts,
      },
    ];
    let current = [...items];
    const remove = vi.fn(async (_s: string, id: string) => {
      current = current.filter((m) => m.id !== id);
    });
    const view = renderWithClient(
      <QueuedMessages session={session()} running />,
      withQueue({ list: async () => current, remove }),
    );
    fireEvent.click(await screen.findByTestId("queued-cancel-btn"));
    await waitFor(() => expect(remove).toHaveBeenCalledWith("s-q", "att-only"));
    await waitFor(() =>
      expect(infoSpy).toHaveBeenCalledWith(expect.stringMatching(/Canceled|취소/)),
    );
    view.unmount();

    const view2 = renderWithClient(
      <QueuedMessages session={session()} running />,
      withQueue({ list: async () => current, remove }),
    );
    fireEvent.click(await screen.findByTestId("queued-cancel-btn"));
    await waitFor(() => expect(remove).toHaveBeenCalledWith("s-q", "att-text"));
    expect(getDraft(useComposerStore.getState(), "s-q").text).toContain("with file");
    await waitFor(() =>
      expect(infoSpy).toHaveBeenCalledWith(expect.stringMatching(/Attachments were not kept|첨부/)),
    );
    view2.unmount();

    useConnectionStore.setState({ viewOnly: true });
    try {
      renderWithClient(
        <QueuedMessages session={session()} running />,
        withQueue({ list: async () => [queued("lock-1", "locked")], remove }),
      );
      const sendNowBtn = (await screen.findByTestId("queued-send-now-btn")) as HTMLButtonElement;
      const afterTurnBtn = screen.getByTestId("queued-after-turn-btn") as HTMLButtonElement;
      const cancelBtn = screen.getByTestId("queued-cancel-btn") as HTMLButtonElement;
      expect(sendNowBtn.disabled).toBe(true);
      expect(afterTurnBtn.disabled).toBe(true);
      expect(cancelBtn.disabled).toBe(true);
    } finally {
      useConnectionStore.setState({ viewOnly: false });
      infoSpy.mockRestore();
    }
  });

  it("blocks send now, edit, cancel, and open save in archived, view-only, and offline states while keeping drafts", async () => {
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
    const archivedNotice = await screen.findByTestId("queued-blocked-reason");
    expect(archivedNotice.textContent).toMatch(/archived and read-only|보관된 대화라 읽기 전용/);
    const archivedSend = screen.getByTestId("queued-send-now-btn") as HTMLButtonElement;
    const archivedEdit = screen.getByRole("button", {
      name: /^(Edit|수정)$/,
    }) as HTMLButtonElement;
    const archivedCancel = screen.getByTestId("queued-cancel-btn") as HTMLButtonElement;
    const archivedAfterTurn = screen.getByTestId("queued-after-turn-btn") as HTMLButtonElement;
    expect(archivedSend.disabled).toBe(true);
    expect(archivedEdit.disabled).toBe(true);
    expect(archivedCancel.disabled).toBe(true);
    expect(archivedAfterTurn.disabled).toBe(true);
    fireEvent.click(archivedSend);
    fireEvent.click(archivedEdit);
    fireEvent.click(archivedCancel);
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
    expect(screen.getByTestId("queued-blocked-reason").textContent).toMatch(/view only|보기 전용/);
    expect(box.value).toBe("unsaved edit");
    fireEvent.click(saveBtn);
    expect(edit).toHaveBeenCalledTimes(0);

    act(() => useConnectionStore.setState({ viewOnly: false, disconnected: true }));
    expect(saveBtn.disabled).toBe(true);
    expect(screen.getByTestId("queued-blocked-reason").textContent).toMatch(/offline|오프라인/);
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

  it.each([
    ["owner", { deviceName: "Hall phone" }],
    ["phone", {}],
  ])("lets only the owner send or cancel a held message (%s)", async (viewer, device) => {
    const items = [
      { ...queued("a", "from the phone"), state: "held", ...device },
      queued("b", "typed later"),
    ];
    renderWithClient(
      <QueuedMessages session={session()} running={false} />,
      withQueue({ list: async () => items }),
    );
    const rows = await screen.findAllByTestId("queued-message");
    expect(rows).toHaveLength(2);
    const [held, behind] = rows as [HTMLElement, HTMLElement];
    const owner = viewer === "owner";
    expect(within(held).queryAllByTestId("queued-send-now-btn")).toHaveLength(owner ? 1 : 0);
    expect(within(held).queryAllByTestId("queued-cancel-btn")).toHaveLength(owner ? 1 : 0);
    expect(within(held).queryByTestId("queued-after-turn-btn")).toBeNull();
    for (const row of [held, behind]) {
      expect(within(row).queryAllByRole("button", { name: /^(Edit|수정)$/ })).toHaveLength(
        owner ? 1 : 0,
      );
    }
    expect(within(behind).queryAllByTestId("queued-send-now-btn")).toHaveLength(owner ? 1 : 0);
    expect(within(behind).getByTestId("queued-cancel-btn")).toBeTruthy();
    expect(within(behind).getByTestId("queued-status").textContent).toMatch(
      /Waits behind a held message|앞의 멈춘 말/,
    );
    expect(within(held).getByTestId("queued-status").textContent).toMatch(
      owner ? /Hall phone/ : /Only the owner|소유자만/,
    );
  });

  it("lets the owner delete only the held message of an archived role session", async () => {
    let items = [{ ...queued("a", "from the phone"), state: "held", deviceName: "Hall phone" }];
    const remove = vi.fn(async () => {
      items = [];
    });
    useComposerStore.getState().setText("s-q", "owner draft");
    renderWithClient(
      <QueuedMessages
        session={session({ role: "pm", archivedAt: ts })}
        running={false}
        onlyWhenHeld
      />,
      withQueue({ list: async () => items, remove }),
    );
    fireEvent.click(await screen.findByTestId("queued-cancel-btn"));
    await waitFor(() => expect(screen.queryByTestId("queued-messages")).toBeNull());
    expect(remove).toHaveBeenCalledExactlyOnceWith("s-q", "a");
    expect(getDraft(useComposerStore.getState(), "s-q").text).toBe("owner draft");
  });
});
