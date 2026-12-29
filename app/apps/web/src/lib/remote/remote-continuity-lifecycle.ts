import {
  canAutoRetry,
  DEFAULT_REMOTE_ADAPTER_CONFIG,
  isZeroRttForbiddenOperation,
  RemoteContinuityAdapter,
  type RemoteContinuityAdapterConfig,
  type RemoteOperationKind,
} from "./remote-continuity-adapter";

export const REMOTE_ENCRYPTED_CAPABILITY_ID = "remote.encrypted";
const REMOTE_CAPABILITIES_SCHEMA = 1;
const MAX_SETTLED_MUTATIONS = 512;

export type RemoteRelayLifecycleState = "idle" | "connecting" | "connected" | "disconnected";
export type RemoteNetworkLifecycleKind =
  | "unknown"
  | "wifi"
  | "cellular"
  | "ethernet"
  | "online"
  | "offline";

export interface CapabilitiesLike {
  readonly schema: number;
  readonly items: Readonly<Record<string, { readonly state: string; readonly reason?: string }>>;
}

export interface EncryptedRemoteExposureInput {
  readonly optInEnabled: boolean;
  readonly capabilities?: CapabilitiesLike;
  readonly requiredVerificationPassed: boolean;
}

export interface LifecycleRequestToken {
  readonly hostId: string | null;
  readonly connectionEpoch: number;
  readonly permissionEpoch: number;
  readonly revoked: boolean;
}

export type ResponseDisposition =
  | { readonly accept: true }
  | {
      readonly accept: false;
      readonly reason: "revoked" | "stale_host" | "stale_epoch" | "stale_permission_epoch";
    };

export interface ReadRecoveryPlan {
  readonly hostId: string | null;
  readonly connectionEpoch: number;
  readonly permissionEpoch: number;
  readonly wsFromSeq: number;
  readonly agUiLastEventId: string | null;
  readonly computerLastEventId: string | null;
  readonly requiresResync: boolean;
}

export interface DisconnectLifecycleOutcome {
  readonly relayState: RemoteRelayLifecycleState;
  readonly connectionEpoch: number;
  readonly readRecoveryPending: boolean;
  readonly autoResendMutations: readonly [];
  readonly calledAbort: false;
  readonly calledHoldDisconnect: false;
}

export interface NetworkChangeLifecycleOutcome {
  readonly networkKind: RemoteNetworkLifecycleKind;
  readonly relayState: RemoteRelayLifecycleState;
  readonly treatedAsRevocation: false;
  readonly treatedAsUserAbort: false;
  readonly autoResendMutations: readonly [];
}

export interface RevocationLifecycleOutcome {
  readonly revoked: true;
  readonly connectionEpoch: number;
  readonly permissionEpoch: number;
  readonly clearedReadState: true;
  readonly clearedMutations: true;
  readonly autoResendMutations: readonly [];
}

export interface BackgroundReturnOutcome {
  readonly shouldRecoverReads: boolean;
  readonly readPlan: ReadRecoveryPlan | null;
  readonly autoResendMutations: readonly [];
  readonly reason: "revoked" | "recovery_pending" | "relay_not_connected" | "connected";
}

export interface MutationRegistrationResult {
  readonly accepted: boolean;
  readonly mutationKey: string | null;
  readonly reason:
    | "accepted"
    | "revoked"
    | "stale_host"
    | "stale_epoch"
    | "stale_permission_epoch"
    | "read_not_mutation"
    | "duplicate_in_flight"
    | "duplicate_settled"
    | "unknown_outcome_pending";
  readonly autoRetryAllowed: false;
  readonly idempotencyContractExists: boolean;
  readonly zeroRttForbidden: boolean;
}

export interface RemoteContinuityLifecycleSnapshot {
  readonly hostId: string | null;
  readonly connectionEpoch: number;
  readonly permissionEpoch: number;
  readonly optInEnabled: boolean;
  readonly serverCapabilityAvailable: boolean;
  readonly requiredVerificationPassed: boolean;
  readonly encryptedRemoteExposed: boolean;
  readonly revoked: boolean;
  readonly relayState: RemoteRelayLifecycleState;
  readonly networkKind: RemoteNetworkLifecycleKind;
  readonly readRecoveryPending: boolean;
  readonly lastWsSeq: number;
  readonly lastAgUiEventId: string | null;
  readonly lastComputerEventId: string | null;
  readonly inFlightMutationCount: number;
  readonly unknownOutcomeMutationCount: number;
  readonly settledMutationCount: number;
}

