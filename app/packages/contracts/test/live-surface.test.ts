import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  CreateLiveSurfaceRequest,
  decodeLiveSurfaceFrameHeader,
  isLiveSurfaceCapabilityAvailable,
  LEGACY_BROWSER_WS_PATH,
  LIVE_SURFACE_CAPABILITY_KEYS,
  LIVE_SURFACE_FRAME_HEADER_LEN,
  LIVE_SURFACE_MAX_FRAME_BYTES,
  LIVE_SURFACE_MAX_TEXT_BYTES,
  LIVE_SURFACE_TICKET_SCOPE,
  LIVE_SURFACE_WS_PATH,
  LiveSurfaceClientMessage,
  LiveSurfaceListResponse,
  LiveSurfaceServerEvent,
  LiveSurfaceState,
  LiveSurfaceTicketResponse,
  LiveSurfaceViewerMode,
  supportsLiveSurfaceBackButton,
  validateLiveSurfaceClientInput,
} from "../src";

const fixtureDir = resolve(import.meta.dirname, "../../../../design/fixtures/live-surface/v1");

function loadFixture<T>(fileName: string): T {
  return JSON.parse(readFileSync(resolve(fixtureDir, fileName), "utf8")) as T;
}

function hexToBytes(hex: string): Uint8Array {
  const bytes = new Uint8Array(hex.length / 2);
  for (let i = 0; i < hex.length; i += 2) {
    bytes[i / 2] = Number.parseInt(hex.slice(i, i + 2), 16);
  }
  return bytes;
}

