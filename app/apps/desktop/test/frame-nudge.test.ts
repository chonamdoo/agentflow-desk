import { EventEmitter } from "node:events";
import type { WebContents } from "electron";
import { describe, expect, it, vi } from "vitest";
import { FRAME_DEPENDENT_CDP_METHODS, nudgeUntilSettled } from "../src/main/browser/frame-nudge";
import { ViewTarget } from "../src/main/browser/view-target";

class FakeDebugger extends EventEmitter {
  private attached = false;
  sendImpl: (method: string, params: unknown, child?: string) => Promise<unknown> =
    async () => ({});

  attach(_version: string): void {
    this.attached = true;
  }

  isAttached(): boolean {
    return this.attached;
  }

  detach(): void {
    this.attached = false;
  }

  sendCommand(method: string, params?: unknown, child?: string): Promise<unknown> {
    return this.sendImpl(method, params, child);
  }
}

class FakeWebContents extends EventEmitter {
  readonly debugger = new FakeDebugger();
  destroyed = false;
  captureCalls = 0;
  onCapture?: () => void;

  isDestroyed(): boolean {
    return this.destroyed;
  }

  getURL(): string {
    return "http://localhost:5173/";
  }

  getTitle(): string {
    return "Preview";
  }

  async capturePage(): Promise<unknown> {
    this.captureCalls += 1;
    this.onCapture?.();
    return {};
  }
}

describe("nudgeUntilSettled", () => {
  it("does not nudge when the command settles before delayMs", async () => {
    const nudge = vi.fn(async () => undefined);
    const result = await nudgeUntilSettled(
      async () => {
        await new Promise((r) => setTimeout(r, 5));
        return "fast";
      },
      {
        shouldNudge: () => true,
        nudge,
        delayMs: 80,
        intervalMs: 40,
        maxDurationMs: 400,
      },
    );
    expect(result).toBe("fast");
    expect(nudge).not.toHaveBeenCalled();
  });

  it("does not nudge when the window is visible and not minimized", async () => {
    const nudge = vi.fn(async () => undefined);
    const result = await nudgeUntilSettled(
      async () => {
        await new Promise((r) => setTimeout(r, 60));
        return "visible";
      },
      {
        shouldNudge: () => false,
        nudge,
        delayMs: 15,
        intervalMs: 15,
        maxDurationMs: 200,
      },
    );
    expect(result).toBe("visible");
    expect(nudge).not.toHaveBeenCalled();
  });

  it("nudges hidden/minimized windows and stops immediately once settled", async () => {
    let resolveRun: ((v: string) => void) | undefined;
    let nudges = 0;
    const result = await nudgeUntilSettled(
      () =>
        new Promise<string>((resolve) => {
          resolveRun = resolve;
        }),
      {
        shouldNudge: () => true,
        nudge: async () => {
          nudges += 1;
          if (nudges === 2) resolveRun?.("captured");
        },
        delayMs: 15,
        intervalMs: 15,
        maxDurationMs: 500,
      },
    );
    expect(result).toBe("captured");
    expect(nudges).toBe(2);
    await new Promise((r) => setTimeout(r, 60));
    expect(nudges).toBe(2);
  });

  it("enforces the finite maxDurationMs upper bound and avoids overlapping nudges", async () => {
    let active = 0;
    let maxActive = 0;
    let calls = 0;
    let releaseRun: ((v: string) => void) | undefined;

    const promise = nudgeUntilSettled(
      () =>
        new Promise<string>((resolve) => {
          releaseRun = resolve;
        }),
      {
        shouldNudge: () => true,
        nudge: async () => {
          calls += 1;
          active += 1;
          if (active > maxActive) maxActive = active;
          await new Promise((r) => setTimeout(r, 35));
          active -= 1;
        },
        delayMs: 10,
        intervalMs: 10,
        maxDurationMs: 85,
      },
    );

    await new Promise((r) => setTimeout(r, 180));
    const callsAfterCap = calls;
    await new Promise((r) => setTimeout(r, 70));
    expect(calls).toBe(callsAfterCap);
    expect(callsAfterCap).toBeGreaterThanOrEqual(1);
    expect(callsAfterCap).toBeLessThanOrEqual(4);
    expect(maxActive).toBe(1);

    releaseRun?.("done");
    expect(await promise).toBe("done");
  });
});

describe("ViewTarget frame nudge integration", () => {
  it("nudges capturePage for Page.captureScreenshot and Input.dispatchMouseEvent while hidden", async () => {
    for (const method of ["Page.captureScreenshot", "Input.dispatchMouseEvent"] as const) {
      expect(FRAME_DEPENDENT_CDP_METHODS.has(method)).toBe(true);
      const contents = new FakeWebContents();
      let resolveCommand: ((v: unknown) => void) | undefined;
      contents.debugger.sendImpl = async (m) => {
        if (m === "Target.getTargetInfo") return { targetInfo: { targetId: "T1" } };
        return new Promise((resolve) => {
          resolveCommand = resolve;
        });
      };
      contents.onCapture = () => {
        if (contents.captureCalls >= 2) resolveCommand?.({ ok: method });
      };

      const target = new ViewTarget(contents as unknown as WebContents, undefined, () => {}, {
        shouldNudgeFrame: () => true,
        nudgeDelayMs: 15,
        nudgeIntervalMs: 15,
        nudgeMaxDurationMs: 500,
      });
      await target.attach();

      const res = await target.send(method, {});
      expect(res).toEqual({ ok: method });
      expect(contents.captureCalls).toBe(2);
    }
  });

  it("stops nudging immediately when the target goes away", async () => {
    const contents = new FakeWebContents();
    contents.debugger.sendImpl = async (m) => {
      if (m === "Target.getTargetInfo") return { targetInfo: { targetId: "T2" } };
      return new Promise(() => {});
    };

    const target = new ViewTarget(contents as unknown as WebContents, undefined, () => {}, {
      shouldNudgeFrame: () => true,
      nudgeDelayMs: 15,
      nudgeIntervalMs: 15,
      nudgeMaxDurationMs: 1_000,
    });
    await target.attach();

    const pending = target.send("Page.captureScreenshot", {});
    await new Promise((r) => setTimeout(r, 35));
    target.markGone();
    await expect(pending).rejects.toThrow("Target closed");

    const callsAtClose = contents.captureCalls;
    await new Promise((r) => setTimeout(r, 70));
    expect(contents.captureCalls).toBe(callsAtClose);
  });
});
