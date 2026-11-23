import { beforeEach, describe, expect, it, vi } from "vitest";
import * as windowsProcess from "../src/process/windows-process";

/**
 * Issue #318: the runner's one shared Chromium holds every session's context, so it must not
 * open a CDP port anyone on loopback can attach to. Playwright drives it over a pipe; the
 * launch must not add a TCP debugging port next to it.
 */
type LaunchCall = { args?: string[]; ignoreDefaultArgs?: unknown };
const launches = vi.hoisted(() => [] as LaunchCall[]);

vi.mock("playwright-core", () => ({
  chromium: {
    launch: vi.fn(async (options: LaunchCall) => {
      launches.push(options);
      return {
        newBrowserCDPSession: async () => {
          throw new Error("no CDP session in this test");
        },
        close: async () => undefined,
      };
    }),
    executablePath: () => "",
  },
}));

const { captureWindowsBrowserProcess, launchChromium } = await import("../src/browser/launcher");

describe("launchChromium arguments", () => {
  beforeEach(() => {
    launches.length = 0;
  });

  it("opens no TCP debugging port and keeps Playwright's pipe", async () => {
    const launched = await launchChromium({ executablePath: "chromium-under-test" });
    expect(launched).toMatchObject({ channel: "executable", pid: null });
    expect(launched).not.toHaveProperty("cdpUrl");
    expect(launches).toHaveLength(1);
    for (const { args = [], ignoreDefaultArgs } of launches) {
      expect(args.filter((a) => a.startsWith("--remote-debugging-port"))).toEqual([]);
      expect(args.filter((a) => a.startsWith("--remote-debugging-address"))).toEqual([]);
      // Playwright adds --remote-debugging-pipe itself; dropping its defaults would lose it.
      expect(ignoreDefaultArgs).toBeUndefined();
    }
  });

  it("never adds a debugging port for an installed channel either", async () => {
    await launchChromium({ channels: ["msedge"] });
    expect(launches).toHaveLength(1);
    expect(launches[0]?.args?.some((a) => a.startsWith("--remote-debugging"))).toBe(false);
  });
});

it.each(["owned", "unrelated", "CIM failure", "pipe closed"])(
  "captures a Windows browser identity only while its original pipe responds (%s)",
  async (scenario) => {
    const row = {
      pid: 500_000,
      ppid: scenario === "unrelated" ? 1 : process.pid,
      startedAt: 1_700_000_000_000,
      windowsCreationTime: "133444736000000000",
    };
    const inventory = vi
      .spyOn(windowsProcess, "windowsProcessRows")
      .mockImplementation(async () => {
        if (scenario === "CIM failure") throw new Error("CIM unavailable");
        return [row];
      });
    const send = vi.fn(async () => {
      if (scenario === "pipe closed") throw new Error("disconnected");
      return { product: "Chromium" };
    });
    try {
      expect(await captureWindowsBrowserProcess(row.pid, { send })).toEqual(
        scenario === "owned" ? row : undefined,
      );
      expect(inventory).toHaveBeenCalledExactlyOnceWith(row.pid);
      if (scenario === "owned" || scenario === "pipe closed") {
        expect(send).toHaveBeenCalledExactlyOnceWith("Browser.getVersion");
        expect(inventory.mock.invocationCallOrder[0]).toBeLessThan(
          send.mock.invocationCallOrder[0] as number,
        );
      } else {
        expect(send).not.toHaveBeenCalled();
      }
    } finally {
      inventory.mockRestore();
    }
  },
);
