export type PowerGateDeferReason = "unsettled" | "dark_wake" | "power_epoch_changed" | "released";

export interface PowerStateProvider {
  isDarkWake(): boolean;
  isSettled(): boolean;
  epoch(): number;
  holdAwake(reason: string): () => void;
  awakeNow(): number;
  wallNow(): number;
}

export type PowerGateDecision =
  | {
      readonly allowed: true;
      readonly epoch: number;
      readonly awakeElapsedMs: number;
      readonly wallElapsedMs: number;
    }
  | {
      readonly allowed: false;
      readonly reason: PowerGateDeferReason;
      readonly initialEpoch: number;
      readonly currentEpoch: number;
    };

export interface BackgroundRunLease {
  readonly initialEpoch: number;
  beforeDelivery(): PowerGateDecision;
  awakeElapsedMs(): number;
  wallElapsedMs(): number;
  release(): void;
}

export type BeginBackgroundRunResult =
  | { readonly ok: true; readonly lease: BackgroundRunLease }
  | { readonly ok: false; readonly reason: "unsettled" | "dark_wake"; readonly epoch: number };

export type RunGateOutcome<TDelivered> =
  | {
      readonly status: "delivered";
      readonly value: TDelivered;
      readonly epoch: number;
      readonly awakeElapsedMs: number;
      readonly wallElapsedMs: number;
    }
  | {
      readonly status: "deferred";
      readonly reason: PowerGateDeferReason;
      readonly initialEpoch: number;
      readonly currentEpoch: number;
      readonly awakeElapsedMs: number;
      readonly wallElapsedMs: number;
    };

export function createFailClosedPowerStateProvider(): PowerStateProvider {
  return {
    isDarkWake: () => true,
    isSettled: () => false,
    epoch: () => 0,
    holdAwake: (_reason: string) => () => {},
    awakeNow: () => Math.floor(process.uptime() * 1000),
    wallNow: () => Date.now(),
  };
}

export class BackgroundRunPower {
  private readonly provider: PowerStateProvider;

  constructor(provider: PowerStateProvider) {
    if (!provider) {
      throw new TypeError("BackgroundRunPower requires a PowerStateProvider");
    }
    this.provider = provider;
  }

  settled(): boolean {
    return this.provider.isSettled();
  }

  checkFullWake(): boolean {
    return this.provider.isSettled() && !this.provider.isDarkWake();
  }

  awakeNow(): number {
    return this.provider.awakeNow();
  }

  wallNow(): number {
    return this.provider.wallNow();
  }

  currentEpoch(): number {
    return this.provider.epoch();
  }

  beginRun(reason: string): BeginBackgroundRunResult {
    const initialEpoch = this.provider.epoch();
    if (!this.provider.isSettled()) {
      return { ok: false, reason: "unsettled", epoch: initialEpoch };
    }
    if (this.provider.isDarkWake()) {
      return { ok: false, reason: "dark_wake", epoch: initialEpoch };
    }

    const startAwakeMs = this.provider.awakeNow();
    const startWallMs = this.provider.wallNow();
    const releaseHold = this.provider.holdAwake(reason);
    let released = false;

    const awakeElapsedMs = () => Math.max(0, this.provider.awakeNow() - startAwakeMs);
    const wallElapsedMs = () => Math.max(0, this.provider.wallNow() - startWallMs);

    const lease: BackgroundRunLease = {
      initialEpoch,
      beforeDelivery: (): PowerGateDecision => {
        const currentEpoch = this.provider.epoch();
        if (released) {
          return {
            allowed: false,
            reason: "released",
            initialEpoch,
            currentEpoch,
          };
        }
        if (!this.provider.isSettled()) {
          return {
            allowed: false,
            reason: "unsettled",
            initialEpoch,
            currentEpoch,
          };
        }
        if (this.provider.isDarkWake()) {
          return {
            allowed: false,
            reason: "dark_wake",
            initialEpoch,
            currentEpoch,
          };
        }
        if (currentEpoch !== initialEpoch) {
          return {
            allowed: false,
            reason: "power_epoch_changed",
            initialEpoch,
            currentEpoch,
          };
        }
        return {
          allowed: true,
          epoch: currentEpoch,
          awakeElapsedMs: awakeElapsedMs(),
          wallElapsedMs: wallElapsedMs(),
        };
      },
      awakeElapsedMs,
      wallElapsedMs,
      release: () => {
        if (released) return;
        released = true;
        releaseHold();
      },
    };

    return { ok: true, lease };
  }
}

export async function runGate<TPrepared, TDelivered>(
  power: BackgroundRunPower,
  options: {
    readonly reason: string;
    readonly prepare: (lease: BackgroundRunLease) => Promise<TPrepared>;
    readonly deliver: (
      prepared: TPrepared,
      lease: BackgroundRunLease,
    ) => Promise<TDelivered> | TDelivered;
  },
): Promise<RunGateOutcome<TDelivered>> {
  const started = power.beginRun(options.reason);
  if (!started.ok) {
    return {
      status: "deferred",
      reason: started.reason,
      initialEpoch: started.epoch,
      currentEpoch: started.epoch,
      awakeElapsedMs: 0,
      wallElapsedMs: 0,
    };
  }

  const { lease } = started;
  try {
    const prepared = await options.prepare(lease);
    const decision = lease.beforeDelivery();
    if (!decision.allowed) {
      return {
        status: "deferred",
        reason: decision.reason,
        initialEpoch: decision.initialEpoch,
        currentEpoch: decision.currentEpoch,
        awakeElapsedMs: lease.awakeElapsedMs(),
        wallElapsedMs: lease.wallElapsedMs(),
      };
    }
    const value = await options.deliver(prepared, lease);
    return {
      status: "delivered",
      value,
      epoch: decision.epoch,
      awakeElapsedMs: decision.awakeElapsedMs,
      wallElapsedMs: decision.wallElapsedMs,
    };
  } finally {
    lease.release();
  }
}
