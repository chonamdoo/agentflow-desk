import { type ChildProcess, spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import type { Options, Query } from "@anthropic-ai/claude-agent-sdk";
import type { AgentEvent, SessionOptions } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { buildQueryOptions } from "../src/claude/options";
import { ClaudeSession } from "../src/claude/session";
import { shellQuote } from "../src/util/scope";

function stubSdk() {
  const launches: Options[] = [];
  let exit = () => {};
  const query = ((params: { options: Options }) => {
    launches.push(params.options);
    let finish = () => {};
    const done = new Promise<void>((resolve) => {
      finish = resolve;
    });
    exit = () => finish();
    const q = {
      [Symbol.asyncIterator]: () => ({
        next: async () => {
          await done;
          return { done: true as const, value: undefined };
        },
      }),
      setPermissionMode: async () => undefined,
      interrupt: async () => undefined,
      supportedModels: async () => [],
      supportedCommands: async () => [],
      close: () => finish(),
    };
    return q as unknown as Query;
  }) as unknown as ConstructorParameters<typeof ClaudeSession>[1]["query"];
  return { query, launches, exit: () => exit() };
}

describe("Claude worker under af scope exec", () => {
  let dir: string;
  let statusFile: string;
  let previousHome: string | undefined;
  let previousTest: string | undefined;
  const sessions: ClaudeSession[] = [];

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "claude-af-scope-"));
    statusFile = join(dir, "status.json");
    previousHome = process.env.CODEDEN_HOME;
    previousTest = process.env.AFDESK_TEST;
    process.env.CODEDEN_HOME = dir;
    process.env.AFDESK_TEST = "1";
  });

  afterEach(async () => {
    await Promise.all(sessions.splice(0).map((s) => s.close()));
    if (previousHome === undefined) delete process.env.CODEDEN_HOME;
    else process.env.CODEDEN_HOME = previousHome;
    if (previousTest === undefined) delete process.env.AFDESK_TEST;
    else process.env.AFDESK_TEST = previousTest;
    rmSync(dir, { recursive: true, force: true });
  });

  const base = (extra: Partial<SessionOptions> = {}): SessionOptions => ({
    sessionId: "s1",
    role: "agent",
    cwd: dir,
    autonomy: "auto",
    mcpServers: [],
    additionalDirectories: [],
    planMode: false,
    ...extra,
  });

  const scoped = (afPath?: string): Partial<SessionOptions> => ({
    afScope: {
      run: "run/with spaces",
      task: "t1",
      attempt: 2,
      statusFile,
      ...(afPath ? { afPath } : {}),
    },
  });

  const drainEvents = async (session: ClaudeSession, events: AgentEvent[] = []) => {
    for await (const event of session.events) events.push(event);
  };

  const open = (
    sdk: ReturnType<typeof stubSdk>,
    extra: Partial<SessionOptions>,
    onWorkerStarted?: () => void,
  ) => {
    const events: AgentEvent[] = [];
    const session = new ClaudeSession(base(extra), {
      executable: { kind: "native", path: "/bin/claude" } as never,
      query: sdk.query,
      onWorkerStarted,
    });
    sessions.push(session);
    const drained = drainEvents(session, events);
    return { session, events, drained };
  };

  it("worker is in leaf: the launcher is a private wrapper script that execs af scope exec", async () => {
    const sdk = stubSdk();
    const { session } = open(sdk, scoped("/opt/af/bin/af"));
    const wrapper = sdk.launches[0]?.pathToClaudeCodeExecutable as string;

    expect(wrapper).toContain("af-wrap-run_with_spaces-t1-2-");
    expect(statSync(dirname(wrapper)).mode & 0o777).toBe(0o700);
    expect(statSync(wrapper).mode & 0o111).not.toBe(0);
    const script = readFileSync(wrapper, "utf8");
    expect(script).toContain("exec '/opt/af/bin/af' 'scope' 'exec' '--run' 'run/with spaces'");
    expect(script).toContain("'--role' 'worker' '--task' 't1' '--attempt' '2'");
    expect(script).toContain("'/bin/claude' \"$@\"");

    await session.close();
    expect(existsSync(dirname(wrapper))).toBe(false);
  });

  it("worker path is pinned: the SDK spawn drops the runner PATH and logs the child under the session", async () => {
    const sdk = stubSdk();
    open(sdk, scoped("/opt/af/bin/af"));
    const spawnOpts = sdk.launches[0]?.spawnClaudeCodeProcess;
    expect(spawnOpts).toBeDefined();

    const controller = new AbortController();
    const child = spawnOpts?.({
      command: "/usr/bin/env",
      args: [],
      cwd: dir,
      env: { PATH: "/mutated/runner/path", KEEP_ME: "1" },
      signal: controller.signal,
    }) as unknown as ChildProcess;
    let out = "";
    child.stdout?.on("data", (chunk: Buffer) => {
      out += chunk.toString("utf8");
    });
    await new Promise<void>((resolve) => child.on("close", () => resolve()));

    expect(out).toContain("KEEP_ME=1");
    expect(out).not.toContain("/mutated/runner/path");
    const logged = readFileSync(join(dir, "spawn-log.jsonl"), "utf8")
      .split("\n")
      .filter(Boolean)
      .map((line) => JSON.parse(line) as { pid: number; session: string | null });
    expect(logged).toContainEqual(expect.objectContaining({ pid: child.pid, session: "s1" }));
  });

  it("disable proof: without a locked af path the runner PATH reaches the worker", async () => {
    const sdk = stubSdk();
    open(sdk, scoped());
    const child = sdk.launches[0]?.spawnClaudeCodeProcess?.({
      command: "/usr/bin/env",
      args: [],
      cwd: dir,
      env: { PATH: "/mutated/runner/path" },
      signal: new AbortController().signal,
    }) as unknown as ChildProcess;
    let out = "";
    child.stdout?.on("data", (chunk: Buffer) => {
      out += chunk.toString("utf8");
    });
    await new Promise<void>((resolve) => child.on("close", () => resolve()));

    expect(out).toContain("PATH=/mutated/runner/path");
  });

  it("a refusal before any turn ends the session and removes the wrapper instead of leaving it live", async () => {
    const sdk = stubSdk();
    const { events, drained } = open(sdk, scoped("/opt/af/bin/af"));
    const wrapper = sdk.launches[0]?.pathToClaudeCodeExecutable as string;
    writeFileSync(statusFile, JSON.stringify({ scope: "refused", code: "busy" }));

    sdk.exit();
    await drained;

    expect(events.some((e) => e.type === "turn.failed")).toBe(false);
    expect(existsSync(dirname(wrapper))).toBe(false);
  });

  it("a refusal during a turn fails it as scope_refused, not provider_exited", async () => {
    const sdk = stubSdk();
    const { session, events, drained } = open(sdk, scoped("/opt/af/bin/af"));
    await session.send({ text: "hello", attachments: [] });
    writeFileSync(statusFile, JSON.stringify({ scope: "refused", code: "busy" }));

    sdk.exit();
    await drained;

    const failed = events.find((e) => e.type === "turn.failed");
    expect(failed).toMatchObject({ error: { code: "scope_refused", retryable: false } });
    expect(events.some((e) => e.type === "turn.failed" && e.error.code === "provider_exited")).toBe(
      false,
    );
  });

  it("ends the worker event stream when an admitted scope dies mid-turn", async () => {
    const sdk = stubSdk();
    const onWorkerStarted = vi.fn();
    const { session, events } = open(sdk, scoped("/opt/af/bin/af"), onWorkerStarted);
    await session.send({ text: "hello", attachments: [] });
    writeFileSync(statusFile, JSON.stringify({ scope: "admitted" }));

    sdk.exit();
    await vi.waitFor(() => expect(session.events.isClosed).toBe(true));

    expect(events.find((e) => e.type === "turn.failed")).toMatchObject({
      error: { code: "provider_exited" },
    });
    expect(session.processExit?.error.code).toBe("provider_exited");
    expect(onWorkerStarted).not.toHaveBeenCalled();
  });

  it("refuses queued turns after the admitted worker exits while the AF wrapper lives", async () => {
    const sdk = stubSdk();
    const { session } = open(sdk, scoped("/opt/af/bin/af"));
    const spawnWrapper = sdk.launches[0]?.spawnClaudeCodeProcess;
    if (!spawnWrapper) throw new Error("spawner missing");
    const wrapper = spawnWrapper({
      command: process.execPath,
      args: ["-e", "process.stdin.resume()"],
      cwd: dir,
      env: {},
      signal: new AbortController().signal,
    }) as unknown as ChildProcess;
    const worker = spawn(process.execPath, ["-e", "process.stdin.resume()"], { cwd: dir });
    const wrapperExit = once(wrapper, "exit");
    const workerExit = once(worker, "exit");
    const input = { text: "queued work", attachments: [] };
    try {
      await Promise.all([once(wrapper, "spawn"), once(worker, "spawn")]);
      expect(worker.pid).not.toBe(wrapper.pid);
      writeFileSync(statusFile, JSON.stringify({ scope: "admitted", pid: worker.pid }));
      expect(session.hasLiveWorker()).toBe(true);
      worker.stdin.end();
      expect(await workerExit).toEqual([0, null]);

      expect(wrapper.exitCode).toBeNull();
      expect(session.hasLiveWorker()).toBe(false);
      await expect(session.send(input, { requireLiveWorker: true })).rejects.toMatchObject({
        code: "af_no_live_worker",
      });
    } finally {
      worker.stdin.end();
      wrapper.stdin?.end();
      await Promise.all([workerExit, wrapperExit]);
    }

    sdk.exit();
    await new Promise<void>((resolve) => setImmediate(resolve));
    await expect(session.send(input, { requireLiveWorker: true })).rejects.toMatchObject({
      code: "af_no_live_worker",
    });
    expect(sdk.launches).toHaveLength(1);
  });

  it("confirms a silent worker exit before the scoped SDK stream closes", async () => {
    const fakeAf = join(import.meta.dirname, "fixtures", "fake-af", "af");
    const provider = join(dir, "claude");
    writeFileSync(provider, "#!/bin/sh\nprintf 'worker error' >&2\nexit 7\n", { mode: 0o700 });
    const sdk = stubSdk();
    const onWorkerStarted = vi.fn();
    const session = new ClaudeSession(base(scoped(fakeAf)), {
      executable: { kind: "native", path: provider },
      query: (params) => {
        const q = sdk.query(params);
        const command = params.options?.pathToClaudeCodeExecutable;
        const spawn = params.options?.spawnClaudeCodeProcess;
        if (!command || !spawn) throw new Error("Expected the scoped worker launcher");
        const child = spawn({
          command,
          args: [],
          cwd: dir,
          env: {},
          signal: new AbortController().signal,
        });
        child.on("exit", sdk.exit);
        return q;
      },
      onWorkerStarted,
    });
    sessions.push(session);

    await drainEvents(session);
    expect(onWorkerStarted).toHaveBeenCalledTimes(1);
    expect(session.processExit?.error.detail).toBe("worker error");
  });

  it.each([false, true])(
    "observes npm JavaScript workers without protocol output (entry exists: %s)",
    async (exists) => {
      const fakeAf = join(import.meta.dirname, "fixtures", "fake-af", "af");
      const pinnedAf = join(dir, "af");
      writeFileSync(
        pinnedAf,
        `#!/bin/sh\nPATH=${shellQuote(dirname(process.execPath))} exec ${shellQuote(fakeAf)} "$@"\n`,
        { mode: 0o700 },
      );
      const script = join(dir, "claude.mjs");
      if (exists)
        writeFileSync(script, 'process.stderr.write("npm worker error"); process.exit(7);');
      const sdk = stubSdk();
      const onWorkerStarted = vi.fn();
      const protocol = vi.fn();
      const session = new ClaudeSession(base(scoped(pinnedAf)), {
        executable: { kind: "node-script", path: script, script },
        query: (params) => {
          const q = sdk.query(params);
          const command = params.options?.pathToClaudeCodeExecutable;
          const spawn = params.options?.spawnClaudeCodeProcess;
          if (!command || !spawn) throw new Error("Expected the scoped worker launcher");
          const child = spawn({
            command,
            args: [],
            cwd: dir,
            env: {},
            signal: new AbortController().signal,
          });
          const stdout = child.stdout;
          if (!stdout) throw new Error("Expected CLI stdout");
          const lines = createInterface({ input: stdout });
          q[Symbol.asyncIterator] = async function* () {
            for await (const line of lines) {
              protocol(line);
              yield JSON.parse(line);
            }
          };
          return q;
        },
        onWorkerStarted,
      });
      sessions.push(session);

      await drainEvents(session);
      expect(protocol).not.toHaveBeenCalled();
      expect(onWorkerStarted).toHaveBeenCalledTimes(exists ? 1 : 0);
      if (exists) expect(session.processExit?.error.detail).toBe("npm worker error");
      else expect(session.processExit?.error.detail).toContain("MODULE_NOT_FOUND");
    },
  );
  it("opens a regular session with the SDK's own spawn and no wrapper", () => {
    const sdk = stubSdk();
    process.env.AFDESK_TEST = "";
    open(sdk, {});
    const options = sdk.launches[0] as Options;
    expect(options.pathToClaudeCodeExecutable).toBe("/bin/claude");
    expect(options.spawnClaudeCodeProcess).toBeUndefined();
  });

  it("spawnClaudeCodeProcess drains >100KB stderr without deadlocking the child process", async () => {
    let captured = "";
    const options = buildQueryOptions({
      session: base({
        sessionId: "s-stderr",
        afScope: { run: "r1", task: "t1", attempt: 1, statusFile, afPath: "/bin/af" },
      }),
      executable: { kind: "native", path: "/bin/claude" },
      stderr: (chunk) => {
        captured += chunk;
      },
    });

    const spawner = options.spawnClaudeCodeProcess;
    expect(spawner).toBeDefined();
    if (!spawner) throw new Error("spawner missing");

    const script = `process.stderr.write("X".repeat(128 * 1024));`;
    const child = spawner({
      command: process.execPath,
      args: ["-e", script],
      cwd: dir,
      env: process.env,
      signal: new AbortController().signal,
    });

    const exitCode = await new Promise<number | null>((resolve) => child.on("exit", resolve));
    expect(exitCode).toBe(0);
    expect(captured.length).toBe(128 * 1024);
  });

  it("spawnClaudeCodeProcess ignores stderr when no handler provided so >100KB output completes cleanly", async () => {
    const options = buildQueryOptions({
      session: base({
        sessionId: "s-stderr-ignore",
        afScope: { run: "r1", task: "t1", attempt: 1, statusFile, afPath: "/bin/af" },
      }),
      executable: { kind: "native", path: "/bin/claude" },
    });

    const spawner = options.spawnClaudeCodeProcess;
    expect(spawner).toBeDefined();
    if (!spawner) throw new Error("spawner missing");

    const script = `process.stderr.write("X".repeat(128 * 1024));`;
    const child = spawner({
      command: process.execPath,
      args: ["-e", script],
      cwd: dir,
      env: process.env,
      signal: new AbortController().signal,
    });

    const exitCode = await new Promise<number | null>((resolve) => child.on("exit", resolve));
    expect(exitCode).toBe(0);
  });
});
