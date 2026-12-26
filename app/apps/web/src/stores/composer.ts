import type {
  AutonomyLevel,
  ImageMediaType,
  ReasoningEffort,
  UserInputInit,
} from "@codeden/contracts";
import { create } from "zustand";
import {
  clearLegacyComposerLocalStorage,
  clearScopedComposerDraftStorage,
  type DraftBundle,
  type DraftStorageWarning,
  getComposerDraftAuthEpoch,
  readScopedComposerDrafts,
  sameDraftScope,
  useComposerDraftAuthEpoch,
  writeScopedComposerDrafts,
} from "./composer-draft-storage";
import { type DraftScope, draftsLocked, useConnectionStore } from "./connection";
import {
  emptyNewSessionDraft,
  getNewSessionDraft,
  type NewSessionDraft,
  type StarterIssueDraftRef,
  useNewSessionStore,
} from "./new-session";

export {
  COMPOSER_SCOPED_DRAFT_STORAGE_KEY,
  MAX_PERSISTED_ATTACHMENT_BYTES,
  MAX_PERSISTED_ATTACHMENTS_PER_DRAFT,
  MAX_PERSISTED_TOTAL_ATTACHMENT_BYTES,
} from "./composer-draft-storage";

export type ComposerAttachment =
  | {
      id: string;
      type: "image";
      name: string;
      mediaType: ImageMediaType;
      data: string;
      previewUrl: string;
    }
  | {
      id: string;
      type: "file";
      name: string;
      path: string;
      mediaType?: string;
      data?: string;
    };

export interface Draft {
  text: string;
  attachments: ComposerAttachment[];
  recipient?: { id: string; createdAt: string };
  pmIssue?: StarterIssueDraftRef;
}

export interface FailedDraftSend {
  readonly fingerprint: string;
  readonly clientMessageId: string;
  readonly epoch: number;
}

export interface TurnOptions {
  provider: string;
  model: string | null;
  effort: ReasoningEffort | null;
  autonomy: AutonomyLevel;
}

type PendingFocusSource = "approval_revision" | "answer_quote" | "choice_write_own" | "side_chat";

interface PendingFocus {
  readonly draftKey: string;
  readonly source: PendingFocusSource;
  readonly token: number;
  readonly epoch: number;
}

interface ComposerState {
  drafts: Record<string, Draft>;
  options: Record<string, TurnOptions>;
  focusToken: number;
  pendingFocus: PendingFocus | null;
  storageWarning: DraftStorageWarning;
  setText: (sessionId: string, text: string) => void;
  setRecipient: (sessionId: string, recipient: Draft["recipient"]) => void;
  setPmIssue: (sessionId: string, issue: Draft["pmIssue"]) => void;
  addAttachments: (
    sessionId: string,
    items: ComposerAttachment[],
    scope?: DraftScope | null,
  ) => void;
  removeAttachment: (sessionId: string, id: string) => void;
  clear: (sessionId: string) => void;
  setOptions: (sessionId: string, options: Partial<TurnOptions>, fallback: TurnOptions) => void;
  focus: () => void;
  requestPendingFocus: (draftKey: string, source: PendingFocusSource) => void;
  clearPendingFocus: (token?: number) => void;
}

const empty: Draft = { text: "", attachments: [] };

function clearedDraft(draft: Draft): Draft {
  return draft.recipient ? { ...empty, recipient: draft.recipient } : empty;
}

export function getDraft(state: { drafts: Record<string, Draft> }, sessionId: string): Draft {
  return state.drafts[sessionId] ?? empty;
}

export const newSessionDraftKey = (projectId: string) => `new:${projectId}`;

function save(drafts: Record<string, Draft>) {
  const { auth, draftScope } = useConnectionStore.getState();
  if (auth !== "ok" || !draftScope) return null;
  return writeScopedComposerDrafts(draftScope, {
    drafts,
    newSessions: useNewSessionStore.getState().drafts,
  });
}

