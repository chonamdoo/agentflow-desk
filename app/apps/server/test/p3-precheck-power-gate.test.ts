import { describe, expect, it, vi } from "vitest";
import {
  BackgroundRunPower,
  type PowerStateProvider,
  runGate,
} from "../src/services/automations/power-gate";
import {
  assertValidExtraAgentArgs,
  runPrecheck,
  runWithPrecheck,
  validateExtraAgentArgs,
} from "../src/services/automations/precheck-runner";
import { ServiceError } from "../src/services/errors";

describe("P3-1 precheck runner & --extra-agent-args allowlist (B11)", () => {
  it("allows only --model, --effort, and --add-dir and normalizes = forms", () => {
    const res = validateExtraAgentArgs([
      "--model",
      "claude-sonnet-4-6",
      "--effort=high",
      "--add-dir",
      "/tmp/extra-context",
      "--add-dir=/tmp/second dir",
    ]);
    expect(res).toEqual({
      ok: true,
      args: [
        "--model",
        "claude-sonnet-4-6",
        "--effort",
        "high",
        "--add-dir",
        "/tmp/extra-context",
        "--add-dir",
        "/tmp/second dir",
      ],
    });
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

  it("gates LLM launch on precheck exit-0 and skips launch on non-zero exit or timeout", async () => {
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
  });

  it("enforces timeout, AbortSignal, and maxOutputBytes bounds in runPrecheck", async () => {
    const timedOut = await runPrecheck({
      command: process.execPath,
      args: ["-e", "setTimeout(() => {}, 10000)"],
      cwd: process.cwd(),
      timeoutMs: 120,
    });
    expect(timedOut.shouldRun).toBe(false);
    expect(timedOut.timedOut).toBe(true);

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

    const truncated = await runPrecheck({
      command: process.execPath,
      args: ["-e", "process.stdout.write('x'.repeat(2048))"],
      cwd: process.cwd(),
      maxOutputBytes: 256,
    });
    expect(truncated.shouldRun).toBe(true);
    expect(truncated.truncated).toBe(true);
    expect(truncated.stdout.length).toBeLessThanOrEqual(256);

    const nanOutputBound = await runPrecheck({
      command: process.execPath,
      args: ["-e", "process.stdout.write('ok')"],
      cwd: process.cwd(),
      maxOutputBytes: Number.NaN,
    });
    expect(nanOutputBound.shouldRun).toBe(true);
    expect(nanOutputBound.truncated).toBe(false);
    expect(nanOutputBound.stdout).toBe("ok");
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

  it("defers delivery synchronously in beforeDelivery() when power epoch flips mid-prepare and always releases holdAwake (B12b)", async () => {
    const state = createFakePowerState({ darkWake: false, settled: true, epoch: 7 });
    const power = new BackgroundRunPower(state.provider);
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
      totalHoldsAcquired: 1,
      totalHoldsReleased: 1,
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
