import type {
  PersonalAssistContext,
  PersonalDraft,
  PersonalDraftStyleErrorCode,
} from "@codeden/contracts";

export interface DraftVersion {
  readonly accountId: string;
  readonly deviceId: string;
  readonly session: symbol;
  readonly requestId: string;
  readonly revision: number;
}

export type DraftNotice =
  | PersonalDraftStyleErrorCode
  | "unconfirmed"
  | "invalid_reply"
  | "recheck_failed"
  | "cancelled";

export interface DraftState {
  readonly version: DraftVersion;
  readonly body: string;
  readonly phase: "ready" | "pending" | "applied" | "closed" | "ended";
  readonly run: symbol | null;
  readonly original: string | null;
  readonly notice: DraftNotice | null;
}

export type DraftAction =
  | { readonly type: "edit"; readonly at: DraftVersion; readonly body: string }
  | { readonly type: "start"; readonly at: DraftVersion; readonly run: symbol }
  | {
      readonly type: "styled";
      readonly at: DraftVersion;
      readonly run: symbol;
      readonly body: string;
    }
  | {
      readonly type: "failed";
      readonly run: symbol;
      readonly notice: DraftNotice;
      readonly retry: boolean;
    }
  | { readonly type: "undo"; readonly at: DraftVersion }
  | { readonly type: "cancel" }
  | { readonly type: "examplesChanged" }
  | { readonly type: "recheckFailed"; readonly at: DraftVersion }
  | { readonly type: "end" };

const SETTLED = { run: null, original: null } as const;

function sameVersion(a: DraftVersion, b: DraftVersion) {
  return (
    a.session === b.session &&
    a.accountId === b.accountId &&
    a.deviceId === b.deviceId &&
    a.requestId === b.requestId &&
    a.revision === b.revision
  );
}

function write(
  state: DraftState,
  body: string,
  change: Pick<DraftState, "phase" | "run" | "original" | "notice">,
): DraftState {
  return {
    ...change,
    body,
    version: { ...state.version, revision: state.version.revision + 1 },
  };
}

function restore(state: DraftState, notice: DraftNotice | null): DraftState {
  if (state.phase !== "applied" || state.original === null) return state;
  return write(state, state.original, { ...SETTLED, phase: "closed", notice });
}

export function openDraftState(draft: PersonalDraft, owner: PersonalAssistContext): DraftState {
  return {
    ...SETTLED,
    version: {
      accountId: owner.accountId,
      deviceId: owner.deviceId,
      session: Symbol("personal-draft"),
      requestId: draft.requestId,
      revision: 0,
    },
    body: draft.draft,
    phase: "ready",
    notice: null,
  };
}

export function reduceDraft(state: DraftState, action: DraftAction): DraftState {
  if (state.phase === "ended") return state;
  switch (action.type) {
    case "edit":
      if (!sameVersion(state.version, action.at)) return state;
      return write(state, action.body, { ...SETTLED, phase: "closed", notice: null });
    case "start":
      if (state.phase !== "ready" || !sameVersion(state.version, action.at)) return state;
      return { ...state, phase: "pending", run: action.run, notice: null };
    case "styled":
      if (
        state.phase !== "pending" ||
        state.run !== action.run ||
        !sameVersion(state.version, action.at)
      )
        return state;
      return write(state, action.body, {
        phase: "applied",
        run: null,
        original: state.body,
        notice: null,
      });
    case "failed":
      if (state.phase !== "pending" || state.run !== action.run) return state;
      return {
        ...state,
        ...SETTLED,
        phase: action.retry ? "ready" : "closed",
        notice: action.notice,
      };
    case "undo":
      return sameVersion(state.version, action.at) ? restore(state, null) : state;
    case "cancel":
      if (state.phase !== "pending") return state;
      return { ...state, ...SETTLED, phase: "closed", notice: "cancelled" };
    case "examplesChanged":
      if (state.phase === "pending")
        return { ...state, ...SETTLED, phase: "closed", notice: "style_changed" };
      return restore(state, "style_changed");
    case "recheckFailed":
      if (state.phase !== "applied" || !sameVersion(state.version, action.at)) return state;
      return restore(state, "recheck_failed");
    case "end":
      return write(state, "", { ...SETTLED, phase: "ended", notice: null });
  }
}

export function createDraftStore(initial: DraftState) {
  let state = initial;
  const listeners = new Set<() => void>();
  return {
    read: () => state,
    dispatch(action: DraftAction) {
      const next = reduceDraft(state, action);
      if (next === state) return;
      state = next;
      for (const listener of [...listeners]) {
        try {
          listener();
        } catch (error) {
          reportError(error);
        }
      }
      if (state.phase === "ended") listeners.clear();
    },
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}
