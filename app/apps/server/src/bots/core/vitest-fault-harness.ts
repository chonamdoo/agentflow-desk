export interface BotVitestFaults {
  readonly alwaysAllow?: boolean;
  readonly disableUnknownToolFailClosed?: boolean;
  readonly disableTaintCeiling?: boolean;
  readonly disableScopeCheck?: boolean;
  readonly disableEpochCheck?: boolean;
  readonly disablePolicyEstopCheck?: boolean;
  readonly disableApprovalCasEpochCheck?: boolean;
  readonly disableApprovalSingleUseCheck?: boolean;
  readonly disableApprovalEstopCheck?: boolean;
  readonly disableGuardAtomicCapCheck?: boolean;
  readonly disableAuthorizeAtomicTx?: boolean;
  readonly disableEphemeralDualDeductAtomicRollback?: boolean;
  readonly disableLedgerEstopCheck?: boolean;
  readonly disableDdlProductionGuard?: boolean;
  readonly disableChannelTicketSingleUseCas?: boolean;
  readonly disableChannelTicketExpiryCheck?: boolean;
  readonly disableRetentionActiveRunGuard?: boolean;
  readonly disableRetentionUnsealedDeliverableGuard?: boolean;
  readonly disableRetentionEstopGuard?: boolean;
  readonly disableRetentionArchiveVerifyBeforeDelete?: boolean;
  readonly disableActionPolicyGate?: boolean;
  readonly disableProjectReadPermissionCheck?: boolean;
  readonly onBeforeRetentionArchiveVerify?: (paths: {
    readonly archivePath: string;
    readonly manifestPath: string;
  }) => void;
}

let activeVitestFaults: BotVitestFaults | undefined;

function assertVitestEnvironment(): void {
  if (process.env.VITEST !== "true") {
    throw new Error("test_fault_forbidden_outside_vitest");
  }
}

export function readActiveVitestFaults(): BotVitestFaults | undefined {
  if (process.env.VITEST !== "true") {
    return undefined;
  }
  return activeVitestFaults;
}

export function withBotTestFaults<T>(faults: BotVitestFaults, fn: () => T): T {
  assertVitestEnvironment();
  const prev = activeVitestFaults;
  activeVitestFaults = Object.freeze({ ...faults });
  try {
    return fn();
  } finally {
    activeVitestFaults = prev;
  }
}

export async function withBotTestFaultsAsync<T>(
  faults: BotVitestFaults,
  fn: () => Promise<T>,
): Promise<T> {
  assertVitestEnvironment();
  const prev = activeVitestFaults;
  activeVitestFaults = Object.freeze({ ...faults });
  try {
    return await fn();
  } finally {
    activeVitestFaults = prev;
  }
}
