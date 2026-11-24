import { describe, expect, it, vi } from "vitest";
import { isAllowedBrowserEgressUrl } from "../src/main/browser/policy";
import {
  RendererLifecycleController,
  type RendererWindowHandle,
} from "../src/main/renderer-lifecycle";

describe("Wave 5 desktop browser egress policy (F-19)", () => {
  it("blocks metadata, RFC1918 LAN, reserved Desk ports, credentials, and dangerous schemes", () => {
    for (const blocked of [
      "http://169.254.169.254/latest/meta-data/",
      "http://0xa9fea9fe/latest/meta-data/",
      "http://metadata.google.internal/computeMetadata/v1/",
      "http://10.0.0.1/",
      "http://172.16.0.1/",
      "http://192.168.1.5/",
      "http://100.64.0.1/",
      "http://[::ffff:169.254.169.254]/",
      "http://[::a9fe:a9fe]/",
      "http://[64:ff9b:1::1]/",
      "http://[2002:0a00:0001::1]/",
      "http://[fec0::1]/",
      "http://[fc00::1]/",
      "http://[fe80::1]/",
      "ws://169.254.169.254/stream",
      "http://service.internal/",
      "http://host.local/",
      "http://box.ts.net/",
      "http://localhost:4310/",
      "http://127.0.0.1:6768/",
      "https://user:secret@example.com/",
      "file:///etc/passwd",
      "javascript:alert(1)",
      "chrome://settings",
    ]) {
      expect(isAllowedBrowserEgressUrl(blocked), blocked).toBe(false);
    }

    for (const allowed of [
      "https://example.com/docs",
      "http://127.0.0.1:5173/",
      "http://localhost:3000/app",
      "http://[::1]:8080/",
      "about:blank",
      "data:text/html,<h1>ok</h1>",
    ]) {
      expect(isAllowedBrowserEgressUrl(allowed), allowed).toBe(true);
    }

    expect(isAllowedBrowserEgressUrl("http://127.0.0.1:4317/api/health", [4317])).toBe(false);
    expect(isAllowedBrowserEgressUrl("http://localhost:4317/api/health", [4317])).toBe(false);
    expect(isAllowedBrowserEgressUrl("ws://127.0.0.1:4317/ws", [4317])).toBe(false);
    expect(isAllowedBrowserEgressUrl("https://example.com:4317/docs", [4317])).toBe(true);
    expect(isAllowedBrowserEgressUrl("https://example.com/", [443])).toBe(true);
  });
});

describe("Wave 5 desktop E3+H1 flushState ordering (F-20)", () => {
  it("awaits MainWindow.flushState() strictly before destroying a hidden renderer and ignores intentional recycle close while tracking external close (B4)", async () => {
    const events: string[] = [];
    let destroyed = false;
    let recyclingFlag = false;
    const closedListeners: Array<() => void> = [];
    let externalCloseCount = 0;

    const handle: RendererWindowHandle = {
      isDestroyed: () => destroyed,
      isVisible: () => false,
      isFocused: () => false,
      isMinimized: () => false,
      isMaximized: () => false,
      isDevToolsOpened: () => false,
      getBounds: () => ({ x: 0, y: 0, width: 1200, height: 800 }),
      getNormalBounds: () => ({ x: 0, y: 0, width: 1200, height: 800 }),
      show: vi.fn(),
      focus: vi.fn(),
      restore: vi.fn(),
      destroy: () => {
        events.push("destroy");
        recyclingFlag = true;
        destroyed = true;
        queueMicrotask(() => {
          for (const listener of closedListeners) listener();
        });
      },
    };

    const controller = new RendererLifecycleController({
      createWindow: () => handle,
      flushState: async () => {
        events.push("flush:start");
        await Promise.resolve();
        events.push("flush:done");
      },
    });

    closedListeners.push(() => {
      if (recyclingFlag) {
        recyclingFlag = false;
        return;
      }
      externalCloseCount += 1;
      controller.onWindowClosedExternally();
    });

    controller.attachWindow(handle);
    controller.onWindowHidden();
    const res = await controller.forceRecycleIfHidden();
    await Promise.resolve();
    expect(res.recycled).toBe(true);
    expect(events).toEqual(["flush:start", "flush:done", "destroy"]);
    expect(externalCloseCount).toBe(0);

    destroyed = false;
    controller.attachWindow(handle);
    for (const listener of closedListeners) listener();
    expect(externalCloseCount).toBe(1);
    controller.dispose();
  });
});
