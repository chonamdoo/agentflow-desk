import type { RunnerConnectionStatus } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { runnerStatusText } from "@/lib/runner-status";

const status = (patch: Partial<RunnerConnectionStatus>): RunnerConnectionStatus => ({
  state: "connected",
  runnerId: "r1",
  version: "0.0.0",
  providers: [],
  lastError: null,
  ...patch,
});

describe("runnerStatusText (#14)", () => {
  it("shows when the attached runner stops answering and clears on recovery", () => {
    expect(runnerStatusText("open", status({ responsive: false }))).toMatchObject({
      tone: "failed",
      label: "Runner unresponsive",
    });
    expect(runnerStatusText("open", status({ responsive: true })).label).toBe("Ready");
  });

  it("maps disconnected without error to neutral idle tone", () => {
    expect(runnerStatusText("open", status({ state: "disconnected", lastError: null }))).toMatchObject({
      tone: "idle",
    });
    expect(runnerStatusText("open", status({ state: "disconnected", lastError: "boom" }))).toMatchObject({
      tone: "failed",
    });
  });
});
