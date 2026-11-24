import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  BackgroundRunPower,
  createFailClosedPowerStateProvider,
  type PowerStateProvider,
  runGate,
} from "../src/services/automations/power-gate";
import {
  assertValidExtraAgentArgs,
  computePrecheckOutputSha256,
  runPrecheck,
  runWithPrecheck,
  validateExtraAgentArgs,
} from "../src/services/automations/precheck-runner";
import { ServiceError } from "../src/services/errors";

const tempDirs: string[] = [];

function createTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("P3-1 precheck runner & --extra-agent-args allowlist (B11)", () => {
  it("allows only --model, --effort, and confined --add-dir under allowedAddDirRoots and normalizes = forms", () => {
    const root = createTempDir("p3-adddir-root-");
    const extraDir = join(root, "extra-context");
    const spacedDir = join(root, "second dir");
    mkdirSync(extraDir);
    mkdirSync(spacedDir);

    const res = validateExtraAgentArgs(
      [
        "--model",
        "claude-sonnet-4-6",
        "--effort=high",
        "--add-dir",
        extraDir,
        `--add-dir=${spacedDir}`,
      ],
      { allowedAddDirRoots: [root] },
    );
    expect(res).toEqual({
      ok: true,
      args: [
        "--model",
        "claude-sonnet-4-6",
        "--effort",
        "high",
        "--add-dir",
        realpathSync.native(extraDir),
        "--add-dir",
        realpathSync.native(spacedDir),
      ],
    });
  });

  it("rejects --add-dir path traversal, root, home tilde, unconfigured roots, files, and symlink escapes", () => {
    const root = createTempDir("p3-adddir-allowed-");
    const outside = createTempDir("p3-adddir-outside-");
    const insideFile = join(root, "not-a-dir.txt");
    writeFileSync(insideFile, "hi", "utf8");
    const escapeLink = join(root, "escape-link");
    symlinkSync(outside, escapeLink);

    expect(validateExtraAgentArgs(["--add-dir", root]).ok).toBe(false);

    const badDirs = [
      "/",
      "~",
      "~/.ssh",
      "../../..",
      outside,
      escapeLink,
      insideFile,
      join(root, "does-not-exist"),
    ];
    for (const dir of badDirs) {
      const checked = validateExtraAgentArgs(["--add-dir", dir], { allowedAddDirRoots: [root] });
      expect(checked.ok, `expected rejection for --add-dir ${dir}`).toBe(false);
    }
  });

  it("rejects YOLO, permission, approval, sandbox, config, unknown flags, and flag smuggling (B11)", () => {
    const disallowedCases: string[][] = [
      ["--dangerously-skip-permissions"],
      ["--dangerously-bypass-approvals-and-sandbox"],
      ["--yolo"],
      ["--permission-mode", "bypassPermissions"],
      ["--permission-mode=bypassPermissions"],
      ["--approval-mode", "never"],
      ["--approval-mode=never"],
      ["--ask-for-approval", "never"],
      ["--sandbox", "danger-full-access"],
      ["--config", "/tmp/evil.toml"],
      ["-c", "approval_policy=never"],
      ["--settings", "/tmp/settings.json"],
      ["--mcp-config", "/tmp/mcp.json"],
      ["--exec-arg", "--yolo"],
      ["--allowedTools", "Bash"],
      ["--model", "--dangerously-skip-permissions"],
      ["--effort", "ultra-unsafe"],
      ["--model"],
      ["--add-dir="],
      ["--model", "sonnet\n--yolo"],
      ["--add-dir", "/tmp/ok\0evil"],
      ["positional-arg"],
    ];

    for (const args of disallowedCases) {
      const checked = validateExtraAgentArgs(args);
      expect(checked.ok, `expected rejection for ${JSON.stringify(args)}`).toBe(false);
      expect(() => assertValidExtraAgentArgs(args)).toThrow(ServiceError);
    }

    const malformedValue = validateExtraAgentArgs(["--model", 42 as unknown as string]);
    expect(malformedValue.ok).toBe(false);
    expect(() => assertValidExtraAgentArgs(["--model", null as unknown as string])).toThrow(
      ServiceError,
    );
  });

  it("strips server secrets and restricted env vars from precheck child processes", async () => {
    const prevApiKey = process.env.OPENAI_API_KEY;
    const prevCodeden = process.env.CODEDEN_AUTH_TOKEN;
    const prevHuman = process.env.AF_HUMAN_SURFACE;
    process.env.OPENAI_API_KEY = "sk-should-not-leak";
    process.env.CODEDEN_AUTH_TOKEN = "codeden-secret";
    process.env.AF_HUMAN_SURFACE = "1";
    try {
      const res = await runPrecheck({
        command: process.execPath,
        args: [
          "-e",
          "process.stdout.write(JSON.stringify({k:process.env.OPENAI_API_KEY??null,c:process.env.CODEDEN_AUTH_TOKEN??null,h:process.env.AF_HUMAN_SURFACE??null,s:process.env.EXTRA_SECRET_TOKEN??null}))",
        ],
        cwd: process.cwd(),
        env: { EXTRA_SECRET_TOKEN: "also-stripped" },
      });
      expect(res.shouldRun).toBe(true);
      expect(JSON.parse(res.stdout)).toEqual({ k: null, c: null, h: null, s: null });
    } finally {
      if (prevApiKey === undefined) delete process.env.OPENAI_API_KEY;
      else process.env.OPENAI_API_KEY = prevApiKey;
      if (prevCodeden === undefined) delete process.env.CODEDEN_AUTH_TOKEN;
      else process.env.CODEDEN_AUTH_TOKEN = prevCodeden;
      if (prevHuman === undefined) delete process.env.AF_HUMAN_SURFACE;
      else process.env.AF_HUMAN_SURFACE = prevHuman;
    }
  });

  it("gates LLM launch on precheck exit-0, re-checks abort before launch, and skips launch on non-zero exit", async () => {
    const launchSkipped = vi.fn(async () => "launched");
    const nonZero = await runWithPrecheck({
      precheck: {
        command: process.execPath,
        args: ["-e", "process.stderr.write('nothing to do'); process.exit(1)"],
        cwd: process.cwd(),
      },
      extraAgentArgs: ["--model", "codex-mini", "--effort", "medium"],
      launch: launchSkipped,
    });
    expect(nonZero.launched).toBe(false);
    expect(nonZero.precheck.shouldRun).toBe(false);
    expect(nonZero.precheck.exitCode).toBe(1);
    expect(nonZero.precheck.stderr).toContain("nothing to do");
    expect(launchSkipped).not.toHaveBeenCalled();

    const launchRan = vi.fn(async (args: readonly string[]) => ({ ok: true, args }));
    const zero = await runWithPrecheck({
      precheck: {
        command: process.execPath,
        args: ["-e", "process.stdout.write('change-detected')"],
        cwd: process.cwd(),
      },
      extraAgentArgs: ["--model=codex-mini", "--effort=low"],
      launch: launchRan,
    });
    expect(zero.launched).toBe(true);
    if (!zero.launched) throw new Error("expected launch");
    expect(zero.precheck.shouldRun).toBe(true);
    expect(zero.precheck.stdout).toBe("change-detected");
    expect(launchRan).toHaveBeenCalledWith(["--model", "codex-mini", "--effort", "low"]);

    const launchOnDisallowed = vi.fn(async () => "never");
    await expect(
      runWithPrecheck({
        precheck: {
          command: process.execPath,
          args: ["-e", "process.exit(0)"],
          cwd: process.cwd(),
        },
        extraAgentArgs: ["--dangerously-skip-permissions"],
        launch: launchOnDisallowed,
      }),
    ).rejects.toMatchObject({ status: 400, code: "disallowed_extra_agent_arg" });
    expect(launchOnDisallowed).not.toHaveBeenCalled();

    let lateAborted = false;
    const lateAbortSignal = {
      get aborted() {
        return lateAborted;
      },
      addEventListener: () => {},
      removeEventListener: () => {
        lateAborted = true;
      },
    } as unknown as AbortSignal;
    const launchOnLateAbort = vi.fn(async () => "never");
    const lateAbortRes = await runWithPrecheck({
      precheck: {
        command: process.execPath,
        args: ["-e", "process.exit(0)"],
        cwd: process.cwd(),
        signal: lateAbortSignal,
      },
      launch: launchOnLateAbort,
    });
    expect(lateAbortRes.launched).toBe(false);
    expect(lateAbortRes.precheck.aborted).toBe(true);
    expect(lateAbortRes.precheck.shouldRun).toBe(false);
    expect(launchOnLateAbort).not.toHaveBeenCalled();
  });

  it("enforces timeout and cleans up pipe-holding grandchildren on both timeout and normal exit, handles signal-killed child, AbortSignal, spawn errors, and UTF-8 safe truncation", async () => {
    const isPidAlive = (pid: number): boolean => {
      try {
        process.kill(pid, 0);
        return true;
      } catch {
        return false;
      }
    };

    const grandchildStarted = Date.now();
    const grandchildTimedOut = await runPrecheck({
      command: process.execPath,
      args: [
        "-e",
        "const cp = require('node:child_process'); const g = cp.spawn(process.execPath, ['-e', 'setTimeout(() => {}, 60000)'], { stdio: 'inherit' }); process.stdout.write(String(g.pid)); setTimeout(() => {}, 60000);",
      ],
      cwd: process.cwd(),
      timeoutMs: 150,
    });
    expect(grandchildTimedOut.shouldRun).toBe(false);
    expect(grandchildTimedOut.timedOut).toBe(true);
    expect(Date.now() - grandchildStarted).toBeLessThan(4_000);
    const timedOutPid = Number.parseInt(grandchildTimedOut.stdout.trim(), 10);
    if (Number.isFinite(timedOutPid) && timedOutPid > 0) {
      await new Promise((r) => setTimeout(r, 80));
      expect(isPidAlive(timedOutPid)).toBe(false);
    }

    const normalExitGrandchild = await runPrecheck({
      command: process.execPath,
      args: [
        "-e",
        "const cp = require('node:child_process'); const g = cp.spawn(process.execPath, ['-e', 'setTimeout(() => {}, 60000)'], { stdio: 'inherit' }); process.stdout.write(String(g.pid)); process.exit(0);",
      ],
      cwd: process.cwd(),
      timeoutMs: 5_000,
    });
    expect(normalExitGrandchild.shouldRun).toBe(true);
    const leakedPid = Number.parseInt(normalExitGrandchild.stdout.trim(), 10);
    expect(Number.isFinite(leakedPid) && leakedPid > 0).toBe(true);
    await new Promise((r) => setTimeout(r, 80));
    expect(isPidAlive(leakedPid)).toBe(false);

    const signalKilled = await runPrecheck({
      command: process.execPath,
      args: ["-e", "process.kill(process.pid, 'SIGTERM')"],
      cwd: process.cwd(),
      timeoutMs: 5_000,
    });
    expect(signalKilled.shouldRun).toBe(false);
    expect(signalKilled.signal).toBe("SIGTERM");

    const controller = new AbortController();
    const abortPromise = runPrecheck({
      command: process.execPath,
      args: ["-e", "setTimeout(() => {}, 10000)"],
      cwd: process.cwd(),
      timeoutMs: 5_000,
      signal: controller.signal,
    });
    setTimeout(() => controller.abort(), 50);
    const aborted = await abortPromise;
    expect(aborted.shouldRun).toBe(false);
    expect(aborted.aborted).toBe(true);

    const truncatedUtf8 = await runPrecheck({
      command: process.execPath,
      args: ["-e", "process.stdout.write('€'.repeat(200))"],
      cwd: process.cwd(),
      maxOutputBytes: 256,
    });
    expect(truncatedUtf8.shouldRun).toBe(true);
    expect(truncatedUtf8.truncated).toBe(true);
    expect(Buffer.byteLength(truncatedUtf8.stdout, "utf8")).toBeLessThanOrEqual(256);
    expect(truncatedUtf8.stdout).not.toContain("\uFFFD");

    const nanOutputBound = await runPrecheck({
      command: process.execPath,
      args: ["-e", "process.stdout.write('ok')"],
      cwd: process.cwd(),
      maxOutputBytes: Number.NaN,
    });
    expect(nanOutputBound.shouldRun).toBe(true);
    expect(nanOutputBound.truncated).toBe(false);
    expect(nanOutputBound.stdout).toBe("ok");

    const spawnErr = await runPrecheck({
      command: process.execPath,
      args: ["-e", "process.exit(0)"],
      cwd: join(tmpdir(), `nonexistent-precheck-cwd-${Date.now()}`),
    });
    expect(spawnErr.shouldRun).toBe(false);
    expect(spawnErr.errorCode).toBeDefined();
  });

  it("short-circuits unchanged stdout via canonical SHA-256 fast-path, wakes on changed stdout/full-stream truncation diff, and fails closed on non-zero/timeout/error (W3)", async () => {
    const expectedHash = computePrecheckOutputSha256("pr-list:101,102\n");
    expect(expectedHash).toMatch(/^[0-9a-f]{64}$/);

    const launchTick1 = vi.fn(async () => "launched-tick-1");
    const tick1 = await runWithPrecheck({
      precheck: {
        command: process.execPath,
        args: ["-e", "process.stdout.write('pr-list:101,102\\n')"],
        cwd: process.cwd(),
        unchangedSkip: true,
      },
      launch: launchTick1,
    });
    expect(tick1.launched).toBe(true);
    expect(tick1.precheck.shouldRun).toBe(true);
    expect(tick1.precheck.reason).toBeUndefined();
    expect(tick1.precheck.outputSha256).toBe(expectedHash);
    expect(launchTick1).toHaveBeenCalledTimes(1);

    const launchTick2 = vi.fn(async () => "should-not-wake");
    const tick2 = await runWithPrecheck({
      precheck: {
        command: process.execPath,
        args: [
          "-e",
          "process.stderr.write('poll diagnostic noise'); process.stdout.write('pr-list:101,102\\n')",
        ],
        cwd: process.cwd(),
        previousOutputSha256: expectedHash.toUpperCase(),
        unchangedSkip: true,
      },
      launch: launchTick2,
    });
    expect(tick2.launched).toBe(false);
    expect(tick2.precheck.shouldRun).toBe(false);
    expect(tick2.precheck.reason).toBe("unchanged_precheck_hash");
    expect(tick2.precheck.outputSha256).toBe(expectedHash);
    expect(launchTick2).not.toHaveBeenCalled();

    const launchOptOut = vi.fn(async () => "ran-without-skip-flag");
    const optOut = await runWithPrecheck({
      precheck: {
        command: process.execPath,
        args: ["-e", "process.stdout.write('pr-list:101,102\\n')"],
        cwd: process.cwd(),
        previousOutputSha256: expectedHash,
        unchangedSkip: false,
      },
      launch: launchOptOut,
    });
    expect(optOut.launched).toBe(true);
    expect(optOut.precheck.shouldRun).toBe(true);
    expect(optOut.precheck.reason).toBeUndefined();
    expect(optOut.precheck.outputSha256).toBe(expectedHash);

    const launchTick3 = vi.fn(async () => "launched-tick-3");
    const tick3 = await runWithPrecheck({
      precheck: {
        command: process.execPath,
        args: ["-e", "process.stdout.write('pr-list:101,102,103\\n')"],
        cwd: process.cwd(),
        previousOutputSha256: expectedHash,
        unchangedSkip: true,
      },
      launch: launchTick3,
    });
    expect(tick3.launched).toBe(true);
    expect(tick3.precheck.shouldRun).toBe(true);
    expect(tick3.precheck.reason).toBeUndefined();
    expect(tick3.precheck.outputSha256).toBe(computePrecheckOutputSha256("pr-list:101,102,103\n"));
    expect(launchTick3).toHaveBeenCalledTimes(1);

    const truncBase = await runPrecheck({
      command: process.execPath,
      args: ["-e", "process.stdout.write('A'.repeat(400) + '1')"],
      cwd: process.cwd(),
      maxOutputBytes: 256,
    });
    expect(truncBase.truncated).toBe(true);
    expect(truncBase.outputSha256).toBe(computePrecheckOutputSha256(`${"A".repeat(400)}1`));

    const truncChangedTail = await runPrecheck({
      command: process.execPath,
      args: ["-e", "process.stdout.write('A'.repeat(400) + '2')"],
      cwd: process.cwd(),
      maxOutputBytes: 256,
      previousOutputSha256: truncBase.outputSha256,
      unchangedSkip: true,
    });
    expect(truncChangedTail.shouldRun).toBe(true);
    expect(truncChangedTail.reason).toBeUndefined();
    expect(truncChangedTail.outputSha256).not.toBe(truncBase.outputSha256);

    const emptyHash = computePrecheckOutputSha256("");
    const nonZero = await runPrecheck({
      command: process.execPath,
      args: ["-e", "process.exit(1)"],
      cwd: process.cwd(),
      previousOutputSha256: emptyHash,
      unchangedSkip: true,
    });
    expect(nonZero.shouldRun).toBe(false);
    expect(nonZero.reason).toBeUndefined();
    expect(nonZero.outputSha256).toBeUndefined();

    const timedOut = await runPrecheck({
      command: process.execPath,
      args: ["-e", "setTimeout(() => {}, 10000)"],
      cwd: process.cwd(),
      timeoutMs: 120,
      previousOutputSha256: emptyHash,
      unchangedSkip: true,
    });
    expect(timedOut.shouldRun).toBe(false);
    expect(timedOut.timedOut).toBe(true);
    expect(timedOut.reason).toBeUndefined();
    expect(timedOut.outputSha256).toBeUndefined();

    const spawnFailed = await runPrecheck({
      command: process.execPath,
      args: ["-e", "process.exit(0)"],
      cwd: join(tmpdir(), `nonexistent-precheck-hash-cwd-${Date.now()}`),
      previousOutputSha256: emptyHash,
      unchangedSkip: true,
    });
    expect(spawnFailed.shouldRun).toBe(false);
    expect(spawnFailed.errorCode).toBeDefined();
    expect(spawnFailed.reason).toBeUndefined();
    expect(spawnFailed.outputSha256).toBeUndefined();

    const malformedHash = await runPrecheck({
      command: process.execPath,
      args: ["-e", "process.stdout.write('pr-list:101,102\\n')"],
      cwd: process.cwd(),
      previousOutputSha256: "not-a-valid-sha256",
      unchangedSkip: true,
    });
    expect(malformedHash.shouldRun).toBe(true);
    expect(malformedHash.reason).toBeUndefined();
    expect(malformedHash.outputSha256).toBe(expectedHash);

    const grandchildForcedDrain = await runPrecheck({
      command: process.execPath,
      args: [
        "-e",
        "const cp = require('node:child_process'); cp.spawn(process.execPath, ['-e', 'setTimeout(() => {}, 60000)'], { stdio: 'inherit' }); process.stdout.write('x'); process.exit(0);",
      ],
      cwd: process.cwd(),
      timeoutMs: 5_000,
      previousOutputSha256: computePrecheckOutputSha256("x"),
      unchangedSkip: true,
    });
    expect(grandchildForcedDrain.shouldRun).toBe(true);
    expect(grandchildForcedDrain.reason).toBeUndefined();
    expect(grandchildForcedDrain.outputSha256).toBeUndefined();

    const sigKilledWithHash = await runPrecheck({
      command: process.execPath,
      args: ["-e", "process.kill(process.pid, 'SIGTERM')"],
      cwd: process.cwd(),
      previousOutputSha256: emptyHash,
      unchangedSkip: true,
    });
    expect(sigKilledWithHash.shouldRun).toBe(false);
    expect(sigKilledWithHash.signal).toBe("SIGTERM");
    expect(sigKilledWithHash.reason).toBeUndefined();
    expect(sigKilledWithHash.outputSha256).toBeUndefined();

    const abortCtrl = new AbortController();
    const abortedWithHashPromise = runPrecheck({
      command: process.execPath,
      args: ["-e", "setTimeout(() => {}, 10000)"],
      cwd: process.cwd(),
      timeoutMs: 5_000,
      signal: abortCtrl.signal,
      previousOutputSha256: emptyHash,
      unchangedSkip: true,
    });
    setTimeout(() => abortCtrl.abort(), 50);
    const abortedWithHash = await abortedWithHashPromise;
    expect(abortedWithHash.shouldRun).toBe(false);
    expect(abortedWithHash.aborted).toBe(true);
    expect(abortedWithHash.reason).toBeUndefined();
    expect(abortedWithHash.outputSha256).toBeUndefined();
  });
});

