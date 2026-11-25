import { describe, expect, it } from "vitest";
import { InputArbiter } from "./bots/computer/input-arbiter";
import { OpaqueLeakRedactor } from "./bots/computer/opaque-fill";
import { TakeoverController } from "./bots/computer/takeover-fsm";
import {
  attachComputerStreamWebSocket,
  BotComputerStreamHub,
  type ComputerStreamEvent,
  type ComputerStreamWebSocketLike,
  createBotComputerStreamHub,
  createComputerSseResponse,
  deriveLiveComputerState,
} from "./bots-computer-stream";

function createTestRgba(width: number, height: number, fillValue = 200): Uint8Array {
  const buf = new Uint8Array(width * height * 4);
  buf.fill(fillValue);
  return buf;
}

describe("bots-computer-stream", () => {
  it("derives live computer state from arbiter, takeover, and estop flags", () => {
    expect(
      deriveLiveComputerState({ arbiterOwner: "bot", takeoverState: "AUTONOMOUS", estop: true }),
    ).toBe("idle");
    expect(
      deriveLiveComputerState({
        arbiterOwner: "human",
        takeoverState: "HUMAN_CONTROL",
        estop: false,
      }),
    ).toBe("human_control");
    expect(
      deriveLiveComputerState({
        arbiterOwner: "none",
        takeoverState: "WAITING_HUMAN_WALL",
        estop: false,
      }),
    ).toBe("wall_wait");
    expect(
      deriveLiveComputerState({
        arbiterOwner: "bot",
        takeoverState: "AUTONOMOUS",
        estop: false,
      }),
    ).toBe("bot_control");
    expect(
      deriveLiveComputerState({ arbiterOwner: "none", takeoverState: null, estop: false }),
    ).toBe("idle");
  });

  it("publishes sanitized frames with monotonic seq and scrubs secrets from URL and title", () => {
    const arbiter = new InputArbiter();
    const takeover = new TakeoverController({ arbiter });
    takeover.recoverToAutonomous({ persistedEstopped: false });
    const redactor = new OpaqueLeakRedactor();
    redactor.registerSecretFingerprint(Buffer.from("SuperSecretToken999!", "utf8"));

    const hub = createBotComputerStreamHub({
      arbiter,
      takeover,
      isEstopActive: () => false,
      getRedactor: () => redactor,
      clock: () => 1_700_000_000_000,
    });

    const received: ComputerStreamEvent[] = [];
    const unsubscribe = hub.subscribe("bot_1", (ev) => received.push(ev));

    const res = hub.publishFrame("bot_1", {
      mimeType: "image/jpeg",
      dataBase64: Buffer.from("fake-jpeg").toString("base64"),
      width: 320,
      height: 180,
      dpr: 2,
      url: "https://app.example.com/login?token=SuperSecretToken999!#frag",
      title: "Dashboard SuperSecretToken999! ghp_1234567890123456789012345",
    });

    expect(res.delivered).toBe(true);
    if (res.delivered) {
      expect(res.frame.seq).toBe(1);
      expect(res.frame.url).toBe("https://app.example.com/login");
      expect(res.frame.title).not.toContain("SuperSecretToken999!");
      expect(res.frame.title).not.toContain("ghp_");
      expect(res.frame.computerState).toBe("bot_control");
    }
    expect(received).toHaveLength(1);
    unsubscribe();
    expect(hub.getSubscriberCount("bot_1")).toBe(0);
  });

  it("enforces fail-closed screenshot redaction when sensitive fields are active", () => {
    const redactor = new OpaqueLeakRedactor();
    redactor.registerMaskedTarget(42, { x: 2, y: 2, width: 4, height: 4 });

    const hub = new BotComputerStreamHub({
      getRedactor: () => redactor,
      clock: () => 1_700_000_001_000,
    });

    const blockedMissingBoxes = hub.publishFrame("bot_sec", {
      mimeType: "image/png",
      rgba: createTestRgba(16, 16),
      width: 16,
      height: 16,
      dpr: 1,
      url: "https://bank.example.com/auth",
      title: "Sign in",
    });
    expect(blockedMissingBoxes.delivered).toBe(false);
    if (!blockedMissingBoxes.delivered) {
      expect(blockedMissingBoxes.reason).toBe("E_STALE_REDACTION_COORDS");
    }
    expect(hub.getLatestFrame("bot_sec")).toBeNull();

    const blockedWrongNode = hub.publishFrame("bot_sec", {
      mimeType: "image/png",
      rgba: createTestRgba(16, 16),
      width: 16,
      height: 16,
      dpr: 1,
      url: "https://bank.example.com/auth",
      liveBoxes: [{ backendNodeId: 99, x: 2, y: 2, width: 4, height: 4 }],
    });
    expect(blockedWrongNode.delivered).toBe(false);
    if (!blockedWrongNode.delivered) {
      expect(blockedWrongNode.reason).toBe("E_STALE_REDACTION_COORDS");
    }

    let capturedRgba: Uint8Array | null = null;
    const allowed = hub.publishFrame("bot_sec", {
      mimeType: "image/png",
      rgba: createTestRgba(16, 16, 200),
      width: 16,
      height: 16,
      dpr: 1,
      url: "https://bank.example.com/auth",
      liveBoxes: [{ backendNodeId: 42, x: 2, y: 2, width: 4, height: 4 }],
      encodeRgba: (rgba) => {
        capturedRgba = rgba;
        return Buffer.from(rgba).toString("base64");
      },
    });
    expect(allowed.delivered).toBe(true);
    if (allowed.delivered) {
      expect(allowed.frame.redacted).toBe(true);
      expect(allowed.frame.maskedBoxCount).toBe(1);
    }
    expect(capturedRgba).not.toBeNull();
    const maskedPixelOffset = (3 * 16 + 3) * 4;
    expect(capturedRgba?.[maskedPixelOffset]).toBe(0);
    expect(capturedRgba?.[maskedPixelOffset + 1]).toBe(0);
    expect(capturedRgba?.[maskedPixelOffset + 2]).toBe(0);
    expect(capturedRgba?.[maskedPixelOffset + 3]).toBe(255);
    const unmaskedPixelOffset = 0;
    expect(capturedRgba?.[unmaskedPixelOffset]).toBe(200);

    expect(hub.getLatestFrame("bot_sec")).not.toBeNull();
    const blockedBadDpr = hub.publishFrame("bot_sec", {
      mimeType: "image/png",
      rgba: createTestRgba(16, 16, 200),
      width: 16,
      height: 16,
      dpr: 0,
      url: "https://bank.example.com/auth",
      liveBoxes: [{ backendNodeId: 42, x: 2, y: 2, width: 4, height: 4 }],
    });
    expect(blockedBadDpr.delivered).toBe(false);
    if (!blockedBadDpr.delivered) {
      expect(blockedBadDpr.reason).toBe("E_STALE_REDACTION_COORDS");
    }
    expect(hub.getLatestFrame("bot_sec")).toBeNull();
  });

  it("blocks frames while estop is active and streams SSE frames cleanly until aborted", async () => {
    let estopped = true;
    const hub = createBotComputerStreamHub({
      isEstopActive: () => estopped,
      clock: () => 1_700_000_002_000,
    });

    const denied = hub.publishFrame("bot_stream", {
      mimeType: "image/jpeg",
      dataBase64: Buffer.from("frame-0").toString("base64"),
      width: 64,
      height: 64,
      dpr: 1,
      url: "https://example.com",
    });
    expect(denied.delivered).toBe(false);
    if (!denied.delivered) {
      expect(denied.reason).toBe("E_ESTOP");
    }

    estopped = false;
    const abortController = new AbortController();
    const res = createComputerSseResponse({
      hub,
      botId: "bot_stream",
      signal: abortController.signal,
      heartbeatIntervalMs: 0,
    });
    expect(res.headers.get("content-type")).toContain("text/event-stream");
    expect(hub.getSubscriberCount("bot_stream")).toBe(1);

    const reader = res.body?.getReader();
    expect(reader).toBeDefined();
    if (!reader) throw new Error("Expected SSE stream reader");
    const decoder = new TextDecoder();

    const first = await reader.read();
    expect(decoder.decode(first.value)).toContain("event: status");

    hub.publishFrame("bot_stream", {
      mimeType: "image/jpeg",
      dataBase64: Buffer.from("frame-1").toString("base64"),
      width: 64,
      height: 64,
      dpr: 1,
      url: "https://example.com/page",
      title: "Live Page",
    });
    const second = await reader.read();
    const secondText = decoder.decode(second.value);
    expect(secondText).toContain("event: frame");
    expect(secondText).toContain("id: 1");
    expect(secondText).toContain("Live Page");

    abortController.abort();
    const end = await reader.read();
    expect(end.done).toBe(true);
    expect(hub.getSubscriberCount("bot_stream")).toBe(0);
  });

  it("streams over WebSocket adapter and enforces subscriber caps", () => {
    const hub = new BotComputerStreamHub({
      maxSubscribersPerBot: 2,
      clock: () => 1_700_000_003_000,
    });
    const sent: string[] = [];
    const listeners: Record<string, Array<() => void>> = { close: [], error: [] };
    const fakeWs: ComputerStreamWebSocketLike = {
      readyState: 1,
      send: (data) => sent.push(data),
      on: (event, fn) => {
        listeners[event]?.push(fn);
      },
    };

    const detach = attachComputerStreamWebSocket(hub, "bot_ws", fakeWs);
    expect(sent).toHaveLength(1);
    expect(JSON.parse(sent[0] ?? "{}").type).toBe("status");

    const unsub2 = hub.subscribe("bot_ws", () => undefined);
    expect(() => hub.subscribe("bot_ws", () => undefined)).toThrow(/E_STREAM_SUBSCRIBER_CAP/);

    hub.publishFrame("bot_ws", {
      mimeType: "image/webp",
      dataBase64: Buffer.from("webp-bytes").toString("base64"),
      width: 100,
      height: 80,
      dpr: 1,
      url: "https://example.com/ws",
    });
    expect(sent).toHaveLength(2);
    expect(JSON.parse(sent[1] ?? "{}").type).toBe("frame");

    for (const fn of listeners.close ?? []) fn();
    detach();
    unsub2();
    expect(hub.getSubscriberCount("bot_ws")).toBe(0);
  });
});
