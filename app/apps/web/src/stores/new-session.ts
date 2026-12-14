import type { UserInputInit } from "@codeden/contracts";
import { create } from "zustand";
import { type DraftChoice, emptyChoice } from "@/lib/new-session";
import type { MaterialDraftRef } from "@/lib/project-materials";
import { draftsLocked, useConnectionStore } from "./connection";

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
  materialRef?: MaterialDraftRef | null;
}

export const emptyNewSessionDraft: NewSessionDraft = {
  choice: emptyChoice,
  workKey: "",
};

interface NewSessionState {
  drafts: Record<string, NewSessionDraft>;
  firstMessages: Record<string, UserInputInit>;
  setChoice: (projectId: string, choice: Partial<DraftChoice>) => void;
  setWorkKey: (projectId: string, workKey: string) => void;
  setStarterIssue: (projectId: string, starterIssue: StarterIssueDraftRef | null) => void;
  setMaterialRef: (projectId: string, materialRef: MaterialDraftRef | null) => void;
  reset: (projectId: string) => void;
  setFirstMessage: (sessionId: string, input: UserInputInit) => void;
}

export function getNewSessionDraft(
  state: Pick<NewSessionState, "drafts">,
  projectId: string,
): NewSessionDraft {
  return state.drafts[projectId] ?? emptyNewSessionDraft;
}

export const useNewSessionStore = create<NewSessionState>()((set) => {
  const update = (change: (state: NewSessionState) => Partial<NewSessionState>) => {
    if (!draftsLocked(useConnectionStore.getState())) set(change);
  };
  return {
    drafts: {},
    firstMessages: {},
    setChoice: (projectId, choice) =>
      update((s) => {
        const d = getNewSessionDraft(s, projectId);
        return {
          drafts: { ...s.drafts, [projectId]: { ...d, choice: { ...d.choice, ...choice } } },
        };
      }),
    setWorkKey: (projectId, workKey) =>
      update((s) => ({
        drafts: { ...s.drafts, [projectId]: { ...getNewSessionDraft(s, projectId), workKey } },
      })),
    setStarterIssue: (projectId, starterIssue) =>
      update((s) => {
        const { starterIssue: _prev, ...rest } = getNewSessionDraft(s, projectId);
        return {
          drafts: {
            ...s.drafts,
            [projectId]: starterIssue ? { ...rest, starterIssue } : rest,
          },
        };
      }),
    setMaterialRef: (projectId, materialRef) =>
      update((s) => {
        const { materialRef: _prev, ...rest } = getNewSessionDraft(s, projectId);
        return {
          drafts: {
            ...s.drafts,
            [projectId]: materialRef ? { ...rest, materialRef } : rest,
          },
        };
      }),
    reset: (projectId) =>
      update((s) => {
        const { [projectId]: _gone, ...rest } = s.drafts;
        return { drafts: rest };
      }),
    setFirstMessage: (sessionId, input) =>
      update((s) => ({ firstMessages: { ...s.firstMessages, [sessionId]: input } })),
  };
});