let nextPendingFocusToken = 0;

export const useComposerStore = create<ComposerState>()((set) => {
  const update = (id: string, change: (draft: Draft) => Draft) => {
    if (draftsLocked(useConnectionStore.getState())) return;
    set((s) => {
      const drafts = { ...s.drafts, [id]: change(getDraft(s, id)) };
      return { drafts, storageWarning: save(drafts) };
    });
  };
  return {
    drafts: {},
    options: {},
    focusToken: 0,
    pendingFocus: null,
    storageWarning: null,
    setText: (id, text) => update(id, (d) => ({ ...d, text })),
    setRecipient: (id, recipient) => update(id, (d) => ({ ...d, recipient })),
    setPmIssue: (id, pmIssue) => update(id, (d) => ({ ...d, pmIssue })),
    addAttachments: (id, items, scope) => {
      const append = (draft: Draft) => ({
        ...draft,
        attachments: [...draft.attachments, ...items],
      });
      if (scope && suspended) {
        if (!sameDraftScope(scope, suspended.scope)) return;
        updateSuspendedDraft(suspended, id, append(getDraft(suspended, id)));
      } else {
        update(id, append);
      }
    },
    removeAttachment: (id, attachmentId) =>
      update(id, (d) => ({
        ...d,
        attachments: d.attachments.filter((a) => a.id !== attachmentId),
      })),
    clear: (id) => update(id, clearedDraft),
    setOptions: (sessionId, options, fallback) => {
      if (draftsLocked(useConnectionStore.getState())) return;
      set((s) => ({
        options: {
          ...s.options,
          [sessionId]: { ...(s.options[sessionId] ?? fallback), ...options },
        },
      }));
    },
    focus: () => set((s) => ({ focusToken: s.focusToken + 1, pendingFocus: null })),
    requestPendingFocus: (draftKey, source) => {
      if (draftsLocked(useConnectionStore.getState())) return;
      nextPendingFocusToken += 1;
      set({
        pendingFocus: {
          draftKey,
          source,
          token: nextPendingFocusToken,
          epoch: getComposerDraftAuthEpoch(),
        },
      });
    },
    clearPendingFocus: (token) =>
      set((s) => {
        if (!s.pendingFocus) return s;
        if (token !== undefined && s.pendingFocus.token !== token) return s;
        return { pendingFocus: null };
      }),
  };
});

function matchesSessionPath(pathname: string, sessionId: string): boolean {
  const prefix = "/sessions/";
  if (!pathname.startsWith(prefix)) return false;
  const raw = pathname.slice(prefix.length);
  if (!raw || raw.includes("/")) return false;
  if (raw === sessionId) return true;
  try {
    return decodeURIComponent(raw) === sessionId;
  } catch {
    return false;
  }
}

export function expirePendingComposerFocusForPath(pathname: string): void {
  const pending = useComposerStore.getState().pendingFocus;
  if (!pending) return;
  if (!matchesSessionPath(pathname, pending.draftKey)) {
    useComposerStore.setState({ pendingFocus: null });
  }
}

interface SuspendedDrafts extends DraftBundle {
  scope: DraftScope;
  options: ComposerState["options"];
  firstMessages: Record<string, UserInputInit>;
}

let suspended: SuspendedDrafts | null = null;
let restoring = false;
const failedDraftSends = new Map<string, FailedDraftSend>();

function updateSuspendedDraft(state: SuspendedDrafts, key: string, draft: Draft) {
  failedDraftSends.delete(key);
  state.drafts = { ...state.drafts, [key]: draft };
  writeScopedComposerDrafts(state.scope, state);
}

function replaceDrafts({ drafts, newSessions }: DraftBundle, prior?: SuspendedDrafts | null) {
  restoring = true;
  try {
    useNewSessionStore.setState({ drafts: newSessions, firstMessages: prior?.firstMessages ?? {} });
    useComposerStore.setState({
      drafts,
      options: prior?.options ?? {},
      pendingFocus: null,
      storageWarning: null,
    });
  } finally {
    restoring = false;
  }
}

