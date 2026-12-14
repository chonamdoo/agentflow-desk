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
  writeScopedComposerDrafts,
} from "./composer-draft-storage";
import { type DraftScope, useConnectionStore } from "./connection";
import { type StarterIssueDraftRef, useNewSessionStore } from "./new-session";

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

export interface TurnOptions {
  provider: string;
  model: string | null;
  effort: ReasoningEffort | null;
  autonomy: AutonomyLevel;
}

interface ComposerState {
  drafts: Record<string, Draft>;
  options: Record<string, TurnOptions>;
  focusToken: number;
  storageWarning: DraftStorageWarning;
  setText: (sessionId: string, text: string) => void;
  setRecipient: (sessionId: string, recipient: Draft["recipient"]) => void;
  setPmIssue: (sessionId: string, issue: Draft["pmIssue"]) => void;
  addAttachments: (sessionId: string, items: ComposerAttachment[]) => void;
  removeAttachment: (sessionId: string, id: string) => void;
  clear: (sessionId: string) => void;
  setOptions: (sessionId: string, options: Partial<TurnOptions>, fallback: TurnOptions) => void;
  focus: () => void;
}

const empty: Draft = { text: "", attachments: [] };

export function getDraft(state: { drafts: Record<string, Draft> }, sessionId: string): Draft {
  return state.drafts[sessionId] ?? empty;
}

export const newSessionDraftKey = (projectId: string) => `new:${projectId}`;

function save(drafts: Record<string, Draft>) {
  return writeScopedComposerDrafts({ drafts, newSessions: useNewSessionStore.getState().drafts });
}

export const useComposerStore = create<ComposerState>()((set) => {
  const update = (id: string, change: (draft: Draft) => Draft) => {
    if (useConnectionStore.getState().auth === "unauthorized") return;
    set((s) => {
      const drafts = { ...s.drafts, [id]: change(getDraft(s, id)) };
      return { drafts, storageWarning: save(drafts) };
    });
  };
  return {
    drafts: {},
    options: {},
    focusToken: 0,
    storageWarning: null,
    setText: (id, text) => update(id, (d) => ({ ...d, text })),
    setRecipient: (id, recipient) => update(id, (d) => ({ ...d, recipient })),
    setPmIssue: (id, pmIssue) => update(id, (d) => ({ ...d, pmIssue })),
    addAttachments: (id, items) =>
      update(id, (d) => ({ ...d, attachments: [...d.attachments, ...items] })),
    removeAttachment: (id, attachmentId) =>
      update(id, (d) => ({ ...d, attachments: d.attachments.filter((a) => a.id !== attachmentId) })),
    clear: (id) => update(id, (d) => (d.recipient ? { ...empty, recipient: d.recipient } : empty)),
    setOptions: (sessionId, options, fallback) =>
      set((s) => ({
        options: {
          ...s.options,
          [sessionId]: { ...(s.options[sessionId] ?? fallback), ...options },
        },
      })),
    focus: () => set((s) => ({ focusToken: s.focusToken + 1 })),
  };
});

interface SuspendedDrafts extends DraftBundle {
  scope: DraftScope;
  options: ComposerState["options"];
  firstMessages: Record<string, UserInputInit>;
}

let suspended: SuspendedDrafts | null = null;
let restoring = false;

function replaceDrafts({ drafts, newSessions }: DraftBundle, prior?: SuspendedDrafts | null) {
  restoring = true;
  try {
    useNewSessionStore.setState({ drafts: newSessions, firstMessages: prior?.firstMessages ?? {} });
    useComposerStore.setState({ drafts, options: prior?.options ?? {}, storageWarning: null });
  } finally {
    restoring = false;
  }
}

export function purgePersistedComposerDrafts(): void {
  suspended = null;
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

export function restoreFailedDraft(key: string, submitted: Draft): void {
  const state = suspended ?? useComposerStore.getState();
  const live = getDraft(state, key);
  if (
    live.text ||
    live.attachments.length ||
    live.pmIssue ||
    live.recipient !== submitted.recipient
  ) {
    return;
  }
  if (suspended) {
    suspended.drafts = { ...suspended.drafts, [key]: submitted };
  } else {
    const drafts = { ...state.drafts, [key]: submitted };
    useComposerStore.setState({ drafts, storageWarning: save(drafts) });
  }
}

export function draftActionAllowed(epoch: number): boolean {
  const conn = useConnectionStore.getState();
  return (
    epoch === getComposerDraftAuthEpoch() &&
    conn.auth !== "unauthorized" &&
    !conn.checkingDrafts &&
    conn.hostMode !== "boot-hold"
  );
}

clearLegacyComposerLocalStorage();

useNewSessionStore.subscribe((next, prev) => {
  if (restoring || next.drafts === prev.drafts) return;
  useComposerStore.setState({ storageWarning: save(useComposerStore.getState().drafts) });
});

useConnectionStore.subscribe((next, prev) => {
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
