import { ChildProcess, spawn } from "node:child_process";
import { expect, it, vi } from "vitest";
import type { ProcessEntry } from "../src/process/tree-inventory";
import { setPlatform } from "./helpers";

vi.mock(import("node:child_process"), async (load) => ({
  ...(await load()),
  spawn: vi.fn(),
}));

vi.mock(import("@codeden/providers"), async (load) => ({
  ...(await load()),
  logSpawn: vi.fn(),
}));

vi.mock(import("../src/process/windows-process"), async (load) => ({
  ...(await load()),
  windowsProcessRows: vi.fn(),
  terminateWindowsProcess: vi.fn(),
  terminateWindowsProcesses: vi.fn(),
  windowsUptimeMs: () => 40_000,
}));

it.each([
  { scenario: "original", sweep: false },
  { scenario: "reused during CIM", sweep: false },
  { scenario: "reused during CIM", sweep: true },
  { scenario: "no spawn handle", sweep: false },
  { scenario: "no spawn handle", sweep: true },
])(
  "anchors Windows killAll to the original spawn ($scenario, sweep: $sweep)",
  async ({ scenario, sweep }) => {
    const restorePlatform = setPlatform("win32");
    vi.resetModules();
    vi.useFakeTimers({ now: 1_700_000_001_000 });
    const root: ProcessEntry = {
      pid: 50_000,
      ppid: process.pid,
      startedAt: 1_700_000_000_000,
      windowsCreationTime: "133444736000000000",
    };
    const replacement = { ...root, windowsCreationTime: "133444736000000010" };
    const descendant = {
      pid: 50_001,
      ppid: root.pid,
      startedAt: 1_700_000_000_100,
      windowsCreationTime: "133444736001000000",
    };
    const runner = {
      pid: process.pid,
      ppid: 1,
      startedAt: 1_699_999_999_000,
      windowsCreationTime: "133444735990000000",
    };
    const independent = { ...root, pid: 50_002 };
    const sweepRows = sweep ? [runner, independent] : [];
    let rows = [root, descendant, ...sweepRows];
    let originalAlive = true;
    const processKill = vi.spyOn(process, "kill").mockImplementation((pid, signal) => {
      expect(signal).toBe(0);
      if (rows.some((row) => row.pid === pid)) return true;
      throw Object.assign(new Error("gone"), { code: "ESRCH" });
    });
    try {
      const { ProcessSupervisor } = await import("../src/process/supervisor");
      const { terminateWindowsProcess, terminateWindowsProcesses, windowsProcessRows } =
        await import("../src/process/windows-process");
      const inventory = vi.mocked(windowsProcessRows);
      inventory.mockReset().mockImplementation(async () => rows);
      if (scenario === "reused during CIM") {
        inventory.mockImplementationOnce(async () => {
          await Promise.resolve();
          originalAlive = false;
          rows = [replacement, descendant, ...sweepRows];
          return rows;
        });
      }
      const terminate = vi.mocked(terminateWindowsProcess);
      terminate.mockReset().mockImplementation(async (target) => {
        if (target.pid === root.pid) originalAlive = false;
        rows = rows.filter((row) => row.pid !== target.pid);
        return Date.now();
      });
      const terminateSweep = vi.mocked(terminateWindowsProcesses);
      terminateSweep.mockReset().mockImplementation(async (targets) => {
        rows = rows.filter((row) => !targets.includes(row));
        return targets.map(() => Date.now());
      });
      const child = Object.assign(new ChildProcess(), { pid: root.pid });
      const probe = vi.spyOn(child, "kill").mockImplementation((signal) => {
        expect(signal).toBe(0);
        Reflect.set(child, "killed", originalAlive);
        return originalAlive;
      });
      vi.mocked(spawn).mockReturnValue(child);
      const supervisor = new ProcessSupervisor();
      if (scenario === "no spawn handle") {
        supervisor.adopt({ pid: root.pid, label: "adopted", cwd: process.cwd() });
      } else {
        supervisor.spawn("mock-child", [], { cwd: process.cwd() });
      }

      await supervisor.killAll(sweep);

      const deadline = 45_000;
      if (scenario === "original") {
        expect(terminate.mock.calls).toEqual([
          [root, deadline],
          [descendant, deadline],
        ]);
        expect(rows).toEqual([]);
      } else {
        expect(terminate).not.toHaveBeenCalled();
        expect(rows).toEqual([
          scenario === "reused during CIM" ? replacement : root,
          descendant,
          ...(sweep ? [runner] : []),
        ]);
      }
      if (sweep) {
        expect(terminateSweep).toHaveBeenCalledExactlyOnceWith([independent], deadline);
      } else {
        expect(terminateSweep).not.toHaveBeenCalled();
      }
      if (scenario === "no spawn handle") {
        expect(inventory).toHaveBeenCalledTimes(sweep ? 1 : 0);
        expect(probe).not.toHaveBeenCalled();
      } else {
        expect(inventory).toHaveBeenCalledWith(undefined, deadline);
        expect(probe).toHaveBeenCalledExactlyOnceWith(0);
      }
      expect(processKill.mock.calls.every(([, signal]) => signal === 0)).toBe(true);
      expect(child.killed).toBe(false);
    } finally {
      processKill.mockRestore();
      vi.useRealTimers();
      restorePlatform();
    }
  },
);
