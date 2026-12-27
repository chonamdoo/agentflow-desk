import type { Attachment } from "@codeden/contracts";
import { act, cleanup, fireEvent, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { UserMessage } from "@/components/thread/messages";
import {
  attachmentGallery,
  attachmentImageSrc,
  decodeTextAttachmentBytes,
  degradedAttachmentPlaceholder,
  sanitizeAttachmentName,
} from "@/lib/attachments";
import { applyAgentEvent, emptyTranscript } from "@/lib/transcript/reducer";
import { buildTimeline, finalAssistantText } from "@/lib/transcript/timeline";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  useConnectionStore.setState({ socket: "connecting", connectionPeriod: 0, disconnected: false });
});

describe("web attachment encoding and corrupted replay isolation (#40310)", () => {
  it("decodes UTF-8, UTF-16 BOM, legacy Windows-1252 fallback, and isolates binary NUL bytes", () => {
    const utf8 = decodeTextAttachmentBytes(new TextEncoder().encode("hello café"), "notes.txt");
    expect(utf8).toEqual({ text: "hello café", encoding: "utf-8", degraded: false });

    const utf16le = new Uint8Array([0xff, 0xfe, 0x61, 0x00, 0x62, 0x00]);
    expect(decodeTextAttachmentBytes(utf16le, "utf16.txt")).toEqual({
      text: "ab",
      encoding: "utf-16le",
      degraded: false,
    });

    const latin1 = new Uint8Array([0x63, 0x61, 0x66, 0xe9]);
    const legacy = decodeTextAttachmentBytes(latin1, "legacy.csv");
    expect(legacy.encoding).toBe("windows-1252");
    expect(legacy.degraded).toBe(true);
    expect(legacy.text).toBe("café");

    const binary = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x00, 0x0a]);
    const degraded = decodeTextAttachmentBytes(binary, "corrupt\u0000.txt");
    expect(degraded).toEqual({
      text: degradedAttachmentPlaceholder("corrupt.txt"),
      encoding: "binary",
      degraded: true,
    });
  });

  it("rejects malformed base64 and unsafe SVG data URIs without poisoning sibling attachments", () => {
    const validPng = "iVBORw0KGgo=";
    const attachments: Attachment[] = [
      {
        type: "image",
        mediaType: "image/png",
        name: "bad-b64.png",
        source: { type: "base64", data: "%%%not-base64%%%" },
      },
      {
        type: "image",
        mediaType: "image/svg+xml",
        name: "unsafe.svg",
        source: { type: "base64", data: validPng },
      } as unknown as Attachment,
      {
        type: "image",
        mediaType: "image/png",
        name: "good.png",
        source: { type: "base64", data: validPng },
      },
    ];

    expect(attachmentImageSrc(attachments[0] as Attachment, (id) => `/a/${id}`)).toBeNull();
    expect(attachmentImageSrc(attachments[1] as Attachment, (id) => `/a/${id}`)).toBeNull();
    expect(attachmentImageSrc(attachments[2] as Attachment, (id) => `/a/${id}`)).toBe(
      `data:image/png;base64,${validPng}`,
    );

    const gallery = attachmentGallery(attachments, (id) => `/a/${id}`);
    expect(gallery.positions).toEqual([-1, -1, 0]);
    expect(gallery.images).toHaveLength(1);
    expect(gallery.images[0]?.name).toBe("good.png");
    expect(sanitizeAttachmentName("\u202ereport\u0007.txt")).toBe("report.txt");
  });
});

describe("web timeline grouping and late-steer answer preservation (#40265, #41320, #41507)", () => {
  it("preserves completed assistant answer before tool calls and ignores trailing empty completed placeholders", () => {
    let state = emptyTranscript("s-timeline-guard");
    const t = "thread-root";
    const turn = "turn-1";

    state = applyAgentEvent(state, { type: "thread.started", thread: { id: t } });
    state = applyAgentEvent(state, { type: "turn.started", threadId: t, turnId: turn });
    state = applyAgentEvent(state, {
      type: "item.started",
      threadId: t,
      turnId: turn,
      item: { id: "a1", kind: "assistant_message", status: "in_progress", text: "" },
    });
    state = applyAgentEvent(state, {
      type: "item.delta",
      threadId: t,
      turnId: turn,
      itemId: "a1",
      delta: { type: "text", text: "Completed primary answer before tools" },
    });
    state = applyAgentEvent(state, {
      type: "item.completed",
      threadId: t,
      turnId: turn,
      item: { id: "a1", kind: "assistant_message", status: "completed", text: "" },
    });
    state = applyAgentEvent(state, {
      type: "item.completed",
      threadId: t,
      turnId: turn,
      item: {
        id: "tool-1",
        kind: "tool_call",
        status: "completed",
        toolKind: "command",
        toolName: "Bash",
        command: "pnpm test",
      },
    });
    state = applyAgentEvent(state, {
      type: "item.completed",
      threadId: t,
      turnId: turn,
      item: { id: "a2-empty", kind: "assistant_message", status: "completed", text: "   " },
    });
    state = applyAgentEvent(state, {
      type: "item.completed",
      threadId: t,
      turnId: turn,
      item: {
        id: "tool-2",
        kind: "tool_call",
        status: "completed",
        toolKind: "file_read",
        toolName: "Read",
        path: "README.md",
      },
    });
    state = applyAgentEvent(state, {
      type: "turn.completed",
      threadId: t,
      turnId: turn,
    });

    const rows = buildTimeline(state, t);
    const assistantRows = rows.filter((row) => row.type === "assistant");
    expect(assistantRows).toHaveLength(1);
    expect(assistantRows[0]).toMatchObject({
      type: "assistant",
      streaming: false,
      item: { id: "a1", text: "Completed primary answer before tools" },
    });

    const workRows = rows.filter((row) => row.type === "work");
    expect(workRows).toHaveLength(1);
    expect(
      workRows[0]?.type === "work" ? workRows[0].entries.map((entry) => entry.id) : [],
    ).toEqual(["tool-1", "tool-2"]);
    expect(finalAssistantText(state, turn)).toBe("Completed primary answer before tools");
  });
});