export interface RemoteContinuityLifecycleOptions {
  readonly hostId?: string | null;
  readonly optInEnabled?: boolean;
  readonly requiredVerificationPassed?: boolean;
  readonly adapter?: RemoteContinuityAdapter;
  readonly adapterConfig?: Partial<RemoteContinuityAdapterConfig>;
  readonly now?: () => number;
}

interface InFlightMutationEntry {
  readonly operation: RemoteOperationKind;
  readonly connectionEpoch: number;
}

function isEncryptedRemoteCapabilityAvailable(capabilities: CapabilitiesLike | undefined): boolean {
  if (!capabilities || capabilities.schema !== REMOTE_CAPABILITIES_SCHEMA) {
    return false;
  }
  const entry = capabilities.items[REMOTE_ENCRYPTED_CAPABILITY_ID];
  return entry?.state === "available";
}

export function isEncryptedRemoteExposureAllowed(input: EncryptedRemoteExposureInput): boolean {
  if (input.optInEnabled !== true) return false;
  if (input.requiredVerificationPassed !== true) return false;
  return isEncryptedRemoteCapabilityAvailable(input.capabilities);
}

export class RemoteContinuityLifecycle {
  private readonly adapter: RemoteContinuityAdapter;
  private readonly now: () => number;
  private hostId: string | null;
  private optInEnabled: boolean;
  private serverCapabilityAvailable = false;
  private requiredVerificationPassed: boolean;
  private connectionEpoch = 0;
  private permissionEpoch = 0;
  private revoked = false;
  private relayState: RemoteRelayLifecycleState = "idle";
  private networkKind: RemoteNetworkLifecycleKind = "unknown";
  private readRecoveryPending = false;
  private lastWsSeq = 0;
  private lastAgUiEventId: string | null = null;
  private lastComputerEventId: string | null = null;
  private nextMutationNonce = 1;
  private readonly inFlightMutations = new Map<string, InFlightMutationEntry>();
  private readonly unknownOutcomeMutations = new Set<string>();
  private readonly settledMutations = new Set<string>();
  private readonly settledOrder: string[] = [];

  constructor(options: RemoteContinuityLifecycleOptions = {}) {
    this.now = options.now ?? (() => Date.now());
    this.hostId = options.hostId ?? null;
    this.optInEnabled = options.optInEnabled === true;
    this.requiredVerificationPassed = options.requiredVerificationPassed === true;
    this.adapter =
      options.adapter ??
      new RemoteContinuityAdapter({
        ...DEFAULT_REMOTE_ADAPTER_CONFIG,
        ...options.adapterConfig,
        enabled: false,
      });
  }

  getAdapter(): RemoteContinuityAdapter {
    return this.adapter;
  }

  canExposeEncryptedRemote(): boolean {
    if (this.revoked) return false;
    return (
      this.optInEnabled === true &&
      this.serverCapabilityAvailable === true &&
      this.requiredVerificationPassed === true
    );
  }

  updateAvailability(input: {
    readonly optInEnabled?: boolean;
    readonly capabilities?: CapabilitiesLike;
    readonly requiredVerificationPassed?: boolean;
  }): boolean {
    if (this.revoked) {
      this.optInEnabled = false;
      this.serverCapabilityAvailable = false;
      this.requiredVerificationPassed = false;
      if (this.adapter.isEnabled()) {
        this.adapter.disable();
      }
      return false;
    }
    if (input.optInEnabled !== undefined) {
      this.optInEnabled = input.optInEnabled === true;
    }
    if ("capabilities" in input) {
      this.serverCapabilityAvailable = isEncryptedRemoteCapabilityAvailable(input.capabilities);
    }
    if (input.requiredVerificationPassed !== undefined) {
      this.requiredVerificationPassed = input.requiredVerificationPassed === true;
    }
    const exposed = this.canExposeEncryptedRemote();
    if (!exposed && this.adapter.isEnabled()) {
      this.adapter.disable();
    }
    return exposed;
  }

  captureRequestToken(): LifecycleRequestToken {
    return {
      hostId: this.hostId,
      connectionEpoch: this.connectionEpoch,
      permissionEpoch: this.permissionEpoch,
      revoked: this.revoked,
    };
  }

