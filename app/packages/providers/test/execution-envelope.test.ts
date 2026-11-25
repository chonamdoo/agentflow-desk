import type { ChildProcess } from "node:child_process";
import { EventEmitter } from "node:events";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { Options, Query } from "@anthropic-ai/claude-agent-sdk";
import type { AfScope, AgentEvent, SessionOptions } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProviderSessionError } from "../src/adapter";
import { ClaudeSession, DEFAULT_CLAUDE_INIT_TIMEOUT_MS } from "../src/claude/session";
import { OpenCodeAdapter } from "../src/opencode/adapter";
import { agentEnv, isAllowedAgentEnvKey } from "../src/util/agent-env";
import {
  DEFAULT_KILL_GRACE_MS,
  isOwnedProcessGroup,
  killTree,
  runCommand,
  spawnResolved,
} from "../src/util/exec";
import {
  asExecutablePath,
  assertScopeSupported,
  buildProviderEnv,
  isPinnedAfPath,
  SCOPE_TIER_BY_PROVIDER,
  scopeTierForProvider,
  spawnPreparedProcess,
  spawnWithEnvelope,
  stripPathIfPinned,
} from "../src/util/execution-envelope";

const tempDirs: string[] = [];
const sessions: ClaudeSession[] = [];
const children: ChildProcess[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function makeScope(dir: string, afPath?: string): AfScope {
  return {
    run: "run-envelope",
    task: "t1",
    attempt: 1,
    statusFile: join(dir, "status.json"),
    ...(afPath ? { afPath } : {}),
  };
}

function baseSessionOptions(dir: string, extra: Partial<SessionOptions> = {}): SessionOptions {
  return {
    sessionId: "s-envelope",
    role: "agent",
    cwd: dir,
    autonomy: "auto",
    mcpServers: [],
    additionalDirectories: [],
    planMode: false,
    ...extra,
  };
}

function isPidAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}

