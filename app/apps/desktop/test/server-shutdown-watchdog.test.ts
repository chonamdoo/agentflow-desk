import { spawn } from "node:child_process";
import { createServer } from "node:net";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { describe, expect, it, vi } from "vitest";
import { createShutdownWatchdog } from "../src/server/shutdown-watchdog";

function listenOnPort(port: number): Promise<void> {
  return new Promise((resolveBind, rejectBind) => {
    const srv = createServer();
    srv.once("error", rejectBind);
    srv.listen(port, "127.0.0.1", () => {
      srv.close((err) => (err ? rejectBind(err) : resolveBind()));
    });
  });
}

describe("T3-NEW-2 server shutdown watchdog and parent-IPC disconnect", () => {
  it("exits within deadline and releases listening port when parent IPC disconnects during hung shutdown", async () => {
    const moduleUrl = pathToFileURL(
      resolve(import.meta.dirname, "../src/server/shutdown-watchdog.ts"),
    ).href;
    const script = [
      'import { createServer } from "node:net";',
      `import { createShutdownWatchdog } from ${JSON.stringify(moduleUrl)};`,
      "const srv = createServer();",
      'srv.listen(0, "127.0.0.1", () => {',
      "  const addr = srv.address();",
      '  const port = typeof addr === "object" && addr ? addr.port : 0;',
      "  const watchdog = createShutdownWatchdog({",
      '    hasIpc: typeof process.send === "function",',
      "    isConnected: () => process.connected,",
      "    close: () => new Promise(() => {}),",
      "    exit: (code) => process.exit(code),",
      "    deadlineMs: 200,",
      "  });",
      '  process.on("disconnect", () => watchdog.onDisconnect());',
      "  watchdog.checkInitialConnection();",
      '  process.send?.({ type: "bound", port });',
      "});",
    ].join("\n");

    const child = spawn(process.execPath, ["--input-type=module", "-e", script], {
      stdio: ["ignore", "pipe", "pipe", "ipc"],
    });

    const boundPort = await new Promise<number>((resolvePort, rejectPort) => {
      const timer = setTimeout(() => rejectPort(new Error("child did not bind in time")), 5_000);
      child.once("error", (err) => {
        clearTimeout(timer);
        rejectPort(err);
      });
      child.on("message", (msg: { type?: string; port?: number }) => {
        if (msg?.type === "bound" && typeof msg.port === "number") {
          clearTimeout(timer);
          resolvePort(msg.port);
        }
      });
    });

    expect(boundPort).toBeGreaterThan(0);
    const startedAt = Date.now();
    child.disconnect();

    const exitCode = await new Promise<number | null>((resolveExit, rejectExit) => {
      const timer = setTimeout(() => {
        child.kill("SIGKILL");
        rejectExit(new Error("hung child did not exit within deadline"));
      }, 2_000);
      child.once("exit", (code) => {
        clearTimeout(timer);
        resolveExit(code);
      });
    });

    expect(exitCode).toBe(1);
    expect(Date.now() - startedAt).toBeLessThan(2_000);
    await expect(listenOnPort(boundPort)).resolves.toBeUndefined();
  });

  it("closes cleanly without ERR_IPC_CHANNEL_CLOSED when parent IPC disconnects during startup", async () => {
    const moduleUrl = pathToFileURL(
      resolve(import.meta.dirname, "../src/server/shutdown-watchdog.ts"),
    ).href;
    const script = [
      `import { createShutdownWatchdog } from ${JSON.stringify(moduleUrl)};`,
      'process.send?.({ type: "starting" });',
      "await new Promise((r) => setTimeout(r, 120));",
      "const send = (msg) => { if (!process.connected) return; process.send?.(msg); };",
      "const watchdog = createShutdownWatchdog({",
      '  hasIpc: typeof process.send === "function",',
      "  isConnected: () => process.connected,",
      "  close: async () => { await new Promise((r) => setTimeout(r, 30)); },",
      "  exit: (code) => process.exit(code),",
      "  deadlineMs: 500,",
      "});",
      'process.on("disconnect", () => watchdog.onDisconnect());',
      "watchdog.checkInitialConnection();",
      "if (!watchdog.isClosing) send({ type: 'ready' });",
    ].join("\n");

    const child = spawn(process.execPath, ["--input-type=module", "-e", script], {
      stdio: ["ignore", "pipe", "pipe", "ipc"],
    });
    let stderr = "";
    child.stderr?.on("data", (chunk: Buffer) => {
      stderr += chunk.toString("utf8");
    });

    await new Promise<void>((resolveStarted, rejectStarted) => {
      const timer = setTimeout(() => rejectStarted(new Error("child did not start")), 5_000);
      child.on("message", (msg: { type?: string }) => {
        if (msg?.type === "starting") {
          clearTimeout(timer);
          resolveStarted();
        }
      });
    });

    child.disconnect();

    const exitCode = await new Promise<number | null>((resolveExit, rejectExit) => {
      const timer = setTimeout(() => {
        child.kill("SIGKILL");
        rejectExit(new Error("child did not exit after startup disconnect"));
      }, 2_000);
      child.once("exit", (code) => {
        clearTimeout(timer);
        resolveExit(code);
      });
    });

    expect(exitCode).toBe(0);
    expect(stderr).not.toContain("ERR_IPC_CHANNEL_CLOSED");
  });

  it("handles startup-already-disconnected IPC, clean close, failed close, and second signal", async () => {
    vi.useFakeTimers();
    try {
      const startupExits: number[] = [];
      const startupWatchdog = createShutdownWatchdog({
        hasIpc: true,
        isConnected: () => false,
        close: () => new Promise(() => {}),
        exit: (code) => startupExits.push(code),
        deadlineMs: 100,
      });
      startupWatchdog.checkInitialConnection();
      expect(startupWatchdog.isClosing).toBe(true);
      await vi.advanceTimersByTimeAsync(100);
      expect(startupExits).toEqual([1]);

      const okExits: number[] = [];
      const okWatchdog = createShutdownWatchdog({
        hasIpc: false,
        isConnected: () => false,
        close: async () => {},
        exit: (code) => okExits.push(code),
        deadlineMs: 100,
      });
      okWatchdog.requestClose(true);
      await vi.advanceTimersByTimeAsync(0);
      expect(okExits).toEqual([0]);

      const errExits: number[] = [];
      const errors: unknown[] = [];
      const errWatchdog = createShutdownWatchdog({
        hasIpc: false,
        isConnected: () => false,
        close: async () => {
          throw new Error("boom");
        },
        exit: (code) => errExits.push(code),
        onError: (e) => errors.push(e),
        deadlineMs: 100,
      });
      errWatchdog.requestClose(false);
      await vi.advanceTimersByTimeAsync(0);
      expect(errExits).toEqual([1]);
      expect(errors).toHaveLength(1);

      const sigExits: number[] = [];
      const sigWatchdog = createShutdownWatchdog({
        hasIpc: false,
        isConnected: () => false,
        close: () => new Promise(() => {}),
        exit: (code) => sigExits.push(code),
        deadlineMs: 5_000,
      });
      sigWatchdog.onSignal("SIGTERM");
      expect(sigExits).toEqual([]);
      sigWatchdog.onSignal("SIGTERM");
      expect(sigExits).toEqual([1]);
      sigWatchdog.dispose();
    } finally {
      vi.useRealTimers();
    }
  });
});
