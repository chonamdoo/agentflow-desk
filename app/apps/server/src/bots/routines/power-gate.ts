export type PowerProfile = "laptop" | "always_on";

export type MissedPolicy = "skip" | "run_once_on_wake" | "catch_up";

export interface PowerStateSnapshot {
  profile: PowerProfile;
  onAcPower: boolean;
  batteryPercent: number | null;
  lowPowerMode: boolean;
}

export interface RoutinePowerSpec {
  routineId: string;
  missedPolicy: MissedPolicy;
  maxCatchUp?: number;
  critical?: boolean;
}

export interface PowerDispatchDecision {
  allowDispatch: boolean;
  result: "run" | "deferred";
  usePowerSaveBlocker: boolean;
  reason?: "low_battery" | "low_power_mode";
}

export interface WakeCoalesceTick {
  routineId: string;
  scheduledAt: number;
  result: "missed" | "run";
}

export interface WakeCoalescePlan {
  routineId: string;
  dispatchCount: number;
  missedCount: number;
  dispatchTimes: number[];
  ticks: WakeCoalesceTick[];
}

export interface PowerSaveBlockerAdapter {
  start(): number;
  stop(id: number): void;
}

const LOW_BATTERY_THRESHOLD = 20;
const MAX_CATCH_UP_BOUND = 10;

export class RoutinePowerGate {
  private readonly activeBlockers = new Map<string, number>();

  constructor(private readonly blocker?: PowerSaveBlockerAdapter) {}

  evaluateDispatch(routine: RoutinePowerSpec, power: PowerStateSnapshot): PowerDispatchDecision {
    const critical = routine.critical === true;
    if (power.profile === "laptop" && !critical) {
      if (power.lowPowerMode) {
        return {
          allowDispatch: false,
          result: "deferred",
          usePowerSaveBlocker: false,
          reason: "low_power_mode",
        };
      }
      if (
        !power.onAcPower &&
        power.batteryPercent !== null &&
        power.batteryPercent < LOW_BATTERY_THRESHOLD
      ) {
        return {
          allowDispatch: false,
          result: "deferred",
          usePowerSaveBlocker: false,
          reason: "low_battery",
        };
      }
    }
    const usePowerSaveBlocker = critical && power.onAcPower;
    return {
      allowDispatch: true,
      result: "run",
      usePowerSaveBlocker,
    };
  }

  acquireBlocker(runId: string, routine: RoutinePowerSpec, power: PowerStateSnapshot): boolean {
    if (!this.blocker || routine.critical !== true || !power.onAcPower) return false;
    if (this.activeBlockers.has(runId)) return true;
    const id = this.blocker.start();
    this.activeBlockers.set(runId, id);
    return true;
  }

  releaseBlocker(runId: string): boolean {
    const id = this.activeBlockers.get(runId);
    if (id === undefined) return false;
    this.activeBlockers.delete(runId);
    this.blocker?.stop(id);
    return true;
  }

  activeBlockerCount(): number {
    return this.activeBlockers.size;
  }

  planWakeCoalesce(input: {
    routine: RoutinePowerSpec;
    profile: PowerProfile;
    scheduledTickTimes: readonly number[];
    wokeAtMs: number;
  }): WakeCoalescePlan {
    const sorted = [...input.scheduledTickTimes].sort((a, b) => a - b);
    if (sorted.length === 0) {
      return {
        routineId: input.routine.routineId,
        dispatchCount: 0,
        missedCount: 0,
        dispatchTimes: [],
        ticks: [],
      };
    }

    const effectivePolicy: MissedPolicy =
      input.profile === "always_on" && input.routine.missedPolicy === "skip"
        ? "run_once_on_wake"
        : input.routine.missedPolicy;

    if (effectivePolicy === "skip") {
      return {
        routineId: input.routine.routineId,
        dispatchCount: 0,
        missedCount: sorted.length,
        dispatchTimes: [],
        ticks: sorted.map((t) => ({
          routineId: input.routine.routineId,
          scheduledAt: t,
          result: "missed",
        })),
      };
    }

    if (effectivePolicy === "run_once_on_wake") {
      const missedTicks: WakeCoalesceTick[] = sorted.map((t) => ({
        routineId: input.routine.routineId,
        scheduledAt: t,
        result: "missed",
      }));
      return {
        routineId: input.routine.routineId,
        dispatchCount: 1,
        missedCount: sorted.length,
        dispatchTimes: [input.wokeAtMs],
        ticks: [
          ...missedTicks,
          {
            routineId: input.routine.routineId,
            scheduledAt: input.wokeAtMs,
            result: "run",
          },
        ],
      };
    }

    const cap = Math.max(1, Math.min(input.routine.maxCatchUp ?? 1, MAX_CATCH_UP_BOUND));
    const dispatchCount = Math.min(sorted.length, cap);
    const missedCount = sorted.length - dispatchCount;
    const missedSlice = sorted.slice(0, missedCount);
    const runSlice = sorted.slice(missedCount);
    const ticks: WakeCoalesceTick[] = [
      ...missedSlice.map((t) => ({
        routineId: input.routine.routineId,
        scheduledAt: t,
        result: "missed" as const,
      })),
      ...runSlice.map((t) => ({
        routineId: input.routine.routineId,
        scheduledAt: t,
        result: "run" as const,
      })),
    ];
    return {
      routineId: input.routine.routineId,
      dispatchCount,
      missedCount,
      dispatchTimes: runSlice,
      ticks,
    };
  }
}
