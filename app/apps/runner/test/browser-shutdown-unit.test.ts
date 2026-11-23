import type { Browser } from "playwright-core";
import { expect, it, vi } from "vitest";
import { BrowserManager } from "../src/browser/manager";
import * as tree from "../src/process/tree";

it.each(["owned", "reused", "CIM failure", "no launch identity"])(
  "uses the launch-time Windows identity after browser close (%s)",
  async (scenario) => {
    const root = {
      pid: 500_000,
      ppid: process.pid,
      startedAt: 1_700_000_000_000,
      windowsCreationTime: "133444736000000000",
    };
    const reused = { ...root, windowsCreationTime: "133444736000001000" };
    let rows = [root];
    const close = vi.fn(async () => {
      if (scenario === "reused") rows = [reused];
    });
    const terminateWindowsProcess = vi.fn(async () => {
      rows = [];
      return 1_700_000_001_000;
    });
    const ops: tree.KillTreeOps = {
      platform: "win32",
      isAlive: (pid) => rows.some((row) => row.pid === pid),
      isGroupAlive: () => false,
      now: () => 1_700_000_001_000,
      sleep: async () => {},
      windowsTable: async () => {
        expect(close).toHaveBeenCalledOnce();
        if (scenario === "CIM failure") throw new Error("CIM unavailable");
        return rows;
      },
      posixTable: async () => [],
      terminateWindowsProcess,
      killProcess: vi.fn(),
      signal: vi.fn(),
    };
    const killTree = tree.killTree;
    const kill = vi
      .spyOn(tree, "killTree")
      .mockImplementation((pid, grace, verify) => killTree(pid, grace, verify, { ops }));
    const alive = vi.spyOn(tree, "isAlive").mockImplementation(ops.isAlive);
    vi.useFakeTimers();
    try {
      const manager = new BrowserManager({
        stream: vi.fn(),
        launch: async () => ({
          browser: { close, on: vi.fn() } as unknown as Browser,
          channel: "chrome",
          pid: root.pid,
          windowsIdentity: scenario === "no launch identity" ? undefined : root,
        }),
      });
      await manager.ensureBrowser();
      await manager.shutdown();
      expect(close).toHaveBeenCalledOnce();
      expect(kill).toHaveBeenCalledTimes(scenario === "no launch identity" ? 0 : 1);
      expect(ops.killProcess).not.toHaveBeenCalled();
      if (scenario === "owned") {
        expect(terminateWindowsProcess).toHaveBeenCalledExactlyOnceWith(root, 1_700_000_006_000);
      } else {
        expect(terminateWindowsProcess).not.toHaveBeenCalled();
      }
      expect(rows).toEqual(scenario === "owned" ? [] : [scenario === "reused" ? reused : root]);
    } finally {
      vi.useRealTimers();
      alive.mockRestore();
      kill.mockRestore();
    }
  },
);