describe("image attachment recovery", () => {
  it("retries a failed image after reconnect and exposes a manual retry button", () => {
    useConnectionStore.setState({ socket: "open", connectionPeriod: 0, disconnected: false });
    renderWithClient(
      <UserMessage
        item={{
          id: "u-img-1",
          kind: "user_message",
          status: "completed",
          input: {
            text: "",
            attachments: [
              {
                type: "image",
                mediaType: "image/png",
                name: "shot.png",
                source: { type: "artifact", artifactId: "art-1" },
              },
            ],
          },
        }}
      />,
    );

    const img = screen.getByRole("img", { name: "shot.png" });
    fireEvent.error(img);
    expect(screen.getByTestId("attachment-load-failed")).toBeTruthy();

    fireEvent.click(screen.getByTestId("attachment-retry-button"));
    const retried = screen.getByRole("img", { name: "shot.png" });
    fireEvent.error(retried);
    expect(screen.getByTestId("attachment-load-failed")).toBeTruthy();

    act(() => {
      useConnectionStore.getState().setSocket("closed");
      useConnectionStore.getState().markDisconnected(Date.now());
    });
    expect((screen.getByTestId("attachment-retry-button") as HTMLButtonElement).disabled).toBe(
      true,
    );

    act(() => {
      useConnectionStore.getState().markHealthy(Date.now());
      useConnectionStore.getState().setSocket("open");
    });
    expect(screen.getByRole("img", { name: "shot.png" })).toBeTruthy();
    expect(screen.queryByTestId("attachment-load-failed")).toBeNull();
  });

  it("keeps a recovered image visible across a later disconnect once onLoad clears the failure", () => {
    useConnectionStore.setState({ socket: "open", connectionPeriod: 0, disconnected: false });
    renderWithClient(
      <UserMessage
        item={{
          id: "u-img-2",
          kind: "user_message",
          status: "completed",
          input: {
            text: "",
            attachments: [
              {
                type: "image",
                mediaType: "image/png",
                name: "loaded.png",
                source: { type: "artifact", artifactId: "art-2" },
              },
            ],
          },
        }}
      />,
    );

    fireEvent.error(screen.getByRole("img", { name: "loaded.png" }));
    expect(screen.getByTestId("attachment-load-failed")).toBeTruthy();

    act(() => {
      useConnectionStore.getState().setSocket("closed");
      useConnectionStore.getState().markDisconnected(Date.now());
    });
    act(() => {
      useConnectionStore.getState().markHealthy(Date.now());
      useConnectionStore.getState().setSocket("open");
    });

    fireEvent.load(screen.getByRole("img", { name: "loaded.png" }));

    act(() => {
      useConnectionStore.getState().setSocket("closed");
      useConnectionStore.getState().markDisconnected(Date.now());
    });
    expect(screen.getByRole("img", { name: "loaded.png" })).toBeTruthy();
    expect(screen.queryByTestId("attachment-load-failed")).toBeNull();
  });

  it("reloads an image that failed after the socket already closed without looping while connected", () => {
    useConnectionStore.setState({ socket: "open", connectionPeriod: 0, disconnected: false });
    renderWithClient(
      <UserMessage
        item={{
          id: "u-img-3",
          kind: "user_message",
          status: "completed",
          input: {
            text: "",
            attachments: [
              {
                type: "image",
                mediaType: "image/png",
                name: "late-error.png",
                source: { type: "artifact", artifactId: "art-3" },
              },
            ],
          },
        }}
      />,
    );

    act(() => {
      useConnectionStore.getState().setSocket("closed");
    });
    fireEvent.error(screen.getByRole("img", { name: "late-error.png" }));
    expect(screen.getByTestId("attachment-load-failed")).toBeTruthy();

    act(() => {
      useConnectionStore.getState().setSocket("open");
    });
    const reloaded = screen.getByRole("img", { name: "late-error.png" });
    expect(screen.queryByTestId("attachment-load-failed")).toBeNull();

    fireEvent.error(reloaded);
    expect(screen.getByTestId("attachment-load-failed")).toBeTruthy();
  });
});

describe("side chat delivery (#3296)", () => {
  it("names the side chat instead of the raw header the server writes", () => {
    renderWithClient(
      <UserMessage
        item={{
          id: "u-side",
          kind: "user_message",
          status: "completed",
          input: { text: "[From side chat 1a2b3c4d]\n\nShip the second plan.", attachments: [] },
          sideChatDelivery: { sessionId: "1a2b3c4d-side", title: "Plan talk", turnId: null },
        }}
      />,
    );
    expect(screen.getByTestId("side-chat-delivery").textContent).toContain("Plan talk");
    expect(screen.getByText("Ship the second plan.")).toBeTruthy();
    expect(screen.queryByText(/From side chat/)).toBeNull();
  });
});
