import { expect, it, vi } from "vitest";
import type { ProcessRow } from "../src/process/inside";
import { parseWindowsTable } from "../src/process/table";
import * as tree from "../src/process/tree";
import { endProcessesInside } from "../src/process/worktree-processes";
import { setPlatform } from "./helpers";

it("parses Windows process creation time without reading working directories", () => {
  const inventory = JSON.stringify([
    { p: 100, pp: 1, k: "133444736000000000" },
    { p: 101, pp: 1, k: "133444736000000010" },
    { p: 102, pp: 1 },
  ]);
  expect(
    parseWindowsTable(inventory).map((row) => ({
      pid: row.pid,
      cwd: row.cwd,
      windowsCreationTime: row.windowsCreationTime,
    })),
  ).toEqual([
    { pid: 100, cwd: null, windowsCreationTime: "133444736000000000" },
    { pid: 101, cwd: null, windowsCreationTime: "133444736000000010" },
    { pid: 102, cwd: null },
  ]);
});

it.each(["original", "reused before CIM", "reused before handle", "missing creation time"])(
  "ends only the worktree process generation first observed (%s)",
  async (scenario) => {
    const dir = "C:/codeden/worktrees/demo";
    const original: ProcessRow = {
      pid: 500_000,
      ppid: process.pid,
      cwd: dir,
      exe: "C:/node/node.exe",
      commandLine: null,
      startedAt: 1_700_000_000_000,
      windowsCreationTime: "133444736000000000",
    };
    const replacement = { ...original, windowsCreationTime: "133444736000000010" };
    let current: ProcessRow | undefined = scenario === "reused before CIM" ? replacement : original;
    const terminateWindowsProcess = vi.fn(async (target: tree.ProcessEntry) => {
      if (scenario === "reused before handle") current = replacement;
      if (
        !target.windowsCreationTime ||
        target.windowsCreationTime !== current?.windowsCreationTime
      )
        return null;
      current = undefined;
      return 1_700_000_010_000;
    });
    const ops: tree.KillTreeOps = {
      platform: "win32",
      isAlive: (pid) => pid === current?.pid,
      isGroupAlive: () => false,
      now: () => 1_700_000_010_000,
      sleep: async () => {},
      windowsTable: async () => (current ? [current] : []),
      posixTable: async () => [],
      signal: vi.fn(),
      terminateWindowsProcess,
    };
    const killTree = tree.killTree;
    const kill = vi
      .spyOn(tree, "killTree")
      .mockImplementation((pid, grace, verify) => killTree(pid, grace, verify, { ops }));
    const restorePlatform = setPlatform("win32");
    try {
      await endProcessesInside(dir, {
        home: dir,
        table: async () => [
          scenario === "missing creation time"
            ? { ...original, windowsCreationTime: undefined }
            : original,
        ],
      });
      if (scenario === "original" || scenario === "reused before handle") {
        expect(terminateWindowsProcess).toHaveBeenCalledExactlyOnceWith(
          original,
          expect.any(Number),
        );
      } else {
        expect(terminateWindowsProcess).not.toHaveBeenCalled();
      }
      expect(current).toEqual(
        scenario === "original"
          ? undefined
          : scenario.startsWith("reused")
            ? replacement
            : original,
      );
    } finally {
      restorePlatform();
      kill.mockRestore();
    }
  },
);