export function purgePersistedComposerDrafts(): void {
  suspended = null;
  failedDraftSends.clear();
  clearScopedComposerDraftStorage();
  replaceDrafts({ drafts: {}, newSessions: {} });
}

export function hydrateComposerDrafts(): void {
  const { auth, draftScope } = useConnectionStore.getState();
  if (auth !== "ok" || !draftScope) return;
  if (suspended && !sameDraftScope(suspended.scope, draftScope)) {
    purgePersistedComposerDrafts();
    return;
  }
  const saved = suspended ?? readScopedComposerDrafts();
  const drafts = useComposerStore.getState().drafts;
  const newSessions = useNewSessionStore.getState().drafts;
  const pending = Object.keys(drafts).length > 0 || Object.keys(newSessions).length > 0;
  const resuming = suspended;
  suspended = null;
  if (saved) {
    replaceDrafts(
      pending
        ? {
            drafts: { ...saved.drafts, ...drafts },
            newSessions: { ...saved.newSessions, ...newSessions },
          }
        : saved,
      resuming,
    );
  }
  if (pending || resuming) {
    useComposerStore.setState({ storageWarning: save(useComposerStore.getState().drafts) });
  }
}

export interface NewSessionSubmission {
  projectId: string;
  epoch: number;
  scope: DraftScope | null;
  draft: Draft;
  options: NewSessionDraft;
}

export function captureNewSessionDraft(projectId: string): NewSessionSubmission {
  return {
    projectId,
    epoch: getComposerDraftAuthEpoch(),
    scope: useConnectionStore.getState().draftScope,
    draft: getDraft(useComposerStore.getState(), newSessionDraftKey(projectId)),
    options: getNewSessionDraft(useNewSessionStore.getState(), projectId),
  };
}

export function completeNewSessionDraft(
  submitted: NewSessionSubmission,
  sessionId: string,
  input?: UserInputInit,
): boolean {
  const { projectId, draft, options, scope } = submitted;
  const key = newSessionDraftKey(projectId);
  const held = scope ? suspended : null;
  if (scope && held && !sameDraftScope(scope, held.scope)) return false;
  const sessions = useNewSessionStore.getState();
  if (input) {
    if (held) held.firstMessages = { ...held.firstMessages, [sessionId]: input };
    else sessions.setFirstMessage(sessionId, input);
  }
  const currentOptions = held
    ? (held.newSessions[projectId] ?? emptyNewSessionDraft)
    : getNewSessionDraft(sessions, projectId);
  if (currentOptions !== options || getDraft(held ?? useComposerStore.getState(), key) !== draft) {
    return false;
  }
  if (held) {
    const { [projectId]: _sent, ...remaining } = held.newSessions;
    held.newSessions = remaining;
    updateSuspendedDraft(held, key, clearedDraft(draft));
  } else {
    useComposerStore.getState().clear(key);
    sessions.reset(projectId);
  }
  return true;
}

export function clearDeliveredIssue(key: string, issue: StarterIssueDraftRef) {
  const state = suspended ?? useComposerStore.getState();
  const draft = getDraft(state, key);
  if (draft.pmIssue !== issue) return;
  if (suspended) updateSuspendedDraft(suspended, key, { ...draft, pmIssue: undefined });
  else useComposerStore.getState().setPmIssue(key, undefined);
}

export function restoreFailedDraft(key: string, submitted: Draft): void {
  const state = suspended ?? useComposerStore.getState();
  const live = getDraft(state, key);
  if (
    live.pmIssue !== submitted.pmIssue ||
    live.recipient?.id !== submitted.recipient?.id ||
    live.recipient?.createdAt !== submitted.recipient?.createdAt
  ) {
    return;
  }
  const missing = submitted.attachments.filter(
    (file) => !live.attachments.some((a) => a.id === file.id),
  );
  const restored = {
    ...live,
    text: live.text || submitted.text,
    attachments: missing.length ? [...live.attachments, ...missing] : live.attachments,
  };
  if (suspended) {
    updateSuspendedDraft(suspended, key, restored);
  } else {
    const drafts = { ...state.drafts, [key]: restored };
    useComposerStore.setState({ drafts, storageWarning: save(drafts) });
  }
}

