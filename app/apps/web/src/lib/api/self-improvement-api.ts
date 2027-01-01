import {
  type SelfImprovementAddedLesson,
  type SelfImprovementAddLessonRequest,
  SelfImprovementAddLessonResponse,
  SelfImprovementExport,
  type SelfImprovementProposal,
  SelfImprovementProposalEnvelope,
  SelfImprovementRefreshResult,
  type SelfImprovementReviewRequest,
  SelfImprovementState,
} from "@codeden/contracts";
import type { Fetcher } from "./http";

export interface SelfImprovementApi {
  get(projectId: string): Promise<SelfImprovementState>;
  refresh(projectId: string): Promise<SelfImprovementRefreshResult>;
  review(
    projectId: string,
    proposalId: string,
    input: SelfImprovementReviewRequest,
  ): Promise<SelfImprovementProposal>;
  dismiss(projectId: string, proposalId: string): Promise<SelfImprovementProposal>;
  exportDraft(projectId: string, proposalId: string): Promise<SelfImprovementExport>;
  addLesson(
    projectId: string,
    input: SelfImprovementAddLessonRequest,
  ): Promise<SelfImprovementAddedLesson>;
  forgetLesson(projectId: string, lessonId: string): Promise<void>;
}

export function httpSelfImprovementApi(http: Fetcher): SelfImprovementApi {
  const enc = encodeURIComponent;
  const root = (projectId: string) => `/projects/${enc(projectId)}/self-improvement`;
  const proposal = (value: unknown) => SelfImprovementProposalEnvelope.parse(value).proposal;
  return {
    get: (projectId) => http.get(root(projectId), SelfImprovementState.parse),
    refresh: async (projectId) => {
      const value = await http.post(`${root(projectId)}/refresh`, { mode: "retro" }, (raw) => raw);
      if (value === null || value === undefined) return {};
      const parsed = SelfImprovementRefreshResult.safeParse(value);
      return parsed.success ? parsed.data : {};
    },
    review: (projectId, proposalId, input) =>
      http.post(`${root(projectId)}/proposals/${enc(proposalId)}/review`, input, proposal),
    dismiss: (projectId, proposalId) =>
      http.call(
        "PATCH",
        `${root(projectId)}/proposals/${enc(proposalId)}`,
        { status: "dismissed" },
        proposal,
      ),
    exportDraft: (projectId, proposalId) =>
      http.get(
        `${root(projectId)}/proposals/${enc(proposalId)}/export`,
        SelfImprovementExport.parse,
      ),
    addLesson: (projectId, input) =>
      http.post(
        `${root(projectId)}/lessons`,
        {
          text: input.text,
          ...(input.sourceRef ? { sourceRef: input.sourceRef } : {}),
        },
        (value) => SelfImprovementAddLessonResponse.parse(value).lesson,
      ),
    forgetLesson: async (projectId, lessonId) => {
      await http.call(
        "DELETE",
        `${root(projectId)}/lessons/${enc(lessonId)}`,
        undefined,
        (value) => value,
      );
    },
  };
}

export function mockSelfImprovementApi(): SelfImprovementApi {
  const missing = () => Promise.reject(new Error("No self-improvement drafts in mock mode"));
  return {
    get: async () => ({
      settings: { enabled: false, captureReviewLessons: false },
      proposals: [],
      lessons: [],
    }),
    refresh: async () => ({}),
    review: missing,
    dismiss: missing,
    exportDraft: missing,
    addLesson: missing,
    forgetLesson: missing,
  };
}
