import { EventEmitter } from "node:events";
import { constants } from "node:os";
import { runInNewContext } from "node:vm";
import { expect, it, vi } from "vitest";
import { ScopedWorkerLaunch } from "../src/util/worker-launch";

it.each([7, "SIGTERM"] as const)("preserves inherited stdio and worker exit %s", (exit) => {
  const command = "worker-binary";
  const args = ["test-arg"];
  const launch = new ScopedWorkerLaunch(vi.fn(), true);
  const [node, [, script, , ...argv]] = launch.command(command, args);
  const child = Object.assign(new EventEmitter(), { kill: vi.fn() });
  const spawn = vi.fn(() => child);
  const process = Object.assign(new EventEmitter(), {
    argv: [node, ...argv],
    env: { ELECTRON_RUN_AS_NODE: "1", PATH: "/test/bin" },
    pid: 42,
    exitCode: undefined,
    kill: vi.fn(),
  });
  runInNewContext(script ?? "", {
    process,
    require: (id: string) =>
      ({
        "node:child_process": { spawn },
        "node:fs": { writeSync: vi.fn() },
        "node:os": { constants },
      })[id],
  });

  expect(spawn).toHaveBeenCalledExactlyOnceWith(command, args, {
    env: { PATH: "/test/bin" },
    stdio: "inherit",
  });
  process.emit("SIGTERM");
  expect(child.kill).not.toHaveBeenCalled();
  const signal = typeof exit === "string" ? exit : null;
  child.emit("exit", signal ? null : exit, signal);
  expect(process.exitCode).toBe(signal ? 128 + constants.signals[signal] : exit);
  if (signal) expect(process.kill).toHaveBeenCalledExactlyOnceWith(process.pid, signal);
  else expect(process.kill).not.toHaveBeenCalled();
});