describe("live-surface v1 fixtures (D21 C0)", () => {
  it("matches 01-rest-and-ticket.json contracts", () => {
    const doc = loadFixture<{
      wsPath: string;
      legacyBrowserWsPath: string;
      createValid: Array<{ name: string; request: unknown }>;
      createInvalid: Array<{ name: string; request: unknown }>;
      listResponse: unknown;
      ticketResponse: unknown;
    }>("01-rest-and-ticket.json");

    expect(doc.wsPath).toBe(LIVE_SURFACE_WS_PATH);
    expect(doc.legacyBrowserWsPath).toBe(LEGACY_BROWSER_WS_PATH);

    for (const c of doc.createValid) {
      expect(CreateLiveSurfaceRequest.safeParse(c.request).success, c.name).toBe(true);
    }
    for (const c of doc.createInvalid) {
      expect(CreateLiveSurfaceRequest.safeParse(c.request).success, c.name).toBe(false);
    }
    const list = LiveSurfaceListResponse.parse(doc.listResponse);
    expect(list.surfaces).toHaveLength(3);
    expect(list.mobileSingleSurfaceEnforced).toBe(true);

    const ticket = LiveSurfaceTicketResponse.parse(doc.ticketResponse);
    expect(ticket.ticketScope).toBe(LIVE_SURFACE_TICKET_SCOPE);

    expect(
      CreateLiveSurfaceRequest.safeParse({
        kind: "android",
        url: "http://localhost:5173",
      }).success,
    ).toBe(false);
    expect(
      CreateLiveSurfaceRequest.safeParse({
        kind: "ios",
        url: "http://localhost:5173",
      }).success,
    ).toBe(false);
    expect(
      LiveSurfaceTicketResponse.safeParse({
        ...(doc.ticketResponse as Record<string, unknown>),
        wsPath: "/ws/browser",
      }).success,
    ).toBe(false);
    expect(
      LiveSurfaceTicketResponse.safeParse({
        ...(doc.ticketResponse as Record<string, unknown>),
        wsPath: "/ws/live-surface-evil",
      }).success,
    ).toBe(false);
    expect(
      LiveSurfaceTicketResponse.safeParse({
        ...(doc.ticketResponse as Record<string, unknown>),
        wsPath: "/ws/live-surface",
      }).success,
    ).toBe(true);
  });

  it("matches 02-ws-control-and-input.json messages and input validation", () => {
    const doc = loadFixture<{
      maxTextBytes: number;
      clientMessagesValid: Array<{ name: string; message: unknown }>;
      clientMessagesInvalidSyntax: Array<{ name: string; message: unknown }>;
      clientInputsInvalidValidation: Array<{ name: string; message: unknown }>;
      serverEvents: Array<{ name: string; event: unknown }>;
    }>("02-ws-control-and-input.json");

    expect(doc.maxTextBytes).toBe(LIVE_SURFACE_MAX_TEXT_BYTES);
    for (const c of doc.clientMessagesValid) {
      expect(validateLiveSurfaceClientInput(c.message).ok, c.name).toBe(true);
    }
    for (const c of doc.clientMessagesInvalidSyntax) {
      expect(LiveSurfaceClientMessage.safeParse(c.message).success, c.name).toBe(false);
    }
    for (const c of doc.clientInputsInvalidValidation) {
      expect(validateLiveSurfaceClientInput(c.message).ok, c.name).toBe(false);
    }
    expect(
      validateLiveSurfaceClientInput({
        type: "input",
        inputId: "inp-too-long",
        controlEpoch: 1,
        action: { kind: "text", text: "a".repeat(LIVE_SURFACE_MAX_TEXT_BYTES + 1) },
      }).ok,
    ).toBe(false);

    for (const e of doc.serverEvents) {
      expect(LiveSurfaceServerEvent.safeParse(e.event).success, e.name).toBe(true);
    }

    expect(
      LiveSurfaceClientMessage.safeParse({
        type: "input",
        inputId: "inp-swp-no-duration",
        controlEpoch: 3,
        action: {
          kind: "swipe",
          start: { x: 0.2, y: 0.8 },
          end: { x: 0.2, y: 0.2 },
        },
      }).success,
    ).toBe(false);
    expect(
      LiveSurfaceClientMessage.safeParse({
        type: "configure",
        scale: 0.09,
      }).success,
    ).toBe(false);
    expect(
      LiveSurfaceClientMessage.safeParse({
        type: "configure",
        scale: 0.1,
      }).success,
    ).toBe(true);
    expect(
      LiveSurfaceClientMessage.safeParse({
        type: "pause",
        reason: "custom_reason",
      }).success,
    ).toBe(false);
    expect(
      LiveSurfaceClientMessage.safeParse({
        type: "pause",
        reason: "collapsed",
      }).success,
    ).toBe(true);
  });

  it("matches 03-states-and-fencing.json kinds, viewer modes, and state schema", () => {
    const doc = loadFixture<{
      surfaceKinds: Array<{
        kind: "android" | "ios" | "chrome";
        supportsBackButton: boolean;
      }>;
      viewerModes: string[];
      transitions: {
        allowed: Array<{ from: string; to: string }>;
        rejected: Array<{ from: string; to: string }>;
      };
    }>("03-states-and-fencing.json");

    for (const k of doc.surfaceKinds) {
      expect(supportsLiveSurfaceBackButton(k.kind)).toBe(k.supportsBackButton);
    }
    expect(doc.viewerModes).toEqual([...LiveSurfaceViewerMode.options]);
    for (const t of [...doc.transitions.allowed, ...doc.transitions.rejected]) {
      expect(LiveSurfaceState.parse(t.from)).toBe(t.from);
      expect(LiveSurfaceState.parse(t.to)).toBe(t.to);
    }
  });

  it("matches 04-access-control-and-capabilities.json capability keys and fail-closed default", () => {
    const doc = loadFixture<{ capabilities: string[] }>("04-access-control-and-capabilities.json");
    expect(doc.capabilities).toEqual([...LIVE_SURFACE_CAPABILITY_KEYS]);
    expect(isLiveSurfaceCapabilityAvailable(undefined, "live.surface")).toBe(false);
    expect(
      isLiveSurfaceCapabilityAvailable(
        { items: { "live.surface": { state: "available" } } },
        "live.surface",
      ),
    ).toBe(false);
    expect(
      isLiveSurfaceCapabilityAvailable(
        { schema: 2, items: { "live.surface": { state: "available" } } },
        "live.surface",
      ),
    ).toBe(false);
    expect(
      isLiveSurfaceCapabilityAvailable(
        { schema: 1, items: { "live.surface": { state: "available" } } },
        "live.surface",
      ),
    ).toBe(true);
    expect(
      isLiveSurfaceCapabilityAvailable(
        { schema: 1, items: { "live.android": { state: "available" } } },
        "live.android",
      ),
    ).toBe(false);
    expect(
      isLiveSurfaceCapabilityAvailable(
        {
          schema: 1,
          items: {
            "live.surface": { state: "available" },
            "live.android": { state: "available" },
          },
        },
        "live.android",
      ),
    ).toBe(true);
    expect(
      isLiveSurfaceCapabilityAvailable(
        {
          schema: 1,
          items: {
            "live.surface": { state: "available" },
            "live.remote_control": { state: "available" },
          },
        },
        "live.remote_control",
      ),
    ).toBe(false);
    expect(
      isLiveSurfaceCapabilityAvailable(
        {
          schema: 1,
          items: {
            "live.surface": { state: "available" },
            "live.ios": { state: "available" },
            "live.remote_control": { state: "available" },
          },
        },
        "live.remote_control",
      ),
    ).toBe(true);
  });

  it("decodes 05-binary-frame-header.json valid and invalid AFLS headers", () => {
    const doc = loadFixture<{
      validHeaders: Array<{ name: string; header: Record<string, unknown>; hex: string }>;
      invalidHeaders: Array<{ name: string; hex: string }>;
    }>("05-binary-frame-header.json");

    for (const v of doc.validHeaders) {
      const payload = new Uint8Array([0xff, 0xd8, 0xff]);
      const headerBytes = hexToBytes(v.hex);
      const full = new Uint8Array(headerBytes.length + payload.length);
      full.set(headerBytes, 0);
      full.set(payload, headerBytes.length);
      const res = decodeLiveSurfaceFrameHeader(full);
      expect(res.ok, v.name).toBe(true);
      if (res.ok) {
        expect(res.header).toEqual(v.header);
        expect(Array.from(res.payload)).toEqual(Array.from(payload));
      }
    }
    for (const inv of doc.invalidHeaders) {
      const res = decodeLiveSurfaceFrameHeader(hexToBytes(inv.hex));
      expect(res.ok, inv.name).toBe(false);
    }

    const validHeader = hexToBytes(doc.validHeaders[0]?.hex ?? "");
    expect(validHeader.byteLength).toBe(LIVE_SURFACE_FRAME_HEADER_LEN);

    const emptyPayloadRes = decodeLiveSurfaceFrameHeader(validHeader);
    expect(emptyPayloadRes).toEqual({ ok: false, error: "empty_payload" });

    const maxValidFrame = new Uint8Array(
      LIVE_SURFACE_FRAME_HEADER_LEN + LIVE_SURFACE_MAX_FRAME_BYTES,
    );
    maxValidFrame.set(validHeader, 0);
    maxValidFrame[LIVE_SURFACE_FRAME_HEADER_LEN] = 0xff;
    const maxValidRes = decodeLiveSurfaceFrameHeader(maxValidFrame);
    expect(maxValidRes.ok).toBe(true);
    if (maxValidRes.ok) {
      expect(maxValidRes.payload.byteLength).toBe(LIVE_SURFACE_MAX_FRAME_BYTES);
    }

    const tooLargeFrame = new Uint8Array(
      LIVE_SURFACE_FRAME_HEADER_LEN + LIVE_SURFACE_MAX_FRAME_BYTES + 1,
    );
    tooLargeFrame.set(validHeader, 0);
    const tooLargeRes = decodeLiveSurfaceFrameHeader(tooLargeFrame);
    expect(tooLargeRes).toEqual({ ok: false, error: "frame_too_large" });
  });
});
