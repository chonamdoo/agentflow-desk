import type { Snapshot } from "@codeden/contracts";

export type PersonalAssistCapabilityGate = "open" | "revalidating" | "blocked";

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
const listeners = new Set<AuthorityListener>();
const discardListeners = new Set<DiscardListener>();
let activeRefetcher: CapabilityRefetcher | null = null;

function notifyListeners() {
  for (const listener of [...listeners]) {
    try {
      listener();
    } catch (error) {
      reportError(error);
    }
  }
}

function notifyPersonalAssistDiscard() {
  for (const listener of [...discardListeners]) {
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

export function registerPersonalAssistCapabilityRefetcher(
  refetcher: CapabilityRefetcher,
): () => void {
  activeRefetcher = refetcher;
  state = { epoch: state.epoch + 1, gate: "open", pendingRefetchEpoch: null };
  notifyListeners();
  return () => {
    if (activeRefetcher !== refetcher) return;
    activeRefetcher = null;
    state = { epoch: state.epoch + 1, gate: "open", pendingRefetchEpoch: null };
    notifyListeners();
  };
}

export function beginPersonalAssistCapabilityRevalidation(): number {
  const epoch = state.epoch + 1;
  state = { epoch, gate: "revalidating", pendingRefetchEpoch: epoch };
  notifyPersonalAssistDiscard();
  notifyListeners();
  return epoch;
}

export function blockPersonalAssistCapability(): number {
  const epoch = state.epoch + 1;
  state = { epoch, gate: "blocked", pendingRefetchEpoch: null };
  notifyPersonalAssistDiscard();
  notifyListeners();
  return epoch;
}

export function settlePersonalAssistCapabilityRefetch(
  refetchEpoch: number,
  available: boolean,
): void {
  if (state.epoch !== refetchEpoch) return;
  state = {
    epoch: state.epoch,
    gate: available ? "open" : "blocked",
    pendingRefetchEpoch: null,
  };
  notifyListeners();
}

export function failPersonalAssistCapabilityRefetch(refetchEpoch: number): void {
  if (state.epoch !== refetchEpoch) return;
  state = {
    epoch: state.epoch,
    gate: "blocked",
    pendingRefetchEpoch: null,
  };
  notifyListeners();
}

export function isPersonalAssistEpochCurrent(epoch: number): boolean {
  return state.epoch === epoch;
}

export function reportPersonalAssistUnavailable(): void {
  if (activeRefetcher) {
    const refetchEpoch = beginPersonalAssistCapabilityRevalidation();
    activeRefetcher(refetchEpoch);
    return;
  }
  notifyPersonalAssistDiscard();
}

export function reportPersonalAssistAccessLost(): void {
  notifyPersonalAssistDiscard();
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
  state = INITIAL_STATE;
  notifyListeners();
}