  shouldAcceptResponse(token: LifecycleRequestToken): ResponseDisposition {
    if (this.revoked || token.revoked) {
      return { accept: false, reason: "revoked" };
    }
    if (token.hostId !== this.hostId) {
      return { accept: false, reason: "stale_host" };
    }
    if (token.connectionEpoch !== this.connectionEpoch) {
      return { accept: false, reason: "stale_epoch" };
    }
    if (token.permissionEpoch !== this.permissionEpoch) {
      return { accept: false, reason: "stale_permission_epoch" };
    }
    return { accept: true };
  }

  onHostSwitched(nextHostId: string | null, nowMs = this.now()): RemoteContinuityLifecycleSnapshot {
    if (nextHostId === this.hostId) {
      return this.snapshot();
    }
    if (this.adapter.isEnabled() && !this.adapter.isRevoked()) {
      this.adapter.disconnect("transport_lost", nowMs);
      this.adapter.disable();
    }
    this.hostId = nextHostId;
    this.connectionEpoch += 1;
    this.serverCapabilityAvailable = false;
    this.requiredVerificationPassed = false;
    this.relayState = "idle";
    this.readRecoveryPending = false;
    this.resetReadCursors();
    this.clearMutationTracking();
    return this.snapshot();
  }

  onRelayConnected(): void {
    if (this.revoked) return;
    this.relayState = "connected";
    this.readRecoveryPending = false;
  }

  onRelayDisconnected(nowMs = this.now()): DisconnectLifecycleOutcome {
    const droppedEpoch = this.connectionEpoch;
    this.connectionEpoch += 1;
    this.relayState = "disconnected";
    this.readRecoveryPending = !this.revoked;
    for (const [key, entry] of this.inFlightMutations) {
      if (entry.connectionEpoch <= droppedEpoch) {
        this.inFlightMutations.delete(key);
        this.unknownOutcomeMutations.add(key);
      }
    }
    if (this.adapter.isEnabled() && !this.adapter.isRevoked()) {
      this.adapter.disconnect("transport_lost", nowMs);
    }
    return {
      relayState: this.relayState,
      connectionEpoch: this.connectionEpoch,
      readRecoveryPending: this.readRecoveryPending,
      autoResendMutations: [],
      calledAbort: false,
      calledHoldDisconnect: false,
    };
  }

  onNetworkChanged(kind: RemoteNetworkLifecycleKind): NetworkChangeLifecycleOutcome {
    this.networkKind = kind;
    if (
      this.adapter.isEnabled() &&
      !this.adapter.isRevoked() &&
      (kind === "offline" || kind === "cellular")
    ) {
      this.adapter.resetLanDwell();
    }
    return {
      networkKind: this.networkKind,
      relayState: this.relayState,
      treatedAsRevocation: false,
      treatedAsUserAbort: false,
      autoResendMutations: [],
    };
  }

  onPermissionRevoked(nowMs = this.now()): RevocationLifecycleOutcome {
    this.revoked = true;
    this.connectionEpoch += 1;
    this.permissionEpoch += 1;
    this.optInEnabled = false;
    this.serverCapabilityAvailable = false;
    this.requiredVerificationPassed = false;
    this.relayState = "disconnected";
    this.readRecoveryPending = false;
    this.resetReadCursors();
    this.clearMutationTracking();
    if (!this.adapter.isRevoked()) {
      this.adapter.disconnect("device_revoked", nowMs);
    }
    return {
      revoked: true,
      connectionEpoch: this.connectionEpoch,
      permissionEpoch: this.permissionEpoch,
      clearedReadState: true,
      clearedMutations: true,
      autoResendMutations: [],
    };
  }

  onBackgroundReturn(): BackgroundReturnOutcome {
    if (this.revoked) {
      return {
        shouldRecoverReads: false,
        readPlan: null,
        autoResendMutations: [],
        reason: "revoked",
      };
    }
    if (this.readRecoveryPending) {
      return {
        shouldRecoverReads: true,
        readPlan: this.buildReadRecoveryPlan(),
        autoResendMutations: [],
        reason: "recovery_pending",
      };
    }
    if (this.relayState !== "connected") {
      this.readRecoveryPending = true;
      return {
        shouldRecoverReads: true,
        readPlan: this.buildReadRecoveryPlan(),
        autoResendMutations: [],
        reason: "relay_not_connected",
      };
    }
    return {
      shouldRecoverReads: false,
      readPlan: null,
      autoResendMutations: [],
      reason: "connected",
    };
  }

