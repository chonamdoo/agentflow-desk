import type { AutonomyLevel, ImageMediaType, ReasoningEffort } from "@codeden/contracts";
import { create } from "zustand";
import { persist } from "zustand/middleware";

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
  setText: (sessionId: string, text: string) => void;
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

function readSessionDrafts(): Record<string, Draft> {
  if (typeof sessionStorage === "undefined") return {};
  try {
    const raw = sessionStorage.getItem(SESSION_DRAFTS_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (!parsed || typeof parsed !== "object") return {};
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
  if (typeof sessionStorage === "undefined" || sessionId.startsWith(NEW_SESSION_PREFIX)) return;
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
      sessionStorage.removeItem(SESSION_DRAFTS_KEY);
      return;
    }
    sessionStorage.setItem(SESSION_DRAFTS_KEY, JSON.stringify(next));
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
    (set) => ({
      drafts: readSessionDrafts(),
      options: {},
      focusToken: 0,
      setText: (sessionId, text) => {
        writeSessionDraft(sessionId, text);
        set((s) => ({
          drafts: { ...s.drafts, [sessionId]: { ...getDraft(s, sessionId), text } },
        }));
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
        set((s) => ({ drafts: { ...s.drafts, [sessionId]: empty } }));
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
