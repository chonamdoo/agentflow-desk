import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type RunningServer, startServer } from "@codeden/server";
import { expect, it, vi } from "vitest";
import { parseCli } from "../src/args";
import { runCommand } from "../src/commands";

vi.mock("@codeden/server", { spy: true });

it.each(["SIGINT", "SIGTERM"] as const)("exits 1 when closing after %s fails", async (signal) => {
  vi.stubEnv("CODEDEN_LOGIN_SHELL", "0");
  const home = mkdtempSync(join(tmpdir(), "codeden-cli-close-"));
  const exit = vi.spyOn(process, "exit").mockReturnValue(undefined as never);
  const on = vi.spyOn(process, "on");
  const log = vi.spyOn(console, "log").mockImplementation(() => {});
  const args = ["--home", home, "--no-open"];
  const close = vi.fn().mockRejectedValue(new Error("close failed"));
  vi.mocked(startServer).mockResolvedValue({
    close,
    network: { enabled: false },
  } as unknown as RunningServer);

  try {
    void runCommand(args, parseCli(args));
    await expect.poll(() => on.mock.calls.some(([event]) => event === signal)).toBe(true);
    const handler = on.mock.calls.find(([event]) => event === signal)?.[1];
    handler?.(signal);
    handler?.(signal);
    expect(close).toHaveBeenCalledOnce();
    expect(log).toHaveBeenCalledWith(`Received ${signal}; stopping the server.`);
    await expect.poll(() => exit.mock.calls.at(-1)?.[0]).toBe(1);
  } finally {
    for (const [event, listener] of on.mock.calls) process.off(event, listener);
    vi.unstubAllEnvs();
    vi.restoreAllMocks();
    rmSync(home, { recursive: true, force: true });
  }
});

it("forwards --tailscale-mobile to startServer afdeskFlags", async () => {
  vi.stubEnv("CODEDEN_LOGIN_SHELL", "0");
  const home = mkdtempSync(join(tmpdir(), "codeden-cli-ts-"));
  const on = vi.spyOn(process, "on");
  vi.spyOn(console, "log").mockImplementation(() => {});
  const args = ["--home", home, "--no-open", "--tailscale-mobile"];
  const startServerMock = vi.mocked(startServer);
  startServerMock.mockClear();
  startServerMock.mockResolvedValue({
    url: "http://127.0.0.1:4317",
    launchUrl: "http://127.0.0.1:4317/?token=t",
    close: vi.fn().mockResolvedValue(undefined),
    network: { enabled: false, addresses: () => [] },
  } as unknown as RunningServer);

  try {
    void runCommand(args, parseCli(args));
    await expect.poll(() => startServerMock.mock.calls.length).toBe(1);
    expect(startServerMock.mock.calls[0]?.[0]?.afdeskFlags).toEqual({ tailscaleMobile: true });
  } finally {
    for (const [event, listener] of on.mock.calls) process.off(event, listener);
    vi.unstubAllEnvs();
    vi.restoreAllMocks();
    rmSync(home, { recursive: true, force: true });
  }
});
