import type { AutonomyLevel, ImageMediaType, ReasoningEffort } from "@codeden/contracts";
import { create } from "zustand";
import { persist } from "zustand/middleware";
import type { StarterIssueDraftRef } from "./new-session";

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
  recipient?: { readonly id: string; readonly createdAt: string };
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
  /** Bumped when something outside the composer wants it focused. */
  focusToken: number;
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

const NEW_SESSION_PREFIX = "new:";
const SESSION_DRAFTS_KEY = "agentflow.session-drafts";

function getSessionStorage(): Storage | null {
  try {
    return typeof globalThis.sessionStorage === "undefined" ? null : globalThis.sessionStorage;
  } catch {
    return null;
  }
}

function readSessionDrafts(): Record<string, Draft> {
  const storage = getSessionStorage();
  if (!storage) return {};
  try {
    const raw = storage.getItem(SESSION_DRAFTS_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const out: Record<string, Draft> = {};
    for (const [key, value] of Object.entries(parsed)) {
      if (typeof value === "string" && value.length > 0 && !key.startsWith(NEW_SESSION_PREFIX)) {
        out[key] = { text: value, attachments: [] };
      }
    }
    return out;
  } catch {
    return {};
  }
}

function writeSessionDraft(sessionId: string, text: string): void {
  if (sessionId.startsWith(NEW_SESSION_PREFIX)) return;
  const storage = getSessionStorage();
  if (!storage) return;
  try {
    const current = readSessionDrafts();
    const next: Record<string, string> = {};
    for (const [key, draft] of Object.entries(current)) {
      if (key !== sessionId && draft.text.length > 0) {
        next[key] = draft.text;
      }
    }
    if (text.length > 0) {
      next[sessionId] = text;
    }
    if (Object.keys(next).length === 0) {
      storage.removeItem(SESSION_DRAFTS_KEY);
      return;
    }
    storage.setItem(SESSION_DRAFTS_KEY, JSON.stringify(next));
  } catch {
    return;
  }
}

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
    (set, get) => ({
      drafts: readSessionDrafts(),
      options: {},
      focusToken: 0,
      setText: (sessionId, text) => {
        const draft = getDraft(get(), sessionId);
        writeSessionDraft(sessionId, draft.recipient || draft.pmIssue ? "" : text);
        set((s) => ({
          drafts: { ...s.drafts, [sessionId]: { ...getDraft(s, sessionId), text } },
        }));
      },
      setRecipient: (sessionId, recipient) => {
        const draft = getDraft(get(), sessionId);
        writeSessionDraft(sessionId, recipient || draft.pmIssue ? "" : draft.text);
        set((s) => ({ drafts: { ...s.drafts, [sessionId]: { ...draft, recipient } } }));
      },
      setPmIssue: (sessionId, pmIssue) => {
        const draft = getDraft(get(), sessionId);
        writeSessionDraft(sessionId, pmIssue || draft.recipient ? "" : draft.text);
        set((s) => ({ drafts: { ...s.drafts, [sessionId]: { ...draft, pmIssue } } }));
      },
      addAttachments: (sessionId, items) =>
        set((s) => {
          const d = getDraft(s, sessionId);
          return {
            drafts: {
              ...s.drafts,
              [sessionId]: { ...d, attachments: [...d.attachments, ...items] },
            },
          };
        }),
      removeAttachment: (sessionId, id) =>
        set((s) => {
          const d = getDraft(s, sessionId);
          return {
            drafts: {
              ...s.drafts,
              [sessionId]: { ...d, attachments: d.attachments.filter((a) => a.id !== id) },
            },
          };
        }),
      clear: (sessionId) => {
        writeSessionDraft(sessionId, "");
        set((s) => {
          const { recipient } = getDraft(s, sessionId);
          return { drafts: { ...s.drafts, [sessionId]: recipient ? { ...empty, recipient } : empty } };
        });
      },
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
        return {
          ...current,
          ...saved,
          drafts: { ...readSessionDrafts(), ...(saved.drafts ?? {}) },
        };
      },
    },
  ),
);
