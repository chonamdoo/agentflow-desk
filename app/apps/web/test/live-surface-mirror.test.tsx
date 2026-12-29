import {
  LIVE_SURFACE_FRAME_HEADER_LEN,
  type LiveSurfaceSummary,
  type LiveSurfaceTicketResponse,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { StrictMode } from "react";
import { describe, expect, it, vi } from "vitest";
import {
  formatLiveSurfaceChipText,
  LiveSurfaceChip,
  LiveSurfaceMirrorHost,
  LiveSurfaceMirrorPanel,
  LiveSurfaceSessionBody,
  LiveSurfaceSessionEntry,
  mapClientPointToImage,
} from "@/components/live-surface/live-surface-mirror";
import { ResizeHandle } from "@/components/shell/resize-handle";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import * as liveSurfaceApi from "@/lib/live-surface-api";
import {
  buildLiveSurfaceWsUrl,
  LiveSurfaceApiError,
  liveSurfacesQueryKey,
} from "@/lib/live-surface-api";
import { LiveSurfaceConnection, type LiveSurfaceSocketLike } from "@/lib/live-surface-ws";
import { snapshotKey } from "@/lib/queries";
import { resolveResponsiveSnapshot, stepResponsiveShellFold } from "@/lib/responsive-tier";
import { useComposerStore } from "@/stores/composer";
import { useLayoutStore } from "@/stores/layout";
import {
  canFitThreePaneWithMirrorCollapsed,
  resolveLiveMirrorPanelLayout,
  resolveWorkspacePaneLayout,
  useLiveSurfaceStore,
} from "@/stores/live-surface";

function makeSurface(overrides: Partial<LiveSurfaceSummary> = {}): LiveSurfaceSummary {
  return {
    surfaceId: "surf-and-1",
    sessionId: "sess-1",
    kind: "android",
    state: "live",
    displayName: "Pixel 10",
    subtitle: "Android emulator",
    actions: {
      tap: true,
      swipe: true,
      unicodeText: false,
      home: true,
      back: true,
      enter: true,
    },
    controlEpoch: 2,
    controlOwner: "agent",
    controlOwnerLabel: "Agent",
    canControl: true,
    geometry: { width: 1080, height: 2400, rotationDeg: 0 },
    lastFrameAt: "2026-12-26T14:52:00Z",
    activeViewers: 1,
    generation: 1,
    ...overrides,
  };
}

function makeFakeFrameBytes(generation: number, frameSeq: number): ArrayBuffer {
  const bytes = new Uint8Array(LIVE_SURFACE_FRAME_HEADER_LEN + 3);
  const view = new DataView(bytes.buffer);
  bytes.set([0x41, 0x46, 0x4c, 0x53, 1, 1], 0);
  view.setUint16(6, 0, false);
  view.setBigUint64(8, BigInt(generation), false);
  view.setBigUint64(16, BigInt(frameSeq), false);
  view.setBigUint64(24, BigInt(1798296720000), false);
  view.setUint16(32, 1080, false);
  view.setUint16(34, 2400, false);
  bytes.set([0xff, 0xd8, 0xff], LIVE_SURFACE_FRAME_HEADER_LEN);
  return bytes.buffer;
}

function makeMockSocket() {
  const sent: string[] = [];
  const socket: LiveSurfaceSocketLike & {
    triggerOpen: () => void;
    triggerMessage: (data: unknown) => void;
    triggerClose: () => void;
  } = {
    binaryType: "blob",
    readyState: 0,
    onopen: null,
    onmessage: null,
    onerror: null,
    onclose: null,
    send: (data: string) => {
      sent.push(data);
    },
    close: () => {
      (socket as { readyState: number }).readyState = 3;
    },
    triggerOpen: () => {
      (socket as { readyState: number }).readyState = 1;
      socket.onopen?.(new Event("open"));
    },
    triggerMessage: (data: unknown) => {
      socket.onmessage?.({ data } as MessageEvent);
    },
    triggerClose: () => {
      (socket as { readyState: number }).readyState = 3;
      socket.onclose?.(new CloseEvent("close"));
    },
  };
  return { socket, sent };
}

describe("LiveSurfaceConnection", () => {
  it("handles ticket, AFLS binary frame decoding, frame.ack, blob revocation, control fencing, and IME guard", async () => {
    const ticket: LiveSurfaceTicketResponse = {
      surfaceId: "surf-and-1",
      ticket: "lst_test_1",
      wsPath: "/ws/live-surface?surfaceId=surf-and-1",
      expiresAt: "2026-12-26T15:00:00Z",
      ttlSecs: 30,
      ticketScope: "live_surface",
      canControl: true,
    };
    const { socket, sent } = makeMockSocket();
    let urlCounter = 0;
    const revoked: string[] = [];
    const conn = new LiveSurfaceConnection({
      issueTicket: vi.fn(async () => ticket),
      createSocket: () => socket,
      createObjectUrl: () => `blob:frame-${++urlCounter}`,
      revokeObjectUrl: (url) => {
        revoked.push(url);
      },
      wsOrigin: "http://127.0.0.1:4318",
    });

    await conn.open("surf-and-1", "expanded", 15);
    socket.triggerOpen();
    expect(sent.map((raw) => JSON.parse(raw).type)).toEqual(["hello", "watch"]);

    socket.triggerMessage(
      JSON.stringify({
        type: "ready",
        surfaceId: "surf-and-1",
        kind: "android",
        state: "live",
        generation: 1,
        controlEpoch: 2,
        controlOwner: "user",
        canControl: true,
        actions: makeSurface().actions,
        maxInFlightFrames: 1,
        geometry: { width: 1080, height: 2400, rotationDeg: 0 },
      }),
    );

    expect(conn.getSnapshot().holdsLocalControlLease).toBe(false);
    expect(conn.sendTap({ x: 0.5, y: 0.5 })).toBe(false);
    expect(conn.claimControl()).toBe(true);

    socket.triggerMessage(
      JSON.stringify({
        type: "control.changed",
        surfaceId: "surf-and-1",
        controlEpoch: 3,
        controlOwner: "user",
        canControl: true,
        previousEpoch: 2,
      }),
    );
    expect(conn.getSnapshot().holdsLocalControlLease).toBe(true);
    expect(conn.sendTap({ x: 1.5, y: -0.2 })).toBe(false);
    expect(conn.sendTap({ x: 0.5, y: 0.4 })).toBe(true);
    const tapMsg = JSON.parse(sent.at(-1) ?? "{}");
    expect(tapMsg.controlEpoch).toBe(3);
    expect(tapMsg.action).toEqual({ kind: "tap", point: { x: 0.5, y: 0.4 } });

    expect(conn.sendText("한", true)).toBeNull();
    const sentTextId = conn.sendText("오늘의 운동", false);
    expect(sentTextId).toBeTruthy();
    expect(JSON.parse(sent.at(-1) ?? "{}").action).toEqual({
      kind: "text",
      text: "오늘의 운동",
      composing: false,
    });
    socket.triggerMessage(
      JSON.stringify({
        type: "input.ack",
        inputId: sentTextId,
        controlEpoch: 3,
        accepted: true,
      }),
    );
    expect(conn.getSnapshot().lastTextAck).toEqual({
      inputId: sentTextId,
      accepted: true,
      message: null,
    });

    socket.triggerMessage(makeFakeFrameBytes(1, 1));
    expect(conn.getSnapshot().frameUrl).toBe("blob:frame-1");
    expect(conn.getSnapshot().lastFrameAt).toBeTruthy();
    expect(sent.filter((raw) => JSON.parse(raw).type === "frame.ack")).toHaveLength(0);

    socket.triggerMessage(makeFakeFrameBytes(1, 2));
    socket.triggerMessage(makeFakeFrameBytes(1, 3));
    expect(conn.getSnapshot().frameUrl).toBe("blob:frame-1");

    expect(conn.ackFrame(1, 1)).toBe(true);
    expect(JSON.parse(sent.at(-1) ?? "{}")).toEqual({
      type: "frame.ack",
      generation: 1,
      frameSeq: 1,
      droppedSinceLast: 1,
    });
    expect(conn.getSnapshot().frameUrl).toBe("blob:frame-2");
    expect(conn.getSnapshot().frameHeader?.frameSeq).toBe(3);
    expect(revoked).toContain("blob:frame-1");

    expect(conn.ackFrame(1, 3)).toBe(true);
    expect(JSON.parse(sent.at(-1) ?? "{}")).toEqual({
      type: "frame.ack",
      generation: 1,
      frameSeq: 3,
    });

    socket.triggerMessage(
      JSON.stringify({
        type: "error",
        code: "stale_control_epoch",
        message: "stale",
        retryable: false,
        controlEpoch: 7,
      }),
    );
    expect(conn.getSnapshot().lastErrorCode).toBe("stale_control_epoch");
    expect(conn.getSnapshot().controlEpoch).toBe(7);
    expect(conn.getSnapshot().holdsLocalControlLease).toBe(false);

    socket.triggerMessage(
      JSON.stringify({
        type: "state",
        surfaceId: "surf-and-1",
        state: "paused",
        generation: 1,
        reasonCode: "sensitive_screen_redacted",
        message: "Sensitive screen paused.",
      }),
    );
    expect(conn.getSnapshot().frameUrl).toBeNull();
    expect(revoked).toContain("blob:frame-2");
    expect(conn.sendKey("home")).toBe(false);

    const onVisibilityVisible = vi.fn();
    conn.setCallbacks({ onVisibilityVisible });
    const unsub = conn.subscribe(() => {});
    Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
    expect(JSON.parse(sent.at(-1) ?? "{}").type).toBe("pause");
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
    expect(onVisibilityVisible).toHaveBeenCalledTimes(1);

    unsub();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(socket.readyState).toBe(3);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(onVisibilityVisible).toHaveBeenCalledTimes(1);
  });

  it("stops immediately without retrying on terminal ticket HTTP 404 or 403", async () => {
    vi.useFakeTimers();
    try {
      const onTerminalSurface = vi.fn();
      const issueTicket = vi.fn(async () => {
        throw new LiveSurfaceApiError(404, "not_found", "Surface removed");
      });
      const conn = new LiveSurfaceConnection({
        issueTicket,
        createSocket: () => makeMockSocket().socket,
        onTerminalSurface,
        reconnectDelayMs: 50,
        maxReconnectAttempts: 3,
      });

      await conn.open("surf-gone");
      expect(conn.getSnapshot().state).toBe("ended");
      expect(conn.getSnapshot().frameUrl).toBeNull();
      expect(onTerminalSurface).toHaveBeenCalledWith("surf-gone", 404);
      await vi.advanceTimersByTimeAsync(1000);
      expect(issueTicket).toHaveBeenCalledTimes(1);
      conn.close();
    } finally {
      vi.useRealTimers();
    }
  });

  it("retries with backoff on unexpected close and stops cleanly at max attempts", async () => {
    vi.useFakeTimers();
    try {
      const ticket: LiveSurfaceTicketResponse = {
        surfaceId: "surf-and-1",
        ticket: "lst_retry",
        wsPath: "/ws/live-surface?surfaceId=surf-and-1",
        expiresAt: "2026-12-26T15:00:00Z",
        ttlSecs: 30,
        ticketScope: "live_surface",
        canControl: true,
      };
      const sockets: Array<ReturnType<typeof makeMockSocket>["socket"]> = [];
      const issueTicket = vi.fn(async () => ticket);
      const conn = new LiveSurfaceConnection({
        issueTicket,
        createSocket: () => {
          const { socket } = makeMockSocket();
          sockets.push(socket);
          return socket;
        },
        wsOrigin: "http://127.0.0.1:4318",
        reconnectDelayMs: 50,
        maxReconnectAttempts: 2,
      });

      await conn.open("surf-and-1");
      sockets[0]?.triggerOpen();
      sockets[0]?.triggerClose();
      expect(conn.getSnapshot().state).toBe("reconnecting");

      await vi.advanceTimersByTimeAsync(50);
      expect(issueTicket).toHaveBeenCalledTimes(2);
      sockets[1]?.triggerClose();
      expect(conn.getSnapshot().state).toBe("reconnecting");

      await vi.advanceTimersByTimeAsync(100);
      expect(issueTicket).toHaveBeenCalledTimes(3);
      sockets[2]?.triggerClose();
      expect(conn.getSnapshot().state).toBe("error");
      expect(conn.getSnapshot().lastErrorCode).toBe("reconnect_exhausted");
      conn.close();
    } finally {
      vi.useRealTimers();
    }
  });

  it("handles error text ack, control_not_held, lag resync lease retention, action gating, blocked reasons, and viewer-local resume", async () => {
    const ticket: LiveSurfaceTicketResponse = {
      surfaceId: "surf-and-1",
      ticket: "lst_guard",
      wsPath: "/ws/live-surface",
      expiresAt: "2026-12-26T15:00:00Z",
      ttlSecs: 30,
      ticketScope: "live_surface",
      canControl: true,
    };
    expect(buildLiveSurfaceWsUrl(ticket, "http://127.0.0.1:4318/")).toBe(
      "ws://127.0.0.1:4318/ws/live-surface?surfaceId=surf-and-1&ticket=lst_guard",
    );
    expect(
      buildLiveSurfaceWsUrl(
        { ...ticket, wsPath: "/ws/live-surface?surfaceId=explicit-id" },
        "https://desk.example",
      ),
    ).toBe("wss://desk.example/ws/live-surface?surfaceId=explicit-id&ticket=lst_guard");

    const { socket, sent } = makeMockSocket();
    const conn = new LiveSurfaceConnection({
      issueTicket: vi.fn(async () => ticket),
      createSocket: () => socket,
      createObjectUrl: () => "blob:guard-1",
      revokeObjectUrl: () => {},
      wsOrigin: "http://127.0.0.1:4318",
    });
    const unsub = conn.subscribe(() => {});
    await conn.open("surf-and-1", "expanded", 15);
    socket.triggerOpen();
    socket.triggerMessage(
      JSON.stringify({
        type: "ready",
        surfaceId: "surf-and-1",
        kind: "android",
        state: "live",
        generation: 1,
        controlEpoch: 4,
        controlOwner: "agent",
        canControl: true,
        actions: {
          tap: false,
          swipe: false,
          unicodeText: true,
          home: true,
          back: true,
          enter: true,
        },
        maxInFlightFrames: 1,
      }),
    );

    expect(conn.claimControl()).toBe(true);
    socket.triggerMessage(
      JSON.stringify({
        type: "control.changed",
        surfaceId: "surf-and-1",
        controlEpoch: 5,
        controlOwner: "user",
        canControl: true,
        previousEpoch: 4,
      }),
    );
    expect(conn.getSnapshot().holdsLocalControlLease).toBe(true);
    expect(conn.sendTap({ x: 0.5, y: 0.5 })).toBe(false);
    expect(conn.sendSwipe({ x: 0.2, y: 0.8 }, { x: 0.2, y: 0.2 })).toBe(false);

    socket.triggerMessage(
      JSON.stringify({
        type: "control.changed",
        surfaceId: "surf-and-1",
        controlEpoch: 5,
        controlOwner: "user",
        canControl: true,
      }),
    );
    expect(conn.getSnapshot().holdsLocalControlLease).toBe(true);

    const txtId = conn.sendText("거부 테스트", false);
    expect(txtId).toBeTruthy();
    socket.triggerMessage(
      JSON.stringify({
        type: "error",
        code: "input_rejected",
        message: "텍스트 거절",
        inputId: txtId,
      }),
    );
    expect(conn.getSnapshot().lastTextAck).toEqual({
      inputId: txtId,
      accepted: false,
      message: "텍스트 거절",
    });

    socket.triggerMessage(
      JSON.stringify({
        type: "error",
        code: "control_not_held",
        message: "제어권 없음",
      }),
    );
    expect(conn.getSnapshot().holdsLocalControlLease).toBe(false);

    Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
    expect(JSON.parse(sent.at(-1) ?? "{}").type).toBe("pause");
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
    expect(JSON.parse(sent.at(-1) ?? "{}").type).toBe("resume");

    socket.triggerMessage(makeFakeFrameBytes(1, 1));
    expect(conn.getSnapshot().frameUrl).toBe("blob:guard-1");
    socket.triggerMessage(
      JSON.stringify({
        type: "state",
        surfaceId: "surf-and-1",
        state: "paused",
        generation: 1,
        reasonCode: "device_locked",
      }),
    );
    expect(conn.getSnapshot().frameUrl).toBeNull();

    Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
    const sentAfterHide = sent.length;
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
    expect(sent.slice(sentAfterHide).map((raw) => JSON.parse(raw).type)).not.toContain("resume");

    socket.triggerMessage(
      JSON.stringify({
        type: "state",
        surfaceId: "surf-and-1",
        state: "live",
        generation: 1,
      }),
    );
    expect(JSON.parse(sent.at(-1) ?? "{}").type).toBe("resume");

    socket.triggerMessage(makeFakeFrameBytes(1, 2));
    expect(conn.getSnapshot().frameUrl).toBe("blob:guard-1");
    socket.triggerMessage(
      JSON.stringify({
        type: "error",
        code: "device_locked",
        message:
          "Locked at ws://127.0.0.1:4318/ws/live-surface?surfaceId=surf-and-1&ticket=secret_tok",
      }),
    );
    expect(conn.getSnapshot().reasonCode).toBe("device_locked");
    expect(conn.getSnapshot().frameUrl).toBeNull();
    expect(conn.getSnapshot().lastErrorMessage).not.toContain("secret_tok");
    expect(conn.getSnapshot().lastErrorMessage).toContain("ticket=[redacted]");

    unsub();
  });

  it("redacts ticket query values from ticket and socket construction errors", async () => {
    const connTicketErr = new LiveSurfaceConnection({
      issueTicket: vi.fn(async () => {
        throw new Error("failed for ws://127.0.0.1:4318/ws/live-surface?ticket=tok_123&x=1");
      }),
    });
    await connTicketErr.open("surf-err");
    expect(connTicketErr.getSnapshot().lastErrorMessage).not.toContain("tok_123");
    expect(connTicketErr.getSnapshot().lastErrorMessage).toContain("ticket=[redacted]");

    const connSocketErr = new LiveSurfaceConnection({
      issueTicket: vi.fn(async () => ({
        surfaceId: "surf-err",
        ticket: "tok_456",
        wsPath: "/ws/live-surface",
        expiresAt: "2026-12-26T15:00:00Z",
        ttlSecs: 30,
        ticketScope: "live_surface" as const,
        canControl: true,
      })),
      createSocket: (url) => {
        throw new Error(`cannot connect ${url}`);
      },
      wsOrigin: "http://127.0.0.1:4318",
    });
    await connSocketErr.open("surf-err");
    expect(connSocketErr.getSnapshot().lastErrorCode).toBe("socket_open_failed");
    expect(connSocketErr.getSnapshot().lastErrorMessage).not.toContain("tok_456");
    expect(connSocketErr.getSnapshot().lastErrorMessage).toContain("ticket=[redacted]");
  });
});

describe("LiveSurfaceChip and LiveSurfaceMirrorPanel", () => {
  it("formats chip labels according to mirror.js conventions", () => {
    const android = makeSurface();
    const ios = makeSurface({ surfaceId: "surf-ios-1", kind: "ios", displayName: "iPhone 17" });
    expect(formatLiveSurfaceChipText([android], android)).toBe("실행 화면 열림 · Pixel 10");
    expect(formatLiveSurfaceChipText([android, ios], android)).toBe("실행 화면 2개 열림");
    expect(
      formatLiveSurfaceChipText([{ ...android, state: "reconnecting" }], {
        ...android,
        state: "reconnecting",
      }),
    ).toBe("다시 연결하는 중 · Pixel 10");
    expect(
      formatLiveSurfaceChipText([{ ...android, state: "error" }], {
        ...android,
        state: "error",
      }),
    ).toBe("실행 화면 끊김 · Pixel 10");
  });

  it("respects server actions, local lease vs other device, input.ack, device_locked, and HH:mm:ss time", () => {
    const onOpen = vi.fn();
    const onKey = vi.fn();
    const onCapture = vi.fn();
    const onFrameRendered = vi.fn();
    const onSendText = vi.fn(() => "inp-txt-1");
    const android = makeSurface({ controlOwner: "user" });
    const ios = makeSurface({
      surfaceId: "surf-ios-1",
      kind: "ios",
      displayName: "iPhone 17",
      controlOwner: "user",
      actions: {
        tap: true,
        swipe: true,
        unicodeText: true,
        home: false,
        back: true,
        enter: true,
      },
    });
    const lastFrameAt = "2026-12-26T14:52:09Z";

    const { rerender } = render(
      <>
        <LiveSurfaceChip surfaces={[android]} activeSurface={android} onOpen={onOpen} />
        <LiveSurfaceMirrorPanel
          mode="docked"
          surfaces={[android, ios]}
          activeSurface={android}
          snapshot={{
            surfaceId: android.surfaceId,
            kind: "android",
            state: "live",
            generation: 1,
            controlEpoch: 2,
            controlOwner: "user",
            controlOwnerLabel: "Other Phone",
            canControl: true,
            holdsLocalControlLease: false,
            actions: android.actions,
            geometry: android.geometry ?? null,
            frameUrl: "blob:frame-preview",
            frameHeader: {
              version: 1,
              codec: "jpeg",
              rotationDeg: 0,
              generation: 1,
              frameSeq: 7,
              timestampMs: 1798296720000,
              width: 1080,
              height: 2400,
            },
            lastFrameAt,
            reasonCode: null,
            message: null,
            lastErrorCode: null,
            lastErrorMessage: null,
            lastTextAck: null,
            connected: true,
          }}
          readOnly={false}
          onClose={() => {}}
          onSelectSurface={() => {}}
          onClaimControl={() => {}}
          onReleaseControl={() => {}}
          onTap={() => {}}
          onSwipe={() => {}}
          onScroll={() => {}}
          onKey={onKey}
          onSendText={onSendText}
          onReconnect={() => {}}
          onCapture={onCapture}
          onFrameRendered={onFrameRendered}
        />
      </>,
    );

    expect(screen.getByTestId("live-surface-control-owner").textContent).toBe(
      "다른 기기에서 다루는 중",
    );
    expect((screen.getByTestId("live-surface-key-home") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("live-surface-key-back") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByTestId("live-surface-text-toggle")).toBeNull();
    fireEvent.load(screen.getByAltText("Pixel 10 live frame"));
    expect(onFrameRendered).toHaveBeenCalledWith(1, 7);
    fireEvent.click(screen.getByTestId("live-surface-capture"));
    expect(onCapture).toHaveBeenCalledWith("blob:frame-preview");
    fireEvent.click(screen.getByTestId("live-surface-more"));
    expect(screen.getByTestId("live-surface-control-toggle").textContent).toBe("넘겨받기");
    expect(screen.getByTestId("live-surface-last-frame-at").textContent).toMatch(
      /^\d{2}:\d{2}:\d{2}$/,
    );
    fireEvent.keyDown(screen.getByTestId("live-surface-panel"), { key: "Escape" });

    rerender(
      <>
        <LiveSurfaceChip surfaces={[android]} activeSurface={android} onOpen={onOpen} />
        <LiveSurfaceMirrorPanel
          mode="docked"
          surfaces={[android, ios]}
          activeSurface={ios}
          snapshot={{
            surfaceId: ios.surfaceId,
            kind: "ios",
            state: "live",
            generation: 1,
            controlEpoch: 2,
            controlOwner: "user",
            controlOwnerLabel: "You",
            canControl: true,
            holdsLocalControlLease: true,
            actions: ios.actions,
            geometry: ios.geometry ?? null,
            frameUrl: null,
            frameHeader: null,
            lastFrameAt: null,
            reasonCode: null,
            message: null,
            lastErrorCode: null,
            lastErrorMessage: null,
            lastTextAck: null,
            connected: true,
          }}
          readOnly={false}
          onClose={() => {}}
          onSelectSurface={() => {}}
          onClaimControl={() => {}}
          onReleaseControl={() => {}}
          onTap={() => {}}
          onSwipe={() => {}}
          onScroll={() => {}}
          onKey={onKey}
          onSendText={onSendText}
          onReconnect={() => {}}
          onCapture={onCapture}
          onFrameRendered={onFrameRendered}
        />
      </>,
    );

    expect(screen.getByTestId("live-surface-control-owner").textContent).toBe("내가 다루는 중");
    expect(screen.queryByTestId("live-surface-key-home")).toBeNull();
    expect(screen.queryByTestId("live-surface-key-back")).toBeNull();
    fireEvent.click(screen.getByTestId("live-surface-chip"));
    expect(onOpen).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("live-surface-text-toggle"));
    const input = screen.getByTestId("live-surface-text-input") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "안녕하세요" } });
    fireEvent.submit(screen.getByTestId("live-surface-text-bar"));
    expect(onSendText).toHaveBeenCalledWith("안녕하세요", false);
    expect(input.value).toBe("안녕하세요");

    rerender(
      <>
        <LiveSurfaceChip surfaces={[android]} activeSurface={android} onOpen={onOpen} />
        <LiveSurfaceMirrorPanel
          mode="docked"
          surfaces={[android, ios]}
          activeSurface={ios}
          snapshot={{
            surfaceId: ios.surfaceId,
            kind: "ios",
            state: "live",
            generation: 1,
            controlEpoch: 2,
            controlOwner: "user",
            controlOwnerLabel: "You",
            canControl: true,
            holdsLocalControlLease: true,
            actions: ios.actions,
            geometry: ios.geometry ?? null,
            frameUrl: null,
            frameHeader: null,
            lastFrameAt: null,
            reasonCode: null,
            message: null,
            lastErrorCode: "input_rejected",
            lastErrorMessage: "입력이 거부됐어요",
            lastTextAck: { inputId: "inp-txt-1", accepted: false, message: "입력이 거부됐어요" },
            connected: true,
          }}
          readOnly={false}
          onClose={() => {}}
          onSelectSurface={() => {}}
          onClaimControl={() => {}}
          onReleaseControl={() => {}}
          onTap={() => {}}
          onSwipe={() => {}}
          onScroll={() => {}}
          onKey={onKey}
          onSendText={onSendText}
          onReconnect={() => {}}
        />
      </>,
    );

    expect((screen.getByTestId("live-surface-text-input") as HTMLInputElement).value).toBe(
      "안녕하세요",
    );
    expect(screen.getByTestId("live-surface-text-status").textContent).toBe("입력이 거부됐어요");

    rerender(
      <>
        <LiveSurfaceChip surfaces={[android]} activeSurface={android} onOpen={onOpen} />
        <LiveSurfaceMirrorPanel
          mode="docked"
          surfaces={[android, ios]}
          activeSurface={ios}
          snapshot={{
            surfaceId: ios.surfaceId,
            kind: "ios",
            state: "paused",
            generation: 1,
            controlEpoch: 2,
            controlOwner: "user",
            controlOwnerLabel: "You",
            canControl: true,
            holdsLocalControlLease: false,
            actions: ios.actions,
            geometry: ios.geometry ?? null,
            frameUrl: "blob:stale-frame",
            frameHeader: null,
            lastFrameAt: null,
            reasonCode: "sensitive_screen_redacted",
            message: "Paused",
            lastErrorCode: null,
            lastErrorMessage: null,
            lastTextAck: null,
            connected: true,
          }}
          readOnly
          onClose={() => {}}
          onSelectSurface={() => {}}
          onClaimControl={() => {}}
          onReleaseControl={() => {}}
          onTap={() => {}}
          onSwipe={() => {}}
          onScroll={() => {}}
          onKey={onKey}
          onSendText={onSendText}
          onReconnect={() => {}}
          onCapture={onCapture}
        />
      </>,
    );

    expect(screen.queryByTestId("live-surface-key-home")).toBeNull();
    expect(screen.queryByTestId("live-surface-key-back")).toBeNull();
    expect(screen.queryByTestId("live-surface-capture")).toBeNull();
    expect(screen.getByTestId("live-surface-sensitive-notice")).toBeTruthy();
    expect(screen.queryByTestId("live-surface-readonly-notice")).toBeNull();
    fireEvent.click(screen.getByTestId("live-surface-more"));
    expect(screen.queryByTestId("live-surface-control-toggle")).toBeNull();

    rerender(
      <>
        <LiveSurfaceChip surfaces={[android]} activeSurface={android} onOpen={onOpen} />
        <LiveSurfaceMirrorPanel
          mode="docked"
          surfaces={[android, ios]}
          activeSurface={ios}
          snapshot={{
            surfaceId: ios.surfaceId,
            kind: "ios",
            state: "paused",
            generation: 1,
            controlEpoch: 2,
            controlOwner: "none",
            controlOwnerLabel: null,
            canControl: true,
            holdsLocalControlLease: false,
            actions: ios.actions,
            geometry: ios.geometry ?? null,
            frameUrl: null,
            frameHeader: null,
            lastFrameAt: null,
            reasonCode: "device_locked",
            message: "Locked",
            lastErrorCode: null,
            lastErrorMessage: null,
            lastTextAck: null,
            connected: true,
          }}
          readOnly={false}
          onClose={() => {}}
          onSelectSurface={() => {}}
          onClaimControl={() => {}}
          onReleaseControl={() => {}}
          onTap={() => {}}
          onSwipe={() => {}}
          onScroll={() => {}}
          onKey={onKey}
          onSendText={onSendText}
          onReconnect={() => {}}
        />
      </>,
    );

    expect(screen.getByTestId("live-surface-device-locked-notice")).toBeTruthy();
    expect(screen.queryByTestId("live-surface-control-toggle")).toBeNull();
  });

  it("maps object-contain coordinates excluding letterbox margins and resets text state on disconnect, switch, and close", () => {
    const fakeEl = {
      getBoundingClientRect: () => ({
        left: 100,
        top: 50,
        width: 400,
        height: 400,
      }),
    } as unknown as HTMLElement;
    expect(mapClientPointToImage(fakeEl, 120, 250, 100, 200)).toBeNull();
    expect(mapClientPointToImage(fakeEl, 480, 250, 100, 200)).toBeNull();
    expect(mapClientPointToImage(fakeEl, 300, 250, 100, 200)).toEqual({ x: 0.5, y: 0.5 });

    expect(mapClientPointToImage(fakeEl, 300, 100, 100, 200, true)).toBeNull();
    expect(mapClientPointToImage(fakeEl, 300, 400, 100, 200, true)).toBeNull();
    expect(mapClientPointToImage(fakeEl, 100, 150, 100, 200, true)).toEqual({ x: 0, y: 1 });
    expect(mapClientPointToImage(fakeEl, 500, 150, 100, 200, true)).toEqual({ x: 0, y: 0 });
    expect(mapClientPointToImage(fakeEl, 500, 350, 100, 200, true)).toEqual({ x: 1, y: 0 });
    expect(mapClientPointToImage(fakeEl, 100, 350, 100, 200, true)).toEqual({ x: 1, y: 1 });
    expect(mapClientPointToImage(fakeEl, 300, 250, 100, 200, true)).toEqual({ x: 0.5, y: 0.5 });

    const onScroll = vi.fn();
    const onSendText = vi.fn(() => "inp-pending-1");
    const android = makeSurface({
      controlOwner: "user",
      actions: {
        tap: true,
        swipe: true,
        unicodeText: true,
        home: true,
        back: true,
        enter: true,
      },
    });
    const ios = makeSurface({
      surfaceId: "surf-ios-2",
      kind: "ios",
      displayName: "iPhone 17",
      controlOwner: "user",
      actions: android.actions,
    });
    const liveSnapshot = {
      surfaceId: android.surfaceId,
      kind: "android" as const,
      state: "live" as const,
      generation: 1,
      controlEpoch: 2,
      controlOwner: "user" as const,
      controlOwnerLabel: "You",
      canControl: true,
      holdsLocalControlLease: true,
      actions: android.actions,
      geometry: android.geometry ?? null,
      frameUrl: null,
      frameHeader: null,
      lastFrameAt: null,
      reasonCode: null,
      message: null,
      lastErrorCode: null,
      lastErrorMessage: null,
      lastTextAck: null,
      connected: true,
    };

    const { rerender } = render(
      <LiveSurfaceMirrorPanel
        mode="docked"
        surfaces={[android, ios]}
        activeSurface={android}
        snapshot={liveSnapshot}
        readOnly={false}
        onClose={() => {}}
        onSelectSurface={() => {}}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={onScroll}
        onKey={() => {}}
        onSendText={onSendText}
        onReconnect={() => {}}
      />,
    );

    const canvas = screen.getByTestId("live-surface-canvas");
    vi.spyOn(canvas, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      right: 240,
      bottom: 240,
      width: 240,
      height: 240,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });
    fireEvent.wheel(canvas, { clientX: 120, clientY: 120, deltaX: 12, deltaY: 34 });
    expect(onScroll).toHaveBeenLastCalledWith({ x: 0.5, y: 0.5 }, 12, 34);

    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-rotate"));
    fireEvent.wheel(canvas, { clientX: 120, clientY: 120, deltaX: 12, deltaY: 34 });
    expect(onScroll).toHaveBeenLastCalledWith({ x: 0.5, y: 0.5 }, 34, -12);

    fireEvent.click(screen.getByTestId("live-surface-text-toggle"));
    const input = screen.getByTestId("live-surface-text-input") as HTMLInputElement;
    fireEvent.compositionStart(input);
    fireEvent.change(input, { target: { value: "임시 글" } });
    expect((screen.getByTestId("live-surface-text-send") as HTMLButtonElement).disabled).toBe(true);

    rerender(
      <LiveSurfaceMirrorPanel
        mode="docked"
        surfaces={[android, ios]}
        activeSurface={ios}
        snapshot={{ ...liveSnapshot, surfaceId: ios.surfaceId, kind: "ios" }}
        readOnly={false}
        onClose={() => {}}
        onSelectSurface={() => {}}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={() => {}}
        onKey={() => {}}
        onSendText={onSendText}
        onReconnect={() => {}}
      />,
    );
    expect(screen.queryByTestId("live-surface-text-bar")).toBeNull();

    fireEvent.click(screen.getByTestId("live-surface-text-toggle"));
    const iosInput = screen.getByTestId("live-surface-text-input") as HTMLInputElement;
    fireEvent.change(iosInput, { target: { value: "새 입력" } });
    expect((screen.getByTestId("live-surface-text-send") as HTMLButtonElement).disabled).toBe(
      false,
    );
    fireEvent.submit(screen.getByTestId("live-surface-text-bar"));
    expect(screen.getByTestId("live-surface-text-status").textContent).toBe("전송하는 중");

    rerender(
      <LiveSurfaceMirrorPanel
        mode="docked"
        surfaces={[android, ios]}
        activeSurface={ios}
        snapshot={{
          ...liveSnapshot,
          surfaceId: ios.surfaceId,
          kind: "ios",
          state: "reconnecting",
          connected: false,
        }}
        readOnly={false}
        onClose={() => {}}
        onSelectSurface={() => {}}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={() => {}}
        onKey={() => {}}
        onSendText={onSendText}
        onReconnect={() => {}}
      />,
    );
    expect(screen.queryByTestId("live-surface-text-status")).toBeNull();
  });

  it("closes the active connection and dialog when a refresh removes the selected surface", async () => {
    const android = makeSurface({ surfaceId: "surf-and-rm", displayName: "Pixel 10" });
    const ios = makeSurface({
      surfaceId: "surf-ios-keep",
      kind: "ios",
      displayName: "iPhone 17",
    });
    const { socket } = makeMockSocket();
    const closeSpy = vi.fn();
    const createConnection = () => {
      const conn = new LiveSurfaceConnection({
        issueTicket: vi.fn(async () => ({
          surfaceId: android.surfaceId,
          ticket: "lst_rm",
          wsPath: "/ws/live-surface",
          expiresAt: "2026-12-26T15:00:00Z",
          ttlSecs: 30,
          ticketScope: "live_surface" as const,
          canControl: true,
        })),
        createSocket: () => socket,
        wsOrigin: "http://127.0.0.1:4318",
      });
      const origClose = conn.close.bind(conn);
      conn.close = () => {
        closeSpy();
        origClose();
      };
      return conn;
    };

    const { rerender } = render(
      <LiveSurfaceSessionBody
        surfaces={[android, ios]}
        viewOnly={false}
        onRefreshSurfaces={() => {}}
        onTerminalSurface={() => {}}
        createConnection={createConnection}
      />,
    );

    fireEvent.click(screen.getByTestId("live-surface-chip"));
    expect(screen.getByTestId("live-surface-panel")).toBeTruthy();

    rerender(
      <LiveSurfaceSessionBody
        surfaces={[ios]}
        viewOnly={false}
        onRefreshSurfaces={() => {}}
        onTerminalSurface={() => {}}
        createConnection={createConnection}
      />,
    );

    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(closeSpy).toHaveBeenCalled();
    expect(screen.queryByTestId("live-surface-panel")).toBeNull();
    expect(screen.getByTestId("live-surface-chip").textContent).toContain("iPhone 17");
  });

  it("keeps the active connection alive across React StrictMode double-subscription", async () => {
    const android = makeSurface({ surfaceId: "surf-strict", displayName: "Pixel Strict" });
    const { socket } = makeMockSocket();
    const ticketControl: {
      resolve?: (
        value: Awaited<
          ReturnType<typeof import("../src/lib/live-surface-api").issueLiveSurfaceTicket>
        >,
      ) => void;
    } = {};
    const createSocket = vi.fn(() => socket);
    const createConnection = () =>
      new LiveSurfaceConnection({
        issueTicket: () =>
          new Promise((resolve) => {
            ticketControl.resolve = resolve;
          }),
        createSocket,
        wsOrigin: "http://127.0.0.1:4318",
      });

    const { unmount } = render(
      <StrictMode>
        <LiveSurfaceSessionBody
          surfaces={[android]}
          viewOnly={false}
          onRefreshSurfaces={() => {}}
          onTerminalSurface={() => {}}
          createConnection={createConnection}
        />
      </StrictMode>,
    );

    fireEvent.click(screen.getByTestId("live-surface-chip"));
    expect(screen.getByTestId("live-surface-panel")).toBeTruthy();

    await new Promise((resolve) => setTimeout(resolve, 10));
    ticketControl.resolve?.({
      surfaceId: android.surfaceId,
      ticket: "lst_strict",
      wsPath: "/ws/live-surface",
      expiresAt: "2026-12-26T15:00:00Z",
      ttlSecs: 30,
      ticketScope: "live_surface",
      canControl: true,
    });
    await new Promise((resolve) => setTimeout(resolve, 10));

    expect(createSocket).toHaveBeenCalledTimes(1);
    unmount();
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(socket.readyState).toBe(3);
  });

  it("renders nothing and does not call listLiveSurfaces when live.surface capability is missing or unavailable", async () => {
    const listSpy = vi.spyOn(liveSurfaceApi, "listLiveSurfaces");
    try {
      const emptyQueryClient = new QueryClient({
        defaultOptions: { queries: { retry: false } },
      });
      const first = render(
        <QueryClientProvider client={emptyQueryClient}>
          <LiveSurfaceSessionEntry sessionId="sess-cap-missing" />
        </QueryClientProvider>,
      );
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(screen.queryByTestId("live-surface-chip")).toBeNull();
      expect(listSpy).toHaveBeenCalledTimes(0);
      first.unmount();

      const client = createMockClient();
      const baseSnap = await client.getSnapshot();
      const unavailableQueryClient = new QueryClient({
        defaultOptions: { queries: { retry: false } },
      });
      unavailableQueryClient.setQueryData(snapshotKey, {
        ...baseSnap,
        capabilities: {
          schema: 1,
          items: {
            "live.surface": { state: "unavailable", reason: "disabled" },
          },
        },
      });
      render(
        <QueryClientProvider client={unavailableQueryClient}>
          <ClientProvider client={client}>
            <LiveSurfaceSessionEntry sessionId="sess-cap-off" />
          </ClientProvider>
        </QueryClientProvider>,
      );
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(screen.queryByTestId("live-surface-chip")).toBeNull();
      expect(listSpy).toHaveBeenCalledTimes(0);
    } finally {
      listSpy.mockRestore();
    }
  });

  it("releases control lease on close, suppresses duplicate disconnect notices, and guards Korean IME Enter", async () => {
    const { socket, sent } = makeMockSocket();
    const conn = new LiveSurfaceConnection({
      issueTicket: vi.fn(async () => ({
        surfaceId: "surf-rel",
        ticket: "lst_rel",
        wsPath: "/ws/live-surface",
        expiresAt: "2026-12-29T10:00:00Z",
        ttlSecs: 30,
        ticketScope: "live_surface" as const,
        canControl: true,
      })),
      createSocket: () => socket,
      wsOrigin: "http://127.0.0.1:4318",
    });

    await conn.open("surf-rel", "expanded", 15);
    socket.triggerOpen();
    socket.triggerMessage(
      JSON.stringify({
        type: "ready",
        surfaceId: "surf-rel",
        kind: "chrome",
        state: "live",
        generation: 1,
        controlEpoch: 4,
        controlOwner: "none",
        canControl: true,
        actions: { tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true },
        maxInFlightFrames: 1,
      }),
    );
    conn.claimControl();
    socket.triggerMessage(
      JSON.stringify({
        type: "control.changed",
        surfaceId: "surf-rel",
        controlEpoch: 5,
        controlOwner: "user",
        canControl: true,
      }),
    );
    conn.close();
    const types = sent.map((raw) => JSON.parse(raw).type);
    expect(types.slice(-2)).toEqual(["control.release", "close"]);
    expect(JSON.parse(sent.at(-2) ?? "{}").controlEpoch).toBe(5);

    const chrome = makeSurface({
      surfaceId: "surf-chr",
      kind: "chrome",
      displayName: "Chrome",
      controlOwner: "user",
      actions: { tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true },
    });
    const onSendText = vi.fn(() => "txt-1");
    const { rerender } = render(
      <LiveSurfaceMirrorPanel
        mode="fullscreen"
        surfaces={[chrome]}
        activeSurface={chrome}
        snapshot={{
          surfaceId: chrome.surfaceId,
          kind: "chrome",
          state: "live",
          generation: 1,
          controlEpoch: 5,
          controlOwner: "user",
          controlOwnerLabel: "You",
          canControl: true,
          holdsLocalControlLease: true,
          actions: chrome.actions,
          geometry: chrome.geometry ?? null,
          frameUrl: null,
          frameHeader: null,
          lastFrameAt: null,
          reasonCode: null,
          message: null,
          lastErrorCode: null,
          lastErrorMessage: null,
          lastTextAck: null,
          connected: true,
        }}
        readOnly={false}
        onClose={() => {}}
        onSelectSurface={() => {}}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={() => {}}
        onKey={() => {}}
        onSendText={onSendText}
        onReconnect={() => {}}
      />,
    );

    const panel = screen.getByTestId("live-surface-panel");
    expect(panel.getAttribute("data-mode")).toBe("fullscreen");
    expect(panel.getAttribute("role")).toBe("dialog");
    fireEvent.click(screen.getByTestId("live-surface-text-toggle"));
    const input = screen.getByTestId("live-surface-text-input");
    fireEvent.change(input, { target: { value: "한글" } });
    fireEvent.keyDown(input, { key: "Enter", keyCode: 229 });
    expect(onSendText).not.toHaveBeenCalled();

    rerender(
      <LiveSurfaceMirrorPanel
        mode="docked"
        surfaces={[chrome]}
        activeSurface={chrome}
        snapshot={{
          surfaceId: chrome.surfaceId,
          kind: "chrome",
          state: "error",
          generation: 1,
          controlEpoch: 5,
          controlOwner: "none",
          controlOwnerLabel: null,
          canControl: true,
          holdsLocalControlLease: false,
          actions: chrome.actions,
          geometry: chrome.geometry ?? null,
          frameUrl: "blob:old-frame",
          frameHeader: null,
          lastFrameAt: null,
          reasonCode: null,
          message: null,
          lastErrorCode: "reconnect_exhausted",
          lastErrorMessage: "다시 연결 시도가 만료되었습니다",
          lastTextAck: null,
          connected: false,
        }}
        readOnly={false}
        onClose={() => {}}
        onSelectSurface={() => {}}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={() => {}}
        onKey={() => {}}
        onSendText={onSendText}
        onReconnect={() => {}}
      />,
    );

    expect(screen.queryByAltText("Chrome live frame")).toBeNull();
    expect(screen.getByTestId("live-surface-disconnected-notice")).toBeTruthy();
    expect(screen.queryByTestId("live-surface-error-notice")).toBeNull();
  });

  it("shares a single connection in useLiveSurfaceStore, closes on session switch, and supports keyboard resize", () => {
    const closeSpy1 = vi.fn();
    const makeConn = () => {
      const { socket } = makeMockSocket();
      const conn = new LiveSurfaceConnection({
        issueTicket: vi.fn(async (surfaceId: string) => ({
          surfaceId,
          ticket: "lst_shared",
          wsPath: "/ws/live-surface",
          expiresAt: "2026-12-29T10:00:00Z",
          ttlSecs: 30,
          ticketScope: "live_surface" as const,
          canControl: true,
        })),
        createSocket: () => socket,
        wsOrigin: "http://127.0.0.1:4318",
      });
      const origClose = conn.close.bind(conn);
      conn.close = () => {
        closeSpy1();
        origClose();
      };
      return conn;
    };

    const store = useLiveSurfaceStore.getState();
    store.closeMirror();
    const first = store.openSurface("sess-a", "surf-1", { createConnection: makeConn });
    const reused = store.openSurface("sess-a", "surf-1", { createConnection: makeConn });
    expect(reused).toBe(first);
    expect(closeSpy1).toHaveBeenCalledTimes(0);

    store.syncSession("sess-b");
    expect(closeSpy1).toHaveBeenCalledTimes(1);
    expect(useLiveSurfaceStore.getState().open).toBe(false);

    expect(
      resolveLiveMirrorPanelLayout({
        viewportWidth: 1440,
        isPhone: false,
        sidebarWidth: 260,
        requestedWidth: 480,
      }),
    ).toEqual({ mode: "docked", width: 480, minWidth: 320, maxWidth: 720 });
    expect(
      resolveLiveMirrorPanelLayout({
        viewportWidth: 390,
        isPhone: true,
        sidebarWidth: 0,
        requestedWidth: 480,
      }),
    ).toEqual({ mode: "fullscreen" });
    expect(
      resolveLiveMirrorPanelLayout({
        viewportWidth: 640,
        isPhone: false,
        sidebarWidth: 0,
        requestedWidth: 480,
      }),
    ).toEqual({ mode: "fullscreen" });

    const onResize = vi.fn();
    const onReset = vi.fn();
    render(
      <ResizeHandle
        testId="live-surface-resize-handle"
        label="실행 화면 패널 너비 조절"
        value={420}
        min={320}
        max={720}
        step={24}
        direction={-1}
        onResize={onResize}
        onReset={onReset}
      />,
    );
    const handle = screen.getByTestId("live-surface-resize-handle");
    expect(handle.getAttribute("tabindex")).toBe("0");
    fireEvent.keyDown(handle, { key: "ArrowLeft" });
    expect(onResize).toHaveBeenLastCalledWith(444);
    fireEvent.keyDown(handle, { key: "ArrowRight" });
    expect(onResize).toHaveBeenLastCalledWith(396);
    fireEvent.keyDown(handle, { key: "Home" });
    expect(onResize).toHaveBeenLastCalledWith(320);
    fireEvent.keyDown(handle, { key: "End" });
    expect(onResize).toHaveBeenLastCalledWith(720);
    fireEvent.keyDown(handle, { key: "Enter" });
    expect(onReset).toHaveBeenCalledTimes(1);
  });

  it("does not reuse disposed connection after auto-close, blocks duplicate submit, resets pending text on lease loss, and guards fullscreen Escape/IME/sensitive footer", async () => {
    const store = useLiveSurfaceStore.getState();
    store.closeMirror();
    let createdCount = 0;
    const makeTrackedConn = () => {
      createdCount += 1;
      const { socket } = makeMockSocket();
      return new LiveSurfaceConnection({
        issueTicket: vi.fn(async (surfaceId: string) => ({
          surfaceId,
          ticket: `lst_auto_${createdCount}`,
          wsPath: "/ws/live-surface",
          expiresAt: "2026-12-29T10:00:00Z",
          ttlSecs: 30,
          ticketScope: "live_surface" as const,
          canControl: true,
        })),
        createSocket: () => socket,
        wsOrigin: "http://127.0.0.1:4318",
      });
    };

    const conn1 = store.openSurface("sess-auto", "surf-auto", {
      createConnection: makeTrackedConn,
    });
    const unsub = conn1.subscribe(() => {});
    unsub();
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(conn1.isDisposed()).toBe(true);
    expect(useLiveSurfaceStore.getState().open).toBe(false);

    const conn2 = store.openSurface("sess-auto", "surf-auto", {
      createConnection: makeTrackedConn,
    });
    expect(conn2).not.toBe(conn1);
    expect(conn2.isDisposed()).toBe(false);
    store.closeMirror();

    const chrome = makeSurface({
      surfaceId: "surf-dup",
      kind: "chrome",
      displayName: "Chrome",
      controlOwner: "user",
      actions: { tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true },
    });
    const onSendText = vi.fn(() => "inp-dup-1");
    const onClose = vi.fn();
    const { rerender } = render(
      <LiveSurfaceMirrorPanel
        mode="fullscreen"
        surfaces={[chrome]}
        activeSurface={chrome}
        snapshot={{
          surfaceId: chrome.surfaceId,
          kind: "chrome",
          state: "live",
          generation: 1,
          controlEpoch: 2,
          controlOwner: "user",
          controlOwnerLabel: "You",
          canControl: true,
          holdsLocalControlLease: true,
          actions: chrome.actions,
          geometry: chrome.geometry ?? null,
          frameUrl: null,
          frameHeader: null,
          lastFrameAt: null,
          reasonCode: null,
          message: null,
          lastErrorCode: null,
          lastErrorMessage: null,
          lastTextAck: null,
          connected: true,
        }}
        readOnly={false}
        onClose={onClose}
        onSelectSurface={() => {}}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={() => {}}
        onKey={() => {}}
        onSendText={onSendText}
        onReconnect={() => {}}
      />,
    );

    fireEvent.click(screen.getByTestId("live-surface-text-toggle"));
    const input = screen.getByTestId("live-surface-text-input");
    fireEvent.change(input, { target: { value: "중복 방지" } });
    fireEvent.submit(screen.getByTestId("live-surface-text-bar"));
    fireEvent.submit(screen.getByTestId("live-surface-text-bar"));
    expect(onSendText).toHaveBeenCalledTimes(1);

    rerender(
      <LiveSurfaceMirrorPanel
        mode="fullscreen"
        surfaces={[chrome]}
        activeSurface={chrome}
        snapshot={{
          surfaceId: chrome.surfaceId,
          kind: "chrome",
          state: "live",
          generation: 1,
          controlEpoch: 3,
          controlOwner: "none",
          controlOwnerLabel: null,
          canControl: true,
          holdsLocalControlLease: false,
          actions: chrome.actions,
          geometry: chrome.geometry ?? null,
          frameUrl: null,
          frameHeader: null,
          lastFrameAt: null,
          reasonCode: null,
          message: null,
          lastErrorCode: null,
          lastErrorMessage: null,
          lastTextAck: null,
          connected: true,
        }}
        readOnly={false}
        onClose={onClose}
        onSelectSurface={() => {}}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={() => {}}
        onKey={() => {}}
        onSendText={onSendText}
        onReconnect={() => {}}
      />,
    );

    rerender(
      <LiveSurfaceMirrorPanel
        mode="fullscreen"
        surfaces={[chrome]}
        activeSurface={chrome}
        snapshot={{
          surfaceId: chrome.surfaceId,
          kind: "chrome",
          state: "live",
          generation: 1,
          controlEpoch: 4,
          controlOwner: "user",
          controlOwnerLabel: "You",
          canControl: true,
          holdsLocalControlLease: true,
          actions: chrome.actions,
          geometry: chrome.geometry ?? null,
          frameUrl: null,
          frameHeader: null,
          lastFrameAt: null,
          reasonCode: null,
          message: null,
          lastErrorCode: null,
          lastErrorMessage: null,
          lastTextAck: null,
          connected: true,
        }}
        readOnly={false}
        onClose={onClose}
        onSelectSurface={() => {}}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={() => {}}
        onKey={() => {}}
        onSendText={onSendText}
        onReconnect={() => {}}
      />,
    );
    expect((screen.getByTestId("live-surface-text-send") as HTMLButtonElement).disabled).toBe(
      false,
    );

    fireEvent.keyDown(window, { key: "Escape", isComposing: true });
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(screen.queryByTestId("live-surface-text-bar")).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);

    rerender(
      <LiveSurfaceMirrorPanel
        mode="fullscreen"
        surfaces={[chrome]}
        activeSurface={chrome}
        snapshot={{
          surfaceId: chrome.surfaceId,
          kind: "chrome",
          state: "paused",
          generation: 1,
          controlEpoch: 4,
          controlOwner: "agent",
          controlOwnerLabel: "Agent",
          canControl: true,
          holdsLocalControlLease: false,
          actions: chrome.actions,
          geometry: chrome.geometry ?? null,
          frameUrl: "blob:sensitive",
          frameHeader: null,
          lastFrameAt: null,
          reasonCode: "sensitive_screen_redacted",
          message: "Paused",
          lastErrorCode: null,
          lastErrorMessage: null,
          lastTextAck: null,
          connected: true,
        }}
        readOnly={false}
        onClose={onClose}
        onSelectSurface={() => {}}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={() => {}}
        onKey={() => {}}
        onSendText={onSendText}
        onReconnect={() => {}}
      />,
    );
    expect(screen.getByTestId("live-surface-sensitive-notice")).toBeTruthy();
    expect(screen.queryByTestId("live-surface-control-toggle")).toBeNull();
    expect(
      resolveLiveMirrorPanelLayout({
        viewportWidth: 1280,
        isPhone: false,
        sidebarWidth: 56,
        rightPanelWidth: 360,
        requestedWidth: 420,
      }),
    ).toEqual({ mode: "docked", width: 420, minWidth: 320, maxWidth: 504 });
  });

  it("collapses left sidebar first at 1440px/1100px to keep chat-mirror-thread inline and restores fullscreen opener focus", () => {
    const wide = resolveWorkspacePaneLayout({
      viewportWidth: 1440,
      isPhone: false,
      inlineSidebar: true,
      railNav: false,
      sidebarCollapsed: false,
      sidebarForceExpanded: false,
      savedSidebarWidth: 248,
      sheetPanels: false,
      hasRightPanel: true,
      rightOpen: true,
      requestedRightWidth: 450,
      liveMirrorActive: true,
      requestedMirrorWidth: 420,
    });
    expect(wide.autoCollapseSidebarForMirror).toBe(true);
    expect(wide.collapsed).toBe(true);
    expect(wide.rightPanelLayout).toEqual({ mode: "inline", width: 450, maxWidth: 704 });
    expect(wide.liveMirrorLayout).toEqual({
      mode: "docked",
      width: 420,
      minWidth: 320,
      maxWidth: 574,
    });

    const narrow1100 = resolveWorkspacePaneLayout({
      viewportWidth: 1100,
      isPhone: false,
      inlineSidebar: true,
      railNav: false,
      sidebarCollapsed: false,
      sidebarForceExpanded: false,
      savedSidebarWidth: 248,
      sheetPanels: true,
      hasRightPanel: true,
      rightOpen: true,
      requestedRightWidth: null,
      liveMirrorActive: true,
      requestedMirrorWidth: null,
    });
    expect(narrow1100.autoCollapseSidebarForMirror).toBe(true);
    expect(narrow1100.rightPanelLayout.mode).toBe("inline");
    expect(narrow1100.liveMirrorLayout.mode).toBe("docked");

    const opener = document.createElement("button");
    opener.textContent = "기기 열기";
    document.body.appendChild(opener);
    opener.focus();
    expect(document.activeElement).toBe(opener);

    const surface = makeSurface({ surfaceId: "surf-focus", kind: "android", displayName: "Pixel" });
    const { unmount } = render(
      <LiveSurfaceMirrorPanel
        mode="fullscreen"
        surfaces={[surface]}
        activeSurface={surface}
        snapshot={{
          surfaceId: surface.surfaceId,
          kind: "android",
          state: "live",
          generation: 1,
          controlEpoch: 1,
          controlOwner: "agent",
          controlOwnerLabel: "Agent",
          canControl: true,
          holdsLocalControlLease: false,
          actions: surface.actions,
          geometry: surface.geometry ?? null,
          frameUrl: null,
          frameHeader: null,
          lastFrameAt: null,
          reasonCode: null,
          message: null,
          lastErrorCode: null,
          lastErrorMessage: null,
          lastTextAck: null,
          connected: true,
        }}
        readOnly={false}
        onClose={() => {}}
        onSelectSurface={() => {}}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={() => {}}
        onKey={() => {}}
        onSendText={() => null}
        onReconnect={() => {}}
      />,
    );
    expect(document.activeElement).toBe(screen.getByTestId("live-surface-close"));
    unmount();
    expect(document.activeElement).toBe(opener);
    opener.remove();
  });

  it("preserves right panel across 1440->1100->1440->390->1100 with mirror open while keeping user-hidden state hidden", () => {
    const tier1440 = resolveResponsiveSnapshot({ width: 1440, height: 900, coarse: false });
    const tier1100 = resolveResponsiveSnapshot({ width: 1100, height: 800, coarse: false });
    const tier390 = resolveResponsiveSnapshot({ width: 390, height: 844, coarse: true });
    expect(canFitThreePaneWithMirrorCollapsed({ viewportWidth: 1100, inlineSidebar: true })).toBe(
      true,
    );
    expect(canFitThreePaneWithMirrorCollapsed({ viewportWidth: 960, inlineSidebar: true })).toBe(
      false,
    );

    const openState = {
      rightOpen: true,
      rightSheetOpen: false,
      rightTab: "details" as const,
      savedRightPanel: null,
      navOpen: false,
    };
    const at1100 = stepResponsiveShellFold(tier1440, tier1100, openState, {
      canRestoreRightPanel: true,
      preserveInlineRight: true,
    });
    expect(at1100.rightOpen).toBe(true);
    expect(at1100.rightTab).toBe("details");
    expect(at1100.savedRightPanel).toBeNull();

    const at390 = stepResponsiveShellFold(tier1100, tier390, at1100, {
      canRestoreRightPanel: true,
      preserveInlineRight: false,
    });
    expect(at390.rightOpen).toBe(false);
    expect(at390.savedRightPanel).toBe("details");

    const back1100 = stepResponsiveShellFold(tier390, tier1100, at390, {
      canRestoreRightPanel: true,
      preserveInlineRight: true,
    });
    expect(back1100.rightOpen).toBe(true);
    expect(back1100.rightTab).toBe("details");
    expect(back1100.savedRightPanel).toBeNull();

    const userHidden = {
      rightOpen: false,
      rightSheetOpen: false,
      rightTab: "details" as const,
      savedRightPanel: null,
      navOpen: false,
    };
    expect(
      stepResponsiveShellFold(tier390, tier1100, userHidden, {
        canRestoreRightPanel: true,
        preserveInlineRight: true,
      }).rightOpen,
    ).toBe(false);
    expect(
      stepResponsiveShellFold(tier1100, tier1440, userHidden, {
        canRestoreRightPanel: true,
        preserveInlineRight: true,
      }).rightOpen,
    ).toBe(false);

    const tier1000 = resolveResponsiveSnapshot({ width: 1000, height: 800, coarse: false });
    const at1000 = stepResponsiveShellFold(tier1440, tier1000, openState, {
      canRestoreRightPanel: true,
      preserveInlineRight: false,
      preserveChanged: true,
    });
    expect(at1000.rightOpen).toBe(false);
    expect(at1000.savedRightPanel).toBe("details");
    const back1100SameTier = stepResponsiveShellFold(tier1000, tier1100, at1000, {
      canRestoreRightPanel: true,
      preserveInlineRight: true,
      preserveChanged: true,
    });
    expect(back1100SameTier.rightOpen).toBe(true);
    expect(back1100SameTier.rightTab).toBe("details");
    expect(back1100SameTier.savedRightPanel).toBeNull();

    const keptAfterClose = resolveWorkspacePaneLayout({
      viewportWidth: 1100,
      isPhone: false,
      inlineSidebar: true,
      railNav: false,
      sidebarCollapsed: false,
      sidebarForceExpanded: false,
      savedSidebarWidth: 248,
      sheetPanels: true,
      hasRightPanel: true,
      rightOpen: true,
      requestedRightWidth: null,
      liveMirrorActive: false,
      requestedMirrorWidth: null,
      keepRightInlineAfterMirror: true,
    });
    expect(keptAfterClose.rightPanelLayout.mode).toBe("inline");

    const forcedSidebar1100 = resolveWorkspacePaneLayout({
      viewportWidth: 1100,
      isPhone: false,
      inlineSidebar: true,
      railNav: false,
      sidebarCollapsed: false,
      sidebarForceExpanded: true,
      savedSidebarWidth: 248,
      sheetPanels: true,
      hasRightPanel: true,
      rightOpen: true,
      requestedRightWidth: null,
      liveMirrorActive: true,
      requestedMirrorWidth: null,
    });
    expect(forcedSidebar1100.liveMirrorLayout.mode).toBe("fullscreen");
    expect(forcedSidebar1100.rightPanelLayout.mode).toBe("inline");

    const openSideChat = {
      rightOpen: true,
      rightSheetOpen: false,
      rightTab: "side-chat" as const,
      savedRightPanel: null,
      navOpen: false,
    };
    const sideChatAt390 = stepResponsiveShellFold(tier1440, tier390, openSideChat, {
      canRestoreRightPanel: true,
      preserveSideChatSheet: true,
    });
    expect(sideChatAt390.rightOpen).toBe(true);
    expect(sideChatAt390.rightSheetOpen).toBe(true);
    expect(sideChatAt390.rightTab).toBe("side-chat");

    const sideChatBack1440 = stepResponsiveShellFold(tier390, tier1440, sideChatAt390, {
      canRestoreRightPanel: true,
      preserveSideChatSheet: true,
    });
    expect(sideChatBack1440.rightOpen).toBe(true);
    expect(sideChatBack1440.rightSheetOpen).toBe(false);
    expect(sideChatBack1440.rightTab).toBe("side-chat");

    const hiddenSideChat = {
      rightOpen: false,
      rightSheetOpen: false,
      rightTab: "side-chat" as const,
      savedRightPanel: null,
      navOpen: false,
    };
    expect(
      stepResponsiveShellFold(tier1440, tier390, hiddenSideChat, {
        canRestoreRightPanel: true,
        preserveSideChatSheet: false,
      }),
    ).toMatchObject({ rightOpen: false, rightSheetOpen: false });
  });

  it("handles R1 fixes: desktop expand Escape restores before close, Chrome reload label, and fullscreen switcher safe-area", () => {
    const chrome = makeSurface({
      surfaceId: "surf-chrome-r1",
      kind: "chrome",
      displayName: "Chrome",
    });
    const android = makeSurface({
      surfaceId: "surf-and-r1",
      kind: "android",
      displayName: "Pixel 10",
    });
    const onClose = vi.fn();
    const onToggleExpand = vi.fn();
    const snapshot = {
      surfaceId: chrome.surfaceId,
      kind: "chrome" as const,
      state: "live" as const,
      generation: 1,
      controlEpoch: 2,
      controlOwner: "user" as const,
      controlOwnerLabel: "You",
      canControl: true,
      holdsLocalControlLease: true,
      actions: chrome.actions,
      geometry: chrome.geometry ?? null,
      frameUrl: null,
      frameHeader: null,
      lastFrameAt: null,
      reasonCode: null,
      message: null,
      lastErrorCode: null,
      lastErrorMessage: null,
      lastTextAck: null,
      connected: true,
    };

    const { rerender } = render(
      <LiveSurfaceMirrorPanel
        mode="docked"
        expanded
        canExpand
        onToggleExpand={onToggleExpand}
        surfaces={[chrome, android]}
        activeSurface={chrome}
        snapshot={snapshot}
        readOnly={false}
        onClose={onClose}
        onSelectSurface={() => {}}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={() => {}}
        onKey={() => {}}
        onSendText={() => null}
        onReconnect={() => {}}
      />,
    );

    const panel = screen.getByTestId("live-surface-panel");
    expect(panel.className).not.toContain("fixed inset-0");
    fireEvent.click(screen.getByTestId("live-surface-more"));
    expect(screen.getByTestId("live-surface-reload").textContent).toContain("스트림 새로고침");
    fireEvent.keyDown(panel, { key: "Escape" });
    fireEvent.keyDown(panel, { key: "Escape" });
    expect(onToggleExpand).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();

    rerender(
      <LiveSurfaceMirrorPanel
        mode="fullscreen"
        surfaces={[chrome, android]}
        activeSurface={chrome}
        snapshot={snapshot}
        readOnly={false}
        onClose={onClose}
        onSelectSurface={() => {}}
        onClaimControl={() => {}}
        onReleaseControl={() => {}}
        onTap={() => {}}
        onSwipe={() => {}}
        onScroll={() => {}}
        onKey={() => {}}
        onSendText={() => null}
        onReconnect={() => {}}
      />,
    );

    fireEvent.click(screen.getByTestId("live-surface-switcher"));
    expect(screen.getByTestId("live-surface-options-menu").className).toContain(
      "env(safe-area-inset-top)+52px",
    );
  });

  it("recovers server reconnecting frames with ack, keeps pending claim across screen restriction, and clears stale state on revoke or disconnect", async () => {
    vi.useFakeTimers();
    try {
      const sockets: Array<ReturnType<typeof makeMockSocket>> = [];
      const revoked: string[] = [];
      let urlCounter = 0;
      const onTerminalSurface = vi.fn();
      const ticket: LiveSurfaceTicketResponse = {
        surfaceId: "surf-revoke",
        ticket: "lst_revoke",
        wsPath: "/ws/live-surface",
        expiresAt: "2026-12-30T10:00:00Z",
        ttlSecs: 30,
        ticketScope: "live_surface",
        canControl: true,
      };
      const issueTicket = vi.fn(async () => ticket);
      const makeConn = () =>
        new LiveSurfaceConnection({
          issueTicket,
          createSocket: () => {
            const entry = makeMockSocket();
            sockets.push(entry);
            return entry.socket;
          },
          createObjectUrl: () => `blob:revoke-${++urlCounter}`,
          revokeObjectUrl: (url) => {
            revoked.push(url);
          },
          onTerminalSurface,
          wsOrigin: "http://127.0.0.1:4318",
          reconnectDelayMs: 50,
          maxReconnectAttempts: 2,
        });

      const conn1 = makeConn();
      await conn1.open("surf-revoke");
      const entry1 = sockets.at(-1);
      if (!entry1) throw new Error("expected socket");
      const { socket: sock1, sent: sent1 } = entry1;
      sock1.triggerOpen();
      sock1.triggerMessage(
        JSON.stringify({
          type: "ready",
          surfaceId: "surf-revoke",
          kind: "android",
          state: "live",
          generation: 1,
          controlEpoch: 1,
          controlOwner: "none",
          canControl: true,
          actions: { ...makeSurface().actions, unicodeText: true },
          maxInFlightFrames: 1,
        }),
      );
      const observedFrameUrls: Array<string | null> = [];
      const unsub1 = conn1.subscribe(() => {
        observedFrameUrls.push(conn1.getSnapshot().frameUrl);
      });
      sock1.triggerMessage(makeFakeFrameBytes(1, 1));
      expect(conn1.getSnapshot().frameUrl).toBe("blob:revoke-1");
      sock1.triggerMessage(makeFakeFrameBytes(1, 2));
      expect(conn1.getSnapshot().frameUrl).toBe("blob:revoke-1");
      const sentBeforeReconnect = sent1.length;

      sock1.triggerMessage(
        JSON.stringify({
          type: "state",
          surfaceId: "surf-revoke",
          state: "reconnecting",
          generation: 1,
          reasonCode: "capture_failed",
        }),
      );
      expect(conn1.getSnapshot().frameUrl).toBeNull();
      expect(revoked).toContain("blob:revoke-1");
      expect(observedFrameUrls).toEqual(["blob:revoke-1", null]);
      expect(sent1.slice(sentBeforeReconnect).map((raw) => JSON.parse(raw))).toEqual([
        { type: "frame.ack", generation: 1, frameSeq: 1 },
        { type: "frame.ack", generation: 1, frameSeq: 2 },
      ]);
      unsub1();

      sock1.triggerMessage(makeFakeFrameBytes(1, 3));
      expect(conn1.getSnapshot().frameUrl).toBe("blob:revoke-2");
      expect(conn1.getSnapshot().frameHeader?.frameSeq).toBe(3);

      sock1.triggerMessage(
        JSON.stringify({
          type: "state",
          surfaceId: "surf-revoke",
          state: "live",
          generation: 1,
        }),
      );
      expect(conn1.getSnapshot().state).toBe("live");
      expect(conn1.getSnapshot().frameUrl).toBe("blob:revoke-2");
      expect(conn1.ackFrame(1, 3)).toBe(true);
      expect(JSON.parse(sent1.at(-1) ?? "{}")).toEqual({
        type: "frame.ack",
        generation: 1,
        frameSeq: 3,
      });

      expect(conn1.claimControl()).toBe(true);
      sock1.triggerMessage(
        JSON.stringify({
          type: "state",
          surfaceId: "surf-revoke",
          state: "paused",
          generation: 1,
          reasonCode: "sensitive_screen_redacted",
        }),
      );
      expect(conn1.getSnapshot().frameUrl).toBeNull();
      sock1.triggerMessage(
        JSON.stringify({
          type: "control.changed",
          surfaceId: "surf-revoke",
          controlEpoch: 2,
          controlOwner: "user",
          canControl: true,
        }),
      );
      expect(conn1.getSnapshot().holdsLocalControlLease).toBe(true);
      sock1.triggerMessage(
        JSON.stringify({
          type: "state",
          surfaceId: "surf-revoke",
          state: "live",
          generation: 1,
        }),
      );
      sock1.triggerMessage(makeFakeFrameBytes(1, 3));
      const txt1 = conn1.sendText("이전 입력", false);
      sock1.triggerMessage(
        JSON.stringify({ type: "input.ack", inputId: txt1, controlEpoch: 2, accepted: true }),
      );
      expect(conn1.getSnapshot().frameUrl).toBe("blob:revoke-3");
      expect(conn1.getSnapshot().lastTextAck).toEqual({
        inputId: txt1,
        accepted: true,
        message: null,
      });

      sock1.triggerMessage(
        JSON.stringify({
          type: "state",
          surfaceId: "surf-revoke",
          state: "paused",
          generation: 1,
          reasonCode: "permission_revoked",
        }),
      );
      expect(conn1.getSnapshot().state).toBe("ended");
      expect(conn1.getSnapshot().connected).toBe(false);
      expect(conn1.getSnapshot().canControl).toBe(false);
      expect(conn1.getSnapshot().controlOwner).toBe("none");
      expect(conn1.getSnapshot().holdsLocalControlLease).toBe(false);
      expect(conn1.getSnapshot().frameUrl).toBeNull();
      expect(conn1.getSnapshot().lastTextAck).toBeNull();
      expect(revoked).toContain("blob:revoke-3");
      sock1.triggerMessage(makeFakeFrameBytes(1, 4));
      expect(conn1.getSnapshot().frameUrl).toBeNull();
      expect(onTerminalSurface).toHaveBeenCalledWith("surf-revoke", 403);

      const conn2 = makeConn();
      await conn2.open("surf-revoke");
      const entry2 = sockets.at(-1);
      if (!entry2) throw new Error("expected socket");
      const { socket: sock2 } = entry2;
      sock2.triggerOpen();
      sock2.triggerMessage(
        JSON.stringify({
          type: "ready",
          surfaceId: "surf-revoke",
          kind: "android",
          state: "live",
          generation: 1,
          controlEpoch: 3,
          controlOwner: "none",
          canControl: true,
          actions: { ...makeSurface().actions, unicodeText: true },
          maxInFlightFrames: 1,
        }),
      );
      conn2.claimControl();
      sock2.triggerMessage(
        JSON.stringify({
          type: "control.changed",
          surfaceId: "surf-revoke",
          controlEpoch: 4,
          controlOwner: "user",
          canControl: true,
        }),
      );
      sock2.triggerMessage(makeFakeFrameBytes(1, 1));
      const txt2 = conn2.sendText("재연결 전 입력", false);
      sock2.triggerMessage(
        JSON.stringify({ type: "input.ack", inputId: txt2, controlEpoch: 4, accepted: true }),
      );
      sock2.onerror?.(new Event("error"));
      expect(conn2.getSnapshot().frameUrl).toBeNull();
      expect(conn2.getSnapshot().lastTextAck).toBeNull();
      sock2.triggerClose();
      issueTicket.mockRejectedValueOnce(new LiveSurfaceApiError(403, "forbidden", "Denied"));
      await vi.advanceTimersByTimeAsync(50);
      expect(conn2.getSnapshot().state).toBe("ended");
      expect(conn2.getSnapshot().canControl).toBe(false);
      expect(conn2.getSnapshot().controlOwner).toBe("none");
      expect(conn2.getSnapshot().holdsLocalControlLease).toBe(false);
      expect(conn2.getSnapshot().lastTextAck).toBeNull();

      const conn3 = makeConn();
      await conn3.open("surf-revoke");
      const entry3 = sockets.at(-1);
      if (!entry3) throw new Error("expected socket");
      const { socket: sock3, sent: sent3 } = entry3;
      sock3.triggerOpen();
      sock3.triggerMessage(
        JSON.stringify({
          type: "ready",
          surfaceId: "surf-revoke",
          kind: "android",
          state: "live",
          generation: 1,
          controlEpoch: 5,
          controlOwner: "none",
          canControl: true,
          actions: { ...makeSurface().actions, unicodeText: true },
          maxInFlightFrames: 1,
        }),
      );
      conn3.claimControl();
      sock3.triggerMessage(
        JSON.stringify({
          type: "control.changed",
          surfaceId: "surf-revoke",
          controlEpoch: 6,
          controlOwner: "user",
          canControl: true,
        }),
      );
      const txt3 = conn3.sendText("권한 상실 전", false);
      sock3.triggerMessage(
        JSON.stringify({ type: "input.ack", inputId: txt3, controlEpoch: 6, accepted: true }),
      );
      sock3.triggerMessage(
        JSON.stringify({
          type: "control.changed",
          surfaceId: "surf-revoke",
          controlEpoch: 7,
          controlOwner: "none",
          canControl: false,
        }),
      );
      expect(conn3.getSnapshot().lastTextAck).toBeNull();
      sock3.triggerMessage(makeFakeFrameBytes(1, 7));
      sock3.triggerMessage(makeFakeFrameBytes(1, 8));
      const sentBeforeError = sent3.length;
      sock3.triggerMessage(
        JSON.stringify({
          type: "state",
          surfaceId: "surf-revoke",
          state: "error",
          generation: 1,
          reasonCode: "capture_failed",
        }),
      );
      expect(sent3.slice(sentBeforeError).map((raw) => JSON.parse(raw))).toEqual([
        { type: "frame.ack", generation: 1, frameSeq: 7 },
        { type: "frame.ack", generation: 1, frameSeq: 8 },
      ]);
      expect(conn3.getSnapshot().frameUrl).toBeNull();
      expect(conn3.getSnapshot().lastTextAck).toBeNull();
      expect(conn3.getSnapshot().holdsLocalControlLease).toBe(false);
      expect(conn3.getSnapshot().canControl).toBe(false);
      expect(conn3.getSnapshot().controlOwner).toBe("none");

      const conn4 = makeConn();
      await conn4.open("surf-revoke");
      const entry4 = sockets.at(-1);
      if (!entry4) throw new Error("expected socket");
      const { socket: sock4 } = entry4;
      sock4.triggerOpen();
      sock4.triggerMessage(
        JSON.stringify({
          type: "ready",
          surfaceId: "surf-revoke",
          kind: "android",
          state: "live",
          generation: 1,
          controlEpoch: 1,
          controlOwner: "none",
          canControl: true,
          actions: { ...makeSurface().actions, unicodeText: true },
          maxInFlightFrames: 1,
        }),
      );
      conn4.claimControl();
      sock4.triggerMessage(
        JSON.stringify({
          type: "control.changed",
          surfaceId: "surf-revoke",
          controlEpoch: 2,
          controlOwner: "user",
          canControl: true,
        }),
      );
      const lockedTxt = conn4.sendText("잠금 충돌", false);
      expect(lockedTxt).toBeTruthy();
      sock4.triggerMessage(
        JSON.stringify({
          type: "error",
          code: "device_locked",
          inputId: lockedTxt,
          message: "locked",
        }),
      );
      expect(conn4.getSnapshot().lastTextAck).toBeNull();

      sock4.triggerMessage(
        JSON.stringify({
          type: "state",
          surfaceId: "surf-revoke",
          state: "live",
          generation: 1,
        }),
      );
      const forbiddenTxt = conn4.sendText("권한 충돌", false);
      expect(forbiddenTxt).toBeTruthy();
      sock4.triggerMessage(
        JSON.stringify({
          type: "error",
          code: "forbidden",
          inputId: forbiddenTxt,
          message: "denied",
        }),
      );
      expect(conn4.getSnapshot().lastTextAck).toBeNull();
      expect(sock4.readyState).toBe(3);

      sock3.triggerMessage(
        JSON.stringify({
          type: "state",
          surfaceId: "surf-revoke",
          state: "ended",
          generation: 1,
        }),
      );
      expect(sock3.readyState).toBe(3);
      sock3.triggerMessage(makeFakeFrameBytes(1, 9));
      sock3.triggerMessage(
        JSON.stringify({
          type: "control.changed",
          surfaceId: "surf-revoke",
          controlEpoch: 8,
          controlOwner: "user",
          canControl: true,
        }),
      );
      sock3.triggerMessage(
        JSON.stringify({
          type: "state",
          surfaceId: "surf-revoke",
          state: "live",
          generation: 1,
        }),
      );
      expect(conn3.getSnapshot().state).toBe("ended");
      expect(conn3.getSnapshot().frameUrl).toBeNull();
      expect(conn3.getSnapshot().canControl).toBe(false);
      expect(conn3.getSnapshot().controlOwner).toBe("none");
    } finally {
      vi.useRealTimers();
    }
  });

  it("clears controlled mirror input on accepted ack, disconnect resize, and permission revocation while mirror X preserves drafts, tabs, and other sessions", async () => {
    const surface = makeSurface({
      surfaceId: "surf-host-1",
      sessionId: "sess-a",
      controlOwner: "none",
      actions: {
        tap: true,
        swipe: true,
        unicodeText: true,
        home: true,
        back: true,
        enter: true,
      },
    });
    const otherSurface = makeSurface({
      surfaceId: "surf-host-2",
      sessionId: "sess-b",
      displayName: "Other Pixel",
    });
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const capabilities = {
      schema: 1 as const,
      items: {
        "live.surface": { state: "available" as const },
        "live.android": { state: "available" as const },
        "live.remote_control": { state: "available" as const },
      },
    };
    const client = {
      ...baseClient,
      getSnapshot: async () => ({
        ...baseSnap,
        capabilities,
      }),
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(snapshotKey, {
      ...baseSnap,
      capabilities,
    });
    queryClient.setQueryData(liveSurfacesQueryKey("sess-a"), {
      surfaces: [surface],
      mobileSingleSurfaceEnforced: true,
    });
    queryClient.setQueryData(liveSurfacesQueryKey("sess-b"), {
      surfaces: [otherSurface],
      mobileSingleSurfaceEnforced: true,
    });

    const deleteSpy = vi.spyOn(liveSurfaceApi, "deleteLiveSurface");
    const listSpy = vi.spyOn(liveSurfaceApi, "listLiveSurfaces").mockImplementation(async (sid) => {
      if (sid === "sess-b") {
        return { surfaces: [otherSurface], mobileSingleSurfaceEnforced: true };
      }
      return { surfaces: [surface], mobileSingleSurfaceEnforced: true };
    });

    useComposerStore.getState().setText("sess-a", "현재 대화 초안");
    useComposerStore.getState().setText("sess-b", "다른 대화 초안");
    useLayoutStore.setState({ rightOpen: true, rightTab: "files" });

    const { socket, sent } = makeMockSocket();
    const revoked: string[] = [];
    const conn = useLiveSurfaceStore.getState().openSurface("sess-a", surface.surfaceId, {
      viewerMode: "expanded",
      createConnection: () =>
        new LiveSurfaceConnection({
          issueTicket: vi.fn(async () => ({
            surfaceId: surface.surfaceId,
            ticket: "lst_host",
            wsPath: "/ws/live-surface",
            expiresAt: "2026-12-30T10:00:00Z",
            ttlSecs: 30,
            ticketScope: "live_surface" as const,
            canControl: true,
          })),
          createSocket: () => socket,
          createObjectUrl: () => "blob:host-frame-1",
          revokeObjectUrl: (url) => {
            revoked.push(url);
          },
          wsOrigin: "http://127.0.0.1:4318",
        }),
    });

    const renderHost = (mode: "docked" | "fullscreen") => (
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <LiveSurfaceMirrorHost sessionId="sess-a" mode={mode} />
        </ClientProvider>
      </QueryClientProvider>
    );

    const view = render(renderHost("docked"));
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
      socket.triggerOpen();
      socket.triggerMessage(
        JSON.stringify({
          type: "ready",
          surfaceId: surface.surfaceId,
          kind: "android",
          state: "live",
          generation: 1,
          controlEpoch: 1,
          controlOwner: "none",
          canControl: true,
          actions: surface.actions,
          maxInFlightFrames: 1,
        }),
      );
      conn.claimControl();
      socket.triggerMessage(
        JSON.stringify({
          type: "control.changed",
          surfaceId: surface.surfaceId,
          controlEpoch: 2,
          controlOwner: "user",
          canControl: true,
        }),
      );
      socket.triggerMessage(makeFakeFrameBytes(1, 1));
    });
    expect(screen.getByAltText("Pixel 10 live frame")).toBeTruthy();

    try {
      fireEvent.click(screen.getByTestId("live-surface-text-toggle"));
      const input1 = screen.getByTestId("live-surface-text-input") as HTMLInputElement;
      fireEvent.change(input1, { target: { value: "hello" } });
      fireEvent.submit(screen.getByTestId("live-surface-text-bar"));
      const firstTextMsg = JSON.parse(sent.at(-1) ?? "{}");
      fireEvent.change(input1, { target: { value: "hello world" } });
      act(() => {
        socket.triggerMessage(
          JSON.stringify({
            type: "input.ack",
            inputId: firstTextMsg.inputId,
            controlEpoch: 2,
            accepted: true,
          }),
        );
      });
      expect((screen.getByTestId("live-surface-text-input") as HTMLInputElement).value).toBe(
        "hello world",
      );

      fireEvent.submit(screen.getByTestId("live-surface-text-bar"));
      const secondTextMsg = JSON.parse(sent.at(-1) ?? "{}");
      expect(secondTextMsg.inputId).not.toBe(firstTextMsg.inputId);
      fireEvent.compositionStart(screen.getByTestId("live-surface-text-input"));
      act(() => {
        socket.triggerMessage(
          JSON.stringify({
            type: "input.ack",
            inputId: secondTextMsg.inputId,
            controlEpoch: 2,
            accepted: true,
          }),
        );
      });
      expect((screen.getByTestId("live-surface-text-input") as HTMLInputElement).value).toBe(
        "hello world",
      );
      fireEvent.compositionEnd(screen.getByTestId("live-surface-text-input"));

      fireEvent.change(screen.getByTestId("live-surface-text-input"), {
        target: { value: "성공할 입력" },
      });
      fireEvent.submit(screen.getByTestId("live-surface-text-bar"));
      const sentTextMsg = JSON.parse(sent.at(-1) ?? "{}");
      expect(sentTextMsg.inputId).not.toBe(secondTextMsg.inputId);
      act(() => {
        socket.triggerMessage(
          JSON.stringify({
            type: "input.ack",
            inputId: sentTextMsg.inputId,
            controlEpoch: 2,
            accepted: true,
          }),
        );
      });
      expect((screen.getByTestId("live-surface-text-input") as HTMLInputElement).value).toBe("");

      fireEvent.change(screen.getByTestId("live-surface-text-input"), {
        target: { value: "끊김 전 입력" },
      });
      act(() => {
        socket.triggerMessage(
          JSON.stringify({
            type: "state",
            surfaceId: surface.surfaceId,
            state: "reconnecting",
            generation: 1,
          }),
        );
      });
      view.rerender(renderHost("fullscreen"));
      act(() => {
        socket.triggerMessage(
          JSON.stringify({
            type: "state",
            surfaceId: surface.surfaceId,
            state: "live",
            generation: 1,
          }),
        );
      });
      expect(screen.queryByTestId("live-surface-text-bar")).toBeNull();
      fireEvent.click(screen.getByTestId("live-surface-text-toggle"));
      expect((screen.getByTestId("live-surface-text-input") as HTMLInputElement).value).toBe("");

      fireEvent.change(screen.getByTestId("live-surface-text-input"), {
        target: { value: "권한 철회 전 입력" },
      });
      act(() => {
        socket.triggerMessage(
          JSON.stringify({
            type: "control.changed",
            surfaceId: surface.surfaceId,
            controlEpoch: 3,
            controlOwner: "none",
            canControl: false,
          }),
        );
        socket.triggerMessage(
          JSON.stringify({
            type: "state",
            surfaceId: surface.surfaceId,
            state: "reconnecting",
            generation: 1,
          }),
        );
      });
      expect(screen.queryByTestId("live-surface-text-bar")).toBeNull();
      fireEvent.click(screen.getByTestId("live-surface-more"));
      expect(screen.queryByTestId("live-surface-power-off")).toBeNull();
      fireEvent.keyDown(screen.getByTestId("live-surface-panel"), { key: "Escape" });
      act(() => {
        socket.triggerMessage(
          JSON.stringify({
            type: "state",
            surfaceId: surface.surfaceId,
            state: "live",
            generation: 1,
          }),
        );
        socket.triggerMessage(
          JSON.stringify({
            type: "control.changed",
            surfaceId: surface.surfaceId,
            controlEpoch: 4,
            controlOwner: "none",
            canControl: true,
          }),
        );
      });
      expect(screen.queryByTestId("live-surface-text-bar")).toBeNull();
      fireEvent.click(screen.getByTestId("live-surface-text-toggle"));
      expect((screen.getByTestId("live-surface-text-input") as HTMLInputElement).value).toBe("");

      act(() => {
        conn.claimControl();
        socket.triggerMessage(
          JSON.stringify({
            type: "control.changed",
            surfaceId: surface.surfaceId,
            controlEpoch: 5,
            controlOwner: "user",
            canControl: true,
          }),
        );
        socket.triggerMessage(makeFakeFrameBytes(1, 2));
      });

      fireEvent.click(screen.getByTestId("live-surface-close"));
      expect(useLiveSurfaceStore.getState().open).toBe(false);
      expect(conn.isDisposed()).toBe(true);
      expect(socket.readyState).toBe(3);
      expect(sent.map((raw) => JSON.parse(raw).type).slice(-2)).toEqual([
        "control.release",
        "close",
      ]);
      expect(revoked).toContain("blob:host-frame-1");
      expect(deleteSpy).not.toHaveBeenCalled();
      expect(useComposerStore.getState().drafts["sess-a"]?.text).toBe("현재 대화 초안");
      expect(useComposerStore.getState().drafts["sess-b"]?.text).toBe("다른 대화 초안");
      expect(useLayoutStore.getState().rightOpen).toBe(true);
      expect(useLayoutStore.getState().rightTab).toBe("files");
      expect(queryClient.getQueryData(liveSurfacesQueryKey("sess-b"))).toEqual({
        surfaces: [otherSurface],
        mobileSingleSurfaceEnforced: true,
      });

      render(
        <LiveSurfaceMirrorPanel
          mode="docked"
          surfaces={[surface]}
          activeSurface={{ ...surface, canControl: true }}
          snapshot={{
            surfaceId: surface.surfaceId,
            kind: "android",
            state: "reconnecting",
            generation: 1,
            controlEpoch: 5,
            controlOwner: "none",
            controlOwnerLabel: null,
            canControl: false,
            holdsLocalControlLease: false,
            actions: surface.actions,
            geometry: surface.geometry ?? null,
            frameUrl: null,
            frameHeader: null,
            lastFrameAt: null,
            reasonCode: "permission_revoked",
            message: null,
            lastErrorCode: null,
            lastErrorMessage: null,
            lastTextAck: null,
            connected: false,
          }}
          readOnly={false}
          onClose={() => {}}
          onSelectSurface={() => {}}
          onClaimControl={() => {}}
          onReleaseControl={() => {}}
          onTap={() => {}}
          onSwipe={() => {}}
          onScroll={() => {}}
          onKey={() => {}}
          onSendText={() => null}
          onReconnect={() => {}}
          onPowerOff={() => {}}
        />,
      );
      fireEvent.click(screen.getByTestId("live-surface-more"));
      expect(screen.queryByTestId("live-surface-power-off")).toBeNull();
    } finally {
      deleteSpy.mockRestore();
      listSpy.mockRestore();
      useLiveSurfaceStore.getState().closeMirror();
      useComposerStore.getState().setText("sess-a", "");
      useComposerStore.getState().setText("sess-b", "");
    }
  });
});
