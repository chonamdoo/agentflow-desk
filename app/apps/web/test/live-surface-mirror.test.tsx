import {
  LIVE_SURFACE_FRAME_HEADER_LEN,
  type LiveSurfaceSummary,
  type LiveSurfaceTicketResponse,
} from "@codeden/contracts";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  formatLiveSurfaceChipText,
  LiveSurfaceChip,
  LiveSurfaceMirrorDialog,
} from "@/components/live-surface/live-surface-mirror";
import { LiveSurfaceConnection, type LiveSurfaceSocketLike } from "@/lib/live-surface-ws";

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
        controlOwner: "agent",
        canControl: true,
        actions: makeSurface().actions,
        maxInFlightFrames: 1,
        geometry: { width: 1080, height: 2400, rotationDeg: 0 },
      }),
    );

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
    expect(conn.sendTap({ x: 1.5, y: -0.2 })).toBe(true);
    const tapMsg = JSON.parse(sent.at(-1) ?? "{}");
    expect(tapMsg.controlEpoch).toBe(3);
    expect(tapMsg.action).toEqual({ kind: "tap", point: { x: 1, y: 0 } });

    expect(conn.sendText("한", true)).toBe(false);
    expect(conn.sendText("오늘의 운동", false)).toBe(true);
    expect(JSON.parse(sent.at(-1) ?? "{}").action).toEqual({
      kind: "text",
      text: "오늘의 운동",
      composing: false,
    });

    socket.triggerMessage(makeFakeFrameBytes(1, 1));
    expect(conn.getSnapshot().frameUrl).toBe("blob:frame-1");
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
    expect(conn.sendKey("home")).toBe(false);

    const unsub = conn.subscribe(() => {});
    unsub();
    expect(revoked).toContain("blob:frame-2");
    expect(socket.readyState).toBe(3);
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
});

describe("LiveSurfaceChip and LiveSurfaceMirrorDialog", () => {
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

  it("shows back button only for android/chrome, blocks readonly, and shows sensitive screen notice", () => {
    const onOpen = vi.fn();
    const onKey = vi.fn();
    const onCapture = vi.fn();
    const onFrameRendered = vi.fn();
    const android = makeSurface({ controlOwner: "user" });
    const ios = makeSurface({
      surfaceId: "surf-ios-1",
      kind: "ios",
      displayName: "iPhone 17",
      controlOwner: "user",
    });

    const { rerender } = render(
      <>
        <LiveSurfaceChip surfaces={[android]} activeSurface={android} onOpen={onOpen} />
        <LiveSurfaceMirrorDialog
          open
          surfaces={[android, ios]}
          activeSurface={android}
          snapshot={{
            surfaceId: android.surfaceId,
            kind: "android",
            state: "live",
            generation: 1,
            controlEpoch: 2,
            controlOwner: "agent",
            controlOwnerLabel: "Agent",
            canControl: true,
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
            lastFrameAt: null,
            reasonCode: null,
            message: null,
            lastErrorCode: null,
            lastErrorMessage: null,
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
          onSendText={() => {}}
          onReconnect={() => {}}
          onCapture={onCapture}
          onFrameRendered={onFrameRendered}
        />
      </>,
    );

    expect((screen.getByTestId("live-surface-key-home") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("live-surface-key-back") as HTMLButtonElement).disabled).toBe(true);
    fireEvent.load(screen.getByAltText("Pixel 10 live frame"));
    expect(onFrameRendered).toHaveBeenCalledWith(1, 7);
    fireEvent.click(screen.getByTestId("live-surface-more"));
    fireEvent.click(screen.getByTestId("live-surface-capture"));
    expect(onCapture).toHaveBeenCalledWith("blob:frame-preview");

    rerender(
      <>
        <LiveSurfaceChip surfaces={[android]} activeSurface={android} onOpen={onOpen} />
        <LiveSurfaceMirrorDialog
          open
          surfaces={[android, ios]}
          activeSurface={android}
          snapshot={{
            surfaceId: android.surfaceId,
            kind: "android",
            state: "live",
            generation: 1,
            controlEpoch: 2,
            controlOwner: "user",
            controlOwnerLabel: "You",
            canControl: true,
            actions: android.actions,
            geometry: android.geometry ?? null,
            frameUrl: null,
            frameHeader: null,
            lastFrameAt: null,
            reasonCode: null,
            message: null,
            lastErrorCode: null,
            lastErrorMessage: null,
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
          onSendText={() => {}}
          onReconnect={() => {}}
          onCapture={onCapture}
          onFrameRendered={onFrameRendered}
        />
      </>,
    );

    fireEvent.click(screen.getByTestId("live-surface-chip"));
    expect(onOpen).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("live-surface-key-back")).toBeTruthy();
    fireEvent.click(screen.getByTestId("live-surface-key-back"));
    expect(onKey).toHaveBeenCalledWith("back");

    rerender(
      <LiveSurfaceMirrorDialog
        open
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
          actions: ios.actions,
          geometry: ios.geometry ?? null,
          frameUrl: null,
          frameHeader: null,
          lastFrameAt: null,
          reasonCode: "sensitive_screen_redacted",
          message: "Paused",
          lastErrorCode: null,
          lastErrorMessage: null,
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
        onSendText={() => {}}
        onReconnect={() => {}}
      />,
    );

    expect(screen.queryByTestId("live-surface-key-back")).toBeNull();
    expect(screen.queryByTestId("live-surface-key-home")).toBeNull();
    expect(screen.getByTestId("live-surface-sensitive-notice")).toBeTruthy();
    expect(screen.getByTestId("live-surface-readonly-notice")).toBeTruthy();
  });
});
