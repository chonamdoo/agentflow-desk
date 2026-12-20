import type { Snapshot } from "@codeden/contracts";

export type PersonalAssistCapabilityGate = "open" | "revalidating" | "blocked";
type PersonalAssistBlockReason = "none" | "access_denied" | "capability";

export interface PersonalAssistAuthorityState {
  readonly epoch: number;
  readonly gate: PersonalAssistCapabilityGate;
  readonly pendingRefetchEpoch: number | null;
}

type AuthorityListener = () => void;
type DiscardListener = () => void;
type CapabilityRefetcher = (refetchEpoch: number) => void;

const INITIAL_STATE: PersonalAssistAuthorityState = {
  epoch: 0,
  gate: "open",
  pendingRefetchEpoch: null,
};

let state: PersonalAssistAuthorityState = INITIAL_STATE;
let blockReason: PersonalAssistBlockReason = "none";
let awaitingContextVerification = false;
const listeners = new Set<AuthorityListener>();
const discardListeners = new Set<DiscardListener>();
const accessLostListeners = new Set<DiscardListener>();
let activeRefetcher: CapabilityRefetcher | null = null;

function notifySet(set: Set<() => void>) {
  for (const listener of [...set]) {
    try {
      listener();
    } catch (error) {
      reportError(error);
    }
  }
}

export function getPersonalAssistAuthorityState(): PersonalAssistAuthorityState {
  return state;
}

export function subscribePersonalAssistAuthority(listener: AuthorityListener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function onPersonalAssistDiscard(listener: DiscardListener): () => void {
  discardListeners.add(listener);
  return () => {
    discardListeners.delete(listener);
  };
}

export function onPersonalAssistAccessLost(listener: DiscardListener): () => void {
  accessLostListeners.add(listener);
  return () => {
    accessLostListeners.delete(listener);
  };
}

export function registerPersonalAssistCapabilityRefetcher(
  refetcher: CapabilityRefetcher,
): () => void {
  activeRefetcher = refetcher;
  blockReason = "none";
  awaitingContextVerification = false;
  state = { epoch: state.epoch + 1, gate: "open", pendingRefetchEpoch: null };
  notifySet(listeners);
  return () => {
    if (activeRefetcher !== refetcher) return;
    activeRefetcher = null;
    blockReason = "none";
    awaitingContextVerification = false;
    state = { epoch: state.epoch + 1, gate: "open", pendingRefetchEpoch: null };
    notifySet(listeners);
  };
}

export function beginPersonalAssistCapabilityRevalidation(): number {
  const epoch = state.epoch + 1;
  blockReason = "none";
  awaitingContextVerification = false;
  state = { epoch, gate: "revalidating", pendingRefetchEpoch: epoch };
  notifySet(discardListeners);
  notifySet(listeners);
  return epoch;
}

export function blockPersonalAssistCapability(): number {
  const epoch = state.epoch + 1;
  blockReason = "capability";
  awaitingContextVerification = false;
  state = { epoch, gate: "blocked", pendingRefetchEpoch: null };
  notifySet(discardListeners);
  notifySet(listeners);
  return epoch;
}

export function settlePersonalAssistCapabilityRefetch(
  refetchEpoch: number,
  available: boolean,
): void {
  if (state.epoch !== refetchEpoch) return;
  blockReason = available ? "none" : "capability";
  awaitingContextVerification = available;
  state = {
    epoch: state.epoch,
    gate: available ? "open" : "blocked",
    pendingRefetchEpoch: null,
  };
  notifySet(listeners);
}

export function failPersonalAssistCapabilityRefetch(refetchEpoch: number): void {
  if (state.epoch !== refetchEpoch) return;
  blockReason = "capability";
  awaitingContextVerification = false;
  state = {
    epoch: state.epoch,
    gate: "blocked",
    pendingRefetchEpoch: null,
  };
  notifySet(listeners);
}

export function confirmPersonalAssistContextVerified(): void {
  awaitingContextVerification = false;
}

export function isPersonalAssistEpochCurrent(epoch: number): boolean {
  return state.epoch === epoch;
}

export function reportPersonalAssistUnavailable(): void {
  if (activeRefetcher) {
    if (awaitingContextVerification) {
      blockPersonalAssistCapability();
      return;
    }
    const refetchEpoch = beginPersonalAssistCapabilityRevalidation();
    activeRefetcher(refetchEpoch);
    return;
  }
  notifySet(discardListeners);
}

export function reportPersonalAssistAccessLost(recoverable = false): void {
  if (activeRefetcher) {
    const epoch = state.epoch + 1;
    blockReason = recoverable ? "access_denied" : "capability";
    awaitingContextVerification = false;
    state = { epoch, gate: "blocked", pendingRefetchEpoch: null };
    notifySet(discardListeners);
    notifySet(accessLostListeners);
    notifySet(listeners);
    return;
  }
  notifySet(discardListeners);
  notifySet(accessLostListeners);
}

export function requestPersonalAssistAccessRecheck(): void {
  if (!activeRefetcher || state.gate !== "blocked" || blockReason !== "access_denied") return;
  const refetchEpoch = beginPersonalAssistCapabilityRevalidation();
  activeRefetcher(refetchEpoch);
}

export function withoutPersonalReplyStyleCapability(snap: Snapshot): Snapshot {
  if (!snap.capabilities || !("personal_assist.reply_style" in snap.capabilities.items)) {
    return snap;
  }
  const { "personal_assist.reply_style": _removed, ...items } = snap.capabilities.items;
  return {
    ...snap,
    capabilities: {
      ...snap.capabilities,
      items,
    },
  };
}

export function resetPersonalAssistAuthority(): void {
  activeRefetcher = null;
  blockReason = "none";
  awaitingContextVerification = false;
  state = INITIAL_STATE;
  notifySet(listeners);
}
