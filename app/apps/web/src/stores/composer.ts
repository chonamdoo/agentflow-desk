import type { AutonomyLevel, ImageMediaType, ReasoningEffort } from "@codeden/contracts";
import { create } from "zustand";
import { persist } from "zustand/middleware";
import {
  clearScopedComposerDraftStorage,
  type DraftStorageWarning,
  getHydratedDraftScope,
  readScopedComposerDrafts,
  writeScopedComposerDrafts,
} from "./composer-draft-storage";
import { useConnectionStore } from "./connection";

export {
  COMPOSER_SCOPED_DRAFT_STORAGE_KEY,
  type DraftStorageWarning,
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
      /** base64 without the data: prefix. */
      data: string;
      previewUrl: string;
    }
  | {
      id: string;
      type: "file";
      name: string;
      path: string;
      /** The browser's type for the file; absent when it doesn't know one. */
      mediaType?: string;
      /** base64 without the data: prefix: the server stores the bytes for the agent. */
      data?: string;
    };

export interface Draft {
  text: string;
  attachments: ComposerAttachment[];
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
  /** Bumped when something outside the composer wants it focused. */
  focusToken: number;
  storageWarning: DraftStorageWarning;
  setText: (sessionId: string, text: string) => void;
  addAttachments: (sessionId: string, items: ComposerAttachment[]) => void;
  removeAttachment: (sessionId: string, id: string) => void;
  clear: (sessionId: string) => void;
  dismissStorageWarning: () => void;
  setOptions: (sessionId: string, options: Partial<TurnOptions>, fallback: TurnOptions) => void;
  focus: () => void;
}

const empty: Draft = { text: "", attachments: [] };

export function getDraft(state: { drafts: Record<string, Draft> }, sessionId: string): Draft {
  return state.drafts[sessionId] ?? empty;
}

const NEW_SESSION_PREFIX = "new:";

/** Composer draft key of a project's New session draft (the session doesn't exist yet). */
export const newSessionDraftKey = (projectId: string) => `${NEW_SESSION_PREFIX}${projectId}`;

/**
 * What survives a reload: the text of New session drafts, so a task written before leaving is
 * still there. Attachments (pasted images can be megabytes of base64) and session drafts stay
 * in memory only.
 */
export function persistedDrafts(drafts: Record<string, Draft>): Record<string, Draft> {
  return Object.fromEntries(
    Object.entries(drafts)
      .filter(([key, d]) => key.startsWith(NEW_SESSION_PREFIX) && d.text.length > 0)
      .map(([key, d]) => [key, { text: d.text, attachments: [] }]),
  );
}

/** Composer drafts and per-session turn options (provider, model, effort, autonomy). */
export const useComposerStore = create<ComposerState>()(
  persist(
    (set) => ({
      drafts: readScopedComposerDrafts(),
      options: {},
      focusToken: 0,
      storageWarning: null,
      setText: (sessionId, text) =>
        set((s) => {
          const drafts = { ...s.drafts, [sessionId]: { ...getDraft(s, sessionId), text } };
          const storageWarning = writeScopedComposerDrafts(drafts);
          return { drafts, storageWarning };
        }),
      addAttachments: (sessionId, items) =>
        set((s) => {
          const d = getDraft(s, sessionId);
          const drafts = {
            ...s.drafts,
            [sessionId]: { ...d, attachments: [...d.attachments, ...items] },
          };
          const storageWarning = writeScopedComposerDrafts(drafts);
          return { drafts, storageWarning };
        }),
      removeAttachment: (sessionId, id) =>
        set((s) => {
          const d = getDraft(s, sessionId);
          const drafts = {
            ...s.drafts,
            [sessionId]: { ...d, attachments: d.attachments.filter((a) => a.id !== id) },
          };
          const storageWarning = writeScopedComposerDrafts(drafts);
          return { drafts, storageWarning };
        }),
      clear: (sessionId) =>
        set((s) => {
          const drafts = { ...s.drafts, [sessionId]: empty };
          const storageWarning = writeScopedComposerDrafts(drafts);
          return { drafts, storageWarning };
        }),
      dismissStorageWarning: () => set({ storageWarning: null }),
      setOptions: (sessionId, options, fallback) =>
        set((s) => ({
          options: {
            ...s.options,
            [sessionId]: { ...(s.options[sessionId] ?? fallback), ...options },
          },
        })),
      focus: () => set((s) => ({ focusToken: s.focusToken + 1 })),
    }),
    {
      name: "codeden.composer",
      partialize: (s) => ({ drafts: persistedDrafts(s.drafts) }),
      merge: (persisted, current) => {
        const saved = (persisted as Partial<ComposerState> | undefined) ?? {};
        const scopedDrafts = readScopedComposerDrafts();
        const mergedDrafts: Record<string, Draft> = { ...(saved.drafts ?? {}) };
        for (const [key, scoped] of Object.entries(scopedDrafts)) {
          const existing = mergedDrafts[key] ?? empty;
          mergedDrafts[key] = {
            text: existing.text.length > 0 ? existing.text : scoped.text,
            attachments: scoped.attachments.length > 0 ? scoped.attachments : existing.attachments,
          };
        }
        return {
          ...current,
          ...saved,
          drafts: mergedDrafts,
        };
      },
    },
  ),
);

export function purgePersistedComposerDrafts(): void {
  clearScopedComposerDraftStorage();
  useComposerStore.setState((state) => {
    let changed = state.storageWarning !== null;
    const nextDrafts: Record<string, Draft> = {};
    for (const [key, draft] of Object.entries(state.drafts)) {
      if (key.startsWith(NEW_SESSION_PREFIX)) {
        if (draft.attachments.length > 0) {
          changed = true;
          nextDrafts[key] = { text: draft.text, attachments: [] };
        } else {
          nextDrafts[key] = draft;
        }
      } else if (draft.text.length > 0 || draft.attachments.length > 0) {
        changed = true;
      }
    }
    return changed ? { drafts: nextDrafts, storageWarning: null } : state;
  });
}

useConnectionStore.subscribe((next, prev) => {
  if (next.auth === "unauthorized" || (prev.auth === "ok" && next.auth !== "ok")) {
    purgePersistedComposerDrafts();
    return;
  }
  const hydrated = getHydratedDraftScope();
  const hostChanged = prev.hostInstanceId !== next.hostInstanceId;
  const accountChanged = prev.accountScope !== next.accountScope;
  if (
    (hostChanged &&
      ((prev.hostInstanceId !== null && next.hostInstanceId !== prev.hostInstanceId) ||
        (hydrated?.hostInstanceId !== null &&
          hydrated?.hostInstanceId !== undefined &&
          next.hostInstanceId !== null &&
          next.hostInstanceId !== hydrated.hostInstanceId))) ||
    (accountChanged &&
      ((prev.accountScope !== null && next.accountScope !== prev.accountScope) ||
        (hydrated?.accountScope !== null &&
          hydrated?.accountScope !== undefined &&
          next.accountScope !== null &&
          next.accountScope !== hydrated.accountScope)))
  ) {
    purgePersistedComposerDrafts();
    return;
  }
  if (hostChanged || accountChanged) {
    writeScopedComposerDrafts(useComposerStore.getState().drafts);
  }
});
