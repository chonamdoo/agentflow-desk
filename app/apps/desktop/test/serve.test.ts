import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ensureInstallToken, type RunningServer, startServer } from "@codeden/server";
import { expect, it, vi } from "vitest";
import { serve } from "../src/server/serve";

vi.mock("@codeden/server", { spy: true });

it("treats a signal during API shutdown as a forced exit", async () => {
  const { startServer: realStart } =
    await vi.importActual<typeof import("@codeden/server")>("@codeden/server");
  const home = mkdtempSync(join(tmpdir(), "codeden-desktop-serve-"));
  const exit = vi.spyOn(process, "exit").mockReturnValue(undefined as never);
  const on = vi.spyOn(process, "on");
  let server: RunningServer | undefined;
  let signal: (() => void) | undefined;
  vi.mocked(startServer).mockImplementation(async (options) => {
    server = await realStart({
      ...options,
      runner: false,
      onShutdownStart: () => {
        options.onShutdownStart?.();
        signal?.();
      },
    });
    return server;
  });

  try {
    await serve({ home, port: 0, fake: true });
    signal = on.mock.calls.find(([event]) => event === "SIGTERM")?.[1] as () => void;
    expect(signal).toBeTypeOf("function");
    const response = await fetch(`${server?.url}/api/shutdown`, {
      method: "POST",
      headers: { authorization: `Bearer ${ensureInstallToken(join(home, "install-token"))}` },
    });
    expect(response.status).toBe(200);
    await expect.poll(() => exit.mock.calls.at(-1)?.[0]).toBe(0);
    expect(exit.mock.calls.map(([code]) => code)).toEqual([1, 0]);
  } finally {
    for (const [event, listener] of on.mock.calls) process.off(event, listener);
    await server?.close();
    vi.restoreAllMocks();
    rmSync(home, { recursive: true, force: true });
  }
});

it("forwards tailscaleMobile flag and AFDESK_TAILSCALE_MOBILE env to startServer", async () => {
  const { startServer: realStart } =
    await vi.importActual<typeof import("@codeden/server")>("@codeden/server");
  const home = mkdtempSync(join(tmpdir(), "codeden-desktop-serve-ts-"));
  const on = vi.spyOn(process, "on");
  const servers: RunningServer[] = [];
  const capturedFlags: Array<Parameters<typeof startServer>[0]["afdeskFlags"]> = [];
  vi.mocked(startServer).mockImplementation(async (options) => {
    capturedFlags.push(options.afdeskFlags);
    const created = await realStart({
      ...options,
      runner: false,
    });
    servers.push(created);
    return created;
  });

  try {
    await serve({ home, port: 0, fake: true, tailscaleMobile: true });
    expect(capturedFlags[0]).toEqual({ tailscaleMobile: true });
    expect(servers[0]?.services.flags.tailscaleMobile).toBe(true);
    await servers.pop()?.close();

    vi.stubEnv("AFDESK_TAILSCALE_MOBILE", "1");
    await serve({ home, port: 0, fake: true });
    expect(capturedFlags[1]).toEqual({ tailscaleMobile: true });
    expect(servers[0]?.services.flags.tailscaleMobile).toBe(true);
  } finally {
    for (const [event, listener] of on.mock.calls) process.off(event, listener);
    while (servers.length > 0) await servers.pop()?.close();
    vi.unstubAllEnvs();
    vi.restoreAllMocks();
    rmSync(home, { recursive: true, force: true });
  }
});