  onUserAbort(nowMs = this.now()): { calledAbort: boolean } {
    if (this.revoked || !this.adapter.isEnabled() || this.adapter.isRevoked()) {
      return { calledAbort: false };
    }
    const result = this.adapter.disconnect("user_abort", nowMs);
    return { calledAbort: result.callAbort };
  }

  recordReadCursor(input: {
    readonly wsSeq?: number;
    readonly agUiLastEventId?: string | null;
    readonly computerLastEventId?: string | null;
    readonly uiApplied: boolean;
  }): boolean {
    if (this.revoked || input.uiApplied !== true) {
      return false;
    }
    if (typeof input.wsSeq === "number" && Number.isInteger(input.wsSeq) && input.wsSeq >= 0) {
      if (input.wsSeq > this.lastWsSeq) {
        this.lastWsSeq = input.wsSeq;
      }
    }
    if (input.agUiLastEventId !== undefined && input.agUiLastEventId !== null) {
      this.lastAgUiEventId = input.agUiLastEventId;
    }
    if (input.computerLastEventId !== undefined && input.computerLastEventId !== null) {
      this.lastComputerEventId = input.computerLastEventId;
    }
    return true;
  }

  resetReadCursorOnResync(wsSeq: number): boolean {
    if (this.revoked || !Number.isInteger(wsSeq) || wsSeq < 0) {
      return false;
    }
    this.lastWsSeq = wsSeq;
    return true;
  }

  buildReadRecoveryPlan(): ReadRecoveryPlan {
    return {
      hostId: this.hostId,
      connectionEpoch: this.connectionEpoch,
      permissionEpoch: this.permissionEpoch,
      wsFromSeq: this.lastWsSeq,
      agUiLastEventId: this.lastAgUiEventId,
      computerLastEventId: this.lastComputerEventId,
      requiresResync: this.readRecoveryPending,
    };
  }

  registerMutation(
    operation: RemoteOperationKind,
    clientMessageId: string | null | undefined,
    token?: LifecycleRequestToken,
    requestKey?: string | null,
  ): MutationRegistrationResult {
    const zeroRttForbidden = isZeroRttForbiddenOperation(operation);
    const idempotencyContractExists = canAutoRetry({
      operation,
      clientMessageId: clientMessageId ?? undefined,
    });
    if (token) {
      const disposition = this.shouldAcceptResponse(token);
      if (!disposition.accept) {
        return {
          accepted: false,
          mutationKey: null,
          reason: disposition.reason,
          autoRetryAllowed: false,
          idempotencyContractExists,
          zeroRttForbidden,
        };
      }
    } else if (this.revoked) {
      return {
        accepted: false,
        mutationKey: null,
        reason: "revoked",
        autoRetryAllowed: false,
        idempotencyContractExists,
        zeroRttForbidden,
      };
    }
    if (operation === "read") {
      return {
        accepted: false,
        mutationKey: null,
        reason: "read_not_mutation",
        autoRetryAllowed: false,
        idempotencyContractExists: true,
        zeroRttForbidden: false,
      };
    }
    const key = this.mutationKey(operation, clientMessageId, requestKey);
    if (this.inFlightMutations.has(key)) {
      return {
        accepted: false,
        mutationKey: key,
        reason: "duplicate_in_flight",
        autoRetryAllowed: false,
        idempotencyContractExists,
        zeroRttForbidden,
      };
    }
    if (idempotencyContractExists && this.settledMutations.has(key)) {
      return {
        accepted: false,
        mutationKey: key,
        reason: "duplicate_settled",
        autoRetryAllowed: false,
        idempotencyContractExists,
        zeroRttForbidden,
      };
    }
    if (idempotencyContractExists && this.unknownOutcomeMutations.has(key)) {
      return {
        accepted: false,
        mutationKey: key,
        reason: "unknown_outcome_pending",
        autoRetryAllowed: false,
        idempotencyContractExists,
        zeroRttForbidden,
      };
    }
    this.inFlightMutations.set(key, {
      operation,
      connectionEpoch: token ? token.connectionEpoch : this.connectionEpoch,
    });
    return {
      accepted: true,
      mutationKey: key,
      reason: "accepted",
      autoRetryAllowed: false,
      idempotencyContractExists,
      zeroRttForbidden,
    };
  }