export function getLiveDraft(key: string): Draft {
  return getDraft(suspended ?? useComposerStore.getState(), key);
}

export function peekFailedDraftClientMessageId(
  key: string,
  fingerprint: string,
  epoch: number,
): string | undefined {
  const failed = failedDraftSends.get(key);
  if (!failed || failed.fingerprint !== fingerprint || failed.epoch !== epoch) {
    return undefined;
  }
  return failed.clientMessageId;
}

export function recordFailedDraftSend(key: string, entry: FailedDraftSend): void {
  if (entry.epoch !== getComposerDraftAuthEpoch()) return;
  failedDraftSends.set(key, entry);
}

export function clearFailedDraftSend(key: string, clientMessageId?: string): void {
  if (clientMessageId === undefined) {
    failedDraftSends.delete(key);
    return;
  }
  if (failedDraftSends.get(key)?.clientMessageId === clientMessageId) {
    failedDraftSends.delete(key);
  }
}

export function draftActionAllowed(epoch: number): boolean {
  const conn = useConnectionStore.getState();
  return epoch === getComposerDraftAuthEpoch() && !draftsLocked(conn) && conn.hostMode === "normal";
}

clearLegacyComposerLocalStorage();

useNewSessionStore.subscribe((next, prev) => {
  if (restoring || next.drafts === prev.drafts) return;
  useComposerStore.setState({ storageWarning: save(useComposerStore.getState().drafts) });
});

useComposerStore.subscribe((next, prev) => {
  if (restoring || next.drafts === prev.drafts) return;
  for (const key of failedDraftSends.keys()) {
    const prevDraft = prev.drafts[key];
    const nextDraft = next.drafts[key];
    if (
      !nextDraft ||
      !prevDraft ||
      prevDraft.text !== nextDraft.text ||
      prevDraft.attachments !== nextDraft.attachments ||
      prevDraft.recipient?.id !== nextDraft.recipient?.id ||
      prevDraft.recipient?.createdAt !== nextDraft.recipient?.createdAt ||
      prevDraft.pmIssue !== nextDraft.pmIssue
    ) {
      failedDraftSends.delete(key);
    }
  }
});

useComposerDraftAuthEpoch.subscribe(() => {
  failedDraftSends.clear();
  if (useComposerStore.getState().pendingFocus !== null) {
    useComposerStore.setState({ pendingFocus: null });
  }
});

useConnectionStore.subscribe((next, prev) => {
  if (
    useComposerStore.getState().pendingFocus !== null &&
    (next.hostInstanceId !== prev.hostInstanceId ||
      next.accountScope !== prev.accountScope ||
      (next.checkingDrafts && !prev.checkingDrafts))
  ) {
    useComposerStore.setState({ pendingFocus: null });
  }
  if (next.auth === "unauthorized") {
    if (prev.auth !== "unauthorized") purgePersistedComposerDrafts();
    return;
  }
  const prior = prev.auth === "ok" ? prev.draftScope : null;
  const scope = next.auth === "ok" ? next.draftScope : null;
  if (prior === scope) return;
  if (prior && !scope) {
    suspended = {
      scope: prior,
      drafts: useComposerStore.getState().drafts,
      options: useComposerStore.getState().options,
      newSessions: useNewSessionStore.getState().drafts,
      firstMessages: useNewSessionStore.getState().firstMessages,
    };
    replaceDrafts({ drafts: {}, newSessions: {} });
  } else if (prior && scope) {
    if (!sameDraftScope(prior, scope)) purgePersistedComposerDrafts();
  } else if (scope) {
    hydrateComposerDrafts();
  }
});
