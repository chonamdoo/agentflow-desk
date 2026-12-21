import { afterEach, describe, expect, it, vi } from "vitest";
import { createFetcher } from "@/lib/api/http";
import {
  ElementActionRequestSchema,
  httpMobileQaApi,
  isValidAndroidPackage,
} from "@/lib/api/mobile-qa-api";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

const SAMPLE_NODE = {
  text: "Sign in",
  contentDesc: "Sign in button",
  resourceId: "com.example.app:id/sign_in",
  className: "android.widget.Button",
  packageName: "com.example.app",
  bounds: { left: 10, top: 20, right: 110, bottom: 80, centerX: 60, centerY: 50 },
  clickable: true,
  enabled: true,
  focused: false,
  scrollable: false,
};

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("mobile-qa-api", () => {
  it("validates Android package identifiers", () => {
    expect(isValidAndroidPackage("com.example.app")).toBe(true);
    expect(isValidAndroidPackage("a.b")).toBe(true);
    expect(isValidAndroidPackage("invalid")).toBe(false);
    expect(isValidAndroidPackage("com.example..bad")).toBe(false);
    expect(isValidAndroidPackage("../escape")).toBe(false);
  });

  it("rejects empty selector and non-ASCII input text before network call", () => {
    expect(
      ElementActionRequestSchema.safeParse({
        action: "tap",
        selector: {},
      }).success,
    ).toBe(false);

    expect(
      ElementActionRequestSchema.safeParse({
        action: "input",
        selector: { resourceId: "com.example.app:id/input" },
        inputText: "한글입력",
      }).success,
    ).toBe(false);

    expect(
      ElementActionRequestSchema.safeParse({
        action: "wait",
        selector: { text: "Ready" },
        timeoutMs: 99_999,
      }).success,
    ).toBe(false);
  });

  it("calls hierarchy, all 5 element actions, baseline, compare, and path-based framestats", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
        calls.push({ url, method, body });

        if (url.endsWith("/hierarchy")) {
          return jsonResponse({
            deviceId: "emulator-5554",
            nodeCount: 1,
            truncated: false,
            nodes: [SAMPLE_NODE],
            isAfRunDone: false,
          });
        }
        if (url.endsWith("/element-action")) {
          const action = (body as { action: string }).action;
          if (action === "tap" || action === "input") {
            return jsonResponse({
              ok: true,
              deviceId: "emulator-5554",
              action,
              matched: SAMPLE_NODE,
              tapped: { x: 60, y: 50 },
              isAfRunDone: false,
            });
          }
          if (action === "wait") {
            return jsonResponse({
              ok: true,
              deviceId: "emulator-5554",
              action: "wait",
              matched: SAMPLE_NODE,
              attempts: 2,
              isAfRunDone: false,
            });
          }
          if (action === "scroll") {
            return jsonResponse({
              ok: true,
              deviceId: "emulator-5554",
              action: "scroll",
              matched: SAMPLE_NODE,
              swipes: 3,
              isAfRunDone: false,
            });
          }
          return jsonResponse({
            ok: true,
            deviceId: "emulator-5554",
            action: "launch_app",
            package: "com.example.app",
            activity: ".MainActivity",
            isAfRunDone: false,
          });
        }
        if (url.endsWith("/baseline")) {
          return jsonResponse({
            ok: true,
            deviceId: "emulator-5554",
            capturedAtMs: 1_700_000_000_000,
            screenshotBytes: 4096,
            nodeCount: 1,
            truncated: false,
            isAfRunDone: false,
          });
        }
        if (url.endsWith("/compare")) {
          return jsonResponse({
            deviceId: "emulator-5554",
            baselineCapturedAtMs: 1_700_000_000_000,
            comparedAtMs: 1_700_000_005_000,
            pixelThreshold: 0.01,
            pixelChangeRatio: 0.025,
            changedPixels: 250,
            totalPixels: 10_000,
            dimensionsChanged: false,
            baselineWidth: 100,
            baselineHeight: 100,
            currentWidth: 100,
            currentHeight: 100,
            addedCount: 1,
            removedCount: 0,
            addedElements: [SAMPLE_NODE],
            removedElements: [],
            isAfRunDone: false,
          });
        }
        if (url.includes("/framestats/com.example.app")) {
          return jsonResponse({
            deviceId: "emulator-5554",
            package: "com.example.app",
            hasFrames: false,
            status: "no_frames_recorded",
            totalFrames: 0,
            jankyFrames: 0,
            jankRatio: 0,
            p50Ms: 0,
            p90Ms: 0,
            p95Ms: 0,
            p99Ms: 0,
            maxMs: 0,
            avgMs: 0,
            isAfRunDone: false,
          });
        }
        return jsonResponse({ error: "unexpected" }, 500);
      }),
    );

    const api = httpMobileQaApi(createFetcher("http://127.0.0.1:4318"));

    const h = await api.getMobileHierarchy("android", "emulator-5554");
    expect(h.isAfRunDone).toBe(false);
    expect(h.nodes).toHaveLength(1);

    const tap = await api.performMobileElementAction("android", "emulator-5554", {
      action: "tap",
      selector: { resourceId: "com.example.app:id/sign_in" },
    });
    expect(tap.action).toBe("tap");

    const input = await api.performMobileElementAction("android", "emulator-5554", {
      action: "input",
      selector: { resourceId: "com.example.app:id/sign_in" },
      inputText: "hello",
    });
    expect(input.action).toBe("input");

    const wait = await api.performMobileElementAction("android", "emulator-5554", {
      action: "wait",
      selector: { text: "Sign in" },
      timeoutMs: 3000,
      pollIntervalMs: 250,
    });
    expect(wait.action === "wait" && wait.attempts).toBe(2);

    const scroll = await api.performMobileElementAction("android", "emulator-5554", {
      action: "scroll",
      selector: { text: "Sign in" },
      direction: "down",
      maxSwipes: 4,
    });
    expect(scroll.action === "scroll" && scroll.swipes).toBe(3);

    const launch = await api.performMobileElementAction("android", "emulator-5554", {
      action: "launch_app",
      package: "com.example.app",
      activity: ".MainActivity",
    });
    expect(launch.action === "launch_app" && launch.activity).toBe(".MainActivity");

    const baseline = await api.captureMobileBaseline("android", "emulator-5554");
    expect(baseline.screenshotBytes).toBe(4096);

    const compare = await api.compareMobileBaseline("android", "emulator-5554");
    expect(compare.addedCount).toBe(1);

    const stats = await api.getMobileFrameStats("android", "emulator-5554", "com.example.app");
    expect(stats.status).toBe("no_frames_recorded");
    expect(stats.hasFrames).toBe(false);

    expect(
      calls.some((c) =>
        c.url.endsWith("/api/qa/mobile/devices/android/emulator-5554/framestats/com.example.app"),
      ),
    ).toBe(true);
  });
});