afterEach(async () => {
  vi.restoreAllMocks();
  await Promise.all(sessions.splice(0).map((s) => s.close()));
  for (const child of children.splice(0)) {
    try {
      killTree(child, { graceMs: 100 });
    } catch {}
  }
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

describe("execution envelope scope governance", () => {
  it("classifies all known providers into scoped, unscoped, or external tiers", () => {
    expect(SCOPE_TIER_BY_PROVIDER).toEqual({
      claude: "scoped",
      codex: "scoped",
      gemini: "unscoped",
      cursor: "unscoped",
      grok: "unscoped",
      opencode: "unscoped",
      "generic-acp": "unscoped",
      agy: "external",
    });
    expect(scopeTierForProvider("claude")).toBe("scoped");
    expect(scopeTierForProvider("codex")).toBe("scoped");
    expect(scopeTierForProvider("agy")).toBe("external");
    expect(scopeTierForProvider("unknown-provider")).toBe("unscoped");
  });

  it("fails closed with ProviderSessionError(unsupported, setup) when afScope is passed to non-scoped providers", () => {
    const dir = makeTempDir("af-env-scope-");
    const scope = makeScope(dir, "/opt/af/bin/af");

    expect(() => assertScopeSupported("claude", "scoped", scope)).not.toThrow();
    expect(() => assertScopeSupported("codex", "scoped", scope)).not.toThrow();
    expect(() => assertScopeSupported("opencode", "unscoped", undefined)).not.toThrow();
    expect(() => assertScopeSupported("agy", "external", undefined)).toThrow(ProviderSessionError);
    expect(() => assertScopeSupported("AGY", "unscoped", undefined)).toThrow(ProviderSessionError);
    expect(() => assertScopeSupported("unknown-provider", "scoped", scope)).toThrow(
      ProviderSessionError,
    );

    for (const [providerId, tier] of [
      ["gemini", "unscoped"],
      ["cursor", "unscoped"],
      ["grok", "unscoped"],
      ["opencode", "unscoped"],
      ["generic-acp", "unscoped"],
      ["agy", "external"],
      ["custom-acp", "unscoped"],
    ] as const) {
      let caught: unknown;
      try {
        assertScopeSupported(providerId, tier, scope);
      } catch (error) {
        caught = error;
      }
      expect(caught).toBeInstanceOf(ProviderSessionError);
      expect(caught).toMatchObject({ code: "unsupported", kind: "setup" });
    }

    expect(() => assertScopeSupported("gemini", "scoped", scope)).toThrow(ProviderSessionError);
    expect(() => assertScopeSupported("agy", "scoped", scope)).toThrow(ProviderSessionError);
  });

  it("blocks OpenCodeAdapter.openSession fail-closed when afScope is provided", async () => {
    const dir = makeTempDir("af-opencode-scope-");
    const adapter = new OpenCodeAdapter({
      executable: { kind: "native", path: "/nonexistent/opencode" },
    });
    await expect(
      adapter.openSession(baseSessionOptions(dir, { afScope: makeScope(dir) })),
    ).rejects.toMatchObject({
      name: "ProviderSessionError",
      code: "unsupported",
      kind: "setup",
    });
  });

  it("supports optional native af-provider-exec fast-path and deterministic TS fallback", () => {
    const dir = makeTempDir("af-native-helper-");
    const scope = makeScope(dir);

    expect(() =>
      assertScopeSupported("claude", "scoped", scope, {
        nativeExecPath: join(dir, "missing-af-provider-exec"),
      }),
    ).not.toThrow();
    expect(() =>
      assertScopeSupported("opencode", "unscoped", scope, {
        nativeExecPath: join(dir, "missing-af-provider-exec"),
      }),
    ).toThrow(ProviderSessionError);

    if (process.platform !== "win32") {
      const fakeHelper = join(dir, "af-provider-exec");
      writeFileSync(
        fakeHelper,
        '#!/bin/sh\nprintf \'{"code":"unsupported","message":"native policy blocked"}\'\nexit 1\n',
        { mode: 0o755 },
      );
      chmodSync(fakeHelper, 0o755);

      let caught: unknown;
      try {
        assertScopeSupported("claude", "scoped", scope, { nativeExecPath: fakeHelper });
      } catch (error) {
        caught = error;
      }
      expect(caught).toBeInstanceOf(ProviderSessionError);
      expect(caught).toMatchObject({
        code: "unsupported",
        kind: "setup",
        message: "native policy blocked",
      });

      const counterFile = join(dir, "native-count.txt");
      const countingHelper = join(dir, "af-provider-exec-count");
      writeFileSync(
        countingHelper,
        `#!/bin/sh\necho x >> ${JSON.stringify(counterFile)}\nexit 0\n`,
        { mode: 0o755 },
      );
      chmodSync(countingHelper, 0o755);
      assertScopeSupported("claude", "scoped", scope, { nativeExecPath: countingHelper });
      assertScopeSupported("claude", "scoped", scope, { nativeExecPath: countingHelper });
      expect(readFileSync(counterFile, "utf8").trim().split(/\r?\n/)).toHaveLength(1);
    }
  });
});

describe("execution envelope env allow/strip parity", () => {
  it("shares identical allow and strip semantics between buildProviderEnv, agentEnv, and isAllowedAgentEnvKey", () => {
    const base: NodeJS.ProcessEnv = {
      PATH: "/usr/bin:/bin",
      HOME: "/home/dev",
      LANG: "en_US.UTF-8",
      AGENT_FLOW_CARD_ID: "card-7",
      XAI_API_KEY: "xai-secret",
      GEMINI_API_KEY: "gemini-secret",
      GITHUB_TOKEN: "gh-secret",
      DB_PASSWORD: "db-secret",
      CODEDEN_HOME: "/tmp/codeden",
      AF_TEST_BYPASS: "1",
      ELECTRON_RUN_AS_NODE: "1",
      DBUS_SESSION_BUS_ADDRESS: "unix:path=/tmp/bus",
      UNLISTED_CUSTOM: "value",
    };

    const defaultEnv = buildProviderEnv({}, { base });
    expect(defaultEnv).toEqual(agentEnv({}, base));
    expect(defaultEnv).toEqual({
      PATH: "/usr/bin:/bin",
      HOME: "/home/dev",
      LANG: "en_US.UTF-8",
      AGENT_FLOW_CARD_ID: "card-7",
    });

    const opts = {
      allowKeys: ["xai_api_key", "UNLISTED_CUSTOM", "CODEDEN_HOME", "ELECTRON_RUN_AS_NODE"],
      stripKeys: ["lang", "GEMINI_API_KEY", "EXTRA_STRIPPED"],
    };
    const scopedEnv = buildProviderEnv(
      { EXTRA_OK: "yes", EXTRA_STRIPPED: "nope" },
      { ...opts, base },
    );
    expect(scopedEnv).toEqual(agentEnv({ EXTRA_OK: "yes", EXTRA_STRIPPED: "nope" }, base, opts));
    expect(scopedEnv).toEqual({
      PATH: "/usr/bin:/bin",
      HOME: "/home/dev",
      AGENT_FLOW_CARD_ID: "card-7",
      XAI_API_KEY: "xai-secret",
      UNLISTED_CUSTOM: "value",
      EXTRA_OK: "yes",
    });

    for (const key of Object.keys(base)) {
      const expected = Object.hasOwn(scopedEnv, key);
      expect(isAllowedAgentEnvKey(key, opts)).toBe(expected);
    }

    const conflictOpts = {
      allowKeys: ["XAI_API_KEY"],
      stripKeys: ["xai_api_key"],
    };
    expect(buildProviderEnv({}, { ...conflictOpts, base })).not.toHaveProperty("XAI_API_KEY");
    expect(isAllowedAgentEnvKey("XAI_API_KEY", conflictOpts)).toBe(false);
  });

  it("strips PATH only when afScope.afPath is absolute", () => {
    const dir = makeTempDir("af-pin-path-");
    const env = { PATH: "/custom/path", KEEP: "1" };
    const pinnedScope = makeScope(dir, "/opt/af/bin/af");
    const unpinnedScope = makeScope(dir);

    expect(isPinnedAfPath(pinnedScope)).toBe(true);
    expect(isPinnedAfPath(unpinnedScope)).toBe(false);
    expect(stripPathIfPinned(env, pinnedScope)).toEqual({ KEEP: "1" });
    expect(stripPathIfPinned(env, unpinnedScope)).toEqual(env);
  });
});

describe("execution envelope executable resolution and spawning", () => {
  it("resolves native, node-script, and scoped wrapper executables with cleanup", () => {
    const dir = makeTempDir("af-exec-path-");
    const native = asExecutablePath({
      providerId: "claude",
      executable: { kind: "native", path: "/usr/bin/claude" },
    });
    expect(native).toEqual({ path: "/usr/bin/claude", pinnedPath: false });

    const script = asExecutablePath({
      providerId: "claude",
      executable: { kind: "node-script", path: "/cli.cmd", script: "/cli.js" },
    });
    expect(script).toEqual({ path: "/cli.js", runtime: "node", pinnedPath: false });

    const wrapped = asExecutablePath({
      providerId: "claude",
      executable: { kind: "native", path: "/usr/bin/claude" },
      afScope: makeScope(dir, "/opt/af/bin/af"),
    });
    expect(wrapped.pinnedPath).toBe(true);
    expect(wrapped.wrapperDir).toBeDefined();
    expect(existsSync(wrapped.path)).toBe(true);
    expect(readFileSync(wrapped.path, "utf8")).toContain("exec '/opt/af/bin/af' 'scope' 'exec'");
    wrapped.cleanup?.();
    expect(existsSync(wrapped.path)).toBe(false);

    expect(() =>
      asExecutablePath({
        providerId: "opencode",
        executable: { kind: "native", path: "/usr/bin/opencode" },
        afScope: makeScope(dir, "/opt/af/bin/af"),
      }),
    ).toThrow(ProviderSessionError);

    expect(() =>
      asExecutablePath({
        providerId: "unknown-provider",
        tier: "scoped",
        executable: { kind: "native", path: "/usr/bin/unknown" },
        afScope: makeScope(dir, "/opt/af/bin/af"),
      }),
    ).toThrow(ProviderSessionError);

    for (const agyId of ["agy", "AGY"]) {
      expect(() =>
        asExecutablePath({
          providerId: agyId,
          tier: "unscoped",
          executable: { kind: "native", path: "/usr/bin/agy" },
        }),
      ).toThrow(ProviderSessionError);
      expect(() =>
        spawnWithEnvelope(
          {
            providerId: agyId,
            tier: "unscoped",
            executable: { kind: "native", path: process.execPath },
          },
          ["-e", "process.exit(0)"],
        ),
      ).toThrow(ProviderSessionError);
      expect(() =>
        spawnPreparedProcess(
          {
            providerId: agyId,
            tier: "unscoped",
            executable: { kind: "native", path: process.execPath },
          },
          { command: process.execPath, args: ["-e", "process.exit(0)"], env: {} },
        ),
      ).toThrow(ProviderSessionError);
    }
  });

  it("spawns via spawnWithEnvelope with sanitized env and refuses unscoped providers under afScope", async () => {
    const dir = makeTempDir("af-spawn-env-");
    expect(() =>
      spawnWithEnvelope(
        {
          providerId: "gemini",
          executable: { kind: "native", path: process.execPath },
          afScope: makeScope(dir),
        },
        ["-e", "process.exit(0)"],
      ),
    ).toThrow(ProviderSessionError);

    const child = spawnWithEnvelope(
      {
        providerId: "codex",
        executable: { kind: "native", path: process.execPath },
        env: { ENVELOPE_MARKER: "ok" },
        envAllowKeys: ["XAI_API_KEY"],
        envStripKeys: ["LANG"],
        baseEnv: {
          PATH: process.env.PATH,
          HOME: process.env.HOME,
          LANG: "en_US.UTF-8",
          XAI_API_KEY: "allowed-secret",
          GITHUB_TOKEN: "dropped-secret",
        },
        ownedProcessGroup: true,
      },
      [
        "-e",
        "process.stdout.write(JSON.stringify({ marker: process.env.ENVELOPE_MARKER, xai: process.env.XAI_API_KEY, gh: process.env.GITHUB_TOKEN, lang: process.env.LANG }))",
      ],
      { stdio: ["ignore", "pipe", "pipe"] },
    );
    children.push(child);
    if (process.platform !== "win32") {
      expect(isOwnedProcessGroup(child)).toBe(true);
    }

    let stdout = "";
    child.stdout?.setEncoding("utf8").on("data", (d: string) => {
      stdout += d;
    });
    const code = await new Promise<number | null>((resolve) => child.once("close", resolve));
    expect(code).toBe(0);
    expect(JSON.parse(stdout)).toEqual({ marker: "ok", xai: "allowed-secret" });
  });
});

describe("owned process-group kill safety and timer cleanup", () => {
  it("never signals PID <= 1 or non-integer PIDs and never signals -pid for non-owned processes", () => {
    const processKillSpy = vi.spyOn(process, "kill").mockImplementation(() => true);

    for (const badPid of [undefined, -5, -1, 0, 1, 1.5, Number.NaN]) {
      const fake = Object.assign(new EventEmitter(), {
        pid: badPid,
        exitCode: null,
        signalCode: null,
        kill: vi.fn(),
      }) as unknown as ChildProcess;
      killTree(fake, { ownedProcessGroup: true });
      expect(fake.kill).not.toHaveBeenCalled();
    }
    expect(processKillSpy).not.toHaveBeenCalled();

    const nonOwned = Object.assign(new EventEmitter(), {
      pid: 42_424,
      exitCode: null,
      signalCode: null,
      kill: vi.fn(),
    }) as unknown as ChildProcess;
    killTree(nonOwned, { ownedProcessGroup: false });
    expect(processKillSpy).not.toHaveBeenCalled();
    expect(nonOwned.kill).toHaveBeenCalledWith("SIGTERM");
  });

  it("clears escalation timer when pgroup is empty, and preserves SIGKILL escalation when leader exits before grandchildren", async () => {
    const processKillSpy = vi.spyOn(process, "kill").mockImplementation((_pid, signal) => {
      if (signal === 0) {
        const err = new Error("ESRCH") as NodeJS.ErrnoException;
        err.code = "ESRCH";
        throw err;
      }
      return true;
    });
    const clearSpy = vi.spyOn(globalThis, "clearTimeout");
    const owned = Object.assign(new EventEmitter(), {
      pid: 55_555,
      exitCode: null as number | null,
      signalCode: null as NodeJS.Signals | null,
      kill: vi.fn(),
    }) as unknown as ChildProcess;

    killTree(owned, { ownedProcessGroup: true, graceMs: DEFAULT_KILL_GRACE_MS });
    expect(processKillSpy).toHaveBeenCalledWith(-55_555, "SIGTERM");
    expect(owned.listenerCount("exit")).toBe(1);
    expect(owned.listenerCount("close")).toBe(1);

    (owned as { exitCode: number | null }).exitCode = 0;
    owned.emit("exit", 0, null);

    expect(clearSpy).toHaveBeenCalled();
    expect(owned.listenerCount("exit")).toBe(0);
    expect(owned.listenerCount("close")).toBe(0);
    expect(processKillSpy).toHaveBeenCalledWith(-55_555, 0);

    processKillSpy.mockReset().mockImplementation(() => true);
    const aliveLeader = Object.assign(new EventEmitter(), {
      pid: 66_666,
      exitCode: null as number | null,
      signalCode: null as NodeJS.Signals | null,
      kill: vi.fn(),
    }) as unknown as ChildProcess;
    killTree(aliveLeader, { ownedProcessGroup: true, graceMs: 40 });
    (aliveLeader as { exitCode: number | null }).exitCode = 0;
    aliveLeader.emit("exit", 0, null);
    aliveLeader.emit("close", 0, null);
    await vi.waitFor(() => expect(processKillSpy).toHaveBeenCalledWith(-66_666, "SIGKILL"), {
      timeout: 1_000,
    });
  });

  it("terminates owned process group grandchildren and escalates stubborn processes to SIGKILL", async () => {
    if (process.platform === "win32") return;
    const dir = makeTempDir("af-pgroup-kill-");
    const grandchildPidFile = join(dir, "grandchild.pid");

    const parent = spawnResolved(
      { kind: "native", path: process.execPath },
      [
        "-e",
        `const { spawn } = require("node:child_process");
         const { writeFileSync } = require("node:fs");
         const gc = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { stdio: "ignore" });
         writeFileSync(${JSON.stringify(grandchildPidFile)}, String(gc.pid));
         setInterval(() => {}, 1000);`,
      ],
      { stdio: ["ignore", "ignore", "ignore"] },
      { ownedProcessGroup: true },
    );
    children.push(parent);
    expect(isOwnedProcessGroup(parent)).toBe(true);

    await vi.waitFor(() => expect(existsSync(grandchildPidFile)).toBe(true), { timeout: 3_000 });
    const grandchildPid = Number(readFileSync(grandchildPidFile, "utf8").trim());
    expect(grandchildPid).toBeGreaterThan(1);
    expect(isPidAlive(grandchildPid)).toBe(true);

    const parentExited = new Promise<void>((resolve) => parent.once("exit", () => resolve()));
    killTree(parent, { graceMs: 250 });
    await parentExited;
    await vi.waitFor(() => expect(isPidAlive(grandchildPid)).toBe(false), { timeout: 3_000 });

    const stubbornReady = join(dir, "stubborn.ready");
    const stubborn = spawnResolved(
      { kind: "native", path: process.execPath },
      [
        "-e",
        `const { writeFileSync } = require("node:fs");
         process.on("SIGTERM", () => {});
         writeFileSync(${JSON.stringify(stubbornReady)}, "ready");
         setInterval(() => {}, 1000);`,
      ],
      { stdio: ["ignore", "ignore", "ignore"] },
      { ownedProcessGroup: true },
    );
    children.push(stubborn);
    await vi.waitFor(() => expect(existsSync(stubbornReady)).toBe(true), { timeout: 3_000 });

    const signalPromise = new Promise<NodeJS.Signals | null>((resolve) =>
      stubborn.once("exit", (_code, signal) => resolve(signal)),
    );
    killTree(stubborn, { graceMs: 120 });
    expect(await signalPromise).toBe("SIGKILL");
  });

  it("kills surviving owned process-group grandchildren after the leader has already exited", async () => {
    if (process.platform === "win32") return;
    const dir = makeTempDir("af-pgroup-orphan-");
    const grandchildPidFile = join(dir, "orphan.pid");

    const leader = spawnResolved(
      { kind: "native", path: process.execPath },
      [
        "-e",
        `const { spawn } = require("node:child_process");
         const { writeFileSync } = require("node:fs");
         const gc = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { stdio: ["ignore", 1, "ignore"] });
         writeFileSync(${JSON.stringify(grandchildPidFile)}, String(gc.pid));
         process.exit(0);`,
      ],
      { stdio: ["ignore", "pipe", "ignore"] },
      { ownedProcessGroup: true },
    );
    children.push(leader);

    const leaderClosed = new Promise<void>((resolve) => leader.once("close", () => resolve()));
    await new Promise<void>((resolve) => leader.once("exit", () => resolve()));
    expect(leader.exitCode).toBe(0);

    await vi.waitFor(() => expect(existsSync(grandchildPidFile)).toBe(true), { timeout: 3_000 });
    const grandchildPid = Number(readFileSync(grandchildPidFile, "utf8").trim());
    expect(grandchildPid).toBeGreaterThan(1);
    expect(isPidAlive(grandchildPid)).toBe(true);

    killTree(leader, { graceMs: 120 });
    await vi.waitFor(() => expect(isPidAlive(grandchildPid)).toBe(false), { timeout: 3_000 });
    await leaderClosed;
    await vi.waitFor(() => expect(isOwnedProcessGroup(leader)).toBe(false), { timeout: 3_000 });

    const quick = spawnResolved(
      { kind: "native", path: process.execPath },
      ["-e", "process.exit(0)"],
      { stdio: ["ignore", "ignore", "ignore"] },
      { ownedProcessGroup: true },
    );
    children.push(quick);
    expect(isOwnedProcessGroup(quick)).toBe(true);
    await new Promise<void>((resolve) => quick.once("exit", () => resolve()));
    killTree(quick, { graceMs: 50 });
    expect(isOwnedProcessGroup(quick)).toBe(false);
  });

  it("clears runCommand timeout timer on completion", async () => {
    const clearSpy = vi.spyOn(globalThis, "clearTimeout");
    const result = await runCommand({ kind: "native", path: process.execPath }, [
      "-e",
      "console.log('ok')",
    ]);
    expect(result.code).toBe(0);
    expect(result.timedOut).toBe(false);
    expect(clearSpy).toHaveBeenCalled();
  });
});

describe("Claude session init timeout and cleanup guards", () => {
  it("exports DEFAULT_CLAUDE_INIT_TIMEOUT_MS and aborts wedged boot with wrapper cleanup", async () => {
    expect(DEFAULT_CLAUDE_INIT_TIMEOUT_MS).toBeGreaterThan(0);
    const dir = makeTempDir("af-claude-init-timeout-");
    const launches: Options[] = [];
    let closedCount = 0;

    const query = ((params: { options: Options }) => {
      launches.push(params.options);
      let release = () => {};
      const wait = new Promise<void>((resolve) => {
        release = resolve;
      });
      return {
        [Symbol.asyncIterator]: () => ({
          next: async () => {
            await wait;
            return { done: true as const, value: undefined };
          },
        }),
        setPermissionMode: async () => undefined,
        interrupt: async () => undefined,
        supportedModels: async () => [],
        supportedCommands: async () => [],
        close: () => {
          closedCount += 1;
          release();
        },
      } as unknown as Query;
    }) as unknown as ConstructorParameters<typeof ClaudeSession>[1]["query"];

    const events: AgentEvent[] = [];
    const session = new ClaudeSession(
      baseSessionOptions(dir, { afScope: makeScope(dir, "/opt/af/bin/af") }),
      {
        executable: { kind: "native", path: "/bin/claude" },
        query,
        initTimeoutMs: 50,
      },
    );
    sessions.push(session);
    const drained = (async () => {
      for await (const event of session.events) events.push(event);
    })();

    const wrapperPath = launches[0]?.pathToClaudeCodeExecutable as string;
    expect(existsSync(wrapperPath)).toBe(true);

    await session.send({ text: "hello", attachments: [] });
    await drained;

    expect(closedCount).toBeGreaterThanOrEqual(1);
    expect(session.processExit?.error.code).toBe("init_timeout");
    expect(events.find((e) => e.type === "turn.failed")).toMatchObject({
      error: { code: "init_timeout", retryable: false },
    });
    expect(existsSync(dirname(wrapperPath))).toBe(false);
  });
});
