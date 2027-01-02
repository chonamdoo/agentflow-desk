import {
  type QuoteRef,
  RECALL_MAX_EXCLUDED_MEMORY_IDS,
  RECALL_MAX_QUOTE_REFS,
  type UserInputInit,
} from "@codeden/contracts";
import { create } from "zustand";
import { dedupeSkillIds } from "@/components/composer/skill-selection";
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
  quoteRefs?: readonly QuoteRef[];
  excludedMemoryIds?: readonly string[];
  pinnedSkills?: readonly string[];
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
  addQuoteRef: (projectId: string, ref: QuoteRef) => void;
  removeQuoteRef: (projectId: string, ref: Pick<QuoteRef, "sessionId" | "itemId">) => void;
  setExcludedMemoryIds: (projectId: string, ids: readonly string[]) => void;
  setPinnedSkills: (projectId: string, ids: readonly string[]) => void;
  togglePinnedSkill: (projectId: string, skillId: string) => void;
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
        const switchingProvider =
          choice.provider !== undefined && choice.provider !== d.choice.provider;
        let nextChoice: DraftChoice;
        if (switchingProvider) {
          const { accountId: _prevAccountId, ...rest } = d.choice;
          nextChoice = {
            ...rest,
            model: null,
            effort: null,
            serviceTier: null,
            ...choice,
          };
        } else {
          nextChoice = { ...d.choice, ...choice };
        }
        if (nextChoice.accountId === null) {
          const { accountId: _cleared, ...withoutAccount } = nextChoice;
          nextChoice = withoutAccount;
        }
        return {
          drafts: { ...s.drafts, [projectId]: { ...d, choice: nextChoice } },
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
    addQuoteRef: (projectId, ref) =>
      update((s) => {
        const d = getNewSessionDraft(s, projectId);
        const kept = (d.quoteRefs ?? []).filter(
          (q) => q.sessionId !== ref.sessionId || q.itemId !== ref.itemId,
        );
        if (kept.length >= RECALL_MAX_QUOTE_REFS) return {};
        return {
          drafts: {
            ...s.drafts,
            [projectId]: { ...d, quoteRefs: [...kept, ref] },
          },
        };
      }),
    removeQuoteRef: (projectId, ref) =>
      update((s) => {
        const { quoteRefs, ...rest } = getNewSessionDraft(s, projectId);
        const kept = (quoteRefs ?? []).filter(
          (q) => q.sessionId !== ref.sessionId || q.itemId !== ref.itemId,
        );
        return {
          drafts: { ...s.drafts, [projectId]: kept.length ? { ...rest, quoteRefs: kept } : rest },
        };
      }),
    setExcludedMemoryIds: (projectId, ids) =>
      update((s) => {
        const { excludedMemoryIds: _prev, ...rest } = getNewSessionDraft(s, projectId);
        const unique = [...new Set(ids)].sort();
        if (unique.length > RECALL_MAX_EXCLUDED_MEMORY_IDS) return {};
        return {
          drafts: {
            ...s.drafts,
            [projectId]: unique.length ? { ...rest, excludedMemoryIds: unique } : rest,
          },
        };
      }),
    setPinnedSkills: (projectId, ids) =>
      update((s) => {
        const { pinnedSkills: _prev, ...rest } = getNewSessionDraft(s, projectId);
        const unique = dedupeSkillIds(ids);
        return {
          drafts: {
            ...s.drafts,
            [projectId]: unique.length ? { ...rest, pinnedSkills: unique } : rest,
          },
        };
      }),
    togglePinnedSkill: (projectId, skillId) =>
      update((s) => {
        const current = getNewSessionDraft(s, projectId);
        const existing = current.pinnedSkills ?? [];
        const trimmed = skillId.trim();
        if (!trimmed) return {};
        const next = existing.includes(trimmed)
          ? existing.filter((id) => id !== trimmed)
          : dedupeSkillIds([...existing, trimmed]);
        const { pinnedSkills: _prev, ...rest } = current;
        return {
          drafts: {
            ...s.drafts,
            [projectId]: next.length ? { ...rest, pinnedSkills: next } : rest,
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