describe("P3-1 BackgroundRunPower & runGate dark-wake epoch guard (B12b)", () => {
  function createFakePowerState(
    initial: {
      darkWake?: boolean;
      settled?: boolean;
      epoch?: number;
      awakeMs?: number;
      wallMs?: number;
    } = {},
  ) {
    let darkWake = initial.darkWake ?? false;
    let settled = initial.settled ?? true;
    let epoch = initial.epoch ?? 1;
    let awakeMs = initial.awakeMs ?? 10_000;
    let wallMs = initial.wallMs ?? 1_700_000_000_000;
    let activeHolds = 0;
    let totalHoldsAcquired = 0;
    let totalHoldsReleased = 0;

    const provider: PowerStateProvider = {
      isDarkWake: () => darkWake,
      isSettled: () => settled,
      epoch: () => epoch,
      holdAwake: () => {
        activeHolds += 1;
        totalHoldsAcquired += 1;
        let released = false;
        return () => {
          if (released) return;
          released = true;
          activeHolds -= 1;
          totalHoldsReleased += 1;
        };
      },
      awakeNow: () => awakeMs,
      wallNow: () => wallMs,
    };

    return {
      provider,
      setDarkWake: (v: boolean) => {
        darkWake = v;
      },
      setSettled: (v: boolean) => {
        settled = v;
      },
      bumpEpoch: () => {
        epoch += 1;
      },
      advanceClock: (deltaAwakeMs: number, deltaWallMs: number) => {
        awakeMs += deltaAwakeMs;
        wallMs += deltaWallMs;
      },
      stats: () => ({ activeHolds, totalHoldsAcquired, totalHoldsReleased }),
    };
  }

  it("requires an explicit PowerStateProvider and fails closed with createFailClosedPowerStateProvider", async () => {
    expect(() => new BackgroundRunPower(undefined as unknown as PowerStateProvider)).toThrow(
      TypeError,
    );

    const failClosed = new BackgroundRunPower(createFailClosedPowerStateProvider());
    expect(failClosed.settled()).toBe(false);
    expect(failClosed.checkFullWake()).toBe(false);
    const deliver = vi.fn(async () => "never");
    const outcome = await runGate(failClosed, {
      reason: "fail-closed-check",
      prepare: async () => "prepared",
      deliver,
    });
    expect(outcome.status).toBe("deferred");
    expect(deliver).not.toHaveBeenCalled();
  });

  it("defers immediately during dark wake or unsettled state without acquiring holdAwake or calling deliver", async () => {
    const darkState = createFakePowerState({ darkWake: true, settled: true, epoch: 3 });
    const darkPower = new BackgroundRunPower(darkState.provider);
    expect(darkPower.settled()).toBe(true);
    expect(darkPower.checkFullWake()).toBe(false);

    const prepare = vi.fn(async () => "prepared");
    const deliver = vi.fn(async () => "delivered");

    const darkOutcome = await runGate(darkPower, {
      reason: "scheduled-check",
      prepare,
      deliver,
    });
    expect(darkOutcome).toMatchObject({
      status: "deferred",
      reason: "dark_wake",
      initialEpoch: 3,
      currentEpoch: 3,
    });
    expect(prepare).not.toHaveBeenCalled();
    expect(deliver).not.toHaveBeenCalled();
    expect(darkState.stats().totalHoldsAcquired).toBe(0);

    const unsettledState = createFakePowerState({ darkWake: false, settled: false, epoch: 4 });
    const unsettledOutcome = await runGate(new BackgroundRunPower(unsettledState.provider), {
      reason: "scheduled-check",
      prepare,
      deliver,
    });
    expect(unsettledOutcome).toMatchObject({
      status: "deferred",
      reason: "unsettled",
      initialEpoch: 4,
      currentEpoch: 4,
    });
    expect(unsettledState.stats().totalHoldsAcquired).toBe(0);
  });

  it("defers when lease is already released and defers when power epoch flips mid-prepare while releasing holdAwake (B12b)", async () => {
    const state = createFakePowerState({ darkWake: false, settled: true, epoch: 7 });
    const power = new BackgroundRunPower(state.provider);

    const direct = power.beginRun("release-check");
    expect(direct.ok).toBe(true);
    if (!direct.ok) throw new Error("expected lease");
    direct.lease.release();
    expect(direct.lease.beforeDelivery()).toEqual({
      allowed: false,
      reason: "released",
      initialEpoch: 7,
      currentEpoch: 7,
    });

    const deliver = vi.fn(async () => "af-start-called");
    const outcome = await runGate(power, {
      reason: "automation-precheck",
      prepare: async () => {
        expect(state.stats().activeHolds).toBe(1);
        state.advanceClock(250, 3_600_250);
        state.bumpEpoch();
        return "ready-payload";
      },
      deliver,
    });

    expect(outcome).toEqual({
      status: "deferred",
      reason: "power_epoch_changed",
      initialEpoch: 7,
      currentEpoch: 8,
      awakeElapsedMs: 250,
      wallElapsedMs: 3_600_250,
    });
    expect(deliver).not.toHaveBeenCalled();
    expect(state.stats()).toEqual({
      activeHolds: 0,
      totalHoldsAcquired: 2,
      totalHoldsReleased: 2,
    });
  });

  it("tracks awakeNow separately from wallNow sleep gaps, delivers on stable epoch, and releases holdAwake on throw", async () => {
    const state = createFakePowerState({ darkWake: false, settled: true, epoch: 10 });
    const power = new BackgroundRunPower(state.provider);
    const deliver = vi.fn(async (prepared: string) => `delivered:${prepared}`);

    const outcome = await runGate(power, {
      reason: "healthy-run",
      prepare: async () => {
        state.advanceClock(400, 120_400);
        return "payload-1";
      },
      deliver,
    });

    expect(outcome).toEqual({
      status: "delivered",
      value: "delivered:payload-1",
      epoch: 10,
      awakeElapsedMs: 400,
      wallElapsedMs: 120_400,
    });
    expect(deliver).toHaveBeenCalledTimes(1);
    expect(state.stats().activeHolds).toBe(0);

    await expect(
      runGate(power, {
        reason: "failing-prepare",
        prepare: async () => {
          expect(state.stats().activeHolds).toBe(1);
          throw new Error("boom");
        },
        deliver,
      }),
    ).rejects.toThrow("boom");
    expect(state.stats().activeHolds).toBe(0);
    expect(state.stats().totalHoldsAcquired).toBe(2);
    expect(state.stats().totalHoldsReleased).toBe(2);
  });
});
