import { spawn } from "node:child_process";
import { EventEmitter } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { constants, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { PassThrough } from "node:stream";
import { runInNewContext } from "node:vm";
import { expect, it, vi } from "vitest";
import { ScopedWorkerLaunch } from "../src/util/worker-launch";

it.each([7, "SIGTERM"] as const)("preserves inherited stdio and worker exit %s", (exit) => {
  const command = "worker-binary";
  const args = ["test-arg"];
  const launch = new ScopedWorkerLaunch(vi.fn());
  const [node, [, script, , ...argv]] = launch.command(command, args);
  const child = Object.assign(new EventEmitter(), { kill: vi.fn() });
  const spawn = vi.fn(() => child);
  const process = Object.assign(new EventEmitter(), {
    argv: [node, ...argv],
    env: { ELECTRON_RUN_AS_NODE: "1", PATH: "/test/bin" },
    hrtime: { bigint: () => 1n },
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

it("forwards diagnostics immediately and buffers only a split witness prefix", async () => {
  const onStarted = vi.fn();
  const launch = new ScopedWorkerLaunch(onStarted);
  const proof = launch.command("worker", [])[1][4];
  if (!proof) throw new Error("Expected a worker witness prefix");
  const stderr = new PassThrough();
  const child = Object.assign(new EventEmitter(), { stderr });
  launch.observe(child);
  let output = "";
  child.stderr?.on("data", (data) => {
    output += data;
  });
  stderr.write("npm warning");
  expect(output).toBe("npm warning");
  stderr.write(proof.slice(0, 4));
  expect(output).toBe("npm warning");
  stderr.write("mismatch");
  const mismatch = `npm warning${proof.slice(0, 4)}mismatch`;
  expect(output).toBe(mismatch);
  const malformed = `${proof}s1\n\x1f`;
  stderr.write(malformed);
  expect(output).toBe(mismatch + malformed);
  expect(onStarted).not.toHaveBeenCalled();
  const expected = `${mismatch}${malformed}short error`;
  stderr.write(proof.slice(0, 4));
  stderr.write(`${proof.slice(4)}s12000000\x1fshort error`);
  expect(onStarted).toHaveBeenCalledExactlyOnceWith({ startedAtMs: 12 });
  expect(output).toBe(expected);
  stderr.end(`${proof}e15000000\x1f`);
  await launch.finished;
  expect(onStarted).toHaveBeenCalledExactlyOnceWith({ startedAtMs: 12, exitedAtMs: 15 });
  expect(output).toBe(expected);
});

it.each(["worker", "npm error", "worker spawn error", "unrelated child"] as const)(
  "observes a pinned npm bin through its worker spawn (%s)",
  async (scenario) => {
    const root = mkdtempSync(join(tmpdir(), "worker-npm-"));
    try {
      const pkg = join(root, "node_modules", "@openai", "codex");
      const entry = join(pkg, "bin", "codex.js");
      const worker =
        scenario === "unrelated child"
          ? join(root, "unrelated", "codex")
          : join(pkg, "vendor", "target", "bin", "codex");
      mkdirSync(dirname(entry), { recursive: true });
      writeFileSync(
        join(pkg, "package.json"),
        JSON.stringify({ name: "@openai/codex", type: "module", bin: { codex: "bin/codex.js" } }),
      );
      writeFileSync(
        entry,
        `#!/usr/bin/env node
import { once } from 'node:events';
import { spawn } from 'node:child_process';
process.stderr.write('npm note');
await once(process.stdin, 'data');
process.stdin.pause();
if (${JSON.stringify(scenario)} === 'npm error') {
  process.stderr.write('npm error');
  process.exit(8);
}
const file = ${JSON.stringify(worker)};
if (process.execve) process.execve(file, [file, ...process.argv.slice(2)], process.env);
const child = spawn(file, process.argv.slice(2), { stdio: 'inherit' });
child.on('error', (error) => { process.stderr.write(error.code); process.exitCode = 9; });
child.on('exit', (code) => { process.exitCode = code; });
if (${JSON.stringify(scenario)} === 'worker') {
  process.on('SIGTERM', (signal) => {
    if (child.kill(signal)) process.stderr.write('forwarded signal');
  });
  process.emit('SIGTERM', 'SIGTERM');
}
`,
        { mode: 0o700 },
      );
      if (scenario === "worker" || scenario === "unrelated child") {
        mkdirSync(dirname(worker), { recursive: true });
        writeFileSync(worker, '#!/bin/sh\nprintf \'%s:%s\' "$1" "$NODE_OPTIONS" >&2\nexit 7\n', {
          mode: 0o700,
        });
      }
      const pinned = join(root, "codex");
      symlinkSync(entry, pinned);
      const onStarted = vi.fn();
      const launch = new ScopedWorkerLaunch(onStarted);
      const [file, args] = launch.command(pinned, ["worker error"]);
      const preload = args.find((arg) => arg.startsWith("--require "));
      if (!preload) throw new Error("Expected a worker preload");
      const preloadPath = JSON.parse(preload.slice("--require ".length));
      expect(existsSync(preloadPath)).toBe(true);
      const child = spawn(file, args, {
        env: { ...process.env, NODE_OPTIONS: "--no-warnings" },
        stdio: ["pipe", "pipe", "pipe"],
      });
      const exited = new Promise((resolve) => child.once("exit", resolve));
      const exit = new Promise((resolve) => child.once("close", resolve));
      launch.observe(child);
      let stdout = "";
      let stderr = "";
      child.stdout.on("data", (data) => {
        stdout += data;
      });
      child.stderr.on("data", (data) => {
        stderr += data;
      });
      try {
        await vi.waitFor(() => expect(stderr).toBe("npm note"));
        expect(child.exitCode).toBeNull();
        expect(onStarted).not.toHaveBeenCalled();
      } finally {
        child.stdin.end("go");
        await exit;
      }
      expect(stdout).toBe("");
      expect(await exited).toBe(
        { worker: 7, "npm error": 8, "worker spawn error": 9, "unrelated child": 7 }[scenario],
      );
      expect(stderr).toBe(
        {
          worker: "npm noteworker error:--no-warnings",
          "npm error": "npm notenpm error",
          "worker spawn error": "npm noteENOENT",
          "unrelated child": "npm noteworker error:--no-warnings",
        }[scenario],
      );
      expect(onStarted).toHaveBeenCalledTimes(scenario === "worker" ? 1 : 0);
      expect(existsSync(preloadPath)).toBe(false);
      if (scenario === "worker") {
        const execution = onStarted.mock.calls[0]?.[0];
        expect(execution.startedAtMs).toBeGreaterThan(0);
        expect(execution.exitedAtMs).toBeGreaterThanOrEqual(execution.startedAtMs);
      }
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  },
);

it.each([false, true])("verifies the legacy npm bin entry (Node on PATH: %s)", async (hasNode) => {
  const root = mkdtempSync(join(tmpdir(), "worker-legacy-npm-"));
  try {
    const pkg = join(root, "node_modules", "@anthropic-ai", "claude-code");
    mkdirSync(pkg, { recursive: true });
    writeFileSync(
      join(pkg, "package.json"),
      JSON.stringify({
        name: "@anthropic-ai/claude-code",
        type: "module",
        bin: { claude: "cli.js" },
      }),
    );
    const entry = join(pkg, "cli.js");
    writeFileSync(
      entry,
      "#!/usr/bin/env node\nprocess.stderr.write('legacy worker error');\nprocess.exit(7);\n",
      { mode: 0o700 },
    );
    const pinned = join(root, "claude");
    symlinkSync(entry, pinned);
    const preload = join(root, "legacy-hooks.cjs");
    writeFileSync(preload, "require('node:module').registerHooks = undefined;");
    const onStarted = vi.fn();
    const launch = new ScopedWorkerLaunch(onStarted);
    const [file, args] = launch.command(pinned, []);
    const child = spawn(file, args, {
      env: {
        ...process.env,
        PATH: hasNode ? dirname(process.execPath) : root,
        NODE_OPTIONS: `--require "${preload}"`,
      },
      stdio: ["ignore", "pipe", "pipe"],
    });
    launch.observe(child);
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (data) => {
      stdout += data;
    });
    child.stderr.on("data", (data) => {
      stderr += data;
    });
    const exit = await new Promise((resolve) => child.once("close", resolve));
    expect(stdout).toBe("");
    expect(exit).toBe(hasNode ? 7 : 127);
    if (hasNode) expect(stderr).toBe("legacy worker error");
    else expect(stderr).toContain("node");
    expect(onStarted).toHaveBeenCalledTimes(hasNode ? 1 : 0);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

it("records the direct npm worker exit when Node cannot emit its exit event", async () => {
  const root = mkdtempSync(join(tmpdir(), "worker-signal-"));
  try {
    const script = join(root, "worker.mjs");
    writeFileSync(
      script,
      "process.stderr.write('stopping'); process.kill(process.pid, 'SIGTERM');",
    );
    const onStarted = vi.fn();
    const launch = new ScopedWorkerLaunch(onStarted);
    const [file, args] = launch.command(process.execPath, [script], false, script);
    const child = spawn(file, args, { stdio: ["ignore", "pipe", "pipe"] });
    launch.observe(child);
    let stderr = "";
    child.stderr.on("data", (data) => {
      stderr += data;
    });
    const exit = await new Promise((resolve) => {
      child.once("close", (code, signal) => resolve({ code, signal }));
    });
    expect(exit).toEqual({ code: null, signal: "SIGTERM" });
    expect(stderr).toBe("stopping");
    expect(onStarted).toHaveBeenCalledTimes(1);
    expect(onStarted.mock.calls[0]?.[0].exitedAtMs).toBeGreaterThanOrEqual(
      onStarted.mock.calls[0]?.[0].startedAtMs,
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