  settleMutation(
    operation: RemoteOperationKind,
    clientMessageId: string | null | undefined,
    token?: LifecycleRequestToken,
    mutationKeyOverride?: string | null,
  ): boolean {
    if (token && !this.shouldAcceptResponse(token).accept) {
      return false;
    }
    if (this.revoked) {
      return false;
    }
    const key =
      typeof mutationKeyOverride === "string" && mutationKeyOverride.length > 0
        ? mutationKeyOverride
        : this.existingOrIdempotentKey(operation, clientMessageId);
    const removed = this.inFlightMutations.delete(key);
    this.unknownOutcomeMutations.delete(key);
    const idempotencyContractExists = canAutoRetry({
      operation,
      clientMessageId: clientMessageId ?? undefined,
    });
    if (idempotencyContractExists && !this.settledMutations.has(key)) {
      this.settledMutations.add(key);
      this.settledOrder.push(key);
      if (this.settledOrder.length > MAX_SETTLED_MUTATIONS) {
        const oldest = this.settledOrder.shift();
        if (oldest !== undefined) {
          this.settledMutations.delete(oldest);
        }
      }
    }
    return removed;
  }

  releaseInFlightMutation(mutationKey: string | null | undefined): boolean {
    if (typeof mutationKey !== "string" || mutationKey.length === 0) {
      return false;
    }
    return this.inFlightMutations.delete(mutationKey);
  }

  markMutationUnknown(mutationKey: string | null | undefined): boolean {
    if (typeof mutationKey !== "string" || mutationKey.length === 0) {
      return false;
    }
    const removed = this.inFlightMutations.delete(mutationKey);
    if (removed) {
      this.unknownOutcomeMutations.add(mutationKey);
    }
    return removed;
  }

  snapshot(): RemoteContinuityLifecycleSnapshot {
    return {
      hostId: this.hostId,
      connectionEpoch: this.connectionEpoch,
      permissionEpoch: this.permissionEpoch,
      optInEnabled: this.optInEnabled,
      serverCapabilityAvailable: this.serverCapabilityAvailable,
      requiredVerificationPassed: this.requiredVerificationPassed,
      encryptedRemoteExposed: this.canExposeEncryptedRemote(),
      revoked: this.revoked,
      relayState: this.relayState,
      networkKind: this.networkKind,
      readRecoveryPending: this.readRecoveryPending,
      lastWsSeq: this.lastWsSeq,
      lastAgUiEventId: this.lastAgUiEventId,
      lastComputerEventId: this.lastComputerEventId,
      inFlightMutationCount: this.inFlightMutations.size,
      unknownOutcomeMutationCount: this.unknownOutcomeMutations.size,
      settledMutationCount: this.settledMutations.size,
    };
  }

  private existingOrIdempotentKey(
    operation: RemoteOperationKind,
    clientMessageId: string | null | undefined,
  ): string {
    const scope = this.hostId ?? "";
    const trimmed = typeof clientMessageId === "string" ? clientMessageId.trim() : "";
    if (trimmed.length > 0) {
      return `${scope}\0${operation}\0id:${trimmed}`;
    }
    return `${scope}\0${operation}\0__op:${operation}`;
  }

  private mutationKey(
    operation: RemoteOperationKind,
    clientMessageId: string | null | undefined,
    requestKey: string | null | undefined,
  ): string {
    const scope = this.hostId ?? "";
    const trimmedId = typeof clientMessageId === "string" ? clientMessageId.trim() : "";
    if (trimmedId.length > 0) {
      return `${scope}\0${operation}\0id:${trimmedId}`;
    }
    const trimmedRequestKey = typeof requestKey === "string" ? requestKey.trim() : "";
    if (trimmedRequestKey.length > 0) {
      return `${scope}\0${operation}\0req:${trimmedRequestKey}`;
    }
    const nonce = this.nextMutationNonce++;
    return `${scope}\0${operation}\0call:${nonce}`;
  }

  private resetReadCursors(): void {
    this.lastWsSeq = 0;
    this.lastAgUiEventId = null;
    this.lastComputerEventId = null;
  }

  private clearMutationTracking(): void {
    this.inFlightMutations.clear();
    this.unknownOutcomeMutations.clear();
    this.settledMutations.clear();
    this.settledOrder.length = 0;
  }
}
