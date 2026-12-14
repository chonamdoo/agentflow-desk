import type { UserInputInit } from "@codeden/contracts";
import { create } from "zustand";
import { type DraftChoice, emptyChoice } from "@/lib/new-session";

export interface StarterIssueDraftRef {
  readonly repo: string;
  readonly number: number;
  readonly title: string;
  readonly syncedAt: string | null;
}

export interface NewSessionDraft {
  choice: DraftChoice;
  workKey: string;
  starterIssue?: StarterIssueDraftRef | null;
}

export const emptyNewSessionDraft: NewSessionDraft = { choice: emptyChoice, workKey: "" };

interface NewSessionState {
  drafts: Record<string, NewSessionDraft>;
  firstMessages: Record<string, UserInputInit>;
  setChoice: (projectId: string, choice: Partial<DraftChoice>) => void;
  setWorkKey: (projectId: string, workKey: string) => void;
  setStarterIssue: (projectId: string, starterIssue: StarterIssueDraftRef | null) => void;
  reset: (projectId: string) => void;
  setFirstMessage: (sessionId: string, input: UserInputInit) => void;
}

export function getNewSessionDraft(
  state: Pick<NewSessionState, "drafts">,
  projectId: string,
): NewSessionDraft {
  return state.drafts[projectId] ?? emptyNewSessionDraft;
}

export const useNewSessionStore = create<NewSessionState>()((set) => ({
  drafts: {},
  firstMessages: {},
  setChoice: (projectId, choice) =>
    set((s) => {
      const d = getNewSessionDraft(s, projectId);
      return {
        drafts: { ...s.drafts, [projectId]: { ...d, choice: { ...d.choice, ...choice } } },
      };
    }),
  setWorkKey: (projectId, workKey) =>
    set((s) => ({
      drafts: { ...s.drafts, [projectId]: { ...getNewSessionDraft(s, projectId), workKey } },
    })),
  setStarterIssue: (projectId, starterIssue) =>
    set((s) => ({
      drafts: { ...s.drafts, [projectId]: { ...getNewSessionDraft(s, projectId), starterIssue } },
    })),
  reset: (projectId) =>
    set((s) => {
      const { [projectId]: _gone, ...rest } = s.drafts;
      return { drafts: rest };
    }),
  setFirstMessage: (sessionId, input) =>
    set((s) => ({ firstMessages: { ...s.firstMessages, [sessionId]: input } })),
}));
