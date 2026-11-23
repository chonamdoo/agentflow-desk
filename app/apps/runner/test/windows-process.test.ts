import { ChildProcess, execFile } from "node:child_process";
import { uptime } from "node:os";
import { expect, it, vi } from "vitest";
import {
  terminateWindowsProcess,
  windowsProcessExitTime,
  windowsProcessRows,
} from "../src/process/windows-process";

vi.mock(import("node:child_process"), { spy: true });

vi.mock(import("node:os"), async (load) => ({
  ...(await load()),
  uptime: vi.fn(),
}));

const root = {
  pid: 100,
  ppid: 50,
  startedAt: 1_700_000_000_000,
  windowsCreationTime: "133444736000000000",
};

it.each([
  { name: "CIM inventory", run: (deadline: number) => windowsProcessRows(undefined, deadline) },
  { name: "process handle", run: (deadline: number) => terminateWindowsProcess(root, deadline) },
  { name: "exit-time lookup", run: (deadline: number) => windowsProcessExitTime(root, deadline) },
])("aborts a stalled Windows $name operation at the shared deadline", async ({ run }) => {
  const deadline = 5_000;
  const exec = vi.mocked(execFile);
  exec.mockReset().mockReturnValue(new ChildProcess());
  vi.mocked(uptime).mockReturnValue(4.25);
  vi.useFakeTimers();
  try {
    const pending = expect(run(deadline)).rejects.toThrow("Windows process operation timed out");
    const options = exec.mock.calls[0]?.[2];
    if (!options || typeof options !== "object" || !("signal" in options) || !options.signal)
      throw new Error("expected an abortable PowerShell invocation");
    await vi.advanceTimersByTimeAsync(749);
    expect(options.signal.aborted).toBe(false);
    vi.mocked(uptime).mockReturnValue(5);
    await vi.advanceTimersByTimeAsync(1);
    await pending;
    expect(options.signal.aborted).toBe(true);
    await expect(run(deadline)).rejects.toThrow("Windows process operation timed out");
    expect(exec).toHaveBeenCalledOnce();
  } finally {
    vi.useRealTimers();
  }
});

it.each([false, true])(
  "accepts a trailing CIM observation only for the same root generation (%s)",
  async (sameRoot) => {
    const exec = vi.mocked(execFile);
    exec.mockReset().mockImplementation((_file, _args, _options, callback) => {
      const rootCreation = sameRoot ? root.windowsCreationTime : "133444736020900000";
      callback?.(
        null,
        `${root.pid} ${root.ppid} ${root.windowsCreationTime}\nroot ${rootCreation} 133444736021000000`,
        "",
      );
      return new ChildProcess();
    });
    vi.mocked(uptime).mockReturnValue(2.25);

    expect(await windowsProcessRows(undefined, 5_000, root.pid)).toEqual([
      { ...root, ...(sameRoot ? { observedAt: root.startedAt + 2_100 } : {}) },
    ]);
    expect(exec).toHaveBeenCalledOnce();
  },
);
